> **Historical record.** For 6.8 development follow the [current guides](../../DOCUMENTATION.md). Commands and priorities below belong to this snapshot.

# Exact long-range flight over Earth

Design study and flight survey on 6.8-changes. See the implementation notes below. Distances below are
slant distances in metres unless marked otherwise. The model assumes the
current flat world, 1/16 m native lattice, 64 m control spacing and one
sample per pixel. Geometry, lighting and atmospheric visibility are separate
questions. A cache stores exactly the same field at every distance.

## 1. Original haze and the transparency problem

In the original renderer/src/bin/volume_fbm/trace.wgsl, atmosphere() took a shaded hit
and mixed it toward air whose color is itself mixed toward daylight().
That background includes solar disc, clouds and a blue lower hemisphere.
With distance d in kilometres, the Earth path uses

    w = smoothstep(1.53125, 5.75, d)
    T = exp(-optical_depth) (1 - clamp(d/6,0,1)^2)^2
    C = T surface + (1 - T) ((1 - w) scatter + w daylight)

At 5 km the hit retains at most 9.34% of its original contribution.
The background contributes at least 83% even before additional effects.
At 6 km the hit color is entirely replaced. The final highlands.wgsl
resolve writes opaque alpha and surface depth. This color leak can look
like transparency without a depth test failure. Separate weather and
cloud passes can further modify that color.

For Earth reuse the original beauty path's separation of the solar disc
from air color (beauty_sky(ray,0.)) and bounded_height_integral() in
renderer/src/atmosphere.wgsl. The old beauty path also had an explicit
horizon blend. Do not copy that blend onto solid hits. Keep direct
illumination, cloud shadows, forward scattering and reflected sky on water.
Only a miss sees the background sky directly. Clip clouds and rain to the
actual path in front of the first opaque hit. Do not multiply a 24 km
clear stratospheric segment by sea-level rainfall.

For each exponential layer with scale height h and constant sea-level
extinction beta, endpoints a,b >= 0 and path length s, the optical depth is

    x = abs(a-b)/h
    tau = beta s exp(-min(a,b)/h) (1-exp(-x))/x

Use the limit 1 - x/2 + x²/6 near zero and split at sea level for negative
altitudes. For a constant in-scattering source S along a segment use
C = exp(-tau) surface + (1-exp(-tau)) S in linear light. More layers can
use the same front-to-back operator. S must exclude resolved objects behind
the hit. Changing the traversal distance must not recolor existing hits.
Removing today's fade alone would expose the hard 6 km edge. Test this
first on fixed hits inside the window. Enable it for flight together with
extended coverage. A missing page is never a reason to draw sky.

## 2. How far is far enough?

Let H be eye height, r a unit ray and mu = -r.y. Above the world's
upper bound U, upward rays miss the procedural ground. For mu > 0 the
earliest possible hit is (H-U)/mu. At H = 24000 and a level 60 degree
vertical field of view, even the bottom center needs 48 km to reach sea
level. With the SR-71's 0.195 radian downward pilot view and a level
airframe, the center needs 123.86 km. A 128 km first target reaches it.
The center of a perfectly level camera never hits a flat sea.

Run the following from the frontier directory with NumPy installed.

    python3 tools/survey_range.py --km 6 48 64 100 128 256

The script enumerates the same pinhole pixel centers before Q22 rounding.
It uses a flat sea reference and a separate upper bound of 56 × 64 + 90
= 3674 m from world/src/earth.rs and the Highlands datum. No terrain,
canopy, cockpit, occlusion or frame time is simulated. Heading is +Z.
The percentages are screen area, before cockpit masking.

| Range | Level sea | Pilot sea | Level enters upper slab | Dense base, GiB |
| ---: | ---: | ---: | ---: | ---: |
| 48 km | 0.00% | 12.71% | 4.39% | 2.05 |
| 64 km | 9.54% | 27.95% | 16.50% | 3.64 |
| 100 km | 25.28% | 42.56% | 29.24% | 8.89 |
| 128 km | 30.91% | 47.98% | 33.92% | 14.55 |
| 256 km | 40.58% | 57.52% | 42.03% | 58.19 |

The dense estimate uses n = 2 ceil(R/64) + 1, with 81 density layers,
81 slot layers and 82 lighting layers, all 32-bit, so 976 n² bytes.
The actual 225-wide near window uses 47.12 MiB for these arrays. Neither
figure includes 392 bytes per allocated mixed brick, halos, climate,
staging, terrain edits, other passes or CPU copies. At 128 km even the
dense base would exceed many GPUs' entire available memory.

## 3. Bound the work in terms of rays

For an unedited surface with guaranteed solid floor L, any downward ray
from H > U needs only the interval

    [(H-U)/mu, min(R,(H-L)/mu)].

Reject an empty interval. Use outward rounding to cell boundaries and
preserve crossing ties. The shader already skips the sky above SKY.
This calculation avoids requesting pages there in the first place.
The floor must be guaranteed by occupancy, not the ocean surface.
Use separate bounds for edits, atmosphere, vehicles and vegetation.

For slab thickness B = U-L and tile side s, a line of length l crosses
at most 3 + l ||r||₁/s grid planes by summing the crossings along each
axis. Thus the number of visited 3D tiles is at most

    4 + sqrt(3) B/(s mu).

For a fixed finite camera sample set above U, all downward rays have a
positive minimum mu after excluding horizontal rays. Past the farthest
floor intersection the cost for these rays saturates. There is no need
for a global terrain radius in the mathematical query. For a smooth
distribution of directions with density bounded near the horizon, integrate
1/mu from (H-U)/R to 1. Expected tile visits per ray are at most

    O(1 + B/s log(R/(H-U)))   for R >= H-U.

If H-U grows in proportion to R this is O(1) per ray, or O(P) for P
pixels, matching the output-size lower bound. This statement assumes
bounded-cost cell evaluation, fixed native resolution, and primary
visibility only. It says nothing about a practical GPU constant. A single
grazing ray can still cost O(R/s). Inside the slab an adversarial sequence
of independently occupied cells can require testing every candidate
without a stronger bound. No generic constant-time exact result follows.

The tool also computes the expected grid-plane count over a random grid
translation, summing l ||r||₁/s per pixel. At 100 km level flight the
sea example gives 68.09 million crossings with the full 3674 m air-to-sea
band and 2.14 million with a hypothetical 128 m band. These counts exclude
the compulsory first tile and all hierarchy overhead. The second is a
sensitivity experiment, not a safe bound or a speedup claim. At 100 km
each of the 232,942 level sea hits lies in a distinct 64 m column for
this camera. Caching full columns per destination pixel is expensive too.

## 4. Architecture to prototype

1. Keep the dense near cache. Add a world-coordinate sparse directory
   keyed by generator revision, seed and signed tile coordinates. The
   directory is an acceleration structure. Its nodes cannot supply colors
   or substitute surfaces. Cache empty certificates as well as mixed cells.
2. Start with a cheap interval test for each screen tile against the sky,
   ocean and authored bounds. Clip the beam to the vertical band before
   expanding world nodes. Split a beam when projected spread results in
   many false candidates. Switch to individual rays if sharing stops paying.
3. Derive conservative regional rock bounds from the actual Earth function.
   Extend province_interval to bound x and z as well as y. Bound each noise
   input on the warped region, include interval extrema of nonlinear terms
   and round outward. Fall back to the global ceiling if uncertain. Today's
   air_from is a saturated-air test for individual raw knots. Taking its
   value at four corners is insufficient. Cover foundation neighbors,
   sculpting, quarter controls, residual octave amplitudes, tree crowns,
   water crests and edits. Use the real rooted support dependencies for
   mixed tiles. A max tree over lazily evaluated leaves must mark unknown
   children unknown, never empty. A tree built by visiting every column
   in the disk has already lost the scaling advantage.
4. Visit intersected nodes in increasing ray-entry order. Reject only
   proven empty intervals or entries strictly behind a known closer hit.
   For an ambiguous leaf use the existing native classifier, including
   exact face order. Keep signed coordinates, material, face and depth.
   A projected envelope is never a heightfield replacement for 3D fBM.
5. Compact and deduplicate missing requests. Generate the exact needed
   corner stencils plus dependency halos, not 81-layer columns. Batch by
   world location. Cold isolated requests should be compared with direct
   field evaluation. Reuse a cached page when expected future savings
   exceed build, upload and eviction costs. Continue suspended rays at
   the first unproved cell. Pin dependencies until completion, with a
   synchronous or batched exact fallback under pressure. Never use a stale
   hit as proof for a new camera. Prefetch from motion only for scheduling.
6. Bound GPU memory with a fixed pool. At 962 m/s the jet crosses 15
   control intervals per second. The prefetch distance must cover speed
   times measured request latency plus turns. Track cache misses, bytes,
   queue tails, CPU build time, GPU passes and frame p50/p95/p99. A hard
   frame budget and unconstrained exact visibility cannot both be promised.
7. Preserve global ray phase. trace.wgsl rounds directions to Q22 and
   advance() has a short-range proof using a 0.047 cutoff and a 100000
   sentinel. The Q12 beam product overflows signed 32 bits near 32.8 km
   for unit axis directions. A 128 km ray is 2,048,000 cells. Use split
   integer products and rational crossing comparisons or rebase into
   short segments carrying the exact remainder for each axis. Restarting
   at a rounded local voxel center changes the ray. Test face ties, zero
   components, negative coordinates and multiple segment boundaries.
   Keep the integer hit record separate from the display depth. Audit
   perspective depth precision, fog, light probes, reflections, water,
   edit traversal and all distance sentinels before enabling long range.
   Extending R does not by itself extend the signed world-coordinate domain.

## 5. Exact output before any LOD

At the image center the focal length is 623.54 px. At 100 km a 6.25 cm
voxel spans about 0.00039 px transverse to the ray. Yet a sample exactly
at a silhouette can change from bright sky to dark rock for an arbitrarily
small nonzero displacement. A thin feature can also extend many pixels in
the other direction. Subpixel error alone cannot prove imperceptibility.

Prefer proofs that the native hit, material and shading dependencies are
unchanged. As an optional last resort, compute conservative channel
intervals through lighting, transmittance, exposure, tone mapping and final
quantization. For a monotone quantizer Q, if Q(lower) = Q(upper) for
every channel, all possible outcomes have the same displayed code.
This can avoid shading even though the underlying geometry is unchanged.
Still compute exact depth, masks, shadow and reflection dependencies and
any state fed into temporal history, or prove their downstream equivalence.
Do not assume one 8-bit bin of error is safe across a bin boundary. If
the test fails, refine. A perceptual LOD would be a separate opt-in study.

## 6. Decision gates

- Build an independent slow reference with wide integer traversal over
  sparse sampled rays. Compare it with the current 6 km implementation
  and long-range candidates at identical pixel directions. Require zero
  first-hit mismatches including material, side, coordinate and tie order.
- Compare direct ray queries, sparse pages, then pages plus regional
  bounds at 6, 24, 64, 128 and 256 km. Include cold turns, 24 km cruise,
  low passes, submerged and reflected rays, an edited mountain and forest
  silhouettes. Record actual candidate counts and frame distributions.
- Freeze the terrain, weather and sun. Change only the background cloud
  pattern and solar disc behind an opaque ridge. With incident lighting
  and front-of-ridge air fixed, its hit color must not change. Repeat
  with subpixel pans, exposure locked and overlapping cache histories.
- Start with exact 128 km flight. If regional bounds or misses dominate,
  profile their cost before considering any approximation. No terrain
  LOD is needed for the geometric argument.

## 7. Reproduce the native flight experiment

Build with `cargo build --release --locked -p frontier-tools --bin frontier`.
These headless commands use the SR-71, clear weather and a fixed sun. Paths
default to `target/long-range/<camera>-<metres>.png`.

    tools/survey_sr71.sh summit 6000
    tools/survey_sr71.sh summit 64000
    tools/survey_sr71.sh cockpit 64000
    tools/survey_sr71.sh cruise 128000
    FRONTIER_RANGE_BENCH=12 tools/survey_sr71.sh summit 18000

For a window, `tools/play_sr71.sh --capture-far 18000` opts in on startup.
Keep the 6000 m default for normal play. Large survey ranges can block
input for seconds. Start a new session to switch traversal modes.
The Earth backend accepts up to 800000 m for experimental surveys. Other terrain backends retain
their previous limits. The world coordinate range has not increased.

The camera frustum and a conservative vertical slab select fixed pages.
Each page owns 192 x 192 control intervals, with 16 extra controls around
the core for probes. Off-axis pages run in padded screen rectangles.
The first page initializes every pixel. The others compute entry on the
original Q22 ray and use the sum of unsigned crossing counts as a strict
order along that ray. The winner keeps the existing display depth.
Terrain, crowns, water and the edit journal use the same fields. A rock
behind shallow water may be sampled in the neighboring halo. This is a
storage partition, with no distance threshold for changing geometry.

The default GPU cache budget is 1024 MiB for grid and brick buffers.
`FRONTIER_RANGE_CACHE_MIB` controls this budget, excluding staging and
in-flight commands. Oversized surveys may also retain up to 512 MiB of
LZ4-compressed CPU data. A miss builds the exact field synchronously.
No placeholder sky or proxy land is used for pending pages. The far
limit itself is still visible when a ray runs out of range.

Run the compute audit separately with
`cargo test --release -p frontier-renderer --test flight_crossings -- --ignored --test-threads=1`.
The test compares WGSL skipping, tie ordering and signed page entry with
u64 rational products. It does not validate generated materials. For an
image cross-check use `tools/survey_sr71.sh seam 6000`, then repeat with
`FRONTIER_FORCE_PAGES=1` and a different output filename.

To check the hit data separately from color, run these commands sequentially.
The binary records have six little-endian words per pixel on the test PC.
The first three signed words identify the lattice cell, the fourth contains
the plant pigment or negative edit ID, and the fifth encodes the signed
face axis. The last word is 0 for a miss, 1 for a solid, 2 for water.
This captures the terrain pass before aircraft composition. Ordinary rock
color is evaluated separately at the hit cell.

    mkdir -p target/long-range
    FRONTIER_RANGE_HITS=target/long-range/local.bin tools/survey_sr71.sh seam 6000
    FRONTIER_RANGE_HITS=target/long-range/pages.bin FRONTIER_FORCE_PAGES=1 tools/survey_sr71.sh seam 6000 target/long-range/paged.png
    cmp target/long-range/local.bin target/long-range/pages.bin

For motion, add `FRONTIER_RANGE_STEP_M=32` to the benchmark command. Each
sample shifts the camera east by 32 m. This corresponds to 960 m/s at a
nominal 30 Hz. The camera returns to its original pose for the still.
Benchmarks include the CPU visibility work, uploads, and a GPU fence.
They exclude flight physics, cockpit, resolve, postprocessing, and disk
output. A fixed camera can use the original path's projection history.
Moving measurements avoid that advantage. The first sample is cold for
page residency. Initial pipeline setup precedes the timer.

## 8. Measurements on the Radeon 760M

The comparison uses Mesa RADV, 960 × 540, a 60 degree vertical FOV and
one native sample per pixel. Warm values are medians after the first
sample. All timings in this table are milliseconds. The 6 km summit
camera misses the world entirely.

| Fixed camera | Range | GPU budget | Pages | Cold | Warm | Warm samples |
|---|---:|---:|---:|---:|---:|---:|
| Summit | 6 km | original | 1 | 90 | 1.0 | 11 |
| Summit | 18 km | 1 GiB | 7 | 2234 | 22.4 | 11 |
| Summit | 24 km | 1 GiB | 10 | 3216 | 25.5 | 11 |
| Summit | 64 km | 2 GiB | 20 | 5490 | 33.2 | 9 |
| Cockpit | 64 km | 3 GiB | 38 | 11057 | 47.1 | 5 |
| Descent | 128 km | 1 GiB | 80 | 23379 | 4162 | 1 |

The 128 km frame retained 982 MiB in page buffers and 193 MiB of
compressed controls. It restored 68 pages on the second frame. The GPU
budget is a working-set setting. Increasing it does not change the field.

### Moving camera and native hit checks

The first 128 km sweep admitted a row of fifteen new pages after only
96 m of eastward motion. Its 7 GiB cache then missed twice per frame.
The moving median reached 984 ms and the slowest frame took 8212 ms.
The CPU selector now bounds the deepest transmitted terrain using the
same crest height, 4320-cell ray length, wake and rounding allowances as
the shader. Dynamic edit bounds can extend the interval in either
direction. Submerged eyes keep the full depth interval.

With 32 m eastward steps the following results were measured before
adding dense ground plants. Each still rendered after returning to the
original pose was byte-identical to the still before the tighter bound.
A repeated warm route is a limited sample of streaming behavior.

| Camera | Range | Budget | Cold ms | Moving p50 ms | p95 ms | Max ms | Moving samples |
|---|---:|---:|---:|---:|---:|---:|---:|
| Summit | 24 km | 1 GiB | 3170 | 24.17 | 29.41 | 35.08 | 23 |
| Summit | 64 km | 2 GiB | 5878 | 33.04 | 35.85 | 45.67 | 23 |
| Descent | 128 km | 7 GiB | 23010 | 64.66 | 79.40 | 101.76 | 15 |

The 128 km path retained 79 pages and used 6040 MiB of GPU buffers.
A level 24 km cockpit still at 256 km range was also completed with
the original selector. It took 396 pages. The 256 km still was rendered
during compilation and excluded from timing comparisons.

The original and paged paths at 6 km matched byte for byte on the
six-word hit records for `seam` and `coast`. These covered 1,036,800
pixels, including 6996 water samples. Final RGB differed on 44 and
64 pixels respectively, by at most 11 and 10 code values. The original
path guards long lighting probes relative to the eye. The paged path
has a full halo for each hit. Color equivalence remains open.

## Flight experiments beyond 256 km

An 800 km request means a flat-world slant range of 12,800,000 native
cells. This is a CLI and arithmetic limit. The renderer still assumes a
flat world. Do not infer interactive horizon flight from this setting.

The paged traversal uses a 32,000,000 miss sentinel, above the maximum
in-range Manhattan rank (sqrt(3) times the slant range). At Q22 a
doubled ray clock of 6.2 includes the last requested event. For close
events, 32 numerator units times 2^22 leaves ample room in a signed
32-bit difference. For the selected face n/m, let q be a predicted
crossing count for axis d. The correction uses

    e = d n - 2 q m
    exact = q + floor((e + 33 m) / (2 m)) - 16

Unsigned products wrap. The exact residual must fit signed i32 and the
prediction must be within 16 cells. At 12.8 million cells the error
budget covers numerator rounding, division, multiplication and
truncation for the tested GPU. The compute test compares the actual
kernel with independent integer division. Run it on a new backend.

Before loading a batch of up to 32 missing pages, dispatch the entry
part of the same pixel kernel. Each lane which survives the existing
range, ownership and prior-rank tests ORs its page bit into a shared
word. Read four bytes back once per batch. Prior ranks can only decrease
during the rest of the frame. An empty bit therefore proves no pixel
can win on that page. This does not apply to temporal frames. Fully
resident batches and eyes above the Earth terrain slab bypass readback. FRONTIER_RANGE_NO_PROBE=1 bypasses
the probe for paired comparisons.

### Spherical demand study

Run the independent study with

    rustc --edition=2021 -O tools/curved_demand.rs -o /tmp/curved-demand
    /tmp/curved-demand

At 960 × 540, a 60 degree vertical field of view and a level eye at
24 km, the 3,674 m shell yields 217,774 possible terrain rays. Of
these 214,126 meet a perfectly opaque spherical sea. The 3,144 unique
pages include 55,314 ray-page visits beginning on the ascending branch.
No actual Earth density samples or timings are implied. The synthetic
128 m roof still needs 1,591 pages. A tighter global roof alone cannot
make whole-page streaming cheap. See [the projection study](../../research/ASTRA_CURVED_RAYS.md)
and [alternatives for exact visibility](../../research/ASTRA_NATIVE_VISIBILITY.md).

## Curved Earth survey

The flat traversal above remains the default. A separate GPU entry point
traces native shell crossings for high-altitude Earth captures. To include
the entire visible limb at the survey altitude, run

    FRONTIER_CURVED_FLIGHT=1 FRONTIER_RANGE_HITS=output/limb.bin \
        tools/survey_sr71.sh level 800000 output/limb.png
    python3 tools/flight_distances.py output/limb.png --curved

Use an unedited procedural Earth with the eye above the top control plane
(3,674 m) and below 32 km. The GPU must support shader f64 and int64. This
is a survey mode. The highest ranges can take minutes to build. Normal
flights, collisions, weather and the world journal still use flat coordinates.

The chart preserves horizontal x and z in the tangent plane. At horizontal
offset x,z, a voxel altitude h in metres has tangent-space ordinate

    sqrt((6371000 + h)^2 - x^2 - z^2) - 6371000.

This keeps the eye and its local vertical fixed, with a small horizontal
stretch farther out. It does not implement spherical geodesy, wraparound
or changing the gravity vector in aircraft dynamics. In particular, moving
the eye moves the tangent chart. Ray positions are linear in x,z and
quadratic in squared radius. The shader considers both branches of that
quadratic and changes direction at closest approach, even when the change
does not leave the current voxel. Empty boxes are the same signed density,
canopy and shoot certificates used by the ordinary chart. No surface is
extracted and no octave is dropped based on range.

For a Q22 direction with negative vertical component -v, squared norm D
and eye radius A in cells, a doubled shell wall B has discriminant

    D (B - 2A) (B + 2A) + 4 (A v)^2.

At a nearly tangent crossing the solver uses the wrapped low word and
a floating estimate of the high word. Half-cell comparisons near a
lateral event use an integer residual. This is also needed when the GPU
lowers division to a reciprocal multiply for diagonal rays. The CPU
reference in tools/shell_cursor.rs uses independent i128 signs. Compare
it against the compiled traversal with the ignored curved_crossings
test in renderer/tests/flight_crossings.rs.

Each page covers a half-open horizontal core. The conservative projection
uses the smallest drop of the outer shell and the largest drop of the
inner shell over the core. Page rank increases along either branch and
jumps forward at the minimum. A batch can skip a cold page only if no
pixel can improve on its current hit. Water can transmit a later rock
sample across the boundary within the resident halo. The atmospheric
integral splits a chord into eight segments, evaluating its altitude
from squared radius at each boundary. This approximation affects
radiance only. The distance map uses hit centres before compositing the
aircraft and may differ from entry distance by centimetres.

### Cold horizon culling and visual inspection

During the curved demand pass, each candidate pixel minimises its
squared radius over the interval from page entry to the earlier of
the lateral exit and the far distance. The minimum occurs at the
closest point of the line clamped to that interval. We subtract two
native cells after rounding down and keep the lowest altitude in a
batch entry. A monotone rank change can only reduce demand.

The page core covers horizontal knot intervals 16 through 207. The
outermost corner lies at 208, and the smoothing stencil needs the
raw ring from 15 through 209. For each column, air_from bounds the
first layer of saturated air. An entire saturated layer plus its
neighbours remains air after smoothing and the support check.
Leave a further 64 m interval for possible crown overhang. Skip
the page only when all columns pass. A single uncertain column
restores the ordinary full-density path. The curved path requires
an unedited world. A previously entered water ray can use the
owner's halo for its final short segment.

Immutable Earth uploads omit complete aligned layers of saturated
sky, retaining the two exceptional upper boundary planes. The shader
restores the same air value and the 16-tile empty ancestor. The stored
climate and landform channels follow the compact array. The compressed
CPU backing cache is disabled for scans of more than 128 candidate
pages because it would cycle before a second sweep.

For the unobstructed wide-angle views use

    for view in skyline inlet rainforest; do
        FRONTIER_RANGE_HITS=output/$view.bin tools/survey_sr71.sh "$view" 800000 output/$view.png
        python3 tools/flight_distances.py output/$view.png --curved
        python3 tools/flight_inspect.py output/$view.png
    done

The inspector HTML embeds the original image and losslessly compressed
first-hit cell coordinates. Use a browser with DecompressionStream support.
The chart follows the eye. A moving aircraft does not travel across a
closed globe, and the weather, ocean and collision grids stay flat.

## Look around from a fixed point

The local panoramas in the flight album use six perpendicular
native camera captures at the same eye. Each face has a 90 degree
field of view. The browser looks up the closest captured ray without
averaging its depth with neighbouring rays. Drag to turn, scroll to zoom,
or use the arrow and plus/minus keys. The crosshair shows slant distance
to the centre of the first visible terrain, water or vegetation voxel.
It rounds the distance to a sixteenth of a metre before storage and
displays short ranges in metres. The two ground views use the same flat
projection as the game.

To reproduce the views, start in the frontier directory after building
the release binary. Each command is an offline job.

    python3 tools/flight_panorama.py output/flight-new/lookout --size 1792
    python3 tools/flight_panorama.py output/flight-new/stratosphere --size 2048 --seed 1704218804 --eye -50836 24000 -2873 --sun 266 13
    python3 tools/flight_panorama.py output/flight-new/wildflowers --seed 405369648 --eye 38372 136.9 -37758 --flat-range 6000 --size 1536
    python3 tools/flight_panorama.py output/flight-new/woodland --seed 1520260402 --eye 43485 153.58 -48666 --flat-range 6000 --size 1536
    python3 tools/flight_album.py

Each output directory has a standalone index.html. Files numbered 0
through 5 keep the individual renders. The script resumes from complete
faces, so choose a fresh directory after changing geometry or shading.
The viewer lets you change orientation, but changing position requires
new terrain queries. The horizon captures predate the last conifer pass.

## Choosing a range for a flight

The normal SR-71 launcher still uses 6 km. To try the extended range
in an unsaved world, use

    ./tools/play_sr71.sh --seed 1704218804 --capture-far 24000 --width 960 --height 540

For longer views with more memory available, try

    FRONTIER_RANGE_CACHE_MIB=2048 ./tools/play_sr71.sh --seed 1704218804 --capture-far 64000 --width 960 --height 540

These are flat-world playable paths. A slant range is a straight-line
distance from the camera. When flying 24 km above sea level with a
24 km range, very little ground will be in reach. The 800 km curved
path is for unedited survey cameras above the terrain slab. It can take
several minutes for one frame. Do not select it for a runway launch.


## Find a playable location in the regional survey

Open [the regional atlas](output/random-atlas/index.html) and select
**Choose a spawn** on any map. Click either panel to place the eye.
Drag from that point to set a heading. **Find habitat** locates the
sample farthest from the habitat edge in grid steps along X or Z.
The outside of the survey counts as an edge. This finds broad patches
of suitable climate. Local soils, crowns and slopes determine actual
plant cover.

The command launches an unsaved free flight with a fixed seed, camera
and target. Altitude is relative to the higher of the sampled ground
or sea. A 50 m grid can miss narrow spires. Use a higher starting point
if the camera is obstructed. Only the map uses this sampling interval.
The game still renders the 3D field at 6.25 cm.

To add the spawn picker to a completed flight survey, run

    python3 tools/earth_picker.py output/random-atlas
    python3 tools/atlas_views.py output/random-atlas --publish-only
    python3 tools/flight_album.py

The generated pages are self-contained and work locally. The atlas and
the flight album link to nearby files. Keep their directory structure
when moving those collections.
