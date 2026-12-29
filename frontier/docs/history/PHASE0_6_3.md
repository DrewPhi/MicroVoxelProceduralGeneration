> **Historical record.** For 6.8 development follow the [current guides](../../DOCUMENTATION.md). Commands and priorities below belong to this snapshot.

# Phase 0 • Native rendering baseline

The comparison target is the unfiltered 6.25 cm Eroded renderer on branch base `34b7b94`. This checkpoint adds optional capture instrumentation and tests. It does not change the world, camera, shader math, simulation or quality defaults.

## Visual review

Run [the primary check](PRIMARY_VISUAL_CHECK.md) first. Its legacy hybrid right panel is a deliberate historical comparison. In this run it missed 11,675 coverage pixels and added 104 against the 256-sample reference. The camera ray sampling differs, so this count is diagnostic only. The difference is visible in the smoothed middle slopes. Never tune native detail to match that panel.

For the native baseline use the six fixed poses in [phase0.py](../../tools/phase0.py). All use a 6 km far plane, MSAA 1, native detail, shared module flora, full render scale and native shading filtering off. Weather simulation is off to fix the lighting. Atmospheric rendering stays on. The poses come from December 1 and the seed-19 bank fixture. These do not cover all gameplay conditions.

| Scene | Inspect |
| --- | --- |
| walk | Light through canopy, foreground roots and fine ground contrast |
| woods | Bark bands, understory detail and shadow contrast |
| snow | Ridge shape, distant rock grain and cloud intersections |
| coast | Long-range foliage coverage, shoreline and steep slopes |
| falls | Exposed rock and openings at startup, then live discharge in a separate run |
| spawn | Ground texture and thin plants against the sky |

The [760M fingerprints](../../reference/gallery/phase0-760m.json) cover 720p and 1080p. Each of 12 views matched over three independent processes. All six 720p PNGs and RGB buffers matched the original executable without instrumentation. The diagnostic camera sweep also returned identical hits and color at each repeated pose for woods and snow. These are isolated poses, so this cannot certify history reuse during continuous motion.

## Replay

Use Rust 1.99.1, Python with Pillow and NumPy, and a Vulkan adapter. Run from `frontier/`. Choose new output directories each time. The full primary and native captures occupy several GiB. Keep renderer tests, recording and timing runs separate.

```sh
cargo build --release --locked --bin frontier --bin landscape
python3 -B tools/primary_visual_check.py --skip-build --output output/check-63/primary
python3 -B tools/test_phase0.py
python3 -B tools/phase0.py capture output/check-63/native --lock reference/gallery/phase0-760m.json
python3 -B tools/phase0.py capture output/check-63/pan --pan --heights 720 --scenes woods snow --repeats 1
tools/phase0_replays.sh
```

The lock includes the device and driver. For a different device, omit `--lock` and generate a baseline from the unchanged instrumented revision. Run the candidate with `--reference output/check-63/native` and the same scene list, resolutions and repeat count. A difference in settings or any buffer is an error. Keep the original reference. Do not regenerate it to make an optimization pass.

The command records the binary SHA-256, Git checkout and working state independently. A prebuilt binary may differ from the checkout. Raw captures and logs remain in ignored output directories. Every summary can be traced to its command and files.

### What the buffers measure

`FRONTIER_CAPTURE_HITS=1` adds copy access to the native hit buffer and reads it only during capture. The layout is row-major, eight bytes per center ray, little endian. The first word is f32 distance along the normalized ray. For positive hits the second word packs face and edit flag in bits 0–3, material in 4–7, bed in 8–11 and quantized water depth above bit 11. Preserve negative sentinels verbatim. Compare all bits, even when two materials have the same displayed color. Compare decoded PNG RGBA and the RGB file independently. The normal postprocessed RGB file decodes the 8-bit target and is not HDR radiance.

The capture also records the actual native lattice configuration, eye-relative projection times view, water clock in seconds, and existing shader and source metadata. The packed buffer precedes supported moving-water overlays and vegetation. It does not expose the cell coordinate selected inside the fragment shader, final object ID, or a discrete solver tick. Keep CPU ray and flora tests alongside the color and ray checks.

### Timings

Use a hardware-backed display. The Xvfb trial selected llvmpipe, so the harness rejects CPU results. No hit readback runs in bench mode.

```sh
python3 -B tools/phase0.py bench output/check-63/cost --paired --scenes walk
python3 -B tools/phase0.py bench output/check-63/long --frames 360 --scenes woods snow coast
```

The default 160 frames discard 36 warmup frames and measure 123 intervals. The longer replay reaches the turn and return. Each paired run starts a new Mesa shader cache and reuses it for the next process. This does not flush OS caches or imply cold hardware. The process duration includes startup. Frame percentiles exclude warmup. The script checks frame count, device, camera position and yaw trajectory. The harness opts into `FRONTIER_FIXED_REPLAY=1` with input lock and the frame clock. Walking, water integration, the weather clock and visual time follow the route timestep. Presentation time still comes from the wall clock. Asynchronous water discovery may arrive on different frames. Do not claim exact fluid replay without verifying water state. Rolling and vegetation allocation counters are partial GPU storage, not peak VRAM.

### Fixture corrections

The historical walking benchmark advances only 2.5 cm at the original pose. The paired run also exposed wall-clock integration in the frame-based walking route. We excluded these timings. The new walking benchmark starts one metre to the side at (-7, 70.8125, -3039). It rejects a walk covering less than 5.5 m in the opening two seconds. The static capture still uses the original pose. Do not interpret differences versus the old route as speedups.

The older river test targeted a dry cell with ground and visible top both at 8948. We sampled the same seed and pinned a wet column at (-7285.96875, 7074.03125), with bed at 6887 and top at 6914. The test retains its wet-hit and CPU depth assertions. The sparse-edit test now cuts through a placed shelf, then restores it. It requires exact restoration of the captured depth and coverage buffers.

### Live waterfall

```sh
target/release/frontier --preset eroded --module-flora --seed 19 \
  --eye 1848,151.8,3659 --target 1855,147.5,3655 --width 1280 --height 720 \
  --capture-far 6000 --msaa 1 --naadf off --weather off --benchmark-input-lock \
  --uncapped --warmup 36 --seconds 20 --route static --route-clock frame \
  --report output/check-63/live.json --capture-on-exit output/check-63/live.png
```

The initial still shows a dry spillway. At the captured water clock of 23.37 s the pool had received 98,987 units. Compare the opening under the rock, the gaps in the airborne water and the pool edge. This is visual evidence only. The live capture was run alongside compilation and is excluded from the timing baseline.

### Review the footprint switch

After the native stills and live waterfall are captured, run the following once in the same checkout.

```sh
python3 -B tools/phase0_review.py output/check-63 --capture-filtered
```

Open `output/check-63/review.html`. Both sides are original game captures embedded in the page. The divider reveals the reference on the left. Use the buttons for a full-frame comparison. For pixel inspection open the source PNG at 100% zoom. A browser can smooth a scaled preview.

| 1080p scene | Pixels with any RGB change | Packed terrain hits changed |
| --- | ---: | ---: |
| Snow ridges | 45.2% | 0 |
| Coast | 35.1% | 0 |
| Forest path | 10.9% | 0 |
| Woodland | 6.8% | 0 |

This compares the whole switch. A one-level RGB change counts, so the fraction alone does not measure severity. Phase 1 should isolate individual normal, lighting, pigment and foliage terms. Keep the reference off.

## Correctness checkpoint

- Seven Python tests include the wrong-face case with identical RGB, a one-channel pixel change, a truncated file, camera mismatch and a blocked route.
- The selected Rust suite passed 28 tests across structural support, routes, impacts, water, vegetation and native rendering. One additional world stress test remained ignored. This is a focused suite.
- The restored shelf matched its original depth and coverage bytes. Maximum sampled depth error versus CPU rays was 0.08 mm for the shelf, 1.45 mm for the ridge and 0.01 mm for the river at printed precision. The river fixture recorded 262 wet hits. These are sampled comparisons with a 25 mm acceptance tolerance, distinct from strict same-GPU repeatability.
- The native arch fixture released 912,464 cells and settled in 449 steps. One test run took 614 ms for extraction, 39.4 ms for body preparation and 0.186 ms p95 per step. The renderer test harness uses reduced optimization to keep builds manageable. Do not compare these numbers against release gameplay as a speedup.
- The rebuilt fixed-clock executable matched all twelve committed native views with capture diagnostics enabled. Live gameplay leaves both experimental switches off.

## Measured walking baseline

Radeon 760M, Vulkan RADV, Mesa 25.2.8. [Individual measurements](../../reference/gallery/phase0-walk-760m.json) use the release executable with hit readback disabled. All twelve runs matched the full position and yaw sequence and traveled 5.995 m. This 2.67 s route segment includes the start of the stop but ends before walking resumes. Peak process RSS reached 545.35 MiB.

Times are in milliseconds. Each row uses medians of three runs' respective percentiles except worst, which is the largest measured interval. GPU columns are separately sampled medians. They should not be added to the presented frame time.

| Height | Mesa cache | p50 | p95 | p99 | Worst | Full GPU | Terrain trace | Placement tiles |
| ---: | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 720 | cold | 30.94 | 32.51 | 34.13 | 36.82 | 30.16 | 13.96 | 12.23 |
| 720 | warm | 30.83 | 32.10 | 34.02 | 36.86 | 30.04 | 13.86 | 12.14 |
| 1080 | cold | 56.52 | 59.98 | 60.99 | 63.40 | 55.60 | 26.69 | 20.22 |
| 1080 | warm | 56.53 | 59.86 | 61.05 | 61.98 | 55.41 | 26.67 | 20.29 |

At 1080p the terrain trace and vegetation tile stages each exceed the 16.67 ms target. Both deserve isolated profiling before changing appearance. These are baseline measurements. The old blocked route and mixed simulation clocks preclude a valid historical speed comparison. Remaining Phase 0 coverage is tracked in [the roadmap](PLAN_6_3.md).
