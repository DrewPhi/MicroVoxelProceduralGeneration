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
    "$binary" --highlands --trees --beam 4 --temporal --split 100 --size "$width" \
        --frames "$frames" --fps "$fps" --movie "$out/$name.mp4" --out "$out/$name.png" "$@"
    printf "file '%s.mp4'\n" "$name" >> "$out/shots.ffconcat"
}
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
ffmpeg -loglevel error -nostdin -n -f concat -safe 1 -i "$out/shots.ffconcat" \
    -c copy -movflags +faststart "$out/highlands.mp4"
echo "Saved $out/highlands.mp4"

