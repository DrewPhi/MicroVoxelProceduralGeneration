//! Interactive visual reviewer artifact generator (`review.html` + PNGs).
//!
//! Writes self-contained PNGs (oracle, candidate, geometry diff, edit delta)
//! and a single offline-capable HTML dashboard so a human reviewer can visually
//! verify every correctness gate, draggable oracle/candidate split comparison,
//! edit deltas, and frame-time pacing.

use crate::grader::{CaseObservations, CaseReport, CheckpointObservation, SuiteReport};
use crate::suite::BenchmarkCase;
use crate::target::BenchError;
use std::fs::{self, File};
use std::io::BufWriter;
use std::path::Path;

/// Visual image metadata recorded for one captured checkpoint.
#[derive(Clone, Debug)]
pub struct CheckpointVisuals {
    pub frame_index: usize,
    pub expected_revision: u64,
    pub rendered_revision: u64,
    pub oracle_visible_voxels: u64,
    pub false_pixels: u64,
    pub missing_pixels: u64,
    pub bad_depth_pixels: u64,
    pub oracle_png: String,
    pub candidate_png: String,
    pub geom_diff_png: String,
    pub edit_diff_png: Option<String>,
    pub edit_agreed_pixels: u64,
    pub edit_oracle_pixels: u64,
}

/// Complete visual bundle recorded for one benchmark case.
#[derive(Clone, Debug)]
pub struct CaseVisuals {
    pub case_id: String,
    pub width: u32,
    pub height: u32,
    pub timing_ms: Vec<f64>,
    pub edit_frames: Vec<(usize, String)>,
    pub hitch_ceiling_ms: f64,
    pub checkpoints: Vec<CheckpointVisuals>,
}

fn linear_to_srgb_u8(v: f32) -> u8 {
    let x = if v.is_finite() { v.clamp(0.0, 1.0) } else { 0.0 };
    let s = if x <= 0.003_130_8 {
        12.92 * x
    } else {
        1.055 * x.powf(1.0 / 2.4) - 0.055
    };
    (s * 255.0 + 0.5).clamp(0.0, 255.0) as u8
}

fn write_rgb_png(path: &Path, width: u32, height: u32, rgb: &[u8]) -> Result<(), BenchError> {
    let file = File::create(path)
        .map_err(|e| BenchError::new(format!("create png {}: {e}", path.display())))?;
    let mut encoder = png::Encoder::new(BufWriter::new(file), width, height);
    encoder.set_color(png::ColorType::Rgb);
    encoder.set_depth(png::BitDepth::Eight);
    let mut writer = encoder
        .write_header()
        .map_err(|e| BenchError::new(format!("png header {}: {e}", path.display())))?;
    writer
        .write_image_data(rgb)
        .map_err(|e| BenchError::new(format!("png data {}: {e}", path.display())))?;
    Ok(())
}

fn linear_f32_to_rgb8(linear: &[f32]) -> Vec<u8> {
    let mut out = Vec::with_capacity(linear.len());
    for &v in linear {
        out.push(linear_to_srgb_u8(v));
    }
    out
}

fn candidate_hit(ndc: f32) -> bool {
    ndc.is_finite() && (0.0..1.0).contains(&ndc)
}

/// Export PNG captures and diffs for one case into `<output_dir>/<case_id>/`.
pub fn export_case_visuals(
    output_dir: &Path,
    case: &BenchmarkCase,
    obs: &CaseObservations,
    report: &CaseReport,
) -> Result<CaseVisuals, BenchError> {
    let case_dir = output_dir.join(&case.id);
    fs::create_dir_all(&case_dir)
        .map_err(|e| BenchError::new(format!("create dir {}: {e}", case_dir.display())))?;

    let tol = case.thresholds.depth_tolerance_m;
    let mut visuals = Vec::with_capacity(obs.checkpoints.len());

    let mut prev_cp: Option<&CheckpointObservation> = None;
    for (ci, cp) in obs.checkpoints.iter().enumerate() {
        let w = cp.captured.width;
        let h = cp.captured.height;
        let n = (w as usize) * (h as usize);

        let oracle_name = format!("cp{ci:02}_f{:04}_oracle.png", cp.frame_index);
        let cand_name = format!("cp{ci:02}_f{:04}_candidate.png", cp.frame_index);
        let geom_name = format!("cp{ci:02}_f{:04}_geom_diff.png", cp.frame_index);

        let oracle_rgb8 = linear_f32_to_rgb8(&cp.oracle.linear_rgb);
        let cand_rgb8 = linear_f32_to_rgb8(&cp.captured.linear_rgb);
        write_rgb_png(&case_dir.join(&oracle_name), w, h, &oracle_rgb8)?;
        write_rgb_png(&case_dir.join(&cand_name), w, h, &cand_rgb8)?;

        // Geometry diff overlay (matches tools/reference_compare.py legend):
        //   Magenta: false coverage | Cyan: missing coverage | Orange: depth > tol
        let mut geom_rgb = Vec::with_capacity(n * 3);
        let mut false_pixels = 0u64;
        let mut missing_pixels = 0u64;
        let mut bad_depth_pixels = 0u64;
        for py in 0..h {
            for px in 0..w {
                let i = (py * w + px) as usize;
                let o_hit = cp.oracle.hit[i];
                let c_hit = candidate_hit(cp.captured.depth_ndc[i]);
                if !o_hit && c_hit {
                    false_pixels += 1;
                    geom_rgb.extend_from_slice(&[255, 0, 255]);
                } else if o_hit && !c_hit {
                    missing_pixels += 1;
                    geom_rgb.extend_from_slice(&[0, 255, 255]);
                } else if o_hit && c_hit {
                    let c_dist = cp
                        .pose
                        .ndc_depth_to_ray_distance(cp.captured.depth_ndc[i], px, py, w, h);
                    if (c_dist - cp.oracle.distance_m[i]).abs() > tol {
                        bad_depth_pixels += 1;
                        geom_rgb.extend_from_slice(&[255, 80, 0]);
                    } else {
                        // Dimmed candidate luminance as background context.
                        let base = i * 3;
                        geom_rgb.push(cand_rgb8[base] / 4);
                        geom_rgb.push(cand_rgb8[base + 1] / 4);
                        geom_rgb.push(cand_rgb8[base + 2] / 4);
                    }
                } else {
                    geom_rgb.extend_from_slice(&[18, 22, 30]);
                }
            }
        }
        write_rgb_png(&case_dir.join(&geom_name), w, h, &geom_rgb)?;

        // Optional edit delta map when revision advanced from previous checkpoint.
        let mut edit_diff_png = None;
        let mut edit_agreed_pixels = 0u64;
        let mut edit_oracle_pixels = 0u64;
        if let Some(prev) = prev_cp {
            if cp.expected_revision > prev.expected_revision {
                let edit_name = format!("cp{ci:02}_f{:04}_edit_diff.png", cp.frame_index);
                let mut edit_rgb = Vec::with_capacity(n * 3);
                for i in 0..n {
                    let o_diff = prev.oracle.hit[i] != cp.oracle.hit[i]
                        || (prev.oracle.hit[i]
                            && (prev.oracle.distance_m[i] - cp.oracle.distance_m[i]).abs()
                                > tol * 2.0);
                    if o_diff {
                        edit_oracle_pixels += 1;
                        let ca = prev.captured.depth_ndc[i];
                        let cb = cp.captured.depth_ndc[i];
                        let c_diff = candidate_hit(ca) != candidate_hit(cb)
                            || (candidate_hit(ca) && (ca - cb).abs() > 1e-6);
                        if c_diff {
                            edit_agreed_pixels += 1;
                            edit_rgb.extend_from_slice(&[46, 213, 115]); // green = agreed
                        } else {
                            edit_rgb.extend_from_slice(&[255, 71, 87]); // red = missed edit
                        }
                    } else {
                        let base = i * 3;
                        edit_rgb.push(cand_rgb8[base] / 4);
                        edit_rgb.push(cand_rgb8[base + 1] / 4);
                        edit_rgb.push(cand_rgb8[base + 2] / 4);
                    }
                }
                write_rgb_png(&case_dir.join(&edit_name), w, h, &edit_rgb)?;
                edit_diff_png = Some(format!("{}/{edit_name}", case.id));
            }
        }
        prev_cp = Some(cp);

        visuals.push(CheckpointVisuals {
            frame_index: cp.frame_index,
            expected_revision: cp.expected_revision,
            rendered_revision: cp.rendered_revision,
            oracle_visible_voxels: cp.oracle.visible_surface_voxels,
            false_pixels,
            missing_pixels,
            bad_depth_pixels,
            oracle_png: format!("{}/{oracle_name}", case.id),
            candidate_png: format!("{}/{cand_name}", case.id),
            geom_diff_png: format!("{}/{geom_name}", case.id),
            edit_diff_png,
            edit_agreed_pixels,
            edit_oracle_pixels,
        });
    }

    let p50 = report.metrics.p50_frame_ms.unwrap_or(0.0);
    let hitch_ceiling_ms =
        (p50 * case.thresholds.max_hitch_ratio_vs_p50).max(case.thresholds.hard_hitch_ms);

    Ok(CaseVisuals {
        case_id: case.id.clone(),
        width: case.width,
        height: case.height,
        timing_ms: obs.timing_ms.clone(),
        edit_frames: case
            .edits
            .iter()
            .map(|e| (e.frame_index, e.label.clone()))
            .collect(),
        hitch_ceiling_ms,
        checkpoints: visuals,
    })
}

/// Write a self-contained interactive `review.html` dashboard.
pub fn write_review_html(
    output_dir: &Path,
    report: &SuiteReport,
    visuals: &[CaseVisuals],
) -> Result<std::path::PathBuf, BenchError> {
    let report_json = report.to_json();
    let visuals_json = visuals_to_json(visuals);
    let html = HTML_TEMPLATE
        .replace("__REPORT_JSON__", &report_json)
        .replace("__VISUALS_JSON__", &visuals_json);
    let path = output_dir.join("review.html");
    fs::write(&path, html)
        .map_err(|e| BenchError::new(format!("write review.html: {e}")))?;
    Ok(path)
}

fn quote(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

fn visuals_to_json(visuals: &[CaseVisuals]) -> String {
    let cases: Vec<String> = visuals
        .iter()
        .map(|cv| {
            let timings: Vec<String> = cv.timing_ms.iter().map(|v| format!("{v:.3}")).collect();
            let edits: Vec<String> = cv
                .edit_frames
                .iter()
                .map(|(f, lbl)| format!("{{\"frame\":{f},\"label\":{}}}", quote(lbl)))
                .collect();
            let cps: Vec<String> = cv
                .checkpoints
                .iter()
                .map(|cp| {
                    let edit_png = cp
                        .edit_diff_png
                        .as_deref()
                        .map_or_else(|| "null".to_owned(), quote);
                    format!(
                        concat!(
                            "{{\"frame\":{},\"exp_rev\":{},\"ren_rev\":{},\"oracle_vox\":{},",
                            "\"false_px\":{},\"missing_px\":{},\"bad_depth_px\":{},",
                            "\"oracle_png\":{},\"candidate_png\":{},\"geom_diff_png\":{},",
                            "\"edit_diff_png\":{},\"edit_agreed_px\":{},\"edit_oracle_px\":{}}}"
                        ),
                        cp.frame_index,
                        cp.expected_revision,
                        cp.rendered_revision,
                        cp.oracle_visible_voxels,
                        cp.false_pixels,
                        cp.missing_pixels,
                        cp.bad_depth_pixels,
                        quote(&cp.oracle_png),
                        quote(&cp.candidate_png),
                        quote(&cp.geom_diff_png),
                        edit_png,
                        cp.edit_agreed_pixels,
                        cp.edit_oracle_pixels
                    )
                })
                .collect();
            format!(
                concat!(
                    "{{\"case_id\":{},\"width\":{},\"height\":{},\"hitch_ceiling_ms\":{:.3},",
                    "\"timing_ms\":[{}],\"edits\":[{}],\"checkpoints\":[{}]}}"
                ),
                quote(&cv.case_id),
                cv.width,
                cv.height,
                cv.hitch_ceiling_ms,
                timings.join(","),
                edits.join(","),
                cps.join(",")
            )
        })
        .collect();
    format!("[{}]", cases.join(","))
}

const HTML_TEMPLATE: &str = r##"<!DOCTYPE html>
<html lang="en">
<head>
<meta charset="utf-8" />
<meta name="viewport" content="width=device-width, initial-scale=1" />
<title>voxel-bench Interactive Review</title>
<style>
  :root {
    --bg: #0e1116; --panel: #161b22; --border: #2a313c;
    --text: #e6edf3; --muted: #8b949e; --accent: #58a6ff;
    --pass: #2ea043; --fail: #f85149; --skip: #6e7681; --warn: #d29922;
  }
  * { box-sizing: border-box; }
  body { margin: 0; font-family: -apple-system, BlinkMacSystemFont, "Segoe UI", Roboto, sans-serif;
         background: var(--bg); color: var(--text); line-height: 1.4; }
  header { display: flex; flex-wrap: wrap; align-items: center; justify-content: space-between;
           gap: 12px; padding: 14px 20px; border-bottom: 1px solid var(--border); background: var(--panel); }
  .title { display: flex; align-items: center; gap: 10px; font-weight: 700; font-size: 16px; }
  .badge { padding: 3px 9px; border-radius: 999px; font-size: 11px; font-weight: 700; letter-spacing: .04em; text-transform: uppercase; }
  .badge.pass { background: rgba(46,160,67,.18); color: #3fb950; border: 1px solid rgba(46,160,67,.45); }
  .badge.fail { background: rgba(248,81,73,.18); color: #ff7b72; border: 1px solid rgba(248,81,73,.45); }
  .badge.skipped { background: rgba(110,118,129,.2); color: #8b949e; border: 1px solid rgba(110,118,129,.4); }
  .badge.warn { background: rgba(210,153,34,.2); color: #e3b341; border: 1px solid rgba(210,153,34,.45); }
  .meta { color: var(--muted); font-size: 12px; }
  main { max-width: 1280px; margin: 0 auto; padding: 16px 20px 36px; display: flex; flex-direction: column; gap: 16px; }
  .tabs { display: flex; flex-wrap: wrap; gap: 8px; }
  .tab { cursor: pointer; background: var(--panel); color: var(--text); border: 1px solid var(--border);
         border-radius: 8px; padding: 8px 14px; font-size: 13px; display: flex; align-items: center; gap: 8px; }
  .tab.active { border-color: var(--accent); background: #1c2430; }
  .kpis { display: grid; grid-template-columns: repeat(auto-fit, minmax(175px, 1fr)); gap: 10px; }
  .kpi { background: var(--panel); border: 1px solid var(--border); border-radius: 8px; padding: 12px 14px; }
  .kpi .label { font-size: 11px; color: var(--muted); text-transform: uppercase; letter-spacing: .04em; }
  .kpi .val { font-size: 20px; font-weight: 700; margin-top: 2px; font-variant-numeric: tabular-nums; }
  .grid { display: grid; grid-template-columns: 1.5fr 1fr; gap: 16px; }
  @media (max-width: 960px) { .grid { grid-template-columns: 1fr; } }
  .panel { background: var(--panel); border: 1px solid var(--border); border-radius: 8px; padding: 14px; }
  .panel h2 { margin: 0 0 10px; font-size: 14px; font-weight: 600; display: flex; align-items: center; justify-content: space-between; }
  .toolbar { display: flex; flex-wrap: wrap; align-items: center; gap: 6px; margin-bottom: 10px; }
  .btn { cursor: pointer; background: #0e1116; color: var(--text); border: 1px solid var(--border);
         border-radius: 6px; padding: 5px 10px; font-size: 12px; }
  .btn.active { border-color: var(--accent); color: var(--accent); background: rgba(88,166,255,.1); }
  .btn:disabled { opacity: .35; cursor: not-allowed; }
  .viewer-wrap { position: relative; width: 100%; aspect-ratio: 16 / 9; overflow: hidden;
                 border-radius: 6px; border: 1px solid var(--border); background: #05070a; user-select: none; }
  .viewer-wrap.zoom { overflow: auto; }
  .stage { position: relative; width: 100%; height: 100%; }
  .viewer-wrap.zoom .stage { width: 200%; height: 200%; }
  .stage img { position: absolute; inset: 0; width: 100%; height: 100%; object-fit: contain; image-rendering: pixelated; }
  .split-overlay { position: absolute; inset: 0; overflow: hidden; }
  .split-line { position: absolute; top: 0; bottom: 0; width: 2px; background: var(--accent); pointer-events: none; box-shadow: 0 0 8px rgba(88,166,255,.7); }
  .split-label { position: absolute; top: 8px; padding: 2px 7px; font-size: 11px; font-weight: 600;
                 background: rgba(14,17,22,.82); border: 1px solid var(--border); border-radius: 4px; pointer-events: none; }
  .split-label.left { left: 8px; } .split-label.right { right: 8px; }
  .slider-row { display: flex; align-items: center; gap: 10px; margin-top: 8px; font-size: 12px; color: var(--muted); }
  .slider-row input[type=range] { flex: 1; accent-color: var(--accent); }
  .legend { display: flex; flex-wrap: wrap; gap: 12px; font-size: 11px; color: var(--muted); margin-top: 8px; }
  .dot { display: inline-block; width: 9px; height: 9px; border-radius: 2px; margin-right: 4px; vertical-align: middle; }
  .gates { display: flex; flex-direction: column; gap: 8px; }
  .gate { border: 1px solid var(--border); border-radius: 6px; padding: 8px 10px; background: #0e1116; }
  .gate-head { display: flex; align-items: center; justify-content: space-between; font-size: 12px; font-weight: 600; }
  .gate-detail { font-size: 11px; color: var(--muted); margin-top: 3px; font-family: ui-monospace, SFMono-Regular, monospace; }
  svg.chart { width: 100%; height: 190px; display: block; background: #0e1116; border: 1px solid var(--border); border-radius: 6px; }
</style>
</head>
<body>
<header>
  <div class="title">
    <span>voxel-bench Reviewer</span>
    <span id="overall-badge" class="badge"></span>
    <span id="sw-badge" class="badge warn" style="display:none">Software Rasterizer</span>
  </div>
  <div id="adapter-meta" class="meta"></div>
</header>
<main>
  <div id="case-tabs" class="tabs"></div>
  <div id="kpis" class="kpis"></div>
  <div class="grid">
    <div class="panel">
      <h2>
        <span>Visual Verification</span>
        <span id="cp-meta" class="meta"></span>
      </h2>
      <div class="toolbar" id="mode-bar"></div>
      <div class="toolbar" id="cp-bar"></div>
      <div class="viewer-wrap" id="viewer-wrap">
        <div class="stage" id="stage">
          <img id="img-base" alt="base" />
          <div class="split-overlay" id="split-overlay">
            <img id="img-top" alt="overlay" />
          </div>
          <div class="split-line" id="split-line"></div>
          <div class="split-label left" id="lbl-left">Oracle (CPU DDA)</div>
          <div class="split-label right" id="lbl-right">Candidate GPU</div>
        </div>
      </div>
      <div class="slider-row" id="split-row">
        <span>Oracle</span>
        <input type="range" id="split-slider" min="0" max="100" value="50" />
        <span>Candidate</span>
      </div>
      <div class="legend">
        <span><span class="dot" style="background:#ff00ff"></span>False coverage (filled cave/bridge)</span>
        <span><span class="dot" style="background:#00ffff"></span>Missing coverage (hole/fog cutoff)</span>
        <span><span class="dot" style="background:#ff5000"></span>Depth &gt; tolerance</span>
        <span><span class="dot" style="background:#2ed573"></span>Edit agreed</span>
        <span><span class="dot" style="background:#ff4757"></span>Edit missed</span>
      </div>
    </div>
    <div class="panel">
      <h2><span>7 Correctness Gates</span></h2>
      <div id="gates" class="gates"></div>
    </div>
  </div>
  <div class="panel">
    <h2>
      <span>External Wall-Clock Frame Times (Readback-Free Timing Pass)</span>
      <span id="chart-meta" class="meta"></span>
    </h2>
    <svg id="timing-chart" class="chart" viewBox="0 0 900 190"></svg>
  </div>
</main>
<script>
const REPORT = __REPORT_JSON__;
const VISUALS = __VISUALS_JSON__;
let activeCase = 0, activeCp = 0, viewMode = 'split', zoom = false;

const el = id => document.getElementById(id);
function fmtMs(v) { return v == null ? 'n/a' : v.toFixed(2) + ' ms'; }
function fmtNum(v) { return v == null ? 'unranked' : Math.round(v).toLocaleString(); }

function init() {
  const ob = el('overall-badge');
  ob.textContent = REPORT.all_cases_passed ? 'Suite Pass' : 'Suite Fail';
  ob.className = 'badge ' + (REPORT.all_cases_passed ? 'pass' : 'fail');
  if (REPORT.adapter.software_fallback) el('sw-badge').style.display = 'inline-block';
  el('adapter-meta').textContent =
    `suite=${REPORT.suite} · ${REPORT.adapter.renderer} · ${REPORT.adapter.name} (${REPORT.adapter.backend}) · MSAA=${REPORT.adapter.msaa} · fog=${REPORT.adapter.atmosphere ? 'on' : 'off'}`;

  el('split-slider').addEventListener('input', applySplit);
  renderTabs();
  renderCase();
}

function renderTabs() {
  const host = el('case-tabs');
  host.innerHTML = '';
  REPORT.cases.forEach((c, i) => {
    const b = document.createElement('button');
    b.className = 'tab' + (i === activeCase ? ' active' : '');
    b.innerHTML = `<span>${c.case_id}</span><span class="badge ${c.all_gates_passed ? 'pass' : 'fail'}">${c.all_gates_passed ? 'pass' : 'fail'}</span>`;
    b.onclick = () => { activeCase = i; activeCp = 0; renderTabs(); renderCase(); };
    host.appendChild(b);
  });
}

function renderCase() {
  const c = REPORT.cases[activeCase];
  const v = VISUALS[activeCase];
  const m = c.metrics;
  el('kpis').innerHTML = `
    <div class="kpi"><div class="label">Metric A · p95 Frame</div><div class="val">${fmtMs(m.p95_frame_ms)}</div></div>
    <div class="kpi"><div class="label">Metric B · Verified Vox/s</div><div class="val">${fmtNum(m.verified_visible_surface_voxels_per_sec)}</div></div>
    <div class="kpi"><div class="label">Oracle Visible Voxels</div><div class="val">${m.oracle_visible_surface_voxels.toLocaleString()}</div></div>
    <div class="kpi"><div class="label">p50 / p99 / Max</div><div class="val" style="font-size:15px">${fmtMs(m.p50_frame_ms)} / ${fmtMs(m.p99_frame_ms)} / ${fmtMs(m.max_frame_ms)}</div></div>
    <div class="kpi"><div class="label">Cold Ready</div><div class="val">${fmtMs(c.cold_ready_ms)}</div></div>
  `;

  el('gates').innerHTML = c.gates.map(g => `
    <div class="gate">
      <div class="gate-head"><span>${g.name}</span><span class="badge ${g.status}">${g.status}</span></div>
      <div class="gate-detail">${g.detail}</div>
    </div>
  `).join('');

  renderModeBar(v);
  renderCpBar(v);
  renderViewer(v);
  renderChart(v);
}

function renderModeBar(v) {
  const cp = v.checkpoints[activeCp];
  const hasEdit = cp && cp.edit_diff_png != null;
  if (viewMode === 'edit' && !hasEdit) viewMode = 'split';
  const modes = [
    ['split', 'Split Slider'],
    ['candidate', 'Candidate'],
    ['oracle', 'Oracle (DDA)'],
    ['geom', 'Geometry Diff'],
    ['edit', 'Edit Delta'],
  ];
  const bar = el('mode-bar');
  bar.innerHTML = '';
  for (const [key, label] of modes) {
    const b = document.createElement('button');
    b.className = 'btn' + (viewMode === key ? ' active' : '');
    b.textContent = label;
    if (key === 'edit' && !hasEdit) b.disabled = true;
    b.onclick = () => { viewMode = key; renderModeBar(v); renderViewer(v); };
    bar.appendChild(b);
  }
  const zb = document.createElement('button');
  zb.className = 'btn' + (zoom ? ' active' : '');
  zb.textContent = zoom ? 'Zoom: 2x' : 'Zoom: 1x';
  zb.onclick = () => { zoom = !zoom; el('viewer-wrap').classList.toggle('zoom', zoom); renderModeBar(v); };
  bar.appendChild(zb);
}

function renderCpBar(v) {
  const bar = el('cp-bar');
  bar.innerHTML = '<span class="meta">Checkpoints:</span>';
  v.checkpoints.forEach((cp, i) => {
    const b = document.createElement('button');
    b.className = 'btn' + (i === activeCp ? ' active' : '');
    b.textContent = `f${cp.frame} (rev ${cp.ren_rev}/${cp.exp_rev})`;
    b.onclick = () => { activeCp = i; renderModeBar(v); renderCpBar(v); renderViewer(v); };
    bar.appendChild(b);
  });
}

function renderViewer(v) {
  const cp = v.checkpoints[activeCp];
  if (!cp) return;
  let info = `frame ${cp.frame} · ${v.width}×${v.height} · false=${cp.false_px} · missing=${cp.missing_px} · bad_depth=${cp.bad_depth_px}`;
  if (cp.edit_diff_png) info += ` · edit_agreed=${cp.edit_agreed_px}/${cp.edit_oracle_px}`;
  el('cp-meta').textContent = info;

  const base = el('img-base'), top = el('img-top'), ov = el('split-overlay'), line = el('split-line');
  const ll = el('lbl-left'), lr = el('lbl-right'), sr = el('split-row');
  if (viewMode === 'split') {
    base.src = cp.candidate_png;
    top.src = cp.oracle_png;
    ov.style.display = 'block'; line.style.display = 'block';
    ll.style.display = 'block'; lr.style.display = 'block'; sr.style.display = 'flex';
    ll.textContent = 'Oracle (CPU DDA)'; lr.textContent = 'Candidate GPU';
    applySplit();
  } else {
    ov.style.display = 'none'; line.style.display = 'none'; sr.style.display = 'none';
    lr.style.display = 'none'; ll.style.display = 'block';
    if (viewMode === 'candidate') { base.src = cp.candidate_png; ll.textContent = 'Candidate GPU'; }
    else if (viewMode === 'oracle') { base.src = cp.oracle_png; ll.textContent = 'Oracle (CPU DDA)'; }
    else if (viewMode === 'geom') { base.src = cp.geom_diff_png; ll.textContent = 'Geometry Diff'; }
    else if (viewMode === 'edit') { base.src = cp.edit_diff_png; ll.textContent = 'Edit Delta'; }
  }
}

function applySplit() {
  const pct = Number(el('split-slider').value);
  el('split-overlay').style.clipPath = `inset(0 ${100 - pct}% 0 0)`;
  el('split-line').style.left = pct + '%';
}

function renderChart(v) {
  const svg = el('timing-chart');
  const data = v.timing_ms || [];
  if (!data.length) { svg.innerHTML = ''; return; }
  const W = 900, H = 190, padL = 48, padR = 16, padT = 18, padB = 28;
  const maxVal = Math.max(20, ...data, 16.67) * 1.1;
  const plotW = W - padL - padR, plotH = H - padT - padB;
  const barW = Math.max(3, plotW / data.length - 2);
  const y = ms => padT + plotH - (ms / maxVal) * plotH;
  const c = REPORT.cases[activeCase];
  const p95 = c.metrics.p95_frame_ms || 0;
  let out = '';

  // 60 FPS line
  const y60 = y(16.67);
  out += `<line x1="${padL}" y1="${y60}" x2="${W - padR}" y2="${y60}" stroke="#2ea043" stroke-dasharray="4 4" stroke-width="1"/>`;
  out += `<text x="${W - padR}" y="${y60 - 4}" fill="#3fb950" font-size="10" text-anchor="end">16.67ms (60 FPS)</text>`;

  // p95 line
  const yp95 = y(p95);
  out += `<line x1="${padL}" y1="${yp95}" x2="${W - padR}" y2="${yp95}" stroke="#58a6ff" stroke-dasharray="3 3" stroke-width="1"/>`;
  out += `<text x="${padL + 4}" y="${Math.max(12, yp95 - 4)}" fill="#58a6ff" font-size="10">p95 ${p95.toFixed(2)}ms</text>`;

  // bars
  data.forEach((ms, i) => {
    const x = padL + (i / data.length) * plotW + 1;
    const h = Math.max(1, plotH - (y(ms) - padT));
    const color = ms > 16.67 ? '#f85149' : '#58a6ff';
    out += `<rect x="${x.toFixed(1)}" y="${y(ms).toFixed(1)}" width="${barW.toFixed(1)}" height="${h.toFixed(1)}" fill="${color}" rx="1.5"><title>Frame ${i}: ${ms.toFixed(2)} ms</title></rect>`;
  });

  // edit markers
  v.edits.forEach(ed => {
    const x = padL + (ed.frame / data.length) * plotW;
    out += `<line x1="${x.toFixed(1)}" y1="${padT}" x2="${x.toFixed(1)}" y2="${H - padB}" stroke="#d29922" stroke-width="1.5"/>`;
    out += `<text x="${(x + 3).toFixed(1)}" y="${padT + 10}" fill="#e3b341" font-size="10">edit: ${ed.label}</text>`;
  });

  // axes labels
  out += `<text x="${padL - 6}" y="${padT + 4}" fill="#8b949e" font-size="10" text-anchor="end">${maxVal.toFixed(0)}ms</text>`;
  out += `<text x="${padL - 6}" y="${H - padB}" fill="#8b949e" font-size="10" text-anchor="end">0</text>`;
  out += `<text x="${padL}" y="${H - 8}" fill="#8b949e" font-size="10">Frame 0</text>`;
  out += `<text x="${W - padR}" y="${H - 8}" fill="#8b949e" font-size="10" text-anchor="end">Frame ${data.length - 1}</text>`;
  svg.innerHTML = out;
  el('chart-meta').textContent = `${data.length} frames · hover bars for exact ms`;
}

init();
</script>
</body>
</html>
"##;
