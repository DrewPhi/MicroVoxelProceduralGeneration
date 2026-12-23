#!/usr/bin/env bash
# The saved scenes share one native renderer configuration. Keep test
# routes, fixture automation and alternate rendering paths in their launchers.
set -euo pipefail
cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.."

usage() {
    cat <<'HELP'
Usage: tools/play_65.sh [river|world|karst] [options]
  river    Pickaxe and quarry saw over the seed 19 river (default)
  world    Add a rowboat and parked DA62 to the river
  karst    Preview seed-generated cliff caves across the landscape
  --width PX --height PX --fov DEGREES --walk on|off
  --eye X,Y,Z --target X,Y,Z --weather MODE --weather-wind X,Z
  --weather-hour H --weather-day DAY --weather-speed N --weather-age SECONDS
  --day-night on|off --day-length SECONDS
  --warmup FRAMES --frames N --seconds N --report FILE --capture-on-exit PNG
Use ./run.sh directly for renderer experiments.
HELP
}

mode=river
case "${1:-}" in
    river|world|karst) mode=$1; shift ;;
esac

# Accept only value-taking player, weather and reporting options. The engine
# parses their types and ranges. Never append unvalidated renderer arguments.
options=()
while (( $# )); do
    case "$1" in
        -h|--help) usage; exit 0 ;;
        --width|--height|--fov|--fov-y|--walk|--eye|--target|--weather|--weather-wind|\
        --weather-hour|--weather-day|--weather-speed|--weather-age|--day-night|--day-length|\
        --warmup|--frames|--seconds|--report|--capture-on-exit)
            if (( $# < 2 )) || [[ $2 == --* ]]; then
                echo "Missing value for $1" >&2
                exit 2
            fi
            options+=("$1" "$2")
            shift 2 ;;
        *) echo "Unsupported play option: $1" >&2; usage >&2; exit 2 ;;
    esac
done

# A shell previously used for profiling may still export experimental
# switches. Preserve deliberate gameplay inputs and the system GPU environment.
for key in "${!FRONTIER_@}"; do
    case "$key" in
        FRONTIER_WORLD_SAVE|FRONTIER_SHARED_SAVE|FRONTIER_WATER_ANCHORS|FRONTIER_HULL_FILE|\
        FRONTIER_QUARRY_SAW|FRONTIER_IMPACT_JOINTS|FRONTIER_JOINT_RECOIL|FRONTIER_HIDE_HUD) ;;
        *) unset -v "$key" ;;
    esac
done
export FRONTIER_PLAY_65=1 FRONTIER_PHYSICS_64=1
export FRONTIER_QUARRY_SAW="${FRONTIER_QUARRY_SAW:-1}"
export FRONTIER_IMPACT_JOINTS="${FRONTIER_IMPACT_JOINTS:-1}"
export FRONTIER_JOINT_RECOIL="${FRONTIER_JOINT_RECOIL:-1}"
export FRONTIER_WATER_ANCHORS="${FRONTIER_WATER_ANCHORS:-auto}"
if [[ $mode == karst ]]; then
    # Always use a distinct slot. The procedural source differs from river.
    export FRONTIER_KARST=1 FRONTIER_WORLD_SAVE=output/play65/karst-19.bin
    scene=(--eye -483,610.125,960 --target -442.375,610.125,960 --weather off)
elif [[ $mode == world ]]; then
    export FRONTIER_SHARED_WORLD=1 FRONTIER_BOARDING=1 FRONTIER_HULL_TRIAL=1
    export FRONTIER_OAR_HINGES=1 FRONTIER_OCEAN=1 FRONTIER_SURF=1
    export FRONTIER_WORLD_SAVE="${FRONTIER_SHARED_SAVE:-output/play65/shared-19.bin}"
    scene=(--eye 1864,143,3662 --target 1862,141,3666 --aircraft da62 --weather clear --weather-hour 14)
else
    export FRONTIER_WORLD_SAVE="${FRONTIER_WORLD_SAVE:-output/play65/river-19.bin}"
    scene=(--eye 1868,245,3620 --target 1855,147.5,3655 --weather off)
fi
mkdir -p -- "$(dirname -- "$FRONTIER_WORLD_SAVE")"
exec ./run.sh --preset eroded --seed 19 --voxel-size 0.0625 --module-flora \
    --capture-far 6000 --width 1280 --height 720 --render-scale 1 --msaa 1 \
    --naadf off --voxel-filter off --native-shading-filter off \
    --walk off --red-pickaxe "${scene[@]}" "${options[@]}"
