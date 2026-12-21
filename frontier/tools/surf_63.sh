#!/usr/bin/env bash
set -eu
cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.."
case "${1:-sand}" in
 traverse) eye=-1062,5.8,-976; target=-1036,0,-984; wind=4,22 ;;
 sand) eye=-1049,2.5,-974; target=-1051,0,-978.6; wind=4,22 ;;
 low) eye=-1048,1.4,-976; target=-1052,0,-979; wind=4,22 ;;
 point) eye=2392,2,-114; target=2395,0,-110; wind=1,-22 ;;
 dune) eye=-1660,2,-873; target=-1663,0,-877; wind=3,22 ;;
 *) exit 2 ;;
esac
if (( $# )); then shift; fi
export FRONTIER_SURF="${FRONTIER_SURF:-1}"
exec "${SURF_BIN:-./run.sh}" --preset eroded --seed 7 --module-flora --eye "$eye" --target "$target" --weather clear --weather-wind "$wind" --weather-hour 14 --width 1280 --height 720 --msaa 1 --naadf off --capture-far 6000 --native-shading-filter off --render-scale 1 --walk off "$@"
