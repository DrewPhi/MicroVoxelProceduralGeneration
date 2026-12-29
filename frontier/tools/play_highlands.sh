#!/usr/bin/env bash
# Same game loop, input and physics as play_64. Never load a legacy landscape save.
set -euo pipefail
cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.."

unset FRONTIER_HIGHLANDS_EXPLORE
mode=meadow
case "${1:-}" in
    view)
        shift
        source tools/highlands_views.sh
        highlands_view "${1:-}"
        mode="view-$1"
        shift
        ;;
    runway) shift; exec tools/highlands_flight.sh "$@" ;;
    random|waterfall|shared|meadow|forest|shore|arch|high|rowboat|jetski|ship) mode=$1; shift ;;
    -h|--help)
        cat <<'HELP'
Usage: tools/play_highlands.sh [view NAME|random|waterfall|shared|runway|meadow|forest|shore|arch|high|rowboat|jetski|ship] [game flags]
Try view skybridge, view pinnacle or view sandstone. Run view alone for names.
Random picks a 32-bit world seed. Reopen it with random --seed NUMBER.
Waterfall starts by a generated spring. Earth picks a fresh seed unless --seed NUMBER is given.
Runway accepts scout or da62.
Shared puts a rowboat and parked DA62 in the same saved world.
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
    view-*)
        # Game datum is 90 m above the viewer datum. Convert azimuth from +X to +Z.
        game_point() { LC_ALL=C awk -F, '{printf "%s,%.6f,%s", $1, $2+90, $3}' <<< "$1"; }
        eye=$(game_point "$eye")
        aim=$(game_point "$aim")
        wind=(--sun-azimuth "$(( (450 - ${light%,*}) % 360 ))" --sun-elevation "${light#*,}")
        ;;
    shared) seed=8; eye=2.9,2.5,-5471.5; aim=0,0.45,-5475; weather=clear ;;
    random|waterfall)
        if [[ $mode == waterfall && ${1:-} == random ]]; then
            shift
        fi
        if [[ ${1:-} == --seed ]]; then
            seed=${2:?expected a seed}
            shift 2
        elif [[ $mode == waterfall && ${FRONTIER_EARTH:-0} != 1 ]]; then
            seed=44
        else
            seed=$(od -An -N4 -tu4 /dev/urandom | tr -d ' ')
        fi
        if [[ ! $seed =~ ^[0-9]{1,10}$ ]] || (( 10#$seed > 4294967295 )); then
            echo "Expected an unsigned 32-bit seed" >&2
            exit 2
        fi
        seed=$((10#$seed))
        if [[ ${FRONTIER_EARTH:-0} == 1 ]]; then
            if [[ ${FRONTIER_EARTH_SPILLWAY:-0} == 1 ]]; then
                echo "Earth spring. Reopen with ./tools/play_earth.sh spillway --seed $seed" >&2
            elif [[ ${FRONTIER_EXPEDITION:-0} == 1 ]]; then
                visit=(./tools/play_earth.sh expedition)
                if [[ ${FRONTIER_EXPEDITION_SAVE:-0} == 1 ]]; then
                    hint="Resume after saving with"
                else
                    hint="Fresh visit with"
                    visit+=(--fresh)
                fi
                if [[ -n ${FRONTIER_WILDLIFE_FILE:-} ]]; then
                    visit+=(--species "$FRONTIER_WILDLIFE_FILE")
                fi
                {
                    printf 'Earth wildlife. %s' "$hint"
                    printf ' %q' "${visit[@]}" --seed "$seed"
                    printf '\n'
                } >&2
            elif [[ $mode == waterfall ]]; then
                echo "Earth waterfall. Reopen with ./tools/play_earth.sh waterfall --seed $seed" >&2
            elif [[ ${FRONTIER_EARTH_DEMOLITION:-0} == hangar ]]; then
                echo "Earth hangar. Reopen with ./tools/play_earth.sh hangar ${FRONTIER_BOMB_STRENGTH:-1} --seed $seed" >&2
            elif [[ ${FRONTIER_EARTH_DEMOLITION:-0} == 1 ]]; then
                echo "Earth seed $seed. Reopen with ./tools/play_earth.sh demolition ${FRONTIER_BOMB_STRENGTH:-1} --seed $seed" >&2
            elif [[ ${FRONTIER_EARTH_BOMBS:-0} == 1 ]]; then
                echo "Earth seed $seed. Reopen with ./tools/play_earth.sh bomb ${FRONTIER_BOMB_STRENGTH:-1} --seed $seed" >&2
            else
                echo "Earth seed $seed. Explore with ./tools/play_earth.sh --seed $seed" >&2
            fi
        else
            echo "Highlands seed $seed. Reopen with ./tools/play_highlands.sh $mode --seed $seed" >&2
        fi
        export FRONTIER_HIGHLANDS_EXPLORE=$mode
        ;;
    rowboat|jetski|ship)
        seed=8; eye=2.9,2.5,-5496.5; aim=0,0.45,-5500
        if [[ ${FRONTIER_EARTH:-0} == 1 && ${1:-} == --seed ]]; then
            seed=${2:?expected --seed NUMBER}
            shift 2
        fi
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
if [[ $mode == shared ]]; then
    export FRONTIER_SHARED_WORLD=1 FRONTIER_BOARDING=1 FRONTIER_HULL_TRIAL=1 FRONTIER_OAR_HINGES=1 FRONTIER_SURF=1
    tool+=(--aircraft da62)
fi
if [[ $mode == rowboat || $mode == jetski || $mode == ship ]]; then
    tool=()
    save=off
fi
pose=()
if [[ $mode != random && $mode != waterfall ]]; then pose=(--eye "$eye" --target "$aim"); fi
for arg in "$@"; do
    if [[ -n ${FRONTIER_HIGHLANDS_EXPLORE:-} && $arg == --seed ]]; then
        echo "Put --seed NUMBER directly after $mode" >&2
        exit 2
    fi
    case "$arg" in
        --benchmark-input-lock|--benchmark-flight|--adaptive-wait-quality|--player-edit) tool=(); save=off ;;
        --seed|--eye|--target|--frames|--seconds|--capture|--capture-on-exit|--report|--route|--flight|--aircraft) save=off ;;
    esac
done
save=${FRONTIER_HIGHLANDS_SAVE:-$save}
if [[ $mode == shared && $save == off ]]; then
    echo "Shared mode needs a checkpoint. Set FRONTIER_HIGHLANDS_SAVE to a dedicated path." >&2
    exit 2
fi
if [[ $save != off ]]; then
    mkdir -p -- "$(dirname -- "$save")"
    export FRONTIER_WORLD_SAVE="$save"
fi
binary=${FRONTIER_HIGHLANDS_BIN:-target/release/frontier}
if [[ ! -x $binary ]] || ! grep -aq FRONTIER_HIGHLANDS_EXPLORE "$binary"; then
    echo "Build the game first with ./eval quick launcher" >&2
    exit 1
fi
# Eroded selects the normal native game controls. FRONTIER_HIGHLANDS
# replaces the world before generating any terrain or starting a worker.
exec "$binary" --preset eroded --native-detail --vegetation off --seed "$seed" --voxel-size 0.0625 --capture-far 6000 \
    --width 1280 --height 720 --render-scale 1 --msaa 1 --naadf off --voxel-filter off \
    --native-shading-filter off --walk "$walk" "${tool[@]}" "${pose[@]}" --weather "$weather" "${wind[@]}" "$@"
