> **Historical record.** For 6.8 development follow the [current guides](../../DOCUMENTATION.md). Commands and priorities below belong to this snapshot.

# Frontier 6.3 first engineering preview

This report describes the build at `068d9e8`. See the [current review](REVIEW_6_3.md) for subsequent changes to support, debris, water and saving.

The runnable branch is `6.3-changes`. The baseline is `4291c12`. This is a review build with open release criteria in [the ten-phase plan](PLAN_6_3.md). No visual baseline was updated.

## Verification

* All 1,040 active workspace library tests passed. The normal run skipped 84 opt-in tests. The additional suite ran 13 native replay fixtures and five larger simulation fixtures, including the five-reach comparison. All passed.
* Eight integration tests passed for CLI output, terrain bounds, custom voxel grids and native intersection parity. All seven baseline-tool tests passed.
* Six scenes at 720p and 1080p matched the locked Phase 0 records. The snow pan covered seven positions separated by a quarter pixel and a return pass. Both the default and optional vegetation bound matched the baseline at every sampled position. The lighting-only experiment kept the same terrain hits.
* A 24-cut replay validated publication while edits continued. A separate 96-swing run measured small-scale mining. The full cliff-to-river replay, long mining soak and discrete GPU validation remain open.

## Default release performance

[Three alternating pairs](../../reference/gallery/default-63-760m.json) per resolution compared the final release build at `ae3d9e4` with Phase 0. The walking camera and device matched for all pairs. Times below are medians of the three per-run percentiles, in milliseconds. The benchmark ran on a Ryzen 5 7640U and Radeon 760M with Mesa 25.2.8, using native 1× rendering and a 6 km range.

| Resolution | Build | p50 | p95 | p99 | GPU render p50 | Peak process RSS, median |
|---|---|---:|---:|---:|---:|---:|
| 720p | Phase 0 | 29.481 | 31.029 | 32.820 | 28.704 | 439 MiB |
| 720p | 6.3 | 29.681 | 30.973 | 33.410 | 28.744 | 441 MiB |
| 1080p | Phase 0 | 56.492 | 59.133 | 60.378 | 55.333 | 438 MiB |
| 1080p | 6.3 | 55.700 | 58.805 | 59.737 | 54.536 | 441 MiB |

Median frame intervals were within 1.5% of baseline. This is a walking benchmark with the default features. It does not measure pinned water, geological shading or a collapse. The primary terrain trace still consumed 26.445 ms at 1080p. The modest changes across three runs do not establish a general speedup.

## What to try

Build with the toolchain from [the baseline guide](PHASE0_6_3.md) and a hardware Vulkan driver. The default remains the 6.25 cm native lattice with the existing material response. The following example starts high above the seed 19 spillway. Fly down toward the lip, fly away and quit. Relaunch the same command to resume.

```bash
cargo build --release --locked --bin frontier
mkdir -p output
FRONTIER_WATER_ANCHORS=1850.48,151.05,3660.75 \
FRONTIER_WATER_SAVE=output/seed19-water.bin \
target/release/frontier --preset eroded --module-flora --seed 19 \
    --eye 1868,245,3620 --target 1855,147.5,3655 --capture-far 6000 \
    --width 1280 --height 720 --weather off --naadf off --msaa 1 \
    --native-shading-filter off --render-scale 1 --walk off
```

The save is a separate hydraulic checkpoint for a fixed set of physical reaches. Use a new path for a new world or different source list. Each anchor is a world position in metres near the lip. Separate positions with semicolons inside quotes. With anchors alone, the remaining slots can still discover nearby falls. With the save enabled, only the specified reaches run. Without anchors the normal local discovery behavior remains. The mechanism applies to the native play session, separate from the bounded discrete-water driver.

## Phase evidence and remaining work

### 1. Footprint diagnosis

The [32-view study](../../reference/gallery/footprint-63-760m.json) changes one shader term at a time in four fixed 1080p views. On the snow ridge, filtering lighting changed 923,004 of 2,073,600 pixels with a mean absolute channel difference of 3.085 on an 8-bit scale. Normals and pigment were each about 1.69. The largest single-channel normal change was 130. Lighting also had the largest mean effect on the coast and walking lane. The recorded native terrain hits were identical throughout. Effects interact, so the individual errors cannot be added.

The lighting change comes from `lattice_detail_light`. Face lighting contributes up to 27% contrast against the underlying slope. With the filter on, the weight fades from 4.2 cm of projected coverage to zero by 18.5 cm. This removes the alternating light and dark cues that let the eye read individual steps across a distant mountain. It also explains why preserving just the depth buffer cannot preserve the look.

Even with the main filter disabled, the baseline fades a fine pigment term with projected pixel width. The `residual` experiment removes that existing attenuation. It changed 895,034 snow pixels. The default preserves the previously approved appearance. No new distance-based detail selection, geometry merging, mesh conversion, resolution scaling or temporal color substitution was introduced.

### 2. Exact rendering

An optional early rejection in the vegetation bins uses the conservative minimum distance and the existing closest-hit margin. When uncertain, the shader still traverses the native plant. Turn it on with `FRONTIER_FLORA_HIT_BOUND=1`. The [paired experiment](../../reference/gallery/flora-trial-63-760m.json) showed no repeatable whole-frame gain across resolutions. It stays off. The average cost of this small pass cannot explain most of the frame time. Concentrate future work on the primary terrain trace and its memory access.

**Experimental build versus Phase 0** on a Ryzen 5 7640U with an integrated Radeon 760M, RADV Mesa 25.2.8. Three alternating pairs per resolution used a fixed 160-frame walk, identical camera hashes and default driver caches. Values are medians of the per-run percentiles, in ms. This experiment predates the final checkpoint and physics refinements.

| Native route | Build | p50 | p95 | p99 | Terrain trace p50 | Vegetation depth p50 |
|---|---|---:|---:|---:|---:|---:|
| 720p | Phase 0 | 30.249 | 31.451 | 33.625 | 13.622 | 0.217 |
| 720p | Experimental | 29.918 | 31.566 | 33.193 | 13.449 | 0.230 |
| 1080p | Phase 0 | 57.184 | 59.242 | 60.109 | 27.115 | 0.464 |
| 1080p | Experimental | 57.588 | 60.876 | 61.597 | 27.851 | 0.465 |

The 1080p route misses the 30 and 60 FPS targets. The checks cover terrain hit records, linear RGB, PNG and capture settings. They do not prove identity for every plant, edit or fluid ownership record during arbitrary play.

### 3–4. Shared mechanics and sustained edits

The world crate owns material density and a joint-strength model. Rigid-body construction, inertia and buoyancy use the shared densities. Checkpoint loading reconstructs submerged-volume samples from packed grids without modifying the legacy rigid format.

The worker returns homogeneous terrain runs separately from authored plants. Runs retain every material and cell. Mass, bounds and brick allocation use the runs directly. The worker still enumerates cells to write the packed render grid and the canonical edit map. Large rock-only cuts skip the neighboring foliage search when there is a proof of absence.

A later removal cannot restore connectivity. Publication can replay disjoint air cuts on the prepared world after checking lineage, tree masks, the change journal, material and overlap. Conflicting edits and missing history cause a retry. No global guarantee of progress under constant writes to the very same body has been established.

### 5–6. Rock failure and debris

A cut below a finite cap initiates a search for its load-bearing sections. The solver integrates the weight and horizontal centre of mass, tests axial pressure and bending against the supporting materials, breaks the most overloaded contact and redistributes the load. Each lost joint becomes a separate native chip. A 49 × 8 × 9 stone overhang releases 3,528 cells plus its support chip. Its balanced two-support control stays attached. Use `FRONTIER_SECTION_LOAD=0` for the original connectivity criterion in the impact worker.

Strengths are gameplay parameters. The search examines at most eight candidates per batch and stops after the first failed section. Caps exceeding 65,536 spans, 4,194,304 cells or 64 bearing cells fall back to connectivity. A connected mountain with a wide foot can still remain standing. Standing terrain lacks a general persistent shear and crack graph. Detached pieces retain the existing fracture and checkpoint system. The cracked-body replay checks mass, linear momentum, kinetic energy, pose and pigment across a split.

The native arch fixture is the largest verified detachment. [Three isolated runs](../../reference/gallery/arch-63-7640u.json) released all 912,464 cells in 462 bricks and settled in 449 fixed steps. Median extraction was 391 ms, preparation 31.7 ms and step p95 0.213 ms. The largest measured process RSS was 111,248 KiB. Packed grid storage was 4,737,572 bytes. The old single observation was 614 ms, 39.4 ms and 0.186 ms respectively. Extraction improved in these runs and step p95 increased. Compare with care because the renderer test harness uses reduced optimization. The full detachment still exceeds a 100 ms response goal.

The 96-swing mountain fixture removed 244 cells. Excavating frames had p95 1.76 ms and maximum 1.90 ms of mining work. No large structural body was released in that fixture. A separate walking and collision fixture with 1,024 settled groups and 64 falling groups measured 0.104 ms p95 for physics. The alder impact split 2,788.67 kg into five pieces. These isolated CPU replay costs exclude rendering.

A 25 m solid slab and a 409.6-million-cell cliff still need different storage for removed cells and GPU bricks. There is no two-hour mining soak, large-pile performance guarantee or measured 30 FPS cliff collapse in this build.

### 7–8. Water ownership and persistence

* The bounded discrete solver owns binary occupancy. A derived bitset iterates wet cells in native order for publication, pressure work and maximum speed. Dense scratch buffers remain. A source admits whole units at the configured rate. The shutdown test checks finite drainage. Blocked placement leaves both inventory and liquid unchanged. Connected free capacity allows a unit to move without changing ledger totals. Pressure and momentum at the edited cells are reset.
* The native spillway owns supported film, upstream storage and pool transfers. Capped inlets now book admitted units alone. A closed dam cannot create an ever-growing hidden supply. Airborne parcels have one owning reach. The observer-local wave patch is excluded from pinned parcel paths. The same native spans and moving voxels are submitted at all ranges.
* The optional save records the substep remainder, tick, wet depths in transport order, face state, inlet credit, ledger and in-flight positions, velocities, ages and owners. On restart it checks the seed, voxel size, reach order, bed signature, storage balance and checksum before replacing the live state. Rebuilding a bed in a fixed session is synchronous when an edit intersects its bounds. Surface ripples, the camera, terrain edits and rigid bodies are outside this file.
* A 360-tick seed 19 replay compares the lip with a second observer moving from 6 km above the lip to the fall and back. It compares parcel position and velocity and ledger totals every tick, then the final packed columns. A restart at tick 240 produced a 798,634-byte checkpoint. A truncated file was rejected. This is a simulation check at distance. It does not establish that a single 6.25 cm droplet is resolvable at 6 km.

The [live restart comparison](../../reference/gallery/water-resume-63-760m.json) saved at tick 495 with 2,950 airborne units, quit the game and relaunched. At tick 742 the 2,211,016-byte save, mass ledger, linear RGB and PNG matched the continuous run byte for byte. The camera stayed about 100 m from the fall, outside the old activation range.

The five-reach capacity test took 9.685 ms per 90 Hz step across 360 ticks in the renderer test profile. Five column maps consumed 4,865,808 bytes. The shared pool reached its 3,072-parcel cap. Three reaches released airborne water. The other two carried surface flow without airborne releases even when given the entire parcel pool in isolation. The runs tested simultaneous simulation and publication. They do not show five visible airborne waterfalls in one frame. The high CPU cost is why the feature is opt-in.

### 9–10. Water interaction and visual review

Buoyancy and bounded drag act on submerged occupied cells. Large bodies use 96 deterministic samples, with the exact occupied volume setting the scale. Submersion offsets generate torque. A log rises and a stone settles on the submerged bed. Wet placement in the discrete driver reserves capacity before spending inventory. A sealed tank rejects the edit. Moving debris does not yet reserve every swept water cell or impart equal and opposite pressure impulses. The separate spillway and discrete domains do not yet support a single saved cliff, rubble dam and diverted river.

`FRONTIER_GEOLOGY=1` enables world-space mineral seams and wet rock coloration on native surfaces, including exposed cuts. Lighting and material changes are individually reviewable. Full cave, canopy, dust, spray and cloud revisions and the continuous destruction-to-reload visual review remain open.

## Reproduction

Run from the directory containing this file. Each capture command expects a fresh output folder. Save a release binary from `4291c12` at the supplied baseline path before comparing builds.

```bash
tools/replay_63.sh
python3 -B tools/phase0.py capture output/check --lock reference/gallery/phase0-760m.json --repeats 1
python3 -B tools/detail_study.py output/study
python3 -B tools/detail_review.py output/study
python3 -B tools/detail_motion.py output/motion --baseline output/phase0-frontier --steps 7
python3 -B tools/water_replay.py output/water
python3 -B tools/compare_63.py output/perf output/phase0-frontier target/release/frontier
```

Open `output/study/index.html` for the lightweight local viewer or `output/study/review.html` for a portable copy to compare native images without resampling the underlying captures. The motion review places the reference on the left and filtered lighting on the right. The video is for inspection. The tool checks the original buffers before encoding.
