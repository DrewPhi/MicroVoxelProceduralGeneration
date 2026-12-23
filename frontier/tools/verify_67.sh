#!/usr/bin/env bash
# Exercise the installed package using a disposable draft, with no model or desktop.
set -euo pipefail
root=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd)
archive=$(realpath -e -- "${1:?expected a Studio package}")
cd "$root"
mkdir -p output/engine
exec 9>output/engine/serial.lock
flock 9
testdir=$(mktemp -d "$root/output/engine/studio-verify.XXXXXXXX")
trap 'rm -rf -- "$testdir"' EXIT
export XDG_DATA_HOME=$testdir/data
tar -C "$testdir" -xzf "$archive"
cd "$testdir/frontier-6.7"
sha256sum -c --quiet SHA256SUMS
tools/studio.sh --export "$testdir/blank"
(cd "$testdir/blank" && sha256sum -c --quiet SHA256SUMS)
draft=$(find "$XDG_DATA_HOME" -name lock -printf '%h/scene.bin')
tools/project.sh examples/Sandstone.json --commands - --checkpoint "$draft" <<'JSON'
{"op":"transaction","if_version":0,"edits":[{"at":[0,0,55],"size":[16,16,16],"expect":"air","material":"wood"}]}
{"op":"undo"}
{"op":"assert_cell","at":[0,0,55],"material":"air"}
{"op":"redo"}
{"op":"assert_cell","at":[0,0,55],"material":"wood"}
JSON
tools/studio.sh --export "$testdir/edited"
cd "$testdir/edited"
sha256sum -c --quiet SHA256SUMS
test -x play.sh
tools/project.sh project.json --commands - --restore scene.bin <<'JSON'
{"op":"assert_cell","at":[15,15,70],"material":"wood"}
{"op":"assert_cell","at":[16,15,70],"material":"air"}
JSON
echo 'Studio package, history, checkpoint and export passed'
