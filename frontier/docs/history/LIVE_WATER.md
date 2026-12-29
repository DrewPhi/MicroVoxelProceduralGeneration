> **Historical record.** For 6.8 development follow the [current guides](../../DOCUMENTATION.md). Commands and priorities below belong to this snapshot.

# Local native voxel water

The default native Eroded renderer uses voxel bed intersections, water
attenuation, surface reflection and underwater refraction. Footsteps,
falling objects, wind and flow disturb an 8 m × 8 m patch of native
6.25 cm columns. A fixed 120 Hz solver accumulates pressure-driven flux
across the faces of neighboring wet columns. Each committed transfer
removes a whole water voxel from the donor and adds one to the receiver.
Crests and troughs change the occupied cells, including vertical voxel
faces at the front of each ripple. Primary rays, underwater rays and
gameplay use those same occupied cells.

The source columns load on a worker. The render thread uploads the signed
occupancy changes in a 16 KiB buffer with conservative bounds. Terrain
tiles keep their existing revisions. The motion patch covers active
surface disturbances. Calm and distant water use the generated stage,
and explicitly edited areas keep the separate voxel-flow simulation.
Use `FRONTIER_WATER_PHYSICAL=0` to run the previous optical ripples for
comparison. [Pond launch and controls](VISUAL_PREVIEW.md#wading-and-swimming)

Steeper connected reaches in the Eroded world can form bedrock drops,
pinched upstream banks and wider downstream pools. The same integer column
stages set the resting wet surface in gameplay and rendering. The
watershed supplies the current, which advects the local wave field.
Waterfalls follow the underlying voxel bed. Background lighting and
refraction react to the moving surfaces using the voxel faces.

## Physical waterfalls

The native Eroded viewer opens the steep spillway in the canonical water
columns. The river above and pool below keep their generated levels. The
rock bed stays in place. Terrain rays, secondary optical rays and collision
queries see the same opening, so a dry ray through the stream can hit
the rock or pass through an alcove. No static water curtain fills the gap.
The seed-19 hardware check traced 1,058 sampled primary and optical rays
through the removed curtain. The alcove kept the same solid floor and ceiling.

The upstream river supplies its surveyed water level at open native faces.
The pressure difference across each face determines the admitted discharge.
Moving water over the rock stores integer depth in
active 6.25 cm columns and momentum across their faces. Each transfer
moves whole water cells. Exposed faces of those cells form the visible
fall. Whole-cell parcels with swept 3D collisions carry flow across drops
where the bed cannot support it. The lower pool receives water from both
paths. Its boundary passes water downstream and its near-surface solver
reacts to impacts by moving actual water voxels.

Inlet flux uses the upstream and receiving surface levels. A drop requires
a step in the rock bed, so a deep inlet over a continuous bed feeds the
center of the chute. Each supported transfer accounts for the amount the
donor falls and the receiver rises in the same tick. This suppresses the
alternating tall columns previously seen near the pool. Pool impacts are
grouped around real wet landing cells, and nearby wind probes leave the
active impact patch resident while the falls continue feeding it. The lower
pool seeds connected backwater from its locally surveyed heads. A supported
outlet can also supply an adjacent trough through its open face.

Supported moving water publishes integer occupied intervals. The native
renderer tests the closest occupied moving span against the first terrain
or resting-water hit. Both surfaces use the same reflection, lighting and
refraction code. Secondary optical rays see the published spans and the
pool together. The index can skip an empty block or a segment certified
inside every water column of a block. The same supported intervals supply
player immersion and wading.

Generated water stage provides the upper and lower boundary geometry. The
local reservoirs track storage and discharge while a reach is active.
Local discovery and bed sampling run on a worker. A reach uses an integer
depth per occupied column. Up to 3,072 detached parcels are shared among a
maximum of five reaches. The first allocation rotates every simulation tick. The fixed camera can
refresh native terrain visibility in just the projected area of the old
and new ripple positions. A moving camera still updates visibility across
the frame.

A physical reach can remain active independently of the camera. Set
`FRONTIER_WATER_ANCHORS=1850.48,151.05,3660.75` for the seed 19 spillway.
Adding `FRONTIER_WATER_SAVE=output/seed19-water.bin` creates a fixed session
and stores its supported columns, face transport, clock and airborne water.
Its beds are initialized synchronously. Intersecting edits rebuild the
affected bed before the next tick. Use a matching terrain and source list
when resuming. The [6.3 review](STATUS_6_3.md) includes a tested launch example.

`FRONTIER_WATER_VOXELS=0` exposes the dry bed for diagnostics and
`FRONTIER_WATERFALL_SPRAY=1` selects the earlier sparse falling water.
`FRONTIER_SPILLWAY_DISCHARGE` optionally caps upstream supply in
cubic metres per second for diagnostics. The CLI reports supplied, supported, stored,
airborne and exported whole units. `initial_backwater` counts the resting
pool water connected to the exposed bed below its stage. `inflow` and
`pool_imported` track the two external boundaries separately. At seed 19
the pool receives falling water within ten simulated seconds. At 15 seconds
the regression verifies water on all 12
sampled center sections, an isolated crest of two cells with four connected
neighbors, and active pool impacts. The same test checks all packed water
intervals and their block bounds against the solver's occupied cells. The
partial dam test closes 206 of 529 upstream inlet faces.

After 20 simulated seconds on seed 19, the central half of the channel had
an inlet step of 1 voxel at the median and 3 voxels at p95 across 250
connected faces. The outlet measured 1 voxel at both percentiles across
251 faces. Seed 40961 also supplied an active reach and balanced its
whole-cell ledger through 450 simulation steps.

For a fixed-camera visibility comparison, toggle
`FRONTIER_WATER_LOCAL_REPAIR=0` to refresh the whole view whenever a ripple
moves. The narrower path uses the same exact ray solver over the projected
bounds of the changed water. The local column cache also reuses first hits
that end before those bounds. Rays through edited terrain keep their
clearance proofs wherever the native wave volume is disjoint.

To view the seed-19 falls from the bank, run from `frontier/`.

```sh
./run.sh --seed 19 --eye 1848,151.8,3659 --target 1855,147.5,3655
```

For a closer view of the pool impacts, start just below the falls and
give the flow about 10 to 15 seconds to reach the pool.

```sh
./run.sh --seed 19 --eye 1860,143.5,3668 --target 1855.5,141.9,3662.4 \
  --fov-y 63 --width 1280 --height 720
```

To see the upstream approach from above the crest, run the same seed with
the following pose.

```sh
./run.sh --seed 19 --eye 1840.64,161.9,3646.2 --target 1849.3,153.2,3655.2 \
  --width 1280 --height 720
```

In a fixed 720p comparison on the Radeon 760M with MSAA 1, weather off
and NAADF off, the shared optical path took 81.77 ms GPU p95 at the crest
and 34.29 ms at the pool. The previous separately shaded water took 63.13
and 15.99 ms, respectively. Presented p50/p95 for the updated path was
35.27/106.83 ms at the crest and 16.16/109.93 ms at the pool. The cost of
tracing and shading the dense fall still spikes at close range.

The earlier rasterized spillway measured 8.73 ms GPU p95 and 17.21 ms presented
p95 in the 720p fixed close view on the Radeon 760M. The 21-second run
recorded 2,016 GPU samples and 2,148 presented intervals. At the pool
close-up, GPU p95 was 9.03 ms and presented p95 was 17.58 ms. The pool
close-up recorded 5,597 displaced pool columns on the final frame.

The dense-flow performance fixture uses this angle, 6 km terrain visibility,
and a 30-second capture window. Benchmark with single-sample rendering and a
fixed view. The waterfall and its ripples continue evolving in this view.

```sh
./run.sh --preset eroded --module-flora --seed 19 \
  --eye 1848,151.8,3659 --target 1855,147.5,3655 --width 1920 --height 1080 \
  --capture-far 6000 --msaa 1 --naadf off --weather off --benchmark-input-lock \
  --uncapped --warmup 230 --frames 1400 --route static --route-clock frame \
  --seconds 30 --report /tmp/frontier-dense-waterfall.json
```

In the earlier dense-flow build, Radeon 760M (Vulkan) 1080p fixed-view GPU p95 fell from 82.83 ms
with only the ripple rectangle refresh to 18.40 ms with per-ray reuse.
Native repair p95 fell from 74.83 ms to 0.74 ms. Presented p95 fell from
115.98 ms to 29.85 ms. The two runs recorded 634 and 1,108 GPU samples.
Their final attached volumes were 237,019 and 231,272 native cells.
These are whole-application GPU timings with weather and NAADF disabled.

At 720p a 31-second fixed view reached 239,297 attached cells with a GPU
p95 of 12.34 ms and a presented p95 of 21.04 ms. A 31-second approach
at 0.1 m/s reached 239,235 attached cells. Its GPU p95 was 45.22 ms and
presented p95 was 71.63 ms. Changing the camera still triggers full
exact terrain visibility even when the same spillway remains active.
The unsplit traversal on the same approach measured 51.49 ms GPU p95
and 74.42 ms presented p95, so the default split traversal stays enabled.

Before adding the connected flow, the close seed-19 angle above was benchmarked at 1920 × 1080 with a
6 km view distance, weather off, and 1× sampling on the Radeon 760M.
The median GPU p95 from two runs per version was 56.79 ms with the old
curtain and 14.25 ms with the physical waterfall. Presented p95 was
59.79 ms and 17.17 ms respectively. Each run recorded 149 presented
intervals, with 110 old and 149 new GPU timestamps. The new runs
ended with about 2,790 moving voxels. This is a close-up comparison where the
old curtain covered a large part of the view.

With the previous static curtain and sparse airborne spray, the camera
under the seed-19 falls on the Radeon 760M at 1920 × 1080 showed the
following. In that older benchmark,
two alternating runs per setting yielded a median GPU p95 of 21.40 ms
disabled and 21.46 ms enabled. Median present p95 was 23.91 ms and 23.93 ms.
Each run recorded 114 frame intervals and 83 GPU timestamps. Enabled runs
recorded 1,044 supplied, 199 airborne and 845 returned voxels. This test
measures the complete rendering path at a fixed waterfall view.

## Physical ripple performance

The seed-83 wading benchmark ran at 1920 × 1080 on the Radeon 760M
using Vulkan. Two runs per mode in `0, 1, 1, 0` order yielded 117 GPU
timestamps and 158 presented intervals per run. The table uses the
median of the two p95 measurements in each mode. The native solver
averaged approximately 1.2 ms per rendered frame on the CPU (including
frames with zero transfers), with 1,285 and 1,617 whole-cell transfers in
the two runs. Both modes ended at the same measured immersion depth.

| Ripple mode | GPU p95 | Presented p95 |
| --- | ---: | ---: |
| Previous optical field | 26.93 ms | 29.12 ms |
| Native voxel occupancy | 26.72 ms | 28.80 ms |

The dry woodland control (seed 1601932663) produced byte-identical
captures in four runs and recorded zero solver work in each run.
For the moving pond, the Radeon matched an independent CPU DDA on all
70 sampled primary and underwater rays, with a maximum depth difference
of 0.003 mm.

Run from `frontier/` with a release build. Repeat the command with
`FRONTIER_WATER_PHYSICAL=0` and a different report path for the control.

```sh
FRONTIER_WATER_PHYSICAL=1 ./target/release/frontier --preset eroded --module-flora \
  --seed 83 --eye -10991.5,103.25,-28155.93 --target -11014,103,-28155.93 \
  --width 1920 --height 1080 --capture-far 6000 --msaa 1 --naadf off --weather off \
  --benchmark-input-lock --uncapped --warmup 36 --frames 195 --route walk-stop-resume \
  --route-clock frame --route-speed 2.3 --seconds 32 --report /tmp/frontier-wading.json
```

## Earlier optical benchmarks

On the Radeon 760M, two 1080p runs at each seed-83 pond pose used the
6 km native renderer, 1× sampling, and the procedural sky. Each run measured
104 post-warmup frame intervals and 76 GPU timestamps. Times are the median
of the two run p95 values, in milliseconds. The dry woodland control used
seed 1601932663. The wading route had the same input speed and camera origin.
Water drag changes the distance traveled on that route.

| View | GPU p95 old → new | Presented p95 old → new |
| --- | ---: | ---: |
| Dry woodland | 19.66 → 19.64 | 23.26 → 23.57 |
| Pond from shore | 4.45 → 9.95 | 7.33 → 13.17 |
| Submerged at a fixed pose | 4.70 → 15.08 | 7.32 → 18.19 |
| Walk into the pond | 22.51 → 26.18 | 25.53 → 29.61 |

The optical rays skip segments using conservative bounds on the native bed
and the water surface. The interval skips reduced submerged GPU p95 from
34.19 ms in the initial implementation. The new native optics trace up to
9 m of liquid before fading to the deep-water color. Wind drives wave
packets and the downhill grade carries detail through the channel. The
nearby contact field uses conservative native bed and wet-interval bounds,
including edited columns. An independent CPU DDA matched all 1,514
sampled wet and dry secondary interfaces against the Radeon results.
The largest distance error was 0.667 mm.

A longer-range experiment follows light refracted through a falling
curtain to the opposite bank or downstream pool. Enable it with
`FRONTIER_WATER_TRANSMISSION=1`. At the seed-19 alcove the final release
measured 19.62 ms GPU p95 with the default optical ray and 44.06 ms with
the longer path. The seed-40961 alcove measured 18.55 ms with defaults.
These were 1920×1080 runs with 100 presented frames and 73 GPU timestamps
each. The default keeps the shorter path.
`FRONTIER_WATER_REFLECTIONS=1` enables the screen-space reflection
experiment. It only sees objects available in the current rendered view.

Run the independent CPU/GPU regressions for static and displaced native
water interfaces. The CPU tests also exercise volume balance, propagation
and a dry barrier over repeated steps.

```sh
cargo test --release --locked -p frontier-renderer --lib \
  river_and_excavated_water_interfaces_match_native_dda -- --ignored --nocapture
cargo test --release --locked -p frontier-renderer --lib \
  displaced_voxels_match_both_gpu_interfaces -- --ignored --nocapture
cargo test --release --locked -p frontier-renderer --lib voxel_waves::tests
```

The `--live-water`, `--water-demo`, and `--water-model` flags select the
dedicated experimental modes below. They keep their own simulation budgets,
ownership rules, and save formats. The original CA path uses `--water-model
ca`. Other modes include the supplied waterfall (`discrete`), fixed generated
river patch (`procedural`), and player-following water (`moving`).

## Original CA path

```sh
cargo build --release --locked
./run.sh \
  --preset seeded-world --seed 19 --water-demo \
  --water-save output/water-demo.save
```

The demo creates a two-chamber stone basin at the starting location. Its left chamber contains explicitly added water. At fluid tick 20 the central dam opens, and water transfers into the right chamber. Press G to open it earlier. Player editing defaults on in live-water mode: press left to preview, release quickly to pick up one voxel, or hold up to 900 ms to pick up a connected handful (at most two native voxels at the default 0.5 L cap). Right click places one owned voxel of the selected material; keys 1–6 select Grass/Soil/Stone/Wood/Sand/Snow. Inventory starts empty and holds 64 cells by default. One native cell is 0.244140625 L; tuning the hand volume below that still selects one cell and the HUD reports the grid minimum. Reach is 2 m and requires current native ownership. Opening a menu or losing focus cancels a pickup. Placement into water is currently rejected. Use `--player-edit off` for the explicit creative/debug left-remove/right-Stone path and P counted water additions. F toggles grounded movement/free flight. Each occupied cell renders as a complete 6.25 cm voxel, including partially filled cells; integer mass does not create a fractional-height water surface.

For a finite reproducible diagnostic use the same seed and source settings with `--water-demo --seconds 10 --capture-on-exit output/water-flow.png --report output/water-flow.json`. Physics ticks are fixed 0.1 seconds, with at most one tick per rendered frame and bounded wall-clock debt. Slow frames slow elapsed physics rather than issuing an unbounded catch-up loop. A demo's dam opening uses its saved tick, not wall time. GPU publication is asynchronous, so capture/report the published revision as well as the fluid tick when assessing visible flow. Live `--capture-on-exit` stops physics and waits for native publication before taking its final GPU image; measured frame statistics exclude that final settlement. A fixed activation schedule and edit sequence replay deterministically; camera/frame-dependent activation is part of that schedule.

`--water-save PATH` loads an existing save before the first renderer build and writes an atomic replacement on clean window exit or completion of a finite run. The FVWATER3 checkpoint contains source identity, terrain edits, finite inventory and action sequence, fluid schema/configuration, tick, integer masses, dry tombstones, dormant cells, loaded regions, awake/sleep counters, pending displacement, additions/removals and demo state. Old FVWATER2 checkpoints import with an empty inventory. Reducing the active radius on reload deactivates excess saved regions into dormant history before applying the new resident capacity. Reuse the same seed, recipe and terrain parameters; a mismatched source is rejected. Saves are authoritative state, separate from disposable terrain/appearance disk caches. Exit serialization and file synchronization happen after the rendering loop; abrupt process termination does not save recent work. Remove/use another save path to create a fresh demo.

Activation is bounded to 27 one-metre regions (110,592 native cells) around the player's feet, or around the nearby demo. At most two regions initialize each rendered frame. Every absent neighboring region is impermeable. Unloaded cells retain dormant mass; loading them resumes exchange without regenerating consumed water. The default history limit is 1,048,576 stored cells, including dry tombstones: reaching it pauses new activation and reports the condition, preserving history. Use `--water-history-cells N` (32,768 through 16,777,216, at least enough for the complete active cube) to increase the cap, including when reloading a checkpoint. Dormant cells currently cost roughly 40 bytes each in the core simulator, in addition to save serialization and renderer memory. `--water-active-radius 2` expands the cube to five metres (512,000 cells); this is an expert setting with substantially higher tick cost. The default radius 1 uses three metres (110,592 cells). This is an intentionally bounded local prototype, not unlimited persistent world streaming. Resident and dormant history can be inspected through the live-water JSON report and periodic console diagnostics.

Terrain solids and fluid state are separate. Placing stone preserves displaced mass in a pending store when no adjacent loaded space is available. Removing terrain wakes neighboring water. The canonical `World` and `WorldColumn` apply the same fluid occupancy overlay; dry overrides prevent static generation from refilling drained cells. Each tick batches visible occupancy changes into one world revision; mass changes with identical occupancy do not invalidate geometry. Native publication replaces changed metre roots rather than rebuilding the whole nearby volume. Root-level empty-space skip proofs that overlap the persistent edited-root bounding box use a conservative one-root fallback after edits, preventing an old air skip from hiding newly added water. Proofs disjoint from that box and exact block/leaf data remain valid. Existing experimental GPU-distance/height/beam modes do not provide the same dynamic safety contract.

The live driver requires the adaptive scene and NAADF enabled with following enabled and GPU root distance disabled. Dynamic edits must stay inside the resident native region for faithful presentation. Static distant appearance still derives from the immutable procedural water/terrain source; dormant edited cells outside native ownership remain authoritative in saves and CPU queries but do not yet have independent far-distance volumetric geometry. Do not interpret a distant static shoreline as a fluid-state rendering guarantee. This CA path has no swimming, transparency/refraction, pressure solver, rain/ocean reservoirs, erosion, accumulated watershed discharge or loading-order-independent elapsed physics.


## Research and implementation provenance

This is a greenfield integer implementation. [Heintz et al., The Game of Flow (2017)](https://downloads.hci.informatik.uni-wuerzburg.de/Heintz2017aa.pdf) motivates local conservative transfers, horizontal diffusion, gravity, and evaluating each face once. Its published GPU timings do not predict this CPU implementation's cost or this laptop's integrated renderer performance. We use fixed integer capacity, deterministic proposal/acceptance, explicit dormant state and displaced-mass bookkeeping. This is a game-oriented cellular automaton; it does not solve incompressible Navier–Stokes equations.

The source-free `cargo run -p frontier-world --release --example fluid_probe` reports bounded cell visits and conservation for an isolated box. Use the actual viewer's reports for combined physics, generation, publication and rendering costs. A sleeping box's median tick time is not an active-flow performance measurement.


## Physical solver research and current playtest

The original in-game CA path remains available. The optional whole-voxel
`discrete`, `procedural` and `moving` paths described below use pressure/momentum guided
quantized transfers and remain experimental. The separate
[CPU physical reference](../../research/nov16/PHYSICAL_WATER_M0.md) adds pressure,
velocity and geometric volume transport for offline numerical validation.
Its [acceptance status](../../research/nov16/PHYSICAL_WATER_M1_STATUS.md) records unresolved
dynamic energy/refinement gates, so it is not promoted into gameplay or a GPU
backend. The initial long still-water failure was corrected and retested. Accurate mass alone does not establish a correct liquid simulation.

The [November 16 checkpoint](../../research/nov16/README.md) covers player-edit controls,
the four audit fixes and optional representation experiments. The viewer's
input acceptance check is `python3 tools/player_edit_check.py --output
output/my-edit-check`; it drives only its own child window and verifies the saved
inventory/action ledger. Keep simulation saves when deleting disposable caches.

## Whole-voxel supplied waterfall demo

Select `--preset seeded-world --water-model discrete --water-save PATH` to use
binary native-voxel occupancy, pressure/momentum guided transfers and continuous
counted supply/outlet boundaries. This is a bounded 48 × 40 × 48 cell (3 × 2.5 ×
3 m) demonstration, with a raised supply shelf and a receiving basin with an
initial shallow pool. It is not procedural river activation or a validated
continuum solver. Region borders are sealed; digging the basin redirects water
within this region. Terrain pickup/placement also works outside it, where this
demo does not simulate water. Sources, outlets and boundary ports stay
protected. A solid placed into ordinary simulated water displaces its unit
along a connected wet path to the nearest free cell. A sealed full volume
rejects the edit without spending inventory. A wet placement stages one
bounded copy until the terrain and inventory transaction succeeds.

Simulation runs on a dedicated worker with one owned state and at most one
completed response. Terrain/inventory transactions are accepted only while the
state is local; an action during an unfinished step reports a retry message.
Every accepted edit changes the worker's solid state before the next step.
Occupancy and its dense GPU snapshot publish together; terrain rendering uses
a cached fluid-free source that changes only after terrain edits. Worker work
never clones or discards an authoritative simulation because a newer frame is
requested. Deferred simulation time is retained and saved. Slow workers can
reduce simulation speed; reported `simtime` is actual simulated time.

Discrete saves have an independent `FVDWATR1` envelope; existing CA `FVWATER2/3`
files are preserved and remain readable with `--water-model ca`. The discrete
checkpoint includes source identity, terrain edits, inventory counts/action
sequence, source/outlet metadata, binary occupancy, momentum, pressure, transfer
credits, source emission clock, simulated time and deferred time. Clean exit
drains the single pending step before the atomic save. Reusing a CA path for a
discrete run fails with a format diagnostic rather than converting it.
`wall_elapsed` and `wall_lag` disclose simulation slowdown relative to scheduling
wall time; they survive restart. No unbounded catch-up queue is created.

A click during an unfinished worker step queues one action for at most 500 ms.
Commit rechecks material/inventory sequence, native ownership, reach and player
body clearance. Moving more than 25 cm, changing heading, opening the menu or
teleporting cancels the queued action. Further clicks wait for that action.
After terrain edits, physics and new water GPU uploads wait for the native
renderer to publish the matching fluid-free solid source revision; previous
coherent occupancy remains visible while that source rebuilds.

## Fixed procedural river patch comparison

```sh
./run.sh --preset seeded-world --seed 19 --water-model procedural \
  --water-save output/procedural-water.save
```

This separate experimental mode finds a shallow bank on an existing generated
river near the requested start and positions the camera beside it. It creates
no stone basin and adds no water or source rate. One fixed, world-aligned 16³
native tile (1 m³) runs the detailed solver; six adjacent finite spatial tiles
provide prescribed-head open faces. It does **not** follow the camera, simulate
an entire river/lake, accumulate watershed discharge or implement regional rain.
The existing static procedural world continues outside these seven tiles.

Each tile's initial binary occupancy, solid mask and per-layer capacity come
from canonical columns, including terrain edits and dry fluid overrides.
Versioned reach identity uses the source version, drainage-node owner and path
segment. Revisit registration never regenerates initial water or repeats source
supply. Reservoir IDs are allocated from full spatial keys and persisted; hashes
are not used as authoritative identities. No discharge is inferred from river
width. Explicit regional source rates are supported by the accounting API but
are not configured by this runtime.

The detailed owner has a separate finite reservation bucket. Every accepted
whole-cell boundary transfer commits the local state and regional ownership
ledger together. External head updates use the neighboring tile's remaining
integer volume and stage table. Fully submerged tiles retain a sampled source
stage with a local cross-section approximation for changes; this is not a
whole-waterbody stage model. Coarse occupancy preserves its original binary
layout until volume changes, then removes highest cells or fills lowest free
cells deterministically. These coarse changes also update canonical queries and
the visible water snapshot, so exported detailed water is not counted twice.

Native pickup/placement works in the detailed tile, including reopening or
closing dry hydraulic faces. Wet placement rejects. Editing the six coarse
neighbor tiles reports that detailed activation is required; this fixed
comparison does not activate neighboring detailed tiles. Terrain outside this finite footprint follows
the normal inventory edit path. Source revision gates and the 500 ms input queue
also apply to this mode.

`FVPWATR1` saves contain terrain/inventory, the detailed tile's complete numerical
state, coarse geometry and volumes, ownership tokens, transfer serials, source
identity and elapsed/deferred time. Clean exit drains one pending worker result.
A failed paired step returns its owned state, pauses simulation with a diagnostic
and retains it for saving. The registry and coupled checkpoints must agree on
restore; saved solids must match the restored canonical terrain. CA and the
supplied waterfall retain their independent save formats.

Focused checks are `cargo test -p frontier-world procedural_water --lib` and
`cargo test -p frontier-renderer procedural_water_live --lib`. They cover exact
geometry/counting, generated lake stage seams, persistent finite ownership,
absence of implicit supply, failed-worker state retention, and clean worker/save
inventory continuation. This fixed comparison keeps its original tile active.
The moving mode below adds local player-following residency; distant edited
shoreline publication and complete inactive-region hydrology remain separate work.

## Moving connected native water

```sh
./run.sh --preset seeded-world --seed 19 --water-model moving \
  --water-river-rate 128 --naadf-radius 8 --width 1920 --height 1080 \
  --water-save output/moving-water.save
```

This comparison launch uses 1920×1080 and an 8 m NAADF radius (a 16 m cube).
The [moving-water validation](../../research/nov16/water-integration/README.md) includes
walking/turning/reload videos and measured frame times. Physics remains the 2 m
detailed window and 4 m local footprint below. Normal interactive NAADF defaults
remain at 64 m; omit the explicit radius to use that renderer setting. The 8 m
measurements do not establish performance at larger radii.

The moving mode keeps one connected 32³ detailed region (2 m per side) near the
player's feet. A complete ring of native 16³ tiles surrounds it, giving a 4 m
local footprint. Tile-aligned migration preserves overlapping cells, dormant
occupancy, momentum, pressure and globally owned face credits. Persistent tile
identity prevents camera movement or reload from regenerating drained water.
The camera follows the player's saved pose on reload. The fixed `procedural`
mode remains available as the smaller integration comparison.

A single regional ledger accounts for the active owner and every materialized
spatial tile. Ghost transfers reserve the actual adjacent wet/dry cell, carry
its momentum and commit its native state and regional count together. Dormant
fringe exchanges can trigger a bounded chain of adjacent water moves to a real
surface donor or a lower dry destination. These moves conserve complete cells,
permute momentum and cannot increase gravitational potential. This is an
explicit quasistatic physics LOD outside the detailed solver. Accepted native
boundary transfers can leave an unresolved vacancy when a donor path is unknown
or the work budget is exhausted. Pending routing preserves that state without
inventing donor cells or refill water. One shared query budget and a persistent
deduplicated pending queue bound this work. Native cells untouched by exchange
or routing retain their saved numerical state.

`--water-river-rate` configures whole native cells per simulated second at
eligible upstream/downstream exterior continuations of canonical river
features. The initial default is 128 cells/s (0.03125 m³/s); this is an explicit
simulation parameter, not discharge inferred from channel width or a calibrated
watershed model. A saved rate is retained unless the flag explicitly overrides
it. A value of zero selects finite water without environmental supply/drainage.
Lakes remain finite. Feature clocks and attempted/accepted/suppressed supply
persist through migration and restart; registration itself supplies no water.

The configured rates are attempted boundary budgets. Full supply cells, blocked
paths, unavailable water and the maintained-channel guard can reduce accepted
flow to zero. With positive input and output rates, each canonical channel
allows downstream removal to lead accepted upstream addition by at most 16
whole cells (3.90625 L). This bounds downstream depletion when supply is blocked;
it does not promise a constant accepted rate.

The simulation worker receives bounded elapsed-time requests of at most 0.25 s
and retains unprocessed time. It returns the same owned state on failure.
Reports expose simulated time, deferred time, migrations, pending routing work,
conservation and actual native payload bytes. The persistent history cap is
4096 tiles; reaching a limit pauses activation with the existing state intact.
History grows as the player travels and is saved separately from disposable
render caches. Dense GPU water covers the current 4 m footprint; the static
native source preserves authoritative dormant fluid outside that footprint.
On reload, exact dormant occupancy is restored in bounded block batches before
constructing renderer sources. Complete distant edited shoreline rendering and
elapsed hydrology for inactive regions remain later validation/integration work.
