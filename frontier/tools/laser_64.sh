#!/usr/bin/env bash
# Real-time Z cut through the thin support on the standing river ledge.
# Only the trigger is scripted. Neither body release nor impact is prescribed.
set -euo pipefail
cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.."
report="output/laser/$(date +%Y%m%d-%H%M%S)-$$.json"
limit=(--seconds 12)
while (( $# )); do
    case "$1" in
        --report) report=${2:?missing destination}; shift 2 ;;
        --seconds|--frames) limit=("$1" "${2:?missing duration}"); shift 2 ;;
        *) echo 'Usage: ./tools/laser_64.sh [--report FILE] [--seconds N | --frames N]' >&2; exit 2 ;;
    esac
done
mkdir -p -- "$(dirname -- "$report")" output/laser
dir=$(mktemp -d output/laser/standing.XXXXXXXX)
trap 'rm -f -- "$dir/session.bin" "$dir/session.bin.previous"; rmdir -- "$dir"' EXIT
export FRONTIER_PHYSICS_64=1 FRONTIER_QUARRY_SAW=1
export FRONTIER_WORLD_SAVE="$dir/session.bin" FRONTIER_LASER_TRIAL="$dir/session.bin"
unset FRONTIER_GROVE_TRIAL FRONTIER_PICK_REPLAY FRONTIER_FIXED_REPLAY FRONTIER_SHARED_WORLD
gzip -dc reference/fixtures/river-ledge-63.bin.gz > "$FRONTIER_WORLD_SAVE"
tools/ledge_63.sh --warmup 5 "${limit[@]}" --report "$report" 2>&1 | tee "$report.log"
python3 - "$report" <<'PY'
import json, pathlib, re, statistics, sys

path = pathlib.Path(sys.argv[1])
data = json.loads(path.read_text())
text = pathlib.Path(str(path) + ".log").read_text()
shots = re.findall(r"^quarry_fire cells=(\d+) ms=([\d.]+)", text, re.M)
states = re.findall(r"^quarry_state ms=([\d.]+) cells=(\d+) drop_m=([-\d.]+) bodies=(\d+) asleep=(\d+)", text, re.M)
times = sorted(f["frame_ms"] for f in data["frame_observations"]["frames"][6:])
if data["benchmark_failed"] or data["benchmark_interrupted"] or not times or not states or len(shots) != 1:
    sys.exit("No complete live quarry cut. See " + str(path) + ".log")
summary = dict(
    cut_cells=int(shots[0][0]), cut_ms=float(shots[0][1]),
    release_ms=float(states[0][0]), final_cells=int(states[-1][1]),
    drop_m=float(states[-1][2]), bodies=int(states[-1][3]), asleep=int(states[-1][4]),
    fps=round(1000 / statistics.mean(times), 2), p95_ms=round(times[int(.95*len(times))], 2),
    p99_ms=round(times[int(.99*len(times))], 2), worst_ms=round(times[-1], 2),
)
print(json.dumps(summary, sort_keys=True))
pathlib.Path(str(path) + ".summary.json").write_text(json.dumps(summary, indent=2) + "\n")
if summary["cut_cells"] != 97 or summary["final_cells"] != 341139 or summary["drop_m"] < 4:
    sys.exit("Unexpected quarry outcome. Inspect the final ledger and drop.")
PY
