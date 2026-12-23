#!/usr/bin/env bash
# Run serially on one GPU. Diagnostics stay outside the timed runs.
set -euo pipefail
cd "$(dirname "$0")/.."
out="${1:-output/visibility-$(date +%Y%m%d-%H%M%S)}"
mkdir -p "$out"
cargo build --locked --release -p frontier-renderer --bin volume_fbm --bin polynomial_ground
eye=-780,1200,-840
aim=0,520,100
target/release/polynomial_ground --width 1280 --height 720 --frames 30 --speed 0 --turn 0 \
  --seed 19 --eye "$eye" --target "$aim" --output "$out/heightfield" >"$out/heightfield.log" 2>&1
cat "$out/heightfield/report.json"
printf '\n'
volume=(target/release/volume_fbm --size 1280x720 --speed 0 --eye "$eye" --aim "$aim")
compare_mode() {
  local name=$1
  shift
  "${volume[@]}" "$@" --frames 24 --out "$out/$name.png" >"$out/$name.log" 2>&1
  "${volume[@]}" "$@" --frames 1 --stats --out "$out/check.png" >"$out/$name.stats" 2>&1
  cmp "$out/base.png" "$out/$name.png"
  cmp "$out/base.png" "$out/check.png"
  grep '^geometry_depth_color=' "$out/$name.stats" >"$out/$name.digest"
  cmp "$out/base.digest" "$out/$name.digest"
  printf '%s ' "$name"
  grep '^steps_per_pixel=' "$out/$name.stats"
  tail -1 "$out/$name.log"
}
compare_mode base
compare_mode exact --exact
compare_mode beam --beam 8
compare_mode cache --cache
compare_mode shared --cache --beam 8
compare_mode small --cache --beam 4
compare_mode large --cache --beam 16
compare_mode combined --cache --beam 8 --exact
echo "Results in $out"
