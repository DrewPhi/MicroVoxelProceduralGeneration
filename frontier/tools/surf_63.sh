#!/usr/bin/env bash
set -eu
cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.."
case "${1:-sand}" in
 sand) center=-1051,-978.375; eye=-1049,2.5,-974; target=-1051,0,-978.6; wind=4,22 ;;
 low) center=-1051,-978.375; eye=-1048,1.4,-976; target=-1052,0,-979; wind=4,22 ;;
 point) center=2394,-110.375; eye=2392,2,-114; target=2395,0,-110; wind=1,-22 ;;
 dune) center=-1662,-876.5625; eye=-1660,2,-873; target=-1663,0,-877; wind=3,22 ;;
 *) exit 2 ;;
esac
if (( $# )); then shift; fi
export FRONTIER_SURF="${FRONTIER_SURF:-$center}"
exec "${SURF_BIN:-./run.sh}" --preset eroded --seed 7 --module-flora --eye "$eye" --target "$target" --weather clear --weather-wind "$wind" --weather-hour 14 --width 1280 --height 720 --msaa 1 --naadf off --capture-far 6000 --native-shading-filter off --render-scale 1 --walk off "$@"
