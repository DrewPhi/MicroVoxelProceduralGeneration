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
    -h|--help) echo "Usage: tools/play_earth.sh [fjord|divide|estuary|plains|canyon|forest|--seed NUMBER] [game flags]"; exit 0 ;;
    fjord) shift; set -- --seed 3295192659 --eye 52465.1400,662.0000,-59567.2900 --target 52489.7208,617.1414,-59481.3628 "$@" ;;
    divide) shift; set -- --seed 3158462102 --eye 45258.9600,863.3750,6349.2000 --target 45313.9129,841.9304,6429.9485 --sun-azimuth 315 --sun-elevation 16 "$@" ;;
    estuary) shift; set -- --seed 1204337756 --eye 34758.4900,762.2500,39521.2800 --target 34758.7517,717.1638,39610.5390 "$@" ;;
    plains) shift; set -- --seed 1891188885 --eye 24380.5900,498.6250,-57793.3100 --target 24428.8228,475.8188,-57708.7318 "$@" ;;
    canyon) shift; set -- --seed 3243568054 --eye 38638.0700,960.2500,-36471.9000 --target 38695.6842,907.4580,-36409.5012 --sun-azimuth 95 --sun-elevation 16 "$@" ;;
    forest) shift; set -- --seed 1985395558 --eye -47256.4000,787.4375,-30492.9100 --target -47199.0842,743.9380,-30423.4644 --sun-azimuth 315 --sun-elevation 16 "$@" ;;
esac
exec tools/play_highlands.sh random "$@" --player-edit off
