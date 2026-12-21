#!/usr/bin/env bash
# Candidate-only save directory. Leave existing 6.3 sessions untouched.
set -euo pipefail
cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.."
export FRONTIER_PHYSICS_64=1
unset FRONTIER_WATER_SAVE PHYSICS_BENCH_BIN
mkdir -p output/play64
export FRONTIER_WORLD_SAVE=output/play64/river-19.bin
exec tools/play_63.sh "$@"
