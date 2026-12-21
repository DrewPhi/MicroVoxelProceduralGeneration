#!/usr/bin/env bash
# Fixed 90 Hz throw, one physics tick per presentation frame.
set -euo pipefail
cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.."
case "${1:-flat}" in
    flat|round|steep|slow|nospin) export FRONTIER_SKIP_TRIAL="${1:-flat}" ;;
    *) echo "Usage: $0 [flat|round|steep|slow|nospin] [launcher options]" >&2; exit 2 ;;
esac
if (( $# )); then shift; fi
export FRONTIER_FIXED_REPLAY=1 FRONTIER_OCEAN=1 FRONTIER_SURF=1
exec "${PHYSICS_BENCH_BIN:-./run.sh}" --preset eroded --seed 7 --module-flora \
    --eye -1.5,1.48,-5497.4 --target 0,0.18,-5500 \
    --weather clear --weather-wind 0,0 --weather-hour 14 \
    --width 1280 --height 720 --msaa 1 --naadf off --capture-far 6000 \
    --native-shading-filter off --render-scale 1 --walk off \
    --benchmark-input-lock --uncapped --warmup 0 --route static --route-clock frame \
    --route-step 0.011111111111111112 --frames 270 "$@"
