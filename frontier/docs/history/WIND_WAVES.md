> **Historical record.** For 6.8 development follow the [current guides](../../DOCUMENTATION.md). Commands and priorities below belong to this snapshot.

# 6.3 • Wind and floating wood

See the [analytical ocean](OCEAN_6_3.md) for sea-level waves. The patch limits below apply to local interactions and the elevated pond.

Build the current game from the `frontier` directory with `cargo build --release --locked --bin frontier`. The launcher uses the existing release binary. Run these separate, disposable sessions without a world or water save.

```sh
tools/waves_63.sh calm
tools/waves_63.sh breeze
tools/waves_63.sh storm
```

The three runs place an 18 × 8 × 1 wooden voxel raft on the same pond at seed 83. Watch for several seconds as the wave field builds. The raft is a freely moving rigid body. There is no steering, deck constraint or scripted bobbing. The camera starts above the water with flying controls. Keep it near the surface for this test.

The presets use clear weather with no added wind, clear with a 7 m/s easterly-axis offset, and convective weather with a 25 m/s offset along positive X. The added wind is a background contribution to the weather model. Local speed also depends on the simulated airflow. Ordinary native play can use `--weather regional` or `--weather convective` without the fixture. `--weather-wind X,Z` adjusts the background wind in metres per second without selecting an aircraft. Weather must be enabled. With `--weather off`, the existing current and small ambient disturbances remain.

## What moves

The local 128 × 128 column solver samples horizontal gusts. It relaxes the driving wind over about 1.25 seconds. A pressure approximation uses two travelling bands of wavelengths 3.6 m and 1.65 m, with the second travelling obliquely. The strength scales with air dynamic pressure and is bounded. Pressure differences accelerate flow through open wet faces. With wind forcing, the solver integrates face flux before rounding column displacements to whole cells. It balances rounding separately within each connected basin, respecting available headroom and leaving water under each donor. This approximates shallow-water movement without tracking individual parcels through the basin. Without wind forcing, the original splash solver accumulates whole-cell credits per face. The GPU receives signed height changes, including troughs. The wave solver cannot supply new water to a dry basin.

Detached bodies use this displaced occupancy when computing submerged volume and the centre of buoyancy. Wave-driven changes bypass cached static water even when the terrain revision stays unchanged. Buoyant sleeping bodies within the displaced surface bounds can wake. Physics consumes the most recent completed surface step. The existing collision sweeps can feed disturbances back into water.

## Limits

The field is the existing **8 m square near-player patch** for unedited native columns. Leaving that area or loading a save can reset it. It does not propagate ocean swells between patches. The effective propagation depth caps at 42 cm, crest and trough offsets at eight native cells (50 cm) each, and the local solver advances up to four 120 Hz ticks per frame. Calm weather may produce few native displacements. Ambient wave pressure and wind are approximations and there is no astronomical tide. Full two-way displaced-volume and momentum accounting for a moving hull remains open.

The headless test `storm_crests_transfer_native_water_and_rock_a_floating_raft` compares constant winds of 0, 8 and 27 m/s. It checks native water conservation and heave and tilt on a shallow-water fixture. Its winds are controlled inputs and differ from the live weather presets.

## Reproduce the comparison

Run `tools/review_mining_waves_63.sh output/review-local --record` with a fresh directory. The script measures each scene with frame recording disabled, then creates seven-second clips from a separate fixed-step run. The comparison crops both water views equally and labels the two sides. It keeps the input frames for inspection. Omit `--record` for timing only. The report needs Python 3 and encoding uses FFmpeg with libx264 and drawtext.

The native wave solver advances up to four substeps before the next camera and buoyancy sample. During wind forcing only the final substep rounds heights into cells. `batching_wind_steps_preserves_every_published_cell` compares this against publishing every substep. The native counters are in `voxel_ripples` in each run report. In wind mode the transfer count sums positive cell displacement between publications, so a crest rising and falling within one frame does not increase it. The older `water_interactions.wave_steps` counter covers a separate solver.

## Local measurements

The reference raft test with controlled wind recorded 1.47 cm of vertical range in calm water and 14.24 cm at 27 m/s, with a peak tilt of 13.96 degrees in strong wind. Both used the same plank. The calm and 8 m/s tests produced no measurable tilt in the sampling window. The storm can wash over this thin plank.

On the Radeon 760M with the release build, 1280 × 720, 6 km range and recording disabled, each seven-second fixed-step scene yielded 209 presentation intervals. The compiler and other test jobs were idle. Times are milliseconds. The mining view looks down at nearby stone and cannot represent a panoramic terrain workload.

| Scene | Median | p95 | p99 | Missed 60 Hz budget | Mean native wave CPU per frame |
|---|---:|---:|---:|---:|---:|
| Pick | 2.77 | 13.96 | 25.50 | 7 | 0.00 |
| Calm | 6.54 | 7.51 | 13.13 | 2 | 1.48 |
| Breeze | 10.88 | 12.18 | 13.09 | 2 | 1.53 |
| Storm | 16.54 | 19.85 | 20.51 | 101 | 1.90 |

The storm still misses the 60 Hz budget frequently. Wind also changes occupied columns and the rendered scene. These measurements include presentation and cannot isolate weather, water rendering or raft contact costs. Repeated runs during compilation showed higher costs.
