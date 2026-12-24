"""Scout new Earth regions and write a camera plan for flyover.py --replay."""
import argparse
import io
import json
import math
import os
from pathlib import Path
import subprocess

import numpy as np

ROOT = Path(__file__).resolve().parents[1]
BIN = ROOT / "target/release/examples"


def survey(binary, *args, points=None):
    return subprocess.check_output(
        [binary, *map(str, args)], text=True, input=points,
        env=dict(os.environ, FRONTIER_EARTH="1"),
    )


def landscapes(data):
    # These are continuous survey rankings. No labels enter world generation.
    _, _, _, h, heat, wet, rock, vent, ice, flow = data.T
    low = (h > 15) & (h < 270)
    shore = abs(h) < 10
    warm = np.clip(heat - 0.00125 * np.maximum(0, h - 20), 0, 1)
    mid = (h > 120) & (h < 730)
    # Scout likely weathering regimes, then check actual relief along the
    # sightline. None of these ranks can add or move a landmark.
    return {
        "karst": np.minimum(heat, wet) * mid * (1 - rock),
        "scarp": (1 - wet) * heat * mid * (1 - rock),
        "shoal": heat * (1 - rock) * (1 - flow) * (h > -12) * (h < 0),
        "sound": (1 - heat) * flow * (1 - rock) * (h < 0) * (h > -120),
        "bowl": rock * (h > -35) * (h < 210) * (1 - vent),
        "mineral": vent * (h < 0) * (h > -25),
        "volcanic": rock * shore * (1 - flow) * (1 - vent),
        "ice": ice * (h > 500) * (1 - heat * 0.6),
        "groves": (1 - abs(warm - 0.47)) * wet * low,
        "tundra": (1 - warm) * wet * low * (1 - ice),
        "estuary": flow * shore * (1 - vent),
        "dunes": (1 - wet) * heat * low * (1 - flow),
        "rainforest": warm * wet * low,
        "steppe": (1 - heat) * (1 - wet) * low * (1 - ice),
        "divide": h / 3000,
        "bloom": (1 - abs(warm - 0.42)) * (1 - abs(wet - 0.48)) * low,
        "islands": (1 - rock) * (1 - flow) * shore * warm,
    }


def shortlist(data, scores, count):
    seen = set()
    for i in np.argsort(-scores, kind="stable"):
        if scores[i] <= 0 or len(seen) >= count:
            return
        if data[i, 0] not in seen:
            seen.add(data[i, 0])
            yield data[i, :4]


def poses(candidates, reference):
    # Survey nearby ridges and the approach from twelve different bearings.
    rays = []
    sites = []
    for label, (seed, x, z, h) in candidates:
        d = 520 if label in ("mineral", "volcanic") else 1650 if h > 480 else 920
        for az in range(0, 360, 30):
            u, v = math.sin(math.radians(az)) * d, math.cos(math.radians(az)) * d
            sites.append((label, int(seed), x - u, z - v, max(0, h), d, az))
            rays.extend(f"{int(seed)} {x + u*t} {z + v*t}\n"
                        for t in (-1, -.6, -.3, .45, 1, 2))
    if not sites:
        return
    def heights(binary, lines):
        txt = survey(binary, points="".join(lines))
        return np.loadtxt(io.StringIO(txt), delimiter=",", skiprows=1, usecols=3)
    ground = heights(BIN / "climate_survey", rays).reshape(-1, 6)
    if reference:
        ground[:, 0] = np.maximum(ground[:, 0], heights(reference, rays[::6]))
    for site, (front, near, mid, *back) in zip(sites, ground):
        label, seed, x, z, h, d, az = site
        incline = {"mineral": .69, "shoal": .57, "bowl": .53, "dunes": .35}.get(label, .25)
        y = max(h + d * incline,
                max(0, front) + 105, h + (near + 50 - h)/.6, h + (mid + 26 - h)/.3)
        pitch = math.degrees(math.atan2(y - h, d))
        if y > 3500 or pitch > 54:
            continue
        score = min(max(back), 950) * .31 - y + h + 80 * (front < 0)
        if label == "bowl":
            # A concavity needs banks on both sides of the centre.
            rim = min(max(front, near, mid), max(back)) - h
            if rim < 65:
                continue
            score += 1.6 * rim
        elif label == "shoal":
            score += 240 * (min(back) < -20 < max(back))
        elif label == "sound":
            score += .45 * max(back) + 150 * (near < 0)
        yield score, dict(seed=seed, eye=[x, round(y, 2), z], group=label,
                          request=[seed, x, z, 500, az, pitch], status="ok")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("output", type=Path)
    parser.add_argument("--seed", type=int, default=680)
    parser.add_argument("--regions", type=int, default=64)
    parser.add_argument("--views", type=int, default=2, help="Views per landscape type")
    parser.add_argument("--reference", type=Path, help="Older climate_survey to check clearance")
    parser.add_argument("--catalog", type=Path, help="Existing earth_prospect CSV")
    parser.add_argument("--width", type=int, default=960, choices=(320,640,960,1280,1920))
    args = parser.parse_args()
    if args.views < 1 or args.regions < 1:
        parser.error("views and regions must be positive")
    csv = args.catalog or io.StringIO(survey(BIN / "earth_prospect", args.seed, args.regions))
    data = np.loadtxt(csv, delimiter=",", skiprows=1, ndmin=2)
    groups = landscapes(data)
    candidates = [(name, row) for name, score in groups.items()
                  for row in shortlist(data, score, args.views * 3)]
    ranked = sorted(poses(candidates, args.reference), key=lambda pair: -pair[0])
    rows = []
    for group in groups:
        used = set()
        for _, pose in ranked:
            seed = pose["seed"]
            if pose["group"] == group and seed not in used:
                used.add(seed)
                rows.append(dict(pose, slot=len(rows)))
                if len(used) == args.views:
                    break
    if not rows:
        parser.error("No suitable views found")
    args.output.mkdir(parents=True, exist_ok=False)
    (args.output / "frames.jsonl").write_text("".join(json.dumps(r)+"\n" for r in rows))
    (args.output / "run.json").write_text(json.dumps(dict(
        earth=True, spawn=False, width=args.width, format="jpg", requested=len(rows),
        master_seed=args.seed, per_seed=1)))
    print(f"{len(rows)} views selected. Replay {args.output / 'frames.jsonl'}")


if __name__ == "__main__":
    main()
