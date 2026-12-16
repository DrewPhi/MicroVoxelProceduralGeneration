#!/usr/bin/env bash
# Native river play session. The normal launcher and other saves stay independent.
set -euo pipefail
cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.."
mkdir -p output/play63
export FRONTIER_WORLD_SAVE="${FRONTIER_WORLD_SAVE:-output/play63/river-19.bin}"
export FRONTIER_WATER_ANCHORS="${FRONTIER_WATER_ANCHORS:-auto}"
export FRONTIER_IMPACT_JOINTS="${FRONTIER_IMPACT_JOINTS:-1}"
export FRONTIER_JOINT_RECOIL="${FRONTIER_JOINT_RECOIL:-1}"
export FRONTIER_QUARRY_SAW="${FRONTIER_QUARRY_SAW:-1}"
exec ./run.sh --preset eroded --module-flora --seed 19 \
    --eye 1868,245,3620 --target 1855,147.5,3655 --capture-far 6000 \
    --width 1280 --height 720 --weather off --naadf off --msaa 1 \
    --native-shading-filter off --render-scale 1 --walk off --red-pickaxe "$@"
