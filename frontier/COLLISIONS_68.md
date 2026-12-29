# Earth 6.8 projectile and construction contacts

## Controls

With the current release launcher built, run
`./tools/play_earth.sh bomb 1 --seed 3744885251` from `frontier/`.
This starts fresh with automatic saving disabled. Click to capture input. **G** throws
the bomb and **G** again detonates it early. The positive integer after
`bomb` scales the requested blast volume. It leaves the throw and
projectile mass unchanged.

Right-click an exposed face to place a stone cell. **F** toggles walking.
While walking, hold **[** to collect nearby fragments. **J** previews
a deck within 2.35 m. The first 0.5 m row needs at least eight cells of
the same solid material. **K** commits it and **J** closes the preview. The game rechecks the footprint on placement. A deck needs dry,
reachable space clear of the player, vehicles and debris. Removing support
can release part of a build as a falling body.

**B** places or retrieves a torch in the native mining mode. The terrain
edit and the light slot commit together only after the aim ray and all
five placement cells pass the same actor checks as ordinary building.

## Native construction

See the [build controls](EARTH_68.md#build-and-demolish). **0** opens
creative construction. Boxes use the same material rules as the native
[blueprint](world/src/construction.rs). Confirming a preview checks
world identity, terrain revision and current occupancy. A copied asset
contains only authored solid cells. Holes in a stamp stay open. Saved
slots use the same FVBLUE01 encoding across worlds. Disk actions are
manual and disabled in control traces.

In fill or cut mode, **U** bores a 7 × 7 square to the selected depth
within 8 m. On a detached piece, the cut stays inside that piece's
own grid. On standing terrain, a deep bore can cross an air gap and
cut a second wall. The carve worker keeps local coordinates and
rebuilds the surviving components. Each child inherits the parent's rotation, angular
velocity and velocity at its own center when the result is published.
Changed ownership, intervening cracks or a pending joint can invalidate
the operation. Removed cells leave play with their share of the motion.

## Building on land

Right-click places stone without spending collected fragments. Hold and
release the left button to strike. Each edit changes the world used by
the picker immediately. The next [render update](renderer/src/highlands.rs)
uploads changed cells. A visible block can still fall.

The [support worker](renderer/src/impact_support.rs) checks edited columns
for face-connected paths to solid ground. Diagonal contact alone cannot
hold a block. Separate load checks cover some beams and platforms.
Fixed anchor sites belong to [authored empty worlds](PROJECTS.md).
Earth play lacks the project editor's undo history.

Once a piece detaches, aim at it to strike and split its moving voxels.
A thrown charge can stick to one of its moving cells. Radial removal still
targets the standing terrain and vegetation, including placed blocks.
Detonating a stuck charge applies one local impulse to the attached piece
and can break its bonds. Exposed neighboring pieces, loose chips, aircraft,
wreckage and a loaded vessel can share the pressure allowance.

For a [manual checkpoint](renderer/src/walking_save.rs), wait for the
blast to finish and press **F5**. An armed bomb or unfinished blast
blocks saving and shows a warning. Relaunch the same seed and spring
configuration and press **F9** to restore edits, detached bodies, carried
pieces, local water and the player. Earth writes to `output/earth-play/`.
If that slot has no generations, **F9** can read an older matching
Earth checkpoint from `output/highlands-play/`. Press **F5** to save a
copy in the new slot.

While piloting, **F5/F9** select a separate flight snapshot in
`output/earth-play/` keyed by model, seed and world configuration.
Flight restore requires the same terrain edits. Save on foot to preserve the
mine itself. A matching older flight under `output/play64/` can still be read
when the Earth slot is absent. Earth writes stay in the new directory.
An armed charge or unfinished blast blocks flight checkpoints and land saves.

## What changed

At `ae58b40`, the projectile followed a ballistic path through water.
The [flight model](renderer/src/mining_bomb.rs) now samples the current
and wet cells along that path. The model uses an 8 kg sphere with a
0.10 m radius. Seven points approximate the displaced volume. The solver
samples at intervals of up to half a native cell of estimated travel,
so a thin water layer can affect a throw even with both endpoints dry.
Buoyancy reduces the downward acceleration. Drag damps velocity relative
to the current. The bomb sinks in calm water.

The game requests one opposite impulse from the wake solver per wet
update at the strongest sampled contact. This combines separate splashes
in the same update. The wake solver can reject a tiny impulse or a
contact outside its simulated water. The balance test checks the request.
The probes can miss a grazing touch. Solid hits still use the center
ray and stick on impact. A projectile edge can graze a wall without
sticking. The shorter fuse starts at the estimated time of contact.

[Moving contact](renderer/src/mining_bomb_contact.rs) uses a relative grid
walk for straight motion and up to 128 line segments per step for rotation.
A hit transfers momentum and follows the cell's current pose. An attachment
releases if the owning piece disappears. Its mass does not add a continuing
load to the body. Very fast spins can still miss a thin feature. While a
projectile is flying, contacts with detached bodies require the current
frame's motion and can move worker time back onto the game thread.

The pulse uses a 1,600 J gameplay allowance per unit of strength.
The [pressure solver](renderer/src/mining_bomb_pressure.rs) includes spin,
current point velocity, exposure and an implicit reaction. A hull responds
once even if the visible boat contains several grids. See
[destruction accounting](DESTRUCTION_68.md) for the limits of this model.

Ordinary direct batches cover up to 65,536 candidate cells. In interactive
play a large cut prepares one batch off thread and validates the original
edits before committing. A separate shortcut above a graded surface checks
only placed matter, with a bounded candidate count. Support publication
waits until the full cut completes. The terrain edit map, the lifetime
of its snapshot and subsequent support and contact costs can still grow
with the requested strength.

[Impact excavation](renderer/src/destruction.rs) now transfers connected
chips from Earth aircraft, wreckage and falling-body impacts to detached
physics. The contact solver can extract up to 192 native cells per impact.
Launch consumes part of the available work, and the hit material is checked
again before a queued aircraft strike alters a block.

The [earlier rigid solver](docs/history/DETACHED_VOXELS.md) sampled extreme corners
in each spatial bin. A narrow post could pass between them. Pieces with
up to 64 native cells now also sweep corners of cells omitted from that
set. A cube turned 45 degrees can still straddle a post with every corner
outside it. For motion at a fixed orientation, the
[construction contact check](renderer/src/falling_body_construction.rs)
tests swept boxes against explicitly placed solids, including for large
pieces. It skips pre-existing overlaps and preserves the original probe
order for nearly simultaneous hits. When the box sweep finds multiple
posts at the same landing time, they share the load. The first hit
determines damage. Queued excavation rechecks the target material.

Rotation and generated terrain still depend on sample coverage.
For long diagonal moves, the solver narrows the search in the moving
grid to the time each placed cell could touch each row. Dense builds can
still put many placed cells inside the swept bounds.

Walking probes also query the current pose of nearby moving bodies. The
walker prepares their collision axes for one sweep and discards them
before the next physics update. An attempted step can stop against a
moving slab without adding energy to it. This check covers player travel
against a snapshot. A fast slab striking a stationary player between
steps still needs swept contact and a response for pinning or crushing.

## Checks

Run `./eval quick water destruction` for CPU checks of dry and wet throws,
impulse balance, thin supports, rotated near misses and stale damage.
Use `./eval quick physics-load` separately for optimized CPU timings.
The mixed-body fixture times walking separately and ends before the
airborne groups land. The rotating parts use Skyhawk geometry with stone
material and the generic rigid solver. The Earth fixture compares cut
and page preparation algorithms in the same binary on a world with
131,072 prior stone edits. It excludes structural support work, lighting
and GPU uploads. The reported medians describe each stage separately.
None of these timings measure a complete rendered frame.

### Measurements on December 27

Ryzen 5 7640U, Power Saver, optimized `./eval quick physics-load`.
At seed 3744885251, one warmup pair preceded each series, alternating which
path ran first. The control replays the earlier two-query cut and full page
rebuild in the same executable. Both paths produced identical ordered hits,
terrain edits and fluid overrides. Times are medians in milliseconds.

| Volume | Hits | Pairs | Cut control | Cut revised | Pack control | Pack revised |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| 1× | 22,265 | 7 | 21.267 | 11.881 | 4.359 | 2.060 |
| 25× | 478,227 | 3 | 297.131 | 185.839 | 14.377 | 14.513 |

Large cuts still force both paths to rebuild the pages. Even the improved
25× cut can consume eleven 60 Hz frame intervals before support processing.
These figures precede the rollback bounds fix. It affects shrinking pages
and also adds bookkeeping on page updates.

| Generic solver workload | Earlier median / p95 (ms) | Revised median / p95 (ms) |
| --- | ---: | ---: |
| 1,024 resting groups | 0.0025 / 0.0025 | 0.0025 / 0.0025 |
| 1,024 resting and 64 falling, before landing | 0.1109 / 0.1264 | 0.1221 / 0.1455 |
| 17 rotating stone airframe parts, 41,362 cells | 0.2602 / 0.6458 | 0.2359 / 0.7002 |

One run per build. The revised mixed run took longer, and the rotating
case had a faster median and a slower p95. Neither proves faster pile
contacts. The [collapse test plan](DESTRUCTION_68.md) covers the missing
interval from first cut through release, collisions and settling.

### Follow-up with boundary filtering and active walker queries

A second optimized build ran after the edit-bound fix and before the
fluid scheduling changes. Same CPU and profile. Timings are independent
stages, each in milliseconds.

| Volume | Cut control → revised | Pack control → revised | Support inputs | Support control → boundary |
| --- | ---: | ---: | ---: | ---: |
| 1× | 14.705 → 8.995 | 3.298 → 1.654 | 22,265 → 2,503 | 48.308 → 21.902 |
| 25× | 290.815 → 170.053 | 14.878 → 13.634 | 478,227 → 19,458 | 1,553.278 → 661.378 |

Cut and pack use paired medians as above. Both 25× packers rebuild.
Support timings use one control-first pair per strength after excavation
and include input sorting and deduplication. Cache warming can favor the
second run. Final edit maps matched. Neither comparison released a body.
The geometric test independently enumerates all six face neighbors at 1×
and 2×. The multi-batch test exercises release through a separate mechanism.

The 125× test plants a single post under a 64-cell wooden deck at the
edge of the sphere and checks another stone hit in the last batch.
It cuts 2,264,721 occupied cells. Every deck cell stays in the standing
world until handoff, then appears once in the same moving body. The test
reads packed terrain bytes on the CPU, checks the fall by one native cell
within 3 mm, and queries the resting deck through walking collision.

| Phase | Advance (ms) | Synchronous drain (ms) | Prepare page ranges (ms) | Planned edit bytes |
| --- | ---: | ---: | ---: | ---: |
| Cut 1 | 189.929 | 0.001 | 15.376 | 875,712 |
| Cut 2 | 271.798 | 0.001 | 30.055 | 1,185,536 |
| Cut 3 | 306.387 | 0.001 | 45.232 | 1,279,744 |
| Cut 4 | 338.066 | 0.001 | 63.755 | 1,844,032 |
| Boundary and transfer | 22.709 | 4,331.329 | 0.056 | 2,208 |

The support worker spent 4,327.011 ms inside the support solve and
0.060 ms preparing bodies. This overlaps the forced drain. The test
does not measure interactive frame freezes, GPU writes, buffer growth
or lighting. The 46 subsequent scene steps through landing and flash
expiry took 1.180 ms total, worst 0.263 ms. One short fall has little
predictive value for a pile.

In this build the 1,024 resting plus 64 moving fixture measured
0.1066 / 0.1279 ms median / p95 for the solver and 0.0031 / 0.0413 ms
for walking. The airframe case measured 0.2651 / 0.6895 ms. Across
runs, the evidence supports targeting cut latency and support search
first. There is no consistent speedup for general rigid bodies.
