"""Measure Earth rock envelopes on fixed 6.144 km transects, without a GPU."""
import argparse
import csv
import io
import math
import os
import subprocess
from pathlib import Path

import numpy as np

REGIONS = (
    (3278674121, -28915.14145912837, 1584.3308759041033),
    (2471023367, -693.074137073228, -11134.498533585818),
    (351464525, -14856.584735143428, 990.7142356298787),
    (3254563416, -6418.626902664927, 48680.71041383287),
)


# Survey strips along the chords of twelve lowland drainage paths.
# These seeds were selected using the first graph, not sampled uniformly.
REACHES = (
    (4189724760, 35214.15385, 66036.30769, 38836.30769, 70101.53846),
    (1498875883, -30289.84615, -24504.0, -24937.23077, -23706.46154),
    (1146346092, 9868.92308, -31370.46154, 4505.23077, -32324.30769),
    (843273752, 30299.69231, -34776.0, 33327.38462, -30704.61538),
    (4156753126, -22116.30769, 70778.46154, -22996.30769, 75621.53846),
    (1261746811, 28564.30769, -27289.23077, 25601.84615, -23656.0),
    (2954621949, -18362.46154, 28742.76923, -13878.76923, 27584.61538),
    (2160805648, -26760.0, 616.0, -31297.84615, 138.46154),
    (4255668028, 7784.0, 70801.84615, 12302.15385, 70277.53846),
    (3340123374, -3030.76923, 40575.38462, 545.84615, 37845.53846),
    (2325663818, 40083.07692, 7808.61538, 35780.30769, 9100.92308),
    (2177291465, 37974.76923, 3.07692, 34390.76923, -2704.61538),
)


def elevations(binary, coords):
    output = subprocess.check_output([binary], input=coords, text=True,
                                     env=dict(os.environ, FRONTIER_EARTH="1"))
    return np.array([float(row["height_m"]) for row in csv.DictReader(io.StringIO(output))])


def lowlands(binary):
    print("seed,below_sea_level_percent")
    for seed, x, z, end_x, end_z in REACHES:
        angle = math.atan2(end_x - x, end_z - z)
        u, v = math.sin(angle), math.cos(angle)
        coords = "".join(
            f"{seed} {x+j*128*u+k*64*v} {z+j*128*v-k*64*u}\n"
            for j in range(1, 21) for k in range(-15, 16)
        )
        grid = elevations(binary, coords).reshape(20, 31)
        print(seed, f"{100 * np.mean(grid < 0):.3f}", sep=",")


def measure(grid):
    def change(step):
        diff = np.concatenate([(grid[step:] - grid[:-step]).ravel(),
                               (grid[:, step:] - grid[:, :-step]).ravel()])
        return np.percentile(abs(diff), 90)

    short, long = change(2), change(16)
    return (np.percentile(grid, 95) - np.percentile(grid, 5),
            short, change(8), long, change(32), short / long if long else np.nan)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--binary", type=Path, default=Path("target/release/examples/climate_survey"))
    parser.add_argument("--region", type=float, nargs=3, action="append", metavar=("SEED", "X", "Z"))
    parser.add_argument("--lowlands", action="store_true", help="measure the twelve drainage strips")
    args = parser.parse_args()
    if args.lowlands:
        return lowlands(args.binary)
    print("seed,relief_m,d128,d512,d1024,d2048,ratio")
    for seed, x, z in args.region or REGIONS:
        coords = "".join(f"{int(seed)} {x+i*64} {z+j*64}\n"
                         for j in range(-48, 49) for i in range(-48, 49))
        grid = elevations(args.binary, coords).reshape(97, 97).clip(min=0)
        print(int(seed), *(f"{v:.4f}" for v in measure(grid)), sep=",")


if __name__ == "__main__":
    main()
