#!/usr/bin/env bash
# Same game loop, input and physics as play_64. Never load a legacy landscape save.
set -euo pipefail
cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.."

mode=meadow
case "${1:-}" in
    meadow|forest|shore|arch|high|rowboat|jetski|ship) mode=$1; shift ;;
    -h|--help)
        cat <<'HELP'
Usage: tools/play_highlands.sh [meadow|forest|shore|arch|high|rowboat|jetski|ship] [game flags]
Meadow starts on foot with the red pickaxe. Watercraft launch at sea. Other views start in flight.
Set FRONTIER_HIGHLANDS_SAVE=off for an unsaved visit, or specify a dedicated path.
Captures, fixed frame counts and explicit poses skip the default save.
HELP
        exit 0 ;;
esac
walk=off
weather=off
wind=()
unset FRONTIER_ROWBOAT FRONTIER_JETSKI FRONTIER_CONSTITUTION FRONTIER_SURF
# Game sea level is 0 m. Survey positions use a datum 90 m higher.
case "$mode" in
    rowboat|jetski|ship)
        seed=8; eye=2.9,2.5,-5496.5; aim=0,0.45,-5500
        weather=clear; wind=(--weather-wind 6,9)
        case "$mode" in
            rowboat) export FRONTIER_ROWBOAT=head ;;
            jetski) export FRONTIER_JETSKI=1 ;;
            ship) export FRONTIER_CONSTITUTION=1 ;;
        esac ;;
    meadow) seed=44; eye=3325.25,201.25,-5904.6875; aim=3325.25,199.54,-5901.1875; walk=on ;;
    forest) seed=19; eye=-1780.38,193.1875,-3092.81; aim=-1796.6875,191.98,-3076.5 ;;
    shore) seed=93; eye=-1138,4,556; aim=-1118,4,537 ;;
    arch) seed=554; eye=1600,282,2432; aim=1600,282,2048 ;;
    high) seed=19; eye=-780,1290,-840; aim=0,610,100 ;;
esac
unset FRONTIER_WORLD_SAVE FRONTIER_WATER_SAVE FRONTIER_WATER_ANCHORS FRONTIER_KARST FRONTIER_SHARED_WORLD
export FRONTIER_HIGHLANDS=1 FRONTIER_PHYSICS_64=1 FRONTIER_OCEAN=1 FRONTIER_WATER_PHYSICAL=1
export FRONTIER_QUARRY_SAW="${FRONTIER_QUARRY_SAW:-1}"
export FRONTIER_IMPACT_JOINTS="${FRONTIER_IMPACT_JOINTS:-1}"
export FRONTIER_JOINT_RECOIL="${FRONTIER_JOINT_RECOIL:-1}"
save=output/highlands-play/"$mode-$seed.bin"
tool=(--red-pickaxe)
if [[ $mode == rowboat || $mode == jetski || $mode == ship ]]; then
    tool=()
    save=off
fi
for arg in "$@"; do
    case "$arg" in
        --benchmark-input-lock|--benchmark-flight|--adaptive-wait-quality|--player-edit) tool=(); save=off ;;
        --seed|--eye|--target|--frames|--seconds|--capture|--capture-on-exit|--report|--route|--flight|--aircraft) save=off ;;
    esac
done
save=${FRONTIER_HIGHLANDS_SAVE:-$save}
if [[ $save != off ]]; then
    mkdir -p -- "$(dirname -- "$save")"
    export FRONTIER_WORLD_SAVE="$save"
fi
binary=${FRONTIER_HIGHLANDS_BIN:-target/release/frontier}
if [[ ! -x $binary ]] || ! grep -aq FRONTIER_HIGHLANDS "$binary"; then
    echo "Build the experimental game first: cargo build --release --locked -p frontier-tools --bin frontier" >&2
    exit 1
fi
# Eroded selects the normal native game controls. FRONTIER_HIGHLANDS
# replaces the world before generating any terrain or starting a worker.
exec "$binary" --preset eroded --native-detail --vegetation off --seed "$seed" --voxel-size 0.0625 --capture-far 6000 \
    --width 1280 --height 720 --render-scale 1 --msaa 1 --naadf off --voxel-filter off \
    --native-shading-filter off --walk "$walk" "${tool[@]}" --eye "$eye" --target "$aim" --weather "$weather" "${wind[@]}" "$@"
