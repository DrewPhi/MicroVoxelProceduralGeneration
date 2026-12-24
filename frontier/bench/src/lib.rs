//! Implementation-agnostic, headless voxel rendering benchmark harness.
//!
//! Connects to any renderer implementing [`target::VoxelBenchTarget`] without
//! depending on internal engine data structures, shaders, or GPU backends.
//! Evaluates seven orthogonal correctness gates alongside dual primary metrics:
//! - Metric A: `p95_frame_ms` (lower is better) on a readback-free timing pass.
//! - Metric B: `verified_visible_surface_voxels_per_sec` (higher is better),
//!   computed from the independent CPU DDA oracle and gated behind all 7 gates.

pub mod grader;
pub mod oracle;
pub mod review;
pub mod runner;
pub mod suite;
pub mod target;

pub use grader::{
    CaseReport, GateResult, GateStatus, MetricSummary, SuiteReport,
};
pub use runner::{run_case, run_suite, RunOptions};
pub use suite::{BenchmarkCase, EditEvent, GateThresholds, ProbeBox, SuiteTier};
pub use target::{
    AdapterInfo, BenchError, CameraPose, CapturedFrame, EditOp, FrameOutput,
    FrameRequest, LoadStats, VoxelBenchTarget, WorldRecipe, WorldSpec,
};
