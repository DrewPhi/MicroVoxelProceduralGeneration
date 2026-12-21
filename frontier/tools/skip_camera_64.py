"""Decompose follow-camera cost using a diagnostic build with skip-camera-replay.

Replay the two measured eye paths with each physics mode in the same executable.
The live water state, stone and wakes still move, even when the camera is locked.
"""
import argparse
import json
import os
from pathlib import Path
import shutil
import subprocess

from compare_64 import evaluate
from phase0 import ROOT, digest, require
from physics_routes_64 import command, summarize
from report_routes_64 import summarize as compact


def outcome(t):
    return {k: v for k, v in t["result"].items() if not k.startswith("rigid_")}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for field in ("output", "diagnostic", "measured"):
        parser.add_argument(field, type=Path)
    parser.add_argument("--height", type=int, choices=(720, 1080), default=1080)
    parser.add_argument("--pairs", type=int, default=10)
    args = parser.parse_args()
    require(args.pairs > 0, "expected paired repeats")
    root = args.output.resolve()
    root.mkdir(parents=True, exist_ok=False)
    exe = args.diagnostic.resolve()
    h = args.height
    key = f"flat-{h}"
    measured = json.loads((args.measured / "routes.json").read_text())
    reference = measured["routes"][key]["pairs"][0]
    require(measured["physics64"] == [False, True], "expected a production A/B run")
    require(reference[0]["trajectory"] != reference[1]["trajectory"], "identical reference views")
    report = dict(diagnostic=digest(exe), original=measured["sha256"], routes={})
    for side in (0, 1):
        raw = args.measured / f"{key}-0-{side}" / "run.json"
        frames = json.loads(raw.read_text())["frame_observations"]["frames"]
        require(len(frames) == 270, "incomplete path")
        (root / f"eyes-{side}").write_text("".join(
            " ".join(map(str, t["eye"])) + "\n" for t in frames))
    rows = []
    for i in range(args.pairs):
        row = {}
        # Reverse the order each round, alternating which mode goes first.
        order = [(0, 0), (1, 0), (1, 1), (0, 1)]
        if i % 2:
            order.reverse()
        if i % 4 >= 2:
            order = order[2:] + order[:2]
        for physics, camera in order:
            directory = root / f"{key}-{i}-p{physics}-c{camera}"
            print(directory.name, flush=True)
            require(shutil.disk_usage(root).free > 2 * 1024**3, "below 2 GiB")
            directory.mkdir()
            require(digest(exe) == report["diagnostic"], "diagnostic binary changed")
            cmd, count, hz = command("flat", directory, h)
            env = {k: v for k, v in os.environ.items() if not k.startswith("FRONTIER_")}
            env.update(PHYSICS_BENCH_BIN=str(exe), FRONTIER_PHYSICS_64=str(physics),
                       FRONTIER_SKIP_EYES=str(root / f"eyes-{camera}"))
            log = directory / "run.log"
            with log.open("w") as out:
                subprocess.run(cmd, check=True, cwd=ROOT, env=env, stdout=out,
                               stderr=subprocess.STDOUT, timeout=180)
            data = json.loads((directory / "run.json").read_text())
            t = summarize("flat", data, log.read_text(), h, count, hz)
            require(t["identity"] == reference[physics]["identity"], "changed setup")
            require(t["trajectory"] == reference[camera]["trajectory"], "eye diverged")
            require(outcome(t) == outcome(reference[physics]), "unexpected throw outcome")
            row[physics, camera] = t
        rows.append(row)
        for fixed in (0, 1):
            for name, keys in [(f"camera-with-physics-{fixed}", [(fixed, 0), (fixed, 1)]),
                               (f"physics-with-camera-{fixed}", [(0, fixed), (1, fixed)])]:
                pairs = [[r[key] for key in keys] for r in rows]
                report["routes"][name] = compact(dict(pairs=pairs, timing=evaluate(pairs)))
        (root / "isolation.json").write_text(json.dumps(report, separators=(",", ":"),
                                                        allow_nan=False) + "\n")


if __name__ == "__main__":
    main()
