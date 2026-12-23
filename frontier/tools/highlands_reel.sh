#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."
out=${1:-output/highlands-reel}
width=${FBM_SIZE:-1280x720}
frames=${FBM_FRAMES:-135}
fps=${FBM_FPS:-30}
binary=${FBM_BINARY:-target/release/volume_fbm}
mkdir -p "$out"
if [[ ! -x "$binary" ]]; then
    cargo build --release --locked -p frontier-renderer --bin volume_fbm
fi
if [[ -e "$out/highlands.mp4" ]]; then
    echo "Select a new output folder to keep the existing reel." >&2
    exit 1
fi
: > "$out/shots.ffconcat"
extra=()
if [[ ${FBM_REFLECTIONS:-0} == 1 ]]; then extra+=(--reflections); fi
shot() {
    local name=$1
    shift
    "$binary" "${extra[@]}" --highlands --trees --beam 4 --temporal --split "${FBM_SPLIT:-auto}" --size "$width" \
        --frames "$frames" --fps "$fps" --movie "$out/$name.mp4" --out "$out/$name.png" "$@"
    printf "file '%s.mp4'\n" "$name" >> "$out/shots.ffconcat"
}
case "${FBM_TOUR:-highlands}" in
survey)
    # One untouched location from every search mode. Pan from a fixed
    # native cell so even a slow movement has a distinct ray per frame.
    shot summit --seed 8423 --sun -51,25 --clouds .45 --wind 7,9 --find summit --pan 38
    shot forest --seed 19 --sun -51,25 --clouds .45 --wind 4,5 --find forest --pan -34
    shot meadow --seed 44 --sun -51,25 --clouds .45 --wind 4,5 --find meadow --pan -26
    shot desert --seed 3129 --sun -51,25 --clouds .35 --wind 4,5 --find desert --pan 35
    shot cavern --seed 8423 --sun -51,25 --clouds .45 --wind 1,2 --find cavern --pan 34
    shot gorge --seed 3129 --sun -51,25 --clouds .48 --wind 6,4 --find gorge --pan -39
    shot arch --seed 554 --sun 145,18 --clouds .45 --wind 4,5 --find arch --pan -36
    ;;
discovery)
    # Search the generated field each time. No eye or target coordinates.
    shot arch-8423 --seed 8423 --sun 61,38 --clouds .45 --wind 4,5 --find arch --fly-through
    shot arch-3129 --seed 3129 --sun 145,18 --clouds .45 --wind 4,5 --find arch --fly-through
    shot arch-44 --seed 44 --sun -51,25 --clouds .45 --wind 4,5 --find arch --fly-through
    shot arch-554 --seed 554 --sun 145,18 --clouds .45 --wind 4,5 --find arch --fly-through
    ;;
channels)
    shot sandstone --seed 1213 --sun -51,38 --clouds .41 --wind 2,1 \
        --eye -1984,-68,-2448 --aim -1984,-61,-2318 --mid-eye -1999,-75,-2404 --mid-aim -2015,-65,-2274 \
        --end-eye -2013,-78,-2360 --end-aim -2012,-62,-2230
    shot narrows --seed 1122 --sun -51,38 --clouds .41 --wind 1,3 \
        --eye 1536,-73,255 --aim 1536,-62,383 --mid-eye 1534,-80,315 --mid-aim 1530,-71,443 \
        --end-eye 1533,-83,375 --end-aim 1532,-73,503
    shot cove --seed 44 --sun -61,26 --clouds .31 --wind 1,1 \
        --eye 411,-86,963 --aim 417,-87,978 --mid-eye 412,-87,968 --mid-aim 416,-87,983 \
        --end-eye 413,-88,973 --end-aim 417,-86,988
    shot keyhole --seed 1059 --sun -51,38 --clouds .41 --wind 3,4 \
        --eye -1428,-72,1664 --aim -1300,-60,1664 --mid-eye -1390,-77,1664 --mid-aim -1262,-67,1658 \
        --end-eye -1352,-79,1659 --end-aim -1224,-71,1649
    shot spillway --seed 1036 --sun -57,23 --clouds .41 --wind 2,3 \
        --eye 2112,-71,-154 --aim 2112,-58,-26 --mid-eye 2112,-78,-100 --mid-aim 2110,-63,28 \
        --end-eye 2116,-82,-46 --end-aim 2122,-61,82
    shot headland --seed 44 --sun -7,12 --clouds .49 --wind 3,2 \
        --eye 372,-81,492 --aim 469,-76,397 --mid-eye 384,-86,480 --mid-aim 480,-83,384 \
        --end-eye 398,-87,470 --end-aim 495,-81,379
    ;;
passage)
    shot highlands --seed 554 --sun -69,12 --clouds .56 --wind 7,9 --route tools/highlands_passage.txt
    echo "Saved $out/highlands.mp4"
    exit 0
    ;;
submerged)
    shot seaweed --seed 93 --sun -61,58 --clouds .32 --wind 10,13 \
        --eye -12.94,-85,712 --aim -10.94,-86,722 --mid-eye -10.54,-92.81,720.51 --mid-aim -10.24,-93.94,726.31 \
        --end-eye -7.4,-92.9,726 --end-aim -8,-93,733
    shot seagrass --seed 19 --sun -61,58 --clouds .32 --wind 10,13 \
        --eye 32.88,-91.25,-426.75 --aim 37.88,-92.06,-427.75 --mid-eye 35,-91.2,-430 --mid-aim 39,-92.2,-427 \
        --end-eye 39,-91.8,-429 --end-aim 42,-92,-423
    shot shallows --seed 93 --sun -61,58 --clouds .42 --wind 10,13 \
        --eye -1149,-93,548 --aim -1148,-101,566 --mid-eye -1141,-95,553 --mid-aim -1136,-100,564 \
        --end-eye -1132,-94,555 --end-aim -1120,-94,557
    shot surface --seed 93 --sun -61,40 --clouds .4 --wind 12,15 \
        --eye -1155,-95,551 --aim -1149,-87,550 --mid-eye -1148,-91,549 --mid-aim -1140,-88,548 \
        --end-eye -1135,-84,546 --end-aim -1121,-84,544
    ;;
habitats)
    shot lupines --seed 19 --sun -132,29 --clouds .43 --wind 8,6 \
        --eye -240.81,-58.38,46.94 --aim -234.81,-59.56,50.94 --mid-eye -238,-57,47 --mid-aim -233,-58,51 \
        --end-eye -232,-54,48 --end-aim -219,-55,55
    shot yucca --seed 51 --sun -92,33 --clouds .31 --wind 6,4 \
        --eye -256.12,-19.62,-731.62 --aim -250.12,-18.94,-732.62 --mid-eye -250,-18,-737 --mid-aim -242,-19,-735 \
        --end-eye -238,-15,-743 --end-aim -214,-21,-745
    shot cenote --seed 337 --sun 64,19 --clouds .34 --wind 4,2 \
        --eye -633.31,72.75,363 --aim -629.31,73.31,375 --mid-eye -630,75,372 --mid-aim -623,76,388 \
        --end-eye -628,79,391 --end-aim -613,91,430
    shot vault --seed 337 --sun 64,19 --clouds .31 --wind 4,2 \
        --eye -827.12,-45.75,-262.19 --aim -823.12,-41.12,-250.19 --mid-eye -820,-54,-242 --mid-aim -811,-45,-213 \
        --end-eye -806,-74,-201 --end-aim -789,-78,-144
    shot dripstone --seed 337 --sun 64,19 --clouds .34 --wind 6,7 \
        --eye 8.31,-42,404.81 --aim 20.31,-37.38,400.81 --mid-eye 25,-44,400 --mid-aim 45,-39,391 \
        --end-eye 57,-48,387 --end-aim 133,-48,350
    shot sandbar --seed 19 --sun -61,26 --clouds .39 --wind 8,6 \
        --eye 39.94,-85.75,-380.50 --aim 33.94,-87.31,-379.50 --mid-eye 35,-84,-378 --mid-aim 24,-86,-380 \
        --end-eye 26,-80,-381 --end-aim -7,-88,-401
    shot outcrop --seed 93 --sun -153,11 --clouds .54 --wind 14,10 --time 9 \
        --eye -1152.81,-88.75,563.62 --aim -1146.81,-89.81,562.62 --mid-eye -1147,-88,561 --mid-aim -1140,-89,557 \
        --end-eye -1138,-86,556 --end-aim -1118,-86,537
    ;;
summits)
    shot flutes --seed 567 --sun -143,26 --clouds .41 --wind 8,6 \
        --eye 576,208,1152 --aim 672,213,1152 --mid-eye 596,217,1154 --mid-aim 694,225,1128 \
        --end-eye 620,231,1168 --end-aim 720,237,1103
    shot pinnacle --seed 93 --sun 74,12 --clouds .59 --wind 7,9 \
        --eye -2768,483,1766 --aim -2048,610,1856 --mid-eye -2560,576,1344 --mid-aim -2048,574,1856 \
        --end-eye -2138,714,1136 --end-aim -2048,527,1856
    shot monolith --seed 321 --sun 164,21 --clouds .49 --wind 8,6 \
        --eye -1340,347,-1016 --aim -1088,482,-256 --mid-eye -1600,512,-768 --mid-aim -1088,510,-256 \
        --end-eye -1746,650,-319 --end-aim -1088,380,-256
    shot skybridge --seed 554 --sun -106,21 --clouds .49 --wind 7,9 \
        --eye -448,256,-832 --aim -960,254,-320 --mid-eye -650,240,-108 --mid-aim -794,270,308 \
        --end-eye -908,265,616 --end-aim -1010,199,1100
    ;;
crossings)
    shot forestbridge --seed 554 --sun -42,22 --clouds .50 --wind 9,7 \
        --eye 1504,128,-448 --aim 1404,131,-448 --end-eye 512,128,-448 --end-aim 412,116,-458
    shot snowgate --seed 89 --sun -42,22 --clouds .50 --wind 12,7 \
        --eye 992,148,1152 --aim 892,164,952 --end-eye 444,148,56 --end-aim 373,114,-156
    shot seaarch --seed 321 --sun 140,24 --clouds .44 --wind 8,6 \
        --eye 1024,32,448 --aim 1124,39,248 --end-eye 1536,32,-576 --end-aim 1693,23,-737
    ;;
archway)
    shot passage --seed 51 --sun 156,19 --clouds .42 --wind 7,8 \
        --eye -941,-71,-369 --aim -841,-53,-336.6 --end-eye 579,117.48,123.48 --end-aim 679,116.48,145
    ;;
highlands)
    shot sunrise --seed 19 --sun 93,10 --clouds .55 --wind 11,8 \
        --eye -780,720,-838 --aim -780,702,100 --end-eye -720,660,-645 --end-aim -780,600,100
    shot woodland --seed 93 --sun 93,10 --clouds .57 --wind 9,6 \
        --eye -448,128,512 --aim -348,119,512 --end-eye -433,129,518 --end-aim -334,115,498
    shot arch --seed 337 --sun 138,22 --clouds .49 --wind 4,10 \
        --eye -832,0,960 --aim -832,8,1060 --end-eye -832,5,986 --end-aim -820,22,1090
    shot grotto --seed 93 --sun 148,32 --clouds .46 --wind 3,5 \
        --eye -768,-32,960 --aim -768,-24,1060 --end-eye -765,-38,991 --end-aim -778,-32,1100
    shot breakers --seed 19 --sun 172,9 --clouds .5 --wind 12,15 --time 9 \
        --eye -640,-87.5,576 --aim -740,-90,576 --end-eye -650,-88,577 --end-aim -740,-82,568
    ;;
coast)
    shot daybreak --seed 337 --sun 83,14 --clouds .48 --wind 10,7 \
        --eye -864,256,768 --aim -768,240,864 --end-eye -800,266,812 --end-aim -687,228,928
    shot timberline --seed 899 --sun -52,30 --clouds .46 --wind 8,6 \
        --eye -384,208,576 --aim -384,196,480 --end-eye -391,207,559 --end-aim -410,194,479
    shot portal --seed 337 --sun 38,30 --clouds .5 --wind 9,5 \
        --eye 672,256,192 --aim 768,268,192 --end-eye 859,271,188 --end-aim 958,246,210
    shot bridge --seed 51 --sun 83,30 --clouds .5 --wind 9,9 \
        --eye 192,0,384 --aim 288,-12,480 --end-eye 245,-22,420 --end-aim 331,-57,490
    shot storm --seed 19 --sun -51,24 --clouds .92 --wind 20,26 --time 9 \
        --eye -640,-87.5,576 --aim -740,-90,576 --end-eye -650,-87.7,578 --end-aim -740,-83,568
    shot caldera --seed 51 --sun -52,14 --clouds .5 --wind 11,8 \
        --eye 1056,320,480 --aim 1056,304,384 --end-eye 1095,331,412 --end-aim 1075,299,310
    ;;
biomes)
    shot ridgeline --seed 567 --sun 38,20 --clouds .47 --wind 11,5 \
        --eye 576,208,1152 --aim 672,213,1152 --end-eye 620,231,1168 --end-aim 708,214,1090
    shot gorge --seed 93 --sun 101,35 --clouds .52 --wind 8,6 \
        --eye 57,-55,126 --aim -36,-48,128 --end-eye 13,-51,124 --end-aim -68,-42,139
    shot arroyo --seed 44 --sun -41,24 --clouds .35 --wind 6,3 \
        --eye -1158.12,-21.81,-764.94 --aim -1146.12,-20.5,-768.94 --end-eye -1145,-18,-767 --end-aim -1126,-20,-774
    shot ochre --seed 44 --sun -41,24 --clouds .41 --wind 9,8 \
        --eye -1218,13.19,-877.38 --aim -1230,14.5,-873.38 --end-eye -1232,19,-875 --end-aim -1251,10,-870
    shot grotto --seed 44 --sun 100,19 --clouds .32 --wind 6,4 \
        --eye -1169.38,-72.06,-171.06 --aim -1181.38,-70.75,-167.06 --end-eye -1201,-69,-162 --end-aim -1230,-74,-154
    shot lagoon --seed 93 --sun -41,24 --clouds .34 --wind 9,6 \
        --eye -1291.38,-64.56,912.62 --aim -1295.38,-63.25,900.62 --end-eye -1296,-62,899 --end-aim -1300,-66,880
    shot islands --seed 93 --sun 176,11 --clouds .54 --wind 9,7 \
        --eye 526.25,29.19,-573.19 --aim 514.25,30.5,-569.19 --end-eye 490,47,-568 --end-aim 392,14,-570
    ;;
*) echo "Choose FBM_TOUR=highlands, passage, channels, survey, discovery, coast, archway, crossings, summits, habitats, submerged or biomes" >&2; exit 2 ;;
esac
ffmpeg -loglevel error -nostdin -n -f concat -safe 1 -i "$out/shots.ffconcat" \
    -c copy -movflags +faststart "$out/highlands.mp4"
echo "Saved $out/highlands.mp4"
