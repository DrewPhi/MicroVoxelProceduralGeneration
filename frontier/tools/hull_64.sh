#!/usr/bin/env bash
# W/S row, A/D steer, J/K/L ballast, H breach/patch, B bail, R reset, F5/F9 save/restore.
set -euo pipefail
cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.."
unset FRONTIER_WORLD_SAVE FRONTIER_SKIP FRONTIER_PICKAXE
export FRONTIER_PHYSICS_64=1 FRONTIER_HULL_TRIAL=1
if [[ ${1:-} == river ]]; then
    shift
    export FRONTIER_ROWBOAT=river FRONTIER_SURF=1 FRONTIER_OCEAN=1
    exec "${PHYSICS_BENCH_BIN:-./run.sh}" --preset eroded --seed 19 --module-flora \
        --eye 1864,143,3662 --target 1862,141,3666 --weather clear --weather-hour 14 \
        --width 1280 --height 720 --msaa 1 --naadf off --capture-far 6000 \
        --native-shading-filter off --render-scale 1 --walk off "$@"
fi
if [[ ${1:-} == beach ]]; then shift; export FRONTIER_HULL_BEACH=1; set -- calm "$@"; fi
exec tools/rowboat_63.sh "$@"
