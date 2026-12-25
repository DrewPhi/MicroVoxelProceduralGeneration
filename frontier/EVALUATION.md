# Evaluate Frontier 6.8

Work in `frontier/`. Use Linux, the pinned Rust toolchain, Python 3.10+,
NumPy and Pillow. Visuals require Vulkan. Flights also need a display.
Use `./eval quick`, `./eval visual` and `./eval perf` during development.
Reserve `./eval regression` and `./eval release` for major milestones.

| Command | Work |
| --- | --- |
| `./eval` or `./eval quick` | Select CPU checks from changes since HEAD, including new files. Clean trees run five Earth checks. Markdown-only changes skip tests. |
| `./eval quick earth tools` | Run the native Earth integration tests and Python tool tests explicitly. |
| `./eval visual` | Capture 12 native 640×360 Earth views in one game process, with a gallery and contact sheet. |
| `./eval perf` | Time three fresh 120-frame Earth flights, with 30 warmup frames per flight. |
| `./eval regression` | Run Python and engine CPU checks followed by three 240-frame flights. |
| `./eval release` | Run regression CPU checks once, verify interactive Highlands including reload and destruction, then run three 3,031-frame Earth flights. |

Quick selection is a filename heuristic. Explicit areas override it.
Choose any combination of `earth`, `flora`, `water`, `destruction`, `aircraft`,
`renderer`, `physics`, `runtime`, `reference`, `launcher`, `parity` and `tools`. For example, use
`./eval quick water destruction` after changing a shared contact solver.
Shared dependencies or launcher edits trigger broader checks. The quick
renderer filters exercise CPU fixtures and parse the current shader source.
GPU correctness and game feel still need separate evaluation.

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

### Display experiments

Native sampling is the default. For the local Earth renderer, visual and
perf accept `--sampling temporal1`, `--sampling temporal2` and
`--sampling temporal3`. Temporal1 casts a new ray in every pixel every
frame. A four-position subpixel cycle and reprojected history reduce
aliasing. Temporal2 and temporal3 rotate through one pixel per 2×2 or
3×3 group during motion. Each mode uses a full frame on reset. Compare
a motion replay with `./eval visual --sampling reference4` or
`--sampling reference16` at the same poses. Those visual-only modes average
a fixed 2×2 or 4×4 grid of subpixel rays. Review the gallery's edge contrast,
error and change between adjacent poses alongside the images. A small
mean error can hide missing branches, trails and shimmer.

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
The run automatically audits native hits and requires identical hits, RGB
and edit-light data on return and undo. Inspect `native.garden` in each
record for released cell counts, uploaded light fingerprints and the
number of changed RGB pixels with identical solid first hits. These
receiver changes can include postprocessing. Review the PNGs for physical
plausibility. Re-run from this fixture if a generator change moves the
tree, since paired galleries require identical cameras.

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
