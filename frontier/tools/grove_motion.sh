#!/usr/bin/env bash
# Real-time walker in the unsaved grove. Use one process per measurement.
# Example: ./tools/grove_motion.sh 6 --repeat --report output/six.json
set -euo pipefail
cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.."
count=3
require_rest=0
if [[ $# -gt 0 && $1 != -* ]]; then count=$1; shift; fi
unset FRONTIER_GROVE_TRIAL FRONTIER_GROVE_RECUT FRONTIER_WORLD_SAVE
export FRONTIER_GROVE_MOTION=1
scene=()
case "$count" in
    1) export FRONTIER_GROVE_TRIAL='5079,6427' ;;
    3) ;;
    6) scene=(six) ;;
    *) echo 'Usage: tools/grove_motion.sh [1|3|6] [--repeat] [--require-rest] [--report FILE] [game options]' >&2; exit 2 ;;
esac
report="output/grove-motion/$count-$(date +%Y%m%d-%H%M%S)-$$.json"
limit=(--seconds 10)
args=()
while (( $# )); do
    case "$1" in
        --require-rest) require_rest=1 ;;
        --repeat) export FRONTIER_GROVE_RECUT=1 ;;
        --report) report=${2:?missing report path}; shift ;;
        --seconds|--frames) limit=("$1" "${2:?missing duration}"); shift ;;
        --walk|--benchmark-input-lock|--route|--capture)
            echo "The live walker controls $1" >&2; exit 2 ;;
        *) args+=("$1") ;;
    esac
    shift
done
mkdir -p -- "$(dirname -- "$report")"
log="$report.log"
./tools/grove_64.sh "${scene[@]}" --walk on --warmup 5 "${limit[@]}" "${args[@]}" --report "$report" 2>&1 | tee "$log"
python3 - "$report" "$log" "$count" "$require_rest" <<'PY'
import ast, json, math, os, pathlib, re, statistics, sys
report, log, n, require_rest = sys.argv[1:]
data = json.loads(pathlib.Path(report).read_text())
text = pathlib.Path(log).read_text()
frames = data["frame_observations"]["frames"]
if data["benchmark_failed"] or data["benchmark_interrupted"] or len(frames) <= 6:
    sys.exit("Incomplete game run")
frames = frames[6:]  # same startup exclusion as the fixed grove measurements
times = sorted(f["frame_ms"] for f in frames)
def quantile(q):
    return round(times[min(len(times)-1,int(q*len(times)))], 3)
eyes = [f["physical_eye"] for f in frames if f["physical_eye"] is not None]
travel = sum(math.hypot(b[0]-a[0], b[2]-a[2]) for a,b in zip(eyes,eyes[1:]))
yaw = [f["yaw"] for f in frames]
turn = math.degrees(max(yaw)-min(yaw))
latencies = [float(t) for t in re.findall(r"grove_motion .*?latency_ms=([0-9.]+)", text)]
recuts = text.count("grove_recut ")
# Report each surviving large fragment separately. A sleeping fallen
# branch and an awake body pinned at the same pose need different review.
history = {}
last = []
for timestamp, row in re.findall(r"^grove_state t=([0-9.]+) large=(.*)$", text, re.M):
    last = ast.literal_eval(row)
    for body, y, tilt, sleeping in last:
        history.setdefault(body, []).append((float(timestamp), y, tilt, sleeping))
def describe(body, y, tilt, sleeping):
    samples = history[body]
    start = samples[-1][0]
    for t, h, a, rest in reversed(samples):
        if rest != sleeping or abs(h-y)>1 or abs(a-tilt)>3: break
        start = t
    return dict(body=body, final_deg=tilt/10, max_deg=max(p[2] for p in samples)/10,
                sleeping=bool(sleeping), stationary_s=round(samples[-1][0]-start,3))
summary = dict(final_large=[describe(*row) for row in last], trees=int(n), frame_count=len(times), fps=round(1000/statistics.mean(times),2),
               p50_ms=quantile(.5), p95_ms=quantile(.95), p99_ms=quantile(.99),
               max_ms=quantile(1), over_33ms=sum(t>1000/30 for t in times),
               walk_m=round(travel,2), yaw_range_deg=round(turn,2),
               cut_to_one_degree_ms=latencies, recuts=recuts)
summary["unsettled_large"] = [b["body"] for b in summary["final_large"] if not b["sleeping"]]
summary["contact_worker"] = data["mining"].get("contact_worker")
if os.getenv("FRONTIER_GROVE_BLAST") == "1":
    events = re.findall(r"^grove_blast (.*)$", text, re.M)
    if len(events) != 1:
        sys.exit("Expected one simultaneous blast in "+log)
    fields = dict(pair.split("=", 1) for pair in events[0].split())
    blast = {key: int(fields[key]) for key in ("pulses", "cells", "pieces")}
    blast.update({k: float(fields[k]) for k in ("ejected_kg", "crush_j", "launch_j", "submit_ms")})
    if (blast["pulses"] != int(n) or not int(n) <= blast["pieces"] <= blast["cells"]
            or not all(math.isfinite(v) and v > 0 for v in blast.values())):
        sys.exit("Incomplete blast or invalid counters in "+log)
    summary["blast"] = blast
print(json.dumps(summary,sort_keys=True))
pathlib.Path(report+".summary.json").write_text(json.dumps(summary,indent=2)+"\n")
if len(latencies)!=int(n) or travel<1 or turn<5 or (os.getenv("FRONTIER_GROVE_RECUT") and recuts!=3):
    sys.exit("Incomplete trial. Check the physical camera path and tree motion in "+log)
if int(require_rest) and (not last or summary["unsettled_large"]):
    sys.exit("Missing or unsettled large bodies at end of trial. See "+report+".summary.json")
PY
