#!/usr/bin/env bash
# Live simultaneous cuts through mature procedural trunks. No play save.
set -euo pipefail
cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.."
unset FRONTIER_WORLD_SAVE
export FRONTIER_PHYSICS_64=1
case "${1:-}" in
    six)
        shift
        roots='3385,-4343;3729,-4352;3304,-3771;3419,-3568;3507,-3937;3607,-3494'
        camera=(--eye 255,33,-216 --target 217,35,-244)
        ;;
    ridge)
        shift
        roots='-15880,16951;-15648,16813;-15597,16549'
        camera=(--eye -952.58,281.81,1068.75 --target -983.4,276.5,1047)
        ;;
    *)
        roots='4869,6637;5079,6427;5299,6401'
        camera=(--eye 335,31,439 --target 318,34,407.3)
        ;;
esac
export FRONTIER_GROVE_TRIAL="${FRONTIER_GROVE_TRIAL:-$roots}"
exec "${PHYSICS_BENCH_BIN:-./run.sh}" --preset eroded --module-flora --seed 6401777571733596131 \
    "${camera[@]}" --capture-far 6000 \
    --width 1280 --height 720 --weather off --naadf off --voxel-filter off --msaa 1 \
    --native-shading-filter off --render-scale 1 --walk off --red-pickaxe "$@"
