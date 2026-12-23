#!/usr/bin/env bash
# Pass an existing reference directory as the second argument to check each image.
set -euo pipefail
cd "$(dirname "$0")/.."
out=${1:-output/wild-bench}
ref=${2:-}
mkdir -p "$out"
for scene in high level arch ravine cavern; do
    tools/fbm_wild.sh "$scene" bench "$out" >"$out/$scene.log" 2>&1 || { tail "$out/$scene.log"; exit 1; }
    printf '%-8s ' "$scene"
    grep '^n=' "$out/$scene.log"
    if [[ -n $ref ]]; then
        cmp "$ref/$scene-bench.png" "$out/$scene-bench.png"
    fi
done
