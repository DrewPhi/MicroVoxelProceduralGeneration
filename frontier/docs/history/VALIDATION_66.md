> **Historical record.** For 6.8 development follow the [current guides](../../DOCUMENTATION.md). Commands and priorities below belong to this snapshot.

# Frontier 6.6 validation

The baseline is commit `42bf208` on `experiment/volumetric-fbm`. Checks ran
serially on 23 December 2026 with a Ryzen 5 7640U and a Radeon 760M,
RADV Vulkan, 1280 × 720, native 6.25 cm voxels and 6 km projection.
All times below are presented frame intervals in milliseconds. They include
CPU work, waiting and presentation. A developer preview is appropriate.
There is no evidence here of a universal rendering speedup or a steady
60 FPS in moving landscapes.

## Visual parity and movement

The two binaries ran in candidate, baseline, baseline, candidate order on
each route. With a fixed simulation step all four final linear RGB buffers
for each route agreed byte for byte. This is a check of the endpoint image,
not every frame. The 12-scene general run also passed, including the
byte-identical final cut and restored quarry. In wall-clock play the walking
endpoints depend on elapsed time, so comparison there requires a fixed clock.

| Route | Baseline median | 6.6 median | Baseline p95 | 6.6 p95 |
|---|---|---|---|---|
| Walk and turn | 28.72, 29.13 | 27.49, 29.17 | 34.61, 34.66 | 33.83, 35.24 |
| Flight | 22.58, 22.33 | 23.02, 22.27 | 26.29, 25.26 | 26.14, 25.71 |

Reproduce with the same launch script for both builds. Set
`FRONTIER_HIGHLANDS_BIN` to an absolute executable path to switch builds.

```bash
export FRONTIER_HIGHLANDS_SAVE=off FRONTIER_FIXED_REPLAY=1
./tools/play_highlands.sh meadow --route walk-turn-return --route-speed 3 --route-clock frame --route-step 0.025 --benchmark-input-lock --uncapped --warmup 20 --frames 165 --capture-on-exit walk.png --report walk.json
./tools/play_highlands.sh random --seed 230714 --route fly --route-speed 52 --route-clock frame --route-step 0.0166666667 --benchmark-input-lock --uncapped --warmup 20 --frames 165 --capture-on-exit flight.png --report flight.json
unset FRONTIER_FIXED_REPLAY
```

## Destruction

| Trial | Frames | Median | p95 | p99 | Maximum |
|---|---:|---:|---:|---:|---:|
| Lookout through the blast | 1240 | 3.50 | 4.54 | 5.22 | 14.33 |
| Six tree cuts on a moving route | 430 | 28.96 | 34.51 | 35.71 | 42.26 |

The lookout's charge ejected 786 cells in eight connected fragments.
The support solver released the remaining 15,411-cell assembly. The upper
assembly fell onto the remaining stump and stayed upright during this run.
The charge conserves native pieces and uses prescribed radial impulses.
The six-tree run released six bodies and reached seven after fracture.
Five tilted visibly. One remained upright and asleep. The run measures the
cut and motion, without requiring every piece to come to rest.

```bash
./tools/project.sh examples/destruction.json --seconds 4.7 --uncapped --warmup 10 --report "$PWD/collapse.json"
FRONTIER_HIGHLANDS_GROVE=1 FRONTIER_HIGHLANDS_SAVE=off ./tools/play_highlands.sh forest --route fly --route-speed 1.4 --route-clock frame --route-step 0.0166666667 --uncapped --warmup 18 --frames 449 --report grove.json
```

In a separate 400-tick two-storey house trial, baseline and candidate both
ended with 40 bodies, 18 sleeping. The candidate's run-backed construction
changed some contact trajectories relative to the baseline. Cross-version
solver digests differ. One headless timing pair measured 1.43 s and 1.09 s
respectively with peak RSS around 260 MiB for both. Treat that single pair
as indicative. The final save-local ID reporting correction followed these
measurements. Use the installed package replay checks for same-build
determinism.

## Release checks

See [the engine guide](ENGINE_66.md) for the serial commands. The focused
release checks cover the physics library, world volumes and supports,
runtime, two-storey integration, project host, rigid-body contacts, fracture,
highlands and edited water. Development used a low optimization level for
the renderer test harness only. Benchmarks used normal release optimization.
Long-running ignored tests such as the 409.6-million-cell mountain stress
case remain separate. No claim of real-time mountain-scale fracture follows
from these results.

The installed checks use copies of the manifests outside the repository.
They compare resumed state, motion, queries and the solver digest. The test
excludes only per-world cache revision numbers in query envelopes. The
controller exercises the gate, history and wind controls. The lift conserved
1.95 m³ of water with 0.6581 m³ in the receiving vessel at tick 150. The
Python game cut a 3 × 3 opening and kept 986 of 1,008 original gate cells.
