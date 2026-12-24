#!/usr/bin/env bash
# Experimental 3D-world airfield. This session never autoloads a walking save.
set -euo pipefail
cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.."
aircraft=scout
seed=8
origin=0,-5500
case "${1:-}" in
    sr71|sr-71|blackbird)
        aircraft=sr71
        shift
        unset FRONTIER_PROJECT FRONTIER_STUDIO
        export FRONTIER_EARTH=1 FRONTIER_HIGHLANDS_SAVE=off
        # The generic CLI's random seed is 64-bit. Earth accepts u32.
        seed=$(od -An -N4 -tu4 /dev/urandom | tr -d ' ')
        args=("$@")
        for ((i=1; i<${#args[@]}; i++)); do
            if [[ ${args[i-1]} == --seed && ${args[i]} == random ]]; then
                args[i]=$seed
            fi
        done
        set -- "${args[@]}"
        origin=0,0
        ;;
    scout|da62|skyhawk) aircraft=$1; shift ;;
    -h|--help)
        cat <<'HELP'
Usage: tools/highlands_flight.sh [scout|da62|skyhawk|sr71] [game flags]
SR-71 surveys a fresh Earth seed for a 4.2 km runway. Pass --seed N to repeat.
Starts on the runway in chase view. Click to take control.
Shift/Ctrl throttle, Q/E steer, S pulls up, W pitches down, A/D roll.
C switches camera, Space brakes, G retracts DA62 or SR-71 gear after takeoff.
Add --flight-walkup to start beside the plane, or --flight-view pilot.
HELP
        exit 0 ;;
    ''|--*) ;;
    *) echo "Expected scout, da62, skyhawk or sr71" >&2; exit 2 ;;
esac
unset FRONTIER_WORLD_SAVE FRONTIER_WATER_SAVE FRONTIER_WATER_ANCHORS FRONTIER_KARST FRONTIER_SHARED_WORLD
unset FRONTIER_HIGHLANDS_EXPLORE FRONTIER_ROWBOAT FRONTIER_JETSKI FRONTIER_CONSTITUTION FRONTIER_SURF
export FRONTIER_HIGHLANDS=1 FRONTIER_PHYSICS_64=1 FRONTIER_OCEAN=1 FRONTIER_WATER_PHYSICAL=1
binary=${FRONTIER_HIGHLANDS_BIN:-target/release/frontier}
if [[ ! -x $binary ]] || ! grep -aq 'Highlands runway' "$binary"; then
    echo "Build the experimental game first: cargo build --release --locked -p frontier-tools --bin frontier" >&2
    exit 1
fi
exec "$binary" --preset eroded --native-detail --vegetation off --seed "$seed" --voxel-size 0.0625 \
    --capture-far 6000 --width 1280 --height 720 --render-scale 1 --msaa 1 --naadf off \
    --voxel-filter off --native-shading-filter off --weather clear --start-xz "$origin" \
    --aircraft "$aircraft" --flight-view chase --flight-parked "$@"
