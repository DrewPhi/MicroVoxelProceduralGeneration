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
shot() {
    local name=$1
    shift
    "$binary" --highlands --trees --beam 4 --temporal --split "${FBM_SPLIT:-auto}" --size "$width" \
        --frames "$frames" --fps "$fps" --movie "$out/$name.mp4" --out "$out/$name.png" "$@"
    printf "file '%s.mp4'\n" "$name" >> "$out/shots.ffconcat"
}
case "${FBM_TOUR:-highlands}" in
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
*) echo "Choose FBM_TOUR=highlands or FBM_TOUR=coast" >&2; exit 2 ;;
esac
ffmpeg -loglevel error -nostdin -n -f concat -safe 1 -i "$out/shots.ffconcat" \
    -c copy -movflags +faststart "$out/highlands.mp4"
echo "Saved $out/highlands.mp4"

