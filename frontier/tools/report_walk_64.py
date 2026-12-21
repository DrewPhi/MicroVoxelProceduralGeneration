"""Compact a matched walk comparison without dropping individual timing measurements."""
import argparse
import csv
from datetime import datetime, timezone
import json
from pathlib import Path
from statistics import median


def compact(directory, telemetry=None):
    raw = json.loads((directory / "comparison.json").read_text())
    routes = {}
    result = {**raw, "routes": routes}
    for name, route in raw["routes"].items():
        pairs = route["pairs"]
        timing = [[{k: v for k, v in t.items() if k != "identity"} for t in p] for p in pairs]
        identity = pairs[0][0]["identity"]
        if not all(t["identity"] == identity for p in pairs for t in p):
            raise ValueError("changed route between recordings")
        medians = [{k: median(pair[side][k] for pair in timing) for k in timing[0][0]}
                   for side in (0, 1)]
        routes[name] = dict(identity=identity, pairs=timing, results=route["results"], medians=medians)
        print(name, len(pairs), "pairs", *[[round(m[f"frame_p{q}"], 3) for q in (50, 95, 99)]
                                          for m in medians])
    if telemetry:
        meta = [p.stat().st_mtime for p in directory.glob("*/results.json")]
        with telemetry.open() as stream:
            rows = [row for row in csv.DictReader(stream)
                    if min(meta) <= datetime.fromisoformat(row["utc"]).timestamp() <= max(meta)]
        if rows:
            result["telemetry"] = dict(start=rows[0]["utc"], stop=rows[-1]["utc"], samples=len(rows),
                                       first_run_end=datetime.fromtimestamp(min(meta), timezone.utc).isoformat())
            for key in rows[0]:
                if key == "utc":
                    continue
                series = [r[key] for r in rows if r[key]]
                if not series:
                    continue
                if all(v.isdigit() for v in series):
                    values = [int(v) for v in series]
                    result["telemetry"][key] = dict(min=min(values), median=median(values), max=max(values))
                else:
                    result["telemetry"][key] = sorted(set(series))
    return result


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("directory", type=Path)
    parser.add_argument("output", type=Path)
    parser.add_argument("--telemetry", type=Path)
    args = parser.parse_args()
    with args.output.open("x") as out:
        json.dump(compact(args.directory, args.telemetry), out, indent=2)
        out.write("\n")
