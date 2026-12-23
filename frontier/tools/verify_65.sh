#!/usr/bin/env bash
# Reproduce the native architecture checks serially on a Vulkan system.
set -euo pipefail
cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.."
export RUST_TEST_THREADS=1 FRONTIER_PHYSICS_64=1
unset PHYSICS_BENCH_BIN FRONTIER_QUARRY_CELLS
mkdir -p output/engine
exec 9>output/engine/serial.lock
flock -n 9 || { echo "A serial test is already running" >&2; exit 1; }
dir=$(mktemp -d output/engine/qualification.XXXXXXXX)
echo "Reports in $dir"
cargo test --release --locked -p frontier-runtime --lib -- --test-threads=1
cargo test --release --locked -p frontier-world --lib -- \
    cached_columns_recheck column_run_support interval_cut_preserves generated_mountain_detaches_409600000_native_cells ordered_override_diff local_edit_diff --include-ignored --test-threads=1 --nocapture
cargo test --release --locked -p frontier-renderer --lib \
    --config 'profile.release.package.frontier-renderer.codegen-units=16' --config 'profile.release.package.frontier-renderer.opt-level=1' -- \
    bounded_stone_slot_respects_gaps_orientation_and_blockers local_bed_repair_matches_full_resurvey rubble_displaces_film_into_available_faces_before_pressure_storage \
    production_depth_matches_native_detail_and_sparse_edits production_depth_matches_native_detail_on_ridges_and_water gpu_native_gravel_bar_matches_cpu_voxel_materials \
    paired_flow_transport pinned_publication_tracks_steps_edits_and_reload anchored_water_matches_near_and_six_kilometre_observers \
    a_voxel_dam_closes_inlet_faces_and_preserves_water save_between_landing_batches interrupted_pair_can_tip mixed_runs_preserve \
    generated_quarry_scale packed_dam_schedules falling_rock_blocks_a_real_inlet many_falling_stones_close_the_inlet removing_the_ground_or_a_detached_support \
    local_cut_retains stone_with_missing_cell irregular_children_keep_runs stale_post_removal_rechecks overlay_reuses_unaffected cached_dry_columns \
    reads_both_legacy moving_and_resting_bodies intervening_cut_retries continuous_cuts_publish checkpoint_retries_empty mixed_density_chip damaged_terrain_loose \
    --include-ignored --test-threads=1 --nocapture
cargo build --release --locked --bin frontier
tools/project.sh examples/grotto.json --headless 0 --query examples/grotto-queries.json --checkpoint "$dir/save.bin" > "$dir/start.json"
tools/project.sh examples/grotto.json --headless 0 --query examples/grotto-queries.json --restore "$dir/save.bin" > "$dir/resume.json"
cmp "$dir/start.json" "$dir/resume.json"
tools/project.sh examples/arch.json --capture "$dir/arch.png"
tools/project.sh examples/grotto.json --capture "$dir/grotto.png"
tools/laser_64.sh --report "$dir/laser.json"
tools/grove_motion.sh 6 --repeat --seconds 75 --require-rest --report "$dir/grove.json"
python3 tools/mixed_64.py "$dir/route" target/release/frontier --continuous --timeout 360
