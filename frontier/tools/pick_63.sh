#!/usr/bin/env bash
# Aim at a real stone outcrop. The replay drives only the middle mouse button.
set -euo pipefail
cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.."
args=(--preset eroded --module-flora --seed 19
      --eye 1874.73205,1163.65775,-250.94795 --target 1875.03125,1162.09375,-249.96875
      --capture-far 6000 --width 1280 --height 720 --weather off --naadf off
      --msaa 1 --native-shading-filter off --render-scale 1 --walk off)
if [[ ${1:-} == replay ]]; then
    shift
    out=${1:?usage: tools/pick_63.sh replay NEW_OUTPUT_PATH [--record]}
    shift
    mkdir -p "$(dirname -- "$out")"
    mkdir -- "$out"
    export FRONTIER_FIXED_REPLAY=1 FRONTIER_PICK_REPLAY=1
    if [[ ${1:-} == --record ]]; then
        shift
        mkdir -- "$out/frames"
        export FRONTIER_RECORD_FRAMES="$out/frames"
    fi
    exec "${PHYSICS_BENCH_BIN:-./run.sh}" "${args[@]}" --benchmark-input-lock --uncapped --warmup 0 \
        --route static --route-clock frame --route-step 0.03333333333333333 \
        --frames 210 --report "$out/run.json" "$@"
fi
printf '%s\n' 'Click to capture. Hold and release left to swing, or hold middle to mine continuously.'
exec "${PHYSICS_BENCH_BIN:-./run.sh}" "${args[@]}" --red-pickaxe "$@"
