#!/usr/bin/env bash
# Fly a real seed or reproduce the native captures and moving benchmarks.
set -euo pipefail
cd "$(dirname "$0")/.."
scene=${1:-arch}
mode=${2:-play}
out=${3:-output/wild}
mkdir -p "$out"
light=
find=
case "$scene" in
    find-arch|find-cavern|find-summit|find-gorge|find-desert|find-meadow|find-forest)
        seed=${FBM_SEED:-19}
        find=${scene#find-}
        light=-51,25
        ;;
    arch) seed=337; eye=-832,0,960; aim=-832,8,1060 ;;
    cavern) seed=93; eye=-768,-32,960; aim=-768,-24,1060 ;;
    ravine) seed=93; eye=64,-64,128; aim=-36,-45,128 ;;
    forest) seed=93; eye=-448,128,512; aim=-348,119,512 ;;
    mesa) seed=51; eye=-700,300,200; aim=100,140,200 ;;
    spire) seed=325; eye=-780,390,-840; aim=0,140,100 ;;
    fjord) seed=19; eye=-640,-64,576; aim=-740,-56,576 ;;
    high) seed=19; eye=-780,1200,-840; aim=0,520,100 ;;
    level) seed=19; eye=-780,720,-838; aim=-780,720,100 ;;
    *) source tools/highlands_views.sh; highlands_view "$scene" ;;
esac
# The gallery locations were scouted in Highlands. Explicit recipe and
# lighting settings always take precedence.
if [[ -n $light ]]; then
    : "${FBM_RECIPE:=highlands}"
    if [[ $FBM_RECIPE == highlands ]]; then
        : "${FBM_SUN:=$light}" "${FBM_WIND:=8,6}"
    fi
fi
speed=20
case "$find" in
    # Keep close-up benchmarks within the sight line to the plant.
    meadow|desert|forest) speed=0.5 ;;
esac
case "$mode" in
    play) options=(--play --size 1280x720) ;;
    render) options=(--frames 1 --size 1920x1080 --speed 0) ;;
    bench)
        options=(--frames "${FBM_FRAMES:-42}" --size 1280x720)
        # A straight flight along a downward gaze can enter solid ground
        # in a few frames. Keep water benchmarks on explicit tracks.
        case "$scene" in
            find-meadow|find-forest|find-desert) options+=(--speed 0 --turn 24) ;;
            seaweed) options+=(--fps 30 --end-eye -7.4,-92.9,726 --end-aim -8,-93,733) ;;
            seagrass) options+=(--fps 30 --mid-eye 35,-91.2,-430 --mid-aim 39,-92.2,-427
                --end-eye 39,-91.8,-429 --end-aim 42,-92,-423) ;;
            shallows) options+=(--fps 30 --mid-eye -1141,-95,553 --mid-aim -1136,-100,564
                --end-eye -1132,-94,555 --end-aim -1120,-94,557) ;;
            swim) options+=(--fps 30 --end-eye -1135,-94,546 --end-aim -1128,-94,544) ;;
            surface) options+=(--fps 30 --end-eye -1135,-95,546 --end-aim -1128,-87,544) ;;
            outcrop) options+=(--fps 30 --end-eye -1138,-86,556 --end-aim -1118,-86,537) ;;
            sandbar) options+=(--fps 30 --end-eye 26,-80,-381 --end-aim -7,-88,-401) ;;
            *) options+=(--speed 20) ;;
        esac
        ;;
    audit) options=(--frames 3 --size 400x225 --speed "$speed" --audit 419 --stats) ;;
    *) echo "Modes: play render bench audit" >&2; exit 2 ;;
esac
if [[ -n $find ]]; then
    options+=(--find "$find")
else
    options+=(--eye "$eye" --aim "$aim")
fi
if [[ -n ${FBM_SUN:-} ]]; then options+=(--sun "$FBM_SUN"); fi
if [[ -n ${FBM_CLOUDS:-} ]]; then options+=(--clouds "$FBM_CLOUDS"); fi
if [[ -n ${FBM_WIND:-} ]]; then options+=(--wind "$FBM_WIND" --time "${FBM_TIME:-0}"); fi
if [[ ${FBM_REFLECTIONS:-0} == 1 ]]; then options+=(--reflections); fi
binary=${FBM_BINARY:-target/release/volume_fbm}
if [[ ! -x "$binary" && -z ${FBM_BINARY:-} ]]; then
    cargo build --release --locked -p frontier-renderer --bin volume_fbm
fi
exec "$binary" "--${FBM_RECIPE:-wild}" --trees --beam "${FBM_BEAM:-4}" --temporal --split "${FBM_SPLIT:-auto}" \
    --seed "$seed" "${options[@]}" --out "$out/$scene-$mode.png"
