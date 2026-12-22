#!/usr/bin/env bash
# CPU diagnostics. The renderer test profile is for correctness only.
set -euo pipefail
cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.."
for var in "${!FRONTIER_@}"; do unset "$var"; done
export FRONTIER_PHYSICS_64=1
profile=(--config 'profile.release.package.frontier-renderer.codegen-units=16'
         --config 'profile.release.package.frontier-renderer.opt-level=1')
render=(cargo test --release --locked -p frontier-renderer --lib "${profile[@]}")
case "${1:-check}" in
  focus)
    # A single candidate subsystem, no ignores, device or timing assumptions.
    case "${2:-}" in
      mining) filters=(mining:: walking::) ;;
      hull) filters=(rowboat::) ;;
      water) filters=(medium:: spillway:: water_voxels:: play_water:: ocean::) ;;
      flight) filters=(aircraft:: aircraft_model:: atmosphere::) ;;
      *) echo "usage: $0 focus {mining|hull|water|flight}" >&2; exit 2 ;;
    esac
    "${render[@]}" -- --test-threads=3 "${filters[@]}"
    ;;
  check)
    python3 -B -m unittest discover -s tools -p 'test_phase0.py'
    python3 -B -m unittest discover -s tools -p 'test_*64.py'
    cargo test --release --locked --workspace --lib "${profile[@]}" --no-fail-fast -- --test-threads=3
    FRONTIER_PHYSICS_64=0 "${render[@]}" -- --test-threads=3
    cargo test --release --locked -p frontier-world -p frontier-reference --test configurable_voxel_grid --test affine_enclosure --test cli
    ;;
  scale)
    "${render[@]}" -- --ignored --nocapture --test-threads=1 \
      da62_generated_river_entry flight_replays_through_weather loaded_oar_hinge_ten_minutes flight_tick_budget wreckage_replay_benchmark crash_crater_collapse_and_player_crossing \
      recutting_a_full_alder native_airframe_parts_rotate heading_sweep paired_flow_transport pressure_slab_preserves_each_projected_area pressure_cost_by_body_size dry_native_water_collision_cost \
      five_metre_river_impact five_pinned_spillways sixteen_pinned_sources many_falling_stones_close_the_inlet \
      quarry_release_with_a_running_river cut_the_river_ledge migrate_legacy_ledge_and_recover river_dam_stops_supply \
      split_a_hundred_metre_stone_slab settled_and_moving_voxel_groups_with_a_walker sleeper_capacity_and_recovery ten_minute_stack_drift \
      detached_alder_dropped_from_a_ledge sleeping_native_bodies_skip_water_probes \
      repeated_swings_on_uncut_mountain walk_a_metre_into_stone \
      one_hour_of_tunnelling two_hours_of_mountain_mining inside_a_live_tunnel
    FRONTIER_IMPACT_JOINTS=1 FRONTIER_JOINT_RECOIL=1 "${render[@]}" -- \
      --ignored --nocapture --test-threads=1 hundred_metre_slab_impacts
    cargo test --release --locked -p frontier-world --lib -- --ignored --nocapture generated_mountain_detaches
    ;;
  smoke|mixed|wing-smoke|wing-mixed)
    scenario=mixed_river
    if [[ $1 == wing-* ]]; then scenario+=_real_wing; fi
    if [[ $1 == *mixed ]]; then scenario+=_half_hour; else scenario+=_smoke; fi
    "${render[@]}" -- --ignored --nocapture --test-threads=1 "$scenario"
    ;;
  gpu)
    "${render[@]}" -- --ignored --nocapture --test-threads=1 \
      displaced_voxels_match_both_gpu_interfaces two_separated_wakes_match_cpu_interfaces four_separated_wakes_match_cpu_interfaces ocean_gpu_matches_occupancy_and_six_km_phases \
      river_and_excavated_water_interfaces_match_native_dda walk_from_bank_under_the_falling_water
    ;;
  *) echo "usage: $0 [focus|check|scale|smoke|mixed|wing-smoke|wing-mixed|gpu]" >&2; exit 2 ;;
esac
