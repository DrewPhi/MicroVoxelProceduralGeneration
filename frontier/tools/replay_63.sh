#!/usr/bin/env bash
# Run from a Vulkan host. Normal tests plus the selected larger native fixtures.
set -euo pipefail
cd "$(dirname "$0")/.."
unset FRONTIER_EXPORT_ARCH_FIXTURE FRONTIER_EXPORT_CLIFF_FIXTURE FRONTIER_RECORD_FRAMES
unset FRONTIER_EXPORT_RIVER_FIXTURE FRONTIER_WORLD_SAVE FRONTIER_WATER_ANCHORS FRONTIER_WATER_SAVE FRONTIER_SPILLWAY_DISCHARGE
unset FRONTIER_EXPORT_LEDGE_DIR FRONTIER_QUARRY_SAW FRONTIER_PHYSICS_TIMING FRONTIER_JOINT_RECOIL FRONTIER_IMPACT_JOINTS FRONTIER_CLOUD_INTEGRATION
unset FRONTIER_CUT_LIGHT FRONTIER_CANOPY_LIGHT FRONTIER_BACKLIT_SPRAY
unset FRONTIER_GEOLOGY FRONTIER_FILTER_GROUP FRONTIER_SECTION_LOAD FRONTIER_WATERFALL_SPRAY
unset FRONTIER_FLORA_HIT_BOUND FRONTIER_SOLID_INTERVALS FRONTIER_SLAB_CAPTURE_DIR
profile=(--config 'profile.release.package.frontier-renderer.codegen-units=16'
         --config 'profile.release.package.frontier-renderer.opt-level=1')
cargo test --release --locked --workspace --lib "${profile[@]}" --no-fail-fast -- --test-threads=3
cargo test --release --locked -p frontier-world -p frontier-reference --test configurable_voxel_grid --test affine_enclosure --test cli
cargo test --release --locked -p frontier-tools --test native_parity
tools/phase0_replays.sh
cargo test --release --locked -p frontier-renderer --lib "${profile[@]}" -- \
    --ignored --nocapture --test-threads=1 five_metre_river_impact five_pinned_spillways \
    many_falling_stones_close_the_inlet quarry_release_with_a_running_river cut_the_river_ledge \
    river_dam_stops_supply split_a_hundred_metre_stone_slab \
    two_hours_of_mountain_mining repeated_swings_on_uncut_mountain sleeping_native_bodies_skip_water_probes \
    settled_and_moving_voxel_groups_with_a_walker detached_alder_dropped_from_a_ledge
cargo test --release --locked -p frontier-world --lib -- --ignored --nocapture generated_mountain_detaches
FRONTIER_IMPACT_JOINTS=1 FRONTIER_JOINT_RECOIL=1 cargo test --release --locked -p frontier-renderer --lib "${profile[@]}" -- \
    --ignored --nocapture hundred_metre_slab_impacts
python3 -B -m unittest discover -s tools -p test_phase0.py
