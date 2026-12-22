#!/usr/bin/env bash
# Isolated native sailing trial. F5 saves the ship, F9 resumes it.
set -euo pipefail
cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.."
case "${1:-reach}" in
    reach) weather=clear; wind=4,11 ;;
    calm) weather=clear; wind=0,0 ;;
    storm) weather=rain; wind=8,16 ;;
    gale) weather=rain; wind=11,21 ;;
    *) echo "Usage: $0 [reach|calm|storm|gale] [launcher options]" >&2; exit 2 ;;
esac
if (( $# )); then shift; fi
unset FRONTIER_JETSKI FRONTIER_ROWBOAT FRONTIER_SHARED_WORLD FRONTIER_SKIP_TRIAL FRONTIER_WORLD_SAVE FRONTIER_WATER_SAVE FRONTIER_PICK_REPLAY
export FRONTIER_CONSTITUTION=1 FRONTIER_SURF=1 FRONTIER_OCEAN=1 FRONTIER_PHYSICS_64=1
exec "${PHYSICS_BENCH_BIN:-./run.sh}" --preset eroded --seed 7 --module-flora \
    --eye 0,35,-5590 --target 0,20,-5500 --weather "$weather" --weather-wind "$wind" \
    --weather-hour 14 --width 1280 --height 720 --msaa 1 --naadf off --capture-far 6000 \
    --native-shading-filter off --render-scale 1 --walk off "$@"
