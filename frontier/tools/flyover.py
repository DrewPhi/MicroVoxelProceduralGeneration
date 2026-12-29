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


def replay(path, garden=False):
    for line in path.read_text().splitlines():
        row = json.loads(line)
        if row["status"] == "ok":
            if garden:
                # A garden request locates a grove. Its actual eye is the
                # result of the native tree search, including on a replay.
                yield row["slot"], 0, row["request"]
                continue
            x, y, z = row["eye"]
            req = [row["seed"], x, z, *row["request"][3:6], y]
            if len(row["request"]) == 8:
                req.append(row["request"][7])
            yield row["slot"], 0, req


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
        phase = (r.get("native") or {}).get("garden", {}).get("phase", "")
        body.append(
            f'<a href="{name}"><img loading="lazy" src="{name}">#{r["slot"]}　'
            f"{html.escape(phase)} Seed {r['seed']}　{r['clearance']:.0f} m clearance</a>"
        )
    (out / "index.html").write_text("\n".join(body) + "</main>")


def native_hits(path, pixels):
    # Match displayRay. Four signed words identify the cell and pigment,
    # followed by signed face and a sky/solid/water discriminator.
    if path.stat().st_size != 24 * pixels:
        raise ValueError("Incomplete native first-hit buffer")
    hits = np.fromfile(path, dtype="<i4").reshape((pixels, 6))
    if (np.any(hits[:, 5] < 0) or np.any(hits[:, 5] > 2)
            or np.any(hits[:, 4] < -3) or np.any(hits[:, 4] > 3)):
        raise ValueError("Invalid native first-hit record")
    return hits


def hit_digest(path, pixels):
    return digest_hits(native_hits(path, pixels))


def digest_hits(hits):
    return dict(sha256=hashlib.sha256(hits).hexdigest(),
                sky_solid_water=np.bincount(hits[:, 5], minlength=3).tolist())


def native_ranges(hits, eye):
    """Group hits from a flat, extended native capture by slant range and class.

    Centres of the 6.25 cm cells are within 5.42 cm of the surface.
    Leave the 12.5 cm on either side of 6 km out of the comparison.
    Native hit Y is relative to the internal datum 90 m above sea level
    in the coordinate transform (world cell Y = native Y + 1440).
    """
    offset = np.asarray(eye, dtype=np.float64) * 16.0 - (0, 1440, 0)
    delta = hits[:, :3] + 0.5 - offset
    distance = np.sqrt(np.einsum("ij,ij->i", delta, delta)) / 16.0
    bands = np.searchsorted([5400, 5850, 6000, 6150, 6600, 8000], distance, side="right")
    # Low three bits encode a band. Nonzero high bits encode the
    # native contact. A zero byte is outside the comparable set.
    kinds = np.where(hits[:, 5] == 2, 2, np.where(hits[:, 3] > 0, 3, 1))
    valid = (hits[:, 5] != 0) & (np.abs(distance - 6000) > 0.125)
    return np.where(valid, bands + 8 * kinds, 0).astype(np.uint8)


GARDEN = ("before", "partial", "felled", "wall", "dug", "away", "return", "undo")


def garden_delta(row, previous, hits, image):
    record = (row.get("native") or {}).get("garden")
    if not record or record["phase"] != GARDEN[row["slot"]]:
        raise ValueError("Expected the native garden replay protocol")
    rgb = np.asarray(image.convert("RGB")).reshape((-1, 3))
    record["rgb_sha256"] = hashlib.sha256(rgb).hexdigest()
    if hits is not None and row["slot"] in range(1, 5):
        old, old_rgb = previous
        moved = np.any(old[:, :3] != hits[:, :3], axis=1)
        same = np.all(old == hits, axis=1) & (hits[:, 5] == 1)
        record["moved_hits"] = int(moved.sum())
        record["changed_receivers"] = int(np.count_nonzero(same & np.any(old_rgb != rgb, axis=1)))
    return hits, rgb


def check_garden(rows, *, audit=True):
    if len(rows) != len(GARDEN) or any(r["status"] != "ok" for r in rows):
        raise ValueError("Garden requires eight unobstructed native views")
    records = [row["native"]["garden"] for row in rows]
    if (records[0]["edits"] or rows[5]["eye"] == rows[0]["eye"]
            or any(r["eye"] != rows[0]["eye"] for r in rows[1:5])):
        raise ValueError("Expected an untouched garden, fixed edit cameras and a departure")
    for i in range(1, 5):
        record = records[i]
        if ((audit and not record["moved_hits"]) or record["edits"] <= records[i - 1]["edits"]
                or record["rgb_sha256"] == records[i - 1]["rgb_sha256"]):
            raise ValueError(f"No visible new geometry change at {GARDEN[i]}")
    light = [r["light"] for r in records]
    # LIGHT_PLACED and LIGHT_CAVITY in highland_edits.rs.
    if (not light[1]["crown_maps"] or light[1]["tops"] == light[2]["tops"]
            or not records[2]["released"] or not (light[3]["flags"] & 512)
            or not light[4]["excavated"] or not (light[4]["flags"] & 1024)):
        raise ValueError("Missing partial crown, release, placed shadow or excavation light")
    for a, b in ((4, 6), (0, 7)):
        for key, pair in (("eye", rows), ("hits", rows), ("edits", records),
                          ("light", records), ("rgb_sha256", records)):
            if key == "hits" and not audit:
                continue
            if pair[a][key] != pair[b][key]:
                raise ValueError(f"Garden {GARDEN[b]} changed {key} relative to {GARDEN[a]}")


def render(args):
    out = args.output.resolve()
    if not args.replay and args.earth is None:
        args.earth = True
    plan = garden = None
    if args.replay:
        manifest = json.loads(args.replay.with_name("run.json").read_text())
        garden = manifest.get("destruction")
        plan = list(replay(args.replay, garden))
        if len(plan) != manifest["requested"] or len({r[0] for r in plan}) != len(plan):
            raise SystemExit("Replay needs a complete survey with unique accepted slots")
        args.spawn = manifest["spawn"]
        if args.sun is None:
            args.sun = manifest.get("sun")
        if args.cloud_coverage is None:
            args.cloud_coverage = manifest.get("cloud_coverage")
        if args.overcast is None:
            args.overcast = manifest.get("overcast")
        if args.weather is None:
            args.weather = manifest.get("weather")
        if args.weather_phase is None and args.weather != "off":
            args.weather_phase = manifest.get("weather_phase")
        if args.weather_age is None and args.weather != "off" and manifest.get("weather") not in (None, "off"):
            # Initial frozen surveys always sampled two seconds after startup.
            args.weather_age = manifest.get("weather_age", 2)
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
    for option, value in (("--cloud-coverage", args.cloud_coverage), ("--overcast", args.overcast)):
        if value is not None:
            if not 0 <= value <= 1:
                raise SystemExit(f"{option} must be between 0 and 1")
            cmd.extend([option, str(value)])
    rows, accepted = [], set()
    seen = collections.deque(maxlen=64)
    env = {k: v for k, v in os.environ.items() if not k.startswith("FRONTIER_")}
    env.update(FRONTIER_FLYOVER_PIPE="1", FRONTIER_HIGHLANDS_SAVE="off")
    simulated = args.weather not in (None, "off")
    if simulated:
        if not args.earth or far != 6000:
            raise SystemExit("The frozen weather volume needs a local Earth survey")
        if args.weather_phase is None:
            args.weather_phase = 0.5
        if not 0 <= args.weather_phase <= 1:
            raise SystemExit("Weather phase must be between 0 and 1")
        if args.weather_age is None:
            args.weather_age = 148
        if args.weather_age < 0 or args.weather_age % 2:
            raise SystemExit("Weather age must be nonnegative and aligned to the two-second step")
        env["FRONTIER_SURVEY_WEATHER"] = args.weather
        env["FRONTIER_SURVEY_WEATHER_PHASE"] = str(args.weather_phase)
        env["FRONTIER_SURVEY_WEATHER_AGE"] = str(args.weather_age)
    elif args.weather_phase is not None or args.weather_age is not None:
        raise SystemExit("Select a simulated weather regime before setting its phase or age")
    sampling = getattr(args, "sampling", "native")
    audit = getattr(args, "hits", False)
    previous = None
    if garden is not None:
        if (garden != "garden-v1" or not args.earth or args.spawn or far != 6000
                or [slot for slot, _, _ in plan] != list(range(len(GARDEN)))
                or any(req != plan[0][2] for _, _, req in plan)):
            raise SystemExit("Use the eight garden-v1 slots with one local Earth anchor")
        env["FRONTIER_FLYOVER_GARDEN"] = "1"
        # Keep the native hit audit. A spatial average or a reconstructed
        # display pixel does not have a single authoritative hit.
        audit = audit or sampling == "native"
    if audit and sampling != "native":
        raise SystemExit("The hit audit requires the native sampler")
    horizon = getattr(args, "horizon", False)
    if horizon:
        if audit or far != 6000 or not args.earth:
            raise SystemExit("The horizon preview needs an unaudited local Earth view at 6 km")
        env["FRONTIER_EARTH_HORIZON"] = "1"
    if getattr(args, "meadow", False):
        if audit or far != 6000 or not args.earth or horizon or sampling.startswith("reference"):
            raise SystemExit("Incompatible meadow survey")
        env["FRONTIER_EVAL_MEADOW"] = "1"
    if args.wide_history:
        env["FRONTIER_EVAL_WIDE_HISTORY"] = "1"
    env["FRONTIER_SAMPLING"] = sampling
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
        cloud_coverage=args.cloud_coverage,
        overcast=args.overcast,
        weather=args.weather,
        weather_phase=args.weather_phase,
        weather_age=args.weather_age,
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
        display_sampling=sampling,
        history_limit_m=48 if args.wide_history else 32,
        integrated_meadow=getattr(args, 'meadow', False),
        native_hit_audit=audit,
        display_horizon=horizon,
    )
    if garden:
        meta["destruction"] = garden
    (out / "run.json").write_text(json.dumps(meta, indent=2))
    with (
        tempfile.TemporaryDirectory(dir=out) as tmp,
        (out / "engine.log").open("w") as log,
        (out / "frames.jsonl").open("w") as records,
    ):
        frame = Path(tmp) / "shot.png"
        hits = Path(tmp) / "shot.hits"
        if audit:
            env["FRONTIER_RANGE_HITS"] = str(hits)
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
                if garden and not row["captured"]:
                    raise ValueError(f"Garden camera obstructed at {GARDEN[slot]}")
                if row["captured"]:
                    if simulated:
                        state = row.get("native") or {}
                        forecast = state.get("forecast") or {}
                        t = 43200 + args.weather_age
                        if not state.get("condensate_texture_bytes") or forecast.get("times_s") != [t, t+2]:
                            raise SystemExit("The requested weather snapshots did not reach the native renderer")
                        if abs(forecast.get("fraction", -1) - args.weather_phase) > 1e-6:
                            raise SystemExit("The forecast used a different interpolation fraction")
                    if horizon and (row.get("native") or {}).get("horizon", "none") == "none":
                        raise SystemExit("The requested horizon preview did not run")
                    if (row.get("native") or {}).get("integrated_meadow", False) != getattr(args, "meadow", False):
                        raise SystemExit("Capture used a different meadow mode")
                    if (row.get("native") or {}).get("history_limit_m", 32) != meta["history_limit_m"]:
                        raise SystemExit("Capture used a different history limit")
                    if (row.get("native") or {}).get("sampling", "native") != sampling:
                        raise SystemExit("Capture used a different display sampler")
                    if sampling.startswith("reference") and (row.get("native") or {}).get("spatial_samples") != int(sampling[9:]):
                        raise SystemExit("Capture used a different spatial sample count")
                    if audit:
                        rays = native_hits(hits, width * height)
                        row["hits"] = digest_hits(rays)
                        hits.unlink()
                    with Image.open(frame) as im:
                        if im.size != (width, height):
                            raise SystemExit("Capture dimensions differ from request")
                        if garden:
                            previous = garden_delta(row, previous, rays if audit else None, im)
                        status, thumb = quality(im)
                        if status == "ok" and not args.keep_similar and any(
                            np.abs(t - thumb).mean() < 2 for t in seen
                        ):
                            status = "duplicate"
                        row["status"] = status
                        if status == "ok":
                            seen.append(thumb)
                            name = f"{slot:06d}.{args.format}"
                            if audit and far > 6000 and not (row.get("native") or {}).get("curved"):
                                tags = native_ranges(rays, row["eye"])
                                row["hits"]["ranges"] = f"{slot:06d}.ranges.npz"
                                np.savez_compressed(out / row["hits"]["ranges"],
                                                    tags=tags.reshape((height, width)))
                            if args.format == "jpg":
                                im.convert("RGB").save(
                                    out / name, quality=94, subsampling=0
                                )
                            else:
                                shutil.copyfile(frame, out / name)
                            row["file"] = name
                            accepted.add(slot)
                        elif plan is not None:
                            # Preserve a failed fixed view for diagnosis, without
                            # admitting it to the gallery or the paired scores.
                            row["rejected_file"] = f"rejected-{slot:06d}-{status}.png"
                            shutil.copyfile(frame, out / row["rejected_file"])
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
    if garden:
        check_garden(rows, audit=audit)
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
    if audit:
        checks = [row["native"]["audit"] for row in rows if row["status"] == "ok"]
        sampled = sum(sum(a["sampled"]) for a in checks)
        failures = sum(a["disagreements"] for a in checks)
        print(f"CPU checked {sampled} solid endpoints, {failures} disagreements")
        if failures:
            raise SystemExit("GPU hit differs from native source. See native.audit.examples in frames.jsonl.")
        rays = [a["rays"] for a in checks if a.get("rays")]
        if rays:
            complete = sum(r["complete"] for r in rays)
            prefixes = sum(r["prefixes"] for r in rays)
            cells = sum(r["cells"] for r in rays)
            failures = sum(r["disagreements"] for r in rays)
            print(f"CPU walked {complete} complete dry rays and {prefixes} prefixes "
                  f"({cells} cells), {failures} disagreements")
            if failures:
                raise SystemExit("Native DDA disagrees with the GPU. See native.audit.rays in frames.jsonl.")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("output", type=Path)
    parser.add_argument("--binary", type=Path, help="Use a saved local launcher for comparisons")
    parser.add_argument("--wide-history", action="store_true")
    parser.add_argument("--meadow", action="store_true")
    parser.add_argument("--sampling", choices=("native", "temporal1", "temporal2", "temporal3", "stable", "fast", "adaptive", "checker", "flight",
                                               "reference4", "reference16", "reference64", "reference256"), default="native")
    parser.add_argument("--hits", action="store_true", help="record per-view native first-hit hashes")
    parser.add_argument(
        "--spawn",
        action="store_true",
        help="Include the random-play watershed near the spawn region",
    )
    parser.add_argument("--seed", type=int, default=68)
    parser.add_argument("--earth", action=argparse.BooleanOptionalAction, default=None,
                        help="Default to Earth for new surveys, inherit generator on replay")
    parser.add_argument("--sun", type=float, nargs=2, metavar=("AZIMUTH","ELEVATION"),
                        help="Fixed sun angles in degrees, inherited on replay")
    parser.add_argument("--cloud-coverage", type=float)
    parser.add_argument("--overcast", type=float)
    parser.add_argument("--weather", choices=("off", "clear", "dynamic", "rain", "convective"))
    parser.add_argument("--weather-phase", type=float)
    parser.add_argument("--weather-age", type=int)
    parser.add_argument("--far",type=int,help="Earth survey range in metres, inherited on replay")
    parser.add_argument("--close", action="store_true",
                        help="Permit replayed field cameras down to half a metre above the ground")
    parser.add_argument("--keep-similar", action="store_true",
                        help="Keep visually similar views for unbiased regional surveys")
    parser.add_argument("--horizon", action="store_true")
    parser.add_argument("--per-seed", type=int, default=3)
    parser.add_argument("--count", type=int, default=12)
    parser.add_argument(
        "--replay",
        type=Path,
        help="frames.jsonl to reproduce at exact world coordinates",
    )
    parser.add_argument(
        "--width", type=int, choices=(320, 640, 960, 1280, 1920), default=640
    )
    parser.add_argument("--format", choices=("jpg", "png"), default="jpg")
    args = parser.parse_args()
    from eval_lock import acquire
    acquire()
    render(args)
