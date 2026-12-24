---
name: voxel-bench-hillclimb
description: >-
  Hillclimb and optimize the Frontier voxel engine against the headless
  `voxel-bench` suite, enforcing all 7 correctness gates, preventing reward
  hacking, and verifying final integrity with fresh holdout seeds and visual
  review artifacts.
---

# Voxel-Bench Hillclimbing & Verification

Use this skill whenever asked to optimize, speed up, or hillclimb the Frontier
voxel renderer against `voxel-bench`.

## 1. Non-Negotiable Rules (Anti-Cheat)

1. **Never modify protected benchmark files:** `bench/`, `reference/src/`,
   `reference/Cargo.toml`, `Cargo.toml`, `Cargo.lock`, and `.cargo/`.
2. **Never game rendering settings:** keep `vsync=false`, `render_scale=1.0`,
   `msaa=1`, `atmosphere=false` (zero fog), and persistent disk caches disabled.
3. **Hard gates are non-negotiable:** a change is only accepted if **all 7
   correctness gates pass** (`G1_coverage_topology`, `G2_depth_accuracy`,
   `G3_live_edits`, `G4_motion_tails`, `G5_temporal_stability`,
   `G6_appearance_sanity`, `G7_provenance_integrity`). Failing runs are unranked.
4. **No overfitting:** every kept optimization must be verified on a fresh
   `--holdout-seed` before concluding.

## 2. Primary Metrics (When All 7 Gates Pass)

- **Metric A (lower is better):** `p95_frame_ms` on the readback-free timing pass.
- **Metric B (higher is better):** `verified_visible_surface_voxels_per_sec`.
- **Secondary health checks:** `cold_ready_ms`, `p50`/`p99`/`max` frame ms,
  `edit_lag_frames <= 4`, and `0.0000%` coverage blink.

## 3. Baseline & Integrity Setup

Run from `frontier/`. If the user provided a trusted manifest path, use it;
otherwise create one outside the repo (for example `~/.voxel-bench-trusted.sha256`):

```sh
# Create snapshot once (only if no trusted manifest already exists)
./tools/verify_bench_integrity.sh --snapshot ~/.voxel-bench-trusted.sha256

# Always verify integrity before starting
./tools/verify_bench_integrity.sh --check ~/.voxel-bench-trusted.sha256

# Capture clean release baselines
cargo run --release --bin voxel-bench -- --suite smoke --review --output output/bench-baseline-smoke
cargo run --release --bin voxel-bench -- --suite dev --review --output output/bench-baseline-dev
```

Record the baseline table (`case_id`, `all_gates_passed`, `p50`, `p95`, `p99`,
`verified_vox/s`, `cold_ready_ms`) and inspect any failing gate details in
`output/.../score.json` and `review.html` (magenta = false coverage, cyan =
missing coverage, orange = depth > tolerance, red = missed edit).

## 4. Iterative Hillclimbing Loop

Repeat one focused hypothesis at a time:

1. **Fix failing correctness gates first.** If a case fails `G1`/`G2` (for
   example `S2_topology_fixture` failing depth accuracy from `f32` camera basis
   rounding vs. `f64` oracle rays), fix root-cause precision before chasing speed.
2. **Profile the real bottleneck:** CPU mesh rebuild on `load_world` /
   `apply_edit`, full-crop `mesh::extract`, incremental chunk updates, GPU
   draw/upload overhead, `device.poll(Wait)` stalls, shader cost, or connecting
   faster existing rendering paths (greedy/bitmask, culling, adaptive/NAADF).
3. **Make one minimal, isolated change** in `renderer/` (or `world/` only if
   canonical semantics remain identical).
4. **Measure & inspect:**
   ```sh
   cargo run --release --bin voxel-bench -- --suite smoke --review --output output/bench-smoke
   cargo run --release --bin voxel-bench -- --suite dev --review --output output/bench-dev
   ```
5. **Keep or revert:**
   - **Keep** only if all 7 gates remain passing and Metric A or B meaningfully
     improves without regressing the other or `edit_lag_frames`.
   - **Revert** immediately if any gate fails or performance regresses.
6. Log each iteration in a concise table (hypothesis, before/after `p95`,
   before/after `verified_vox/s`, gate status, kept/reverted).

## 5. Final Verification Gate

Before reporting completion, run the full guarded grader (checks SHA-256
integrity + anti-cheat tests + `dev` + fresh randomized `holdout` seed):

```sh
./tools/verify_bench_integrity.sh --grade ~/.voxel-bench-trusted.sha256 output/bench-final
```

Also verify normal interactive builds still compile (`cargo check --workspace`)
if you touched shared code in `renderer/` or `world/`.

## 6. Final Report Format

Report:
1. Integrity check status (`INTEGRITY OK` and `cargo test -p voxel-bench` result).
2. Before/after comparison table for `smoke`, `dev`, and `holdout` (include the
   exact `--holdout-seed` used, adapter name, Metric A, Metric B, `cold_ready_ms`,
   and all 7 gate statuses).
3. Summary of each kept optimization and any reverted dead ends.
4. Paths to `output/bench-final/dev/review.html` and
   `output/bench-final/holdout/review.html` so the reviewer can visually inspect
   the final results.
