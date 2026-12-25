"""Capture fixed Earth ground plots and flyovers sequentially with the game."""
import argparse
import os
from pathlib import Path
import subprocess

ROOT = Path(__file__).resolve().parents[1]
POSES = {
    "bloom": "--seed 3744885251 --eye 11150,6.15,19104 --target 11219.840115,-9.493448,19173.840115",
    "lupine": "--seed 405369648 --eye 38093,133.21,-38881 --target 38162.840115,117.566552,-38811.159885",
    "poppy": "--seed 2715813613 --eye -6829,126.96,-36959 --target -6759.159885,111.316552,-36889.159885",
    "meadow": "--seed 3387087919 --eye -13648,445.46,-3587 --target -13578.159885,429.816552,-3517.159885",
    "swath": "--seed 2715813613 --eye -6829,147.96,-36959 --target -6764.914362,105.698174,-36894.914362",
    "river": "--seed 320298054 --eye 38236.475431,637.2,72784.199892 --target 38258.766728,586.385115,72701.007669",
    "aerial": "--seed 320298054 --eye 58080.692564,586.76,65281 --target 58163.868163,558.907557,65232.978537",
    "autumn": "--seed 3685010356 --eye 10816.050662,1557.24,35796.014996 --target 10791.192947,1529.387557,35888.785328",
    "forest": "--seed 1718846597 --eye -33306,92.21,-40607 --target -33238.750149,61.308301,-40539.750149"
}
DEFAULTS = """--preset eroded --native-detail --vegetation off --voxel-size 0.0625 --width 960 --height 540 --render-scale 1 --msaa 1 --naadf off --voxel-filter off --native-shading-filter off --weather off  --sun-azimuth 298 --sun-elevation 24"""


def capture(args):
    out = args.out.resolve()
    out.mkdir(parents=True, exist_ok=True)
    env = {k: v for k, v in os.environ.items() if not k.startswith("FRONTIER_")}
    env.update(FRONTIER_EARTH="1", FRONTIER_HIGHLANDS="1", FRONTIER_PHYSICS_64="1",
               FRONTIER_OCEAN="1", FRONTIER_WATER_PHYSICAL="1", FRONTIER_HIGHLANDS_SAVE="off")
    if args.frames:
        env.update(FRONTIER_RANGE_BENCH=str(args.frames), FRONTIER_RANGE_STEP_M="0.1")
    for name, pose in POSES.items():
        prefix = out / name
        print(prefix, flush=True)
        if args.audit:
            env["FRONTIER_RANGE_HITS"] = str(prefix.with_suffix(".bin"))
        with prefix.with_suffix(".log").open("w") as log:
            subprocess.run([args.binary.resolve(), *DEFAULTS.split(), *pose.split(),
                            "--capture-far", "6000", "--capture", prefix.with_suffix(".png")],
                           cwd=ROOT, check=True, stdout=log, stderr=subprocess.STDOUT, env=env)
        if args.audit:
            subprocess.run([ROOT / "target/release/examples/cover_survey", "hits",
                            pose.split()[1], prefix.with_suffix(".bin")], cwd=ROOT,
                           env=env, check=True)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--out", type=Path, default=ROOT / "output/flora/survey")
    parser.add_argument("--binary", type=Path, default=ROOT / "target/release/frontier")
    parser.add_argument("--frames", type=int, default=0)
    parser.add_argument("--audit", action="store_true", help="Requires the cover_survey example")
    args = parser.parse_args()
    from eval_lock import acquire
    acquire()
    capture(args)
