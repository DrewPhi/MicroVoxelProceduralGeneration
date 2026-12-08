#!/bin/bash
set -eu
d=$1
ffmpeg -hide_banner -loglevel error -y -framerate 60 -i "$d/%05d.png" -an -filter_threads 1 -vf "scale=1920:1080:flags=lanczos:out_color_matrix=bt709,format=yuv420p" -c:v libx264 -preset veryfast -crf 15 -threads 2 -colorspace bt709 -color_primaries bt709 -color_trc bt709 -movflags +faststart "$d.part.mp4"
mv "$d.part.mp4" "$d.mp4"
