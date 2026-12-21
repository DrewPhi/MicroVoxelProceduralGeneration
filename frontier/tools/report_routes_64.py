"""Compact fixed-input trials. A changed trajectory is not a matched-work speedup."""
import argparse
import json
from pathlib import Path
from statistics import median
from compare_64 import LIMITS
from physics_routes_64 import ROUTES, THROWS


def summarize(route):
    pairs = route["pairs"]
    identity = pairs[0][0]["identity"]
    if any(t["identity"] != identity for p in pairs for t in p):
        raise ValueError("A replay input changed between trials")
    measurements = [*LIMITS, "missed", "hitches", "worst_ms", "seconds"]
    scene = identity[0]
    def outcome(t):
        return {k: v for k, v in t["result"].items() if not k.startswith("rigid_")}
    def rigid(t):
        return [t["result"][k] for k in ("rigid_p50", "rigid_p95", "rigid_max")]
    samples = []
    for p in pairs:
        if len(p) != 2:
            raise ValueError("Incomplete pair")
        row = []
        for t in p:
            if t["intervals"] != identity[-1] - 1:
                raise ValueError("Incomplete frame count")
            row.append([t[k] for k in measurements] + (rigid(t) if scene in THROWS else []))
        samples.append(row)
    if scene in THROWS:
        measurements += ["rigid_p50", "rigid_p95", "rigid_max"]
    outcomes, traces, indices = [], [], []
    for p in pairs:
        entry = []
        for t in p:
            result = outcome(t)
            if result not in outcomes:
                outcomes.append(result)
            if t["trajectory"] not in traces:
                traces.append(t["trajectory"])
            entry.append([outcomes.index(result), traces.index(t["trajectory"])])
        indices.append(entry)
    stable = [len({p[side][0] for p in indices}) == 1 for side in (0, 1)]
    same_view = all(a[1] == b[1] for a, b in indices)
    same_outcome = all(a[0] == b[0] for a, b in indices)
    medians = [dict(zip(measurements, map(median, zip(*(p[i] for p in samples)))))
               for i in (0, 1)]
    return dict(identity=identity, samples=samples, fields=measurements, medians=medians,
                outcomes=outcomes, trajectories=traces, outcome_and_trajectory=indices,
                stable_outcomes=stable, same_view=same_view, same_outcome=same_outcome,
                timing=route["timing"], eligible_for_sustained_comparison=(
                    route["timing"]["sustained"] and same_view and same_outcome and all(stable)))


def main():
    cli = argparse.ArgumentParser(description=__doc__)
    cli.add_argument("output", type=Path)
    cli.add_argument("runs", type=Path, nargs="+")
    cli.add_argument("--require-full", action="store_true")
    args = cli.parse_args()
    routes = {}
    report = None
    for directory in args.runs:
        raw = json.loads((directory / "routes.json").read_text())
        control = {k: raw[k] for k in ["sha256", "physics64"]}
        if raw.get("hull_trial"):
            control["hull_trial"] = True
        if "hinges" in raw:
            control["hinges"] = raw["hinges"]
        if report is not None and control != report:
            raise ValueError("Builds or candidate flags changed")
        report = control
        for name, route in raw["routes"].items():
            if name in routes:
                raise ValueError(f"Duplicate route {name}")
            result = routes[name] = summarize(route)
            t = result["timing"]
            print(f'{name:14} {len(route["pairs"]):2d} pairs '
                  f'p95 {t["frame_p95"]["median_pct"]:+.2f}% '
                  f'upper {t["frame_p95"]["upper95_pct"]:+.2f}% '
                  f'camera={result["same_view"]} outcome={result["same_outcome"]}')
    expected = {f"{scene}-{h}" for scene in ROUTES for h in (720, 1080)}
    if args.require_full and (expected != routes.keys() or any(
            len(r["samples"]) < 10 for r in routes.values())):
        raise ValueError("Missing routes or repeated pairs")
    report["routes"] = routes
    args.output.write_text(json.dumps(report, separators=(",", ":"), allow_nan=False)+"\n")


if __name__ == "__main__":
    main()
