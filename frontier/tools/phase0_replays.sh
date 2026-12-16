#!/usr/bin/env bash
# Run from a Vulkan host. Restrict --ignored to selected, bounded fixtures.
set -euo pipefail
cd "$(dirname "$0")/.."
unset FRONTIER_CAPTURE_HITS
# Keep the large test harness independent of the production binary's profile.
run_renderer_tests() {
    cargo test --release --locked -p frontier-renderer --lib \
        --config 'profile.release.package.frontier-renderer.codegen-units=16' \
        --config 'profile.release.package.frontier-renderer.opt-level=1' -- "$@"
}
cargo test --release --locked -p frontier-world --lib structural_support::
cargo test --release --locked -p frontier-runtime --lib routes::
run_renderer_tests \
    intervening_cut_retries_and_publishes_each_body_once \
    a_wreckage_impact_releases_the_supported_roof_across_the_crater \
    a_voxel_dam_closes_inlet_faces_and_preserves_water --test-threads=1
if [[ $(uname -s) == Linux ]] && ! compgen -G '/dev/dri/renderD*' >/dev/null; then
    echo "CPU fixtures complete. No DRM render node. Run again on the Vulkan host for GPU fixtures." >&2
    exit 2
fi
FRONTIER_FLORA_WORK_GATE=0 run_renderer_tests \
    --ignored --nocapture --test-threads=1 \
    production_depth_matches_native_detail_and_sparse_edits \
    production_depth_matches_native_detail_on_ridges_and_water \
    gpu_native_gravel_bar_matches_cpu_voxel_materials \
    recenter_does_not_publish_an_obsolete_edit_snapshot \
    modular_flora_depth_and_cut_cells_match_world_raycast \
    rooted_understory_matches_native_depth_on_a_slope \
    natural_cavity_disallows_plants_above_its_opening \
    felled_trunk_and_stump_match_native_depth \
    tiled_flora_matches_raster_from_the_same_instance_list \
    river_and_excavated_water_interfaces_match_native_dda \
    displaced_voxels_match_both_gpu_interfaces \
    walk_from_bank_under_the_falling_water \
    giant_arch_mass_properties_and_native_contacts
