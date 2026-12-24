"""Survey unselected 10 km regions and compare terrain distributions."""
import argparse
import csv
import os
from pathlib import Path
import random
import subprocess

import numpy as np


def center(index, stream="unfiltered-earth68-v1"):
    rng = random.Random(f"{stream}/{index}")
    return rng.getrandbits(32), rng.randint(-60000, 60000), rng.randint(-60000, 60000)


def points(region, half=5000):
    seed, x, z = region
    offsets = range(-half, half + 1, 100)
    return "".join(f"{seed} {x+a} {z+b}\n" for b in offsets for a in offsets)


def metrics(h):
    """Return slopes, 1 km ranges, elevations and gentle 500 m block flags."""
    # 100 m sample spacing. Average opposing edge gradients and omit
    # coastal cells from the slope calculation to avoid seafloor bias.
    a, b = h[..., :-1, :-1], h[..., :-1, 1:]
    c, d = h[..., 1:, :-1], h[..., 1:, 1:]
    e = (a + b + c + d) / 4
    dry = np.minimum.reduce([a, b, c, d]) > 0
    slope = np.degrees(np.arctan(np.hypot(b + d - a - c, c + d - a - b) / 200))
    windows = np.lib.stride_tricks.sliding_window_view(h, (11, 11), axis=(-2, -1))
    blocks = windows[..., ::10, ::10, :, :]
    full = blocks.min((-1, -2)) > 0
    relief = np.ptp(blocks, axis=(-1, -2))[full]
    n, m = slope.shape[-2:]
    gentle = (dry & (slope < 8)).reshape(-1, n // 5, 5, m // 5, 5).all((2, 4))
    return slope[dry], relief, e[e > 0], gentle.ravel().astype(float)


def score(samples, refs):
    # Approximate 1D Wasserstein distances at uniform quantiles. The six
    # reference weights describe a desired mix, not global frequencies.
    q = (np.arange(200) + 0.5) / 200
    counts = [150, 150, 250, 200, 150, 100]
    errors = []
    for i, (values, scale) in enumerate(zip(samples, [10, 200, 1000, 1])):
        if not len(values):
            return float("inf"), []
        target = np.concatenate([
            np.quantile(r[i], (np.arange(n) + .5) / n)
            for r, n in zip(refs, counts, strict=True)
        ])
        distance = np.abs(np.quantile(values, q) - np.quantile(target, q)).mean()
        errors.append(float(distance / scale))
    return np.dot(errors, [.35, .3, .1, .25]), errors


def survey(binary, out, count, stream):
    out.mkdir(parents=True, exist_ok=False)
    with (out / "regions.csv").open("w", newline="") as f:
        w = csv.writer(f)
        w.writerow(["region", "seed", "x", "z", "land_km2", "median_slope_deg",
                    "flat_pct", "peak_m", "dry_squares", "under30m"])
        for i in range(count):
            region = center(i, stream)
            raw = subprocess.check_output(
                [binary], input=points(region), text=True,
                env=dict(os.environ, FRONTIER_EARTH="1"),
            )
            records = csv.DictReader(raw.splitlines())
            h = np.array([float(r["height_m"]) for r in records]).reshape(101, 101)
            np.savez_compressed(out / f"{i:02}-100.npz", h=h, seed=region[0],
                                x=region[1], z=region[2])
            s, r, e, _ = metrics(h)
            row = [i, *region, len(e) / 100, np.median(s) if s.size else None,
                   100 * (s < 3).mean() if s.size else None, h.max(), len(r), sum(r < 30)]
            w.writerow(row)
            print(*row, flush=True)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("output", type=Path)
    parser.add_argument("--binary", default="target/release/examples/climate_survey")
    parser.add_argument("--count", type=int, default=36)
    parser.add_argument("--stream", default="unfiltered-earth68-v1")
    args = parser.parse_args()
    survey(args.binary, args.output, args.count, args.stream)
