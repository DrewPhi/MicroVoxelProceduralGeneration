#!/usr/bin/env bash
# Run serially. Compare the last moving frame, then a short diagnostic run.
set -euo pipefail
cd "$(dirname "$0")/.."
out=${1:-output/motion-$(date +%Y%m%d-%H%M%S)}
mkdir -p "$out"
cargo build --locked --release -p frontier-renderer --bin volume_fbm --bin polynomial_ground
eye=-780,1200,-840
aim=0,520,100
target/release/polynomial_ground --width 1280 --height 720 --frames 48 --speed 10 --turn 0 \
  --seed 19 --eye "$eye" --target "$aim" --output "$out/heightfield" >"$out/heightfield.log" 2>&1
cat "$out/heightfield/report.json"
volume=(target/release/volume_fbm --size 1280x720 --seed 19 --speed 20 --eye "$eye" --aim "$aim" --cache --beam 8)
run() {
    local name=$1
    shift
    "${volume[@]}" "$@" --frames 42 --out "$out/$name.png" >"$out/$name.log" 2>&1
    printf '\n%s ' "$name"
    tail -1 "$out/$name.log"
    if [[ $name != alpine ]]; then cmp "$out/base.png" "$out/$name.png"; fi
    "${volume[@]}" "$@" --frames 3 --stats --out "$out/check.png" >"$out/$name.stats" 2>&1
    grep '^geometry_depth=' "$out/$name.stats" >"$out/$name.geometry"
    cmp "$out/base.geometry" "$out/$name.geometry"
    if [[ $name != alpine ]]; then
        grep '^geometry_depth_color=' "$out/$name.stats" >"$out/$name.digest"
        cmp "$out/base.digest" "$out/$name.digest"
    fi
}
run base
run packed --packed
run adaptive --adaptive
run temporal --temporal
run predict --predict
run four --packed --adaptive --temporal --predict
run split --split 56
run alpine --split 56 --alpine
run repeat
run fast --split 56 --temporal

# Same horizontal track after 8 and 2 warmup frames respectively. The
# volumetric viewer rounds its eye down to the native voxel grid.
target/release/polynomial_ground --width 1280 --height 720 --frames 48 --speed 10 --turn 0 \
  --seed 19 --eye -780,720,-840 --target -780,720,100 --output "$out/level2d" >"$out/level2d.log" 2>&1
cat "$out/level2d/report.json"
level() {
    local name=$1
    shift
    "${volume[@]}" --eye -780,720,-838 --aim -780,720,100 --frames 42 "$@" --out "$out/$name.png" >"$out/$name.log" 2>&1
    printf '\n%s ' "$name"
    tail -1 "$out/$name.log"
}
level levelBase
level levelFast --split 56 --temporal
cmp "$out/levelBase.png" "$out/levelFast.png"
level levelAlpine --split 56 --temporal --alpine --oblique

# This endpoint contains a simultaneous X/Y crossing. Compare depth
# bits as well as the image after replacing part of the streamed grid.
end_frame() {
    local name=$1
    shift
    target/release/volume_fbm --size 640x360 --seed 19 --aim -780,490,100 --stats --oblique --alpine \
        "$@" --out "$out/$name.png" >"$out/$name.log" 2>&1
    grep '^geometry_depth_color=' "$out/$name.log" >"$out/$name.digest"
}
end_frame cold --eye -780,490,-840 --frames 1
end_frame flight --eye -780,490,-1740 --speed 600 --frames 91 --packed --adaptive --temporal --split 56
cmp "$out/cold.digest" "$out/flight.digest"
cmp "$out/cold.png" "$out/flight.png"

# Frame 19 on this descent catches a beam whose predicted origin moved
# ahead of the empty region it had actually proved. Keep odd edge tiles.
descent() {
    local name=$1
    shift
    target/release/volume_fbm --highlands --trees --stats --frames 20 --size 321x181 \
        --seed 899 --eye -384,236,576 --aim -384,200,564 --speed 15 --fps 60 \
        "$@" --out "$out/$name.png" >"$out/$name.log" 2>&1
    grep '^geometry_depth_color=' "$out/$name.log" >"$out/$name.digest"
}
descent direct --beam 0 --split 100
descent predicted --beam 4 --temporal --split auto
cmp "$out/direct.digest" "$out/predicted.digest"

# Pixel (43,25) first enters the ocean just below its minimum height
# envelope. Stride 12068 includes this pixel in the native cell audit.
target/release/volume_fbm --highlands --trees --size 481x271 --frames 18 --fps 30 \
    --beam 4 --temporal --split auto --wind 29,17 --seed 19 \
    --eye -640,30,576 --aim -740,-90,576 \
    --end-eye -639.6136363636364,-21.772727272727273,576 \
    --end-aim -740,-95.02272727272727,569.8181818181819 \
    --audit 12068 --out "$out/trough.png" >"$out/trough.log" 2>&1
grep 'native CPU ray matches' "$out/trough.log"
