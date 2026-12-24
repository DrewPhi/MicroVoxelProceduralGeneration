//! Black-box trait contract for voxel rendering benchmark candidates.
//!
//! This Rust trait is intentionally isomorphic to a future JSONL stdio + raw
//! binary framebuffer wire protocol so other engines/languages can connect later.

use frontier_world::Material;
use std::fmt;

/// Error returned by a benchmark candidate or the harness.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct BenchError {
    pub message: String,
}

impl BenchError {
    pub fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
        }
    }
}

impl fmt::Display for BenchError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for BenchError {}

/// Hardware and implementation provenance disclosed by the candidate.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AdapterInfo {
    pub renderer_name: String,
    pub adapter_name: String,
    pub backend: String,
    pub driver: String,
    pub device_type: String,
    pub vsync: bool,
    pub render_scale_is_one: bool,
    pub msaa_samples: u32,
    pub atmosphere_enabled: bool,
    pub disk_cache_enabled: bool,
}

impl AdapterInfo {
    /// Detect common CPU/software rasterizers so performance claims are flagged.
    pub fn is_software_fallback(&self) -> bool {
        let lower_name = self.adapter_name.to_ascii_lowercase();
        let lower_type = self.device_type.to_ascii_lowercase();
        lower_type.contains("cpu")
            || lower_name.contains("llvmpipe")
            || lower_name.contains("swiftshader")
            || lower_name.contains("lavapipe")
            || lower_name.contains("warp")
    }
}

/// World recipe loaded for a benchmark scenario.
#[derive(Clone, Debug, PartialEq)]
pub enum WorldRecipe {
    /// Bounded native voxel fixture containing cave mouth, overhang, and bridge.
    Fixture {
        min_cell: [i64; 3],
        size_cells: [usize; 3],
    },
    /// Legacy spiky FBM terrain matching PRIMARY_VISUAL_CHECK.md.
    LegacyTerrain {
        scale_m: f64,
        amplitude_m: f64,
        octaves: u32,
        roughness: f64,
    },
    /// Regional mountain ridges and valleys.
    RegionalTerrain {
        scale_m: f64,
        amplitude_m: f64,
        octaves: u32,
        roughness: f64,
    },
}

/// Immutable specification passed to [`VoxelBenchTarget::load_world`].
#[derive(Clone, Debug, PartialEq)]
pub struct WorldSpec {
    pub case_id: String,
    pub seed: u64,
    pub voxel_size_m: f64,
    pub recipe: WorldRecipe,
    pub cold_cache: bool,
}

/// Initialization telemetry returned after loading a world.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct LoadStats {
    pub self_reported_ready_ms: Option<f64>,
    pub rss_bytes: Option<u64>,
    pub vram_bytes: Option<u64>,
}

/// Exact camera pose in world-space meters (right-handed, +Y up).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CameraPose {
    pub eye: [f64; 3],
    pub target: [f64; 3],
    pub up: [f64; 3],
    pub fov_y_deg: f64,
    pub near_m: f64,
    pub far_m: f64,
}

impl CameraPose {
    /// Convert RH zero-to-one perspective NDC depth to center-ray distance (meters).
    pub fn ndc_depth_to_ray_distance(
        &self,
        ndc_depth: f32,
        px: u32,
        py: u32,
        width: u32,
        height: u32,
    ) -> f64 {
        let d = ndc_depth as f64;
        let t = (self.fov_y_deg.to_radians() * 0.5).tan();
        let x = ((px as f64 + 0.5) * 2.0 / width as f64 - 1.0) * t * width as f64 / height as f64;
        let y = (1.0 - (py as f64 + 0.5) * 2.0 / height as f64) * t;
        let z = self.near_m * self.far_m / (self.far_m - d * (self.far_m - self.near_m));
        z * (1.0 + x * x + y * y).sqrt()
    }
}

/// Canonical integer-cell edit injected dynamically during a benchmark.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EditOp {
    /// Inclusive-min, exclusive-max box of canonical voxels set to `material`.
    SetBox {
        min: [i64; 3],
        max_exclusive: [i64; 3],
        material: Material,
    },
}

impl EditOp {
    /// Apply this edit operation directly to a canonical `frontier_world::World`.
    pub fn apply_to_world(&self, world: &mut frontier_world::World) {
        match *self {
            EditOp::SetBox {
                min,
                max_exclusive,
                material,
            } => {
                let mut batch = Vec::new();
                for z in min[2]..max_exclusive[2] {
                    for y in min[1]..max_exclusive[1] {
                        for x in min[0]..max_exclusive[0] {
                            batch.push((frontier_world::Cell { x, y, z }, material));
                        }
                    }
                }
                world.set_batch(batch);
            }
        }
    }
}

/// Request to render a single frame at an explicit pose and monotonic epoch.
#[derive(Clone, Debug, PartialEq)]
pub struct FrameRequest {
    pub epoch: u64,
    pub pose: CameraPose,
    pub width: u32,
    pub height: u32,
    /// When `false`, candidates should skip GPU-to-CPU framebuffer readback so
    /// frame-time pacing reflects real steady-state rendering.
    pub capture: bool,
}

/// Raw unclipped framebuffer captured for oracle verification.
#[derive(Clone, Debug)]
pub struct CapturedFrame {
    pub width: u32,
    pub height: u32,
    /// Row-major unclipped linear RGB (`width * height * 3` floats).
    pub linear_rgb: Vec<f32>,
    /// Row-major RH zero-to-one perspective depth (`width * height` floats).
    /// Values `< 0.0`, `>= 1.0`, or non-finite indicate a miss (sky/background).
    pub depth_ndc: Vec<f32>,
}

/// Per-frame output returned by a candidate after rendering.
#[derive(Clone, Debug)]
pub struct FrameOutput {
    pub epoch: u64,
    pub revision_rendered: u64,
    pub coverage_ready: bool,
    /// Self-reported isolated GPU time (cross-checked against harness wall-clock).
    pub gpu_ms: Option<f64>,
    pub cpu_encode_ms: Option<f64>,
    pub rss_bytes: Option<u64>,
    pub vram_bytes: Option<u64>,
    pub captured: Option<CapturedFrame>,
}

/// Implementation-agnostic interface for headless voxel renderer benchmarking.
pub trait VoxelBenchTarget {
    fn adapter_info(&self) -> AdapterInfo;
    fn load_world(&mut self, spec: &WorldSpec) -> Result<LoadStats, BenchError>;
    fn apply_edit(&mut self, revision: u64, ops: &[EditOp]) -> Result<(), BenchError>;
    fn render_frame(&mut self, req: &FrameRequest) -> Result<FrameOutput, BenchError>;
}
