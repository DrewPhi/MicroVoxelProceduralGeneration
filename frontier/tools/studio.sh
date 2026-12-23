#!/usr/bin/env bash
set -euo pipefail
root=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd)
project=$root/examples/Sandstone.json
mode=studio
if [[ ${1:-} == --help ]]; then
    echo 'Usage: tools/studio.sh [PROJECT.json] [--play | --export NEW_DIRECTORY] [viewer options]'
    echo 'Studio opens a separate autosaved draft per path and manifest version.'
    exit
fi
if [[ ${1:-} == *.json ]]; then
    project=$(realpath -e -- "$1")
    shift
fi
if [[ ${1:-} == --play || ${1:-} == --export ]]; then
    mode=$1
    shift
fi
unset FRONTIER_STUDIO FRONTIER_SHARED_WORLD FRONTIER_ROWBOAT FRONTIER_JETSKI FRONTIER_CONSTITUTION
umask 077
key=$(sha256sum -- "$project" | sha256sum | cut -d' ' -f1)
dir=${XDG_DATA_HOME:-$HOME/.local/share}/frontier/studio/$key
mkdir -p -- "$dir"
exec 8>"$dir/lock"
flock -n 8 || { echo 'Close the other Studio window for this draft first.' >&2; exit 1; }
draft=$dir/scene.bin
echo "Draft   $draft" >&2
args=()
if [[ -f $draft ]]; then args=(--restore "$draft"); fi
light=(--sun-azimuth 141 --sun-elevation 38)
if [[ $mode == --export ]]; then
    out=${1:?supply an unused output directory}
    mkdir -- "$out"
    mkdir -p -- "$out/tools" "$out/target/release"
    cp -- "$project" "$out/project.json"
    if [[ -f $draft ]]; then cp -- "$draft" "$out/scene.bin"; fi
    cp -- "$root/target/release/frontier" "$out/target/release/"
    cp -- "$root/tools/project.sh" "$out/tools/"
    cp -- "$root/run.sh" "$out/"
    if [[ -f $root/LICENSE ]]; then cp -- "$root/LICENSE" "$out/"; else cp -- "$root/../LICENSE" "$out/"; fi
    cat > "$out/play.sh" <<'PLAY'
#!/usr/bin/env bash
set -euo pipefail
cd -- "$(dirname -- "${BASH_SOURCE[0]}")"
unset FRONTIER_STUDIO FRONTIER_SHARED_WORLD FRONTIER_ROWBOAT FRONTIER_JETSKI FRONTIER_CONSTITUTION
args=()
if [[ -f scene.bin ]]; then args=(--restore scene.bin); fi
exec tools/project.sh project.json "${args[@]}" --sun-azimuth 141 --sun-elevation 38 "$@"
PLAY
    chmod +x "$out/play.sh"
    (cd -- "$out"; files=(target/release/frontier *.sh tools/*.sh project.json LICENSE)
     if [[ -f scene.bin ]]; then files+=(scene.bin); fi
     sha256sum "${files[@]}" >SHA256SUMS)
    exit
fi
if [[ $mode == studio ]]; then export FRONTIER_STUDIO=$draft; fi
exec "$root/tools/project.sh" "$project" "${args[@]}" "${light[@]}" "$@"
