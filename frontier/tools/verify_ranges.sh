#!/usr/bin/env bash
# Serial, native 16:9 flights. Use - to skip the baseline or pass the saved original
# launcher, rebuilt launcher and a fresh report directory, in that order.
set -euo pipefail
old=${1:?original launcher or - required}
if [[ $old != - ]]; then old=$(realpath -e "$old"); fi
new=$(realpath "${2:?new launcher required}")
out=$(realpath -m "${3:?output directory required}")
speed=80
frames=240
width=${5:-1280}
sampling=${6:-native}
workload=${7:-flight}
horizon=${8:-0}
route=fly
step=0.0166666667
case "$width" in 1280|1920) ;; *) echo "Unsupported flight width" >&2; exit 2 ;; esac
height=$((width * 9 / 16))
case "${4:-short}" in
    short) ;;
    quick) frames=120 ;;
    long) speed=120; frames=3031 ;;
    *) echo "Expected quick, short or long" >&2; exit 2 ;;
esac
mkdir "$out"
cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.."
mkdir -p output/engine
[[ /proc/self/fd/9 -ef output/engine/serial.lock ]] || exec 9>output/engine/serial.lock
flock 9
flight() {
    local label=$1 binary=$2 seed=$3 eye=$4 target=$5
    if [[ $binary == - ]]; then return 0; fi
    local display=native extend=0
    if [[ $label == *-after ]]; then display=$sampling; extend=$horizon; fi
    # Desktop comparison uses neither override, on both sides of the pair.
    local -a sampler=("FRONTIER_SAMPLING=$display")
    if [[ $sampling == default ]]; then
        sampler=(-u FRONTIER_SAMPLING -u FRONTIER_EVAL_MEADOW)
    fi
    env "${sampler[@]}" FRONTIER_EARTH_HORIZON="$extend" FRONTIER_HIGHLANDS_BIN="$binary" tools/play_earth.sh --seed "$seed" --eye "$eye" --target "$target" \
        --width "$width" --height "$height" \
        --route "$route" --route-clock frame --route-speed "$speed" --route-step "$step" \
        --benchmark-input-lock --uncapped --warmup 30 --frames "$frames" --report "$out/$label.json" \
        >"$out/$label.log" 2>&1 || { tail -20 "$out/$label.log" >&2; exit 1; }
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
if [[ $workload == stream || $workload == sonic || $workload == sonic40 ]]; then
    # Twelve seconds at 30 Hz. Stay on the same side of sea level,
    # turn across the window in both axes, then stress straight flight.
    # Both sonic routes cover four simulated seconds from the same poses.
    step=0.0333333333
    if [[ $workload == sonic40 ]]; then
        speed=1000 frames=160 step=0.025
    elif [[ $workload == sonic ]]; then
        speed=1000
    else
        frames=360 speed=240
    fi
    flight sound-before "$old" 1139517886 -44002.622518,369.190000,-64728.256629 -44089.225059,368.190000,-64678.256629
    flight sound-after "$new" 1139517886 -44002.622518,369.190000,-64728.256629 -44089.225059,368.190000,-64678.256629
    route=bank-return
    if [[ $workload == stream ]]; then speed=220; fi
    flight saddle-after "$new" 1100272788 16496.832397,1480.880000,38090.937507 16531.034411,1477.880000,38184.906769
    flight saddle-before "$old" 1100272788 16496.832397,1480.880000,38090.937507 16531.034411,1477.880000,38184.906769
    route=fly
    if [[ $workload == stream ]]; then speed=425; fi
    flight dash-before "$old" 3278674121 -29411.62088,3000,-145.84489 -29385.7021,2991.284,-55.5208
    flight dash-after "$new" 3278674121 -29411.62088,3000,-145.84489 -29385.7021,2991.284,-55.5208
    exit 0
fi
if [[ $workload == terrain ]]; then
    # Fixed cameras from renderer/tests/earth_views. Standard flights
    # rarely exercise a dense flower meadow or a steep mountain wall.
    speed=1.6
    flight flowers-before "$old" 3744885251 11150,6.15,19104 11219.840115,-9.493448,19173.840115
    flight flowers-after "$new" 3744885251 11150,6.15,19104 11219.840115,-9.493448,19173.840115
    speed=8
    flight woodland-after "$new" 2715813613 -6829,147.96,-36959 -6764.914362,105.698174,-36894.914362
    flight woodland-before "$old" 2715813613 -6829,147.96,-36959 -6764.914362,105.698174,-36894.914362
    speed=80
    flight cliffs-before "$old" 686158150 -30551.065658,1309.11,25642.065658 -30619.037130,1281.546264,25710.037130
    flight cliffs-after "$new" 686158150 -30551.065658,1309.11,25642.065658 -30619.037130,1281.546264,25710.037130
    exit 0
fi
if [[ $workload == meadow ]]; then
    # Look down at the slow part of the bloom ascent. Fly moves forward
    # along the look vector, so this timing route descends through the band.
    speed=0.75 step=0.0333333333
    flight overhead-before "$old" 3744885251 11148,84.95,19126 11154.162846,-14.66947,19132.162846
    flight overhead-after "$new" 3744885251 11148,84.95,19126 11154.162846,-14.66947,19132.162846
    exit 0
fi
if [[ $workload == motion ]]; then
    # One grounded turn, one low rolling reversal and a fast straight
    # crossing of multiple streaming windows. These are camera routes.
    route=walk-turn-return speed=1.6 step=0.0333333333
    flight glade-before "$old" 2715813613 -6829,117.25,-36959 -6759.159885,101.606552,-36889.159885
    flight glade-after "$new" 2715813613 -6829,117.25,-36959 -6759.159885,101.606552,-36889.159885
    route=bank-return speed=30 step=0.0666666667
    flight canopy-after "$new" 1718846597 -33306,115,-40607 -33237.4,90.8,-40538.4
    flight canopy-before "$old" 1718846597 -33306,115,-40607 -33237.4,90.8,-40538.4
    route=fly speed=425 step=0.05
    flight crossing-before "$old" 3278674121 -29411.62088,3000,-145.84489 -29385.7021,2965.798,-55.5208
    flight crossing-after "$new" 3278674121 -29411.62088,3000,-145.84489 -29385.7021,2965.798,-55.5208
    exit 0
fi
flight needles-before "$old" 3278674121 -29411.62088,1420,-145.84489 -29385.7021,1385.798,-55.5208
flight needles-after "$new" 3278674121 -29411.62088,1420,-145.84489 -29385.7021,1385.798,-55.5208
flight valley-after "$new" 2956413312 -5269.78,622.25,41217.6 -5237.468,596.815,41308.754
flight valley-before "$old" 2956413312 -5269.78,622.25,41217.6 -5237.468,596.815,41308.754
flight crest-before "$old" 320248498 -6315.18,1006.6875,-38847.52 -6270.896,965.387,-38767.939
flight crest-after "$new" 320248498 -6315.18,1006.6875,-38847.52 -6270.896,965.387,-38767.939
