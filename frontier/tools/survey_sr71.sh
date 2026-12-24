#!/usr/bin/env bash
# Frozen in-engine cameras. Run sequentially so startup and GPU timings are comparable.
set -euo pipefail
cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.."
unset FRONTIER_PROJECT FRONTIER_STUDIO FRONTIER_KARST FRONTIER_SHARED_WORLD FRONTIER_FLYOVER_PIPE
unset FRONTIER_WORLD_SAVE FRONTIER_WATER_SAVE FRONTIER_HIGHLANDS_EXPLORE
export FRONTIER_EARTH=1 FRONTIER_HIGHLANDS=1 FRONTIER_PHYSICS_64=1
export FRONTIER_OCEAN=1 FRONTIER_WATER_PHYSICAL=1 FRONTIER_HIGHLANDS_SAVE=off
export FRONTIER_RANGE_PROFILE=1
binary=${FRONTIER_HIGHLANDS_BIN:-target/release/frontier}
view=${1:-summit}
width=960; height=540; fov=60
azimuth=298; elevation=24
case "$view" in
    rainforest) seed=4088837812; eye=44196,4100,58384; target=44096,4072,58424; mode=clear; range=800000; width=2560; height=1080; fov=42; azimuth=278; elevation=14 ;;
    skyline) seed=1704218804; eye=-50836,24000,-2873; target=-50736,23980,-2873; mode=clear; range=800000; width=2560; height=1080; fov=43 ;;
    inlet) seed=1002776939; eye=56412,8200,-28468; target=56312,8167,-28468; mode=clear; range=800000; width=2560; height=1080; fov=42 ;;
    summit) seed=1704218804; eye=-25836,7800,-2873; target=-25736,7740,-2873; mode=chase; range=64000 ;;
    cockpit) seed=1002776939; eye=56412,9000,-28468; target=56312,8955,-28468; mode=pilot; range=64000 ;;
    cruise) seed=1704218804; eye=-50836,24000,-2873; target=-50736,23935,-2873; mode=chase; range=128000 ;;
    level) seed=1704218804; eye=-50836,24000,-2873; target=-50736,24000,-2873; mode=pilot; range=128000 ;;
    seam) seed=1704218804; eye=-18442,3400,-2873; target=-18342,3340,-2873; mode=chase; range=6000 ;;
    coast) seed=1002776939; eye=55306,1800,-28468; target=55206,1755,-28468; mode=chase; range=6000 ;;
    *) echo "Usage: $0 [rainforest|skyline|inlet|summit|cockpit|cruise|level|seam|coast] [range in metres] [capture.png]" >&2; exit 2 ;;
esac
range=${2:-$range}
path=${3:-target/long-range/$view-$range.png}
mkdir -p "$(dirname -- "$path")"
camera=()
if [[ "$mode" == clear ]]; then
    export FRONTIER_CURVED_FLIGHT=1
else
    camera=(--aircraft sr71 --flight-view "$mode")
fi
exec "$binary" --preset eroded --native-detail --vegetation off --voxel-size 0.0625 \
    --width "$width" --height "$height" --fov-y "$fov" --render-scale 1 --msaa 1 --naadf off --voxel-filter off \
    --native-shading-filter off --weather clear --sun-azimuth "$azimuth" \
    --sun-elevation "$elevation" --seed "$seed" --eye "$eye" --target "$target" "${camera[@]}" \
    --capture-far "$range" --capture "$path"
