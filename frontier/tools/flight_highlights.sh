#!/usr/bin/env bash
# A small, shareable cut of the complete flights. Each excerpt plays at source speed.
set -euo pipefail
cd -- "$(dirname -- "${BASH_SOURCE[0]}")/../output/flight-new"
tmp=$(mktemp -d ./edit.XXXXXX)
trap 'rm -f -- "$tmp"/*.ts "$tmp"/cuts.txt; rmdir -- "$tmp"' EXIT
cut_flight() {
    local source=$1 start=$2 length=$3 part=$4
    ffmpeg -nostdin -loglevel error -ss "$start" -i "$source.mp4" -t "$length" -an \
        -vf scale=1280:720 -pix_fmt yuv420p -c:v libx264 -threads 4 -preset veryfast \
        -crf 20 -f mpegts "$tmp/$part.ts"
    printf "file '%s.ts'\n" "$part" >> "$tmp/cuts.txt"
}
cut_flight coastal 34 7 coast
cut_flight land-latest 0 4 range
cut_flight canopy-new 9 6 woods
cut_flight spikes 12 5 floor
cut_flight splash 0 4 waterfall
cut_flight ascend 0 27 climb
ffmpeg -nostdin -loglevel error -f concat -i "$tmp/cuts.txt" -c copy -movflags +faststart -y highlights.mp4
