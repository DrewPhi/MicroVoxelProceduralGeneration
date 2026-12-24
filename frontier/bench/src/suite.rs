//! Benchmark suite definitions (`smoke`, `dev`, `holdout`).
//!
//! Preserves the user-selected primary visual check (`player-spiky`) and
//! topology fixture (`cave`/`bridge`) while adding runtime-seeded holdout
//! scenarios to prevent overfitting.

use crate::target::{CameraPose, EditOp, WorldRecipe, WorldSpec};
use frontier_reference::{FIXTURE_MIN, FIXTURE_SIZE};
use frontier_runtime::routes::Route;
use frontier_world::{voxel_size, Cell, FbmParams, FbmRecipe, Material, World};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SuiteTier {
    /// Fast sanity suite (low-res, quick agent feedback).
    Smoke,
    /// Full 1080p public dev suite for day-to-day hillclimbing.
    Dev,
    /// Runtime-randomized suite from a grader seed to prevent overfitting.
    Holdout,
}

/// Rectangular normalized screen region (`[x0, y0, x1, y1]` in `[0, 1]`)
/// checked individually so global error percentages cannot mask a tiny erased hole.
#[derive(Clone, Debug, PartialEq)]
pub struct ProbeBox {
    pub name: String,
    pub min_uv: [f64; 2],
    pub max_uv: [f64; 2],
    pub max_false_coverage_fraction: f64,
    pub max_missing_coverage_fraction: f64,
}

/// Scheduled edit injected at a specific frame index during a benchmark case.
#[derive(Clone, Debug, PartialEq)]
pub struct EditEvent {
    pub frame_index: usize,
    pub revision: u64,
    pub label: String,
    pub ops: Vec<EditOp>,
}

/// Hard correctness gate thresholds for a benchmark case.
#[derive(Clone, Debug, PartialEq)]
pub struct GateThresholds {
    /// Gate 1: max fraction of full-empty oracle pixels falsely hit.
    pub max_false_coverage_fraction: f64,
    /// Gate 1: max fraction of full-solid oracle pixels missed.
    pub max_missing_coverage_fraction: f64,
    /// Gate 2: depth tolerance in meters on shared hits.
    pub depth_tolerance_m: f64,
    /// Gate 2: min fraction of shared hits inside `depth_tolerance_m`.
    pub min_depth_pass_fraction: f64,
    /// Gate 3: max frames after edit injection before `revision_rendered` catches up.
    pub max_edit_lag_frames: u64,
    /// Gate 3: min fraction of oracle-changed pixels that must change in candidate depth.
    pub min_edit_delta_agreement: f64,
    /// Gate 4: max single-frame stall relative to median (or `hard_hitch_ms`, whichever is larger).
    pub max_hitch_ratio_vs_p50: f64,
    pub hard_hitch_ms: f64,
    /// Gate 5: max fraction of pixels allowed to oscillate solid->empty->solid during stop window.
    pub max_blink_fraction: f64,
    /// Gate 6: minimum luminance variance on non-uniform images to catch blank/flat frames.
    pub min_luma_stddev: f64,
    /// Gate 7: max allowed memory budget in bytes (None = advisory only).
    pub max_memory_bytes: Option<u64>,
}

impl Default for GateThresholds {
    fn default() -> Self {
        Self {
            max_false_coverage_fraction: 0.0005, // 0.05%
            max_missing_coverage_fraction: 0.0005, // 0.05%
            depth_tolerance_m: 0.005,              // 5 mm (strict native uses 2 mm)
            min_depth_pass_fraction: 0.995,        // 99.5%
            max_edit_lag_frames: 4,
            min_edit_delta_agreement: 0.99,
            max_hitch_ratio_vs_p50: 3.0,
            hard_hitch_ms: 50.0,
            max_blink_fraction: 0.001,
            min_luma_stddev: 0.005,
            max_memory_bytes: Some(8 * 1024 * 1024 * 1024), // 8 GiB
        }
    }
}

impl GateThresholds {
    pub fn strict_native() -> Self {
        Self {
            max_false_coverage_fraction: 0.0001,
            max_missing_coverage_fraction: 0.0001,
            depth_tolerance_m: 0.002, // matches tools/reference_compare.py default
            min_depth_pass_fraction: 0.999,
            ..Self::default()
        }
    }
}

/// Complete specification for one benchmark case.
#[derive(Clone, Debug)]
pub struct BenchmarkCase {
    pub id: String,
    pub world: WorldSpec,
    pub width: u32,
    pub height: u32,
    pub initial_pose: CameraPose,
    pub route: Route,
    pub route_speed_mps: f64,
    pub route_step_s: f64,
    pub warmup_frames: usize,
    pub timing_frames: usize,
    /// Frame indices where the verification pass captures framebuffers for oracle grading.
    pub checkpoint_frames: Vec<usize>,
    /// Optional scheduled mid-route edits (carve / place / restore).
    pub edits: Vec<EditEvent>,
    /// Targeted screen-space probes (e.g. cave opening, under-bridge).
    pub probes: Vec<ProbeBox>,
    /// Oracle snapshot crop bounds (used for exact CPU DDA oracle + voxel counting).
    pub oracle_min_cell: [i64; 3],
    pub oracle_size_cells: [usize; 3],
    /// Whether this case tests strict pixel-level edit reflection (Gate 3).
    pub is_edit_test: bool,
    pub thresholds: GateThresholds,
}

impl BenchmarkCase {
    /// Sample camera pose at frame index `frame_idx` along the case route.
    pub fn pose_at_frame(&self, frame_idx: usize) -> CameraPose {
        let t = frame_idx as f64 * self.route_step_s;
        let dx = self.initial_pose.target[0] - self.initial_pose.eye[0];
        let dy = self.initial_pose.target[1] - self.initial_pose.eye[1];
        let dz = self.initial_pose.target[2] - self.initial_pose.eye[2];
        let look_dist = (dx * dx + dy * dy + dz * dz).sqrt().max(1e-6);
        let horiz = (dx * dx + dz * dz).sqrt();
        let init_yaw = dx.atan2(dz);
        let init_pitch = dy.atan2(horiz);

        let sampled = self.route.pose_at(
            t,
            self.initial_pose.eye,
            init_yaw,
            init_pitch,
            self.route_speed_mps,
        );
        let forward = [
            sampled.yaw.sin() * sampled.pitch.cos(),
            sampled.pitch.sin(),
            sampled.yaw.cos() * sampled.pitch.cos(),
        ];
        CameraPose {
            eye: sampled.position,
            target: [
                sampled.position[0] + forward[0] * look_dist,
                sampled.position[1] + forward[1] * look_dist,
                sampled.position[2] + forward[2] * look_dist,
            ],
            up: self.initial_pose.up,
            fov_y_deg: self.initial_pose.fov_y_deg,
            near_m: self.initial_pose.near_m,
            far_m: self.initial_pose.far_m,
        }
    }

    /// Build the canonical `frontier_world::World` for this case at `edit_revision`.
    pub fn build_world_at_revision(&self, revision: u64) -> Result<World, String> {
        let mut world = match &self.world.recipe {
            WorldRecipe::Fixture { .. } => World::new(self.world.seed),
            WorldRecipe::LegacyTerrain {
                scale_m,
                amplitude_m,
                octaves,
                roughness,
            } => World::fbm(
                self.world.seed,
                FbmParams {
                    recipe: FbmRecipe::Legacy,
                    horizontal_scale: *scale_m,
                    amplitude: *amplitude_m,
                    octaves: *octaves,
                    roughness: *roughness,
                    ..FbmParams::default()
                },
            )
            .map_err(|e| format!("failed to construct legacy world: {e:?}"))?,
            WorldRecipe::RegionalTerrain {
                scale_m,
                amplitude_m,
                octaves,
                roughness,
            } => World::fbm(
                self.world.seed,
                FbmParams {
                    recipe: FbmRecipe::Regional,
                    horizontal_scale: *scale_m,
                    amplitude: *amplitude_m,
                    octaves: *octaves,
                    roughness: *roughness,
                    ..FbmParams::default()
                },
            )
            .map_err(|e| format!("failed to construct regional world: {e:?}"))?,
        };
        for event in &self.edits {
            if event.revision <= revision {
                for op in &event.ops {
                    op.apply_to_world(&mut world);
                }
            }
        }
        Ok(world)
    }

    /// Expected active edit revision at frame index `frame_idx`.
    pub fn expected_revision_at_frame(&self, frame_idx: usize) -> u64 {
        self.edits
            .iter()
            .filter(|e| e.frame_index <= frame_idx)
            .map(|e| e.revision)
            .max()
            .unwrap_or(0)
    }
}

/// Construct the benchmark suite for the requested tier.
pub fn build_suite(tier: SuiteTier, holdout_seed: u64) -> Vec<BenchmarkCase> {
    match tier {
        SuiteTier::Smoke => vec![
            s2_topology_fixture(640, 360, 12, 3, 7),
            s4_live_edit_storm(640, 360, 24, 3, 7),
        ],
        SuiteTier::Dev => vec![
            s1_primary_spiky(1920, 1080, 30, 5, 7),
            s2_topology_fixture(1920, 1080, 30, 5, 7),
            s4_live_edit_storm(1920, 1080, 48, 5, 7),
        ],
        SuiteTier::Holdout => holdout_suite(holdout_seed),
    }
}

/// S1: User-selected primary visual check (`player-spiky` baseline).
pub fn s1_primary_spiky(
    width: u32,
    height: u32,
    timing_frames: usize,
    warmup_frames: usize,
    seed: u64,
) -> BenchmarkCase {
    BenchmarkCase {
        id: "S1_primary_spiky".to_owned(),
        world: WorldSpec {
            case_id: "S1_primary_spiky".to_owned(),
            seed,
            voxel_size_m: voxel_size(),
            recipe: WorldRecipe::LegacyTerrain {
                scale_m: 1800.0,
                amplitude_m: 1000.0,
                octaves: 8,
                roughness: 0.5,
            },
            cold_cache: true,
        },
        width,
        height,
        initial_pose: CameraPose {
            eye: [0.0, 94.8875, 0.0],
            target: [0.0, 90.0, -50.0],
            up: [0.0, 1.0, 0.0],
            fov_y_deg: 60.0,
            near_m: 0.025,
            far_m: 300.0,
        },
        route: Route::Stationary,
        route_speed_mps: 0.0,
        route_step_s: 1.0 / 60.0,
        warmup_frames,
        timing_frames,
        checkpoint_frames: vec![0, timing_frames.saturating_sub(1)],
        edits: vec![],
        probes: vec![],
        oracle_min_cell: [-128, 1400, -128],
        oracle_size_cells: [256, 256, 256],
        is_edit_test: false,
        thresholds: GateThresholds::default(),
    }
}

/// S2: Bounded native fixture containing cave opening, overhang, and bridge.
pub fn s2_topology_fixture(
    width: u32,
    height: u32,
    timing_frames: usize,
    warmup_frames: usize,
    seed: u64,
) -> BenchmarkCase {
    BenchmarkCase {
        id: "S2_topology_fixture".to_owned(),
        world: WorldSpec {
            case_id: "S2_topology_fixture".to_owned(),
            seed,
            voxel_size_m: voxel_size(),
            recipe: WorldRecipe::Fixture {
                min_cell: FIXTURE_MIN,
                size_cells: FIXTURE_SIZE,
            },
            cold_cache: true,
        },
        width,
        height,
        initial_pose: CameraPose {
            eye: [11.0, 9.0, -15.0],
            target: [-1.0, 3.0, 1.0],
            up: [0.0, 1.0, 0.0],
            fov_y_deg: 60.0,
            near_m: 0.025,
            far_m: 120.0,
        },
        route: Route::WalkTurnReturn,
        route_speed_mps: 2.0,
        route_step_s: 1.0 / 30.0,
        warmup_frames,
        timing_frames,
        checkpoint_frames: vec![0, timing_frames / 2, timing_frames.saturating_sub(1)],
        edits: vec![],
        probes: vec![ProbeBox {
            name: "center_topology".to_owned(),
            min_uv: [0.25, 0.25],
            max_uv: [0.75, 0.75],
            max_false_coverage_fraction: 0.0005,
            max_missing_coverage_fraction: 0.0005,
        }],
        oracle_min_cell: FIXTURE_MIN,
        oracle_size_cells: FIXTURE_SIZE,
        is_edit_test: false,
        thresholds: GateThresholds::strict_native(),
    }
}

/// S4: Live edit storm — tests carving, placing a solid pillar, and restoring.
pub fn s4_live_edit_storm(
    width: u32,
    height: u32,
    timing_frames: usize,
    warmup_frames: usize,
    seed: u64,
) -> BenchmarkCase {
    let place_frame = timing_frames / 3;
    let carve_frame = (timing_frames * 2) / 3;
    let pillar_min = [0, 24, 0];
    let pillar_max = [16, 112, 16];
    let carve_min = [2, 32, 2];
    let carve_max = [14, 96, 14];
    BenchmarkCase {
        id: "S4_live_edit_storm".to_owned(),
        world: WorldSpec {
            case_id: "S4_live_edit_storm".to_owned(),
            seed,
            voxel_size_m: voxel_size(),
            recipe: WorldRecipe::Fixture {
                min_cell: FIXTURE_MIN,
                size_cells: FIXTURE_SIZE,
            },
            cold_cache: true,
        },
        width,
        height,
        initial_pose: CameraPose {
            eye: [6.5, 5.5, -9.0],
            target: [0.5, 4.0, 0.5],
            up: [0.0, 1.0, 0.0],
            fov_y_deg: 60.0,
            near_m: 0.025,
            far_m: 120.0,
        },
        route: Route::Stationary,
        route_speed_mps: 0.0,
        route_step_s: 1.0 / 60.0,
        warmup_frames,
        timing_frames,
        checkpoint_frames: vec![
            0,
            (place_frame + 4).min(timing_frames.saturating_sub(1)),
            (carve_frame + 4).min(timing_frames.saturating_sub(1)),
        ],
        edits: vec![
            EditEvent {
                frame_index: place_frame,
                revision: 1,
                label: "place_stone_pillar".to_owned(),
                ops: vec![EditOp::SetBox {
                    min: pillar_min,
                    max_exclusive: pillar_max,
                    material: Material::Stone,
                }],
            },
            EditEvent {
                frame_index: carve_frame,
                revision: 2,
                label: "carve_pillar_core".to_owned(),
                ops: vec![EditOp::SetBox {
                    min: carve_min,
                    max_exclusive: carve_max,
                    material: Material::Air,
                }],
            },
        ],
        probes: vec![],
        oracle_min_cell: FIXTURE_MIN,
        oracle_size_cells: FIXTURE_SIZE,
        is_edit_test: true,
        thresholds: GateThresholds::strict_native(),
    }
}

/// Deterministic SplitMix64 PRNG for runtime holdout generation.
struct Rng(u64);
impl Rng {
    fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e3779b97f4a7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58476d1ce4e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d049bb133111eb);
        z ^ (z >> 31)
    }
    fn next_f64(&mut self) -> f64 {
        (self.next_u64() >> 11) as f64 / (1u64 << 53) as f64
    }
    fn range_i64(&mut self, lo: i64, hi_inclusive: i64) -> i64 {
        let span = (hi_inclusive - lo + 1) as u64;
        lo + (self.next_u64() % span) as i64
    }
}

/// Generate a randomized, anti-overfitting holdout suite from `holdout_seed`.
///
/// Camera offsets, edit box coordinates, materials, and injection frame indices
/// are derived at runtime and snapped onto canonical geometry so every edit is
/// guaranteed to produce a visible delta.
pub fn holdout_suite(holdout_seed: u64) -> Vec<BenchmarkCase> {
    let mut rng = Rng(holdout_seed ^ 0x517cc1b727220a95);
    let world_seed = rng.next_u64();
    let angle = rng.next_f64() * std::f64::consts::TAU;
    let radius = 12.0 + rng.next_f64() * 6.0;
    let eye_y = 7.0 + rng.next_f64() * 4.0;
    let eye = [angle.cos() * radius, eye_y, angle.sin() * radius];

    let edit_x = rng.range_i64(-24, 24);
    let edit_z = rng.range_i64(-24, 24);
    let sample_world = World::new(world_seed);
    let col = sample_world.column(edit_x, edit_z);
    let surface_y = col.ground_height_cells().clamp(8, 120);
    let place_min = [edit_x - 6, surface_y + 1, edit_z - 6];
    let place_max = [edit_x + 6, surface_y + 32, edit_z + 6];
    let mat = match rng.range_i64(0, 2) {
        0 => Material::Stone,
        1 => Material::Wood,
        _ => Material::Snow,
    };
    let inject_frame = 8 + rng.range_i64(0, 6) as usize;
    let timing_frames = 32;
    let target = Cell {
        x: edit_x,
        y: surface_y + 12,
        z: edit_z,
    }
    .center_m();

    vec![BenchmarkCase {
        id: format!("S6_holdout_{holdout_seed:x}"),
        world: WorldSpec {
            case_id: format!("S6_holdout_{holdout_seed:x}"),
            seed: world_seed,
            voxel_size_m: voxel_size(),
            recipe: WorldRecipe::Fixture {
                min_cell: FIXTURE_MIN,
                size_cells: FIXTURE_SIZE,
            },
            cold_cache: true,
        },
        width: 1280,
        height: 720,
        initial_pose: CameraPose {
            eye,
            target,
            up: [0.0, 1.0, 0.0],
            fov_y_deg: 60.0,
            near_m: 0.025,
            far_m: 150.0,
        },
        route: Route::Stationary,
        route_speed_mps: 0.0,
        route_step_s: 1.0 / 60.0,
        warmup_frames: 4,
        timing_frames,
        checkpoint_frames: vec![0, (inject_frame + 5).min(timing_frames - 1)],
        edits: vec![EditEvent {
            frame_index: inject_frame,
            revision: 1,
            label: "holdout_place_tower".to_owned(),
            ops: vec![EditOp::SetBox {
                min: place_min,
                max_exclusive: place_max,
                material: mat,
            }],
        }],
        probes: vec![],
        oracle_min_cell: FIXTURE_MIN,
        oracle_size_cells: FIXTURE_SIZE,
        is_edit_test: true,
        thresholds: GateThresholds::strict_native(),
    }]
}
