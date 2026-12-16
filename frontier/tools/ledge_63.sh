#!/usr/bin/env bash
# Always keep the original standing ledge and the regular river game intact.
set -euo pipefail
cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.."
mkdir -p output/play63
if [[ -z "${FRONTIER_WORLD_SAVE:-}" ]]; then
    demo=$(mktemp -d output/play63/ledge.XXXXXXXX)
    export FRONTIER_WORLD_SAVE="$demo/session.bin"
    gzip -dc reference/fixtures/river-ledge-63.bin.gz > "$FRONTIER_WORLD_SAVE"
elif [[ ! -f "$FRONTIER_WORLD_SAVE" ]]; then
    echo "Expected an existing ledge session. Unset FRONTIER_WORLD_SAVE for a fresh ledge." >&2
    exit 1
fi
export FRONTIER_WATER_ANCHORS=1850.48,151.05,3660.75
export FRONTIER_CUT_LIGHT="${FRONTIER_CUT_LIGHT:-1}"
printf 'Ledge save %s\nPress Z once while aimed at the stone pillar.\n' "$FRONTIER_WORLD_SAVE"
exec tools/play_63.sh --eye 1862.40625,162.65625,3639.84375 --target 1844.40625,162.65625,3639.84375 "$@"
