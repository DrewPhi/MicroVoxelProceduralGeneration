> **Historical record.** For 6.8 development follow the [current guides](../../DOCUMENTATION.md). Commands and priorities below belong to this snapshot.

# Earth 6.8 · Integrated visibility experiments

26 December 2026. Experimental work on 6.8-changes from ae58b406.
The normal world and renderer remain the control. Reproduction commands
are in [Evaluation](../../EVALUATION.md#distant-visibility-experiments).

## Where the time goes

On the Radeon 760M in a Ryzen 5 7640U, RADV Mesa 25.2.8, Linux Vulkan,
the Sound camera is already above a 33.33 ms budget at a 1,024 m search
limit. Saddle is cheaper until much farther away. A horizon extension
alone cannot deliver smooth low flight here. Select work by projected
footprint, depth complexity and possible contrast. At 1080p and 60°
vertical FOV a front-facing pixel at 768 m spans 0.821 m, or about
13 cells across on the 6.25 cm grid. An 8 m average at that depth would
wash out a feature almost ten pixels wide.

These are full-resolution, single-sample, 1920 × 1080 flight intervals in
milliseconds, median / p95. 329 measured intervals per run and route.
Sound flies at 240 m/s, Saddle banks at 220 m/s, Dash flies at 425 m/s.
Each simulated step is 1/30 s. Repeated full controls bracket two serial
sweeps. The first three runs preceded the addition of the disabled
meadow override. Both controls use worktree shaders. Keep that build
difference and ordinary run variation in mind for small changes.

| Search limit | Sound | Saddle | Dash | Sound GPU trace / resume / shade medians | Local eval ID |
|---:|---:|---:|---:|---:|---|
| 6000 control A | 98.53 / 114.82 | 74.41 / 81.17 | 19.06 / 30.71 | 42.97 / 38.69 / 12.46 | exkpq4f6 |
| 64 | 7.25 / 8.04 | 9.24 / 10.02 | 9.20 / 10.47 | 1.68 / 0.44 / 2.99 | _65rcmvd |
| 128 | 6.96 / 7.80 | 8.88 / 9.81 | 9.18 / 10.74 | 1.61 / 0.42 / 2.78 | 8idco7qr |
| 256 | 7.15 / 8.12 | 9.29 / 10.47 | 9.23 / 10.48 | 1.69 / 0.43 / 2.90 | ajkejal9 |
| 512 | 10.97 / 19.49 | 9.29 / 10.19 | 9.04 / 10.01 | 5.04 / 0.40 / 3.35 | ya5gr5f6 |
| 1024 | 50.99 / 60.74 | 8.57 / 9.48 | 8.75 / 9.98 | 31.66 / 8.44 / 7.95 | l1kdxph5 |
| 2048 | 76.05 / 90.86 | 15.57 / 31.24 | 9.63 / 10.70 | 38.10 / 24.24 / 11.06 | 5cu2pe76 |
| 4096 | 91.80 / 108.15 | 56.52 / 60.16 | 9.89 / 10.94 | 41.01 / 34.94 / 12.01 | ev62b8a5 |
| 6000 control B | 100.18 / 118.69 | 73.90 / 80.27 | 18.42 / 28.32 | 43.65 / 39.34 / 12.64 | 9m_m1b2q |

The override changes the renderer range uniform. Short runs lose distant
geometry, terminate queues early and change shading, including sky and
water work. The difference between two rows is not an isolated GPU
cost of the shell between them. The short rows cannot qualify as a
faster game. Even the full controls have the 6 km aperture. Stage
medians are asynchronous. Sound control A reported 387,874,184 active
buffer bytes, excluding textures and driver allocations.

## What the math can resolve

The [orthographic test](../../world/src/beam_coverage.rs) projects each affine
piece along Z using the four possible depth breakpoints at a fixed column.
Integer row intervals preserve half-open cells. The finest analytic masks
matched native page occupancy on 40 Earth surface blocks of 8³ m across
five seeds. Edit repair requeries the affected columns so a cut can reveal
another surface. The [layer test](../../world/src/layer_coverage.rs) projects
three adjacent blocks and composes masks at each distinct linear intensity
threshold. All 20 edit states enclosed the exact first-visible intensity
and converged at the finest level. Aligned and opposed screens, a
three-screen correlation counterexample and a one-cell wire have separate
checks. These are uniform-emission layers, without actual scene lighting.

The [perspective test](../../world/src/perspective_coverage.rs) eliminates
reciprocal depth from a system of half-spaces. It clips a finite grid of
directions. On isolated 8 m blocks at 128 m forward depth, 2,230 of 124,555
intersecting directions remained uncertain at 8 m spacing. At 6,144 m,
2,266 of 125,440 remained uncertain. Good broad rejection still leaves
the most important edges.

The sharper test uses 60 views, 16 pixels per crop and 16 × 16 subpixel
directions per pixel at 768 m. Of 960 pixels, 109 had partial coverage.
At 2 m control spacing 847 pixels resolved exactly. The half-meter pass
resolved no additional whole pixels. None of the 109 mixed pixels had
interval width ≤ 1/255 even at the finest level. Falling back on unresolved
directions alone took 2,859 native walks, almost three per pixel averaged
across this fixture. These samples cover selected surfaces, not a random
distribution of a whole frame.

An alternative fallback after the 2 m level projects occupied horizontal
runs from native pages. It matched the discrete reference. It checked
106,752 page boxes, queried 5,137 pages and projected 947 of 18,933 runs.
The alternative 3,313 ray walks tested 600,927 cells. The units of work
differ. Test the cost of constructing and projecting those runs before
attempting to transfer this to GPU traversal. A single ray remains a much
cheaper reference on simple edges if aliasing is acceptable.

## Plant geometry experiments

Run `./eval quick flora`. The PNGs are written under output/engine/eval.
Timings here are small CPU component measurements. They exclude graphics
dispatch, uploads, dynamic lighting and frame scheduling.

### Flowers

* [Native top masks and countable shapes](../../habitat/src/flower_optics.rs).
  On the Flowers fixture 1,087 of 4,096 top cells were blooms. Across
  sixteen 1 m squares the mean absolute bloom coverage error of a central
  cell was 34.55 percentage points. Reusing the 4 m plot mean gave 3.64.
  Two of the other three surveyed plots contained no blooms.
* Confining each shape to its own proposal site made total counts exact,
  but occupancy by phase ranged from 1.10% to 32.81%. Allowing spill
  across the site border gave 12.56% to 13.29%. On one CPU run, direct
  site selection took 7 ns per site, shuffled ranks 13 ns, conditional
  splits 724 ns. A hierarchical count is valuable only if it avoids
  enough site queries.
* The 12-layer directional estimate combines projected areas of three
  shape families and 16 postures with two neighboring plot counts.
  Across 32 synthetic flat plots at 80° from vertical, the 4 m bloom
  fraction error fell from 31.4 percentage points with vertical coverage
  to 1.48 points. A single average still erases local detail.
* [Spatial test](../../habitat/src/flower_spatial.rs). Independent plot counts
  created 2.095 times the density jump at a 4 m border as within the plot.
  With world-addressed sites and shared Earth habitat fields, the ratio was
  0.996. These are causes in experimental recipes. They do not diagnose
  arbitrary patches in earlier released images.

| Angle from vertical | 1 m mean error using 4 m estimate | 1 m mean error using two-byte family counts |
|---:|---:|---:|
| 0° | 2.76 pp | 1.09 pp |
| 30° | 3.57 pp | 2.27 pp |
| 60° | 5.10 pp | 3.58 pp |
| 80° | 8.03 pp | 5.54 pp |

The grazing worst case still missed by 23.19 points. These flat-bed
orthographic experiments along one azimuth evaluate bloom area. Real
slopes, competing trees, multiple vertical surfaces, light and arbitrary
camera angles remain open. Keep projected counts as a predictor. Preserve
actual spatial masks near edits and at high-contrast edges.

### Conifers

[Modular generation and cache](../../habitat/src/conifer_experiment.rs).
One stand family, 64 sites, seed 41862810. Repeated branch modules form
64 distinct front silhouettes. Three orthographic directions including a
45° shadow matched native projection before and after a spherical cut
(384 masks). All 2,459,566 occupied cells matched material and RGB in a
compact row cache. The 227,106 mixed probes agreed as well.

| Representation | Forms tested within 8 MiB | Payload bytes |
|---|---:|---:|
| Current three source models | 3 | 1,946,880 |
| Expanded packed atlas | 12 | 8,138,496 |
| Modules with branch index | 64 | 897,472 |
| Modules with compact rows | 64 | 8,263,934 |

The cap concerns geometry payload. Temporary storage, lighting, GPU
acceleration and allocator overhead are outside this comparison. The
three source forms are a control subset of the game's atlas.

Point probes took 0.885 ms packed, 55.903 ms with the branch index and
1.427 ms with compact rows. Building all rows took 15.11 ms in addition
to library setup and skeletons. Intact mask assembly took 4.7 µs per
view against 66.9 µs for a full voxel scan. Damage increased the former
to 43.7 µs. A whole-tree atlas can precompute masks too. Use the compact
rows where individual identity matters, retain the packed lookup as a
speed control and avoid synchronous generation bursts.

## Integrated GPU trial

The opt-in meadow path estimates the existing shoot field. It does not
use the new CPU flower or conifer recipes. The terrain, trees, nearby
shoots and edits continue to use native geometry. For a distant hit the
shader estimates stalk interception, bloom probability and transmitted
light, and mixes these with the underlying terrain. The distant
classifier may omit the ground-cover band only beyond the full blend
distance for the entire slab. This can change the rendered depth and
expose a hole through a silhouette. A conservative edit-root test excludes
slabs near the edit bounds and one slab of halo. A runway disables the
shortcut. Widely separated edits can make the excluded region enormous.
An aggregate edit bound can itself introduce a visible boundary.

The first version switched an entire 16 m block when its center reached
four cells per pixel. Slot 5 of s49dpw3l shows an unmistakable staircase.
The revised shader mixes per hit between one and six cells per pixel in
projected forward depth. The trial retains native shoot intersections
through the blend. It also approximates the variance of unresolved tuft
noise when mixing petal colors. The latter change had little effect on
mean error. Reusing the ground's direct illumination was cheaper but
incorrectly darkened backlit plants.

At 640 × 360, the new 20-pose sequence covers three heights above
Flowers followed by five banking views of Sound. The reference is a fixed
4 × 4 subpixel quadrature, not a converged ground truth. Lower change
error means a closer match to the reference's frame differences. Compare
edge contrast to the reference value of 8.323. Units are 8-bit display
codes. The sequences were used to develop the approximation.

| Variant | Channel MAE | Change error | Edge contrast | Eval ID |
|---|---:|---:|---:|---|
| 16-sample reference | 0 | 0 | 8.323 | gesx18yf |
| One native ray | 11.635 | 12.138 | 14.404 | lbtpho2_ |
| Hard block switch | 9.735 | 9.552 | 11.093 | s49dpw3l |
| Blend to four cells, ground light | 9.051 | 8.254 | 8.685 | emli7ak9 |
| Blend to six cells, partial backlight | 8.610 | 8.522 | 9.853 | z7md6q01 |
| Six cells, independent stem exposure | 8.131 | 8.144 | 9.572 | lx4w0sq2 |
| Plus tuft variance | 8.129 | 8.121 | 9.505 | _i9og2i9 |
| Temporal2 | 8.970 | 8.646 | 8.215 | u19me93r |
| Temporal2 and meadow | 7.745 | 7.286 | 6.011 | m2mkchoe |

A single aggregate score obscures the problem. At the 72 m camera the
four-cell blend reduced edge contrast to 5.01 versus 11.10 in the
reference. The six-cell variant restores it to 9.77. At the 185 m camera
the field still looks painted in places. In the banked forest the final
contrast remains high at 14.96 versus 9.93. The algorithm has no way to
reconstruct individual crowns from a single ray. Keep it experimental.

The default garden replay against 35odt5h8 matched all eight RGB images
and all eight native hit buffers (9e0k2gm_). The CPU checks found no
disagreements across 3,022 solid endpoints, 322 complete dry rays and
183 prefixes. This is a control regression check only. The experimental
path changes hits and is excluded from native audit mode.

## Final 1080p measurements

Same 6 km range, output size and stream fixtures for all four modes.
Values are p50 / p95 / p99 frame intervals in milliseconds. Temporal2
already existed. It visits one pixel per 2 × 2 group on coherent moving
frames, using history and reconstruction for the rest. Attributing its
entire speedup to the meadow change would badly overstate this work.

| Mode | Sound | Saddle | Dash | Eval ID |
|---|---:|---:|---:|---|
| Native | 100.18 / 118.81 / 123.00 | 75.04 / 81.95 / 84.93 | 19.31 / 30.16 / 31.05 | 68ybw889 |
| Meadow | 76.43 / 80.67 / 82.50 | 65.08 / 68.09 / 71.32 | 17.42 / 24.09 / 24.86 | 962ndxoe |
| Temporal2 | 34.27 / 40.36 / 42.37 | 29.12 / 31.09 / 34.22 | 12.92 / 16.30 / 18.50 | i6bzhoye |
| Both | 29.17 / 30.62 / 36.26 | 26.70 / 28.16 / 33.12 | 12.47 / 14.78 / 17.95 | lb2hem4u |

In Sound, single-sample meadow reduced initial traversal from 43.62 to
30.82 ms and continuation from 39.07 to 20.02 ms. Shading rose from
12.75 to 20.99 ms. Relative to Temporal2 alone the combined median fell
14.9%. Intervals over 33.33 ms went from 235 to 4 on Sound, 4 to 2 on
Saddle, and stayed at 0 on Dash. The three worst combined intervals
were 37.65, 34.25 and 20.75 ms. Each run crossed 4, 4 and 8 measured
window shifts in combined mode. The final control repeated the 512 and
1,024 m Sound diagnostics at 10.95 and 51.78 ms (9is10zcs, hhd2wzri).

### Supersonic camera stress

The sonic workload uses the same starting poses at 1,000 m/s, 120 frames
at 30 simulated Hz, 89 measured intervals, five measured shifts per route.
Median / p95 times follow. The native run preceded enabling combination
with temporal sampling. Neither sonic run uses history. A 33.33 m step
exceeds the 32 m continuity threshold, so the ordinary temporal speedup
cannot be assumed at this speed.

| Mode | Sound | Saddle | Dash | Eval ID |
|---|---:|---:|---:|---|
| Native | 96.63 / 105.09 | 82.40 / 87.36 | 17.82 / 22.64 | wyhchl77 |
| Meadow | 87.07 / 97.00 | 71.12 / 77.48 | 18.44 / 22.41 | xlg9tb5y |

Dash includes the visible 6 km boundary. On the two hard routes every
interval exceeded 33.33 ms. Simulated steps leave more wall time for
streaming when frames are slow. These short runs cannot establish
sustained supersonic gameplay or isolate rare stalls.

At 40 simulated Hz the 25 m steps stay within the history limit.
The four seconds include 160 frames, 129 measured intervals, five measured
shifts and 159 interleaved frames on each route. The 30-frame warmup
excludes different distances at the two rates. Compare modes within
a rate. All results below are in ms at 1920 × 1080.

| Mode at 40 Hz | Sound p50 / p95 / p99 | Saddle | Dash | Eval ID |
|---|---:|---:|---:|---|
| Temporal2 | 31.77 / 35.70 / 39.84 | 28.16 / 30.23 / 35.29 | 11.44 / 13.31 / 17.30 | i37xxs8t |
| Both | 26.96 / 29.44 / 34.60 | 24.11 / 25.80 / 31.03 | 10.74 / 12.32 / 15.98 | egehi0l6 |

Only Dash passes the 25 ms budget at p95. At 1,000 m/s an actual
frame over 32 ms could trigger a full reset on the next frame, making
a slow frame more likely to cause a second one. In a separate 30 Hz
test with both options selected (vx2lbl6e), every route triggered
120 full resets in 120 frames. The evaluator correctly rejected this
as a temporal run. The current 32 m limit alone explains these resets.

### Other terrain

| Mode | Flowers p50 / p95 | Woodland | Cliffs | Eval ID |
|---|---:|---:|---:|---|
| Temporal2 | 23.14 / 24.15 | 36.11 / 37.63 | 37.05 / 38.26 | 154ban_n |
| Both | 22.45 / 23.49 | 35.40 / 36.93 | 22.09 / 22.85 | 7lyebs06 |

For these 1080p runs the woodland still exceeded 33.33 ms on 86 of 89
measured intervals. A low view of a meadow benefits little when the
shoots are still fully resolved. Repeated paired runs would be needed to
distinguish the small gains from noise.

### Independent 1080p sequence

The earth_pass fixture provides 36 frames, twelve each for Sound,
Saddle and Dash, with 33 adjacent differences. Compare against a fresh
16-sample reference using the same display metrics as the 640 × 360
pilot. Sky contributes to the averages. These are short camera replays
separate from the timed flights, with appearance version 10.

| Mode | Channel MAE | Change error | Edge contrast | Edge error | Eval ID |
|---|---:|---:|---:|---:|---|
| Reference | 0 | 0 | 2.754 | 0 | 6162yk34 |
| Native | 3.195 | 4.496 | 5.162 | 4.441 | jozmkdjq |
| Meadow | 3.203 | 4.389 | 4.673 | 4.217 | w4z2u97o |
| Temporal2 | 2.677 | 3.294 | 2.331 | 2.704 | hnjuxdq2 |
| Both | 2.816 | 3.408 | 2.170 | 2.709 | 68qayf7t |
| Both with extra sharpening, removed | 3.023 | 3.648 | 2.564 | 2.892 | 9agj7191 |

The order reverses from the pilot. Temporal2 alone preserves more
forest detail. Slot 9 shows trees and orange clearings getting visibly
softer in the combined mode. Sharpening restored contrast while increasing
all three errors, so the trial was reverted. Meadow alone did little
for average channel error here. The time gain comes at a visual cost.

### Testing the 32 m history limit

The opt-in `--wide-history` experiment increases the coarse translation
limit to 48 m, leaving the projection, orientation, lighting and
per-pixel rejection rules intact. This adds a 16 m margin. Choosing 48 m
is a hypothesis, with no guarantee at a particular speed or depth.
On all three 1,000 m/s routes at 30 simulated Hz the combined path
reused history on 119 of 120 frames. At 1080p the primary count went
from 248,832,000 for the rejected run to 63,763,200 including the seed.
The distance limit cannot prevent a cascade of resets after a >48 ms
delay during real-time flight.

| Mode at 30 Hz | Sound p50 / p95 / p99 | Saddle | Dash | Eval ID |
|---|---:|---:|---:|---|
| Wide Temporal2 | 34.64 / 39.97 / 42.14 | 31.07 / 36.78 / 37.98 | 12.60 / 16.81 / 19.16 | pw4bwrcn |
| Wide Temporal2 with meadow | 27.81 / 34.22 / 35.77 | 25.04 / 30.88 / 32.34 | 11.45 / 14.74 / 18.00 | nprwb6n9 |

Adding meadow reduced the number of intervals over 33.33 ms from
73 to 6 on Sound and 11 to 0 on Saddle. Dash remained at 0. Each
sample has 89 measured intervals. Sound still misses the p95 target.

A separate 1080p replay (earth_sonic) has eight Sound and eight Saddle
views. Both temporal variants used one full seed and seven sparse frames
per pass. The 14 differences are all 33.33 m steps. This sequence tests
reprojection across two high-speed passes. It cannot certify the absence
of ghosting across long flights, disocclusions, sudden turns or edits.

| Mode | Channel MAE | Change error | Edge contrast | Edge error | Eval ID |
|---|---:|---:|---:|---:|---|
| 16-sample reference | 0 | 0 | 4.014 | 0 | zhp5psen |
| Native | 4.802 | 6.826 | 7.656 | 6.676 | jd7_owp1 |
| Wide Temporal2 | 3.837 | 5.182 | 3.605 | 4.155 | iw72nwpl |
| Wide Temporal2 with meadow | 4.030 | 5.387 | 3.336 | 4.145 | j_vu30se |

In slot 7 the combined image loses fine tree detail. A staircase on
the ridge is clear against the 16-sample reference. There is no dramatic
double image in this pair, but these frame averages can hide local trails.
The default garden audit repeated on this build (iyeagvmj) with eight
identical RGB and first-hit buffers and zero CPU disagreements.

## Decision

Keep both flags experimental. The native 6.25 cm world stays authoritative.
The strongest immediate use for the meadow estimate is suppressing speckle
on fields. Prioritize three follow-ups before considering a default change.

1. Allocate fresh samples around depth discontinuities, treetops and
   disocclusions. Use projected motion and history support to decide
   where the extra rays go. Compare the same scenes, including a
   slow frame followed by a high-speed recovery. Require equal or better
   edge and motion errors than Temporal2 and inspect the worst crops.
2. Test directional conifer coverage with per-tree depth and masks
   on the woodland route. Include generation, cold streaming, edits
   and upload cost. The compact CPU rows buy variety, while native
   point queries are slower. Keep the atlas control.
3. Replace the single edit exclusion box with local revision checks.
   Compare cuts, walls with openings, runway edges, excavations and
   unload/return against supersampled native views. Verify stop/resume
   and real-time flight on additional seeds. Retain the independent
   hit audit and test the existing 6 km boundary separately.

## Continuous meadow visibility

27 December 2026. This replaces the earlier integrated GPU trial behind
`--meadow`. It remains opt-in. The world, editor, physics and picking
have no new representation. See [replay instructions](../../EVALUATION.md#meadow-continuity).

### Why blending the old shader failed

The old foreground estimate mixed the expected shoot colour with the
observed stem pigment. After skipping the entire 16 m stencil, the other
estimate mixed it with terrain at a different position. Even at full
filter weight they differed in illumination, coverage, depth and pigment.
The step was visible without any temporal reconstruction.

For a visible native shoot, retain its exact crossing and pigment and
continue on the same ray through the ground cover. Shade both the shoot
and the resulting background, including shadows. The latter can be
terrain with estimated plant coverage, a tree, water or sky. For forward
depth z in cells and vertical field of view θ, the display footprint is

    f = 2 z tan(θ/2) / image_height
    w = smoothstep(2, 4.5, f) · edit_support
    radiance = (1 − w) native + w filtered_background

The transfer uses the Q19 camera phase. Both ends have zero slope for
a fixed pair of surfaces. The two widths are empirical. At 720p and 60°
the unedited interval is roughly 78–175 m in forward depth. A ray that
misses the shoots blends native terrain and its coverage estimate directly.
For a retained shoot we keep the terrain estimate fully filtered outside
the edit halo so the native term only enters once. Temporal reprojection
uses weighted reciprocal depth and a matching mixture of coverage.
This remains a single depth approximation at silhouettes.

Only the first shoot with a nonzero residual needs storage. The continuation
queue carries it via the original pixel. Shading consumes the spare
measurement slot before writing the result. Stationary dry-hit reuse
archives the packed background separately. Devices without the spare
planes fall back to native visibility. No frame buffer was added.

The 16 m work bound takes the minimum forward projection of the whole
stencil with slack for camera phase. It may omit native shoot tests when
the projected residual is zero or the foreground term is already stored,
outside the edit halo. The same filter operates when that proof fails.
The native edit region extends at least 16 m beyond the aggregate edit
bounds and smoothly recovers by 32 m. A runway still disables integration.
Adding far apart edits can enlarge this box and affect unrelated regions.
A per-edit spatial support query remains future work.

For the filtered background, slope acceptance belongs inside the
per-column probability of interception. Multiple crossed columns each
have a chance to support a stalk. Four real seeded flower proposal sites
around the projected head location supply a bilinear estimate of local
bloom area. Its fluctuations attenuate with increasing footprint toward
the statistical expectation. This retains some colony texture without
adding random screen noise. Height, correlations, head overlap and
occlusion are still approximate. Very thin skyline stems can disappear.

### Continuity evidence

Radeon 760M, RADV, Linux, local 6 km Earth, 6.25 cm cells. Fixed 1280 × 720
single rays isolate the geometry change. Each of ten groups per threshold
moves 0.2 mm per step across a slab boundary. Values are means of the
absolute change in luma error against native rendering, in 8-bit codes.
The last column averages the peak coherent 16 × 16 pixel error on each
crossing. Exclude the large steps between groups.

| Shader and crossing | Before | Across | After | Local peak across |
|---|---:|---:|---:|---:|
| Previous, 6 cells | 0.00516 | 0.10287 | 0.00523 | 11.62 |
| Revised, 6 cells | 0.00653 | 0.00669 | 0.00662 | 0.60 |
| Revised, 4.5 cells | 0.00673 | 0.00686 | 0.00672 | 0.57 |

Local eval IDs are h7393fv7 (native), surnya_f (previous) and k51xiibj
(revised). Temporarily forcing the shoot classifier on every slab while
keeping the new per-hit filter yielded 80/80 byte-identical RGB images
(dflaoqap). Restored the optimization. This checks the particular shortcut
on these rays. Native single rays still alias. Ordinary off-boundary
residuals rose slightly. The adaptive control has a much higher phase
noise floor. The first ten groups averaged 0.605 / 0.581 / 0.591 against
adaptive native vegetation (3fzj8nzv against 4l0ilqgb).

### Appearance and cost

The following are adaptive AA replays against the same 4 × 4 spatial
reference for each route. Values are channel MAE / luma change error,
in 8-bit display units. The 12-frame island approach is a stress sequence
with roughly 30.5 m per step. The 36-frame close descent has much smaller
steps. Neither sequence is a converged optical reference.

| Route | Previous | Revised | Revised / reference edge contrast | Eval IDs, previous / revised / reference |
|---|---:|---:|---:|---|
| Island approach | 6.724 / 6.762 | 6.252 / 6.647 | 3.135 / 5.202 | e19wl5z2 / 6bg2lhs_ / tdy3niur |
| Close meadow | 3.913 / 3.994 | 3.729 / 3.964 | 5.476 / 5.701 | v8yfd0ki / 0f5zs4wc / 5oe66n5o |

The first two-hit implementation eliminated the old crossing spike
(z6rzlpnb) but regressed island MAE to 6.980 (w1v28h6m) and cost
22.11 ms median on Woodland (x58hblyx). The four-site model and revised
coverage at the original 1–6 cell widths reached 6.182 / 6.577 on the
island (h7gp44g7) at 22.30 ms on Woodland (4k191fk1). The retained
2–4.5 cell interval trades a little of this accuracy for cheaper motion.
Island detail remains visibly softer than the spatial reference.

The ordinary native garden replay (s2y88ok_ against 35odt5h8) matched
all eight images and first-hit buffers, with zero CPU disagreements on
3,022 endpoints, 322 dry rays and 183 prefixes. The garden audit excludes
the experimental display path. Its results say nothing about filtered
edit appearance.

Additional checks used fresh adaptive replays of existing references.
The 36-view low pass scored 2.743 / 3.307 (vdruhd3z) against 2.770 /
3.316 previously. At 1,000 m/s simulated with a 48 m history limit, the
two eight-frame passes scored 4.021 / 5.358 (_w_ci68h) against 4.061 /
5.365 previously. These small changes do not establish a perceptual
improvement at high speed. With the ordinary 32 m limit the same 33.3 m
steps reset history every frame and scored 4.786 / 6.727 (rmhdgz58).
The glade stop and reversal scored 2.204 / 0.941 (5o1g7our). With AA
off, four repeats at each of three fixed island views were identical
within each set, including the dry-hit reuse frames (vfs_jdf1).

Frame intervals include presentation. These are separate runs on the
same Radeon 760M. Terrain uses 89 measured intervals at 1280 × 720
and stream uses 329 at 1920 × 1080. Numbers are median / p95 in ms.
All use adaptive sampling. The previous and native controls are recorded
in [the AA study](AA_68.md). Small changes include ordinary run variation.

| Route | Previous | Revised | Revised repeat |
|---|---:|---:|---:|
| Flowers | 14.08 / 14.74 | 14.47 / 16.91 | 14.71 / 16.18 |
| Woodland | 17.57 / 18.24 | 19.35 / 21.75 | 19.38 / 21.36 |
| Cliffs | 11.27 / 11.97 | 11.57 / 13.61 | 11.47 / 13.86 |
| Sound | 28.14 / 29.41 | 28.69 / 32.09 | — |
| Saddle | 25.67 / 26.76 | 26.38 / 29.78 | — |
| Dash | 11.35 / 14.10 | 12.39 / 15.83 | — |

Terrain runs qzeye8y8, o_819jyj and ufz1t3q5. Stream runs rm3fgdhb and
1hhcuiwa. Five Sound intervals and three Saddle intervals exceeded
33.33 ms on the revised path. The biggest median penalty is Woodland,
about 1.8 ms. The old native vegetation control with adaptive sampling
measured 14.97, 20.20 and 19.97 ms on Flowers, Woodland and Cliffs.
The large saving on Cliffs survives. The saving on Flowers is small.
