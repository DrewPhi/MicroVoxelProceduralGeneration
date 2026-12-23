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
    narrows) seed=1122; eye=1536,-65,256; aim=1536,-47,384; light=-51,38 ;;
    spillway) seed=1036; eye=2112,-65,-128; aim=2112,-47,0; light=-57,23 ;;
    sandstone) seed=1213; eye=-1984,-65,-2432; aim=-1984,-47,-2304; light=-51,38 ;;
    keyhole) seed=1059; eye=-1408,-65,1664; aim=-1280,-47,1664; light=-51,38 ;;
    seaweed) seed=93; eye=-10.94,-93.12,721.31; aim=-9.94,-93.94,726.31; light=-61,58 ;;
    seagrass) seed=19; eye=32.88,-91.25,-426.75; aim=37.88,-92.06,-427.75; light=-61,58 ;;
    shallows) seed=93; eye=-1149,-93,548; aim=-1148,-101,566; light=-61,58 ;;
    swim) seed=93; eye=-1155,-94,551; aim=-1149,-94,550; light=-61,26 ;;
    surface) seed=93; eye=-1155,-95,551; aim=-1149,-87,550; light=-61,26 ;;
    lupines) seed=19; eye=-240.81,-58.38,46.94; aim=-234.81,-59.56,50.94; light=-132,29 ;;
    poppies) seed=19; eye=-301.62,-49.38,-96.88; aim=-295.62,-50.56,-92.88; light=-132,29 ;;
    meadow) seed=321; eye=352.06,89.56,678.75; aim=357.06,88.38,677.75; light=-132,29 ;;
    flutes) seed=567; eye=576,208,1152; aim=672,213,1152; light=-143,26 ;;
    pinnacle) seed=93; eye=-2560,576,1344; aim=-2048,574,1856; light=74,12 ;;
    monolith) seed=321; eye=-1600,512,-768; aim=-1088,510,-256; light=164,21 ;;
    skybridge) seed=554; eye=-448,256,-832; aim=-960,254,-320; light=-106,21 ;;
    outcrop) seed=93; eye=-1152.81,-88.75,563.62; aim=-1146.81,-89.81,562.62; light=-61,26 ;;
    marram) seed=19; eye=-239.50,-84.06,-156.81; aim=-233.50,-85.62,-157.81; light=-61,26 ;;
    sandbar) seed=19; eye=39.94,-85.75,-380.50; aim=33.94,-87.31,-379.50; light=-61,26 ;;
    forestbridge) seed=554; eye=1504,128,-448; aim=1404,131,-448; light=-42,22 ;;
    snowgate) seed=89; eye=992,148,1152; aim=892,164,952; light=-42,22 ;;
    seaarch) seed=321; eye=1024,32,448; aim=1124,39,248; light=140,24 ;;
    agave) seed=51; eye=-159.62,-41.62,-809.19; aim=-153.62,-42.06,-810.19; light=-92,33 ;;
    yucca) seed=51; eye=-256.12,-19.62,-731.62; aim=-250.12,-18.94,-732.62; light=-92,33 ;;
    archway) seed=51; eye=-441,-9,-207; aim=-341,3.4,-174.6; light=156,19 ;;
    dune) seed=51; eye=4,-87,-728; aim=0,-90,-743; light=-61,26 ;;
    cenote) seed=337; eye=-633.31,72.75,363; aim=-629.31,73.31,375; light=64,19 ;;
    vault) seed=337; eye=-827.12,-45.75,-262.19; aim=-823.12,-41.12,-250.19; light=64,19 ;;
    dripstone) seed=337; eye=8.31,-42,404.81; aim=20.31,-37.38,400.81; light=64,19 ;;
    strand) seed=19; eye=-172,-87,72; aim=-176,-90,57; light=-61,26 ;;
    cove) seed=44; eye=412,-87,968; aim=416,-90,983; light=-61,26 ;;
    lagoon) seed=93; eye=-1291.38,-64.56,912.62; aim=-1295.38,-63.25,900.62; light=-41,24 ;;
    arroyo) seed=44; eye=-1158.12,-21.81,-764.94; aim=-1146.12,-20.50,-768.94; light=-41,24 ;;
    ochre) seed=44; eye=-1218,13.19,-877.38; aim=-1230,14.50,-873.38; light=-41,24 ;;
    grotto) seed=44; eye=-1169.38,-72.06,-171.06; aim=-1181.38,-70.75,-167.06; light=-41,24 ;;
    timberline) seed=899; eye=-384,208,576; aim=-384,196,480; light=-52,30 ;;
    glacier) seed=567; eye=576,208,1152; aim=672,203,1152; light=38,30 ;;
    daybreak) seed=337; eye=-864,256,768; aim=-768,240,864; light=83,14 ;;
    caldera) seed=51; eye=1056,320,480; aim=1056,304,384; light=-52,14 ;;
    bridge) seed=51; eye=192,0,384; aim=288,-12,480; light=83,30 ;;
    portal) seed=337; eye=672,256,192; aim=768,268,192; light=38,30 ;;
    headland) seed=44; eye=384,-86,480; aim=480,-83,384; light=-7,12 ;;
    arch) seed=337; eye=-832,0,960; aim=-832,8,1060 ;;
    cavern) seed=93; eye=-768,-32,960; aim=-768,-24,1060 ;;
    ravine) seed=93; eye=64,-64,128; aim=-36,-45,128 ;;
    forest) seed=93; eye=-448,128,512; aim=-348,119,512 ;;
    mesa) seed=51; eye=-700,300,200; aim=100,140,200 ;;
    spire) seed=325; eye=-780,390,-840; aim=0,140,100 ;;
    fjord) seed=19; eye=-640,-64,576; aim=-740,-56,576 ;;
    high) seed=19; eye=-780,1200,-840; aim=0,520,100 ;;
    level) seed=19; eye=-780,720,-838; aim=-780,720,100 ;;
    *) echo "Scenes: find-arch find-cavern find-summit find-gorge find-desert find-meadow find-forest arch cavern ravine forest mesa spire fjord high level timberline glacier daybreak caldera bridge portal headland lagoon arroyo ochre grotto strand cove cenote vault dripstone archway dune agave yucca forestbridge snowgate seaarch outcrop marram sandbar flutes pinnacle monolith skybridge lupines poppies meadow swim surface shallows seaweed seagrass narrows spillway sandstone keyhole" >&2; exit 2 ;;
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
