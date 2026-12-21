"""Matched native frame-clock experiments. Never certifies interactive physics."""
import argparse
import json
import math
import random
import shutil
from pathlib import Path
from statistics import median

from phase0 import SCENES, digest, run

LIMITS = {"frame_p50": 2, "frame_p95": 3, "frame_p99": 5,
          "gpu_p50": 2, "gpu_p95": 3, "peak_rss": 5}


def paired(changes):
    rng = random.Random(6400)
    samples = sorted(median(rng.choices(changes, k=len(changes))) for _ in range(10000))
    return median(changes), samples[9499]


def evaluate(pairs):
    result = {}
    identity = pairs[0][0]["identity"]
    if any(t["identity"] != identity for pair in pairs for t in pair):
        raise ValueError("Workload, adapter or route changed")
    for metric, limit in LIMITS.items():
        if any(not math.isfinite(t[metric]) or t[metric] <= 0 for p in pairs for t in p):
            raise ValueError(f"Missing or invalid {metric}")
        delta, upper = paired([100 * (b[metric] / a[metric] - 1) for a, b in pairs])
        result[metric] = dict(median_pct=delta, upper95_pct=upper,
                              within=delta <= (5 if metric == "peak_rss" else 0) and upper <= limit)
    result["hitches"] = sum(b["hitches"] - a["hitches"] for a, b in pairs)
    result["within"] = result["hitches"] <= 0 and all(result[k]["within"] for k in LIMITS)
    result["sustained"] = len(pairs) >= 10 and all(
        t["intervals"] >= 2000 and t["seconds"] >= 60 and t["warm_seconds"] >= 10
        for p in pairs for t in p)
    return result


def trial(args, binary, expected, directory, scene, height, candidate):
    if shutil.disk_usage(directory.parent).free < 2 * 1024**3:
        raise RuntimeError("Less than 2 GiB free, stopping before next run")
    run(argparse.Namespace(mode="bench", output=directory, binary=binary,
        physics64=args.physics64 and candidate, scenes=[scene], heights=[height], repeats=1, paired=False, reference=None,
        lock=None, pan=False, frames=args.frames, warmup=args.warmup))
    data = json.loads((directory / "results.json").read_text())
    if data["sha256"] != expected or digest(binary) != expected:
        raise ValueError("Executable changed during experiment")
    name, t = next(iter(data["runs"].items()))
    raw = json.loads((directory / (name + ".json")).read_text())
    intervals = t["frames"]["sample_count"]
    times = [f["frame_ms"] for f in raw["frame_observations"]["frames"]]
    measured = times[-intervals:]
    identity = [t["command"], t["adapter"], t["route_hash"], intervals, raw["fixed_replay"]]
    metrics = {f"{label}_p{p}": t[key][f"p{p}_ms"]
               for label, key, ps in (("frame", "frames", (50, 95, 99)),
                                     ("gpu", "gpu_full_render", (50, 95))) for p in ps}
    return dict(identity=identity, peak_rss=t["peak_rss"], intervals=intervals,
                seconds=sum(measured)/1000, warm_seconds=sum(times[1:-intervals])/1000,
                hitches=sum(ms > 50 for ms in measured), worst_ms=max(measured), **metrics)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for name in ("output", "baseline", "candidate"):
        parser.add_argument(name, type=Path)
    parser.add_argument("--scenes", nargs="+", choices=SCENES, default=["walk"])
    parser.add_argument("--heights", nargs="+", type=int, choices=[720, 1080], default=[720, 1080])
    parser.add_argument("--repeats", type=int, default=3)
    parser.add_argument("--frames", type=int, default=160)
    parser.add_argument("--warmup", type=int, default=36)
    parser.add_argument("--physics64", action="store_true", help="Enable the planned candidate treatment")
    parser.add_argument("--require-sustained", action="store_true")
    args = parser.parse_args()
    if not 0 <= args.warmup < args.frames - 1 <= 3599 or args.repeats < 1:
        parser.error("Invalid observation count")
    args.output.mkdir(parents=True, exist_ok=False)
    binaries = (args.baseline, args.candidate)
    hashes = list(map(digest, binaries))
    report = dict(sha256=hashes, candidate_physics64=args.physics64, routes={})
    failed = False
    for scene in args.scenes:
        for height in args.heights:
            name = f"{scene}-{height}"
            pairs = []
            for i in range(args.repeats):
                pair = [None, None]
                for j in ([1, 0] if i % 2 else [0, 1]):
                    pair[j] = trial(args, binaries[j], hashes[j], args.output / f"{name}-{i}-{j}",
                                    scene, height, j == 1)
                pairs.append(pair)
                result = evaluate(pairs)
                report["routes"][name] = dict(pairs=pairs, results=result)
                (args.output / "comparison.json").write_text(json.dumps(report, indent=2)+"\n")
            print(name, result, flush=True)
            failed |= not result["within"] or not result["sustained"]
    if args.require_sustained and failed:
        raise SystemExit(1)


if __name__ == "__main__":
    main()
