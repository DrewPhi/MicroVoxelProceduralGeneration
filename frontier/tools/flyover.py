#!/usr/bin/env python3
"""Capture random or paired aerial surveys through the native game executable."""

import argparse
import collections
import hashlib
import html
import json
import math
import os
from pathlib import Path
import random
import shutil
import subprocess
import tempfile
import time

import numpy as np
from PIL import Image

ROOT = Path(__file__).resolve().parents[1]


def random_views(seed, count, group, spawn):
    # Separate random streams per region. Rejecting one pose never shifts later regions.
    for index in range(math.ceil(count / group)):
        rng = random.Random(f"frontier-survey-v1/{seed}/{index}")
        world = rng.getrandbits(32)
        cx, cz = (rng.randint(-60000, 60000) for _ in range(2))
        if spawn:
            cx, cz = 0, 0
        for n in range(min(group, count - index * group)):
            rng = random.Random(f"frontier-pose-v1/{seed}/{index}/{n}")
            for attempt in range(6):
                r = 530 * math.sqrt(rng.random())
                a = rng.uniform(0, math.tau)
                yield (
                    index * group + n,
                    attempt,
                    [
                        world,
                        round(cx + r * math.cos(a), 2),
                        round(cz + r * math.sin(a), 2),
                        rng.randint(170, 750),
                        round((n * 137.508 + rng.uniform(0, 50)) % 360, 3),
                        round(rng.uniform(12, 42), 3),
                        None,
                    ],
                )


def replay(path):
    for line in path.read_text().splitlines():
        row = json.loads(line)
        if row["status"] == "ok":
            x, y, z = row["eye"]
            yield row["slot"], 0, [row["seed"], x, z, *row["request"][3:6], y]


def quality(image):
    rgb = np.asarray(image.resize((80, 45)).convert("RGB"), dtype=np.float32)
    grey = rgb.mean(axis=2)
    if np.mean(grey < 9) > 0.95 or np.mean(grey > 248) > 0.98:
        return "clipped", None
    if np.max(rgb.std(axis=(0, 1))) < 4:
        return "flat", None
    # Only catch near-identical compositions. Keep plains, sea, fog and snow.
    return "ok", rgb[::3, ::4]


def gallery(out, rows):
    body = [
        '<!doctype html><meta charset="utf-8"><title>Flyover survey</title>',
        "<style>body{background:#131719;color:#eee;font:14px system-ui;margin:2%}"
        "main{display:grid;grid-template-columns:repeat(auto-fit,minmax(min(100%,360px),1fr));gap:18px}"
        "img{display:block;width:100%;aspect-ratio:16/9}a{color:inherit;text-decoration:none}"
        "#gray:checked ~ main img{filter:grayscale(1)}"
        "#blur:checked ~ main img{filter:blur(4px)}"
        "#gray:checked ~ #blur:checked ~ main img{filter:blur(4px) grayscale(1)}"
        "#large:checked ~ main{grid-template-columns:1fr}</style>",
        "<h2>Highlands · aerial survey</h2>"
        '<input id="gray" type="checkbox"><label for="gray">Grayscale　</label>'
        '<input id="blur" type="checkbox"><label for="blur">Blur　</label>'
        '<input id="large" type="checkbox"><label for="large">One column</label>'
        "<p>Open a shot for the original. Preview settings only affect this page.</p><main>",
    ]
    for r in rows:
        if r["status"] != "ok":
            continue
        name = html.escape(r["file"])
        body.append(
            f'<a href="{name}"><img loading="lazy" src="{name}">#{r["slot"]}　'
            f"Seed {r['seed']}　{r['clearance']:.0f} m clearance</a>"
        )
    (out / "index.html").write_text("\n".join(body) + "</main>")


def render(args):
    out = args.output.resolve()
    plan = list(replay(args.replay)) if args.replay else None
    if args.replay:
        manifest = json.loads(args.replay.with_name("run.json").read_text())
        if len(plan) != manifest["requested"] or len({r[0] for r in plan}) != len(plan):
            raise SystemExit("Replay needs a complete survey with unique accepted slots")
        args.spawn = manifest["spawn"]
        if args.sun is None:
            args.sun = manifest.get("sun")
        if args.earth is None:
            args.earth = manifest.get("earth", False)
        args.width = manifest["width"]
        args.format = manifest["format"]
        args.seed = manifest["master_seed"]
        args.per_seed = manifest["per_seed"]
    far = getattr(args, "far", None)
    if far is None:
        far = manifest.get("far",6000) if args.replay else 6000
    if not 6000 <= far <= 800000 or (far>6000 and not args.earth):
        raise SystemExit("Use Earth for extended surveys between 6000 and 800000 metres")
    count = len(plan) if plan is not None else args.count
    if not count or count < 0 or args.per_seed < 1:
        raise SystemExit("Expected a positive number of views and views per seed")
    binary = args.binary.resolve() if args.binary else ROOT / "target/release/frontier"
    if not binary.is_file() or b"FRONTIER_FLYOVER_PIPE" not in binary.read_bytes():
        raise SystemExit(
            "Build the 6.8 launcher with cargo build --release --locked -p frontier-tools --bin frontier"
        )
    out.mkdir(parents=True, exist_ok=False)
    start = time.monotonic()
    width = args.width
    height = width * 9 // 16
    cmd = [
        "tools/play_highlands.sh",
        *(["random", "--seed", "1"] if args.spawn else ["high"]),
        "--eye",
        "0,900,0",
        "--target",
        "0,300,1000",
        "--width",
        str(width),
        "--height",
        str(height),
    ]
    if far!=6000:
        cmd.extend(["--capture-far",str(far)])
    if args.sun is not None:
        azimuth, elevation = args.sun
        if not (0 <= azimuth <= 360 and -5 <= elevation <= 85):
            raise SystemExit("Sun azimuth must be 0–360 and elevation −5–85 degrees")
        cmd.extend(["--sun-azimuth", str(azimuth), "--sun-elevation", str(elevation)])
    rows, accepted = [], set()
    seen = collections.deque(maxlen=64)
    env = {k: v for k, v in os.environ.items() if not k.startswith("FRONTIER_")}
    env.update(FRONTIER_FLYOVER_PIPE="1", FRONTIER_HIGHLANDS_SAVE="off")
    env["FRONTIER_HIGHLANDS_BIN"] = str(binary)
    if args.earth:
        if b"FRONTIER_EARTH" not in binary.read_bytes():
            raise SystemExit("The selected launcher does not support Earth")
        env["FRONTIER_EARTH"] = "1"
    if getattr(args, "close", False):
        if not args.replay:
            raise SystemExit("--close needs explicit cameras from --replay")
        env["FRONTIER_FLYOVER_CLOSE"] = "1"
    if args.spawn:
        env["FRONTIER_SURVEY_SPAWN"] = "1"
    meta = dict(
        earth=bool(args.earth),
        sun=args.sun,
        spawn=args.spawn,
        far=far,
        master_seed=args.seed,
        requested=count,
        per_seed=args.per_seed,
        keep_similar=args.keep_similar,
        source=str(args.replay) if args.replay else None,
        width=width,
        height=height,
        format=args.format,
        command=cmd,
        binary_sha256=hashlib.sha256(binary.read_bytes()).hexdigest(),
    )
    (out / "run.json").write_text(json.dumps(meta, indent=2))
    with (
        tempfile.TemporaryDirectory(dir=out) as tmp,
        (out / "engine.log").open("w") as log,
        (out / "frames.jsonl").open("w") as records,
    ):
        frame = Path(tmp) / "shot.png"
        process = subprocess.Popen(
            cmd + ["--capture", str(frame)],
            cwd=ROOT,
            env=env,
            stdin=subprocess.PIPE,
            stdout=subprocess.PIPE,
            stderr=log,
            text=True,
        )
        try:
            for slot, attempt, req in (
                plan
                if plan is not None
                else random_views(args.seed, count, args.per_seed, args.spawn)
            ):
                if slot in accepted:
                    continue
                if shutil.disk_usage(out).free < (1 << 30):
                    raise SystemExit("Paused to preserve 1 GiB of disk space")
                print(json.dumps(req), file=process.stdin, flush=True)
                for line in process.stdout:
                    if line.startswith("FLYOVER "):
                        break
                    log.write(line)
                else:
                    raise SystemExit(f"Capture failed. See {out}/engine.log")
                row = json.loads(line[8:])
                if row["seed"] != req[0] or row["far"] != far:
                    raise SystemExit("Capture protocol mismatch")
                row.update(slot=slot, attempt=attempt, request=req, status="obstructed")
                if row["captured"]:
                    with Image.open(frame) as im:
                        if im.size != (width, height):
                            raise SystemExit("Capture dimensions differ from request")
                        status, thumb = quality(im)
                        if status == "ok" and not args.keep_similar and any(
                            np.abs(t - thumb).mean() < 2 for t in seen
                        ):
                            status = "duplicate"
                        row["status"] = status
                        if status == "ok":
                            seen.append(thumb)
                            name = f"{slot:06d}.{args.format}"
                            if args.format == "jpg":
                                im.convert("RGB").save(
                                    out / name, quality=94, subsampling=0
                                )
                            else:
                                shutil.copyfile(frame, out / name)
                            row["file"] = name
                            accepted.add(slot)
                    frame.unlink()
                rows.append(row)
                print(json.dumps(row), file=records, flush=True)
                if len(rows) % 50 == 0:
                    print(f"{len(accepted)}/{count} accepted", flush=True)
        finally:
            process.stdin.close()
            try:
                process.wait(timeout=15)
            except subprocess.TimeoutExpired:
                process.kill()
                process.wait()
            gallery(out, rows)
            if accepted:
                from survey_review import frames, sheet

                sheet(out, frames(out))
    meta.update(
        seconds=round(time.monotonic() - start, 3),
        counts=collections.Counter(r["status"] for r in rows),
        seeds=len({r["seed"] for r in rows}),
        accepted=len(accepted),
    )
    (out / "run.json").write_text(json.dumps(meta, indent=2))
    print(
        f"{len(accepted)}/{count} accepted in {meta['seconds']} s · {meta['counts']} · {out}/index.html"
    )
    if process.returncode or len(accepted) != count:
        raise SystemExit("Incomplete survey. Inspect frames.jsonl before comparing.")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("output", type=Path)
    parser.add_argument("--binary", type=Path, help="Use a saved local launcher for comparisons")
    parser.add_argument(
        "--spawn",
        action="store_true",
        help="Include the random-play watershed near the spawn region",
    )
    parser.add_argument("--seed", type=int, default=68)
    parser.add_argument("--earth", action=argparse.BooleanOptionalAction, default=None,
                        help="Select the 6.8 Earth experiment, overriding replay source")
    parser.add_argument("--sun", type=float, nargs=2, metavar=("AZIMUTH","ELEVATION"),
                        help="Fixed sun angles in degrees, inherited on replay")
    parser.add_argument("--far",type=int,help="Earth survey range in metres, inherited on replay")
    parser.add_argument("--close", action="store_true",
                        help="Permit replayed field cameras down to half a metre above the ground")
    parser.add_argument("--keep-similar", action="store_true",
                        help="Keep visually similar views for unbiased regional surveys")
    parser.add_argument("--per-seed", type=int, default=12)
    parser.add_argument("--count", type=int, default=96)
    parser.add_argument(
        "--replay",
        type=Path,
        help="frames.jsonl to reproduce at exact world coordinates",
    )
    parser.add_argument(
        "--width", type=int, choices=(320, 640, 960, 1280, 1920), default=640
    )
    parser.add_argument("--format", choices=("jpg", "png"), default="jpg")
    render(parser.parse_args())
