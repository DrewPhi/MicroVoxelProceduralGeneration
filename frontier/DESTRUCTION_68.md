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
| Direct blast | [Excavation](renderer/src/mining_bomb.rs) samples a sphere of radius `20 × cbrt(strength)` native cells around the containing cell. At 1× this covers 33,401 addresses. [World](world/src/lib.rs) writes air over occupied material including foliage, preserving water history. Directly removed solids currently leave the simulation. The report's `detached_voxels` includes those removals, so it cannot establish mass conservation. Strength specifies volume and supplies no calibrated energy. |
| Impacts | Interactive Earth [aircraft and wreckage](renderer/src/destruction.rs) and [falling bodies](renderer/src/falling_impact.rs) can transfer a connected patch of up to 192 cells per impact into a rigid piece. Fracture costs spend part of the terrain allocation. Residual work, normal impulse and inferred impact speed bound launch. The fixed ground takes the reaction. Further support loss is a separate transfer. |
| Other modes | [Rowboat](renderer/src/rowboat.rs), ship and jet ski start separately with player mining disabled. The [project editor](runtime/src/project_blast.rs) preflights reserved cells and distributes impulse among retained fragments. Its 24-cell radius limit, octant splits and 128-fragment limit are specific to authored projects. |

## First fixes and their limits

A [mounted detonation](renderer/src/mining_bomb_contact.rs) rechecks
the body ID and local cell, pushes through that face once and checks
bond damage. The 8 kg casing and 20 m/s separation cap define a local
1,600 J gameplay allowance independent of terrain volume. Relative recoil
costs at most 800 J. The collision ledger admits at most that much again
and allocates half of the admitted work to the struck body. The vented
casing is an implicit reaction mass. Adjacent bodies and vehicle hulls
receive no direct pressure wave.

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

Each blast step checks at most 1,048,576 direct addresses or 174,762 boundary
columns with at most six candidate endpoints each. A full direct hit list
alone takes 24 MiB. The snapshot pins old copy-on-write data. Unrelated
support can wait, and queued edits, component traversal, cascading failures
and eventual body uploads have no equivalent bound. Large boundary passes
can order secondary failures differently from one global load solve.
When queued impulses differ, finding the nearest cut for each released
piece can still cost one full scan per piece.
Block checkpoints until the frontier is submitted, then drain workers.

## Next changes in priority order

1. **Account for direct cuts.** Record removed count and mass by material
   before clearing ownership. Separate retained, released and exported
   mass. Preserve exact pigments, hidden fluid edits and preexisting
   cracks on retained pieces. Start with explicit export accounting while
   measuring fragment creation cost. One body per removed voxel would make
   a single dense 1× hit create over 33,000 rigid bodies.
2. **Share one event budget.** Record tick, origin, owner generation, local
   cell, work in joules and impulse allowance in N·s. Gather candidates
   only on detonation. Use [settled buckets and active bodies](renderer/src/falling_contacts.rs),
   switching to a body scan for huge ranges. Check posed native occupancy
   and shielding in the pre-cut scene. Normalize exposed projected area
   and distance weights across all owners in stable order. Keep the sticky
   collision separate. [Box2D's simulation guide](https://box2d.org/documentation/md_simulation.html)
   gives a 2D precedent for projected area and point impulses. The 3D
   weights and work budget need independent calibration.
3. **Apply and split once.** For a body centered at `c`, accumulate
   `J = Σj` and `K = Σ((p − c) × j)`. The kinetic energy change is
   `v·J + ω·K + (J·J/m + K·I⁻¹K)/2` using world inertia including mass.
   Limit positive work after fracture costs, account for losses and the
   opposite environmental impulse, and wake the owner. Validate identity
   and cracks before [replacing the parent](renderer/src/body_fracture.rs).
   Children inherit current point velocity and spin. A retry cannot
   replay the impulse. [NVIDIA Blast](https://docs.omniverse.nvidia.com/kit/docs/blast-sdk/latest/docs/api/api_ll_users_guide.html)
   similarly separates damage generation, application and actor splitting.
4. **Add vehicles one owner at a time.** Begin with [parked aircraft](renderer/src/parked_impacts.rs).
   Resolve the posed live part and station, exclude removed chips, and
   feed the existing work-limited structural solve. Direct terrain impact
   currently also feeds a force-based solve without a shared work cap.
   Reconcile these before claiming a closed energy balance. The
   [boat](renderer/src/boat_boarding.rs) owns its motion. Adding its
   render grids as physical bodies would count their mass twice.
   Hull damage must update buoyancy, flooding, carried water and collision
   together. Version a joint checkpoint before mixing modes. Ordinary
   [Earth saves](renderer/src/walking_save.rs)
   omit the shared fleet, and [flight checkpoints](renderer/src/save_file.rs)
   restore against an existing world.

## Player contact during a collapse

The walker now checks nearby awake and resting voxel geometry at its
current pose. Active probes reuse the same rotated-box overlap test, with
axes valid only during this query. A blocked speculative stair step does
no work. The reverse direction, a moving beam that strikes a stationary
walker, still needs an impact solve. The following is a design for that
step, without a measured speed or gameplay claim.

1. Give the upright player finite inverse mass `b = 1 / (85 + carried_kg)`
   and zero inverse inertia. Take the crouched box from
   [WalkingCamera](renderer/src/walking.rs). Separate the motor's
   accumulated impulse and work limits from passive reactions, following
   the [BEPU character example](https://github.com/bepu/bepuphysics2/blob/master/Demos/Demos/Characters/CharacterInput.cs#L30-L48)
   and [motion constraint](https://github.com/bepu/bepuphysics2/blob/master/Demos/Demos/Characters/CharacterMotionConstraint.cs#L473-L546).
2. Test relative motion against actual occupied panel cells, reserving
   broad bounds for finding candidates. Choose the earliest hit against
   the walker, terrain and other supports inside the body tick, before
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
Test the open side, a hole through the panel, crouching and an off-center
impact too. Keep entries unilateral so a separating wall never pulls.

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
  checks standing edits, return and undo. It omits moving debris. Add
  a fixed-tick impact replay before assessing motion. Use
  `./eval perf --workload motion` separately for unaffected flight cost.

On December 27 the eight-frame native garden replay on the Radeon 760M
released 68,042 standing cells and reached 91,234 edits after construction
and excavation. All 3,022 solid endpoint checks matched. The 322 full dry
rays and 183 partial rays covered 230,919 cells without a disagreement.
The return and undo PNGs were byte-identical to the dug and initial
frames respectively. The [garden fixture](renderer/tests/earth_garden/run.json)
checks standing geometry and edit lighting at one location.

## Proposed benchmark — hangar collapse

**Unimplemented and unmeasured.** [Teardown's modeling guide](https://www.teardowngame.com/modding/index.html)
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

**Provisional targets.** Extend `./eval visual` for the audit and
`./eval perf` for three 20 s live runs on a Ryzen 5 7640U with Radeon
760M at native 1280 × 720 and 6 km range. Orbit once at 24 m radius
and 8 m height. Keep [live worker polling](renderer/src/app/present.rs)
and [120 Hz scene, 90 Hz body deadlines](physics/src/lib.rs).
Exclude readback. Include submission, presentation and all worker debt.
Every timed run must match the audit's cut and release counts.
Reject cached motion, dropped ticks and missing pieces. Target full
panel release within 250 ms and completion within 20.2 s. For seconds 2–6
and each full run target p95 ≤ 16.7 ms, p99 ≤ 33.3 ms and worst ≤ 100 ms.
Report peak memory, queue age, active counts and final wall time.
