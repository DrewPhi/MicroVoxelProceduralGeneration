//! Headless CLI runner for benchmarking Frontier against `voxel-bench`.
//!
//! Usage:
//!   cargo run --release --bin voxel-bench -- --suite smoke|dev|holdout [--holdout-seed N] [--output DIR] [--no-oracle]

use frontier_renderer::bench_adapter::FrontierBenchTarget;
use std::path::PathBuf;
use voxel_bench::suite::{build_suite, SuiteTier};
use voxel_bench::{run_suite, RunOptions};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut suite_tier = SuiteTier::Smoke;
    let mut suite_name = "smoke".to_owned();
    let mut holdout_seed = 0x5EED_CAFE_u64;
    let mut output_dir: Option<PathBuf> = None;
    let mut verify_oracle = true;
    let mut review_mode = false;
    let mut open_browser = false;

    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--suite" => {
                let val = args.next().ok_or("--suite requires smoke|dev|holdout")?;
                suite_tier = match val.as_str() {
                    "smoke" => SuiteTier::Smoke,
                    "dev" => SuiteTier::Dev,
                    "holdout" => SuiteTier::Holdout,
                    other => return Err(format!("unknown suite '{other}'").into()),
                };
                suite_name = val;
            }
            "--holdout-seed" => {
                let val = args.next().ok_or("--holdout-seed requires an integer")?;
                holdout_seed = if let Some(hex) = val.strip_prefix("0x") {
                    u64::from_str_radix(hex, 16)?
                } else {
                    val.parse()?
                };
            }
            "--output" => {
                output_dir = Some(PathBuf::from(
                    args.next().ok_or("--output requires a directory path")?,
                ));
            }
            "--no-oracle" => {
                verify_oracle = false;
            }
            "--review" => {
                review_mode = true;
            }
            "--open" => {
                review_mode = true;
                open_browser = true;
            }
            "-h" | "--help" => {
                println!(
                    "Usage: voxel-bench [--suite smoke|dev|holdout] [--holdout-seed N] [--output DIR] [--review] [--open] [--no-oracle]"
                );
                return Ok(());
            }
            other => return Err(format!("unknown argument '{other}'").into()),
        }
    }

    let resolved_output = output_dir
        .clone()
        .or_else(|| review_mode.then(|| PathBuf::from(format!("output/bench-{suite_name}"))));

    let mut target = FrontierBenchTarget::new()?;
    let cases = build_suite(suite_tier, holdout_seed);
    let opts = RunOptions {
        suite_name: suite_name.clone(),
        verify_oracle,
        review_dir: if review_mode {
            resolved_output.clone()
        } else {
            None
        },
    };
    let report = run_suite(&mut target, &cases, &opts)?;

    println!(
        "=== voxel-bench ({}) | adapter: {} ({}) ===",
        report.suite_name, report.adapter.adapter_name, report.adapter.backend
    );
    if report.adapter.is_software_fallback() {
        println!("WARNING: software rasterizer detected (NON_HARDWARE_COMPARABLE)");
    }
    for case in &report.cases {
        let p95 = case
            .metrics
            .p95_frame_ms
            .map_or_else(|| "n/a".to_owned(), |v| format!("{v:.2} ms"));
        let vps = case
            .metrics
            .verified_visible_surface_voxels_per_sec
            .map_or_else(|| "unranked (failed)".to_owned(), |v| format!("{v:.0} vox/s"));
        println!(
            "\n[{}] {} | Metric A p95={} | Metric B={} | oracle_vox={} | cold_ready={:.1} ms",
            if case.all_gates_passed { "PASS" } else { "FAIL" },
            case.case_id,
            p95,
            vps,
            case.metrics.oracle_visible_surface_voxels,
            case.cold_ready_ms
        );
        for g in &case.gates {
            println!("  - {:<24} {:<7} {}", g.name, g.status.as_str(), g.detail);
        }
    }

    let json = report.to_json();
    if let Some(dir) = resolved_output {
        std::fs::create_dir_all(&dir)?;
        let path = dir.join("score.json");
        std::fs::write(&path, json + "\n")?;
        println!("\nWrote {}", path.display());
        if review_mode {
            let review_path = dir.join("review.html");
            println!("Interactive review: {}", review_path.display());
            if open_browser {
                #[cfg(target_os = "macos")]
                let _ = std::process::Command::new("open").arg(&review_path).spawn();
                #[cfg(target_os = "linux")]
                let _ = std::process::Command::new("xdg-open")
                    .arg(&review_path)
                    .spawn();
            }
        }
    }

    if !report.all_cases_passed {
        std::process::exit(1);
    }
    Ok(())
}
