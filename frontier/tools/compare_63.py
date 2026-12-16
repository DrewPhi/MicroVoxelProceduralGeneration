"""Alternate the two executables on the same native walking route and device."""
import argparse
import json
from pathlib import Path
import statistics

from phase0 import run


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("output", type=Path)
    parser.add_argument("baseline", type=Path)
    parser.add_argument("candidate", type=Path)
    parser.add_argument("--repeats", type=int, default=3)
    args = parser.parse_args()
    args.output.mkdir(parents=True, exist_ok=False)
    result = {}
    for height in (720, 1080):
        route = None
        runs = {"baseline": [], "candidate": []}
        for i in range(args.repeats):
            for label in list(runs)[::1 if i % 2 == 0 else -1]:
                output = args.output / f"{height}-{i}-{label}"
                run(argparse.Namespace(mode="bench", output=output, binary=getattr(args, label),
                                       scenes=["walk"], heights=[height], repeats=1, paired=False,
                                       reference=None, lock=None, pan=False, frames=160, warmup=36))
                raw = json.loads((output / "results.json").read_text())
                trial = next(iter(raw["runs"].values()))
                identity = (trial["route_hash"], trial["adapter"])
                if route is not None and route != identity:
                    raise ValueError("Camera route or adapter changed between executables")
                route = identity
                sample = {k: trial["frames"][k] for k in ("p50_ms", "p95_ms", "p99_ms")}
                for key in ("gpu_full_render", "native_placement_depth_gpu", "native_trace_gpu"):
                    sample[key] = trial[key]["p50_ms"]
                sample["peak_rss"] = trial["peak_rss"]
                sample["worst_ms"] = trial["worst_measured_ms"]
                runs[label].append(sample)
                result[height] = dict(route=route, runs=runs)
                (args.output / "comparison.json").write_text(json.dumps(result, indent=2) + "\n")
        for label, trials in runs.items():
            print(height, label, {k: round(statistics.median(t[k] for t in trials), 3)
                                  for k in trials[0]}, flush=True)


if __name__ == "__main__":
    main()
