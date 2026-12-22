#!/usr/bin/env bash
# From frontier/ run
#   tools/trace_64.sh record output/first-trip [world options...]
#   tools/trace_64.sh play   output/first-trip [world options...]
# Repeat simulation-affecting options on playback. Paths for DIR are relative
# to the caller. FRONTIER_SHARED_SAVE and FRONTIER_HULL_FILE on record follow
# world_64.sh and resolve relative to frontier/. A missing save starts fresh.
# Both runs use a private copy for autosave. F5/F9 are disabled. The tape directory
# becomes playable only after a successful exit with a nonempty trace.bin.
set -euo pipefail
umask 077
fail() { printf 'trace_64: %s\n' "$*" >&2; exit 1; }
if [[ $# -lt 2 || ( $1 != record && $1 != play ) || -z $2 ]]; then
    printf 'usage: %s {record NEW_DIR|play DIR} [world options...]\n' "$0" >&2
    exit 2
fi
mode=$1
dir=$2
shift 2
[[ $dir = /* ]] || dir="$PWD/$dir"
cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.."
unset FRONTIER_TRACE_RECORD FRONTIER_TRACE_PLAY
if [[ $mode == record ]]; then
    mkdir -p -- "$(dirname -- "$dir")"
    mkdir -- "$dir" || fail "record needs a new directory: $dir"
    source_save=${FRONTIER_SHARED_SAVE:-output/play64/shared-19.bin}
    start=fresh
    if [[ -e $source_save || -L $source_save ]]; then
        [[ -f $source_save && -s $source_save ]] || fail "invalid save: $source_save"
        cp -- "$source_save" "$dir/start.bin"
        start=saved
    fi
    hull=stock
    if [[ -n ${FRONTIER_HULL_FILE:-} ]]; then
        [[ -f $FRONTIER_HULL_FILE && -s $FRONTIER_HULL_FILE ]] || fail "invalid hull file"
        cp -- "$FRONTIER_HULL_FILE" "$dir/start.hull"
        hull=custom
    fi
    # Rust opens this with create_new. Do not pre-create or truncate it.
    export FRONTIER_TRACE_RECORD="$dir/trace.bin"
else
    [[ -f $dir/complete && -f $dir/trace.bin && -s $dir/trace.bin ]] ||
        fail "missing or incomplete recording: $dir"
    read -r start hull < "$dir/complete" || fail "invalid recording marker"
    case "$start $hull" in
        "fresh stock"|"fresh custom"|"saved stock"|"saved custom") ;;
        *) fail "invalid recording marker" ;;
    esac
    export FRONTIER_TRACE_PLAY="$dir/trace.bin"
fi

unset FRONTIER_HULL_FILE
if [[ $hull == custom ]]; then
    [[ -f $dir/start.hull && -s $dir/start.hull ]] || fail "missing recorded hull"
    export FRONTIER_HULL_FILE="$dir/start.hull"
fi
scratch=$(mktemp -d "${TMPDIR:-/tmp}/frontier-trace.XXXXXXXX")
cleanup_trace_save() {
    rm -f -- "$scratch/shared.bin" "$scratch"/shared.bin.*.tmp
    rmdir -- "$scratch"
}
trap cleanup_trace_save EXIT
export FRONTIER_SHARED_SAVE="$scratch/shared.bin"
if [[ $start == saved ]]; then
    [[ -f $dir/start.bin && -s $dir/start.bin ]] || fail "missing recorded save"
    cp -- "$dir/start.bin" "$FRONTIER_SHARED_SAVE"
    chmod u+w "$FRONTIER_SHARED_SAVE"
fi
tools/world_64.sh "$@"
if [[ $mode == record ]]; then
    [[ -f $dir/trace.bin && -s $dir/trace.bin ]] || fail "engine did not record a trace"
    printf '%s %s\n' "$start" "$hull" > "$dir/complete"
fi
