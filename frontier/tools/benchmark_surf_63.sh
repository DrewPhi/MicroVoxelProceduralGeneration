#!/usr/bin/env bash
# A/B both binaries with identical waves, fixed simulation time and no recording.
set -euo pipefail
cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.."
out=${1:?usage: tools/benchmark_surf_63.sh NEW_DIRECTORY BASELINE_EXECUTABLE}
base=${2:?provide an executable from before the optimization}
[[ -x "$base" && -x target/release/frontier ]]
mkdir -p -- "$(dirname -- "$out")"
mkdir -- "$out"
unset FRONTIER_RECORD_FRAMES FRONTIER_WAVE_RAFT FRONTIER_PICK_REPLAY FRONTIER_NATIVE_WET_CACHE
export FRONTIER_FIXED_REPLAY=1 FRONTIER_OCEAN=1
for scene in sand low moving open flight; do
    order=(before after)
    if [[ $scene == low || $scene == open ]]; then order=(after before); fi
    for mode in "${order[@]}"; do
        bin=target/release/frontier
        if [[ $mode == before ]]; then bin=$base; fi
        export SURF_BIN="$bin" OCEAN_BIN="$bin"
        unset FRONTIER_SURF
        route=(--route static)
        camera=(tools/surf_63.sh "$scene")
        case "$scene" in
            moving) camera=(tools/surf_63.sh sand); route=(--route fly --route-speed 2) ;;
            open|flight) camera=(tools/ocean_63.sh "$scene") ;;
        esac
        # The baseline release accepts a fixed beach centre. Global mode
        # is now the default, including in ordinary ocean views.
        if [[ $mode == before && $scene != open && $scene != flight ]]; then
            export FRONTIER_SURF=-1051,-978.375
        fi
        stem="$out/$scene-$mode"
        "${camera[@]}" --benchmark-input-lock --uncapped --warmup 30 \
            "${route[@]}" --route-clock frame --route-step 0.03333333333333333 \
            --frames 240 --report "$stem.json" >"$stem.log" 2>&1
        python3 - "$stem.json" <<'PY'
import json,sys
with open(sys.argv[1]) as report:
    data=json.load(report)
if data["benchmark_failed"] or data["benchmark_interrupted"] or not data["fixed_replay"]:
    raise SystemExit("Invalid benchmark " + sys.argv[1])
f=data["frames"]
print(f"{sys.argv[1]}  median {f['p50_ms']:.2f} ms  p95 {f['p95_ms']:.2f} ms")
PY
    done
done
