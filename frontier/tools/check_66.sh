#!/usr/bin/env bash
# Focused native engine developer checks. Run the installed package and
# Highlands GPU checks separately on a machine with a Vulkan adapter.
set -euo pipefail
cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.."
mkdir -p output/engine
[[ /proc/self/fd/9 -ef output/engine/serial.lock ]] || exec 9>output/engine/serial.lock
flock 9
export RUST_TEST_THREADS=1
run=(cargo test -j1 --release --locked)
"${run[@]}" -p frontier-physics --lib
"${run[@]}" -p frontier-world --lib -- volume:: empty_source highlands only_source_contract structural_support earth::
"${run[@]}" -p frontier-world --test earth_ranges
"${run[@]}" -p frontier-habitat --lib
FRONTIER_EARTH=1 "${run[@]}" -p frontier-world --lib -- vertical_reuse_matches_scalar_earth --ignored
"${run[@]}" -p frontier-runtime --lib --test house
# Keep test-link memory bounded. Performance is measured separately with
# the ordinary release executable and its normal optimization profile.
FRONTIER_PHYSICS_64=1 "${run[@]}" --config profile.release.package.frontier-renderer.opt-level=0 \
    -p frontier-renderer --lib -- highlands project_host body_inspection falling_contacts \
    rigid_rotation rock_runs stone_bricks falling_body::fracture medium::tests mining::worker body_labels
