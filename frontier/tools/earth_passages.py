"""Measure roofed air and scout cameras shared by two Earth builds.

Works on signed controls from earth_sections.rs. The flood fill counts
columns on the 64 m lattice. Native accessibility is a separate check.
"""

import argparse
import json
import math
from pathlib import Path

import numpy as np


def load(path, width):
    if not 8 <= width <= 256:
        raise ValueError("Section width must be between 8 and 256")
    size = path.stat().st_size
    if not size or size % (width * width * 50 * 2):
        raise ValueError(f"{path} does not contain complete {width} x {width} sections")
    return np.memmap(path, mode="r", dtype="<i2").reshape(-1, width, width, 50)


def spread(a):
    """One face step, no wrap at region borders."""
    b = np.zeros_like(a)
    for axis in range(3):
        part = np.swapaxes(a, 0, axis)
        out = np.swapaxes(b, 0, axis)
        out[1:] |= part[:-1]
        out[:-1] |= part[1:]
    return b


def passage(d):
    # Empty knots need to be below resistant roof. Treat uncertain rock
    # at any height as a barrier when testing a direct line to the sky.
    clear = d <= -48
    sky = np.logical_and.accumulate(clear[:, :, ::-1], axis=2)[:, :, ::-1]
    roof = np.maximum.accumulate(d[:, :, ::-1], axis=2)[:, :, ::-1] >= 48
    cave = roof & clear
    # Count steps through air. The border of a sampled region never
    # serves as a shortcut to the surface.
    distance = np.full(d.shape, -1, np.int32)
    distance[sky] = 0
    frontier = sky
    i = 0
    while frontier.any():
        i += 1
        frontier = spread(frontier) & clear & (distance < 0)
        distance[frontier] = i
    return sky, cave, distance


def stats(sections):
    totals = []
    for d in sections:
        _, cave, distance = passage(d)
        exposed = cave & (distance > 0)
        deep = exposed & (distance >= 3)
        totals.append(
            [
                np.count_nonzero(a)
                for a in (
                    (d >= 48).any(axis=2),
                    cave.any(axis=2),
                    exposed.any(axis=2),
                    deep.any(axis=2),
                    (exposed[:, :, 1:] & exposed[:, :, :-1]).any(axis=2),
                )
            ]
        )
    totals = np.asarray(totals)
    print("regions", len(totals), "sampled columns", np.prod(sections.shape[:-1]))
    for i, key in enumerate(["rock", "roofed", "open", "three steps", "two levels"]):
        print(
            f"{key:12} {totals[:, i].sum():7} columns in {np.count_nonzero(totals[:, i])} regions"
        )
    return totals


def openings(d, center, previous=None):
    """Find straight approaches to portals. Score clear roof and side spans."""
    seed, cx, cz = map(int, center)
    half = len(d) // 2
    sky, cave, dist = passage(d)
    outside = sky
    if previous is not None:
        outside = (
            sky
            & np.logical_and.accumulate(previous[:, :, ::-1] <= -48, axis=2)[:, :, ::-1]
        )
    n = len(d)
    for j, i, k in np.argwhere(cave & (dist == 1)).tolist():
        if not (4 <= i < n - 4 and 4 <= j < n - 4 and k + 5 < d.shape[-1]):
            continue
        for dx, dz in ((-1, 0), (1, 0), (0, -1), (0, 1)):

            def row(t):
                return j + t * dz, i + t * dx

            if not sky[row(1)][k] or d[row(-1)][k] > -48:
                continue
            # Do not aim through a blocking rib. The entrance and the
            # nearest passage knot must be well inside the empty phase.
            if not outside[row(2)][k] or not outside[row(1)][k]:
                continue
            if k > 0 and d[row(2)][k - 1] > -8:
                continue
            height = sum(d[row(0)][h] < -40 for h in [k - 1, k + 1] if h >= 0)
            thick = np.count_nonzero(d[row(0)][k + 1 : k + 5] > 40)
            width = sum(d[j + t * dx, i - t * dz, k] < -45 for t in (-1, 1))
            deep = 1
            through = False
            for r in range(1, 5):
                if d[row(-r)][k] > -48:
                    break
                if sky[row(-r)][k]:
                    through = True
                    break
                deep += 1
            if not through and deep == 1:
                continue
            size = min(1.0, float(min(-d[row(t)][k] for t in (-1, 0, 1))) / 190.0)
            score = (
                1.4 * height
                + width
                + 0.7 * deep
                + 1.4 * through
                + 1.75 * size
                + 0.42 * thick
            )
            x, y, z = (cx + i - half) * 64, 26 + k * 64, (cz + j - half) * 64
            site = [x, y, z]
            eye = [x + 128 * dx, y + 15, z + 128 * dz]
            inside = [x - 64 * dx, y, z - 64 * dz]
            az = math.degrees(math.atan2(-dx, -dz)) % 360
            yield dict(
                name="Arch" if through else "Cavern",
                seed=seed,
                eye=eye,
                site=site,
                inside=inside,
                direction=[dx, dz],
                depth=deep,
                score=score,
                request=[seed, eye[0], eye[2], 180, az, 6.68, eye[1]],
                status="ok",
            )


def scout(centres, data, old, out, limit):
    if centres.shape != (len(data), 3) or (old is not None and old.shape != data.shape):
        raise ValueError(
            "Use matching section files and one row of seed x z per region"
        )
    options = []
    for i, (xyz, d) in enumerate(zip(centres, data, strict=True)):
        options.extend(openings(d, xyz, None if old is None else old[i]))
    out.mkdir(parents=True, exist_ok=False)
    selected = []
    for r in sorted(options, key=lambda r: -r["score"]):
        same = [s for s in selected if s["seed"] == r["seed"]]
        if len(same) >= 3 or any(math.dist(s["site"], r["site"]) < 440 for s in same):
            continue
        selected.append(dict(r, slot=len(selected)))
        if len(selected) == limit:
            break
    (out / "frames.jsonl").write_text("".join(json.dumps(r) + "\n" for r in selected))
    (out / "run.json").write_text(
        json.dumps(
            dict(
                earth=True,
                spawn=False,
                width=960,
                format="jpg",
                requested=len(selected),
                master_seed=68,
                per_seed=1,
                sun=[288, 26],
            )
        )
    )
    print("Cameras", len(selected), "candidates", len(options))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("inputs", type=Path, nargs="+")
    parser.add_argument("--width", type=int, default=64)
    parser.add_argument(
        "--scout", type=Path, help="Write a replay survey of open cave mouths"
    )
    parser.add_argument("--regions", type=Path, help="Input of earth_sections.rs")
    parser.add_argument(
        "--before", type=Path, help="Check camera clearance in a second volume"
    )
    parser.add_argument("--limit", type=int, default=48)
    args = parser.parse_args()
    if not args.scout and (args.before or args.regions):
        parser.error("--before and --regions apply only to --scout")
    if args.scout:
        if len(args.inputs) != 1 or not args.regions or args.limit < 1:
            parser.error("Give a single input, its --regions list and a positive limit")
        scout(
            np.loadtxt(args.regions, dtype=np.int64, ndmin=2),
            load(args.inputs[0], args.width),
            load(args.before, args.width) if args.before else None,
            args.scout,
            args.limit,
        )
        return
    for path in args.inputs:
        print(path)
        data = load(path, args.width)
        stats(data)


if __name__ == "__main__":
    main()
