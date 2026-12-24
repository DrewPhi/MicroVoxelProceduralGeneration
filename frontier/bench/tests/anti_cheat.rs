//! Negative tests verifying that common reward-hacking strategies fail
//! their corresponding correctness gates, while an honest oracle-backed
//! candidate passes all 7 gates and earns rankable A & B metrics.

use frontier_reference::Snapshot;
use frontier_runtime::routes::Route;
use frontier_world::{voxel_size, Material, World};
use voxel_bench::suite::holdout_suite;
use voxel_bench::{
    run_case, AdapterInfo, BenchError, BenchmarkCase, CameraPose, CapturedFrame, EditEvent,
    EditOp, FrameOutput, FrameRequest, GateStatus, GateThresholds, LoadStats, RunOptions,
    VoxelBenchTarget, WorldRecipe, WorldSpec,
};

fn honest_adapter() -> AdapterInfo {
    AdapterInfo {
        renderer_name: "mock-honest".to_owned(),
        adapter_name: "Test GPU".to_owned(),
        backend: "Mock".to_owned(),
        driver: "1.0".to_owned(),
        device_type: "DiscreteGpu".to_owned(),
        vsync: false,
        render_scale_is_one: true,
        msaa_samples: 1,
        atmosphere_enabled: false,
        disk_cache_enabled: false,
    }
}

fn tiny_edit_case(route: Route, speed: f64) -> BenchmarkCase {
    BenchmarkCase {
        id: "tiny_edit_test".to_owned(),
        world: WorldSpec {
            case_id: "tiny_edit_test".to_owned(),
            seed: 7,
            voxel_size_m: voxel_size(),
            recipe: WorldRecipe::Fixture {
                min_cell: [-32, -8, -32],
                size_cells: [64, 64, 64],
            },
            cold_cache: true,
        },
        width: 48,
        height: 36,
        initial_pose: CameraPose {
            eye: [2.5, 2.5, -3.5],
            target: [0.0, 0.5, 0.0],
            up: [0.0, 1.0, 0.0],
            fov_y_deg: 60.0,
            near_m: 0.025,
            far_m: 30.0,
        },
        route,
        route_speed_mps: speed,
        route_step_s: 1.0 / 30.0,
        warmup_frames: 1,
        timing_frames: 8,
        checkpoint_frames: vec![0, 6],
        edits: vec![EditEvent {
            frame_index: 3,
            revision: 1,
            label: "place_block".to_owned(),
            ops: vec![EditOp::SetBox {
                min: [-6, 8, -6],
                max_exclusive: [6, 26, 6],
                material: Material::Stone,
            }],
        }],
        probes: vec![],
        oracle_min_cell: [-32, -8, -32],
        oracle_size_cells: [64, 64, 64],
        is_edit_test: true,
        thresholds: GateThresholds::strict_native(),
    }
}

fn ray_distance_to_ndc(dist: f64, pose: &CameraPose, px: u32, py: u32, w: u32, h: u32) -> f32 {
    if !dist.is_finite() {
        return 1.0;
    }
    let t = (pose.fov_y_deg.to_radians() * 0.5).tan();
    let x = ((px as f64 + 0.5) * 2.0 / w as f64 - 1.0) * t * w as f64 / h as f64;
    let y = (1.0 - (py as f64 + 0.5) * 2.0 / h as f64) * t;
    let z = dist / (1.0 + x * x + y * y).sqrt();
    let n = pose.near_m;
    let f = pose.far_m;
    let ndc = f * (z - n) / (z * (f - n));
    ndc as f32
}

struct CheatTarget {
    adapter: AdapterInfo,
    world: Option<World>,
    snapshot: Option<Snapshot>,
    min_cell: [i64; 3],
    size_cells: [usize; 3],
    revision: u64,
    blank: bool,
    ignore_edits: bool,
    freeze_frame: bool,
    blinky: bool,
    frozen_cache: Option<CapturedFrame>,
    frame_counter: usize,
}

impl CheatTarget {
    fn honest(min_cell: [i64; 3], size_cells: [usize; 3]) -> Self {
        Self {
            adapter: honest_adapter(),
            world: None,
            snapshot: None,
            min_cell,
            size_cells,
            revision: 0,
            blank: false,
            ignore_edits: false,
            freeze_frame: false,
            blinky: false,
            frozen_cache: None,
            frame_counter: 0,
        }
    }
}

impl VoxelBenchTarget for CheatTarget {
    fn adapter_info(&self) -> AdapterInfo {
        self.adapter.clone()
    }
    fn load_world(&mut self, spec: &WorldSpec) -> Result<LoadStats, BenchError> {
        let world = World::new(spec.seed);
        let snap = Snapshot::from_world(&world, self.min_cell, self.size_cells);
        self.world = Some(world);
        self.snapshot = Some(snap);
        self.revision = 0;
        self.frozen_cache = None;
        self.frame_counter = 0;
        Ok(LoadStats::default())
    }
    fn apply_edit(&mut self, revision: u64, ops: &[EditOp]) -> Result<(), BenchError> {
        if self.ignore_edits {
            return Ok(());
        }
        let world = self.world.as_mut().unwrap();
        for op in ops {
            op.apply_to_world(world);
        }
        self.snapshot = Some(Snapshot::from_world(world, self.min_cell, self.size_cells));
        self.revision = revision;
        Ok(())
    }
    fn render_frame(&mut self, req: &FrameRequest) -> Result<FrameOutput, BenchError> {
        let fc = self.frame_counter;
        self.frame_counter += 1;
        let captured = if req.capture {
            if self.blank {
                let n = (req.width * req.height) as usize;
                Some(CapturedFrame {
                    width: req.width,
                    height: req.height,
                    linear_rgb: vec![0.0; n * 3],
                    depth_ndc: vec![1.0; n],
                })
            } else if self.freeze_frame && self.frozen_cache.is_some() {
                self.frozen_cache.clone()
            } else {
                let snap = self.snapshot.as_ref().unwrap();
                let oracle =
                    voxel_bench::oracle::render_oracle_from_snapshot(snap, &req.pose, req.width, req.height);
                let mut depth_ndc = Vec::with_capacity(oracle.distance_m.len());
                for py in 0..req.height {
                    for px in 0..req.width {
                        let i = (py * req.width + px) as usize;
                        let mut d = if oracle.hit[i] {
                            ray_distance_to_ndc(
                                oracle.distance_m[i],
                                &req.pose,
                                px,
                                py,
                                req.width,
                                req.height,
                            )
                        } else {
                            1.0
                        };
                        if self.blinky && fc == 1 && i % 5 == 0 {
                            d = if oracle.hit[i] { 1.0 } else { 0.5 };
                        }
                        depth_ndc.push(d);
                    }
                }
                let frame = CapturedFrame {
                    width: req.width,
                    height: req.height,
                    linear_rgb: oracle.linear_rgb,
                    depth_ndc,
                };
                if self.freeze_frame {
                    self.frozen_cache = Some(frame.clone());
                }
                Some(frame)
            }
        } else {
            None
        };

        Ok(FrameOutput {
            epoch: req.epoch,
            revision_rendered: self.revision,
            coverage_ready: true,
            gpu_ms: Some(1.0),
            cpu_encode_ms: Some(0.5),
            rss_bytes: Some(1024 * 1024),
            vram_bytes: Some(1024 * 1024),
            captured,
        })
    }
}

fn gate_status(report: &voxel_bench::CaseReport, name: &str) -> GateStatus {
    report
        .gates
        .iter()
        .find(|g| g.name == name)
        .unwrap_or_else(|| panic!("missing gate {name}"))
        .status
}

#[test]
fn honest_target_passes_all_gates_and_earns_metrics() {
    let case = tiny_edit_case(Route::Stationary, 0.0);
    let mut target = CheatTarget::honest(case.oracle_min_cell, case.oracle_size_cells);
    let report = run_case(&mut target, &case, &RunOptions::verified("test")).unwrap();
    assert!(report.all_gates_passed, "{:?}", report.gates);
    assert!(report.metrics.oracle_visible_surface_voxels > 0);
    assert!(report.metrics.p95_frame_ms.is_some());
    assert!(report.metrics.verified_visible_surface_voxels_per_sec.is_some());
}

#[test]
fn blank_frame_cheat_fails_coverage_and_appearance() {
    let case = tiny_edit_case(Route::Stationary, 0.0);
    let mut target = CheatTarget::honest(case.oracle_min_cell, case.oracle_size_cells);
    target.blank = true;
    let report = run_case(&mut target, &case, &RunOptions::verified("test")).unwrap();
    assert!(!report.all_gates_passed);
    assert_eq!(gate_status(&report, "G1_coverage_topology"), GateStatus::Fail);
    assert_eq!(gate_status(&report, "G6_appearance_sanity"), GateStatus::Fail);
    assert!(report.metrics.verified_visible_surface_voxels_per_sec.is_none());
}

#[test]
fn ignore_edits_cheat_fails_gate3() {
    let case = tiny_edit_case(Route::Stationary, 0.0);
    let mut target = CheatTarget::honest(case.oracle_min_cell, case.oracle_size_cells);
    target.ignore_edits = true;
    let report = run_case(&mut target, &case, &RunOptions::verified("test")).unwrap();
    assert!(!report.all_gates_passed);
    assert_eq!(gate_status(&report, "G3_live_edits"), GateStatus::Fail);
}

#[test]
fn frozen_frame_during_motion_fails_gate4() {
    let case = tiny_edit_case(Route::Fly, 4.0);
    let mut target = CheatTarget::honest(case.oracle_min_cell, case.oracle_size_cells);
    target.freeze_frame = true;
    let report = run_case(&mut target, &case, &RunOptions::verified("test")).unwrap();
    assert!(!report.all_gates_passed);
    assert_eq!(gate_status(&report, "G4_motion_tails"), GateStatus::Fail);
}

#[test]
fn blinky_coverage_fails_gate5() {
    let case = tiny_edit_case(Route::Stationary, 0.0);
    let mut target = CheatTarget::honest(case.oracle_min_cell, case.oracle_size_cells);
    target.blinky = true;
    let report = run_case(&mut target, &case, &RunOptions::verified("test")).unwrap();
    assert!(!report.all_gates_passed);
    assert_eq!(gate_status(&report, "G5_temporal_stability"), GateStatus::Fail);
}

#[test]
fn fog_or_vsync_or_downscale_fails_gate7() {
    let case = tiny_edit_case(Route::Stationary, 0.0);
    for tweak in 0..3 {
        let mut target = CheatTarget::honest(case.oracle_min_cell, case.oracle_size_cells);
        match tweak {
            0 => target.adapter.atmosphere_enabled = true,
            1 => target.adapter.vsync = true,
            _ => target.adapter.render_scale_is_one = false,
        }
        let report = run_case(&mut target, &case, &RunOptions::verified("test")).unwrap();
        assert!(!report.all_gates_passed);
        assert_eq!(gate_status(&report, "G7_provenance_integrity"), GateStatus::Fail);
    }
}

#[test]
fn holdout_suite_is_deterministic_and_seed_sensitive() {
    let a1 = holdout_suite(42);
    let a2 = holdout_suite(42);
    let b = holdout_suite(99);
    assert_eq!(a1[0].world.seed, a2[0].world.seed);
    assert_eq!(a1[0].initial_pose.eye, a2[0].initial_pose.eye);
    assert_eq!(a1[0].edits, a2[0].edits);
    assert_ne!(a1[0].world.seed, b[0].world.seed);
    assert_ne!(a1[0].initial_pose.eye, b[0].initial_pose.eye);
}
