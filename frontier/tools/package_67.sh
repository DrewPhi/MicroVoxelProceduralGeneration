#!/usr/bin/env bash
# Install only the runtime, project launchers, examples and API documentation.
set -euo pipefail
cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.."
mkdir -p output/engine
exec 9>output/engine/serial.lock
flock 9
if [[ ${1:-} != --built ]]; then
    cargo build --release --locked -p frontier-tools --bin frontier
fi
stage=$(mktemp -d output/engine/package.XXXXXXXX)
root=$stage/frontier-6.7
mkdir -p "$root"/{tools,examples,target/release,reference}
cp -p reference/studio67.png "$root/reference/"
cp -p target/release/frontier "$root/target/release/"
cp -p run.sh ../LICENSE STUDIO.md PLAN_6_7.md PROJECTS.md EDITOR.md HIGHLANDS_GAME.md ENGINE_66.md "$root/"
# Keep source and gallery links usable without shipping a checkout.
base=https://github.com/DrewPhi/MicroVoxelProceduralGeneration/blob/6.7-changes/frontier
sed -i -E "s@\]\(((reference|renderer|runtime|world)/|FBM_WILD.md|PHYSICS_6_4.md|PUBLICATION_CHECKLIST.md)@]($base/\1@g" "$root"/{PROJECTS,EDITOR,HIGHLANDS_GAME,ENGINE_66}.md
cp -p tools/{studio,project,play_highlands,highlands_views,highlands_flight}.sh "$root/tools/"
cp -p examples/*.{json,jsonl,hull,py} "$root/examples/"
(
    cd "$root"
    sha256sum target/release/frontier run.sh tools/* examples/* reference/* *.md LICENSE > SHA256SUMS
)
tar -C "$stage" -czf "$stage/frontier-6.7.tar.gz" frontier-6.7
echo "$stage/frontier-6.7.tar.gz"
