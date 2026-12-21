#!/usr/bin/env bash
set -eu
cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.."
case "${1:-shore}" in
 shore) eye=2000,3,-800; target=2002,1,-790 ;;
 flight) eye=2000,235,-3200; target=2002,233,-3190 ;;
 open) eye=0,7,-5500; target=1,5,-5490 ;;
 raft) eye=0,2,-1350; target=0,0.45,-1346; export FRONTIER_WAVE_RAFT=1 ;;
 bay) eye=0,5,-1350; target=1,3,-1340 ;;
 islands) eye=2500,19,-1200; target=2502,17,-1190 ;;
 beach) eye=2000,2,-830; target=1997,0,-820 ;;
 *) exit 2 ;;
esac
if (( $# )); then shift; fi
exec "${OCEAN_BIN:-./run.sh}" --preset eroded --seed 7 --module-flora --eye "$eye" --target "$target" --weather clear --weather-wind 15,6 --weather-hour 14 --width 1280 --height 720 --msaa 1 --naadf off --capture-far 6000 --native-shading-filter off --render-scale 1 --walk off "$@"
