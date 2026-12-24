"""Offline coordinate search on disjoint seed regions. Never edits the game."""
import argparse
import os
from pathlib import Path
import shutil
import subprocess
import tempfile

import numpy as np

from earth_relief import center, metrics, points, score

WORLD = Path(__file__).resolve().parents[1] / "world"
KNOBS = ("ACTIVITY_BIAS", "DECAY", "HILL_FRACTION", "RESIDUAL", "FILL")


def fetch_references(folder):
    """Cache six fixed Mapzen Terrarium samples on the survey's 100 m grid."""
    import math
    from urllib.request import urlopen
    from PIL import Image

    # Kansas, Iowa, Kentucky, Vermont, Colorado and Austria respectively.
    tiles = [(452, 785), (494, 759), (542, 792), (609, 743), (418, 781), (1094, 718)]
    folder.mkdir(parents=True, exist_ok=True)
    for i, (x, y) in enumerate(tiles):
        path = folder / f"ref{i}.npz"
        if path.exists():
            continue
        url = f"https://s3.amazonaws.com/elevation-tiles-prod/terrarium/11/{x}/{y}.png"
        with urlopen(url, timeout=30) as response:
            rgb = np.asarray(Image.open(response).convert("RGB"), float)[::-1]
        terrain = rgb[..., 0] * 256 + rgb[..., 1] + rgb[..., 2] / 256 - 32768
        lat = math.atan(math.sinh(math.pi * (1 - 2 * (y + .5) / 2048)))
        spacing = 40075016.69 * math.cos(lat) / (2048 * 256)
        samples = 127.5 + np.arange(-5000, 5001, 100) / spacing

        def interpolate(image):
            return np.array([np.interp(samples, np.arange(256), row) for row in image])

        h = interpolate(interpolate(terrain).T).T
        np.savez_compressed(path, h=h, url=url)


def compile_probe(tmp):
    # Each process evaluates one parameter vector. The first-use caches in
    # drainage and highlands therefore always belong to the current vector.
    src = tmp / "src"
    shutil.copytree(WORLD / "src", src)
    path = src / "earth.rs"
    lines = path.read_text().splitlines()
    for key in KNOBS:
        # Instrument only the temporary survey crate. No runtime environment
        # variables, mutable controls or fitting branches in the actual game.
        i, = [i for i, line in enumerate(lines) if line.startswith(f"const {key}: f64 = ")]
        lines[i] = f'static {key}: std::sync::LazyLock<f64> = std::sync::LazyLock::new(|| std::env::var("{key}").unwrap().parse().unwrap());'
        for j in range(i + 1, len(lines)):
            lines[j] = lines[j].replace(key, f"(*{key})")
    path.write_text("\n".join(lines))
    path = src / "drainage.rs"
    path.write_text(path.read_text().replace("super::FILL", "(*super::FILL)"))
    lib = tmp / "libfrontier_world.rlib"
    cmd = ["rustc", "--edition", "2021", "-O"]
    subprocess.run(cmd + ["--crate-type", "rlib", "--crate-name", "frontier_world",
                          src / "lib.rs", "-o", lib], check=True)
    binary = tmp / "survey"
    subprocess.run(cmd + [WORLD / "examples/climate_survey.rs", "--extern",
                          f"frontier_world={lib}", "-o", binary], check=True)
    return binary


def search(binary, refs, count):
    inputs = "".join(points(center(i, "earth-training1"), 500) for i in range(count))

    def evaluate(params):
        env = dict(os.environ, FRONTIER_EARTH="1", **dict(zip(KNOBS, map(str, params))))
        raw = subprocess.check_output([binary], input=inputs, text=True, env=env)
        h = np.array([float(row.split(",")[3]) for row in raw.splitlines()[1:]])
        loss, errors = score(metrics(h.reshape(count, 11, 11)), refs)
        print(f"{loss:.5f}", params, np.round(errors, 4), flush=True)
        return loss

    seeds = [[.03, 1.65, .085, .005, .8], [-.1, 2, .05, .002, .8],
             [-.18, 2.5, .045, .003, .8], [-.05, 3, .03, .002, .8],
             [-.15, 3.5, .025, .001, .95]]
    best, params = min((evaluate(t), t) for t in seeds)
    for j, step in enumerate([.085, 1.15, .018, .001, .25, .035]):
        j %= len(KNOBS)
        start = params.copy()
        for direction in (-1, 1):
            t = start.copy()
            t[j] = round(start[j] + direction * step, 5)
            if (j and t[j] <= 0) or t[4] > 1:
                continue
            loss = evaluate(t)
            if loss < best:
                best, params = loss, t
    print("Best", best, dict(zip(KNOBS, params)))


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("references", type=Path, help="Directory with ref0.npz through ref5.npz")
    parser.add_argument("--count", type=int, default=96)
    parser.add_argument("--fetch", action="store_true", help="Download any missing Mapzen grids")
    args = parser.parse_args()
    if args.fetch:
        fetch_references(args.references)
    refs = [metrics(np.load(args.references / f"ref{i}.npz")["h"]) for i in range(6)]
    with tempfile.TemporaryDirectory() as tmp:
        search(compile_probe(Path(tmp)), refs, args.count)
