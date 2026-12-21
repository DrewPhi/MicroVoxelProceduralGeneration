#!/usr/bin/env bash
# Run the same 6 km cameras at a fixed time step. Supply a previous release
# executable to compare with another revision, or use the runtime switch.
set -euo pipefail
cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.."
out=${1:?usage: tools/benchmark_ocean_63.sh NEW_DIRECTORY [BASELINE_EXECUTABLE]}
mkdir -p -- "$(dirname -- "$out")"
mkdir -- "$out"
unset FRONTIER_RECORD_FRAMES FRONTIER_WAVE_RAFT FRONTIER_PICK_REPLAY
export FRONTIER_FIXED_REPLAY=1
for mode in before after; do
    mkdir -- "$out/$mode"
    if [[ $mode == before ]]; then
        export OCEAN_BIN="${2:-./run.sh}" FRONTIER_OCEAN=0
    else
        export OCEAN_BIN=./run.sh FRONTIER_OCEAN=1
    fi
    for scene in shore flight open motion; do
        camera="$scene"
        route=(--route static)
        if [[ $scene == motion ]]; then
            camera=islands
            route=(--weather regional --route fly --route-speed 35)
        fi
        tools/ocean_63.sh "$camera" --benchmark-input-lock --uncapped --warmup 15 \
            "${route[@]}" --route-clock frame --route-step 0.03333333333333333 \
            --frames 120 --report "$out/$mode/$scene.json"
    done
done
python3 - "$out" <<'PY'
import json
from pathlib import Path
import sys

print("scene     ocean      p50 ms    p95 ms   p99 ms   missed / samples")
for scene in ("shore","flight","open","motion"):
    for mode in ("before","after"):
        data=json.loads((Path(sys.argv[1])/mode/(scene+".json")).read_text())
        f=data["frames"]
        if data["benchmark_failed"] or f["sample_count"]!=104:
            raise SystemExit("Incomplete run "+scene)
        print(f"{scene:10}{mode:8}{f['p50_ms']:9.2f}{f['p95_ms']:10.2f}{f['p99_ms']:9.2f}"
              f"{f['missed_budget_frames']:9} / {f['sample_count']}")
PY
