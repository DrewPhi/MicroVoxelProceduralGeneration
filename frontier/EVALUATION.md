# Evaluate Frontier 6.8

Work in `frontier/`. Use Linux, the pinned Rust toolchain, Python 3.10+,
NumPy and Pillow. Visuals require Vulkan. Flights also need a display.
Use `./eval quick`, `./eval visual` and `./eval perf` during development.
Reserve `./eval regression` and `./eval release` for major milestones.
To see cached compiler warnings, run the same check with `FRONTIER_EVAL_WARNINGS=1`.
See [module ownership](docs/MODULES.md) to select checks by subsystem.

| Command | Work |
| --- | --- |
| `./eval` or `./eval quick` | Select CPU checks from changes since HEAD, including new files. Clean trees run five Earth checks. Changes to the agent, module, evaluation or index guides run tool checks. Other Markdown-only changes skip automatic checks. |
| `./eval quick earth tools` | Run the native Earth integration tests and Python tool tests explicitly. |
| `./eval quick creatures` | Check voxel anatomy, gait, IK, physical contacts, editable terrain and deterministic replay. |
| `./eval quick creature-game` | Check desktop wildlife, mixed Earth actors, wakes, impacts, recovery, cross-group interactions, offscreen turns and checkpoints. Follow a tree leaf through native browsing, ray queries, crown shadows, edit uploads and an on-disk save round trip. |
| `./eval visual --creature conure --in-game` | Capture a sun conure in the Earth flower field after 32 fixed frames. Use `wildlife` for all five walking rigs, `pack` for up to 16 foxes and `fox` for a fox and bird in the dunes and `koi` for the underwater camera. This builds the game, checks camera immersion and disables saves. |
| `./eval visual --creature conure --play` | Fly the parrot with W/S, A/D, Space to climb, G to glide and L to land. Use `koi` for live swimming. |
| `./eval visual --model creatures/examples/beetle.json --play` | Inspect a [JSON model](creatures/BLUEPRINTS.md) using its own walking, flying or swimming controller. Use `--film` for a recording. |
| `./eval visual --model creatures/examples/trout.json --in-game --film` | Record the actual imported model in its Earth habitat. Omit `--film` for a still. Each import reuses `custom-earth/`. |
| `./eval visual --creature burrow --in-game --film` | Record the native dune excavation at 3× playback. Use `beetle`, `kingfisher` or `trout` for six seconds at normal speed. The engine uses fixed simulation time and temporary raw frames. |
| `./eval visual --creature crossing --film` | Follow the humanoid from dry ground through a channel and up the far bank. Compare with the four-legged `shore` study. |
| `./eval visual --creature climber --film` | Record a [physics study](creatures/README.md#physics-studies). Options include `beetle`, `kingfisher`, `trout`, `conure`, `climber`, `koi`, `shore`, `burrow`, `pack`, `injury` and `collision`. |
| `./eval perf --creatures` | Time 80 samples per CPU scenario at four 240 Hz ticks per sample. Includes crowds, airborne flight, swimming and joint loads. |
| `./eval visual --creature ecosystem --film` | Record a four-part wildlife study covering grazing, pursuit, flight and schooling. |
| `./eval visual --creature ecosystem --stills` | With the reel and all six default Earth films present, check their framing, playback and mobile layout, then write `output/engine/eval/wildlife-68.html`. |
| `./eval visual --creature nature --in-game --film` | Record six seconds of [Earth wildlife](creatures/README.md#wildlife-in-earth). The meadow must lose real plant cells. Use `hunt` to check pursuit, evasion and a catch, or `herd`, `flock` or `school` to isolate one group. |
| `./eval visual --creature expedition --seed 68 --in-game --film` | Check seeded territory placement in Earth. Omit `--film` for a still. Explicit seeds get separate output folders. |
| `./eval visual --creature expedition --species creatures/examples/newt.json --seed 68 --in-game --film` | Check a [custom population](docs/CREATURE_DESIGN.md) in Earth. Validate named individuals, habitat and simulation progress in a fresh expedition. |
| `./eval visual --creature browse --in-game --film` | Replay the autonomous tree bite on seed 2715813613. Save the movie, frames 1, 19 and 52 and the magnified comparison `browse.html` in `output/engine/eval/browse-earth`. A run without a native cut fails. |
| `./eval perf --wildlife` | Compare optimized CPU updates with and without local query caches and walker bounds. Six Earth fixtures, four ticks per sample, 30 warmup and 330 measured samples. Compare motion checkpoints and terrain edits every 12 frames. Time territory streaming on a 1,200-frame return flight and a full round of 32 offscreen groups separately. Excludes rendering, dynamic waves and full gameplay. |
| `./eval visual --turntable --seed 68` | Inspect all four standing animals from every side in one [28-second MP4](creatures/README.md#comparing-shapes). |
| `./eval visual --creature humanoid --play` | Drive a rig on sand, a ridge and ice in a local Chrome window. W/S walk, A/D turn, Space pushes, P pushes harder, K knocks down, M toggles motors, R resets and Escape exits. |
| `./eval visual --creature fox --seed 68` | Record eleven [creature studies](creatures/README.md) and three standing views in one WebGL 2 replay. Choose `humanoid`, `fox`, `deer`, `spider` or `meerkat`. Add `--film` to encode the eight movement cases, `--recovery` for the three falls or `--stills` for previews and [model comparisons](creatures/README.md#comparing-shapes). |
| `./eval visual --creature deer --herd --seed 68` | Compare 20 deterministic individuals with the same camera, light and physical scale. This writes `herd.html` and `herd.jpg` separately from the replay. |
| `./eval quick water destruction renderer tools` | Check waterfalls, hulls, terrain edits, falling bodies, native construction, projectiles, WGSL and launch options. |
| `./eval quick physics-load` | Time optimized rigid bodies and paired Earth excavations. Explicit only. The first build can take several minutes. |
| `./eval visual` | Capture 12 native 640×360 Earth views in one game process, with a gallery and contact sheet. |
| `./eval visual --cached-pair REFERENCE REPLAY` | Recheck two complete, unmodified `gallery/` directories with matching cameras. Writes separate comparison files without running the game. |
| `./eval visual --water-scene waterfall --seed 44 --ticks 60` | Capture a live game camera and simulation report after 60 fixed steps. Also accepts `ship`, `rowboat` and `jetski`. |
| `./eval perf` | Time three fresh 120-frame Earth flights, with 30 warmup frames per flight. |
| `./eval perf --sampling default --workload terrain --baseline /path/to/old/frontier` | Compare the two embedded desktop defaults. Both builds must report Adaptive, integrated meadow and interleaved frames on these routes. |
| `./eval quick tools` | Check [module boundaries](docs/MODULES.md), guide links and evaluation tools. |
| `./eval regression` | Run Python and engine CPU checks followed by three 240-frame flights. |
| `./eval release` | Run regression CPU checks once, verify interactive Highlands including reload and destruction, then run three 3,031-frame Earth flights. |

Quick selection is a filename heuristic. Explicit areas override it.
Choose any combination of `earth`, `optics`, `flora`, `water`, `destruction`, `aircraft`,
`renderer`, `physics`, `physics-load`, `creatures`, `creature-game`, `runtime`, `reference`, `launcher`, `parity`, `unified` and `tools`. For example, use
`./eval quick water destruction` after changing a shared contact solver.
Shared dependencies or launcher edits trigger broader checks. The quick
renderer filters exercise CPU fixtures and parse the current shader source.
GPU correctness and game feel still need separate evaluation.
Use `./eval quick launcher` for the same embedded shader sources as the
desktop packages. Add `--shaders` to load them from the checkout during
development. Verify the unconfigured embedded Earth renderer with
`./eval visual --water-scene waterfall --seed 44 --sampling default`.
This live check leaves both overrides unset and checks the game report for
Adaptive sampling and integrated meadow lighting. In-game creature
captures also check both defaults, embedded shader use and the number
of frames that actually used interleaved sampling. Survey and timed
flight commands still request native rendering explicitly unless overridden.
With `perf --sampling default`, both sides of a comparison leave sampling
and meadow overrides unset. Other explicit samplers retain the native control.
Copy the baseline executable out of `target/` before rebuilding.

See [Water in Earth](WATER_68.md), [projectiles and construction](COLLISIONS_68.md)
and the [destruction review](DESTRUCTION_68.md) for physics boundaries and controls.
The water scene check keeps the regular game loop active. Add
`--meadow --sampling adaptive` to select the same display explicitly with
worktree shaders.
Check the PNG in the printed directory alongside `report.json`. In particular,
check the free jet, the moving pool and the waterline inside the hull.
A physical ripple can move the contact surface by less than one voxel before
the next complete cell changes. The captured frame includes an extra readback.
Use `./eval perf` for flight frame times.

The `physics-load` excavation fixture alternates two implementations on a
fixed Earth surface with 131,072 previous construction edits. It checks the
order of removed cells and both resulting edit maps on every comparison.
The control uses `excavate_batch` and the candidate uses the page sampler
including chip selection and publication. Both run the same page update
code. The comparison is one full-volume operation per sample. It reports
CPU excavation and edit-page packing separately. GPU transfers,
lighting, support searches and detached bodies are outside these two timers.
For each size a separate control-first check compares support on the
entire cut against its surviving six-face boundary, including pivots,
material runs, released plants and the resulting edit maps. A 125× case
then follows a small wooden deck through a multi-batch Earth crater,
support publication and landing. Its synchronous checkpoint barriers
expose worker cost. The queued byte count models dirty terrain ranges
with enough GPU capacity. It excludes lighting and resource growth.
The walking and rotating aircraft fixtures exercise separate physics workloads.

### Construction and destruction

| Command | Workload |
| --- | --- |
| `./eval visual --construction --film` | Exercise the build tool on seed 44. Place a timber wall, cut a doorway, rotate the copy, remove its footing and measure the fall. Without `--film`, retain selected stills. |
| `./eval visual --demolition --film` | Record the Earth lookout before and after a 1× charge at frame 24. Remove `--film` to capture only the final image. |
| `./eval perf --demolition` | Measure 150 fixed steps at 60 Hz with ten warmup frames and no readback. Check that the structure moves. |
| `./eval visual --hangar --film` | Audit the DA62 hangar on seed 44, with the 125× roof charge at frame 120. Use `--ticks 90` for a pre-cut frame. |
| `./eval perf --hangar` | Measure a 1,200-frame orbit with the same fixed scene and no capture. Verify native counts, bores, wake and aircraft contact. |
| `./eval perf --hangar --live` | Run 20 simulation seconds on the wall clock with asynchronous workers. Report 120 Hz tick debt, drain time and peak memory. |
| `./eval perf --hangar --profile-collapse` | Profile the first 360 fixed steps. Add `--serial-aircraft` for a single-threaded aircraft contact control. |

All three timed scenes use embedded desktop settings. Set `--width 1920` for
1080p. Times include frame submission, physics and worker drains in a
fixed-step replay. A requested 60 Hz clock does not guarantee 60 FPS.
Recorded frames incur readback and PNG encoding. Never compare their frame
times with a perf run. A film uses temporary PNGs and retains only the
MP4, a small selection of frames, final capture and report under
`output/engine/eval/`. Inspect `mining.last_blast`, `mining.demolition`,
`mining.hangar` and `rubble_aircraft` in `report.json`. For the arch
recording check `construction.released_cells`, `construction.peak_drop_m`
and `construction.peak_tilt_deg`. The two fixed timing routes also write `intervals.json`. Compare mean throughput, worst frame
and the count above 33.3 ms before the cut, over the first 60 steps
starting at the cut, and later. The interval recorded on frame i+1
includes work and waits after the start of frame i. GPU queues can shift
a stall by several frames. The fixed replay waits for publication and
audits geometry. It measures the cost of those barriers too.

## Checking a renderer or generator change

```sh
./eval quick renderer flora
./eval visual --fresh --hits --replay renderer/tests/earth_views/frames.jsonl
./eval visual --fresh --hits --replay renderer/tests/earth_motion/frames.jsonl
./eval visual --fresh --hits --width 1280 --seed 71248753 --count 12
./eval perf --workload motion
./eval perf --workload terrain
./eval perf --workload stream
./eval perf --width 1920
```

Use the first replay for individual views, the second for motion and a
new seed for unselected coverage. Capture at least once without a replay.
Use the resulting `output/engine/eval/visual-*/gallery/frames.jsonl` as the
next replay input to compare that exact set of eyes and directions.
The gallery includes `compare.html` and `comparison.json` when reference
frames are present. For an exact optimization on one generator version,
look for identical first-hit hashes and RGB. Both captures need `--hits`
for hit comparisons. Changes to the light can change RGB alone.
When a fixed replay rejects a captured image, inspect the file listed
under `rejected_file`. It is excluded from the gallery and paired scores.

The first-hit digest covers the entire primary result. Two independent
CPU checks help catch shared mistakes between builds.

* Sample solid endpoints for terrain and pigment errors.
* In local Earth captures, recover the GPU's exact integer directions at
  up to 64 stratified pixels per view. Walk the native cells on the CPU
  to catch nearer blockers and wrong entry faces. Skip water hits. Check
  nearby solids and one distant solid all the way to first contact. On
  other long rays, including apparent sky, check the first 24 metres.

Inspect `native.audit.rays` in `frames.jsonl` for counts and examples.
An empty prefix leaves the rest of that ray unverified. The other
`native.audit` fields include class counts, traversal percentiles, work
by distance and the number of pixels sharing half-metre pages. The CPU
checks and image readback add work. Draw timings from `./eval perf`.

For an unexpected silhouette, inspect `native.audit.silhouettes.samples`.
At up to 128 screen columns, it lists the first visible solid and first
visible bare ground below it. One row suffices when ground comes first.
An entirely hidden or submerged surface may have no sample. Coordinates
are signed native cells with vertical zero at the geological datum. At
6.25 cm, divide all three by 16 and add 90 metres to Y for camera units.

The default flight route set is needles, valley and crest. The motion
set includes a walk and return, banking and a fast crossing. The terrain
set covers close flowers, woodland and cliffs. Width 1280 gives 720p
and 1920 gives 1080p. Each short route has 89 timed intervals. Inspect
the slowest frames as well as medians. GPU timestamps, when available,
separate preparation, beam, tracing, continuation, shading and resolve.
Shading includes cloud transport and water. Resolve includes optional
reconstruction and horizon display. Older captures included shading in
the continuation time. Stage medians need not sum to the frame median.

`native_volume.nearby` lists the active width in native cells, both
storage binding sizes, the initial column count, total and largest
rolling updates, and any subsequent full rebuilds. The terrain and
geometry binding sizes are already included in `active_buffer_bytes`.
The optional cloud texture is counted separately. Use
`frame_observations.frames` to look up a particular eye. Asynchronous
GPU timestamp samples can arrive several frames later.

During shader iteration, `--shaders` on visual or perf enables a build
that reads the checkout's WGSL and records its fingerprints. Keep the
source fixed for the run. Omit the flag for embedded production shaders
and any saved baseline. Choose a consistent mode for repeated comparisons.

### Distant visibility experiments

[Earth 6.8 results and limitations](docs/history/OPTICS_68.md) cover the CPU prototypes,
integrated GPU path and matched timing controls.

Use `./eval quick optics` for the clipped terrain projections and layered
visibility tests. `./eval quick flora` includes the experimental native plant
comparisons. Both use release test builds. Their diagnostic workloads measure
geometry and coverage separately from interactive rendering.

`./eval perf --width 1920 --workload stream --cutoffs 6000 256 1024 4096 512 2048 128 64 6000`
keeps the streaming workload and 6 km projection fixed while changing the
renderer range. The full 6000 control uses no override. All shorter ranges
discard geometry and can change water, cloud and miss shading. Treat the
frame times as sensitivity measurements. The range option implies worktree
shaders, requires native sampling and rejects saved baselines. Use the GPU
stage medians to help locate the work. They need not add to a frame time.

For a pilot of the integrated meadow shader, run
`./eval visual --shaders --sampling reference16 --replay renderer/tests/earth_meadow/frames.jsonl`.
Use the resulting gallery's frames.jsonl for two more visual replays, one
with `--shaders` and one with `--meadow`. Both trace one primary per pixel.
The latter continues through partially resolved ground cover, retaining
the first native shoot and shading the surface behind it on the same ray.
It changes display depth and can lose isolated stalk silhouettes.
The option implies worktree shaders and excludes hit audits, native garden,
extended range and supersampled references. Temporal sampling can be combined with meadow. Compare
`./eval perf --shaders --workload stream --width 1920` with
`./eval perf --meadow --workload stream --width 1920`. Production builds
have neither diagnostic switch enabled.

### Meadow continuity

Run these from `frontier/`, substituting the local gallery IDs printed by
the two control captures. Keep the spatial reference free of meadow filtering.

```sh
./eval visual --shaders --replay renderer/tests/earth_meadow_crossing/frames.jsonl
./eval visual --meadow --replay output/engine/eval/visual-CROSSING/gallery/frames.jsonl
./eval visual --shaders --sampling reference16 --replay renderer/tests/earth_meadow_hill/frames.jsonl
./eval visual --meadow --sampling adaptive --replay output/engine/eval/visual-HILL/gallery/frames.jsonl
```

The first 40 crossing poses straddle the former six-cell threshold. The
next 40 test the current 4.5-cell work bound. For each group of four, read
`temporal_residual` and `peak_tile_change` in the replay's `comparison.json`
at offsets 1, 2 and 3. Offset 2 crosses the bound. Exclude jumps between
groups. The tile metric takes the largest absolute mean **signed** change
error among aligned 16 × 16 pixel tiles, padding partial tiles with zero.
It detects coherent shading changes in a small area. Use fixed single rays
for this test so rotating AA phases cannot mask the result. The hill replay
tests overall appearance and motion with AA enabled. See [the measurements](docs/history/OPTICS_68.md#continuous-meadow-visibility).

### Display experiments

Native sampling is the evaluation default. For the local Earth renderer, visual and
perf accept `--sampling temporal1`, `--sampling temporal2` and
`--sampling temporal3`. Temporal1 casts a new ray in every pixel every
frame. A four-position subpixel cycle and reprojected history reduce
aliasing. Temporal2 and temporal3 rotate through one pixel per 2×2 or
3×3 group during motion. Each mode uses a full frame on reset. Compare
a motion replay with `./eval visual --sampling reference4`, `reference16`,
`reference64` or `reference256` at the same poses. Those visual-only modes average
shaded radiance on a fixed 2×2, 4×4, 8×8 or 16×16 grid before display encoding.
Review the gallery's edge contrast,
error and change between adjacent poses alongside the images. A small
mean error can hide missing branches, trails and shimmer.

For the new anti-aliasing experiments see [Sampling in motion](docs/history/AA_68.md).
Use `--sampling stable` for a jittered ray at every pixel, `fast` for
a moving quarter-rate grid, `checker` for a half-rate control, `adaptive`
for a second sample in selected 2×2 groups and `flight` for a sparse
3×3 flight experiment. Use these on the local Earth path without
`--horizon` or `--hits`. Keep the reference free of `--meadow`.
The final approach of the meadow clip can be replayed with

```sh
./eval visual --shaders --sampling reference16 --replay renderer/tests/earth_aa/frames.jsonl
./eval visual --meadow --sampling adaptive --replay output/engine/eval/visual-RUN/gallery/frames.jsonl
./eval perf --meadow --sampling adaptive --workload terrain --width 1280
./eval perf --meadow --sampling flight --workload stream --width 1920
```

Replace RUN with the first command's ID. The strong edge score uses
the endpoints of reference luma steps of at least 48 display codes
horizontally or vertically. Check individual frames for faint ghosting
and examine the treeline at native resolution. Optional ray counts in
adaptive and flight reports are upper bounds. Replay image comparisons
do not measure presented frame times.

The stop replay holds a single pose between walking and reversing.
The first view at rest is slot 5. Check the last stationary frame
at slot 43 and the first frame of resumed motion at slot 44. Replace
`RUN` with the ID from the first command.

```sh
./eval visual --fresh --sampling reference4 --replay renderer/tests/earth_stop/frames.jsonl
./eval visual --fresh --sampling temporal1 --replay output/engine/eval/visual-RUN/gallery/frames.jsonl
./eval visual --fresh --sampling temporal2 --replay output/engine/eval/visual-RUN/gallery/frames.jsonl
./eval visual --fresh --sampling temporal3 --replay output/engine/eval/visual-RUN/gallery/frames.jsonl
```

Inspect `native.stationary_quadrant` and `native.offset` in the replay
manifest. The four quadrants take 4 stationary frames in temporal1,
16 in temporal2 and 36 in temporal3. The test uses fixed time, so check animation
separately when judging history lag.

`--horizon` previews a distant Earth surface beyond the local 6 km range.
It is an experimental display approximation. Review the join to native
water, mountains and vegetation at altitude. Use a separate local native
pass for `--hits`, which excludes both reconstruction and horizon display.

Use the weather replay to inspect a climb through the cloud deck. Compare
a clear sky and an overcast one on the same native rays. The coast replay
holds the view direction fixed through a descent. Compare its local cut
with the optional horizon and a longer native range.

```sh
./eval visual --fresh --hits --replay renderer/tests/earth_weather/frames.jsonl --cloud-coverage 0 --overcast 0
./eval visual --fresh --hits --replay renderer/tests/earth_weather/frames.jsonl --cloud-coverage 0.8 --overcast 0.85
./eval visual --fresh --replay renderer/tests/earth_cloud_flight/frames.jsonl
./eval visual --fresh --horizon --replay renderer/tests/earth_coast/frames.jsonl
./eval visual --fresh --far 10000 --hits --replay renderer/tests/earth_coast/frames.jsonl
```

For the local Earth renderer, `--weather rain`, `clear`, `dynamic` or
`convective` runs the weather simulation and freezes two consecutive
snapshots. A region and seed determine the simulation window. The
initial clock reads noon. Use an even `--weather-age` in seconds before
the first snapshot, and `--weather-phase` between 0 and 1 to interpolate
over the next two seconds. Defaults are 148 and 0.5. A replay inherits
the recorded values. Use `--weather off` to return to the procedural sky.

```sh
./eval visual --fresh --hits --weather rain --weather-age 2 --replay renderer/tests/earth_weather/frames.jsonl
./eval visual --fresh --hits --weather rain --weather-age 148 --replay renderer/tests/earth_weather/frames.jsonl
```

Check `native.forecast` in each row for both times, world origin, cloud
layer, wet-cell counts and peak rates. A rain regime can still be dry
during startup. These captures exercise the render path with an evolving
atmosphere held at a fixed age. They cannot establish live solver cost
or continuity across window shifts.

For an error breakdown by distance, use the gallery from the coast run
with `--far 10000 --hits` as the reference. Replace `RUN` with its run ID.

```sh
./eval visual --far 6000 --horizon --replay output/engine/eval/visual-RUN/gallery/frames.jsonl
```

The extended hit capture stores compressed range and material classes
for each reference pixel. Inspect `native_range_m` in `comparison.json`
for water, plants and ground, including edits. A positive bias means
the preview is brighter in that channel. The distance estimate uses
the centre of the first occupied cell. It excludes the 12.5 cm on
either side of the aperture and all rays with no contact. Whole-frame
error includes sky past the end of the reference, where the preview
can legitimately show distant terrain. Hit hashes are compared only
for matched ranges.

## Streaming during flight

`./eval perf --workload stream` flies three 360-frame camera routes at
1/30 simulated second per frame. Sound crosses wooded hills at 240 m/s,
Saddle makes a banked return at 220 m/s and Dash starts at 3,000 m at
425 m/s. The frame clock fixes the distance traveled. A slow render
gives the worker more real time to prepare data per simulated metre.
To inspect the cameras, run `./eval visual --fresh --hits --replay
renderer/tests/earth_stream/frames.jsonl`. These fixed views also
support shallow approach angles and climbs. The random survey keeps
its downward looking fan and clearance filters.

Use `./eval perf --workload sonic` to repeat the stream starting poses at
1,000 m/s for 120 frames at 30 simulated Hz. This stresses the publisher and
camera, without a physical aircraft. At 33.33 m per frame the normal
32 m history limit forces full frames. On this route `--sampling default`
checks for 120 fresh frame seeds and zero history reuse on each build.
On `sonic40`, desktop defaults must actually interleave. A temporal2 benchmark with no
interleaved frames fails validation. Use `--workload sonic40` to run the
same four seconds at 40 simulated Hz (25 m steps). The fixed 30-frame
warmup excludes different distances. Neither workload paces to wall time.

For the experimental 48 m history limit, run
`./eval perf --workload sonic --width 1920 --sampling temporal2 --wide-history`
with and without `--meadow`. Both use worktree shaders. The wider history
flag only changes the coarse motion test. Reprojection still checks depth
and local color. To inspect the 33.33 m steps, capture
`./eval visual --shaders --sampling reference16 --replay renderer/tests/earth_sonic/frames.jsonl`.
Replay that gallery's frames.jsonl with `--shaders`, then with
`--sampling temporal2 --wide-history` and optionally `--meadow`.
The report keeps steps above 32 m and up to 48 m separate from the
ordinary motion metric. These are two synthetic passes from the earth_pass
fixture's Sound and Saddle poses, separate from the timed flight.

For adjacent poses, capture `renderer/tests/earth_pass/frames.jsonl`
with `./eval visual --sampling reference4 --replay` followed by the
manifest path. Replay the resulting gallery's `frames.jsonl` with
`--sampling native`, `--sampling temporal1` and `--sampling temporal2`. The 1080p fixture has
twelve consecutive frames per route and eleven change comparisons per
group. It is a short view of aliasing and contrast through a turn.

These routes measure rendering and local terrain publication. Flight
dynamics, ground clearance and a live weather solver need separate checks.

The summary includes the three intervals immediately following each
measured publication in `publication_intervals`. The interval recorded at
the start of the publication frame belongs to earlier work. Adjacent
windows can overlap and each interval counts once in the aggregate.
Compare the worst interval in these windows with the rest of the run.
An overlap by itself does not establish which operation caused a hitch.
The native report retains up to 64 shifts, indexed from zero, with
packet sizes, expanded tile counts and CPU time in the update call.
The run fails if fewer than two shifts per route reach the measured tail.

## Comparing builds

Save a known-good release executable before editing. Use a separate file
so Cargo can replace the current build.

```sh
mkdir -p output/engine
cp target/release/frontier output/engine/baseline
./eval perf --baseline output/engine/baseline
```

The same option works with regression and release. Paired flights alternate
order across routes and check camera, GPU, native voxel settings and sample
counts. A route whose p95 increases by more than 10% returns a failure.
Override with `--max-p95-increase 15` if appropriate. Treat a failure as a
reason to repeat under controlled load. Changed landscapes alter GPU work.
Without a baseline, results are descriptive. Frame times include presentation.
Find raw reports and `summary.json` under `output/engine/eval/perf-*/`.
No benchmark timings are reused.

To compare computers, use the same checkout, mode, workload, width
and sampling. Keep a copy of `summary.json` from each machine. Start
with `./eval perf --width 1920 --workload stream`, then repeat for
`terrain` and `motion`. Check the CPU model when available, graphics
adapter and driver, appearance version, generator source version, active
buffers and nearby window. The window can shrink under memory pressure.
Reports count intervals strictly above 1/30 and 1/60 second separately.
For a same-machine paired run use `--baseline`. Comparing independent
host reports includes CPU, memory, power and presentation differences.

`./eval visual --seed 71 --count 24` changes the sample. Reuse requires a
completed gallery, matching executable, capture scripts, machine, kernel,
GPU device identifiers, Vulkan manifests, selected environment and
options, and intact output hashes. Use `--fresh` after driver or Python
environment changes. The visual cache is a review convenience. For exact
camera comparisons after a terrain change, use the saved `frames.jsonl`
with `./eval visual --replay`. New surveys default to Earth and
replays inherit their world. Keep timing separate from capture.

### Standing edits and their light

`./eval visual --replay renderer/tests/earth_garden/frames.jsonl --fresh`
selects a visible tree near the glade in the Earth motion fixture. Only
replays with `"destruction": "garden-v1"` use the request as a grove anchor.
The record saves the actual eye in metres and root in native field cells.
In one world the survey cuts the trunk partway, fells it, places a stone
wall, digs a pit, flies 16 km away, returns, then restores the untouched
snapshot. Detached cells leave the standing world. The survey has no debris
simulation or save writes.

Each capture waits up to 20 seconds for the normal edit-light worker.
The native run automatically audits hits and requires identical hits, RGB
and edit-light data on return and undo. Inspect `native.garden` in each
record for released cell counts, uploaded light fingerprints and the
number of changed RGB pixels with identical solid first hits. These
receiver changes can include postprocessing. Review the PNGs for physical
plausibility. Re-run from this fixture if a generator change moves the
tree, since paired galleries require identical cameras.

For display quality, capture this same fixture with `--shaders --sampling reference64`
and replay that gallery with `--meadow --sampling adaptive --metrics-only`.
These runs still check the edits, lighting and exact RGB restoration.
Only the native run checks individual hit records.

If the project volume has limited space, set `EVAL_REPLAY_TMPDIR` to
an existing local scratch directory for `./eval visual --metrics-only`.
Temporary PNGs are removed after comparison. The reference and compact
measurements stay in their usual locations. The scratch volume still
needs at least 1 GiB free in addition to the images.

## Scheduling and maintenance

The runner holds `output/engine/serial.lock` across all stages. Direct
flyover, range and Highlands checks share the lock. Raw Cargo invocations
and unrelated manual launches can bypass it. Rust test cases run serially.
Keep Cargo's target directory between edits. Test builds share the release
profile with the existing CPU checks, including the renderer test-only
optimization override. The measured game always uses ordinary release flags.

On 6.8, Frontier CI runs the Python suite, launcher check and Earth tests.
Main, the original Frontier branch and manual runs keep broader validation.
Historical documents may refer to retired adaptive, NAADF, Phase A, LOD,
prototype, issue 74 or classifier scripts. Read the original versions at
`7605b2167c355f9e5dc040e48f0891b1c92160fe`, for example with
`git show 7605b216:frontier/tools/earth_probe.py`. Their experimental
measurements remain historical. Check the generator and render appearance
versions in new reports before attributing a change to performance.

### Unified visibility study

The fixed native-volume experiment runs inside the worktree engine build.
Keep its component measurements separate from flight performance.

```sh
./eval quick unified
./eval visual --unified
./eval visual --unified --shaders
./eval perf --unified --shaders
```

Visual and perf use the same 12 × 4 × 12 metre section of the Earth flower
field, seed 3744885251, at the native 6.25 cm pitch. Add `--shaders` for the
hardware Vulkan candidate alongside the CPU reference. Omit it for CPU
only. This fixed workload takes no other flags. It does not replace the
ordinary survey or change the interactive renderer. Visual writes enlarged
crops in a self-contained `index.html`, raw PNGs and measurements in
`study.json`. The crop sizes deliberately keep the visible patch inside
the volume as the camera climbs. The 74 m pose is the original centre crop
of the 720p diagnostic. The others track the patch. Lighting is frozen per
face with a local shadow ray. The study omits weather, fluids, atmospheric
transport, vehicle transforms and streaming.

The accelerated CPU pass must agree with the unaccelerated display codes.
The raw GPU candidate is checked against that reference. Overflow or more
than one code of error in the paired crops fails the hardware visual check.
A one-code tolerance is a numerical regression criterion only. It cannot
certify identical display output.

Perf reports wall-clock times of 30 moving crops after five warmups per
configuration. Each GPU interval includes uniform update, submission and
a synchronous wait. Readback is separate. CPU intervals include output
allocation and thread startup. Source generation and shade preparation are
separate. Vertical prefix-table figures use one million prebuilt queries
per footprint, in nanoseconds per query. These apply to a vertical
orthographic camera with axis-aligned footprints.

The `sweep` section compiles the visibility comparisons that can change
during a fixed translation. Visual checks both endpoints and ten
intermediate poses against independent uncached evaluations. The short
rises and 3 cm slide must complete. Longer moves can report rejection
when the cache cannot fit the crop or the work budget. Perf reports
build and upload separately from the cached and direct GPU timings.
Each timing array lists median, p95 and maximum milliseconds.

### Vertical meadow stability

Run the controls first. Substitute the printed visual IDs for RISE and
DRIFT. Replaying their output pairs the same poses and writes per-frame
metrics to `comparison.json`.

```sh
./eval visual --shaders --sampling reference16 --replay renderer/tests/earth_meadow_rise/frames.jsonl
./eval visual --meadow --sampling adaptive --replay output/engine/eval/visual-RISE/gallery/frames.jsonl
./eval visual --meadow --sampling native --replay renderer/tests/earth_meadow_drift/frames.jsonl
./eval visual --meadow --sampling adaptive --replay output/engine/eval/visual-DRIFT/gallery/frames.jsonl
```

To check drift **accuracy**, repeat the RISE commands with the drift
manifest and the resulting reference ID. The single-ray drift control isolates
changes from a nearly fixed viewpoint. It can alias badly. Use
`green_current` for mean absolute change of G − (R+B)/2 in the central
crop, `green_motion` for error in those changes and `green_error` for
frame error against the paired capture. All are in display levels.
Check edge contrast and strong edge errors alongside temporal statistics.
[The AA study](docs/history/AA_68.md#vertical-meadow-stability) gives the slot ranges
that exclude camera cuts and initialization.

To check the adaptive sampler in both directions near its secondary
ray cutoff, capture the gate control and replay the resulting gallery.

```sh
./eval visual --shaders --sampling reference16 --replay renderer/tests/earth_meadow_gate/frames.jsonl
./eval visual --meadow --sampling adaptive --metrics-only --replay output/engine/eval/visual-GATE/gallery/frames.jsonl
```

The camera revisits 53, 58, 61.75 and 62.75 m nominal clearances at
1280 × 720. Compare slots 8–11, 16–19, 24–27 and 32–35 with 68–71,
60–63, 52–55 and 44–47 respectively. These are the last four frames
of each hold. Within each hold the camera rises 0.2 mm per step to keep the
moving sampler active. The actual footprint depends on depth
and viewing angle. This test isolates short holds and history dependence.
For the 216-frame continuous 720p flight, substitute
`renderer/tests/earth_meadow_climb/frames.jsonl` in the control command,
then replay its printed gallery ID. Inspect slots 78–137 near 74 m as
well as the faster approach and departure. This is the camera trajectory
from the published flower ascent, with 30 poses per second.

On straight vertical ascents looking down at a fixed angle,
`ascent_streak_pp` measures excess directional contrast in percentage
points. It samples four strips on the axes through the projected vertical vanishing point.
For each image the score is 100 × (across − along) / (across + along)
using summed absolute luma differences across and along the motion.
The reported score subtracts the reference score. A positive value is
consistent with streaks in the direction of travel. Isotropic blur can
also yield zero, so check edge contrast and colour error alongside this
score. Compare continuous steps separately from jumps between heights.

`--metrics-only` requires a complete reference gallery from `./eval visual`.
It runs a fresh replay, checks the frame set and saves `comparison.json`,
`frames.jsonl`, `run.json` and `source.json` under `output/engine/eval/metrics-*`.
The candidate images occupy temporary disk space during the comparison.
Omit this flag to retain images for inspection or reuse as a reference.

### Fixed four-scene reconstruction test

The `earth_reconstruction` camera manifest has four consecutive 32-frame
clips at 1280 × 720, each on a different seed. The clips cover the slow
part of the 74 m flower ascent, a walk with a turn and reversal, a low
bank over trees and water, and a fast island approach. Each seed starts
with cold history. Keep all 128 frames and compare 124 adjacent pairs.
The longer `earth_meadow_climb` remains a separate check for sustained
motion before, during and after the slow section.

Capture the 8 × 8 native reference once. Use the path printed by the
first command in place of `visual-RUN` for every candidate.

```sh
./eval visual --shaders --sampling reference64 --replay renderer/tests/earth_reconstruction/frames.jsonl
./eval visual --meadow --sampling adaptive --metrics-only --replay output/engine/eval/visual-RUN/gallery/frames.jsonl
```

See the [64-sample results](docs/history/AA_68.md#development-default-and-64-sample-measurements)
for measured errors, retained changes and timing comparisons.

For a convergence check, capture `renderer/tests/earth_reconstruction_convergence/frames.jsonl`
with `--shaders --sampling reference256`. Replay that gallery with
`--shaders --sampling reference16 --metrics-only` and then
`--shaders --sampling reference64 --metrics-only`. These four images
test spatial quadrature alone. They start cold and cannot measure flicker.

Reuse that gallery while the native renderer, content and lighting stay
fixed. Regenerate if they change. The reference is a finite sample
estimate and can itself alias. Score original lossless images before
video compression. Each slot in `comparison.json` has `rgb_mse` over
pixels and channels, `luma_mse` over Pillow L codes, and `gradient_mse`
over horizontal and vertical neighbour differences of the signed luma
error. With e(t) = replay luma − reference luma at each screen pixel,
`temporal_mse` averages (e(t) − e(t−1))². This includes errors in
motion, visibility and lighting. It does not measure flicker in
isolation. Camera cuts have no temporal score. Steps over 32 m up to
48 m use `fast_temporal_mse` separately. All MSEs are in squared
8-bit code units. Compare each seed, edge contrast and the timing
routes alongside the pooled means to detect excessive smoothing.

`luma_bias` is the signed mean replay minus reference luma. To separate
broader shading errors from lost texture, `block_luma_mse` scores the
mean signed error of each fixed 8 × 8 block, squared and weighted by
its pixel count. Subtracting it from `luma_mse` gives the mean squared
residual within blocks. A shifted edge can affect both measurements.

Both the first 32 frames of this fixture and the 216-frame climb also
score two fixed rectangles in the original 1280 × 720 PNGs. The
`meadow_2x` view covers x 640–1119 and y 180–539. The smaller
`meadow_sparse` view below the tree covers x 1000–1119 and y 440–535.
Each records RGB, gradient and temporal errors as well as the change
in excess green G − (R + B) / 2. For the latter, subtract the reference
change from the replay change at the same pixel. `green_change_mse`
is the mean square of this residual. `green_outliers` is the fraction
of pixels where its magnitude exceeds 32 code values. These crops
follow the screen, so compare them at the same frame indices. The
last 24 frames of the short climb correspond to frames 96–119 on the
long climb, with different amounts of prior history.

Time the overhead view separately from capture with
`./eval perf --workload meadow --meadow --sampling adaptive`. This
uses the same seed, 85° downward pitch and 60° vertical field of view.
The interactive forward flight descends at 0.75 m/s along the view
direction for 120 frames with a 1/30 s simulation step. Use this to
measure cost around 74 m clearance. Use the ascending visual replays
for image and motion scores. The `terrain` workload still measures the
much shallower near-ground view among the flowers.

### Independent flights and workgroup edges

After choosing a candidate on the four scenes, replay the four extra
worlds in `earth_reconstruction_holdout`. Each flight has twelve 720p
poses. The four cuts including the first frame start cold, leaving 44
valid changes. The seeds and poses are checked in. Keep this set out
of tuning, and record any later use for tuning before calling it an
independent check.

```sh
./eval visual --shaders --sampling reference16 --replay renderer/tests/earth_reconstruction_holdout/frames.jsonl
./eval visual --meadow --sampling adaptive --metrics-only --replay output/engine/eval/visual-HOLDOUT/gallery/frames.jsonl
```

For a change that should leave the image identical, save a control
before editing the shader. Replay it after the change, then check all
17 slots for zero error. The 643 × 361 output has incomplete workgroups
on the right and bottom, and the camera walks, stops and resumes.
Repeat with `--shaders` in place of `--meadow` in both commands to
exercise Adaptive with native vegetation.

```sh
./eval visual --meadow --sampling adaptive --replay renderer/tests/earth_sampling_edges/frames.jsonl
./eval visual --meadow --sampling adaptive --metrics-only --replay output/engine/eval/visual-EDGES/gallery/frames.jsonl
```

Use the gallery paths printed by the first commands in place of
`visual-HOLDOUT` and `visual-EDGES`. For the measured changes and
tradeoffs see [the results](docs/history/AA_68.md#adaptive-reconstruction-and-meadow-lighting).

### Pitch and subpixel motion

The `earth_reconstruction_pitch` replay isolates pure rotation. Each
18-pose group starts with a reset view, then a starting pose and 16
pitch increments. All nine sweeps land at the same 81° downward view.
The intended displacement at screen centre increases from 0.5 to 4.5
pixels per frame in half-pixel steps. For focal length f = 180√3
pixels, the angular increment is atan(displacement / f).

```sh
./eval visual --shaders --sampling reference16 --replay renderer/tests/earth_reconstruction_pitch/frames.jsonl
./eval visual --meadow --sampling adaptive --metrics-only --replay output/engine/eval/visual-PITCH/gallery/frames.jsonl
```

Use the first gallery ID for `visual-PITCH`. In `comparison.json`,
inspect `centre_detail` at slots 17, 35, 53, 71, 89, 107, 125, 143
and 161 for matched endpoints. This square has radius floor(min(width,
height) / 12) pixels and side length twice that, giving 60 × 60 here.
It reports RGB and gradient MSE and the reference and replay edge
contrast. Compare the changes in all three measures. A noisy image
can have more contrast than the reference. The rays entering history
and terrain in previous frames still differ between sweeps.
