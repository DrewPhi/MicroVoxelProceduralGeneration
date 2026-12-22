#!/usr/bin/env bash
# Resolve caller paths before switching to the engine directory.
set -euo pipefail
if [[ $# -eq 0 || $1 == --help ]]; then
    echo 'Usage: tools/project.sh PROJECT.json [--until TICKS | --headless TICKS [--query QUERY.json] [--restore INPUT.bin] [--checkpoint OUTPUT.bin]] [viewer options]'
    exit 0
fi
FRONTIER_PROJECT=$(realpath -e -- "$1")
export FRONTIER_PROJECT
shift
unset FRONTIER_PROJECT_UNTIL FRONTIER_WORLD_SAVE FRONTIER_PROJECT_TICKS FRONTIER_PROJECT_RESTORE FRONTIER_PROJECT_CHECKPOINT FRONTIER_PROJECT_QUERIES
if [[ ${1:-} == --until ]]; then
    export FRONTIER_PROJECT_UNTIL="${2:?expected tick count}"
    shift 2
elif [[ ${1:-} == --headless ]]; then
    export FRONTIER_PROJECT_TICKS="${2:?expected tick count}"
    shift 2
    while (( $# )); do
        case "$1" in
            --query) FRONTIER_PROJECT_QUERIES=$(realpath -e -- "${2:?expected query path}") ;;
            --restore) FRONTIER_PROJECT_RESTORE=$(realpath -e -- "${2:?expected input path}") ;;
            --checkpoint) FRONTIER_PROJECT_CHECKPOINT=$(realpath -m -- "${2:?expected output path}") ;;
            *) break ;;
        esac
        shift 2
    done
    if [[ -n ${FRONTIER_PROJECT_CHECKPOINT:-} ]]; then
        if [[ $FRONTIER_PROJECT_CHECKPOINT == "$FRONTIER_PROJECT" || $FRONTIER_PROJECT_CHECKPOINT == "${FRONTIER_PROJECT_QUERIES:-}" ]]; then
            echo "Choose a checkpoint path distinct from input JSON" >&2
            exit 2
        fi
        mkdir -p -- "$(dirname -- "$FRONTIER_PROJECT_CHECKPOINT")"
    fi
    export FRONTIER_PROJECT_RESTORE FRONTIER_PROJECT_CHECKPOINT FRONTIER_PROJECT_QUERIES
fi
export FRONTIER_PHYSICS_64=1
cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.."
exec ./run.sh --preset eroded --module-flora --seed 19 --width 1280 --height 720 \
    --capture-far 6000 --weather off --naadf off --voxel-filter off --msaa 1 --native-shading-filter off \
    --render-scale 1 --walk off --red-pickaxe "$@"
