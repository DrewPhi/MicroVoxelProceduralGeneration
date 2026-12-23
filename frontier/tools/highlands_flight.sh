#!/usr/bin/env bash
# Experimental 3D-world airfield. This session never autoloads a walking save.
set -euo pipefail
cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.."
aircraft=scout
case "${1:-}" in
    scout|da62|skyhawk) aircraft=$1; shift ;;
    -h|--help)
        cat <<'HELP'
Usage: tools/highlands_flight.sh [scout|da62|skyhawk] [game flags]
Starts on the ocean runway in chase view. Click to take control.
Shift/Ctrl throttle, Q/E steer, S pulls up, W pitches down, A/D roll.
C switches camera, Space brakes, G retracts DA62 gear after takeoff.
Add --flight-walkup to start beside the plane, or --flight-view pilot.
HELP
        exit 0 ;;
    ''|--*) ;;
    *) echo "Expected scout, da62 or skyhawk" >&2; exit 2 ;;
esac
unset FRONTIER_WORLD_SAVE FRONTIER_WATER_SAVE FRONTIER_WATER_ANCHORS FRONTIER_KARST FRONTIER_SHARED_WORLD
unset FRONTIER_HIGHLANDS_EXPLORE FRONTIER_ROWBOAT FRONTIER_JETSKI FRONTIER_CONSTITUTION FRONTIER_SURF
export FRONTIER_HIGHLANDS=1 FRONTIER_PHYSICS_64=1 FRONTIER_OCEAN=1 FRONTIER_WATER_PHYSICAL=1
binary=${FRONTIER_HIGHLANDS_BIN:-target/release/frontier}
if [[ ! -x $binary ]] || ! grep -aq 'Highlands runway' "$binary"; then
    echo "Build the experimental game first: cargo build --release --locked -p frontier-tools --bin frontier" >&2
    exit 1
fi
exec "$binary" --preset eroded --native-detail --vegetation off --seed 8 --voxel-size 0.0625 \
    --capture-far 6000 --width 1280 --height 720 --render-scale 1 --msaa 1 --naadf off \
    --voxel-filter off --native-shading-filter off --weather clear --start-xz 0,-5500 \
    --aircraft "$aircraft" --flight-view chase --flight-parked "$@"
