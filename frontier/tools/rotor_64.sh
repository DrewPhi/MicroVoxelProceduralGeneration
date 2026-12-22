#!/usr/bin/env bash
# Interactive native voxel wind rotor. The demo never opens a play save.
set -euo pipefail
cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.."
unset FRONTIER_WORLD_SAVE
export FRONTIER_PHYSICS_64=1
export FRONTIER_ROTOR_TRIAL=1
exec ./run.sh --preset eroded --module-flora --seed 6401777571733596131 \
    --eye 330.8,30.85,426.6 --target 329,29.9,424 --capture-far 6000 \
    --weather regional --weather-wind 2,13 \
    --width 1280 --height 720 --naadf off --voxel-filter off --msaa 1 --native-shading-filter off --render-scale 1 --walk off --red-pickaxe "$@"
