> **Historical record.** For 6.8 development follow the [current guides](../../DOCUMENTATION.md). Commands and priorities below belong to this snapshot.

# Frontier 6.8 engine overhaul

The starting point is the local 6.8-changes checkout based on
`7605b2167c355f9e5dc040e48f0891b1c92160fe`, including the local changes
already present at the start of the audit. The [engine principles](../../MICROVOXEL_PRINCIPLES.md)
define the target. [Evaluation](../../EVALUATION.md) describes how to repeat the
checks. Development captures and timings live in `output/engine/eval/`.

## Where the work stands

**Keep this direction and test the same build on the faster machine.**
The current local renderer preserves 6.25 cm native occupancy. Flight
over dense vegetation is still too slow on the integrated Radeon 760M.
The high-altitude view is incomplete. Neither a faster GPU nor a lower
sampling rate will repair a missing horizon.

The most important changes are structural. The engine streams compact
updates to a moving 3D volume, proves empty intervals before doing
native work, compacts unfinished rays and shades their final contacts
separately. Gameplay and rendering share a vegetation provider in
`habitat/`. A world version distinguishes new landscapes. A fractional
camera removes the old whole-voxel jump. Native collision pages, posed
aircraft sweeps, plant support and the edit journal have coverage for
excavation, impacts and reloads. Universal destructibility across every
object, tool, world coordinate and save history remains unproven.

The 16 m cover wall in the original cave is fixed. Residual angular
terrain and some visibly regular stands remain. The next terrain trial
should improve the reconstruction of the underlying 3D field. Any
candidate needs to preserve open passages, overhangs and the ability
to cut through them. A single height per column cannot do that.

### Current native route measurements

These 1280 × 720 runs use the same engine as the checkpoint, loading
the working shaders during development. One ray per pixel and a
6 km local range. Each route reports measured display intervals after
warmup. Counts over 33.33 ms use the unrounded threshold.

| Route | Median ms | p95 ms | p99 ms | Worst ms | Over 33.33 ms |
| --- | ---: | ---: | ---: | ---: | ---: |
| Sound | 44.79 | 53.86 | 55.34 | 59.76 | 329 / 329 |
| Saddle | 33.88 | 36.63 | 39.03 | 42.54 | 219 / 329 |
| Dash | 8.54 | 13.56 | 15.54 | 17.90 | 0 / 329 |
| Flowers | 30.94 | 32.93 | 33.45 | 33.45 | 2 / 89 |
| Woodland | 51.05 | 53.32 | 54.68 | 54.68 | 89 / 89 |
| Cliffs | 49.07 | 50.99 | 51.73 | 51.73 | 89 / 89 |
| Glade | 26.40 | 34.33 | 36.20 | 36.20 | 12 / 89 |
| Canopy | 39.05 | 52.37 | 55.02 | 55.02 | 73 / 89 |
| Crossing | 24.77 | 27.79 | 31.52 | 31.52 | 0 / 89 |
| Needles | 38.37 | 40.53 | 40.86 | 40.86 | 89 / 89 |
| Valley | 28.14 | 31.12 | 31.96 | 31.96 | 0 / 89 |
| Crest | 22.18 | 25.35 | 26.47 | 26.47 | 0 / 89 |

Run IDs in groups of three are `8ilganfs`, `pnguzbp4`, `o2pz5e6y`
and `zpvi2x47`. On Sound, the GPU spent 18.31 ms in the first
traversal pass and 18.10 ms in the continuation at the median. Shading
took 5.55 ms. The worst interval in the three frames following each
window shift was 55.34 ms. The ordinary flight still missed budget on
every interval. This points to sustained visibility cost.

### Final comparison with the starting engine

Run `m0asvms3` alternated the saved original executable with the
checkpoint and its working shaders. Both runs used native 1280 × 720,
the same seeds and camera paths, and 89 measured intervals per route.
The table shows median / p95 / p99 display intervals in milliseconds.

| Route | Original | Checkpoint | Median reduction | Checkpoint over 33.33 ms |
| --- | ---: | ---: | ---: | ---: |
| Needles | 70.40 / 73.65 / 74.39 | 38.20 / 40.61 / 41.45 | 45.7% | 89 / 89 |
| Valley | 45.12 / 48.57 / 49.24 | 28.69 / 30.76 / 31.67 | 36.4% | 0 / 89 |
| Crest | 23.35 / 27.17 / 28.52 | 22.53 / 25.38 / 26.56 | 3.5% | 0 / 89 |

The landscapes changed. These numbers measure the combined effect of
generation, visibility, shading, streaming and presentation. A different
number of trees or an earlier occluder can change the workload. The small
Crest difference is particularly sensitive to run variation. The replay
checks below isolate the correctness of the final plant traversal on a
fixed world. They do not attribute the whole speedup to one algorithm.

### Release check on the embedded build

`./eval release` completed on Earth 0x1002a, appearance 10. The
selected CPU runs reported 312 Rust passes, 18 ignored and 35 passing
Python tests. The separate Earth checks exercise additional fixtures
with the Earth provider active. The release build reported 65 warnings.
The selected tests include numeric fallback warnings in the instrument,
mining and settings code that should be addressed before a compiler upgrade.
These selected runs leave other workspace tests outside the check.

All twelve interactive Highlands scenarios in `highlands.UhY7L3o3`
completed, including a shared aircraft reload and two waterfall views.
The quarry shot reported 36,469 changed cells. The entire linear RGB
buffer after reload matched the post-cut buffer byte for byte. This
checks one save path in Highlands. Earth flights use unsaved sessions.

Run `ja42vpip` used a single embedded executable, native 1280 × 720
and a 6 km ray limit. Each route ran for 3,031 frames at a simulated
120 m/s with a fixed 1/60 s step. Each measured span covers about
6 km of camera travel. The times below include presentation. The last
column gives the worst of the three intervals after each terrain
window shift, followed by the worst outside those groups.

| Earth flight | Median / p95 / p99 ms | Over 33.33 ms | Over 16.67 ms | Shifts | Worst after / elsewhere ms |
| --- | ---: | ---: | ---: | ---: | ---: |
| Inlet | 46.42 / 53.83 / 56.43 | 3,000 / 3,000 | 3,000 / 3,000 | 9 | 55.72 / 62.09 |
| Trough | 45.97 / 49.97 / 51.50 | 3,000 / 3,000 | 3,000 / 3,000 | 10 | 51.87 / 57.86 |
| Basalt | 18.28 / 22.38 / 23.61 | 0 / 3,000 | 2,060 / 3,000 | 10 | 23.32 / 26.26 |

The worst intervals landed outside the 87 post-shift intervals on
all three routes. This limited sample does not rule out update stalls.
Inlet's GPU medians were 20.06 ms for initial traversal, 18.42 ms for
continuation and 5.70 ms for shading. On Basalt they were 7.00, 1.52
and 6.85 ms. These stage medians are independent samples. The main
cost difference here is finding the visible surfaces. No frame-rate
threshold was enforced by this unpaired release run.

### Final 1080p flight measurements

The executable digest in `796xixbr` matches the release check above.
These are separate streaming routes, 360 frames each, with 329 measured
intervals. Each simulated step is 1/30 s. The camera speed is independent
of real display throughput. All three use native sampling and a 6 km
limit with no experimental horizon extension.

| Route | Speed | Median / p95 / p99 ms | Worst ms | Over 33.33 ms | Over 16.67 ms |
| --- | ---: | ---: | ---: | ---: | ---: |
| Sound | 240 m/s | 93.11 / 108.98 / 111.74 | 112.08 | 329 / 329 | 329 / 329 |
| Saddle | 220 m/s | 69.93 / 74.63 / 76.47 | 78.15 | 329 / 329 | 329 / 329 |
| Dash | 425 m/s | 17.70 / 26.75 / 28.45 | 30.75 | 0 / 329 | 200 / 329 |

Sound's active buffers totalled 387,874,184 bytes, excluding textures
and driver allocations. Its median GPU times were 40.12 ms for initial
traversal, 36.14 ms for continuation and 11.95 ms for shading. The
worst interval among the three after each of four shifts was 109.34 ms.
For the 95th percentile to reach 30 fps on Sound would require an
end-to-end improvement of about 3.27×. For 60 fps it would take 6.54×.
These are frame-time ratios. They cannot predict another GPU's speed.
Dash still exposes the 6 km boundary and cannot validate high flight.

### Order of the next decisions

1. **Measure hardware headroom.** Compare native Sound, Saddle, Woodland
   and Cliffs at both resolutions. Check the actual GPU in the report.
   Separate a persistent ray cost from isolated publication stalls.
2. **Fix the skyline and distant continuity.** Preserve plant extinction,
   openings and edits across the visible join. Compare moving banks,
   climbs and descents with a longer native reference. The current
   experimental horizon fails this check.
3. **Resolve remaining grid bias.** Preserve volumetric structure and
   measure slope change at every grid phase, including in cave sections.
   A new generator may change landscapes. Save its identity explicitly.
4. **Prove gameplay and scale.** Revisit excavations after long flights
   and save cycles, including moving bodies and changed lighting.
   Per-world pitch needs a separate migration of the fixed 16 cells/m
   assumptions. High-altitude supersonic support is a research goal.

## World contract

The native address is still an integer triple. One metre spans 16 cells.
At 6 km a completely dense cube 12 km on a side would have over seven
quadrillion cells. A one-bit mask alone would use about 885 TB. The engine
therefore keeps a procedural volume and a persistent layer of edits. It
spends memory on spatial proofs, active plant instances, nearby samples and
edits. Most of those proofs can only say that a region is empty. An
inconclusive result must fall through to a finer test.

* Terrain, plant models and edits can each contribute multiple disjoint
  intervals in a single vertical column. A surface-height shortcut is
  admissible only on an interval proved monotone.
* CPU gameplay and GPU traversal share a seed, integer field rules, the
  generated plant atlas and the edit history. The CPU and WGSL still have
  separate implementations of several rules. Keep the cross-checks.
* The same seed can generate different landscapes across source versions.
  Earth and classic Highlands have different source identities. Save and
  replay checks must retain the version when comparing changes.
* The camera retains fractional position relative to its integer cell.
  At a simultaneous plane crossing, all tied axes advance. This matters
  when looking along an edge or aiming at a single block. The local ray
  range, distant approximation and high-altitude modes have separate limits.

## Square patches and rows

The most visible square edge in the original cave was **real occupancy**.
The old cover rule used the same slope estimate throughout a 256³-cell
cube. Cross one face and the slope could jump from acceptable for every
plant in a patch to unacceptable for every plant. On seed 44, changing
camera orientation retained the boundary at the same world coordinate.
One original 800-pixel transect had 636 abrupt changes at the 666 m seam.
The shared-gradient replacement had zero on that transect. This isolates a
specific failure. It cannot establish that all square shapes have vanished.

The replacement interpolates a local slope margin from shared controls
and checks the support of individual shoots, including after a cut.
The 16 m accelerator must conservatively contain those shoot decisions.
The original root grid was a second cause. Removing the slope wall leaves
that grid intact, particularly in dense stands viewed obliquely. Compare
the cardinal and oblique power of trunk locations over multiple pitches.
A low global average can hide strong rows with a different phase in each
grove. Use both the local power and the phase relative to world origin.

The new forest uses four deterministic layouts of disjoint crown disks.
The layouts share their boundary sites. A seed selects the offset and
which interior each group uses. The same trunk can extend across the old
ownership planes. Two radii give small trees enough room to offset their
larger neighbours. To locate the unique possible owner of a cell, compare
the squared horizontal distance minus the squared radius at four nearby
sites. Outside candidates are too far to cover that cell. The placement
table takes 512 KiB. A filtered climate field decides which sites grow.

The level-ground survey in `./eval quick flora` holds weather fixed across
64 seeds. It measures the power of established trunk locations at each
spacing, pooling local power before averaging. In humid conditions it
found 88,131 candidates on source 0x10024 and 88,083 on 0x10026. Lower
directional imbalance is preferable. Here are the measured powers.

| Spacing | Previous axes | Previous oblique | New axes | New oblique |
| --- | ---: | ---: | ---: | ---: |
| 7.11 m | 40.48 | 0.42 | 2.12 | 1.62 |
| 8.00 m | 14.47 | 0.35 | 1.28 | 1.33 |

Uniformly large crowns had a weaker secondary peak at 7.44 m.
The revised spacing brings that to 2.04 along the axes and 1.60 on
oblique controls. These results cover a controlled planting experiment.
They cannot rule out rows on real contours, repetitive species or
visible regularity over a long flight. Visible atlas pixels in the coastal
view at slot 5 fell from 357,824 on 0x10025 to 336,002 on 0x10026.
Revisit actual canopy cover whenever changing root spacing.

## How to read the measurements

The development machine is a Ryzen 5 7640U with integrated Radeon 760M
graphics and RADV. Short flight tests use 120 frames including warmup,
leaving 89 measured display intervals per route. The percentiles include
presentation. Per-stage timestamps are GPU measurements. Their individual
medians need not add up to the median display interval. A short run's
99th percentile is effectively its worst frame.

The original 1280×720 flight medians were 66.71 ms on Needles, 44.91 ms
on Valley and 23.78 ms on Crest. The corresponding 95th percentiles were
69.10, 48.63 and 28.03 ms. Baseline run `perf-q3yv3fxk`. These numbers
describe the old worlds. Use paired runs on the same generation for the
effect of an individual algorithm. For a different generation, check view,
content, population and work counts as well as elapsed time.

Exact traversal changes use full first-hit and RGB comparisons. Independent
CPU sampling verifies a subset of solid endpoints. A correct farther hit
could still conceal a skipped nearer cell. Motion replays, replay after
edits and independent ray tests are essential alongside the endpoint check.

## Decisions from controlled experiments

### Keep the local occupancy hierarchy

A sliding patch certifies individual terrain columns when all possible
vertical slopes have the same sign. Two 16 m layers and a separate mask
for the central 16 m square also cover exact plant atlas columns. The ray
walks empty runs before invoking the more expensive general classifier.
Crossing an unknown or occupied cell restores the full test, including
cuts. Placed voxels have an independent nearest-hit walk.

On the same Earth source `0x10024`, disabling the mask cost 50.69 ms on
the 720p walk. The first implementation cost 42.44 ms. Consuming the
initial empty interval in its own loop brought that to 38.99 ms. Banking
was essentially unchanged at 39.54, 38.96 and 39.16 ms. Development runs
`perf-ecscdtq8`, `perf-6xpcmzjt` and `perf-g4315wg1`.

### Reject a general demand cache on the main ray path

This experiment compiled 8³-cell volumes on the GPU from eight aligned
density corners, exact plant columns and support checks. All octaves use
conforming tetrahedra. Within a finest tetrahedron the signed field is
affine, even inside a cave. This made evaluating all 512 native cells
from the eight corners possible. An 8³ bit mask, 4³ subregion flags, key
and seed required 80 bytes per page. 65,536 slots plus the request queue
cost about 5.25 MiB.

On Earth `0x10025` all 62 views matched full RGB and first-hit hashes,
including motion, edits and revisits. The 720p frame medians below are
in milliseconds. Both modes allocated the same buffers. Disabling the
cache removed its lookups and page generation.

| Route | Disabled | One jump | Walk whole page |
| --- | ---: | ---: | ---: |
| Glade | 46.63 | 49.34 | 48.73 |
| Canopy | 43.41 | 44.48 | 45.76 |
| Crossing | 24.87 | 25.54 | 25.03 |
| Flowers | 43.05 | 39.62 | 39.75 |
| Woodland | 68.61 | 72.68 | 72.86 |
| Cliffs | 87.49 | 89.65 | 88.15 |

The single jump was slower on eight of nine routes, including all three
standard flights. Small differences may be noise. The repeatable flowers
gain did not justify a general lookup. Reuse varies enormously. In the
earlier footprint survey, 810,714 solid pixels in the glade shared 23,008
half-metre pages. One high view touched 730,148 distinct pages for 730,148
solid pixels. A first-hit footprint only bounds potential reuse of those
hits. It says little about intervening empty cells.

Matched captures were `visual-tszz6pw_`, `visual-27udwwtc`,
`visual-cpqbavvn` and `visual-jyh3b0hm`. Motion and terrain runs were
`perf-5h0fxfn9` and `perf-qeitqs4h` disabled, `perf-otsmaygp` and
`perf-7c6q80p4` for one jump, and `perf-huiy3q2b` and `perf-03a281bm`
for a whole page. Standard flights were `perf-hk29r915` and `perf-louxv6fa`.

### Change the volumetric density spectrum

Earth 0x10027 concentrates the fine relief in three 3D fields. The
tetrahedral knots are spaced at 8 m, 2 m and 0.5 m. Each individual
6.25 cm cell still tests the sign of the full density at its own integer
coordinate. The intermediate dyadic levels remain available to the
traversal. Their values are exact refinements of the next coarser field.
Terrain edits remain independent of the spectrum.

At a spacing of 2^k cells and amplitude a, each corner contributes an
integer in [−a, a−1] times 2^k. Interpolation uses nonnegative weights
that sum to one. Inside each tetrahedron an axis derivative is an edge
difference, bounded in magnitude by 2a−1 per cell. These bounds add
across bands, even when their extrema cannot occur together. The new
amplitudes 18, 20 and 8 reduce the unresolved interval at a 16 m knot
from [−3776, 3528] to [−3008, 2840]. The maximum unresolved change along
an axis drops from 123 to 89. This makes it easier to prove empty space
and identify columns whose density decreases strictly with height.

In 12 matched 1280×720 views, visible rock pixels changed from 2,100,298
to 2,100,337, shoots from 3,560,499 to 3,559,646 and atlas pixels from
2,081,798 to 2,081,135. The averages conceal changes to individual
surfaces. At the cliffs, mean iterations fell from 16.27 to 14.88 and
shoot support queries from 3.25 to 2.86 per pixel. On the forest
overview the iteration count fell only from 28.47 to 28.14. Compare
`visual-1mbu783y` and `visual-bngar6nl`.

| Route at 720p | Five bands p50 ms | Three bands p50 ms | Three bands p95 ms | Three bands p99 ms |
| --- | ---: | ---: | ---: | ---: |
| Glade | 45.17 | 43.38 | 53.61 | 54.63 |
| Canopy | 41.63 | 39.96 | 51.14 | 55.06 |
| Crossing | 24.64 | 23.00 | 27.74 | 29.65 |
| Flowers | 43.21 | 40.64 | 44.23 | 46.22 |
| Woodland | 68.59 | 65.21 | 69.02 | 69.89 |
| Cliffs | 88.61 | 71.50 | 76.24 | 77.68 |
| Needles | 41.87 | 39.89 | 43.40 | 43.82 |
| Valley | 34.95 | 32.02 | 35.29 | 35.78 |
| Crest | 27.74 | 25.33 | 28.33 | 28.99 |

These are single runs with worktree shaders on the integrated GPU.
The generator, amount of traversal and shader all change together.
Run pairs were `perf-27sn4_qt` / `perf-l5jkgrbo`, `perf-eyogicf7` /
`perf-vp1i6c2a`, and `perf-bhjq2h5e` / `perf-hx5kkfys`. The crossing
used a 425 m/s camera with 50 ms simulation steps. Four window
publications transferred 15,854,524 bytes after startup. This one
high, mostly open flight cannot establish sustained performance over
forests, at ground level, or on arbitrary seeds.

The five galleries `bngar6nl`, `7es6evu5`, `95le8aa0`, `7lar8ge1` and
`54qf2un6` covered 80 captures and 26,257 sampled solid endpoints with
zero disagreements. Remaining concerns include regularly spaced groves,
high-frequency aliasing in vegetation and the finite 6 km view. Extending
the view with a radial roof model reveals a discontinuity in the colour
and frequency of distant vegetation. Blending the distant pigment model
onto native terrain from 3.6 km softened the join but visibly reduced
canopy detail. This variant was rejected. Compare slot 9 in
`visual-n6z7xvo2` and `visual-an88vv8i` at four rays per pixel.

### Separate traversal from materials

On the same Earth source `0x10027`, three changes kept all 80 first-hit
buffers and RGB frames identical to the three-band captures.

* A mixed 64 m tile stores a 9 × 9 grid of potential tree owners in
  two vertical halves. Four candidates per height range fit in one
  byte per grid point. This costs 21 additional 32-bit words per slot.
  The first experiment used 81 words. Both versions still query the
  individual, editable tree when a candidate could occupy the cell.
* A shoot can only attach to a positive soil sample within 18 cells
  below it. Translate that whole vertical interval with the ray.
  Its maximum inherits the same directional upper derivatives as the
  field. If the upper bound stays nonpositive, none of the translated
  columns can grow shoots there. Clip before the interval leaves the
  region where the bound is valid. The largest benefit was at cliffs.
* Split the local compute renderer into intersection and material
  passes. Write the integer crossing count, face axis and plant token
  to eight bytes per pixel. Neighbouring pixels shade together again
  after expensive rays finish their continuation queues. Reconstruct
  the contact using the same integer crossing comparison, including ties.
  This reuses the colour buffer. The GPU timing for `resume` includes
  the material pass in this implementation.

The middle and right columns isolate the effect of enabling the extra
material pass. The combined shader comparison retained an empty dispatch.
Each entry is from 89 timed display intervals, in ms, at 1280 × 720.

| Route | Original p50 | New traversal p50 | Split p50 | Split p95 | Split p99 |
| --- | ---: | ---: | ---: | ---: | ---: |
| Glade | 43.38 | 42.64 | 41.26 | 46.61 | 47.62 |
| Canopy | 39.96 | 39.30 | 38.66 | 50.41 | 54.40 |
| Crossing | 23.00 | 23.03 | 21.29 | 25.92 | 30.88 |
| Flowers | 40.64 | 39.42 | 37.55 | 41.40 | 42.09 |
| Woodland | 65.21 | 62.58 | 60.72 | 64.02 | 66.20 |
| Cliffs | 71.50 | 65.19 | 63.83 | 67.80 | 69.18 |
| Needles | 39.89 | 39.83 | 36.64 | 39.90 | 40.87 |
| Valley | 32.02 | 30.73 | 29.27 | 32.27 | 33.13 |
| Crest | 25.33 | 24.44 | 23.94 | 26.58 | 28.04 |

Runs with the combined shader were `xegef8f4`, `gx2vsv1z`, `swqo12de`.
The split pass used `7wh3ceqx`, `8tdvn5x3`, `02ap1_cb`. Single pairs
cannot resolve small differences reliably. The split was faster on all
nine route medians. Six still exceeded 33.33 ms at the median.

The local hit audit now checks occlusion independently. It records up
to 64 integer directions per view, then uses the CPU's cell-by-cell
walk on the same rays. Views `nwh9sp42`, `jgekwpid`, `wkv9f2jg`,
`gko1ya50`, `uds9yghz` had no disagreements on 943 complete dry rays
and 3,350 prefixes covering 6,864,035 cells. This is a sampled test.
The complete image comparisons still matter. Water intersections need
separate coverage.

### Keep temporal display sampling experimental

The comparison uses the 30-pose walking, banking and approach sequence
on Earth 0x10027 at 1280 × 720. A spatial reference integrates 16 native
rays per pixel, including at silhouettes. Its mean edge contrast is 4.267.
The native row samples the centre of every pixel. Temporal2 traces one
phase of a 2 × 2 lattice while moving, using a complete frame on reset.
The numbers describe errors relative to the 16-ray reference on a
0–255 scale. Change error compares the difference between images over
27 consecutive pairs within the same shot.

| Sampling | Mean absolute channel error | Edge contrast | Edge error | Change error |
| --- | ---: | ---: | ---: | ---: |
| Native | 4.068 | 7.457 | 6.026 | 6.111 |
| Previous Temporal2 | 3.353 | 4.011 | 4.233 | 5.019 |
| Energy average | 3.130 | 3.513 | 3.910 | 4.636 |
| Energy average and contrast recovery | 3.168 | 4.067 | 4.020 | 4.707 |

The new reconstruction averages approximate radiance from nearby
samples, rejects reprojected history at inconsistent depths and limits
colour excursions in a luminance and chroma space. Two history planes
swap roles, avoiding a copy of the whole frame. The energy average
scored best on mean error but blurred the vegetation. Partial contrast
recovery preserves more of the branches and shoots at a modest cost
in mean error. Replaying three archived sets of raw samples took more
time while leaving the mean error nearly unchanged at 3.128.

None of these scores establishes an invisible transition. A pixel can
have small average colour error while moving from a twig to the sky.
Examine thin silhouettes, sideways motion and the change to a full
frame at rest. Native is still the default. Galleries in order were
`5um8pbqh`, `2s_rkncy`, `d2tf25q8` and `o8rlfrc2`. The 16-ray
reference was `6smodr1u`.

### Give small growing sites mature trees

Earth 0x10028 adds three narrow mature crowns. The smaller sites had
previously selected from young and short models. Each new crown fits
its own exclusion disk, with the same native atlas for rays, collision
and destruction. The humid level-ground test still found 88,083
candidates across 64 seeds. The model change increased visible tree and
shrub pixels from 2,081,135 to 2,128,429 in the 12 fixed views at 720p.
The increase was 2.27% relative to previous coverage. Rock changed from
2,100,337 to 2,099,676 pixels and shoots from 3,559,646 to 3,513,834.
The change represents additional occlusion as well as different tree
sizes. See galleries `nwh9sp42` and `fe02ek52`.

One alternative walked multiple consecutive atlas pages within an
instance, amortising the search for the owner. It retained identical
first hits and RGB on 24 views. Woodland improved by 1.35 ms but flowers
slowed by 2.79 ms, canopy by 1.86 ms and the crossing by 1.10 ms at
720p. The extra inner loop was dropped.

### Remove periodic flower centres

On 0x10028 the centre of a flower was restricted to the four middle
positions of each 4 × 4 group of columns. The proposal could never
cross an ownership line. Earth 0x10029 permits all 16 positions. At
most four proposals can reach the current column. Squared distance,
then the unsigned site hash, choose one. Stems vary in height and
tolerance for slope independently of the hue of their colony. The
same integer rule determines the CPU material and native GPU contact.
Shoots still require an uncut path to soil.

Across the 12 fixed views, shoot pixels rose from 3,513,834 to
3,575,964. Ground fell from 2,099,676 to 2,036,193. Atlas pixels
rose from 2,128,429 to 2,128,873. The particularly dense lakeside
flower bank in slot 3 is still a demanding case for aliasing. Across
92 views, 28,889 sampled solid contacts, 1,018 complete dry rays and
4,004 dry prefixes agreed with the CPU. The ray check visited 8,271,004
cells. Galleries were `8p6qy0j4`, `qtub4sh_`, `v9r_s3x7`, `uz7i4tgm`,
`6vkh_2l9` and `wmc0gm55`.

### Integrate cloud light along the ray

The flat Earth renderer has a moving volume between 1,450 m and
2,750 m. Fixed vertical samples produced stripes at grazing angles.
The replacement integrates at increasing distances along a ray. It
clips the interval to the eye, the deck boundaries and the nearest
contact. A common advected field also drives approximate illumination
on the ground and ocean. This is a visual model. The cloud heights
do not follow the flight weather simulation yet.

For unobstructed paths the local renderer interpolates radiance and
transmittance separately from a grid spaced three pixels apart. It
borrows the ray queue after all continuations finish. A contact inside
the cloud needs its own truncated integral. A comparison with direct
integration changed mean channel values by 0.124 / 255 on the weather
replay and 0.098 / 255 on the fixed replay, retaining identical first
hits in all 24 frames. The largest individual channel error in the
weather replay was 42. Clear and heavily overcast settings also gave
identical native first hits. See `mgnb_wth`, `0rw3d82b`, `rmtmq_u1`
and `qgscb2l8`.

| Route at 720p | Direct p50 ms | Shared p50 ms | Shared p95 ms | Shared worst ms |
| --- | ---: | ---: | ---: | ---: |
| Glade | 43.38 | 42.29 | 48.61 | 49.19 |
| Canopy | 37.72 | 38.00 | 49.47 | 52.66 |
| Crossing | 38.04 | 24.14 | 28.05 | 33.41 |
| Flowers | — | 39.40 | 43.48 | 46.18 |
| Woodland | — | 63.06 | 65.91 | 66.86 |
| Cliffs | — | 62.64 | 66.13 | 67.65 |
| Needles | — | 38.71 | 42.36 | 43.48 |
| Valley | — | 28.22 | 31.30 | 31.81 |
| Crest | — | 23.48 | 27.08 | 27.50 |

Direct integration was timed only on the motion set, `perf-dugn236k`.
Shared runs were `perf-9rjcfey0`, `perf-kub80s8e`, `perf-u_35amay`.
The large gain on the crossing is specific to a view full of clouds.

### Measure the finite view

The default native renderer has a visible circular cutoff at 6 km.
The optional horizon fills the sky behind this aperture with a
radial surface approximation extending to 147,456 m. The 10 km
native reference and 6 km preview used identical cameras on a
six-frame coastal descent. The error rises abruptly just past
the aperture. Each row is weighted by native first-hit count.

| Slant range in metres | Reference hits | Mean absolute channel error out of 255 |
| --- | ---: | ---: |
| 5850–6000 | 27,203 | 0.210 |
| 6000–6150 | 26,465 | 5.833 |
| 6150–6600 | 72,857 | 7.017 |
| 6600–8000 | 177,015 | 8.197 |
| 8000–10000 | 169,746 | 10.466 |

In the first view, plants in the 6000–6150 m band had mean error
15.86, water 1.58. Edge contrast in the band fell from 8.49 to 5.77.
This is still a visible change for flight. The comparison omits
unresolved sky in the native reference, including legitimate terrain
past 10 km, and the 12.5 cm next to either side of the aperture.
The 10 km reference uses flat coordinates. The optional horizon bends
beyond 6 km. Compare `visual-vv2ag2ji` and `visual-ajtlpy2h`.

### Compile a wider volume without allocating half a billion cells

The first implementation of the walking volume held a bit for each
cell in a 16 × 32 × 16 m box. The replacement covers 64 × 32 × 64 m.
It reuses the plant atlas at the leaves. Each horizontal address
stores a pair of 16 m terrain intervals and one pointer for each
of those layers. A signed nine-bit displacement lets the root belong
to the layer below. The other 23 bits select a vertical bit string
in the model. Only the shared 4 × 4 and 16 × 16 column groups need
the dense vertical masks. A negative result certifies air. A possible
contact still goes to the full native classifier and edit journal.

For a fixed X and Z, an ascending column crosses at most three
tetrahedra of the 16 m control. The two horizontal phases determine
which middle edge it uses. If the smallest of these three downward
density changes exceeds 89, the residual cannot reverse the slope.
A column starting in air then needs at most its lowest 18 cells tested
for shoots rooted below it. An uncertain column gets no such shortcut.

The glade reported 280,300,416 active buffer bytes, up by
11,517,952 bytes. This count excludes driver allocations. The same
92 views matched full RGB and first hits across both implementations.
See `wb2he_op`, `r1cgrpb8`, `0mad4abc`, `jgb6ksna`, `jjx6x0b3` and
`kpu12qhk`. Two additional banking sequences at the base and top of
the clouds had change error 0.170 / 255 across 22 adjacent pairs
against the independent per-pixel cloud integral, `ee97stni` and
`vheq14ct`.

| Route at 720p | Previous p50 ms | Wider p50 ms | Wider p95 ms | Wider worst ms | Intervals over 33.33 ms |
| --- | ---: | ---: | ---: | ---: | ---: |
| Glade | 42.29 | 32.38 | 42.42 | 45.06 | 38 / 89 |
| Canopy | 38.00 | 38.38 | 51.42 | 54.85 | 68 / 89 |
| Crossing | 24.14 | 25.58 | 29.96 | 31.68 | 0 / 89 |
| Flowers | 39.40 | 32.32 | 36.54 | 37.23 | 35 / 89 |
| Woodland | 63.06 | 63.44 | 67.92 | 68.57 | 89 / 89 |
| Cliffs | 62.64 | 62.95 | 66.19 | 67.84 | 89 / 89 |
| Needles | 38.71 | 38.31 | 41.25 | 42.53 | 89 / 89 |
| Valley | 28.22 | 28.81 | 32.05 | 32.30 | 0 / 89 |
| Crest | 23.48 | 23.49 | 26.89 | 28.13 | 0 / 89 |

The wider runs were `perf-8yhkzr6r`, `perf-vr9nantv` and
`perf-j5robepd`. They separate continuations from shading. The woodland
GPU spent 49.45 ms in its primary trace and 5.83 ms continuing rays.
The cliffs spent 22.78 and 30.47 ms. Shading medians were 6.96 and
6.22 ms. An ideal zero-cost shader for all material and sky lighting
would still leave traversal above 33 ms on both routes.

During a trial of a shorter crossing calculation in the walking volume,
woodland had one 224.76 ms display interval in `perf-uyyvp1gf`.
There was no window shift. The 66 asynchronous GPU samples reached
64.95 ms at p99, and the long frame recorded 1.23 ms of preparation.
These streams are unpaired. The cause of that stall is unresolved.
The same trial took 29.99 ms at the median on flowers and 63.92 ms
in woodland. It retained exact RGB and first hits on 50 captures.
Extending the same crossing calculation to short boxes in the main
traversal matched 62 captures, with 30.74 ms on flowers and 63.05 ms
in woodland. See `perf-7hayivks`. The small timing difference warrants
another run before changing the general-purpose traversal.

### Move the walking volume ahead of the eye

An initial trial on Earth 0x10029 added a 4 m horizontal group and
displaces the local volume by up to 16 m along each horizontal axis.
It leaves at least 15 m behind the camera in any orientation. A turn
only changes which samples are available for skipping. Each group
holds a union of the two ends when it crosses the wrap in memory.
Every jump stops at the actual edge of the volume.

All 92 native frames matched the previous first-hit buffers and RGB.
The independent CPU walks counted 1,018 complete dry rays and 4,004
prefixes covering 8,271,004 cells in total. See `dnqc15df`, `4uzy9zs7`,
`enxqtjqt`, `n89ltju1`, `at_h7dr2` and `yuwjt34l`.

| Route | Native 720p p50 / p95 ms | Temporal2 1080p p50 / p95 ms | Temporal2 worst ms | Temporal2 over 33.33 ms |
| --- | ---: | ---: | ---: | ---: |
| Glade | 29.17 / 37.54 | 22.56 / 29.20 | 29.82 | 0 / 89 |
| Canopy | 37.98 / 49.61 | 27.09 / 35.71 | 39.29 | 8 / 89 |
| Crossing | 24.29 / 29.22 | 22.45 / 26.86 | 29.08 | 0 / 89 |
| Flowers | 28.43 / 32.02 | 22.36 / 25.60 | 28.05 | 0 / 89 |
| Woodland | 63.37 / 67.07 | 41.26 / 44.99 | 45.54 | 89 / 89 |
| Cliffs | 63.05 / 66.28 | 45.32 / 48.51 | 50.66 | 89 / 89 |
| Needles | 38.01 / 41.26 | 29.60 / 32.86 | 35.32 | 3 / 89 |
| Valley | 30.04 / 32.71 | 22.52 / 26.43 | 28.39 | 0 / 89 |
| Crest | 23.50 / 26.59 | 17.13 / 20.88 | 21.67 | 0 / 89 |

The columns have different sampling budgets and resolutions. At
1080p, Temporal2 casts 518,400 primary rays per moving frame after
the reset. Native 720p casts 921,600. The independent 1080p resolve
costs about 1.6 ms. The unfiltered native path remains the default.
The native runs were `mpwk40k4`, `kucj21ly` and `8r52f4ww`. The
Temporal2 runs were `m7rav1gq`, `o62mfhdm` and `m7ypnqzc`.

### Let a stopped view converge

The optional display mode now visits four quadrants inside each
pixel. When the camera stops, its two existing history records hold
the latest depth, resolved colour and three previous RGB8 samples.
The fourth sample arrives from this frame. Each visit discards the
oldest sample. A restart can reproject the resolved colour and latest
depth. A camera cut still resets the history.

On the 48-frame stop and reversal, the mean absolute channel error
against four rays per pixel fell from 4.386 on arrival to 0.202 after
16 still frames with Temporal2. It stayed there with zero change
error through the last stationary frame. At 30 fps convergence takes
about 0.53 seconds. Temporal3 takes 36 frames. Packing only seven bits
per channel previously left a floor of 0.587. The stopped view borrows
the unused confidence byte to preserve all eight bits. Compare
`mdee4anp`, `omggvg7z`, `73e6dtx1`, `xu4zpoeq` and `16veco7d`.
This scene has fixed light and simulation time. Moving water, rapid
weather changes and disturbed vegetation may still leave trails.

On a separate 30-frame 720p motion replay, the 16-ray reference
`tdoypdwj` had edge contrast 4.412. The error scale is 0–255.

| Mode | Gallery | Mean error | Edge contrast | Edge error | Change error |
| --- | --- | ---: | ---: | ---: | ---: |
| Native | `purdvaz0` | 4.125 | 7.564 | 6.105 | 6.226 |
| Temporal2 | `ti0dh8f1` | 3.304 | 4.008 | 4.097 | 4.716 |
| Temporal3 | `4vtm2ad5` | 4.069 | 3.631 | 4.599 | 5.869 |

Temporal2 retains less fine detail in grass, flowers and branches
than the reference. See frame 6 of the walk. The lower mean error
is encouraging but a visible loss of detail still fails the goal.

### Keep the walking volume in world space

Doubling its width and depth to 128 m helps woodland much more than
the other routes. Each native XZ column retains a pair of 16 m rock
intervals. A single backwards index locates seven words in the plant
atlas. Two presence bits and a ten-bit signed lift distinguish vertical
locations. If two different trees occupy the same column, the coarser
masks retain both and the leaf requests exact traversal. This saves
16 MiB over one index per slab. The final volume uses 51,462,144 bytes
for 4,194,304 columns and their hierarchy.

The first version followed the eye in 16 m steps. A vertical boundary
crossing discarded all 4.2 million columns. On the flower descent the
same frame at 5.9831 m took 47.36, 47.44 and 41.67 ms in three runs.
It still took 47.20 ms with the compact index. A second stall followed
the bank through the canopy at 78.6956 m. An ordinary median concealed
both stalls.

Every 4 m square now places its storage using the local roof estimate.
Neither a ray nor a gameplay query can accept that estimate as solid.
An uncertain column defers to the complete 3D classifier. The vertical
bit planes wrap by slab parity. Even when a toroidal edge cuts a group
in two, each end retains its own base and traversal stops at the edge.
The group union can only shorten an empty jump.

| Matched camera | Moving base | Terrain base | Largest update after startup | Full rebuilds after startup |
| --- | ---: | ---: | ---: | ---: |
| Flowers, frame 40 | 47.20 ms | 28.58 ms | 65,280 columns | 0 |
| Canopy, frame 75 | 60.45 ms | 31.78 ms | 130,304 columns | 0 |

These frame indices include warmup. They are observations at the same
eye, independent of the 89-interval statistics below. The comparisons
used `2x5zi6wd` and `rm512tst` before, `2e5rm0b0` and `zhw6xt0t`
after. The canopy still reached 55.15 ms at frame 32. No full rebuild
occurred there. The 92 image and first-hit pairs were identical across
`te9tirxu`, `89ujke8q`, `7ybec22_`, `posoiy4z`, `29xg8sas` and
`f4bb9ztt` relative to the original Earth 0x10029 captures.

| Route | Native 720p p50 / p95 / p99 ms | Native over 33.33 ms | Temporal2 1080p p50 / p95 / p99 ms |
| --- | ---: | ---: | ---: |
| Glade | 27.30 / 37.14 / 39.05 | 24 / 89 | 22.09 / 28.74 / 30.81 |
| Canopy | 38.35 / 50.18 / 55.15 | 66 / 89 | 29.15 / 35.83 / 38.81 |
| Crossing | 23.70 / 28.65 / 30.06 | 0 / 89 | 22.00 / 27.00 / 28.40 |
| Flowers | 29.23 / 32.63 / 32.84 | 0 / 89 | 22.60 / 25.58 / 26.09 |
| Woodland | 49.65 / 53.09 / 54.40 | 89 / 89 | 34.11 / 37.71 / 39.49 |
| Cliffs | 61.80 / 65.13 / 65.51 | 89 / 89 | 44.18 / 47.92 / 49.96 |
| Needles | 38.11 / 41.27 / 41.73 | 89 / 89 | |
| Valley | 28.00 / 31.71 / 32.72 | 0 / 89 | |
| Crest | 22.66 / 26.04 / 26.63 | 0 / 89 | |

The native flights used `e8jd74lt`. Temporal2 used `u_ws5ulu` and
`ejzgm6y1`. In a separate **native 1080p** trial before the vertical
change, all nine medians were over 48 ms. The cliffs reached 127.82 ms
at the median. See `sxe1128f`, `zlqsj5p1` and `5ac4lqvj`. Faster
woodland walks leave a substantial performance gap at full resolution.

Two attempts to redistribute long rays failed. Moving the far-ray
split to 16 steps and allowing 40 more before a second split took
64.52 ms on cliffs. Charging extra for support queries, tree visits
and shoot classification took 65.60 ms. Both matched native hits and
RGB in their respective 12 and 42 paired frames. See `jr0o9hdh` and
`uewef2gt`. Both changes were removed.

### Keep the native cache inside smaller storage bindings

At 720p on the cliff flight the terrain, nearby columns and instance
records together occupied over 200 MiB. A device can have enough memory
for the whole scene yet reject a single large storage binding. The
geometry buffer now holds the wake and wave data, full plant records
and the walking volume. The terrain buffer keeps the density controls
and certificates. The renderer chooses the largest power-of-two walking
patch that fits the binding limit, down to no patch. The same cell
classifier answers any query outside that patch.

On the nine short flights (`9jkz3wny`, `csjf4ri_`, `trxoqpa3`) all
patches were 2,048 cells across, or 128 m. The two largest allocations
on cliffs were 102,744,000 and 115,657,280 bytes. Both fit within
128 MiB, though total active buffer use was still 365,588,240 bytes.
This is a size check on the development adapter. It cannot establish
performance or allocation success on a second device. A very large
number of mixed tiles can still exhaust an individual binding.

The split matched all RGB and native hit buffers in 92 paired views
of source `0x10029` (`bs37ba4y`, `ca6cwlpu`, `2zb24pry`, `yn6g3pbc`,
`xshszi5w`, `esxlrvwu`). Cliffs took 63.74 ms at the median compared
with 61.80 ms in the previous run. There is no measured speedup here.
An alternative that packed each plant record into 16 bits spent more
time recovering instance attributes in the shader. The split keeps
the full record.

### Simulated clouds and rainfall

The simulator can produce a wet cloud deck well before it produces
rain. At two simulated seconds a rain preset had thousands of cloudy
cells and zero raining cells. A separate procedural rain layer applied
after the cloud integral was still darkening the scene. The local
solver now supplies cloud water and precipitation together for each
ray interval. Fixed replay can advance the forecast and interpolate
between two consecutive snapshots. At 148–150 seconds the coastal run
had 88 rain cells and a peak rate of 0.896 mm/h. Peak rate anywhere in
the volume does not establish rain at the aircraft.

In early tests three out of twelve views inside young clouds and one
out of six over the coast failed the contrast check. A directional
sky term and a forward scattering lobe restored a light gradient
without changing the check. See `5n7w6y02`, `umcj6_1i`, `sz3h78uf`,
`ioillox5` and `ork9ptgd`. These are held forecasts. The lighting
model is approximate and the replay does not time live weather.

Changing just the second mist integral removed the repeating bright
streaks over the inlet at 702 m in the same forecast. Compare frame 5
of `d3t1jel9` and `6jdpuq_f`. The original overlay used the product
of two horizontal waves and accumulated after the simulated cloud.
The local solver now owns its optical column, with the procedural
fallback retained for static skies. Some light still passes through
thick cloud. A zero-contrast scene is possible in real flight.

### Give shoots a physical height

In a shallow gradient, a fixed signed density interval can extend
arbitrarily far in space. Source `0x1002a` limits each shoot by both
its density threshold and a height of 2 to 11 native cells. A flower
can form its head at the physical tip. The maximum upright length
is 68.75 cm. The air certificate still includes nearby taller stems
when moving laterally. The CPU checks each intervening cell, whereas
the GPU can use a bound over a strictly increasing density interval.
Edits in a potential root path require the full support test.

On 92 views (`cpgbar8c`, `x6_ec70q`, `11i1uz05`, `eo677q71`,
`v5cjsbgq` and `308lwiiu`), 28,890 solid samples and 8,271,199
cells on 1,018 complete dry rays and 4,004 prefixes agreed with the
CPU. Growth changed the native cells in 10 of 12 fixed images.
The camera on the cliffs went from 2.38 to 1.47 support samples per
pixel. The original and revised generator require different workloads.

| Native 720p, ms | Earlier p50 | Revised p50 | Revised p95 | Revised p99 |
| --- | ---: | ---: | ---: | ---: |
| Glade | 28.51 | 28.00 | 37.49 | 38.41 |
| Canopy | 39.30 | 39.67 | 52.40 | 56.49 |
| Crossing | 24.56 | 25.01 | 29.49 | 35.02 |
| Flowers | 30.62 | 30.82 | 33.91 | 34.95 |
| Woodland | 50.44 | 55.05 | 58.71 | 60.15 |
| Cliffs | 63.74 | 50.63 | 54.04 | 54.49 |
| Needles | 38.15 | 40.41 | 44.12 | 45.14 |
| Valley | 29.56 | 28.69 | 31.44 | 32.83 |
| Crest | 23.35 | 22.66 | 26.14 | 28.85 |

See `y8p40eq4`, `yhub5fjm` and `1lmep_nr`. The expensive part of the
woodland run was the initial visibility pass (38.18 ms GPU median).
The cliffs split their cost between that pass and continuations
(20.56 and 20.33 ms). No claim of a general speedup follows from
the faster cliff traversal.

### Compact the work left by the walking volume

The first GPU pass walks the nearby volume with only a native cursor
and enough information to prove a hit. It can finish rock, a shoot
with known physical support or a tree above the proven ground band.
Any possible intersection with an edit on the path or under the shoot
goes to the general walk. Uncertain cells, the ends of the living
volume and excavations still use the full classifier. Edits elsewhere
no longer disable this path. The runway has a distinct bounds format
and uses the conservative fallback.

The remaining pixels enter a compact queue with a 32-bit cursor and
a pixel index. Each cursor preserves the exact integer crossing on one
axis of the original quantized ray, plus the work already spent. The
same four-word slots are reused by subsequent passes. Producers and
consumers touch disjoint word pairs within a pass.

All 92 first-hit buffers and RGB images matched the prior walk. These
are the same views and generator as the shoot comparison above. Native
720p results from `fbr3ez8_` and `43z48xbw` follow. The canopy, flowers
and cliff deltas are small relative to run variation. The glade and
woodland are the useful results. This path is normally off in flight.

| Route | Previous p50, ms | New p50 | New p95 | New p99 |
| --- | ---: | ---: | ---: | ---: |
| Glade | 28.00 | 25.37 | 34.51 | 36.16 |
| Canopy | 39.67 | 38.06 | 52.88 | 56.82 |
| Crossing | 25.01 | 24.50 | 28.10 | 31.93 |
| Flowers | 30.82 | 29.10 | 31.71 | 32.70 |
| Woodland | 55.05 | 49.50 | 53.27 | 54.58 |
| Cliffs | 50.63 | 48.89 | 52.20 | 53.18 |

### Flight over many local window updates

Each 12-second simulated route includes 329 measured intervals after
warmup. Sound and Saddle are subsonic views over forest on this version
of the world. Dash starts above cloud. Native means one primary ray per
pixel. Temporal2 uses one pixel per 2 × 2 group during continuous motion.
The frame budget of 33.33 ms is a diagnostic threshold. See the 24
keyframes in `j6gydo7o` and the exact camera fixtures in
`renderer/tests/earth_stream/`.

| Route, simulated speed | Output | Sampling | p50 / p95 / p99, ms | Over 33.33 ms | Worst after update / elsewhere, ms |
| --- | --- | --- | ---: | ---: | ---: |
| Sound, 240 m/s | 720p | Native | 50.15 / 56.69 / 58.45 | 329 | 57.68 / 64.20 |
| Saddle, 220 m/s | 720p | Native | 39.92 / 43.51 / 45.78 | 329 | 44.79 / 49.90 |
| Dash, 425 m/s | 720p | Native | 8.95 / 14.20 / 15.46 | 0 | 15.41 / 18.39 |
| Sound | 720p | Temporal2 | 18.11 / 22.06 / 23.73 | 0 | 22.21 / 28.39 |
| Saddle | 720p | Temporal2 | 15.62 / 18.25 / 21.38 | 0 | 18.75 / 25.41 |
| Dash | 720p | Temporal2 | 6.27 / 8.98 / 11.26 | 0 | 8.33 / 14.64 |
| Sound | 1080p | Temporal2 | 35.69 / 41.28 / 42.54 | 280 | 40.57 / 47.54 |
| Saddle | 1080p | Temporal2 | 30.33 / 33.72 / 36.01 | 28 | 33.80 / 40.57 |
| Dash | 1080p | Temporal2 | 12.23 / 16.49 / 18.32 | 0 | 16.60 / 21.57 |

See `iwjv2ejs`, `nqb95asg` and `j8qhyrr1`. The 1080p run preceded
cleanup of the walking shader. There were 4, 4 and 8 measured window
updates respectively. The last column considers the first three
display intervals after each update. On the two low routes even
ordinary frames missed budget. The GPU spent 23.77 + 17.71 ms on
initial traversal and continuations on Sound, 19.93 + 11.51 ms on
Saddle. This makes traversal the priority. These samples have little
power to exclude rare streaming stalls.

Dash shows a visibly circular limit to the ground. The high speed is
partly a result of terminating rays at 6 km. No 3 km altitude operating
claim follows. The renderer and local publication are under test here.
The routes do not establish the flight model, moving cloud cost, an
imperceptible display transition, or sustained play after heavy edits.

### Earlier whole-engine comparison with the original checkout

Run `k3wqwlkq` alternated each 720p route between the saved executable
from the start of the audit and the revised version. Both were native.
Each column reports p50 / p95 / p99 frame intervals in milliseconds.

| Route | Original | Revised | Change in p95 |
| --- | ---: | ---: | ---: |
| Needles | 68.94 / 72.22 / 73.97 | 38.07 / 40.87 / 42.62 | −43.4% |
| Valley | 44.87 / 48.10 / 49.14 | 28.36 / 31.39 / 31.67 | −34.7% |
| Crest | 23.39 / 27.27 / 28.84 | 22.15 / 24.59 / 25.11 | −9.8% |

This is an end-to-end comparison on one machine. World generation
changed along with visibility, lighting and streaming. The same seeds
and cameras impose different rendering work. The results support
continuing the engine work. They cannot predict performance on a second
GPU. Needles still exceeded 33.33 ms on every measured interval.

### Align the snowline on plants and soil

The visible white points over orange understory during the bank came
from a second snow balance for branches. The canopy used 390 metres
per unit of regional warmth. The ground used 2,010 metres, precipitation
and an aridity penalty. Stems ignored snow. Appearance 10 shares the
regional balance and allows each surface to retain a different amount.
The change leaves voxel positions and edit identity intact.

On 78 views (`yv_iq55f`, `f4482ggf`, the motion replay and
`mxzpdprw`), every native first-hit buffer matched. Compare image 20
of `ei5ilqp0` and `hmqfyzyd` at four samples per 1080p pixel. The
original appearance, single sample and reconstructed replays are
`ei5ilqp0`, `3vor0544`, `it1ivisa`. Their counterparts with the
revised materials are `hmqfyzyd`, `yohnh6cn`, `xt4gufk5`.

On the eleven adjacent intervals through the turn, the mean absolute
error of single-sample changes fell from 22.06 to 8.17 luma codes.
Each run uses the four-sample reference for its own material model.
This measures susceptibility to aliasing. It gives no credit for
preserving the original contrast. With the revised materials, temporal2
gave 6.12 codes but retained only 2.87 of 5.35 reference edge contrast.
Individual distant crowns visibly merge. Keep reconstruction opt-in.

The native route medians in `x02lfxhp` were 48.47 ms, 40.20 ms and
8.53 ms for Sound, Saddle and Dash. The small differences from prior
runs are inconclusive for timing. No snowfall or snow transport is
simulated by this material rule.

### Native 1080p before adaptive traversal on the Radeon 760M

On Earth 0x1002a with appearance 10, the embedded production build
passed the selected regression checks (309 Rust, 35 tooling, 18 Rust
ignored). On the three 720p routes in `g0csqamj`, Needles missed
33.33 ms on all 209 intervals. Valley and Crest missed on zero.
Medians were 39.31, 28.38 and 22.69 ms. The 24 stream keyframes
matched both hits and RGB in `atey7_n2`. In a separate 16-view
unselected capture `3kv2uh0i`, the CPU found zero disagreements in
4,609 solid endpoints, 14 complete dry rays and 708 prefixes.

This second set of runs used the same production executable at
1920 × 1080. One primary per pixel, native 6.25 cm world, 6 km range,
no horizon extension. Each of the three stream routes has 329 measured
intervals. Each other route has 89. Values include presentation.

| Route | Median ms | p95 ms | p99 ms | Worst ms | Above 33.33 ms |
| --- | ---: | ---: | ---: | ---: | ---: |
| Needles | 82.26 | 86.48 | 87.39 | 87.39 | 89 |
| Valley | 58.71 | 62.05 | 63.38 | 63.38 | 89 |
| Crest | 46.64 | 50.54 | 52.01 | 52.01 | 89 |
| Glade | 50.76 | 68.25 | 69.52 | 69.52 | 89 |
| Canopy | 76.66 | 103.07 | 109.58 | 109.58 | 89 |
| Crossing | 53.88 | 59.26 | 61.01 | 61.01 | 89 |
| Flowers | 61.83 | 65.01 | 66.51 | 66.51 | 89 |
| Woodland | 105.59 | 112.75 | 115.87 | 115.87 | 89 |
| Cliffs | 102.17 | 105.67 | 107.63 | 107.63 | 89 |
| Sound | 101.58 | 114.42 | 117.01 | 119.03 | 329 |
| Saddle | 82.66 | 88.11 | 92.85 | 96.46 | 329 |
| Dash | 17.43 | 26.85 | 29.91 | 33.33 | 1 |

Run IDs in table order are `559ghfx4`, `dva5psq0`, `kqu8o6us`
and `ld49_qeg`. Counts use unrounded intervals. For Sound, the GPU
stage medians were 50.48 ms tracing, 34.75 continuing stalled rays
and 11.70 shading. The renderer reported 387,874,184 active buffer
bytes for this route, excluding textures, driver and application memory.
The 760M shares memory bandwidth with the CPU.

For 95% of measured Sound intervals to fit a 30 fps budget on this
workload requires about 3.4× better end-to-end throughput at p95.
For 60 fps the ratio is 6.9×. Frame-time ratios do not translate
directly into GPU specifications. Test the identical checkout and
settings on the second machine before making a hardware recommendation.
Dash remains visually incomplete.

### Uneven slopes remain in the rock

The cover discontinuity on seed 44 was one specific fault. A separate
field measurement found a bias towards abrupt changes in terrain slope
at 64 m and 16 m boundaries. The CPU alone reproduces it. In
`world/tests/earth_ranges.rs`, two perpendicular 1,024 m transects
per region sample the uppermost solid at native precision every metre.
At each sample, measure the absolute value of
`h(x+1) + h(x-1) - 2 h(x)` and cap it at one metre so a single
precipice has limited influence. Group exclusively by grid alignment.
The table shows means in millimetres, averaged over the two directions.

| Seed | 64 m | Other 16 m | Odd metre | Trial 64 m | Trial other 16 m | Trial odd metre |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| 3744885251 | 267 | 121 | 39 | 150 | 75 | 34 |
| 2715813613 | 148 | 71 | 44 | 109 | 65 | 40 |
| 3643886052 | 74 | 50 | 37 | 52 | 48 | 34 |
| 686158150 | 224 | 191 | 91 | 142 | 124 | 77 |
| 3278674121 | 191 | 78 | 39 | 121 | 58 | 35 |
| 3563545190 | 87 | 66 | 37 | 76 | 56 | 34 |

Holding Y fixed at each central crossing helps separate the broad
field from the next two octaves and the fine residual. At the lake
on 3744885251, the 64 m means for those three second differences
in integer density units were 4,708, 654 and 381. At the cliffs on
686158150 they were 255, 700 and 246. The layer magnitudes need
not add to the magnitude of the sum. The broad field dominates the
lake measurement. The cliff measurement implicates the 16 m controls,
including joint erosion and support, more strongly.

The trial used an eleven-point horizontal and vertical filter blended
by vertical density gradient, then reduced the 16 and 32 m noise
amplitude on low slopes. The strongest unconditional smoothing broke
a native daylight passage roof. The graded trial passed the selected
Earth checks, but also reduced small-scale relief away from the lattice.
Results are CPU only. The current generator remains 0x1002a. There are
only 32 observations per seed in the 64 m group. These data alone
cannot identify every visible edge, generalize to all seeds or justify
replacing the terrain.

#### Reproducing the sharp edge above the lake

In frame 3 of `bktyz7ek`, seed 3744885251, the line crosses the plane
X = 11,584 m, exactly 181 × 64 m. The CPU test
`lake_banks_match_native_solids_on_both_sides_of_the_control_plane`
checks the solid voxel below and the empty voxel above the bare surface.
It also reconstructs the trilinear density independently from the
surrounding controls. Use `RUST_TEST_NOCAPTURE=1 ./eval quick earth`
to see the samples. This slice is at Z = 19,296 m. The density columns
all use the same elevation of 42 m.

| X (m) | Surface (m) | Trilinear | Curvature correction | Broad density | With next two octaves |
| ---: | ---: | ---: | ---: | ---: | ---: |
| 11,568 | 32.3125 | −437 | +80 | −357 | −391 |
| 11,584 | 44.3125 | 94 | +80 | 174 | 131 |
| 11,600 | 43.1875 | −45 | +80 | 35 | 50 |

The surface gains 12 m in one interval and loses 1.125 m in the next.
At all three positions the smooth correction reaches its positive limit
of 80. Adding the same constant leaves the trilinear second difference
of −670 unchanged. The next two octaves leave −603. At the two adjacent
lower control rows, the central three filtered values were
`[-491, 165, 203]` and `[-478, 255, -146]`. Support conditioning left
them unchanged. The coarse density field has a sharp bend that survives
the bounded reconstruction. Plants accentuate it. This local cause is
independent of the old 16 m cover gate or any GPU cache. Lifting the
limit globally would also require revisiting conservative skip bounds.

### Split open-air work where crowns dominate

A high camera often looks through many empty tree pages before the ray
reaches soil. The specialised first pass can finish a crown hit in
certified terrain air. It can also finish a miss when no placement can
intervene. It hands an inconclusive ray, its exact crossing and the work
already spent to the ordinary native traversal. Its early hits exclude
potential edits. The ordinary path still resolves all placements, cuts
and water.

Running that pass everywhere saved time in the forest but wasted time
when looking across exposed rock. Sampling one tap per 16 × 16 group
in the shading pass estimates the share of the image occupied by
models. At a share of at least 1/6, the next frame uses the open-air
pass when the walking volume is inactive. The threshold is a heuristic.
A stale count can choose a slower schedule. Both paths must still draw
the same cells. No CPU readback or additional geometry is needed.

| 720p median ms | Ordinary | Open air | Also reuse model lookup | Select per frame |
| --- | ---: | ---: | ---: | ---: |
| Sound | 49.85 | 46.38 | 46.58 | 46.02 |
| Saddle | 40.13 | 34.85 | 35.47 | 35.52 |
| Dash | 9.37 | 9.78 | 9.91 | 8.90 |
| Cliffs | 50.02 | 57.62 | 56.73 | 49.43 |
| Woodland | 49.77 | 51.19 | 51.37 | 51.41 |
| Flowers | 29.29 | 30.60 | 31.02 | 29.50 |

These were separate short runs on the same generator with worktree
shaders. Ordinary still dispatched the disabled prepass. Its small
overhead and run-to-run variability limit what sub-millisecond
differences mean. The extra lookup cache did not earn its complexity.
The adaptive version matched every hit and RGB buffer on the 54 tested
stream and motion views (`kfe7srnz`, `zovzf66d`). Its performance
records are `73jnms7f`, `cweomg9t`, `p96l47ea` and `m6nqd4u3`.

### Full-resolution temporal sampling

`--sampling temporal1` moves a primary ray through the four quarter-pixel
positions at every pixel. The resolver filters current radiance, checks
reprojected depth, clips the past colour using a local neighbourhood and
limits its influence. A stationary pose can accumulate all four actual
samples without interpolation. Camera cuts seed history again. The
default stays native. This mode still traces the full moving frame and
adds a resolve pass.

The 1080p bank on Saddle has eleven adjacent intervals in
`renderer/tests/earth_pass`. The reference `hmqfyzyd` uses four
samples per pixel. Change error measures the difference between
consecutive image changes, in luma levels out of 255. Both excessive
contrast from aliasing and low contrast from blur are undesirable.
The reference and native captures already use the revised snow rule
under the earlier appearance label 9. The selected Temporal1 capture
uses label 10. These comparisons span builds.

| Sampling | Capture | Mean RGB error | Change error | Edge contrast |
| --- | --- | ---: | ---: | ---: |
| Reference four | hmqfyzyd | 0 | 0 | 5.35 |
| Native | yohnh6cn | 5.61 | 8.17 | 8.35 |
| Temporal2 | eziwicos | 4.31 | 6.12 | 2.87 |
| Temporal1, broad filter | 8mye_3ud | 3.25 | 4.72 | 2.95 |
| Temporal1, narrower filter | g35yzut3 | 3.22 | 4.74 | 4.47 |
| Temporal1, extra display sharpening | 6sorrs8q | 3.51 | 5.08 | 5.44 |

The narrower filter keeps about 84% of reference contrast on this turn.
Extra sharpening restored apparent contrast while increasing errors.
The broad Temporal1, Temporal2 and Temporal3 stop trials
(`rjid_lzv`, `sn73ho6r`, `gesv8_z5`) all reached mean RGB error 0.202
at rest by frame 43 against `2mcg9ua0`. Fixed time favours convergence.
These figures do not settle the visual impact during long flights,
animated weather or the first movement after a stop.

The selected narrower filter reached mean RGB error 0.202 at frame
43 in `31ydnmr5`. Edge contrast was 5.835 against 5.865 for the
reference. The next moving frame had error 2.563. In the 720p terrain
run `npa32vq2`, Temporal1 medians were 30.06 ms on Flowers, 53.10 ms
on Woodland and 50.26 ms on Cliffs. The resolve itself took 0.84–0.85 ms
at the median. Its purpose is reducing shimmer. It offers no reliable
frame-time saving here.

### Let plant clearance cross storage pages

An empty voxel inside a partly occupied model page used to stop the
ray at the next 4 × 4 × 4 page edge even when nearby pages were also
empty. The atlas builder now computes eight directional distances on
the whole model. It dilates the occupied set by one cell into each
octant seven times, using 112 X coordinates per integer row. After
step `r`, a bit is set exactly when the forward cube from that point
through distance `r` intersects the model. Count the consecutive
clear distances in three bits per octant. All 24 bits fit in the
existing empty-cell word. No per-instance GPU allocation is needed.

The cost is additional work during atlas creation. The atlas is shared
across instances, so the work scales with the models, independent of
tree count. The jump stays inside both the owner region and the local
terrain proof. Every nonempty cell retains its pigment and occupancy.
Individual cuts and additions remain in the journal. The new
summed-volume check verifies each empty cube and the first excluded
shell unless the stored radius already equals seven. It runs for
classic and Earth in `./eval quick flora`.

On the same 720p Saddle keyframe at slot 12, mean model probes fell
from 7.94 to 7.65 per pixel and traversal iterations from 11.44 to
11.15. This is a modest reduction. It does not establish a proportional
frame-time improvement. Atlas construction was not timed in isolation.

Across six replays, 102/102 images and 102/102 native hit buffers
matched the previous output on Earth 0x1002a. The independent CPU
checks found zero disagreements at 29,094 solid endpoints, on 1,030
complete dry rays and on 4,980 prefixes. The walks visited 10,321,566
cells. These checks cover samples. Water has separate visibility rules.

| Replay | Views | Capture |
| --- | ---: | --- |
| Fixed cameras | 12 | bktyz7ek |
| Streaming | 24 | bsx5ta9n |
| Motion | 30 | dp6vn2oe |
| Garden edits and revisits | 8 | 35odt5h8 |
| Weather | 12 | vhkewv8b |
| Unselected, master seed 41862810 | 16 | 12ebts30 |
