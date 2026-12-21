#!/usr/bin/env bash
# Open ocean at the eroded seed 7 test site. W/S row, A/D steer, R re-launch.
set -euo pipefail
cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.."
case "${1:-calm}" in
    calm) weather=clear; wind=0,0; heading=head ;;
    storm) weather=rain; wind=-8.5,14; heading=head ;;
    beam) weather=rain; wind=-8.5,14; heading=beam ;;
    gale) weather=rain; wind=-5,17; heading=head ;;
    *) echo "Usage: $0 [calm|storm|beam|gale] [launcher options]" >&2; exit 2 ;;
esac
if (( $# )); then shift; fi
export FRONTIER_ROWBOAT="$heading" FRONTIER_SURF=1 FRONTIER_OCEAN=1
exec "${PHYSICS_BENCH_BIN:-./run.sh}" --preset eroded --seed 7 --module-flora \
    --eye 2.9,2.5,-5496.5 --target 0,0.45,-5500 \
    --weather "$weather" --weather-wind "$wind" --weather-hour 14 \
    --width 1280 --height 720 --msaa 1 --naadf off --capture-far 6000 \
    --native-shading-filter off --render-scale 1 --walk off "$@"
