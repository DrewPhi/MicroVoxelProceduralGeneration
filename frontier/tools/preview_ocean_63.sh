#!/usr/bin/env bash
# Repeat the paired capture and the four full-width scenes at 30 Hz.
set -euo pipefail
cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.."
out=${1:?usage: tools/preview_ocean_63.sh NEW_DIRECTORY [BASELINE_EXECUTABLE]}
command -v ffmpeg >/dev/null
command -v ffprobe >/dev/null
mkdir -p -- "$(dirname -- "$out")"
mkdir -- "$out"
unset FRONTIER_WAVE_RAFT FRONTIER_PICK_REPLAY
export FRONTIER_FIXED_REPLAY=1
for scene in oldBay bay islands raft shore; do
    dir="$out/final-$scene"
    camera=$scene
    args=(--route static)
    export OCEAN_BIN=./run.sh FRONTIER_OCEAN=1
    case $scene in
        oldBay) dir="$out/oldBay"; camera=bay; export OCEAN_BIN="${2:-./run.sh}" FRONTIER_OCEAN=0 ;;
        islands) args=(--route fly --route-speed 35 --weather regional) ;;
        raft) args+=(--weather-wind 12,4) ;;
        shore) args+=(--weather convective --weather-wind 23,9) ;;
    esac
    mkdir -- "$dir"
    FRONTIER_RECORD_FRAMES="$dir" tools/ocean_63.sh "$camera" --benchmark-input-lock --uncapped \
        --warmup 0 "${args[@]}" --route-clock frame --route-step 0.03333333333333333 \
        --frames 150 --report "$dir.json"
done
cd -- "$out"
label="x=32:y=30:fontcolor=white:fontsize=22:box=1:boxborderw=10:boxcolor=0x071824@0.72"
ffmpeg -nostdin -v error -framerate 30 -i oldBay/%06d.png -framerate 30 -i final-bay/%06d.png -framerate 30 -i final-islands/%06d.png -framerate 30 -i final-raft/%06d.png -framerate 30 -i final-shore/%06d.png \
-filter_complex "[0:v]crop=640:720,drawtext=text='BEFORE   /   Local ripples':$label[a];[1:v]split[full][right];[right]crop=640:720,drawtext=text='6.3   /   Ocean waves':$label[b];[a][b]hstack[ab];[full]drawtext=text='Bay   /   6 km view':$label[bay];[2:v]drawtext=text='Low flight   /   Regional weather':$label[fly];[3:v]drawtext=text='Buoyancy   /   Free-floating plank':$label[raft];[4:v]drawtext=text='Shore   /   Strong wind':$label[shore];[ab][bay][fly][raft][shore]concat=n=5:v=1:a=0[out]" -map '[out]' -c:v libx264 -threads 4 -crf 15 -pix_fmt yuv420p -movflags +faststart -n Ocean63.mp4
ffprobe -v error -show_entries stream=width,height,duration,nb_frames -of csv Ocean63.mp4
ffmpeg -nostdin -v error -xerror -i Ocean63.mp4 -f null -
cp final-islands/000091.png Ocean63.png
