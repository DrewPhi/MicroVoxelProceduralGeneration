#!/usr/bin/env bash
# W/S row, A/D steer, J/K/L ballast, H breach/patch, B bail, R reset, F5/F9 save/restore.
set -euo pipefail
cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.."
unset FRONTIER_WORLD_SAVE FRONTIER_SKIP FRONTIER_PICKAXE
export FRONTIER_PHYSICS_64=1 FRONTIER_HULL_TRIAL=1
if [[ ${1:-} == beach ]]; then shift; export FRONTIER_HULL_BEACH=1; set -- calm "$@"; fi
exec tools/rowboat_63.sh "$@"
