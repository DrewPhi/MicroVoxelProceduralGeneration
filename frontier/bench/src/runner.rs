//! Two-pass benchmark runner (readback-free timing + checkpoint verification).

use crate::grader::{grade_case, CaseObservations, CaseReport, CheckpointObservation, SuiteReport};
use crate::oracle::render_oracle;
use crate::review::{export_case_visuals, write_review_html, CaseVisuals};
use crate::suite::BenchmarkCase;
use crate::target::{BenchError, FrameRequest, VoxelBenchTarget};
use std::collections::{BTreeMap, HashSet};
use std::path::PathBuf;
use std::time::Instant;

#[derive(Clone, Debug, Default)]
pub struct RunOptions {
    pub suite_name: String,
    /// When `false`, skips CPU DDA oracle raycasting (timing-only sanity mode).
    pub verify_oracle: bool,
    /// When set, exports PNG captures/diffs and an interactive `review.html` here.
    pub review_dir: Option<PathBuf>,
}

impl RunOptions {
    pub fn verified(suite_name: impl Into<String>) -> Self {
        Self {
            suite_name: suite_name.into(),
            verify_oracle: true,
            review_dir: None,
        }
    }
}

/// Run a full benchmark suite against `target`.
pub fn run_suite(
    target: &mut dyn VoxelBenchTarget,
    cases: &[BenchmarkCase],
    opts: &RunOptions,
) -> Result<SuiteReport, BenchError> {
    let adapter = target.adapter_info();
    let mut reports = Vec::with_capacity(cases.len());
    let mut visuals: Vec<CaseVisuals> = Vec::new();
    for case in cases {
        let (report, vis) = run_case_with_visuals(target, case, opts)?;
        reports.push(report);
        if let Some(v) = vis {
            visuals.push(v);
        }
    }
    let all_cases_passed = reports.iter().all(|r| r.all_gates_passed);
    let suite_report = SuiteReport {
        suite_name: opts.suite_name.clone(),
        adapter,
        all_cases_passed,
        cases: reports,
    };
    if let Some(dir) = &opts.review_dir {
        write_review_html(dir, &suite_report, &visuals)?;
    }
    Ok(suite_report)
}

/// Execute one benchmark case using two isolated passes:
/// 1. Timing pass (`capture: false`) with external `Instant` wall-clock timing.
/// 2. Verification pass (`capture: true` at checkpoints) compared against the
///    independent CPU DDA oracle.
pub fn run_case(
    target: &mut dyn VoxelBenchTarget,
    case: &BenchmarkCase,
    opts: &RunOptions,
) -> Result<CaseReport, BenchError> {
    Ok(run_case_with_visuals(target, case, opts)?.0)
}

fn run_case_with_visuals(
    target: &mut dyn VoxelBenchTarget,
    case: &BenchmarkCase,
    opts: &RunOptions,
) -> Result<(CaseReport, Option<CaseVisuals>), BenchError> {
    let adapter = target.adapter_info();

    // --- Pass 1: Cold load + warmup + readback-free timing pass ---
    let load_start = Instant::now();
    let load_stats = target.load_world(&case.world)?;
    let cold_ready_ms = load_start.elapsed().as_secs_f64() * 1000.0;

    let mut epoch = 0u64;
    let mut max_rss = load_stats.rss_bytes;
    let mut max_vram = load_stats.vram_bytes;

    for w in 0..case.warmup_frames {
        epoch += 1;
        let out = target.render_frame(&FrameRequest {
            epoch,
            pose: case.pose_at_frame(0),
            width: case.width,
            height: case.height,
            capture: false,
        })?;
        max_rss = merge_max(max_rss, out.rss_bytes);
        max_vram = merge_max(max_vram, out.vram_bytes);
        let _ = w;
    }

    let mut timing_ms = Vec::with_capacity(case.timing_frames);
    let mut self_gpu_ms = Vec::new();
    let mut coverage_ready_flags = Vec::with_capacity(case.timing_frames);
    let mut edit_lag: Vec<(String, Option<u64>)> = Vec::with_capacity(case.edits.len());
    let mut pending_edits: Vec<(usize, usize, u64)> = Vec::new(); // (lag_idx, inject_frame, rev)

    for frame_idx in 0..case.timing_frames {
        for ev in case.edits.iter().filter(|e| e.frame_index == frame_idx) {
            target.apply_edit(ev.revision, &ev.ops)?;
            let idx = edit_lag.len();
            edit_lag.push((ev.label.clone(), None));
            pending_edits.push((idx, frame_idx, ev.revision));
        }

        epoch += 1;
        let start = Instant::now();
        let out = target.render_frame(&FrameRequest {
            epoch,
            pose: case.pose_at_frame(frame_idx),
            width: case.width,
            height: case.height,
            capture: false,
        })?;
        let elapsed_ms = start.elapsed().as_secs_f64() * 1000.0;

        timing_ms.push(elapsed_ms);
        if let Some(g) = out.gpu_ms {
            self_gpu_ms.push(g);
        }
        coverage_ready_flags.push(out.coverage_ready);
        max_rss = merge_max(max_rss, out.rss_bytes);
        max_vram = merge_max(max_vram, out.vram_bytes);

        for &(idx, inject_frame, rev) in &pending_edits {
            if edit_lag[idx].1.is_none() && out.revision_rendered >= rev {
                edit_lag[idx].1 = Some((frame_idx - inject_frame) as u64);
            }
        }
    }

    // --- Pass 2: Clean reload + checkpoint capture + oracle comparison ---
    let mut checkpoints = Vec::new();
    let mut stale_pose_detected = false;
    let mut blink_fraction = None;

    if opts.verify_oracle && !case.checkpoint_frames.is_empty() {
        target.load_world(&case.world)?;
        let cp_set: HashSet<usize> = case.checkpoint_frames.iter().copied().collect();

        // Optional stationary triple for Gate 5 blink detection (frames 0,1,2).
        let check_blink = case.route_speed_mps == 0.0
            && case.edits.iter().all(|e| e.frame_index > 2)
            && case.timing_frames >= 3;
        let mut triple_depths: Vec<Vec<f32>> = Vec::new();

        // Cache oracle frames by revision when pose is identical.
        let mut prev_moving_depth: Option<(usize, Vec<f32>)> = None;
        let mut oracle_cache: BTreeMap<u64, crate::oracle::OracleFrame> = BTreeMap::new();

        for frame_idx in 0..case.timing_frames {
            for ev in case.edits.iter().filter(|e| e.frame_index == frame_idx) {
                target.apply_edit(ev.revision, &ev.ops)?;
            }
            let want_capture = cp_set.contains(&frame_idx) || (check_blink && frame_idx < 3);
            epoch += 1;
            let pose = case.pose_at_frame(frame_idx);
            let out = target.render_frame(&FrameRequest {
                epoch,
                pose,
                width: case.width,
                height: case.height,
                capture: want_capture,
            })?;

            if out.epoch != epoch {
                stale_pose_detected = true;
            }

            if want_capture {
                if let Some(captured) = out.captured {
                    if check_blink && frame_idx < 3 {
                        triple_depths.push(captured.depth_ndc.clone());
                    }
                    if cp_set.contains(&frame_idx) {
                        // Detect frozen frame when camera actually moved.
                        if case.route_speed_mps > 0.0 {
                            if let Some((_, ref prev)) = prev_moving_depth {
                                if prev.len() == captured.depth_ndc.len()
                                    && prev.iter().zip(&captured.depth_ndc).all(|(a, b)| a == b)
                                {
                                    stale_pose_detected = true;
                                }
                            }
                            prev_moving_depth = Some((frame_idx, captured.depth_ndc.clone()));
                        }

                        let exp_rev = case.expected_revision_at_frame(frame_idx);
                        let reuse_key = if case.route_speed_mps == 0.0 {
                            Some(exp_rev)
                        } else {
                            None
                        };
                        let oracle = if let Some(key) = reuse_key {
                            if let Some(cached) = oracle_cache.get(&key) {
                                cached.clone()
                            } else {
                                let world = case
                                    .build_world_at_revision(exp_rev)
                                    .map_err(BenchError::new)?;
                                let rendered = render_oracle(
                                    &world,
                                    case.oracle_min_cell,
                                    case.oracle_size_cells,
                                    &pose,
                                    case.width,
                                    case.height,
                                );
                                oracle_cache.insert(key, rendered.clone());
                                rendered
                            }
                        } else {
                            let world = case
                                .build_world_at_revision(exp_rev)
                                .map_err(BenchError::new)?;
                            render_oracle(
                                &world,
                                case.oracle_min_cell,
                                case.oracle_size_cells,
                                &pose,
                                case.width,
                                case.height,
                            )
                        };

                        checkpoints.push(CheckpointObservation {
                            frame_index: frame_idx,
                            epoch,
                            expected_revision: exp_rev,
                            rendered_revision: out.revision_rendered,
                            pose,
                            captured,
                            oracle,
                        });
                    }
                }
            }
        }

        if triple_depths.len() == 3 {
            let n = triple_depths[0].len();
            let mut blinks = 0u64;
            for i in 0..n {
                let h0 = triple_depths[0][i].is_finite() && (0.0..1.0).contains(&triple_depths[0][i]);
                let h1 = triple_depths[1][i].is_finite() && (0.0..1.0).contains(&triple_depths[1][i]);
                let h2 = triple_depths[2][i].is_finite() && (0.0..1.0).contains(&triple_depths[2][i]);
                if h0 == h2 && h1 != h0 {
                    blinks += 1;
                }
            }
            blink_fraction = if n > 0 {
                Some(blinks as f64 / n as f64)
            } else {
                None
            };
        }
    }

    let obs = CaseObservations {
        adapter,
        cold_ready_ms,
        timing_ms,
        self_reported_gpu_ms: self_gpu_ms,
        coverage_ready_flags,
        max_rss_bytes: max_rss,
        max_vram_bytes: max_vram,
        edit_lag_frames: edit_lag,
        stale_pose_detected,
        blink_fraction,
        checkpoints,
    };
    let report = grade_case(case, &obs);
    let vis = match &opts.review_dir {
        Some(dir) if opts.verify_oracle => Some(export_case_visuals(dir, case, &obs, &report)?),
        _ => None,
    };
    Ok((report, vis))
}

fn merge_max(a: Option<u64>, b: Option<u64>) -> Option<u64> {
    match (a, b) {
        (Some(x), Some(y)) => Some(x.max(y)),
        (Some(x), None) | (None, Some(x)) => Some(x),
        (None, None) => None,
    }
}
