#!/usr/bin/env bash
# Compare one native wood raft under different atmospheric conditions.
set -euo pipefail
cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.."
case "${1:-storm}" in
    calm) weather=clear; wind=0,0 ;;
    breeze) weather=clear; wind=7,0 ;;
    storm) weather=convective; wind=25,0 ;;
    *) echo "usage: $0 [calm|breeze|storm] [game options...]" >&2; exit 2 ;;
esac
if (( $# )); then shift; fi
export FRONTIER_WAVE_RAFT=1
exec ./run.sh --preset eroded --seed 83 --module-flora \
    --eye -11004,103,-28153.6 --target -11004,101.75,-28156 \
    --weather "$weather" --weather-wind "$wind" --weather-hour 14 \
    --width 1280 --height 720 --naadf off --msaa 1 --capture-far 6000 \
    --native-shading-filter off --render-scale 1 --walk off "$@"
