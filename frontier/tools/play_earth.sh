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
    -h|--help) echo "Usage: tools/play_earth.sh [fjord|divide|estuary|plains|canyon|forest|taiga|desert|rainforest|savanna|tundra|marsh|autumn|spires|bloom|heather|scarlet|poppy|lupine|ravine|basin|canopy|needles|channels|--seed NUMBER] [game flags]"; exit 0 ;;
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
    autumn) shift; set -- --seed 1718846597 --eye -33453.80000,448.31000,-40395.29000 --target -33361.08161,410.84934,-40395.29000 "$@" ;;
    spires) shift; set -- --seed 2268624694 --eye -28327.17000,947.12000,-56821.64000 --target -28395.78028,922.92781,-56753.02974 "$@" ;;
    bloom) shift; set -- --seed 3418275633 --eye -20847.21000,429.62000,37237.96000 --target -20912.77180,392.15934,37172.39819 "$@" ;;
    heather) shift; set -- --seed 260921552 --eye -5963.98000,108.81000,-9995.10000 --target -5898.41820,71.34934,-10060.66180 "$@" ;;
    scarlet) shift; set -- --seed 3904011487 --eye 56454.21000,418.81000,3406.43000 --target 56519.77180,381.34934,3340.86820 "$@" ;;
    poppy) shift; set -- --seed 2071347166 --eye 36798.92000,144.00000,-36704.95000 --target 36733.35819,106.53934,-36639.38821 "$@" ;;
    lupine) shift; set -- --seed 1520260402 --eye 42790.47000,127.44000,-49072.68000 --target 42856.03180,89.97934,-49007.11820 "$@" ;;
    ravine) shift; set -- --seed 421365268 --eye 36056.32000,737.00000,-28356.78000 --target 36124.93027,712.80781,-28425.39027 "$@" ;;
    basin) shift; set -- --seed 4099101428 --eye 46766.75000,1063.00000,36798.22000 --target 46863.77957,1038.80781,36798.22000 "$@" ;;
    canopy) shift; set -- --seed 1770764083 --eye -59160.12000,167.50000,-16361.08000 --target -59160.12001,130.03934,-16453.79839 --sun-azimuth 290 --sun-elevation 23 "$@" ;;
    needles) shift; set -- --seed 3278674121 --eye -29107.80000,1106.31250,1275.49000 --target -29082.27704,1068.39918,1364.43470 "$@" ;;
    channels) shift; set -- --seed 595505055 --eye -36064.85000,420.00000,-55710.00000 --target -36064.85001,364.08071,-55792.90376 "$@" ;;
esac
exec tools/play_highlands.sh random "$@" --player-edit off
