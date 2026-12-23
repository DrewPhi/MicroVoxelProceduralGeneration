#!/usr/bin/env bash
# A separate, unsaved world. Never replay Highlands edits on another source.
set -euo pipefail
cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.."
export FRONTIER_EARTH=1 FRONTIER_HIGHLANDS_SAVE=off
unset FRONTIER_PROJECT FRONTIER_STUDIO
if ! grep -aq FRONTIER_EARTH target/release/frontier; then
    echo 'Build the 6.8 release launcher first.' >&2
    exit 1
fi
case "${1:-}" in
    -h|--help) echo "Usage: tools/play_earth.sh [fjord|divide|estuary|plains|canyon|forest|taiga|desert|rainforest|savanna|tundra|marsh|--seed NUMBER] [game flags]"; exit 0 ;;
    fjord) shift; set -- --seed 3295192659 --eye 52465.1400,662.0000,-59567.2900 --target 52489.7208,617.1414,-59481.3628 "$@" ;;
    divide) shift; set -- --seed 3158462102 --eye 45258.9600,863.3750,6349.2000 --target 45313.9129,841.9304,6429.9485 --sun-azimuth 315 --sun-elevation 16 "$@" ;;
    estuary) shift; set -- --seed 1204337756 --eye 34758.4900,762.2500,39521.2800 --target 34758.7517,717.1638,39610.5390 "$@" ;;
    plains) shift; set -- --seed 1891188885 --eye 24380.5900,498.6250,-57793.3100 --target 24428.8228,475.8188,-57708.7318 "$@" ;;
    canyon) shift; set -- --seed 3243568054 --eye 38638.0700,960.2500,-36471.9000 --target 38695.6842,907.4580,-36409.5012 --sun-azimuth 95 --sun-elevation 16 "$@" ;;
    forest) shift; set -- --seed 1985395558 --eye -47256.4000,787.4375,-30492.9100 --target -47199.0842,743.9380,-30423.4644 --sun-azimuth 315 --sun-elevation 16 "$@" ;;
    taiga) shift; set -- --seed 2715813613 --eye -7062.8300,304.9400,-37093.3800 --target -7150.1928,264.2663,-37120.0895 "$@" ;;
    desert) shift; set -- --seed 1905371766 --eye 48029.0800,348.8800,-32554.8000 --target 48102.9874,308.2063,-32608.4968 "$@" ;;
    rainforest) shift; set -- --seed 4088837812 --eye 44196.7400,198.0000,58384.7600 --target 44112.0375,157.3263,58418.9820 "$@" ;;
    savanna) shift; set -- --seed 2385806244 --eye 21926.4700,349.8800,-15892.0300 --target 21889.3128,309.2063,-15975.4865 "$@" ;;
    tundra) shift; set -- --seed 63833704 --eye 21053.7600,274.5000,51585.8400 --target 20978.0237,233.8263,51636.9248 "$@" ;;
    marsh) shift; set -- --seed 2125248579 --eye -38341.3400,133.1900,49044.4700 --target -38251.1102,92.5163,49030.1790 "$@" ;;
esac
exec tools/play_highlands.sh random "$@" --player-edit off
