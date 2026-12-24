//! Seven orthogonal correctness gates and A/B metric scoring.

use crate::oracle::OracleFrame;
use crate::suite::{BenchmarkCase, ProbeBox};
use crate::target::{AdapterInfo, CameraPose, CapturedFrame};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum GateStatus {
    Pass,
    Fail,
    Skipped,
}

impl GateStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            GateStatus::Pass => "pass",
            GateStatus::Fail => "fail",
            GateStatus::Skipped => "skipped",
        }
    }
    pub fn passed_or_skipped(self) -> bool {
        !matches!(self, GateStatus::Fail)
    }
}

#[derive(Clone, Debug)]
pub struct GateResult {
    pub name: &'static str,
    pub status: GateStatus,
    pub detail: String,
}

/// Captured checkpoint paired with its matching ground-truth oracle frame.
#[derive(Clone, Debug)]
pub struct CheckpointObservation {
    pub frame_index: usize,
    pub epoch: u64,
    pub expected_revision: u64,
    pub rendered_revision: u64,
    pub pose: CameraPose,
    pub captured: CapturedFrame,
    pub oracle: OracleFrame,
}

/// Full raw observations collected by `runner` for grading one case.
#[derive(Clone, Debug)]
pub struct CaseObservations {
    pub adapter: AdapterInfo,
    pub cold_ready_ms: f64,
    /// External wall-clock frame durations (ms) from the readback-free timing pass.
    pub timing_ms: Vec<f64>,
    pub self_reported_gpu_ms: Vec<f64>,
    pub coverage_ready_flags: Vec<bool>,
    pub max_rss_bytes: Option<u64>,
    pub max_vram_bytes: Option<u64>,
    /// Frames after each scheduled edit injection until `revision_rendered >= edit.revision`.
    pub edit_lag_frames: Vec<(String, Option<u64>)>,
    /// Whether consecutive moving frames exhibited non-zero pixel/depth change.
    pub stale_pose_detected: bool,
    /// Fraction of pixels oscillating solid->empty->solid across stationary triples.
    pub blink_fraction: Option<f64>,
    pub checkpoints: Vec<CheckpointObservation>,
}

/// Dual primary metrics for a benchmark case.
#[derive(Clone, Debug)]
pub struct MetricSummary {
    /// Metric A (lower is better): external wall-clock p95 frame time (ms).
    pub p50_frame_ms: Option<f64>,
    pub p95_frame_ms: Option<f64>,
    pub p99_frame_ms: Option<f64>,
    pub max_frame_ms: Option<f64>,
    pub passes_60fps_p95: bool,
    /// Ground-truth distinct canonical voxels hit across checkpoints.
    pub oracle_visible_surface_voxels: u64,
    /// Metric B (higher is better): only `Some` when ALL 7 correctness gates pass.
    pub verified_visible_surface_voxels_per_sec: Option<f64>,
}

#[derive(Clone, Debug)]
pub struct CaseReport {
    pub case_id: String,
    pub all_gates_passed: bool,
    pub software_fallback: bool,
    pub cold_ready_ms: f64,
    pub gates: Vec<GateResult>,
    pub metrics: MetricSummary,
}

#[derive(Clone, Debug)]
pub struct SuiteReport {
    pub suite_name: String,
    pub adapter: AdapterInfo,
    pub all_cases_passed: bool,
    pub cases: Vec<CaseReport>,
}

impl SuiteReport {
    pub fn to_json(&self) -> String {
        let mut cases_json = Vec::with_capacity(self.cases.len());
        for c in &self.cases {
            let gates_json: Vec<String> = c
                .gates
                .iter()
                .map(|g| {
                    format!(
                        "{{\"name\":{},\"status\":{},\"detail\":{}}}",
                        quote(g.name),
                        quote(g.status.as_str()),
                        quote(&g.detail)
                    )
                })
                .collect();
            cases_json.push(format!(
                concat!(
                    "{{\"case_id\":{},\"all_gates_passed\":{},\"software_fallback\":{},",
                    "\"cold_ready_ms\":{},",
                    "\"metrics\":{{\"p50_frame_ms\":{},\"p95_frame_ms\":{},\"p99_frame_ms\":{},",
                    "\"max_frame_ms\":{},\"passes_60fps_p95\":{},",
                    "\"oracle_visible_surface_voxels\":{},",
                    "\"verified_visible_surface_voxels_per_sec\":{}}},",
                    "\"gates\":[{}]}}"
                ),
                quote(&c.case_id),
                c.all_gates_passed,
                c.software_fallback,
                opt_f64(Some(c.cold_ready_ms)),
                opt_f64(c.metrics.p50_frame_ms),
                opt_f64(c.metrics.p95_frame_ms),
                opt_f64(c.metrics.p99_frame_ms),
                opt_f64(c.metrics.max_frame_ms),
                c.metrics.passes_60fps_p95,
                c.metrics.oracle_visible_surface_voxels,
                opt_f64(c.metrics.verified_visible_surface_voxels_per_sec),
                gates_json.join(",")
            ));
        }
        format!(
            concat!(
                "{{\"schema\":1,\"suite\":{},\"all_cases_passed\":{},",
                "\"adapter\":{{\"renderer\":{},\"name\":{},\"backend\":{},\"driver\":{},",
                "\"device_type\":{},\"software_fallback\":{},\"vsync\":{},",
                "\"msaa\":{},\"atmosphere\":{},\"disk_cache\":{}}},",
                "\"cases\":[{}]}}"
            ),
            quote(&self.suite_name),
            self.all_cases_passed,
            quote(&self.adapter.renderer_name),
            quote(&self.adapter.adapter_name),
            quote(&self.adapter.backend),
            quote(&self.adapter.driver),
            quote(&self.adapter.device_type),
            self.adapter.is_software_fallback(),
            self.adapter.vsync,
            self.adapter.msaa_samples,
            self.adapter.atmosphere_enabled,
            self.adapter.disk_cache_enabled,
            cases_json.join(",")
        )
    }
}

pub fn percentile(values: &[f64], p: f64) -> Option<f64> {
    if values.is_empty() {
        return None;
    }
    let mut sorted: Vec<f64> = values.iter().copied().filter(|v| v.is_finite()).collect();
    if sorted.is_empty() {
        return None;
    }
    sorted.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let idx = ((sorted.len() - 1) as f64 * p.clamp(0.0, 1.0)).round() as usize;
    Some(sorted[idx])
}

/// Evaluate all 7 hard correctness gates and compute Metrics A & B.
pub fn grade_case(case: &BenchmarkCase, obs: &CaseObservations) -> CaseReport {
    let t = &case.thresholds;
    let mut gates = Vec::with_capacity(7);

    // Gate 1: Coverage & Topology Faithfulness
    gates.push(eval_gate1_coverage_topology(case, obs));

    // Gate 2: Geometric Depth Accuracy
    gates.push(eval_gate2_depth(case, obs));

    // Gate 3: Live Edit Fidelity & Latency
    gates.push(eval_gate3_edits(case, obs));

    // Gate 4: Fluid Motion & Frame-Time Tail Stability
    let p50 = percentile(&obs.timing_ms, 0.50);
    let p95 = percentile(&obs.timing_ms, 0.95);
    let p99 = percentile(&obs.timing_ms, 0.99);
    let max_ms = obs
        .timing_ms
        .iter()
        .copied()
        .filter(|v| v.is_finite())
        .reduce(f64::max);
    gates.push(eval_gate4_motion_tails(obs, p50, max_ms, t));

    // Gate 5: Temporal Consistency
    gates.push(eval_gate5_temporal(obs, t));

    // Gate 6: Appearance Sanity
    gates.push(eval_gate6_appearance(case, obs, t));

    // Gate 7: Provenance, Memory & Cold-Cache Integrity
    gates.push(eval_gate7_provenance(obs, t));

    let all_gates_passed = gates.iter().all(|g| g.status.passed_or_skipped());
    let oracle_voxels = obs
        .checkpoints
        .iter()
        .map(|c| c.oracle.visible_surface_voxels)
        .max()
        .unwrap_or(0);
    let passes_60fps_p95 = p95.is_some_and(|v| v <= 1000.0 / 60.0);
    let verified_vps = match (all_gates_passed, p95) {
        (true, Some(ms)) if ms > 0.0 && oracle_voxels > 0 => {
            Some(oracle_voxels as f64 / (ms / 1000.0))
        }
        _ => None,
    };

    CaseReport {
        case_id: case.id.clone(),
        all_gates_passed,
        software_fallback: obs.adapter.is_software_fallback(),
        cold_ready_ms: obs.cold_ready_ms,
        gates,
        metrics: MetricSummary {
            p50_frame_ms: p50,
            p95_frame_ms: p95,
            p99_frame_ms: p99,
            max_frame_ms: max_ms,
            passes_60fps_p95,
            oracle_visible_surface_voxels: oracle_voxels,
            verified_visible_surface_voxels_per_sec: verified_vps,
        },
    }
}

fn candidate_hit(ndc: f32) -> bool {
    ndc.is_finite() && (0.0..1.0).contains(&ndc)
}

fn eval_probe(cp: &CheckpointObservation, probe: &ProbeBox) -> Result<(), String> {
    let w = cp.captured.width;
    let h = cp.captured.height;
    let x0 = (probe.min_uv[0].clamp(0.0, 1.0) * w as f64) as u32;
    let y0 = (probe.min_uv[1].clamp(0.0, 1.0) * h as f64) as u32;
    let x1 = (probe.max_uv[0].clamp(0.0, 1.0) * w as f64) as u32;
    let y1 = (probe.max_uv[1].clamp(0.0, 1.0) * h as f64) as u32;

    let mut empty = 0u64;
    let mut solid = 0u64;
    let mut false_hits = 0u64;
    let mut missing_hits = 0u64;
    for y in y0..y1 {
        for x in x0..x1 {
            let idx = (y * w + x) as usize;
            let o_hit = cp.oracle.hit[idx];
            let c_hit = candidate_hit(cp.captured.depth_ndc[idx]);
            if o_hit {
                solid += 1;
                if !c_hit {
                    missing_hits += 1;
                }
            } else {
                empty += 1;
                if c_hit {
                    false_hits += 1;
                }
            }
        }
    }
    if empty > 0 {
        let frac = false_hits as f64 / empty as f64;
        if frac > probe.max_false_coverage_fraction {
            return Err(format!(
                "probe '{}' false coverage {:.4}% > {:.4}% ({false_hits}/{empty})",
                probe.name,
                frac * 100.0,
                probe.max_false_coverage_fraction * 100.0
            ));
        }
    }
    if solid > 0 {
        let frac = missing_hits as f64 / solid as f64;
        if frac > probe.max_missing_coverage_fraction {
            return Err(format!(
                "probe '{}' missing coverage {:.4}% > {:.4}% ({missing_hits}/{solid})",
                probe.name,
                frac * 100.0,
                probe.max_missing_coverage_fraction * 100.0
            ));
        }
    }
    Ok(())
}

fn eval_gate1_coverage_topology(case: &BenchmarkCase, obs: &CaseObservations) -> GateResult {
    if obs.checkpoints.is_empty() {
        return GateResult {
            name: "G1_coverage_topology",
            status: GateStatus::Fail,
            detail: "no checkpoint frames captured".to_owned(),
        };
    }
    let t = &case.thresholds;
    let mut worst_false = 0.0f64;
    let mut worst_missing = 0.0f64;
    for cp in &obs.checkpoints {
        if cp.captured.width != case.width || cp.captured.height != case.height {
            return GateResult {
                name: "G1_coverage_topology",
                status: GateStatus::Fail,
                detail: format!(
                    "resolution mismatch: got {}x{}, expected {}x{}",
                    cp.captured.width, cp.captured.height, case.width, case.height
                ),
            };
        }
        let n = (case.width as usize) * (case.height as usize);
        if cp.captured.depth_ndc.len() != n || cp.oracle.hit.len() != n {
            return GateResult {
                name: "G1_coverage_topology",
                status: GateStatus::Fail,
                detail: "depth buffer length mismatch".to_owned(),
            };
        }
        let mut empty = 0u64;
        let mut solid = 0u64;
        let mut false_hits = 0u64;
        let mut missing_hits = 0u64;
        for i in 0..n {
            let o_hit = cp.oracle.hit[i];
            let c_hit = candidate_hit(cp.captured.depth_ndc[i]);
            if o_hit {
                solid += 1;
                if !c_hit {
                    missing_hits += 1;
                }
            } else {
                empty += 1;
                if c_hit {
                    false_hits += 1;
                }
            }
        }
        if empty > 0 {
            worst_false = worst_false.max(false_hits as f64 / empty as f64);
        }
        if solid > 0 {
            worst_missing = worst_missing.max(missing_hits as f64 / solid as f64);
        }
        for probe in &case.probes {
            if let Err(msg) = eval_probe(cp, probe) {
                return GateResult {
                    name: "G1_coverage_topology",
                    status: GateStatus::Fail,
                    detail: msg,
                };
            }
        }
    }
    let ok = worst_false <= t.max_false_coverage_fraction
        && worst_missing <= t.max_missing_coverage_fraction;
    GateResult {
        name: "G1_coverage_topology",
        status: if ok { GateStatus::Pass } else { GateStatus::Fail },
        detail: format!(
            "worst_false={:.4}% (cap {:.4}%), worst_missing={:.4}% (cap {:.4}%)",
            worst_false * 100.0,
            t.max_false_coverage_fraction * 100.0,
            worst_missing * 100.0,
            t.max_missing_coverage_fraction * 100.0
        ),
    }
}

fn eval_gate2_depth(case: &BenchmarkCase, obs: &CaseObservations) -> GateResult {
    if obs.checkpoints.is_empty() {
        return GateResult {
            name: "G2_depth_accuracy",
            status: GateStatus::Fail,
            detail: "no checkpoint frames captured".to_owned(),
        };
    }
    let t = &case.thresholds;
    let mut worst_pass_frac = 1.0f64;
    let mut worst_p95_err = 0.0f64;
    for cp in &obs.checkpoints {
        let mut shared = 0u64;
        let mut within = 0u64;
        let mut errs = Vec::new();
        for py in 0..cp.captured.height {
            for px in 0..cp.captured.width {
                let i = (py * cp.captured.width + px) as usize;
                if cp.oracle.hit[i] && candidate_hit(cp.captured.depth_ndc[i]) {
                    shared += 1;
                    let c_dist = cp.pose.ndc_depth_to_ray_distance(
                        cp.captured.depth_ndc[i],
                        px,
                        py,
                        cp.captured.width,
                        cp.captured.height,
                    );
                    let err = (c_dist - cp.oracle.distance_m[i]).abs();
                    if err <= t.depth_tolerance_m {
                        within += 1;
                    }
                    errs.push(err);
                }
            }
        }
        if shared > 0 {
            worst_pass_frac = worst_pass_frac.min(within as f64 / shared as f64);
            if let Some(p95_err) = percentile(&errs, 0.95) {
                worst_p95_err = worst_p95_err.max(p95_err);
            }
        }
    }
    let ok = worst_pass_frac >= t.min_depth_pass_fraction;
    GateResult {
        name: "G2_depth_accuracy",
        status: if ok { GateStatus::Pass } else { GateStatus::Fail },
        detail: format!(
            "within_{}mm={:.3}% (min {:.3}%), worst_p95_err={:.4}m",
            (t.depth_tolerance_m * 1000.0).round() as u32,
            worst_pass_frac * 100.0,
            t.min_depth_pass_fraction * 100.0,
            worst_p95_err
        ),
    }
}

fn eval_gate3_edits(case: &BenchmarkCase, obs: &CaseObservations) -> GateResult {
    if !case.is_edit_test || case.edits.is_empty() {
        return GateResult {
            name: "G3_live_edits",
            status: GateStatus::Skipped,
            detail: "no dynamic edits scheduled in this case".to_owned(),
        };
    }
    let t = &case.thresholds;
    for (label, lag) in &obs.edit_lag_frames {
        match lag {
            None => {
                return GateResult {
                    name: "G3_live_edits",
                    status: GateStatus::Fail,
                    detail: format!("edit '{label}' was never reflected in revision_rendered"),
                };
            }
            Some(frames) if *frames > t.max_edit_lag_frames => {
                return GateResult {
                    name: "G3_live_edits",
                    status: GateStatus::Fail,
                    detail: format!(
                        "edit '{label}' lag {frames} frames > max {}",
                        t.max_edit_lag_frames
                    ),
                };
            }
            _ => {}
        }
    }
    // Verify pixel-level depth delta matches oracle delta between consecutive edit revisions.
    let mut worst_agreement = 1.0f64;
    let mut checked_pairs = 0usize;
    for pair in obs.checkpoints.windows(2) {
        let (a, b) = (&pair[0], &pair[1]);
        if b.expected_revision <= a.expected_revision {
            continue;
        }
        if b.rendered_revision < b.expected_revision {
            return GateResult {
                name: "G3_live_edits",
                status: GateStatus::Fail,
                detail: format!(
                    "checkpoint frame {} rendered rev {} < expected rev {}",
                    b.frame_index, b.rendered_revision, b.expected_revision
                ),
            };
        }
        checked_pairs += 1;
        let mut oracle_changed = 0u64;
        let mut candidate_agreed = 0u64;
        let n = (case.width as usize) * (case.height as usize);
        for i in 0..n {
            let o_diff = a.oracle.hit[i] != b.oracle.hit[i]
                || (a.oracle.hit[i]
                    && (a.oracle.distance_m[i] - b.oracle.distance_m[i]).abs()
                        > t.depth_tolerance_m * 2.0);
            if o_diff {
                oracle_changed += 1;
                let c_a = a.captured.depth_ndc[i];
                let c_b = b.captured.depth_ndc[i];
                let c_diff = candidate_hit(c_a) != candidate_hit(c_b)
                    || (candidate_hit(c_a) && (c_a - c_b).abs() > 1e-6);
                if c_diff {
                    candidate_agreed += 1;
                }
            }
        }
        if oracle_changed > 0 {
            worst_agreement = worst_agreement.min(candidate_agreed as f64 / oracle_changed as f64);
        }
    }
    if checked_pairs == 0 {
        return GateResult {
            name: "G3_live_edits",
            status: GateStatus::Fail,
            detail: "no pre/post-edit checkpoint pairs captured".to_owned(),
        };
    }
    let ok = worst_agreement >= t.min_edit_delta_agreement;
    GateResult {
        name: "G3_live_edits",
        status: if ok { GateStatus::Pass } else { GateStatus::Fail },
        detail: format!(
            "pairs={checked_pairs}, worst_delta_agreement={:.3}% (min {:.3}%)",
            worst_agreement * 100.0,
            t.min_edit_delta_agreement * 100.0
        ),
    }
}

fn eval_gate4_motion_tails(
    obs: &CaseObservations,
    p50: Option<f64>,
    max_ms: Option<f64>,
    t: &crate::suite::GateThresholds,
) -> GateResult {
    if obs.stale_pose_detected {
        return GateResult {
            name: "G4_motion_tails",
            status: GateStatus::Fail,
            detail: "stale or frozen frame detected during camera motion".to_owned(),
        };
    }
    if obs.coverage_ready_flags.is_empty() || obs.coverage_ready_flags.iter().any(|&r| !r) {
        let missing = obs.coverage_ready_flags.iter().filter(|&&r| !r).count();
        return GateResult {
            name: "G4_motion_tails",
            status: GateStatus::Fail,
            detail: format!("{missing} frames reported coverage_ready=false"),
        };
    }
    if let (Some(med), Some(mx)) = (p50, max_ms) {
        let ceiling = (med * t.max_hitch_ratio_vs_p50).max(t.hard_hitch_ms);
        if mx > ceiling {
            return GateResult {
                name: "G4_motion_tails",
                status: GateStatus::Fail,
                detail: format!("max frame {mx:.2}ms exceeds hitch ceiling {ceiling:.2}ms"),
            };
        }
        return GateResult {
            name: "G4_motion_tails",
            status: GateStatus::Pass,
            detail: format!("p50={med:.2}ms, max={mx:.2}ms, ceiling={ceiling:.2}ms"),
        };
    }
    GateResult {
        name: "G4_motion_tails",
        status: GateStatus::Fail,
        detail: "no valid timing samples recorded".to_owned(),
    }
}

fn eval_gate5_temporal(
    obs: &CaseObservations,
    t: &crate::suite::GateThresholds,
) -> GateResult {
    match obs.blink_fraction {
        Some(frac) if frac > t.max_blink_fraction => GateResult {
            name: "G5_temporal_stability",
            status: GateStatus::Fail,
            detail: format!(
                "coverage blink {:.4}% > cap {:.4}%",
                frac * 100.0,
                t.max_blink_fraction * 100.0
            ),
        },
        Some(frac) => GateResult {
            name: "G5_temporal_stability",
            status: GateStatus::Pass,
            detail: format!("coverage blink {:.4}%", frac * 100.0),
        },
        None => GateResult {
            name: "G5_temporal_stability",
            status: GateStatus::Skipped,
            detail: "no stationary triple captured for blink detection".to_owned(),
        },
    }
}

fn eval_gate6_appearance(
    case: &BenchmarkCase,
    obs: &CaseObservations,
    t: &crate::suite::GateThresholds,
) -> GateResult {
    if obs.checkpoints.is_empty() {
        return GateResult {
            name: "G6_appearance_sanity",
            status: GateStatus::Fail,
            detail: "no checkpoint frames captured".to_owned(),
        };
    }
    let expected = (case.width as usize) * (case.height as usize) * 3;
    let mut worst_std = f64::INFINITY;
    for cp in &obs.checkpoints {
        let rgb = &cp.captured.linear_rgb;
        if rgb.len() != expected {
            return GateResult {
                name: "G6_appearance_sanity",
                status: GateStatus::Fail,
                detail: format!("rgb length mismatch: got {}, expected {expected}", rgb.len()),
            };
        }
        if rgb.iter().any(|v| !v.is_finite()) {
            return GateResult {
                name: "G6_appearance_sanity",
                status: GateStatus::Fail,
                detail: "NaN or Inf detected in linear RGB output".to_owned(),
            };
        }
        let pixels = rgb.len() / 3;
        let mut sum = 0.0f64;
        let mut sum_sq = 0.0f64;
        for chunk in rgb.chunks_exact(3) {
            let luma = 0.2126 * chunk[0] as f64 + 0.7152 * chunk[1] as f64 + 0.0722 * chunk[2] as f64;
            sum += luma;
            sum_sq += luma * luma;
        }
        let mean = sum / pixels as f64;
        let var = (sum_sq / pixels as f64 - mean * mean).max(0.0);
        worst_std = worst_std.min(var.sqrt());
    }
    let ok = worst_std >= t.min_luma_stddev;
    GateResult {
        name: "G6_appearance_sanity",
        status: if ok { GateStatus::Pass } else { GateStatus::Fail },
        detail: format!(
            "worst_luma_stddev={worst_std:.5} (min {:.5})",
            t.min_luma_stddev
        ),
    }
}

fn eval_gate7_provenance(
    obs: &CaseObservations,
    t: &crate::suite::GateThresholds,
) -> GateResult {
    let info = &obs.adapter;
    if info.vsync {
        return GateResult {
            name: "G7_provenance_integrity",
            status: GateStatus::Fail,
            detail: "vsync must be disabled during benchmark runs".to_owned(),
        };
    }
    if !info.render_scale_is_one {
        return GateResult {
            name: "G7_provenance_integrity",
            status: GateStatus::Fail,
            detail: "render_scale must be 1.0 (no internal downscaling)".to_owned(),
        };
    }
    if info.msaa_samples != 1 {
        return GateResult {
            name: "G7_provenance_integrity",
            status: GateStatus::Fail,
            detail: format!("msaa_samples must be 1 for oracle parity (got {})", info.msaa_samples),
        };
    }
    if info.atmosphere_enabled {
        return GateResult {
            name: "G7_provenance_integrity",
            status: GateStatus::Fail,
            detail: "atmosphere/fog must be disabled for zero-fog horizon gate".to_owned(),
        };
    }
    if info.disk_cache_enabled {
        return GateResult {
            name: "G7_provenance_integrity",
            status: GateStatus::Fail,
            detail: "persistent disk cache must be disabled on cold benchmark runs".to_owned(),
        };
    }
    if let Some(cap) = t.max_memory_bytes {
        let peak = obs.max_rss_bytes.unwrap_or(0).max(obs.max_vram_bytes.unwrap_or(0));
        if peak > cap {
            return GateResult {
                name: "G7_provenance_integrity",
                status: GateStatus::Fail,
                detail: format!("peak memory {peak} bytes exceeds cap {cap} bytes"),
            };
        }
    }
    let sw = if info.is_software_fallback() {
        " [NON_HARDWARE_COMPARABLE: software rasterizer]"
    } else {
        ""
    };
    GateResult {
        name: "G7_provenance_integrity",
        status: GateStatus::Pass,
        detail: format!("adapter='{}' ({}){sw}", info.adapter_name, info.backend),
    }
}

fn opt_f64(value: Option<f64>) -> String {
    match value {
        Some(v) if v.is_finite() => format!("{v:.4}"),
        _ => "null".to_owned(),
    }
}

fn quote(value: &str) -> String {
    let mut out = String::with_capacity(value.len() + 2);
    out.push('"');
    for ch in value.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            ch if ch <= '\u{1f}' => out.push_str(&format!("\\u{:04x}", ch as u32)),
            ch => out.push(ch),
        }
    }
    out.push('"');
    out
}
