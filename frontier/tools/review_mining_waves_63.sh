#!/usr/bin/env bash
# Record at a fixed 30 Hz simulation cadence. Measure with recording disabled.
set -euo pipefail
cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.."
out=${1:?usage: tools/review_mining_waves_63.sh NEW_DIRECTORY [--record]}
record=0
case "${2:-}" in
    --record) record=1; command -v ffmpeg >/dev/null ;;
    "") ;;
    *) echo "expected --record or no second argument" >&2; exit 2 ;;
esac
if [[ -v FRONTIER_WORLD_SAVE || -v FRONTIER_WATER_SAVE || -v FRONTIER_RECORD_FRAMES ]]; then
    echo "Start the comparison without save or recording variables." >&2
    exit 2
fi
mkdir -p -- "$(dirname -- "$out")"
mkdir -- "$out"
export FRONTIER_FIXED_REPLAY=1
wave_run() {
    local preset=$1 dir=$2
    mkdir -- "$dir"
    if [[ ${3:-} == --record ]]; then
        mkdir -- "$dir/frames"
        local -x FRONTIER_RECORD_FRAMES="$dir/frames"
    fi
    tools/waves_63.sh "$preset" --benchmark-input-lock --uncapped --warmup 0 \
        --route static --route-clock frame --route-step 0.03333333333333333 \
        --frames 210 --report "$dir/run.json"
}

tools/pick_63.sh replay "$out/pick"
for preset in calm breeze storm; do
    wave_run "$preset" "$out/$preset"
done
python3 - "$out" <<'PY'
import json
from pathlib import Path
import sys

print("720p frame intervals in ms, recording off")
print("scene       median     p95     p99    missed / frames    water CPU ms/frame")
for scene in ("pick", "calm", "breeze", "storm"):
    report = json.loads((Path(sys.argv[1]) / scene / "run.json").read_text())
    f = report["frames"]
    if report["benchmark_failed"] or f["sample_count"] != 209:
        raise SystemExit("Incomplete run in " + scene)
    cpu = report.get("voxel_ripples", {}).get("physics_total_ms", 0) / 210
    print(f"{scene:10} {f['p50_ms']:7.2f} {f['p95_ms']:7.2f} {f['p99_ms']:7.2f}"
          f"    {f['missed_budget_frames']:6} / {f['sample_count']}       {cpu:7.2f}")
PY

if (( record )); then
    tools/pick_63.sh replay "$out/frameset-pick" --record
    for preset in calm storm; do
        wave_run "$preset" "$out/frameset-$preset" --record
    done
    encode=(-pix_fmt yuv420p -c:v libx264 -crf 16 -movflags +faststart -n)
    ffmpeg -nostdin -loglevel error -framerate 30 -i "$out/frameset-pick/frames/%06d.png" \
        "${encode[@]}" "$out/Mining.mp4"
    label="x=32:y=30:fontcolor=white:fontsize=24:box=1:boxborderw=10:boxcolor=black@0.60"
    ffmpeg -nostdin -loglevel error -framerate 30 -i "$out/frameset-calm/frames/%06d.png" \
        -framerate 30 -i "$out/frameset-storm/frames/%06d.png" \
        -filter_complex "[0:v]crop=904:720,drawtext=text='CALM':$label[a];[1:v]crop=904:720,drawtext=text='STORM':$label[b];[a][b]hstack" \
        "${encode[@]}" "$out/Waves.mp4"
fi
