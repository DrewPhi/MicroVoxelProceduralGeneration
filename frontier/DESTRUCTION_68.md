# Earth 6.8 destruction and moving bodies

The first priority is to **assign each native cell one owner and count
each energy transfer once**. A terrain cut, an impact and an explosion
can each produce debris. They have different sources of mass and energy.
See [projectiles and construction](COLLISIONS_68.md) for controls.

For engine changes, [contact response](physics/src/contact.rs) and
[terrain damage](renderer/src/destruction_damage.rs) have separate interfaces.
The [module guide](docs/MODULES.md) describes selection and testing.
Detached-body fracture and excavation retain their own accounting.

## What Earth play reaches

| Entry | Current path and boundary |
| --- | --- |
| Bomb tool | The [desktop launcher](renderer/src/desktop.rs) allows a parked aircraft and the bomb together. [G](renderer/src/app/controls.rs) requires captured mining input outside the cockpit or rowing seat. The [projectile](renderer/src/mining_bomb_contact.rs) sweeps its center against standing and detached cells. A sticking impulse matches the hit point's velocity. Carriage then follows the face kinematically. |
| Direct blast | [The cutter](renderer/src/mining_bomb.rs) samples a sphere of radius `20 × cbrt(strength)` native cells around the containing cell. At 1× this covers 33,401 addresses. [World](world/src/excavation.rs) writes air over occupied material including foliage, preserving water history. Up to 32 real [chips](renderer/src/mining_blast_debris.rs) retain their native material and pigment. Additional direct removals leave the simulation. |
| Creative tools | [Boxes and stamps](renderer/src/mining_box.rs) and [boring](renderer/src/mining_bore.rs) use the same placement and support paths as native edits. A cut on a detached owner [rebuilds its geometry](renderer/src/body_carve.rs) in local coordinates before inheriting motion. Creative material is supplied or exported independently of the salvage bag. |
| Impacts | Interactive Earth [aircraft and wreckage](renderer/src/destruction.rs) and [falling bodies](renderer/src/falling_impact.rs) can transfer a connected patch of up to 192 cells per impact into a rigid piece. Fracture costs spend part of the terrain allocation. Residual work, normal impulse and inferred impact speed bound launch. The fixed ground takes the reaction. Further support loss is a separate transfer. |
| Other modes | [Rowboat](renderer/src/rowboat.rs), ship and jet ski start separately with player mining disabled. The [project editor](runtime/src/project_blast.rs) preflights reserved cells and distributes impulse among retained fragments. Its 24-cell radius limit, octant splits and 128-fragment limit are specific to authored projects. |

## Mass, work and ownership

The [pressure solver](renderer/src/mining_bomb_pressure.rs) samples the
intact scene before any terrain removal. It uses a 1,600 J gameplay
allowance per unit of strength. This controls dynamic effects. The direct
sphere remains an authored volume operation. The allowance does not pay
for atomizing all the terrain in that sphere. The radius, pressure range
and separation speed are game parameters without real-world calibration.

A [mounted detonation](renderer/src/mining_bomb_contact.rs) rechecks
body ID and occupied cell and replaces the free-field response on that
owner with the attached response. Projected area, distance and sampled
line of sight weight the remaining participants. Pressure reaches 2.5
crater radii up to 64 m. Rays test the pre-cut scene, so cover removed by
the event can still shield an owner. A sampled patch can miss a narrow
portion of a target. A boat's render grids share the loaded hull's
response. This does not cut a new leak in the hull. Aircraft response
depends on the model's structural solver. A rigid model can receive
momentum without breaking into aircraft parts.

For an impulse along unit vector `n`, let `u` be the pre-impact point
velocity along `n`, and `a` the normal inverse effective mass including
rotation. The change in kinetic energy is `u j + a j²/2`. Use the
nonnegative root to limit positive work. Energy lost while slowing a
piece is never reassigned to debris. Pressure and any resulting bond work
are accounted before new particles. One quarter of the remaining
allowance is reserved for [exposed released faces](renderer/src/support_blast.rs).
An axis-aligned line through a lattice sphere crosses at most two
outward faces, so `6 × diameter²` bounds the number of faces across all
batches. Apply one resultant through the origin per released owner.
Only successful support publication records that work.

`mining.last_blast` reports the latest event. For each material,
`removed = retained + exported`. Retained chips are face-connected
subsets of 2³ native tiles. Existing cracks block reconnection. A
deterministic hash limits new debris to 32 pieces across all batches
and stops creating blast chips when 4,096 loose pieces are present.
The cut and existing bodies are unaffected by this particle budget.
Structural transfers are separate and do not consume that limit.
For detached structures, [body-local ball cuts](renderer/src/body_sphere.rs)
capture the inverse pose at detonation. Each occupied cell center inside
the closed sphere is removed, even on a rotated beam. The fracture queue
keeps multiple cuts in order and publishes survivors with the latest
dynamics. Their direct removals leave play. The separate
`detached_materials`, `detached_exported` and `detached_exported_kg`
totals count them once at publication. Set `FRONTIER_BLAST_RUBBLE=0` to
disable these geometric cuts while retaining pressure and contact damage.
Aircraft, loose chips and the water surface keep their own responses.

The diagnostic resets on reload. The actual terrain, chips and bodies
persist in native play checkpoints. The wider game still has separate
sources of work, including contacts with creatures, terrain destruction,
player tools and gravity. This ledger covers the mechanical pulse.

Earth impacts transfer excavated material and surviving internal cracks
to [Mining](renderer/src/mining_transfer.rs) before discarding standing
faces. A changed target material invalidates queued excavation. A later
replacement of the same material still needs an ownership generation.
Track launch separately from dissipation so secondary ejecta cannot
consume the same joules twice.

An early [support result](renderer/src/impact_support.rs) could release
an unscanned part of a large crater into a moving body, shielding it from
later batches. Keep each cut, dirty revision and debris wake immediate.
Hold support publication until the last direct batch, then stream the
newly cut six-face boundary against a pre-cut snapshot. An outward step
along the largest absolute coordinate maximizes the increase in squared
radius. If any neighbor escapes, this step escapes. Break ties Y, X, Z.
This gives each boundary cell one column endpoint. Skip old air overrides.

The [support search](world/src/structural_support.rs),
[native plant atlas](world/src/atlas_support.rs) and bearing checks start at surviving
face neighbors. Leaves carry no structural load. Preserve generated ground
paths, surviving root contacts and occupied authored anchor sites. An
excavated anchor site pins again when rebuilt. The boundary argument
assumes complete sphere cuts and separate requests for intervening edits.
Legacy ground cover uses column history and requires a separate check.

For a single, isolated Earth cut, let `p` be a removed cell relative to
the blast center and let `S` be the integer squared radius used by the
cut. The support worker needs to test only hits with
`dot(p,p) + 2 max(|px|, |py|, |pz|) + 1 > S`. This is the largest squared
distance among the six adjacent cells. The filter runs after damage
invalidation and debris wakeup, on the worker's private copy. Retain all
hits for requests sharing a queue and for any retry. For example, an
interior zero-impulse hit can be closer to a newly released roof's pivot
than a simultaneous nonzero pick strike. Deleting it from the original
request would change the impulse on that roof.

An ordinary step examines at most 65,536 direct candidates. Above a
graded pad, a proof of empty generated volume permits a direct scan of
placed cells. That path examines at most 1,048,576 stored entries and
clears up to 131,072 placed solids in one transaction. Missing proofs
use the general sampler. Interactive multi-batch cuts prepare one
[worker snapshot](renderer/src/mining_blast_batch.rs) at a time.
Concurrent construction causes a replay of the same batch on the live
scene. A new level discards the result. Fixed replays perform the same
batches synchronously. If an Earth column crosses a batch boundary,
its offsets run from top to bottom. This counts dependent shoots before
removing the ground that generates them.

Up to 128 cells of radius the frontier retains actual removed shell
cells. Larger radii reconstruct up to 10,922 columns per pass, with at
most six endpoints each. If intervening terrain edits make provenance
ambiguous, omit the secondary release push on that reconstructed shell.
Checkpointing waits for direct completion and then drains support and
fracture workers. A huge cut can still exhaust memory. The snapshot,
permanent journal, support analysis, queued uploads and mixed-impulse
nearest-cell searches have different costs. Very large boundary passes
can order secondary failures differently from one global load solve.

Disjoint excavations may publish a pure connectivity result even if
another hole was cut while the worker was running. A beam or bearing
failure depends on its load. If a subsequent edit can change that load,
the worker must retry. Compact quarry cavities also require a retry,
since the edit log records endpoints and cannot reconstruct their interiors
as individual point edits.

## Aircraft and rubble

[Contact detection](renderer/src/lattice_jobs.rs) reads an immutable
snapshot. Independent workers test candidate pairs and sort hits back
into input order before the time-of-impact and contact graph solves.
The smaller queries stay serial. Setting `FRONTIER_SERIAL_AIRCRAFT=1`
selects the serial detector. Both paths use the same native occupancy
and moving-box tests. Static broad bounds may overlap a hole. They
cannot create a contact there.

[Secondary aircraft damage](renderer/src/actor_breakage.rs) charges a
wreckage joint only for solved normal loss above the existing 280 J
threshold. The total pair loss is partitioned into joint work, additional
launch energy and heat. A split that would overspend this budget is
retried with the launch energy reserved, then abandoned if necessary.
The tests check the partition in the live report. The airplane and frame
can exchange impulse and break into components. They still have different
material and fracture laws.

## Remaining integration limits

* The [bearing solver](world/src/section_load.rs) skips a load check
  above 65,536 spans, 512 bearing cells or 4,194,304 voxels. Full
  disconnection still releases the structure. A wide, overloaded roof
  may remain standing on one post. A useful next test is a wooden roof
  of 256 × 256 cells and another of 257 × 256, each on two stone posts.
  Remove one post and compare release and conserved mass. A resumable
  pass over finite structures could avoid the cutoff.
* Calibrate structural and pressure response independently. Complete
  per-owner work histories and aggregate angular momentum checks across
  every gameplay system remain open.
* An aircraft or hull needs model-specific damage. Hull damage must
  update buoyancy, flooding, carried water and collision together.
  A section lost in a collision between a plane and rubble is visible
  immediately and joins the next wreckage contact pass. Pressure can
  produce parts in the current pass. Free aircraft fragments can strike
  rubble, but collisions between two free aircraft fragments still need
  work. The hangar uses a fresh fleet. Ordinary Earth checkpoints and
  shared fleet checkpoints remain separate formats.
* The project editor retains its own limits, preflight and undo log.
  Real-time building does not rewind the physics timeline.

## Player contact during a collapse

The walker now checks nearby awake and resting voxel geometry at its
current pose. Active probes reuse the same rotated-box overlap test, with
axes valid only during this query. A blocked speculative stair step does
no work. Enable the experimental [moving panel response](renderer/src/walking_impact.rs)
with `FRONTIER_WALKER_IMPACTS=1 ./tools/play_earth.sh demolition --walk on`.
This uses foreground contact for the coupled walker and rubble.
The moving-pair and vehicle passes still follow the body tick, with no
global ordering across those solvers. Character motor drive, wounds
and crushing damage remain separate gameplay decisions.

1. Give the upright player finite inverse mass `b = 1 / (85 + carried_kg)`
   and zero inverse inertia. Take the crouched box from
   [WalkingCamera](renderer/src/walking.rs). The current response is
   passive. For future motor work and impulse limits, see
   the [BEPU character example](https://github.com/bepu/bepuphysics2/blob/master/Demos/Demos/Characters/CharacterInput.cs#L30-L48)
   and [motion constraint](https://github.com/bepu/bepuphysics2/blob/master/Demos/Demos/Characters/CharacterMotionConstraint.cs#L473-L546).
2. Test relative motion against actual occupied panel cells, reserving
   broad bounds for finding candidates. Choose the earliest hit against
   the walker, terrain and sleeping supports inside the body tick, before
   damage or water impulses are committed. A large speculative margin
   can extend edges across holes. See [BEPU's continuous collision examples](https://github.com/bepu/bepuphysics2/blob/master/Documentation/ContinuousCollisionDetection.md).
   Disable deferred motion publication for bodies in this coupled solve.
3. When a player is pinned against a verified immovable wall, solve both
   normal impulses together. Take the positive direction from the panel
   toward the wall. Let `a` be the panel's contact inverse mass including
   rotation, `v` its contact speed and `u` the player's speed. At zero
   gaps the pre-impact separating velocities are `[u − v, −u]`. For
   impulse magnitudes `j` at the panel and `k` at the wall, the changes
   are `[(a+b)j − bk, −bj + bk]`. Enumerate which contacts act as in
   [Box2D's two-normal solve](https://github.com/erincatto/box2d/blob/v2.4.1/src/dynamics/b2_contact_solver.cpp#L353-L540).
   Each impulse and resulting separation speed must be nonnegative,
   and each active normal must end at zero relative speed. Include the
   equal and opposite wall reaction in the momentum check.

For a centered 850 kg panel and an 85 kg stationary player already against
the wall, a perfectly inelastic joint solve requires `j = k = 850 v`.
With separate alternating projections, a panel projection multiplies its
speed by `10/11` whenever the wall has just stopped the player. With the
wall first and reversed order on each successive pass, 12 passes apply
only six such reductions, leaving about 56% of the initial panel speed.
This is an analytic stress case for [alternating edge order](physics/src/constraint_graph.rs).
The [contact fixtures](renderer/src/walking_impact_tests.rs) cover free
and pinned motion, a native opening, crouching, rotating tips, relative
sweeps and the ordering of terrain contact.

## Evaluation plan

* `./eval quick destruction aircraft physics runtime water` covers native
  cuts, the 125× anchored rod, mounted impulses, fracture, aircraft,
  editor and water regressions. Add spinning off-center hits, occluded
  sleepers, stale replacements, repeated worker completion and save/reload
  under those filters. Check exact cell ownership, mass, work, linear
  momentum and angular momentum about a common origin including reactions.
* `./eval quick physics-load` measures optimized 1× and 25× excavation
  and edit packing with 131,072 prior edits. It also compares support
  results and exercises a 125× blast over a 64-cell deck. Forced worker
  drains make the handoff observable. Peak resident memory, live backlog,
  lighting and actual GPU uploads still need a timed interactive test.
* `./eval visual --shaders --fresh --replay renderer/tests/earth_garden/frames.jsonl`
  checks standing edits, return and undo. It omits moving debris. Use
  the hangar and lookout below to observe falling pieces. Use
  `./eval perf --workload motion` separately for unaffected flight cost.

On December 27 the eight-frame native garden replay on the Radeon 760M
released 68,042 standing cells and reached 91,234 edits after construction
and excavation. All 3,022 solid endpoint checks matched. The 322 full dry
rays and 183 partial rays covered 230,919 cells without a disagreement.
The return and undo PNGs were byte-identical to the dug and initial
frames respectively. The [garden fixture](renderer/tests/earth_garden/run.json)
checks standing geometry and edit lighting at one location.

## Hangar collapse workload

Run `./eval visual --hangar --film` or `./eval perf --hangar`.
The [fixture](renderer/src/mining_hangar.rs) and an independent
[face flood](renderer/src/mining_hangar_audit.rs) check the transfer.
The audit examines collision and upload words at the holes. A separate
GPU readback proof for each opening remains open. The fixed-step replay
includes worker barriers. Use `./eval perf --hangar --live` to include
asynchronous worker and physics debt. Targets below are goals.

[Teardown's modeling guide](https://www.teardowngame.com/modding/index.html)
recommends face connections and thin shapes for hollow buildings. Its
[API](https://www.teardowngame.com/modding/api.html) describes inactive
resting bodies and a default 10 cm voxel. At 6.25 cm a filled cubic metre
has 4,096 cells versus 1,000. [Dennis Gustafsson](https://blog.voxagon.se/2026/03/13/teardown-multiplayer.html)
describes separate ownership commands and motion updates in multiplayer.
[Epic's Chaos system](https://dev.epicgames.com/documentation/unreal-engine/destruction-overview)
groups prefractured pieces and can replay cached motion. Its
[field guide](https://dev.epicgames.com/documentation/en-us/unreal-engine/chaos-fields-user-guide-in-unreal-engine)
distinguishes sleepers that can wake from permanently disabled debris.
Test ownership and reactivation under load. These sources provide no
matched frame times for ranking engines.

**Scene.** Use Earth seed 44 and the desktop runway. Center native axes
across, up and along the strip at grade under the parked DA62's pose.
Use wood boxes with the following lower corners and sizes. Both `i` and
`j` range over `−56, −40, …, 56` in steps of 16.

| Part | Lower corner | Size in cells |
| --- | --- | --- |
| 16 posts | `(−128 or 120, 0, j−4)` | 8 × 256 × 8 |
| 8 beams | `(−128, 256, j−2)` | 256 × 8 × 4 |
| 64 hangers | `(i, 144, j)` | 2 × 112 × 2 |
| 64 panels | `(i−7, 140, j−7)` | 15 × 4 × 15 with a 1 × 1 vertical bore at `(i−4, j)` |
| 64 loose blocks | `(i+4, 145, j)` | 2 × 2 × 2 |

**Checks.** Require 413,696 standing and 512 loose wood cells,
60,675 kg at the [native density](world/src/mechanics.rs). At 2 s
all 64 blocks must sleep naturally. Detonate 125× at cell `(0,256,0)`.
Independently enumerate the radius-100 cut and flood surviving faces.
Require all 64 panel assemblies to separate, all blocks to wake and a
measured two-way aircraft contact. Audit every original cell exactly once
across standing, moving and directly removed material. Check the 64 bores
and adjacent wood with render and collision rays at rest and in free fall.
For each split check mass, linear and angular momentum and kinetic
energy including external transfers. In SI units require each absolute
residual ≤ `0.0001 × max(1, sum of term magnitudes)`.

**Provisional targets.** Run the audit and three 20 s live trials
on a Ryzen 5 7640U with Radeon
760M at native 1280 × 720 and 6 km range. Orbit once at 24 m radius
and 8 m height. Keep [live worker polling](renderer/src/app/present.rs)
and [120 Hz scene, 90 Hz body deadlines](physics/src/lib.rs).
Exclude readback. Include submission, presentation and all worker debt.
Every timed run must match the audit's cut and release counts.
Reject cached motion, dropped ticks and missing pieces. Target full
panel release within 250 ms and completion within 20.2 s. For seconds 2–6
and each full run target p95 ≤ 16.7 ms, p99 ≤ 33.3 ms and worst ≤ 100 ms.
Report peak memory, queue age, active counts and final wall time.

## December 29 development measurements

Machine used for the following runs was a Ryzen 5 7640U with Radeon
760M graphics, Linux and RADV. These are local development measurements.
Timing estimates for unrelated hardware and direct comparisons with
Teardown would require separate runs.

### CPU work

`./eval quick physics-load` used an optimized binary, one test at a time.
It predates the final adjustments to split plant columns, sparse stamp
indexing, sleeper water culling, edit masks and aircraft load distribution. The paired controls
below ran in that same binary. The blast cuts check the removed cells
and resulting overrides against the original sampler.

| Workload | Control | Candidate | Evidence |
| --- | ---: | ---: | --- |
| Terrain cut, 1× | 8.76 ms | 6.44 ms | 22,265 hits, median of seven pairs |
| Terrain cut, 25× | 170.48 ms | 91.49 ms | 478,227 hits, median of three pairs |
| Support, 25× | 269.07 ms | 113.04 ms | One control-first check, 478,227 seeds reduced to 19,458 |
| Standing tower clear | 24.22 ms | 8.99 ms | 64 towers, 262,144 cells, median of five pairs |
| Aircraft panel contact | 140.75 ms | 4.92 ms | Total for 192 sweeps, same 38 hits |
| Wreckage candidates | 106.01 µs | 57.82 µs | Per step for 44 parts and 287 rocks over 48 steps |
| Edit packet, 65,536 cuts | 0.98 ms | 0.88 ms | 155,712 vs 8,192 bytes queued |
| Edit packet, 131,072 cuts | 1.36 ms | 1.85 ms | 163,904 vs 16,384 bytes queued |

Incremental packing traded CPU time for fewer bytes on the largest
write. Neither packet test includes the GPU transfer. The 125× open
ground blast removed 2,264,655 cells in 64 batches. The slowest direct
batch took 14.99 ms, and the final synchronous worker drain took
319.42 ms. All batches together spent 710.62 ms advancing and 105.16 ms
preparing edit ranges. This differs from the above-grade hangar charge,
which reaches far fewer occupied cells.

In the 256-body construction test the moving 16,384-cell selection
took 0.95 ms median and 1.15 ms p95 for CPU clearance and preview
projection. Its commit took 0.68 ms and waiting for support cost
5.92 ms. The sparser 8,192-cell selection cost 1.92 ms median on
the move. These exclude the renderer. A separate 10,485,760-cell
body stored in 81,920 material runs took 7.70 ms for a notch and
8.55 ms to split. This measures a compressible object.

### Earth at 1280 × 720

The stress test uses adaptive sampling, 6 km range, seed 44 and the
embedded renderer. The 1,200-frame orbit on the first playable hangar
averaged 11.6 FPS with 115.44 ms p95. After collision optimizations
it averaged 36.9 FPS with 38.74 ms p95. Both passed the same cell
audit. The simulations diverged later, reaching 294 and 297 bodies
respectively. Changes included contact response and shadow rendering.
These two development builds cannot isolate one optimization.

In a separate 360-frame paired profile, parallel vs serial detection
reported identical aircraft contact totals, impulses, loss and damage
over 864 contacts and 839 two-way groups. The combined average aircraft
and wreckage work after frame 215 fell from 10.59 ms to 3.47 ms.
Both averaged 34.3 FPS in the later phase. The GPU median was 26.6 ms
for the parallel run. CPU and GPU work overlaps.

An ordinary terrain comparison used `./eval perf --sampling default
--workload terrain --baseline` with the preserved pre-change executable.
Flowers, woodland and cliffs had p95 frame times of 19.40, 20.13 and
13.68 ms. Each route sampled 89 intervals and had no slower p95 on
this run. Treat small changes as run-to-run variation.

The live test uses 120 Hz shared scene deadlines. Ordinary interactive
hangar play couples the aircraft and wreckage once per presentation with
internal substeps. The fixed orbit uses a 60 Hz replay clock and waits
for edits. Keep these three schedules distinct when interpreting results.

### Playable build and final recordings

The 12-second `./eval visual --construction --film` recording exercises
the key handler and the preview on a graded site. The camera is scripted.
The wall starts at 12,288 wood cells. Cutting 4,608 leaves a doorway.
The rotating stamp reproduces the 7,680-cell arch. Two more cuts remove
2,048 and 512 cells from its copy. The remaining 5,120 cells fall
0.92 m and tilt 26.6° while the original stands. This test also checks
air at the copied openings. The separate CPU test exercises saving,
restoring and obstructed placement.

These measurements include the final blocking masks, aircraft fracture,
blast-order and water cache changes. All timings are in milliseconds
except where indicated. The desktop launch captures and films were
separate from timing.

| Workload | Mean FPS | Median | p95 | p99 | Worst | Intervals over 33.3 ms |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Lookout, 150 fixed frames | 69.1 | 13.96 | 16.05 | 34.29 | 35.84 | 2 |
| Hangar, 1,200 fixed frames | 38.2 | 25.46 | 29.73 | 59.37 | 119.63 | 40 |
| Hangar, live A | 37.0 | 24.66 | 52.23 | 62.85 | 76.13 | 148 |
| Hangar, live B | 36.1 | 24.93 | 52.85 | 70.38 | 83.69 | 174 |
| Hangar, live C | 36.2 | 24.92 | 52.64 | 72.20 | 86.23 | 156 |

| Live | Wall seconds | Peak debt ms | Release ms | Peak bodies / active | Seconds 2–6 FPS | Seconds 2–6 p95 / p99 ms | Peak RSS MiB |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| A | 20.041 | 8.327 | 129.52 | 270 / 193 | 39.4 | 48.31 / 53.26 | 379.8 |
| B | 20.013 | 8.320 | 131.46 | 276 / 183 | 38.7 | 49.59 / 52.46 | 381.5 |
| C | 20.017 | 8.328 | 132.18 | 280 / 203 | 38.6 | 50.56 / 54.10 | 378.4 |

All three live runs finished 2,400 deadlines with no delayed frames
reported by the physics clock and no outstanding time. The GPU and CPU
still missed the 60 FPS target. Both p95 and p99 missed the frame-time
goals. The long fixed-replay frame waited for publication at detonation.
The first experimental live version took 38.52 s and accumulated 9.38 s
of debt. Treat the later improvement as a result for the whole build.

### Where the long frames occur

Across 2,189 live intervals, all 240 before detonation took longer
than the 16.67 ms budget for 60 FPS. Their median interval was 24.85 ms
with just 1.15 ms of median preparation. Over the full runs, the
asynchronous `gpu_full_render` medians were 24.14–24.64 ms from
614–626 samples per run. The initial native trace alone had medians of
12.24–12.53 ms. Uploads and presentation are outside those timestamps.
GPU samples are unpaired and can overlap CPU work.

After six seconds, 417 of 1,480 intervals exceeded 33.33 ms. Of those
417 intervals, 397 already exceeded that budget in frame preparation.
Pair `frame_observations.frames[i].prepare_ms` with `frame_ms` on
row `i+1`. The worst interval took 86.23 ms including 85.58 ms in
preparation. This includes waiting and several physics ticks. It cannot
attribute the entire delay to a single solver. Future profiling should
separate pile contacts, fracture publication and aircraft work on each
tick, and measure the native trace on the intact structure separately.

### Cell ownership and repeatability

Each hangar run accounted for all 413,696 original cells exactly once.
The direct cut removed 69,070, the support solver released 64,418 and
280,208 remained standing. All 64 bores passed the geometry checks.
Subsequent motion **diverged between live runs**. The audited publication
of the roof occurred in 60 Hz buckets 125, 126 and 125. The admitted
physics time was the same. Asynchronous publication does not guarantee
identical debris trajectories or even the same final fragment count.
Use the fixed replay to isolate changes to the solver. A stricter live
replay would need a simulation tick for each publication or a recorded
history of those decisions, plus matching external inputs. Weather
currently supplies the same sample to multiple catch-up ticks within
a redraw. Fracture jobs can finish in a different order. These are
potential sources of divergence. The logs do not isolate the first
divergent collision.
