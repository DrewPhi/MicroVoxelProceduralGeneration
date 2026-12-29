//! Measurements for the native renderer. No counters require GPU readback.
use super::*;
use serde_json::{json, Value};

fn appearance_version() -> u32 {
    if field::earth::enabled() { 10 } else { 1 }
}

const HORIZON_VERSION: &str = "earth-radial-preview-v2";

// One entry per completed change of the local window. Encoding samples
// are zero based. Compare with presented frames only in one-sample runs.
const RECENT_SHIFTS: usize = 64;
struct Publication {
    frame: u64,
    bytes: u64,
    expanded: u32,
    cpu_us: u64,
}

#[derive(Default)]
pub(super) struct Activity {
    pub(super) encoded: u64,
    pub(super) reused: u64,
    pub(super) wake_frames: u64,
    pub(super) displaced_frames: u64,
    pub(super) peak_displaced: usize,
    cold_bytes: u64,
    shifts: u64,
    shift_bytes: u64,
    largest_shift: u64,
    recent: std::collections::VecDeque<Publication>,
    expanded: u64,
    cold_wait_us: u64,
    max_shift_wait_us: u64,
    initial_columns: u64,
    rolling_columns: u64,
    max_rolling_columns: u64,
    full_resurveys: u64,
    patches: u64,
}

impl Activity {
    pub(super) fn patch(&mut self, previous: Option<[i32; 4]>, current: [i32; 4], side: u32) {
        let reuse = previous
            .filter(|old| old[1] == current[1] && old[3] == current[3])
            .map_or(0, |old| {
                let dx = old[0].abs_diff(current[0]);
                let dz = old[2].abs_diff(current[2]);
                u64::from(side.saturating_sub(dx)) * u64::from(side.saturating_sub(dz))
            });
        let columns = u64::from(side).pow(2) - reuse;
        if self.patches == 0 {
            self.initial_columns = columns;
        } else {
            self.rolling_columns += columns;
            self.max_rolling_columns = self.max_rolling_columns.max(columns);
            self.full_resurveys += u64::from(reuse == 0);
        }
        self.patches += 1;
    }

    pub(super) fn publish(&mut self, cold: bool, bytes: u64, expanded: u32, cpu_us: u64) {
        self.expanded += u64::from(expanded);
        if cold {
            self.cold_bytes = bytes;
            self.cold_wait_us = cpu_us;
        } else {
            if self.recent.len() == RECENT_SHIFTS {
                self.recent.pop_front();
            }
            self.recent.push_back(Publication { frame: self.encoded, bytes, expanded, cpu_us });
            self.shifts += 1;
            self.shift_bytes += bytes;
            self.largest_shift = self.largest_shift.max(bytes);
            self.max_shift_wait_us = self.max_shift_wait_us.max(cpu_us);
        }
    }
}

impl Highlands {
    /// Report the actual sample pattern of the last survey frame.
    /// A seed or camera cut can override the requested stride.
    pub(crate) fn capture_state(&self) -> Value {
        let state = self.state.borrow();
        json!({
            "source_version": highlands::source_version(),
            "render_appearance_version": appearance_version(),
            "integrated_meadow": self.integrated_meadow,
            "history_limit_m": sampling::history_limit_m(),
            "sampling": match self.reference {
                4 => "reference4",
                16 => "reference16",
                64 => "reference64",
                256 => "reference256",
                _ if state.sequence.bypassed => "native",
                _ => sampling::name(self.sampling),
            },
            "spatial_samples": self.reference,
            "stride": state.sequence.stride.max(1),
            "offset": state.sequence.offset,
            "stationary_quadrant": state.sequence.stationary_quadrant,
            "condensate_texture_bytes": self.clouds.as_ref().map_or(0, |_| sky_water::Volume::BYTES),
            "horizon": if state.horizon.active { HORIZON_VERSION } else { "none" },
            "paged": self.paged,
            "curved": self.paged && long_range::curved(),
        })
    }

    // Called only when writing a screenshot or final report. Generic
    // counters describe an entirely separate adaptive terrain path.
    pub(crate) fn annotate_report(&self, raw: &mut String) -> Result<()> {
        let Some(land) = self.landscape.as_ref() else { return Ok(()) };
        let s = self.state.borrow();
        let bytes = |b: &Option<wgpu::Buffer>| b.as_ref().map_or(0, wgpu::Buffer::size);
        let frame = s.frame.as_ref().map_or(0, |f| f.pixels.size() + bytes(&f.work) + bytes(&f.beams));
        let atlas = land.plants.size();
        let edits = bytes(&s.edits);
        let water = land.waves.size() + OCEAN_BYTES;
        let horizon = land.horizon.as_ref().map_or(0, |p| p.bytes());
        let (pages, paged_bytes) = s.pages.resident();
        let geometry = land.geometry.borrow().size();
        let terrain = bytes(&s.grid) + bytes(&s.cache) + paged_bytes + geometry - OCEAN_BYTES;
        let camera = self.camera.size();
        let a = &s.activity;
        let earth = field::earth::enabled();
        let mut report: Value = serde_json::from_str(raw)?;
        report["render_appearance_version"] = json!(appearance_version());
        if let Some(rep) = report.get_mut("representation") {
            rep["gpu_page_bytes"] = json!(terrain);
        }
        if let Some(visual) = report.get_mut("visual") {
            visual["terrain_shadows_active"] = json!(true);
            visual["shadow_casters"] = json!("native_density_and_plant_atlas");
            visual["shadow_map_size"] = Value::Null;
            visual["shadow_footprint_m"] = Value::Null;
            visual["gpu_timing_scope"] = json!("native_visibility_through_scene_composite");
        }
        if let Some(v) = report.get_mut("native_visibility_gpu") {
            if self.paged {
                // Separate command buffers can execute before the main
                // frame encoder. Its empty marker pair has no meaning.
                *v = Value::Null;
            } else {
                v["scope"] = json!("local publication through native output storage, before scene composition");
                v["stages"] = json!(["prepare","beam","trace","resume","shade","resolve"]);
                v["after_trace"] = json!("aggregate of resume, shade and resolve");
                v["shade"] = json!("cloud transport, surface materials, lighting and water");
                v["resolve"] = json!(if s.horizon.active {
                    "reconstruction, display horizon and pass end"
                } else {
                    "reconstruction and pass end"
                });
            }
        }
        report["vegetation"] = json!({
            "enabled":true, "source_version":highlands::source_version(),
            "instance_units":"native_voxels", "model_generation":"procedural_stands_and_ground_cover",
            "ground_shoots":earth, "resident_templates":habitat::ATLAS_VARIANTS,
            "gpu_bytes":atlas, "triangles":0, "shadow_casters":true,
            "canonical_voxel_m":frontier_world::voxel_size()
        });
        report["native_volume"] = json!({
            "worktree_shader":cfg!(feature = "worktree-shaders"),
            "condensate_texture_bytes": self.clouds.as_ref().map_or(0, |_| sky_water::Volume::BYTES),
            "display_sampling":if s.sequence.bypassed { "native" } else { sampling::name(self.sampling) },
            "reconstruction_bypassed":s.sequence.bypassed,
            "integrated_meadow": self.integrated_meadow,
            "history_limit_m":sampling::history_limit_m(),
            "display_horizon":{
                "active":s.horizon.active, "native_depth_unchanged":true,
                "variant":HORIZON_VERSION, "terrain_radius_m":147456,
                "profile_builds":s.horizon.builds, "field_uploads":s.horizon.uploads
            },
            "reconstruction":{
                "full_frame_seeds":s.sequence.seeded,
                "interleaved_frames":s.sequence.sparse,
                "full_resolution_frames":s.sequence.full,
                "stationary_subpixel_frames":s.sequence.stationary_frames,
                "primary_samples_including_seeds":s.sequence.samples
            },
            "variant":highlands::source_name(),
            "seed":self.seed, "source_version":highlands::source_version(),
            "pitch_m":frontier_world::voxel_size(), "datum_cells":highlands::DATUM,
            "paged":self.paged, "curved":self.paged && long_range::curved(),
            "encoded_frames":a.encoded, "stationary_hit_reuse_frames":a.reused,
            "water_surface":{
                "ocean_excursion_bound_cells":land.peak.get(),
                "active_wake_regions":land.regions.get(),
                "wake_frames":a.wake_frames,
                "channel_motion_frames":a.displaced_frames,
                "peak_channel_changed_cells":a.peak_displaced,
                "channel_changed_cells":s.displaced.len()
            },
            "resident_pages":pages, "local_window":s.grid.is_some(),
            "active_buffer_bytes":{
                "terrain":terrain, "plants":atlas, "edits":edits, "frame":frame,
                "water":water, "camera":camera,
                "display_horizon":horizon,
                "total":terrain + atlas + edits + frame + water + camera + horizon
            },
            "buffer_scope":"active native wgpu buffers only, excluding staging, workers, driver and render targets",
            "nearby":{
                "side_cells":s.near_side,
                "terrain_binding_bytes":bytes(&s.cache), "geometry_binding_bytes":geometry,
                "updates":a.patches, "initial_columns":a.initial_columns,
                "rolling_columns":a.rolling_columns,
                "largest_update_columns":a.max_rolling_columns,
                "full_rebuilds_after_initial":a.full_resurveys
            },
            "local_publication":{
                "initial_packet_bytes":a.cold_bytes,
                "shifts":a.shifts, "shift_packet_bytes":a.shift_bytes,
                "largest_shift_packet_bytes":a.largest_shift, "expanded_tiles":a.expanded,
                "recent":a.recent.iter().map(|p| json!({
                    "encode_index":p.frame, "packet_bytes":p.bytes,
                    "expanded_tiles":p.expanded, "update_cpu_us":p.cpu_us
                })).collect::<Vec<_>>(),
                "initial_update_cpu_us":a.cold_wait_us, "max_shift_update_cpu_us":a.max_shift_wait_us
            }
        });
        if matches!(self.sampling, sampling::ADAPTIVE | sampling::FLIGHT) {
            let counters = report["native_volume"]["reconstruction"].as_object_mut().unwrap();
            counters.remove("primary_samples_including_seeds");
            counters.insert("minimum_primary_samples_including_seeds".into(), json!(s.sequence.samples));
            counters.insert("maximum_additional_samples".into(), json!(s.sequence.optional_samples));
        }
        #[cfg(feature = "worktree-shaders")]
        if let Some(m) = diagnostic_range_m() {
            report["native_volume"]["diagnostic_range_m"] = json!(m);
        }
        *raw = serde_json::to_string(&report)?;
        Ok(())
    }
}

#[test]
fn highlands_camera_patch_activity_counts_only_new_columns() {
    let mut a = Activity::default();
    let start = [-16, 0, -32, 1];
    let end = [0, 0, -64, 1];
    a.patch(None, start, 64);
    a.patch(Some(start), end, 64);
    assert_eq!(a.initial_columns, 64 * 64);
    assert_eq!(a.rolling_columns, 64 * 64 - 48 * 32);
    assert_eq!(a.full_resurveys, 0);
    a.patch(Some(end), [64, 0, -64, 1], 64);
    assert_eq!(a.max_rolling_columns, 64 * 64);
    assert_eq!(a.full_resurveys, 1);
}

#[test]
fn highlands_camera_reports_cold_and_shift_costs_separately() {
    let mut a = Activity::default();
    a.publish(true, 6_000_000, 200, 90_000);
    a.publish(false, 500_000, 10, 30);
    a.publish(false, 320_000, 4, 500);
    assert_eq!((a.cold_bytes, a.cold_wait_us), (6_000_000, 90_000));
    assert_eq!((a.shifts, a.shift_bytes, a.largest_shift), (2, 820_000, 500_000));
    assert_eq!((a.expanded, a.max_shift_wait_us), (214, 500));
    assert_eq!(a.recent.len(), 2);
    for i in 1..=RECENT_SHIFTS + 1 {
        a.encoded = i as u64;
        a.publish(false, 40, 1, 1);
    }
    assert_eq!(a.recent.len(), RECENT_SHIFTS);
    assert_eq!(a.recent.front().unwrap().frame, 2);
    assert_eq!(a.recent.back().unwrap().frame, a.encoded);
    assert_eq!(a.shifts, RECENT_SHIFTS as u64 + 3);
}
