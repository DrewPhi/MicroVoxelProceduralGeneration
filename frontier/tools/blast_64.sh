#!/usr/bin/env bash
# Unsaved, moving-camera pressure pulse trial. One simultaneous burst per
# tree. Example: ./tools/blast_64.sh 6 --seconds 45 --report output/blast.json
set -euo pipefail
cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.."
# The standard recuts target the same wood removed by the pulse.
for arg in "$@"; do
    if [[ "$arg" == --repeat ]]; then
        echo "Use grove_motion.sh for repeated stump cuts." >&2
        exit 2
    fi
done
export FRONTIER_GROVE_BLAST=1
exec ./tools/grove_motion.sh "$@"
