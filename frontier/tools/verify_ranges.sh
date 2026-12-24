#!/usr/bin/env bash
# Serial, paired 720p flights with native detail. Pass the saved original
# launcher, rebuilt launcher and a fresh report directory, in that order.
set -euo pipefail
old=$(realpath "${1:?original launcher required}")
new=$(realpath "${2:?new launcher required}")
out=$(realpath -m "${3:?output directory required}")
speed=80
frames=240
case "${4:-short}" in
    short) ;;
    long) speed=120; frames=3031 ;;
    *) echo "Expected short or long" >&2; exit 2 ;;
esac
mkdir "$out"
cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.."
flight() {
    local label=$1 binary=$2 seed=$3 eye=$4 target=$5
    FRONTIER_HIGHLANDS_BIN="$binary" tools/play_earth.sh --seed "$seed" --eye "$eye" --target "$target" \
        --route fly --route-clock frame --route-speed "$speed" --route-step 0.0166666667 \
        --benchmark-input-lock --uncapped --warmup 30 --frames "$frames" --report "$out/$label.json" \
        >"$out/$label.log" 2>&1
    tail -2 "$out/$label.log"
}
# The long paths traverse six kilometres, including multiple grid
# shifts. Alternate execution order to reduce warm-cache bias.
if [[ $frames == 3031 ]]; then
    flight inlet-before "$old" 1139517886 -44002.622518,369.190000,-64728.256629 -44089.225059,368.190000,-64678.256629
    flight inlet-after "$new" 1139517886 -44002.622518,369.190000,-64728.256629 -44089.225059,368.190000,-64678.256629
    flight trough-after "$new" 1100272788 16496.832397,1380.880000,38090.937507 16531.034411,1373.880000,38184.906769
    flight trough-before "$old" 1100272788 16496.832397,1380.880000,38090.937507 16531.034411,1373.880000,38184.906769
    flight basalt-before "$old" 2529891409 37170.062493,625.250000,9243.161437 37076.093231,619.250000,9208.959423
    flight basalt-after "$new" 2529891409 37170.062493,625.250000,9243.161437 37076.093231,619.250000,9208.959423
    exit 0
fi
flight needles-before "$old" 3278674121 -29411.62088,1420,-145.84489 -29385.7021,1385.798,-55.5208
flight needles-after "$new" 3278674121 -29411.62088,1420,-145.84489 -29385.7021,1385.798,-55.5208
flight valley-after "$new" 2956413312 -5269.78,622.25,41217.6 -5237.468,596.815,41308.754
flight valley-before "$old" 2956413312 -5269.78,622.25,41217.6 -5237.468,596.815,41308.754
flight crest-before "$old" 320248498 -6315.18,1006.6875,-38847.52 -6270.896,965.387,-38767.939
flight crest-after "$new" 320248498 -6315.18,1006.6875,-38847.52 -6270.896,965.387,-38767.939
