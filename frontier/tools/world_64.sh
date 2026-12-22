#!/usr/bin/env bash
# Shared seed 19 river. F5 / F9 checkpoint all actors. V boards the boat.
# F toggles walking ashore. F7 enters or leaves the aircraft while off the boat.
set -euo pipefail
cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.."
unset FRONTIER_ROWBOAT FRONTIER_WATER_SAVE FRONTIER_SKIP FRONTIER_FIXED_REPLAY FRONTIER_PICK_REPLAY
export FRONTIER_SHARED_WORLD=1 FRONTIER_PHYSICS_64=1 FRONTIER_BOARDING=1
export FRONTIER_HULL_TRIAL=1 FRONTIER_OAR_HINGES=1 FRONTIER_OCEAN=1 FRONTIER_SURF=1
export FRONTIER_WORLD_SAVE="${FRONTIER_SHARED_SAVE:-output/play64/shared-19.bin}"
export FRONTIER_WATER_ANCHORS="${FRONTIER_WATER_ANCHORS:-auto}"
export FRONTIER_IMPACT_JOINTS=1 FRONTIER_JOINT_RECOIL=1 FRONTIER_QUARRY_SAW=1
exec "${PHYSICS_BENCH_BIN:-./run.sh}" --preset eroded --module-flora --seed 19 \
    --eye 1864,143,3662 --target 1862,141,3666 --aircraft da62 --red-pickaxe \
    --weather clear --weather-hour 14 --width 1280 --height 720 --msaa 1 \
    --naadf off --capture-far 6000 --native-shading-filter off --render-scale 1 --walk off "$@"
