> **Historical record.** For 6.8 development follow the [current guides](../../DOCUMENTATION.md). Commands and priorities below belong to this snapshot.

# Exact ground streaming experiment

See [the bounded procedural source experiment](POLYNOMIAL_GROUND.md)
for native-column rendering with a renderer-friendly canonical generator.

`exact_ground_stream` is a standalone flyable preview and benchmark for opaque
ground from Frontier's current procedural source. Every first hit is a native
6.25 cm column top or side. A quadtree records conservative ceilings, and
screen rays request exact pages where a first hit remains possible. Packed
pages retain integer height and ground material. Changing the page size
changes scheduling, memory, and traversal, while the surface is the same.

The preview uses keyboard free flight, diagnostic materials, and lighting
filtered from neighboring exact hits. It presents complete frames with a
status in the window title. When input reveals unready ground, the previous
complete frame stays on the screen while the requests finish. The preview
covers ground only. A game integration will also need vegetation, water,
voxel edits, caves, suitable visibility antialiasing, and a cache that can
recycle pages over a long route.

```sh
cargo build --release --locked -p frontier-renderer --bin exact_ground_stream
target/release/exact_ground_stream --interactive --far 185 --width 640 --height 360 \
  --page-side 32 --prefetch-siblings --stackless
```

WASD moves the camera, the arrow keys look, Space and Ctrl climb and descend,
Shift moves faster, Home returns to the original pose, and Esc closes the
preview. `--seed` accepts an integer. The supplied command uses seed
1685576058315138427 and a 185 m diagnostic view limit. The height and material
source is Eroded. The main game continues to use its standard launcher.

## What changed

- The first attempt used the existing full terrain bounds. On 400 sampled 1 m
  boxes near the Eroded test area their ceilings were about 167 m above their
  center samples. Mirroring the bedrock and province functions in conservative
  interval arithmetic reduced that to 14 m. The ceiling can ignore river
  cutting and secondary incision for opaque ground, since both only lower it.
- Persistent workers keep each thread's procedural climate, drainage, and
  erosion caches warm. Height page maxima propagate into the parent
  hierarchy, which can tighten bounds after generation.
- Pages pack exact integer heights with 8-, 16- or 32-bit values and retain
  the true maximum of each 4×4 native block. The GPU uses those maxima to
  skip work before intersecting native faces.
- Speculatively loading sibling pages reduces some round trips. Its memory
  cost can exceed the savings for a full horizon.
- The two GPU traversal modes use per-ray ancestor indices or parent links.
  Both use the same exact geometry and conservative rejection rules.
- `--interval-bounds` clips each noise query to the gradient cells it
  actually covers. `--drainage-bounds` also encloses the primary riverbed at
  small nodes. These are rejection bounds for the original terrain.
- `--certificates` retains only an exact maximum when all requesting rays
  pass over a native page. `--refine-roofs` tries tighter procedural
  certificates before generating that page.
- `--lookahead N` lets one ray per 8×8 group request up to N more nodes
  after its first unresolved node. `--resume` carries the proven empty
  prefix and its entry face into later passes for the same pose. As the
  number of unresolved pixels falls, lookahead follows a remaining ray
  in each group. Every reported first hit still needs a complete prefix.
- `--beams` shares conservative empty-prefix tests across an 8×8 group.
  `--block-packing` optionally encodes each exact 4×4 block from its own
  maximum, preserving the original integer heights and materials.
- `--sparse-blocks` requests just the intersected 4×4 blocks. Each page
  has a table with pointers to the exact data and conservative bounds for
  blocks a ray passed over. Roof refinement can certify a block before
  running native generation.
- `--delta-bounds` publishes appended hierarchy records and patches only
  changed ceilings or links. Large patches fall back to a full upload.
- `--vertical 8` experiments with sharing an exact horizontal traversal
  across eight pixel rows in a level camera. The pixel rows retain separate
  first intersections and radial range tests. A pitched or banked camera
  changes the horizontal azimuth within a screen column, so this mode
  currently requires a level headless camera.

## Radeon 760M results

Ryzen 5 7640U, Radeon 760M, RADV Vulkan Mesa 25.2.8. Headless GPU
timestamps cover first-hit tracing. Wall time includes submitting,
reading requests, and generating all pages needed at the sampled pose.
Stationary warm metrics exclude the start frame. Motion sampling fixes the
camera step at 1/60 s, with elapsed wall time measured independently.

| Case | Cold complete view | Warm or moving wall p50 / p95 |
| --- | ---: | ---: |
| Legacy spiky reference, 640×360, 300 m | 0.37 s | 7.54 / 8.12 ms |
| Eroded, 640×360, 185 m, walking-speed camera and gentle turn | 0.90 s | 8.48 / 44.44 ms |
| Eroded, 640×360, 185 m, 80 m/s and bank | 1.31 s | 76.95 / 118.32 ms |
| Eroded fixed view, 320×180, 6 km clip, 32-cell pages | 14.30 s | warm p95 approximately 5.8 ms |
| Eroded fixed view, 640×360, 6 km clip, 16-cell pages | 29.51 s | 10.98 / 16.44 ms |
| Eroded fixed view, 1080p, 185 m, parent-link traversal | 3.27 s | 27.20 / 49.47 ms |

The 6 km run at 640×360 used 71.04 MiB of packed column data and 4.46 MiB
of active hierarchy records. The farthest visible first hit at that pose
was 2.52 km. Adding sibling prefetch hit the 96 MiB cache capacity and
left 301 pixels unresolved. The walking and banked short-range routes
completed 96 frames each with zero unresolved pixels and remained above
the terrain. An open high-altitude view reached terrain 4.65 km away
and exhausted the hierarchy capacity with 25,878 unresolved pixels at
320×180.

The CPU audits used an independent flat native-column traversal and
agreed on terrain versus sky for the tested complete views. Splitting
the ray origin into integer cells and a fractional part reduced the
walking audit's maximum depth error from 111 mm to 0.013 mm. The fixed
1080p audit still had an 87 mm grazing depth outlier. Page compression,
the Eroded ceiling and both shaders have dedicated tests.

## Open 6 km horizon

The open view looks down from 1,100 m above Eroded ground on the same
seed and exercises long visible intersections. The complete packed
320×180 runs all returned the same depth buffer,
with a farthest first hit of 5,999.61 m and 5,718 pixels hitting beyond 3 km.
The independent native traversal agreed on hit coverage for all 64 audit
rays, with a maximum depth error of 0.73 mm.

| 320×180, identical open camera | Cold complete view | Warm GPU p95 | Native payload |
| --- | ---: | ---: | ---: |
| Interval, certificates, beams, lookahead | 94.88 s | 7.36 ms | 83.07 MiB |
| Same plus saved empty prefixes | 85.29 s | 7.47 ms | 83.07 MiB |
| Watershed bounds, saved prefixes, more lookahead | 56.97 s | 6.59 ms | 83.91 MiB |
| Watershed bounds, refined roofs, adaptive lookahead and block packing | 48.38 s | 6.60 ms | 72.44 MiB |
| Requested 4×4 blocks, adaptive lookahead | 19.44 s | 15.15 ms | at least 56.12 MiB of table entries |

The warm samples contain 5, 9, 11, 9 and 5 frames respectively. GPU timings
cover visibility. They exclude lighting, clouds, water, vegetation and the
rest of a game frame. The lossless block-packed run used another 12.18 MiB
of active hierarchy records. Capacity is reserved separately from resident
data. The saved-prefix runs match the restarted rays byte for byte.

At 640×360, the first watershed configuration exhausted the 256 MiB
native payload cache with 13,955 pixels pending. The packed configuration
at 384 MiB capacity completed the same camera in 117.85 s. Its exact
view reached 5,999.86 m, with 22,861 pixels hitting farther than 3 km.
Five stationary visibility samples took 17.59 ms GPU p95 and 19.01 ms
wall p95. The first moving and banked sample took another 64.09 s to
complete. The next sample exhausted the cache with 36,101 pending rays.
These results leave startup, moving-view residency and 1080p visibility
outside the playability target.

Sparse 16-cell tables completed the same 640×360 view in 67.96 s with
71.35 MiB of active block data and 48.44 MiB of active hierarchy records.
The complete image is pixel-identical to the packed configuration.
All 64 native audit rays agreed on coverage, with a maximum depth error
of 1.63 mm. Across eight warm passes GPU p50 was 17.45 ms,
with 33.11 ms p95. The 4.19-million-node cap left 558 rays unresolved.
Increasing the reserved capacity to 8.39 million nodes let the view finish
with 4.23 million active nodes.

The 1920×1080 run used sparse blocks, 32-cell tables with a 384 MiB
payload budget, and the same open camera. It exceeded the 130 s probe
limit. The last complete report batch was at pass 320 with 514,100
pixels still pending. The run produced no complete 1080p frame.
Its partial pass timings are unsuitable for comparison with complete
visibility frames.

Saved prefixes reduced the summed GPU time across 438 startup passes
from 2.76 s to 0.11 s. CPU bounds and column generation remained the
bottleneck. The 48.38 s run still generated 174,044 native pages while
retaining 58,369. Sharper bounds eliminated many unnecessary pages in
this pose. Reducing the number of evaluated native columns is the larger
remaining opportunity.

The 320×180 sparse run generated 40.9 million native columns, down from
178.2 million in the packed run. The first two moving and banked samples at
80 m/s took 16.61 s and 15.32 s. The next exceeded the 144 MiB page budget.
Sparse tables reduced generation and storage. More lookups slowed warm
visibility, and the streaming cost remained too high for flight.

With narrower block roofs enabled, the matched incremental-upload test
finished at 17.50 s and 17.33 s. Full hierarchy uploads took 20.60 s and
20.49 s in the same two order-swapped pairs. All four runs needed 662
passes and produced bit-identical depths, including when compared with
the independently scheduled packed run. The incremental mode's warm
GPU p95 was 14.30–14.62 ms across six warm frames in each run.

On a separate level 640×360 camera with a 185 m clip, the 8-row traversal
and independent rays agreed on coverage at all 230,400 pixels, with a
maximum depth difference of 0.061 mm. Across 19 warm samples their median
GPU times were 4.73 ms and 5.34 ms respectively. This limited fixture does
not establish a benefit for arbitrary camera orientations.

The preview can fly through the same source. The cache currently grows
until its cap or a spatial recenter. The measurements point to GPU-side
native column generation and a rolling cache that recycles data and
preserves proofs during flight. Either approach needs to keep exact
occupancy parity with the canonical terrain.

## Reproduce the short flight and the 6 km test

```sh
bench=target/release/exact_ground_stream
"$bench" --far 185 --width 640 --height 360 --page-side 32 \
  --eye -6688,510,6080 --target -6548,475,6220 --frames 96 --bank 12 \
  --rounds 160 --audit 12 --capture-motion --prefetch-siblings --output output/exact-flight
"$bench" --far 6000 --width 640 --height 360 --page-side 16 --frames 12 \
  --speed 0 --rounds 512 --audit 10 --stackless --output output/exact-far
"$bench" --eye -6688,1450,6080 --target -5350,900,8360 \
  --far 6000 --width 320 --height 180 --page-side 32 --cache-mib 96 \
  --node-limit 2097152 --stackless --drainage-bounds --refine-roofs \
  --block-packing --beams --lookahead 12 --resume --rounds 512 \
  --frames 10 --speed 0 --audit 8 --output output/exact-open-6km
"$bench" --eye -6688,1450,6080 --target -5350,900,8360 \
  --far 6000 --width 640 --height 360 --page-side 32 --cache-mib 384 \
  --node-limit 4194304 --stackless --drainage-bounds --refine-roofs \
  --block-packing --beams --lookahead 8 --resume --rounds 512 \
  --frames 11 --stationary-frames 5 --speed 80 --bank 4 \
  --capture-motion --output output/exact-open-banked
"$bench" --eye -6688,1450,6080 --target -5350,900,8360 \
  --far 6000 --width 640 --height 360 --page-side 16 --cache-mib 192 \
  --node-limit 8388608 --stackless --drainage-bounds --sparse-blocks \
  --refine-roofs --beams --lookahead 48 --resume --rounds 1800 \
  --frames 9 --speed 0 --audit 8 --output output/exact-open-sparse
"$bench" --eye -6688,1450,6080 --target -5350,900,8360 \
  --far 6000 --width 320 --height 180 --page-side 32 --cache-mib 96 \
  --node-limit 2097152 --stackless --drainage-bounds --sparse-blocks \
  --refine-roofs --delta-bounds --beams --lookahead 48 --resume \
  --rounds 1800 --frames 7 --speed 0 --audit 8 --output output/exact-open-delta
```

The reports include first-hit range, unresolved pixels, failed queries,
camera ground clearance, native page residency, and measured wall and GPU
timings. Diagnostic captures identify unresolved rays with a checker pattern.

## Integrated native-detail renderer

The Eroded `--module-flora` benchmark uses the playable renderer and its
canonical 6.25 cm columns, sparse rock and world edits, native vegetation,
water and atmosphere. The page-request prototype above has separate
measurements. Both renderers report their view range.

- Terrain rays share conservative empty prefixes and use exact maxima over
  the 32×32- and 128×128-cell regions of the local column cache. Far views
  separate the search for possible intervals from native face intersection.
  With native vegetation active, the second interval can use the plant
  buffer before placement fills it. If its boundary cannot be reconstructed
  exactly, traversal resumes after the first tested interval. Shading reads
  the completed per-pixel hit buffer in the supported single-sample path.
  Larger single-sample windows reserve more hit storage when the adapter can
  provide it. Resizing rebinds the existing terrain buffers and keeps
  the larger reservation available. The wide path uses the general terrain
  solver and the foliage raster path. A projected depth comparison skips
  foliage known to be behind opaque terrain. It keeps the original plant
  ray interval and accounts for equal-depth ordering and the near-volume
  depth adjustment. Multisampling and targets beyond the screen buffer
  use per-fragment traversal.
- Recenter workers build new controls, bounds and sparse column data from
  an immutable world snapshot. The current window covers the camera while
  this work proceeds. Publication checks the window's coverage and the world
  revision. Moving the window reuses overlapping controls and unmodified
  rock and edit patches. The first window can also build during device
  and pipeline setup.
- Sparse edits pack two runs per storage slot when their upper endpoints
  fit signed 24 bits. Each run keeps its full lower endpoint and material.
  Other runs keep the full-width encoding. Small edits update the affected
  patch and its hierarchy bounds in the existing GPU allocation. A new
  allocation stages the roof data directly in the mapped device buffer.
  Natural rock enumeration uses conservative bounds on caves, overhangs
  and arches before evaluating their original shapes. Each formation checks
  its finite solid column intervals for a face-connected path into the
  native mineral bed. Support can travel horizontally through a roof or
  arch pier. The first occupancy query builds this proof once per cached
  feature and stores the ungrounded column numbers or consecutive ranges,
  whichever occupies fewer words.
  Visible water levels do not participate in the support test.
  Of 260 seed-generated arches across 11 seeds, 258 already had solid
  ground at both piers. For a missing bearing, gravity placement lowers
  the existing arch enough to seat a tenth of each pier footprint, up to
  half the central opening height. Seed 5000165341421166568 previously
  suspended a 925,741-cell arch. A 2.50 m translation leaves a 3.31 m
  opening, 912,464 exposed cells and ground contact at both original piers.
  An independent column-connectivity scan of 780 caves, overhangs and
  arches across the eleven seeds found zero detached solid components
  after placement. Their correction payloads totaled 7,520 bytes, with
  a maximum of 352 bytes for one formation.
  A window-control reuse experiment reduced isolated support work on 96
  distant formations from 24.83 ms median and 113.15 ms p95 to 2.68 and
  3.45 ms. Ordinary window sampling already warms terrain generation.
  Across eight remote 6 km views, complete overlay construction used
  1.78% more aggregate CPU time with explicit control reuse and 1.41%
  more after a 1.024 km recenter. Both paths produced identical overlay
  words at all 90,441,424 addresses tested. The shipping build uses
  the canonical per-formation ground stencil. The ignored renderer test
  `flight_rock_overlay_matches_fresh_world_after_a_shift` compares
  every published overlay and terrain control with an independently
  generated world at the same coordinates.
- The horizon and aircraft navigation map reuse exact terrain column
  heights where the current window has them. The same canonical source
  answers any requests beyond it. Terrain lighting uses fewer auxiliary
  textures when the native surface provides its own material data.
- Native vegetation reuses deterministic planting sites and shared module
  occupancy. Conservative depth and screen bounds determine where to
  evaluate rays. Maxima across 8×8, 32×32 and 128×128 pixels cull plants
  occluded by opaque terrain. The binned path preserves the nearest voxel
  and the same equal-depth instance ordering as the raster path for the
  same list.

The window, bound hierarchy and screen bins govern where data is reused or
where empty ray intervals can be skipped. Occupancy, material selection and
visibility use the same world source. `FRONTIER_BOUNCE_STUDY=1` enables the
optional material-tinted indirect lighting experiment.

An edited-arch comparison on seed 1601932663 tested a direct cache of the
two upper native material runs. It used 11 MiB across 44 dense patches.
On two reversed-order 720p runs, full GPU p95 was 13.06 and 12.26 ms with
the cache, and 12.63 and 12.25 ms with the direct column index. At 1080p,
the corresponding pairs were 22.90 and 23.18 ms, and 30.76 and 23.46 ms.
The second 1080p run measured 2.93 ms versus 2.98 ms for native repair.
The shipping path retains the direct column index and conservative air
intervals. These timings cover the arch route and hardware used for this test.

The open mountain route uses seed 19, a 6 km radial view range, a 60°
vertical field of view and the normal atmosphere. The fixed step gives
each build the same camera path. Frame intervals include presentation and
CPU work. The GPU report tracks render commands from shadows through
compositing and UI, with terrain and vegetation timings reported separately.

```bash
cargo build --release --locked -p frontier-tools --bin frontier
FRONTIER_NATIVE_FRAME_REUSE=0 target/release/frontier \
  --preset eroded --module-flora --weather off --naadf off --msaa 1 \
  --seed 19 --eye -5040,1350,-16325 --target -1850,930,-18520 \
  --capture-far 6000 --fov-y 60 --width 1920 --height 1080 \
  --sun-elevation 28 --sun-azimuth 22 --benchmark-input-lock --uncapped \
  --route fly --route-speed 90 --route-step .0166667 --route-clock frame \
  --warmup 40 --frames 240 --report /tmp/frontier-native-range.json
```

The implementation draws on [ray-guided streaming](https://www-sop.inria.fr/reves/Basilic/2009/CNLE09/CNLE09.pdf)
and [hierarchical heightfield ray traversal](https://diglib.eg.org/items/2e7fb9c6-3bff-46e4-821e-80218187e456).
The shared empty prefix also follows the beam optimization described in
[Efficient Sparse Voxel Octrees](https://research.nvidia.com/sites/default/files/publications/laine2010i3d_paper.pdf).
All geometry in this experiment is the same native ground at every distance.
The hierarchy is used for conservative skipping.

### Radeon 760M measurements

The release comparison used the Ryzen 5 7640U and Radeon 760M with RADV on
Mesa 25.2.8. The original binary includes the branch changes present before
this optimization pass. Each route ran twice per build in original,
optimized, optimized, original order with the same starting view, world,
render extent, sample count and detail. The grounded walking runs used
the same controls with real-time collision and walking motion. The fixed
free-camera routes used identical poses. The table gives the median of
the two per-run measurements. These are presented frame intervals in
milliseconds with single-sample rendering.

| Route | Resolution | Original p50 / p95 / p99 | Optimized p50 / p95 / p99 |
| --- | --- | ---: | ---: |
| Woodland walk, near NAADF enabled | 1920×1080 | 62.3 / 72.2 / 75.2 | 41.8 / 48.9 / 51.4 |
| Open mountains, 6 km | 1920×1080 | 58.7 / 65.3 / 67.7 | 48.5 / 53.5 / 54.7 |
| Banking flight, 6 km | 1920×1080 | 78.5 / 96.3 / 99.7 | 60.5 / 81.9 / 86.3 |
| Meadow walk, near NAADF enabled | 1280×720 | 23.8 / 30.8 / 33.5 | 17.2 / 24.5 / 27.1 |
| DA62 cockpit, 6 km | 1280×720 | 20.8 / 37.4 / 82.1 | 15.5 / 32.7 / 40.7 |
| DA62 chase, 6 km | 1280×720 | 49.6 / 67.4 / 112.2 | 39.8 / 46.8 / 53.2 |
| Open mountains, maximized 6 km view | 2190×1435 | 165.4 / 177.7 / 185.3 | 72.2 / 79.3 / 82.0 |

The first terrain-ready frame in the 1080p mountain route arrived in 5.35
seconds before and 2.14 seconds after. Two 90 m/s routes crossed a native
window boundary with coverage throughout the measured interval. Each run
provided 679 post-warmup samples. The maximum presented interval across
the straight-flight repeats fell from 1,212 to 35 ms and the diagonal
maximum fell from 1,127 to 34 ms. At 1080p in the open mountain route the
optimized GPU render span was 46.16 ms median, including 34.64 ms in native
visibility traversal. Dense distant slopes and a banking camera remain
expensive on this hardware.

Thirteen matched 1080p views produced identical packed terrain hit records
at all 26,956,800 pixels. The farthest observed hit was 5,999.987 m. Six
2560×1440 captures matched the full depth buffer including vegetation.
Color checks used repeat original captures to account for variation at
equal-depth foliage overlaps. The renderer also passed the exact edit
recenter and same-instance vegetation checks on the Radeon.

### Early rejection and exact scan resume

The two-candidate scan runs the native solver's existing conservative dry
patch root test before recording an interval. An empty interval stays in the
broad traversal. Possible intersections continue to the same native column
walker. Water and edited columns still go through the ordinary repair path.

When the first potential interval arrives after the ordinary candidate
counter fills, the scanner can preserve its exact distance bits, grid entry,
face and iteration in the existing two-word result. The continuation begins
with that untested interval. Records outside the packed range use the full
traversal. This reduces repeated work on grazing mountain rays with the same
native voxel geometry and visual settings. Set `FRONTIER_NATIVE_SCAN_PROOF=0`
to compare with the original scan and continuation in the same executable.

On the Radeon 760M, the 199-sample 1920×1080 release replays measured
53.05 → 47.31 ms median frame time over open mountains, 51.24 → 45.71 ms
along grazing ridgelines, and 72.07 → 62.62 ms in the longer banked route.
Each set ran twice per build with matching camera, source, 6 km horizon
and single-sample settings. The baseline was the release immediately
before this change.

Eighteen 1080p and six 2560×1440 views matched all 59,443,200 packed hit
records, including water, edited shapes, natural rock and banked views.
Three proof-disabled checks and three native views with vegetation disabled
also matched. The fixed Legacy player view matched in linear RGB and had
the same error against the independent 256-sample reference.

### Exact voxel frame rate at 720p and 1080p on the Radeon 760M

Release builds were compared against the working executable frozen at the start
of the four-hour run on November 28, 2026. At the ordinary single-sample
setting, the median of the 19 distinct routes' FPS gains was 16.1%.
The table pools each camera's original and reverse-order runs. Frame intervals
include the game loop and presentation in an uncapped Vulkan window. Tests ran
on the Ryzen 5 7640U and integrated Radeon 760M with Mesa RADV 25.2.8.
Both builds used identical per-route simulation, scene settings, pixel sampling,
and 6.25 cm columns. Woodland ground walking uses the 1.6 km fixture. Most
flight routes use the 6 km horizon. All reported zero generated terrain
triangles and one native geometry level.

| Scene | Resolution | Actual FPS | Gain | Frame p95 (ms) | Frame p99 (ms) |
| --- | --- | ---: | ---: | ---: | ---: |
| 190 m/s diagonal flight and recenter | 720p | 42.7 → 47.9 | +12.4% | 28.7 → 25.4 | 33.5 → 29.0 |
| Banking flight | 1080p | 13.8 → 16.0 | +15.5% | 89.0 → 74.4 | 94.1 → 77.2 |
| DA62 chase | 1080p | 13.3 → 15.6 | +17.2% | 99.7 → 79.2 | 119.1 → 90.7 |
| DA62 chase | 720p | 22.5 → 27.1 | +20.6% | 59.8 → 44.2 | 70.7 → 59.7 |
| DA62 chase, convective storm | 720p | 49.7 → 55.0 | +10.5% | 39.6 → 40.0 | 42.5 → 41.1 |
| DA62 cockpit | 720p | 50.4 → 58.5 | +16.1% | 35.5 → 40.8 | 39.7 → 44.6 |
| Dune field flyover | 720p | 55.2 → 63.0 | +14.2% | 22.0 → 18.8 | 25.9 → 20.2 |
| Grassland ground walk | 720p | 52.8 → 56.7 | +7.5% | 27.3 → 24.6 | 29.5 → 26.6 |
| Grazing ridgeline | 1080p | 21.4 → 25.3 | +18.0% | 53.9 → 44.2 | 57.4 → 46.4 |
| High-altitude DA62 chase, regional weather | 720p | 28.7 → 35.6 | +24.0% | 48.2 → 39.5 | 56.4 → 49.5 |
| Low meadow turning route | 720p | 51.3 → 57.2 | +11.4% | 26.9 → 24.2 | 30.1 → 25.8 |
| Low woodland turning route | 1080p | 22.7 → 24.5 | +8.0% | 51.2 → 46.5 | 53.9 → 49.0 |
| Low woodland turning route | 720p | 42.7 → 45.3 | +6.1% | 27.6 → 26.7 | 29.3 → 29.3 |
| Mesa flyover | 720p | 47.2 → 57.9 | +22.7% | 26.7 → 20.9 | 30.5 → 22.1 |
| Open mountains | 1080p | 19.3 → 22.5 | +16.7% | 58.2 → 49.3 | 61.5 → 51.0 |
| Open mountains | 720p | 36.8 → 44.5 | +20.9% | 31.9 → 25.9 | 34.1 → 26.9 |
| Rain-deck flyover | 720p | 63.5 → 74.6 | +17.6% | 19.1 → 16.1 | 20.1 → 17.2 |
| Tundra flyover | 720p | 27.6 → 32.5 | +17.6% | 40.1 → 34.9 | 43.9 → 37.0 |
| Woodland ground walk | 720p | 38.2 → 43.3 | +13.4% | 31.8 → 26.8 | 34.4 → 28.2 |

#### Four-sample MSAA

The optional 4× path intersects and shades individual hardware sample
positions in the fragment shader. The default single-sample compute path
receives most of the speedup. At 1080p, exact 4× terrain in open mountains
continues to cost hundreds of milliseconds per frame on this GPU.

| Scene | Resolution | Actual FPS | Gain | Frame p95 (ms) | Frame p99 (ms) |
| --- | --- | ---: | ---: | ---: | ---: |
| DA62 chase | 720p | 3.4 → 3.6 | +5.7% | 346.6 → 314.9 | 388.6 → 333.1 |
| DA62 cockpit | 720p | 3.4 → 3.6 | +5.4% | 335.6 → 311.8 | 375.5 → 323.3 |
| Low woodland turning route | 720p | 5.5 → 5.8 | +4.4% | 209.1 → 196.8 | 214.0 → 202.1 |
| Open mountains | 1080p | 2.6 → 2.7 | +4.9% | 410.6 → 389.6 | 423.5 → 395.3 |

#### What changed

* The native terrain walker caches patch-local integer DDA state. Exact integer bilinear coefficients apply where representable, with the wide-range fallback retained. A column can skip its habitat calculation when its evaluated bed and both original cover bounds already exclude a first hit.
* For near rays a workgroup tests shared intervals against conservative roof bounds. Unknown and edited intervals continue through ordinary first-hit traversal. Every screen sample still produces its own visibility result.
* Plant visibility workgroups share their bin address. Each existing plant brick pointer also carries eight occupancy bits. Skipping an empty 2³ subregion retains the native DDA face priority at corner and edge ties. No plant voxels or instances were removed.
* A viewport allocates hit, ray and flora scratch buffers according to demand and can grow them on resize or capture. Native cover uploads use 64 queue writes in place of 2,048, and eliminate a 21.3 MiB temporary copy. The native roof hierarchy reuses overlapping work after a shift. CPU terrain generation shares immutable drainage calculations and vectorizes gradient corners on supported processors.

#### Fidelity and frame pacing

Across 18 views covering odd-sized and 1080p framebuffers, all 18,680,412
packed terrain hit records matched with zero unresolved rays. The farthest
validated hit was 5,999.998 m. Another 22 shaded views, including six biomes,
nearby NAADF, water, vegetation and weather, gave identical final depth and
coverage at all 15,454,812 pixels. Sparse equal-depth color ownership still
varies between runs. There were 147 differing shaded pixels against baseline
and 136 when the original was compared with itself on the affected views.
The six-biome subset had 26 different color pixels out of 5,529,600 and 23 in
the original self-repeat. The separate 4× color comparison changed 73 pixels
across three views, versus 105 in original self-repeats. The same-instance
foliage check matched in linear RGB and depth. The fixed Legacy camera
gave identical linear RGB and identical RMSE against its independent
256-sample reference. The latter is one reference camera.

1,048,576 GPU rays across all 29 plant templates (including edited cells)
matched reference distance, normal, cell and material. Simply leaping over
the empty subregion with its incoming face would have given 10,002 wrong
normals in this same test. We discarded that version. Other equivalence checks
covered 23,392,332 column arithmetic cases, 26,214,400 gradient input pairs
and all 5,592,320 uploaded cover words. The release test suites passed 634
renderer tests and 222 world tests, plus eight explicitly selected on-device
integration cases for edits, recentering, water and foliage. The original
terrain-only raw capture switch excludes nearby NAADF by design. The eight
near-field cameras used the final composited floating-point depth attachment.

On open mountains at 1080p the first set of GPU timestamps located 28.7 ms
of the new frame in terrain traversal, down from 35.3 ms. During the banking
route the terrain trace consumed 31.5 ms and vegetation color drawing 20.0 ms.
At 720p in open mountains the renderer reported terrain allocations of
143.7 → 131.4 MiB and native vegetation allocations of 91.4 → 65.6 MiB.
Time to first recorded open-mountain frame improved at 720p (2.33 → 2.14 s)
but varied at 1080p (2.36 → 2.51 s). All four diagonal 190 m/s runs published
three native windows and maintained terrain coverage and zero unresolved terrain
throughout the 664 measured intervals in each run.

The cockpit still exhibits periodic long frames. In two profiled runs, 66 of
404 post-warmup preparations exceeded 20 ms. Within those frames, the nearby
NAADF update took 27.2 ms median, rolling terrain took 5.7 ms and aircraft
physics took 0.17 ms. The HUD and per-column CPU collision caching experiments
did not reliably improve cockpit frame pacing and were left out. The parked
aircraft cannot use the airborne physics benchmark flag, so those optional
profiling rows were excluded. The convective test did contain a storm
(1,057 cloud cells, peak rain about 141 mm/h in one recorded run). Its
higher average FPS coexists with an approximately 40 ms p95.

The main remaining opportunities are the CPU cost of publishing nearby
NAADF volumes during flight and the GPU cost of finding native terrain
and plant intersections in banked 1080p views. These measurements do not
establish a hardware limit.

### Research review after the four-hour optimization pass

This review follows the active `experiment/exact-ground-stream` path from the
frame loop through the canonical source, resident terrain controls, native
column traversal, plant placement and visibility, NAADF publication, and
atmosphere composition. It reanalyzes the Radeon 760M release reports and
includes a new offline test of the exact relief atlas. The estimates below
describe opportunities and benchmarks to run. They are not measured speedups.

| View | Full GPU p50 | Native terrain trace | Native repair | Plant placement | Plant color |
| --- | ---: | ---: | ---: | ---: | ---: |
| 1080p open mountains | 40.72 ms | 28.69 ms | 0.74 ms | 0.68 ms | 4.26 ms |
| 1080p banking flight | 64.46 ms | 31.46 ms | 3.48 ms | 3.91 ms | 19.99 ms |
| 720p DA62 cockpit | 14.81 ms | 5.64 ms | 0.61 ms | 0.52 ms | 2.69 ms |
| 720p woodland walk | 21.69 ms | 8.14 ms | 0.27 ms | 3.80 ms | 3.33 ms |

The table uses the medians of each run's GPU medians. Its columns describe
different scopes and do not form a timing identity. Full frame intervals
include CPU work and presentation. An illustrative GPU budget holds the
remaining cost fixed. Halving the 1080p open terrain trace would bring the
40.7 ms GPU median to about 26.4 ms. Halving both terrain and plant color in
the bank would still leave about 38.7 ms. A 33.3 ms banked-flight target
requires substantial progress on multiple stages. Atmosphere and water
still need individual timestamps in expensive weather views. The slow
cockpit interval is a different problem.

#### 1. Remove recurrent airborne NAADF rebuilds

Across the recorded airborne DA62 cockpit and chase runs the logs contain
35–43 residency messages per 260-frame run. The convective chase logged
36–37 per 210 frames. Grounded woodland logged one initial publication and
then 9–11 strip updates. The final reported airborne volumes had zero
mixed chunks. The report's shift counters cover the final live volume, so
the logs expose rebuilds that a final shift counter alone conceals. Within
the slow cockpit preparations the measured NAADF update took 27.2 ms
median. This scope includes resource preparation and publication. It does
not isolate driver compilation.

The cause is consistent with two concrete source paths. `stream::target`
moves by a bounded root increment. Its minimum step is two one-meter roots.
The airborne replay can cover about two meters per simulation frame. When
the camera outruns the active volume by another half-radius,
`Experiment::poll` cancels and resets its request. A new `Reply::Built`
constructs `Pending` on the render thread. `Pending::with_storage` creates
buffers, texture views, layouts and a new render pipeline. `make_pipeline`
also assembles and validates the WGSL module. Even a warm driver shader
cache leaves application-side creation and validation. Instrument
`with_storage`, `make_pipeline`, queue writes and stale job cancellation
independently. Keep per-session counters for starts, abandonment, empty
publication, shader creations and actual visibility ownership. [Vulkan pipeline creation and caching](https://docs.vulkan.org/refpages/latest/refpages/source/VK_EXT_pipeline_creation_cache_control.html)

The first prototype should retain a per-device shared layout and pipeline
for each actual specialization. Include scene target formats, multisampling,
rolling-water layout, traversal options, leaf encoding and root mode in
the key. Cache creation and snapshot construction are separate experiments.
The second prototype should publish an exact empty-region certificate when
the entire demanded volume is provably air. Use a conservative canonical
visible-height roof and include edits, tagged structures, overflow and
dynamic or formation data whenever they can contribute. For positions
outside valid bounds or with an unknown revision, use the normal path.
A certificate should publish no opaque owner and should never hide a region
that the existing exact path covers. Verify any effect on the NAADF boundary
and water optics, shadows, edits, terrain/floor collision and on-demand
descent. Never infer emptiness from altitude alone or from zero mixed
chunks. A uniform solid volume also has zero mixed chunks.

For populated volumes, compute demand from the latest camera/velocity
at publication granularity. Compare current 2 m steps with a bounded
multi-root shift and prepare only the newest unsatisfied destination.
Preserve active roots until the incoming revision is ready, stage transfers
under a time budget and guard cancellation near a runway, on reversals, and
when edits arrive mid-flight. For large moves the cheaper transaction may
be a full fresh volume. The 2026 NAADF paper's transferable lesson is that
its acceleration is a cache over unchanged occupancy, with local updates
and three compact levels. Its path-tracing throughput relative to other
structures does not measure Frontier's Rust/wgpu publication cost. [NAADF paper and authors' code](https://onlinelibrary.wiley.com/doi/full/10.1111/cgf.70413), [Reference implementation](https://github.com/cg-tuwien/NAADF)

**First target:** reduce the cockpit's 40.8 ms p95 below 30 ms in an
order-swapped replay, with equal output around takeoff, descent, edits and
water. Record cold and warmed runs separately. Reassess whether the exact
whole-volume renderer can eventually serve as a sparse cache for the
3D exceptions only. The current path also participates in ownership,
lighting and optics, so removing it requires independent composed-image
verification.

#### 2. Reduce exact patch work inside the terrain traversal

The broad traversal in `native_lattice.wgsl` already tests height roofs and
maintains a stackless grid state. The default far binary has selectable
early rejection, an optional two-interval sweep and exact continuation.
In a separately selected and instrumented two-interval kernel, patch tests
took 23.0 of 33.1 ms on a fixed 1080p mountain view. Broad scanning took
5.7 ms and continuation 4.4 ms. This is attribution for that kernel and
pose, not the same pass breakdown as the release table. Within a candidate
patch the solver reads four canonical controls and a template, bounds the
quadratic height carrier, walks 4×4 roofs, and visits native columns when
it cannot prove a miss. Cover and material tags make expensive mixed and
wet cases distinct from bare dry rock.

**First candidate, use the ray's horizontal corridor.** Keep the existing
test of the quadratic ray-height difference. If outward-rounded x/z
intervals prove the ray lies in a narrow strip, use a bound for that strip.
Advance only to the verified interval boundary. Diagonal rays, grazing
grid ties and ambiguous floating-point endpoints use the original path.
Start with aligned 4×1 and 1×4 strips at the existing 4×4 alignment. Then
test 16×1, 1×16 or wider strips only where certificates remove more work
than their loads. At one byte per strip height per template, the first
two directional tables would be 2 MiB across 256 templates for one scalar
profile, plus padding and any additional habitat profiles. A useful
ranking criterion is avoided leaf visits per added texture read. The
memory tradeoff can favor storing strips only for the common dry cases.

The offline census used all 256 existing 128×128 templates. For each
material/habitat profile it compared 262,144 square roofs and 2,097,152
aligned short strip roofs. Conservative potential column tops use signed
relief and the unshortened or habitat-capped cover. The result is a
comparison of possible upper bounds at fixed profiles. It does not weight
world occurrence or test which ray intervals qualify.

| Profile | Tighter by coupling relief and blade height inside the same 4×4 | Tighter using a 4×1 or 1×4 strip | Mean strip decrease |
| --- | ---: | ---: | ---: |
| Bare rock, relief weight 64 | 0% | 39.9% | 0.49 voxels |
| Open grass, weight 12, cover cap 10 | 15.2% | 67.2% | 1.68 voxels |
| Sheltered grass, weight 12 | 7.0% | 36.5% | 0.83 voxels |
| Heath, weight 18 | 9.8% | 39.1% | 0.57 voxels |

In the open-grass profile, 43.1% of eligible atlas strips lowered the
roof by at least two voxels. Coupling the two heights without changing
the footprint lowered it by two voxels in about 0.2% of blocks. This
prioritizes directional bounds over a broad atlas format redesign. The
comparison is against the equivalent signed square roof with the matching
sheltered/heath option. The actual far shader uses a looser cover variant
in some configurations. Strip certificates need their own oracle, including
every cap, weight, rotation, access at template edges and scaled height range.
RMIP uses rectangular bounds for displaced surface traversal. Frontier
can reuse that bounding idea on its integer residual values while retaining
its own leaf intersection and exact voxel face. Dick et al. demonstrate
robust grid entry and exit arithmetic and maximum-height skipping. Their
sampled terrain quality controls are separate from Frontier's canonical
surface. [RMIP, sections 4–5](https://www.iliyan.com/publications/RMIP/RMIP_SigAsia2023.pdf), [Dick et al., section 3](https://www.cs.cit.tum.de/fileadmin/w00cfj/cg/Research/Publications/2009/GPU_Ray-Casting/EG09AreasTerrain.pdf)

**Second candidate, split distance-to-hit arithmetic from material and
habitat work.** Profile a dry homogeneous kernel which keeps fewer values
live. Use canonical integer bed arithmetic and delay pigment and face-side
material selection until a hit. Compute an exact upper bound from the raw
blade and only evaluate community noise if that bound can win. The
four-hour patch has part of this rejection in place. Extending it requires
an audit of which fields a particular pass still loads and uses. A compact
immutable patch record may save work if visitation is coherent,
but the previous descriptor packing results were mixed. Measure shader
registers, spills and bank/wave stalls before choosing a layout. Try a
subgroup-uniform fast path where lanes agree on the patch and template.
Keep the direct gather when the lanes disagree. Retain ordinary wet,
edited and mixed-material fallback, including water and face ties.

**Third candidate, cache exact columns only where rays repeatedly use
them.** The current renderer proves a near 64 m cache is possible.
Use small, versioned pages to evaluate the economics of caching heavily
reused far grazing patches as well. Radius and coverage remain unrelated
to render quality. An absent or stale page calls the existing exact
procedural query. Compare the cost of generating an exact 8×8 or 16×16 page
with avoided column evaluation, memory traffic and repeated use by adjacent
rays over several frames. Cache construction never stalls a ray, and
generation is limited by available bandwidth. The earlier complete-page
streaming experiment needed roughly 68 s for a cold 640×360 view, with
subsequent moving views exhausting its page budget. It is strong evidence
against making a complete cache a prerequisite for presentation. A disk
of 6 km radius is about 29 billion native columns, about 108 GiB at
four bytes each, before materials, edits or roofs. Sparse reuse matters.
[Earlier native column experiments](#open-6-km-horizon)

Another bounded candidate is to take advantage of the dry solver's
fixed 4×4 traversal. It already has access to coarser atlas roofs.
Use a wider node only when remaining interval length and the ray's
relative slope predict enough 4×4 work to amortize the extra lookup.
Keep the quadratic carrier bound and prove the same quantized voxel
height including cover. Prior parent-roof trials in the four-hour
scratch work make an unconditional extra hierarchy test a low-priority
repeat. Pair any directional or span-gated test against the active
4×4 kernel. Report scan work, certified skips and leaf work separately.

An experimental ray continuation queue already exists. Bulk sorting and
generic packet traversal move work into memory traffic. Treat
compaction as downstream of evidence for divergence. Capture histograms
of native leaf count, dry/repair demand, lanes active per wave, actual
patch reuse and candidate failures. Sample these in a diagnostic
executable and time the uninstrumented variant separately. A good bulk
test groups only the expensive residual rays by current patch. It preserves
the forward traversal state, screen index, ray parameters and exact
first-hit ordering. Comparisons should include the existing continuation
path, not just an older monolithic solver. Nilles and Müller use 2D DDA
for horizontal intervals and 1D intersections with ordered vertical
layers. This applies directly to native column spans or 3D exceptions
in Frontier. Their two backtracking policies reversed performance order
between GPU generations. The paper's fast 4096² result is a finite
precomputed grid in a low presentation preset, not a prediction for an
editable 6 km procedural landscape. [Nilles and Müller, sections 4–5](https://diglib.eg.org/server/api/core/bitstreams/37905fb9-2e91-45a2-9238-152be9d9fecc/content), [Aila and Laine on GPU traversal](https://research.nvidia.com/publication/2009-08_understanding-efficiency-ray-traversal-gpus), [Gribble and Ramani on stream filtering](https://www.rtvtk.org/~cgribble/research/papers/gribble08coherent.pdf)

#### 3. Reduce how often a pixel enters the plant ray caster

The woody/field population uses procedural sites on a 12 m grid. At
6 km the bounding square is roughly a million site lanes before radius
and frustum rejection. Site plans are cached, and the renderer already
has hierarchical terrain occlusion and a sorted, 32×32 per-screen-bin
compute option. It currently selects a whole-frame mode using estimated
overdraw. The simple draw issues projected instance rectangles that trace
the actual module. The compute route lets a pixel loop over the tile's
candidates front to back and shade only its winner. Both paths use the
same native module data. Dense bins, especially close trees and banked
views, can still repeat a large number of exact module traces.

First record the mode selected, plant rectangle invocations, initial and
final bin counts, overflowed tiles, rays entering `flora_trace`, brick steps,
and nearest-hit rejects. The measured plant color span includes work
before successful shading. Quantify how much is overlapping candidate
work. The lowest-risk structural change is a **16-bit sub-bin mask** per
candidate in the 32×32 tile, one bit per existing 8×8 trace workgroup.
Build it from outward-rounded bounds and same-frame opaque terrain.
Use the greatest occupied depth across a fully opaque tile for rejecting
anything behind it. A sky, water, nonopaque faded terrain sample or
missing depth keeps that part of the mask open. Reuse the existing
min-distance sort. Add a coarse-range query or packed compact list for
large trees only if the mask demonstrates enough repeated rejections.
Retain an exact overflow path and verify equal-depth plant ownership.
[Zhang et al., hierarchical occlusion maps](https://www.cs.princeton.edu/courses/archive/spr01/cs598b/papers/zhang97.pdf)

The larger candidate separates world-space plan generation from
screen-space emission. Store compact occupied-site lists and conservative
bounds per world-aligned group of sites. Cull those groups first, then
project their actual instances. Reuse a group's derived list across
banking and revisits while source lineage, grade, generation rules and
applicable edits are unchanged. Preserve both camera and shadow demand.
Key cache invalidation to dependencies across site boundaries, including
the support cells of logs and boulders. For dense overlap, run a
front-to-back ray walk over occupied groups or their projected bins and
switch to the same exact template DDA at leaves. Measure total
work across the placement and visibility passes on short, ground-level
and 6 km routes. A static clustered forest scene alone cannot measure
cache churn. Terrain-guided hierarchical plant instancing is established.
Recent AMD foliage research also shows the value of sharing local
geometry, but its hardware triangle benchmarks and LOD decisions do
not transfer. [Dietrich et al., terrain-guided instancing](https://publikationen.sulb.uni-saarland.de/bitstream/20.500.11880/25910/1/MLI_RT2006.pdf), [AMD HPG 2026 foliage work](https://gpuopen.com/learn/ray-tracing-massive-amounts-animated-geometry/)

Keep the proven reusable brick masks. The previous unsafe skip produced
10,002 incorrect face normals on the fixed GPU corpus. Any new hierarchy,
including a hardware procedural-AABB broad phase, must preserve the exact
hit and face inside the leaf. The repo's standalone `experiments/voxel-rt`
already supplies a small-box visibility comparison, uses a different
wgpu version and excludes AS maintenance from its GPU stage times. Use it
as a probe if available, then add multiple plant regions, edits and
build/refit/RSS costs before drawing conclusions about whole-game use.
[Existing fixture and limitations](../../experiments/voxel-rt/README.md), [Vulkan ray queries](https://docs.vulkan.org/refpages/latest/refpages/source/VK_KHR_ray_query.html)

**Meaningful plant target:** save 4–6 ms across placement and visibility in
the banked 1080p run, with no near-walk frame-pacing regression. This is a
benchmark gate rather than an estimate of achievable savings.

#### 4. Measure hardware utilization before committing to a GPU rewrite

The raw timing archive cannot distinguish VGPR-limited occupancy, execution
mask losses, memory latency and true shared DRAM saturation. Use RADV's
RGP/SQTT capture if the actual adapter and installed driver support it.
Record native dry and repair kernels, plant placement and plant color
separately. Compare dynamic active lanes, spills, wave size and dispatch
tails to the Radeon ISA. Timestamp the uninstrumented replay and record
APU clocks, temperature and power, since CPU workers and renderer share
resources. Cross-check one reduced-write/read workload and one
equal-memory workload with fewer live values. A workgroup size and the
hardware's compiled wave size are different. Favor experiments that
distinguish a cause, such as testing LDS handoff versus a uniform fetch
with identical output. [AMD RDNA performance guide](https://gpuopen.com/learn/rdna-performance-guide/), [AMD occupancy guide](https://gpuopen.com/learn/occupancy-explained/), [Mesa trace controls](https://docs.mesa3d.org/envvars.html)

Smaller scoped experiments follow this measurement. For exact 4× MSAA,
the current path intersects and shades per sample in the fragment shader.
A compute variant can share certified empty intervals, write one result per
unchanged sample and shade at the original sample position. Check the
backend's actual sample locations and interpolation arithmetic, sample
depth and the final resolve. Treat this as an optional mode effort. A full Voxel Space scanline rewrite has a lower priority. A prior 185 m
level-camera test reduced visibility median from 5.34 to 4.73 ms with
equal hit coverage and a small depth difference. Under bank the shared
vertical ray planes project to oblique lines and generally do not contain
rows of the regular pixel lattice. Share conservative intervals across an
enclosed fan of rays, then resolve each original sample. For ordinary
movement, previous-frame visibility can provide an upper bound
only after a current ray independently intersects a still-occupied voxel.
The interval before it must still be certified. This can help with repeated
work but can be ineffective when most rays already terminate near that
hit. For air outside the active weather footprint, profile exact screen
tile rejection against the current atmosphere data separately. Avoid
counting GPU capture and debug timestamps as release performance.
[Vulkan rasterization sample contract](https://docs.vulkan.org/spec/latest/chapters/primsrast.html#primsrast-multisampling)

#### Decisions and validation

1. Target NAADF rebuilds first for cockpit and storm-driving frame pacing.
   Scope per-stage CPU timers before touching the scheduling policy.
2. Run one terrain directional-roof qualification census on actual
   mountain rays. Only then benchmark its small GPU atlas variant.
3. Add counters to the existing banked and woodland replays for the
   foliage overdraw breakdown. Start with sub-bin overlap masks, then
   evaluate world-space grouping if placement remains a significant cost.
4. Keep each renderer candidate independently selectable. Use the frozen
   outer-frame baseline, matching viewport and sample positions, identical
   seeds, a short CPU oracle for exact position/face/material and GPU
   packed-hit, D32 and linear HDR comparisons. Include the existing
   independent Legacy fixture and the near-water, cave, sparse-edit, foliage
   overlap, resize, banking and recenter gates. Report cold readiness and
   frame p50/p95/p99 separately, including clear sky and genuine weather.
   Use two repeats per build in both orders for promising candidates.

This review did no additional GPU timing. Its new measured evidence is
the offline bound census and the reanalysis of existing frame and log
records. Proposed GPU time or FPS improvements remain hypotheses.

### Follow-up renderer experiments

The follow-up used the Radeon 760M through Vulkan RADV 25.2.8 at the same
6.25 cm spacing, 6 km flight horizon and single-sample resolution. The
release A/B driver alternated two runs per variant. Frame p95 comes from
actual game-loop intervals after warmup, with clocks logged separately.

| Case | Baseline FPS | Candidate FPS | Frame p95 |
| --- | ---: | ---: | ---: |
| 720p cockpit, remove nearby NAADF | 76.3 | 80.9 | 38.4 → 17.8 ms |
| 720p convective chase, remove nearby NAADF | 75.5 | 77.4 | 40.1 → 14.6 ms |
| 1080p chase, remove nearby NAADF | 19.5 | 19.8 | 60.2 → 58.2 ms |
| 720p cockpit, retain NAADF and reuse the pipeline | 89.9 | 90.8 | 24.8 → 14.4 ms |
| 720p convective chase, retain NAADF and reuse the pipeline | 83.3 | 85.0 | 30.6 → 13.2 ms |
| 1080p grazing ridgeline, directional strip bounds | 32.5 | 29.3 | 33.0 → 36.5 ms |
| 1080p dense bank, plant masks in forced tiled mode | 17.3 | 17.7 | 61.8 → 60.8 ms |

Each pair has its own baseline. The NAADF removal trials ran 169
post-warmup intervals per run. Pipeline trials used 145. The short
grazing trials used 89 and the dense bank used 107.

- **Unified terrain shading in native-detail mode.** A fixed woodland
  comparison reproduces bright green foreground turf with NAADF and
  the canonical shaded brown litter with the exact terrain renderer.
  The nearby volume uses its own grass palette and light shader.
  The ordinary native-detail path now defaults to one material shader
  from the player through the horizon. Explicit volume requests,
  standard rolling modes and the live water and hand-edit tools retain
  their volume path. Their pipeline cache is independent of volume
  contents. The on/off crash comparison reached exactly the same impact
  position and recorded 154 fragments in each replay. Cumulative terrain
  removals were 6,408 and 6,420 after secondary impacts. The replay
  regulates aircraft time by frame and advances debris using measured
  frame intervals.
- **NAADF pipeline reuse.** Share the immutable render pipeline on one
  device across volumes with the same scene attachment, sample count,
  water layout and shader configuration. This reduced primary pipeline
  creations from 29–32 to one per measured flight. Four paired captures
  matched all 2,079,604 composited depth values with one changed color
  pixel. Instrumentation is available through
  `FRONTIER_NAADF_PIPELINE_TIMING=1`, and
  `FRONTIER_NAADF_REUSE_PIPELINES=0` gives the baseline.
- **Directional strips.** A narrower roof can reject an interval contained
  in one native row or column. This prototype was 6.5–9.8% slower on three
  1080p routes and changed 21 packed records in 5,718,911 sampled pixels
  across 11 cameras. It produced zero unresolved records. The prototype
  is retained as a separate patch with the measurements. The active
  renderer uses the previous 4×4 tests.
- **Vegetation masks.** A 16-bit mask removes subtiles outside the
  outward-rounded projected plant rectangle or behind current opaque
  terrain. It retains the same templates, depth ordering and overflow
  route. Six forced tiled captures matched all 3,119,406 composited
  depth values. There were 26 color changes versus 31 in the original's
  self-repeat. Gains were small and varied with the draw mode. The
  experiment remains opt-in with `FRONTIER_FLORA_BIN_MASKS=1` and uses
  an extra 2 MiB for the mask table.
- **Hardware profile.** RADV compiled the broad scan at 64 VGPRs, native
  patch tests at 112 and native repair at 128. The ordinary plant trace
  and plant fragment kernels use 64. The named kernels reported zero
  spills and zero scratch. This is register allocation evidence from
  the actual adapter's compiler. The RGP thread trace failed on driver
  counter initialization in the initial attempt. Dynamic occupancy,
  idle lanes and cache stalls remain unmeasured.
  [Mesa driver profiling controls](https://docs.mesa3d.org/envvars.html),
  [AMD occupancy guide](https://gpuopen.com/learn/occupancy-explained/).

The final executable matched all 4,159,208 composited depth values across
five default-mode and three explicit-NAADF comparisons. The woodland
default and the pre-change exact-only renderer were pixel-identical.
Across all five default-mode views, ten color pixels differed versus
twelve in the old renderer's self-repeat. The three explicit-NAADF
comparisons matched in linear RGB and depth.
All eleven renderer launch-option regression tests passed in the final
release build, including the explicit opt-in and live water checks.

## Overhang cost and long flights

An edited patch can publish a shared empty interval for a group of columns.
The GPU checks that the entire ray segment lies in that interval before
skipping it. The same native grid, surface normals, and materials are
used at the first occupied cell. On the unchanged seed-1601932663
overhang fixture at 1920×1080, two baseline runs reported 211.16 and
215.01 ms GPU p95. Two runs with the early interval optimization reached
110.93 and 107.60 ms. Each run used 94 post-warmup frame intervals. All
four linear RGB readbacks had the same SHA-256. The interval bounds do
not remove overhangs or merge their visible faces.

The updated pipeline was also measured with regional weather during
1800-frame flights near coasts, mountains, forests and the delta. Heavy
low flight is still much slower than a high mountain transit at the
same 6 km horizon. Stage timing showed that projecting all candidate
sites was below half a millisecond at 720p in the delta control. Most
plant work was binning and computing voxel first hits. Pooling the lists
preserves every candidate at the measured densities and saves more time
than pruning and regenerating world sites. See [the measured plant
renderer comparisons](MODULE_FLORA.md#dense-canopy-visibility).

## Structural support after terrain and player edits

An edit checks the solids that touched its six faces. The world represents
each vertical run of solid cells as one node and joins neighboring columns
where their occupied heights overlap. A component stays in place while
it has a connected path into the mineral bed or a rooted wood or stone
bearing. This preserves cantilevers, arches and bridges supported from
the side. Diagonal contact alone leaves pieces separate. Water contributes
no bearing. Leaves and flowers can cling to solid faces, then fall when
their attachment disappears. The search follows occupied runs across
render and edit boundaries without a fixed radius.

Mining, block placement and aircraft or fragment excavations submit their
changed cells to a background worker on the native play route. It prepares
each released body from its exact cells and original materials. A single
publication replaces standing geometry with moving geometry. Concurrent
terrain changes cause a retry against current support. Water-only changes
survive publication, including water hidden behind a placed solid.
The live-water modes also synchronize the released space with their own
fluid state. Their checkpoints store standing edits, plant masks and the
geometry and motion of released bodies. Each stored terrain edit occupies
25 bytes. The four readers validate the supplied record bytes before
replay, including checkpoints with more than a million edits.

The seeded arch 31.86 km from origin gives a full-scale excavation test.
Exactly 1,230 substrate cells share a face with its 912,464 exposed stone
voxels. Excavating 1,229 cells leaves both the span and its last bearing in
place. Removing cell `(-95986, 10818, 500712)` then releases the entire
arch as one body. With module flora enabled, the two support checks took
23 ms and 1.14 s respectively. Peak process memory was 148 MB. These CPU
measurements cover the world support search and voxel ownership transfer.
Rigid-body preparation, GPU upload and rendering add separate costs. Run
the ignored world test
`natural_arch_releases_every_exposed_voxel_at_its_last_terrain_contact`
to repeat the geometry check. A separate submerged bridge test removed
each wood bearing in succession and transferred its 96 stone voxels only
after the last bearing was gone.

This is a connectivity model. One surviving physical face can carry a
large load regardless of span, weight or material strength. Generic
terrain transfers retain one air override per vacated
voxel, so very large excavations require memory proportional to their
volume. Procedural trees instead retain a per-instance mask. Released
geometry persists through window shifts and through the available live-water
checkpoints. Ordinary native play currently keeps its state for the running
session.

The terrain map keeps globally ordered, copy-on-write leaves of up to 512
edits. A reader can retain the previous world as the player digs. Updating
a shared world copies the leaf directory and the changed leaves. Native
material lookup uses a short index within each leaf. Bulk excavations merge
sorted edits into each affected range, and live-water saves retain the
existing coordinate order. If the disposable spatial edit index fills,
terrain queries still limit their scan to the requested span of ordered
addresses.

On a naturally exposed stone surface at 1,162 m in seed 19, 768 successive
three-by-three cuts reached no finite rock component. With 1,048,593 older
edits elsewhere in a retained snapshot, the previous map took 25.34 ms p95
on the frame thread for a new cut. The leaf-based map took 0.06 ms p95 in
the same test. A second archive scattered the same number of edits across
enough buckets to exhaust the auxiliary spatial index. Across 32 new
mountain cuts the old worker recorded 969 ms of aggregate support work.
Restricting the fallback scan to ordered address ranges reduced that to
29 ms. The mountain remained grounded in both runs.

The ignored renderer test `repeated_swings_on_uncut_mountain_measure_frame_and_support_work`
runs 96 reinforced-pick swings at that same mountain through the playable
input and simulation. With its static flora library loaded as in a running
viewer, 244 excavated stone cells yielded 241 loose pieces. At most 78
pieces were awake at once. The mountain released no structural bodies.
Across 4,608 simulation steps the median, p95 and maximum were 0.13,
1.04 and 5.41 ms. The 126 steps that removed cells measured 2.27, 4.11
and 5.41 ms. The support worker spent 714 ms across the replay. These
times cover CPU simulation. Rendering and presentation take separate time.

When Eroded is launched explicitly with native terrain and its older
seed-grown vegetation renderer, each rowan, grass plant and edelweiss also
tracks its own standing cells. Near meshes, distant tree meshes, their
shadows, the exact-vegetation brick trial, and the NAADF vegetation volume
all consult the same mask. Cached placement records keep their original
seed, rotation and pigments. A checkpoint containing masked seed-grown
plants uses the FVFELL03 record. Module-only saves keep FVFELL02, and the
loader also accepts FVFELL01.

The seed-19 rowan at native x/z (-95125, -124014) has 253 wood cells in
the tested trunk cross-section. After 252 cuts it still supports a player
stone on its highest branch. Removing the last cell transfers 100,472
original voxels, including 74,941 leaves, and releases the stone. The
standing stump survives refilling the cut and reloading. The mask occupies
54 bytes. Replacing the single substrate cell under nearby edelweiss with
water also releases all 117 cells of the flower. An independent fresh-world
survey in seeds 7, 19 and 83 examined 167 seeded trees, 176 grass plants
and 170 edelweiss. Every load-bearing component contacted mineral terrain.

Older seeded-flora checkpoints can contain an excavated trunk with its crown
still standing. On restore, the loader visits only placement pages touched
by saved terrain edits. It retains the edited addresses that intersect a
real seeded plant voxel or a removed load-bearing contact immediately below
one. The water simulation resumes those checks one placement page and up to
256 event seeds per update. Each connected component still gets a complete
footing check. Saving before the first update records the pending addresses,
so a second restore resumes the same work. A reviewed archive with terrain
edits and no plant masks uses a 20-byte FVFELL03 marker. In a seed-19
archive containing 1,048,593 unrelated excavation cells and 253 old trunk
cuts, restore and candidate discovery took 161 ms and queued only the
253 trunk cells.

The sparse historical survey uses 1,000 native surface removals spread over
48 by 24 km. Full original models and clipped native growth returned the
same 28 addresses. One-time discovery fell from 9.34–15.93 s to
0.97–2.16 s across separate release-mode runs. The checked-in test took
3.67 s with the renderer build and captures running. A thousand scattered edits
far below the certified elevation range took 0.38 ms. Classic rowans use
their complete source model when an edit could intersect their bounds. The
ignored world test `historical_scattered_surface_edits_match_complete_original_plants`
preserves the complete-model answer. On a Radeon 760M the historical
rowan's detached crown changed 435 of 713 tested pixels, with all 1,426
standing and felled pixel rays agreeing with independent native DDA.
