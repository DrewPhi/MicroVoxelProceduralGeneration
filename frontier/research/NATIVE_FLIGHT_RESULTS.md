# Native Earth flight study

This is a development snapshot on 6.8-changes. Use the game for a
flat-world flight. The curved study is an offline first-hit oracle.
The two use the same procedural rock source. No mesh, voxel merging or
distance-dependent representation is involved.

## What determines the cost

A flight page covers 12.288 km per side with a halo. The GPU can
discard a page if no pixel could enter it ahead of an existing hit.
That buys almost nothing when looking over the peaks. A tighter source
query inside a surviving page is the higher priority.

Selected 960 × 540 captures on an integrated Radeon 760M are below.
Each pair used one cold load per mode. These times include building
terrain and are unsuitable as steady-state frame timings. The GPU
hit buffer and the final PNG matched byte for byte in each pair.

| View | Requested | Pages skipped | No probe | Probe |
|---|---:|---:|---:|---:|
| 810 m approach | 96 km | 35 / 68 | 20.22 s | 9.37 s |
| 3,200 m ridge | 128 km | 0 / 109 | 31.83 s | 32.69 s |
| 7,800 m summit | 64 km | 0 / 20 | 6.03 s | 6.32 s |

The first two views use seed 1704218804, eye XZ (−25836, −2873),
looking east in chase view. An underground camera at 490 m was
discarded. High-altitude views now bypass the extra readback.
The 24 km level cockpit trial before that restriction took 539.41 s
for the terrain pass at 554 km. It skipped 5 of 1,728 candidates.
The 968 MiB GPU page cache and 511 MiB compressed backing numbers
exclude the rest of the game. The pre-composition hit stream had
313,664 rock, plant or water samples, 2,386 beyond 500 km. The
farthest reconstructed cell centre was 553.98 km away. This is a
flat-world range demonstration. It is too slow to use in play.

## Drainage

The graph has 4,624 initial sites per 128 × 128 output tile. A new
query starts only the sources that can paint the requested region.
It follows incoming flow up to 17 edges, including the upstream tangent
dependency. It retains the original source ordering for accumulation.
An early version accidentally drew reaches to the origin from a missing
downstream endpoint. Retaining breached endpoints fixed the mismatch.

The following cold means in microseconds are from 128 deterministic
windows of each size. The benchmark uses the CPU release optimizer
and a single test thread. Values agree for all six fields of each cut.

| Side in 64 m knots | Full tile | Full graph and clipped brush | Reverse drainage | Mean sites |
|---:|---:|---:|---:|---:|
| 1 | 7038 | 2803 | 595 | 375 |
| 8 | 6989 | 2815 | 617 | 399 |
| 24 | 7032 | 2993 | 832 | 504 |
| 64 | 7031 | 3787 | 1969 | 781 |

The sampler starts a 24 × 24 window for isolated CPU requests and
promotes the fourth cold window in a tile to the bulk implementation.
A direct grid build still uses bulk drainage. A separate support shortcut
uses the signed raw centre to certify deep core neighbours. All 552,960
control values sampled for that shortcut matched the previous results.
The earlier drainage refactor also reproduced 24 full tiles byte for byte.

One workload of 120 cold, disjoint one-point control probes went from
942 ms to 66 ms. For 120 patches of side 8, totals were 898 and 101 ms.
For ten patches of side 32, totals were 164 and 171 ms. For ten patches
of side 96, totals were 863 and 884 ms. These are sampler measurements.
A cold GPU frame still pays for the full pages it loads.

    rustc --edition=2021 -O --test world/src/volume_fbm.rs -o /tmp/flow
    /tmp/flow cold_queries --ignored --nocapture

## Initial CPU model of curved sightlines

The example uses an observer-centred orthographic chart with radial
height. Propagation is linear in XZ. Each step selects the first
boundary of a proven empty box using signed integer polynomial tests.
A predicted horizontal count at a vertical crossing is corrected by
those same predicates. A change from descending to ascending can
occur inside a voxel. The cursor handles this separately.

Only rock and a flat-in-chart opaque sea at the top of native cell
−1 are queried. The synthetic camera points east from XZ
(−50836, −2873) at 24 km, with no cockpit offset. Trees, wave
displacement, transparent water, lighting, edits and aircraft are
absent. The chart preserves local scale while distant placement
depends on the observer. The crossing tests check grouped steps
against unit steps and include both sides of the minimum. The game
still uses the flat kernel for play and aiming.

    cargo test --release -p frontier-world --example curved_earth -- --test-threads=1
    FRONTIER_EARTH=1 cargo run --release -p frontier-world --example curved_earth -- 24 64 > shell.csv
    python3 tools/plot_curved_survey.py shell.csv

The larger offline survey uses 76 rows and 1,280 columns. Diagnostic
images exaggerate angular height. A negative range means the ray
missed. Range is measured to the centre of the reported cell.

## Research leading to the GPU pass

These notes explore how to limit the dependency graph to actual
visible samples. The later GPU pass below implements spherical
sightlines and conservative page culling. It still pays for a whole
page when one uncertain column survives.

* [Visibility algorithms and alternative world functions](ASTRA_NATIVE_VISIBILITY.md)
* [Exact radial events and chart tradeoffs](ASTRA_CURVED_RAYS.md)
* [Sparse Earth derivation](ASTRA_SPARSE_EARTH.md)

## Resident pages and crossings

The flight cache now omits both the fixed bedrock prefix and duplicated
lighting planes where the sky and stone responses are provably saturated.
Slot ranks use the high half of mixed grid words. All distances and hits
are evaluated at the same resolution. Fully solid, empty, crown-only
and mixed tiles have disjoint tags.

A 20-page summit flight at 64 km (960 × 540, 24 m step) previously used
1,500 MiB with two page restores per frame at a 1,536 MiB budget. Local
slot ranks brought this to 1,201 MiB with no restores. The timing fell
from 188.6 to 62.9 ms median over 11 warm translations. The hit stream
and PNG matched. After lighting compaction, vegetation changes and
removal of the fixed prefix, the same route fit in 992 MiB under the
default 1,024 MiB budget. The prefix change by itself preserved the hit
stream and PNG. These are tracked page allocations, excluding transient
uploads, framebuffer, atlas, CPU storage and all other game allocations.

Each page owns three immutable inputs. They are the world seed, page
origin and current procedural recipe. A cache belongs to one world.
The predictor extrapolates position by 6, 12 and 24 frames with a
maximum lead of 1,536 m. It builds one missing page off the render
thread, then stores losslessly compressed data within the existing CPU
budget. The current view must already be resident. A sudden turn can
still require synchronous generation. A wrong guess cannot change the
set of rays or the current camera.

Set FRONTIER_RANGE_NO_PREFETCH=1 to disable prediction. For a matched
translation run with the release launcher use

    FRONTIER_RANGE_STEP_M=64 FRONTIER_RANGE_BENCH=112 tools/survey_sr71.sh summit 24000

Across 111 translations (7,104 m), one page entered the view at frame
31. Worst visibility time fell from 562.6 to 88.9 ms. Median moved
from 49.18 to 49.45 ms. Total time after startup fell from 5.96 to
5.54 seconds. Cold load was 3.5 seconds in both runs. The hit and image
comparison applies to the static capture after the run. The timing
harness does not download every moving frame.

Sharing the ocean crossing among pages was also tried. The matched
summit, cockpit and descent all preserved images and hits. Medians of
63.8, 105.1 and 127.8 ms moved to 63.8, 105.3 and 128.6 ms, so that
experiment was removed.

## Actual curved field results

The 76 × 1,280 horizon survey returned 54,042 hits among 97,280 rays.
1,794 were on the ascending branch, including 1,554 beyond the nominal
sea horizon of 553.52 km. The farthest was 677.3 km. Culling everything
at the sea tangent would therefore delete visible mountains. See the
[alternative world construction](ASTRA_DEFORMED_WORLD.md) for a
separate proposal that would change generated seeds.

### GPU captures on the Radeon 760M

The separate 960 by 540 cockpit survey at a nominal 24 km used
the physical eye in the SR-71, whose origin differs from the camera
request by the cockpit offset. The tangent was 553.534 km from the eye.
The longest hit was 718.485 km away at an elevation of 2,451.25 m.
The current image had 291,993 ground and water hits before cockpit
compositing, including 252 beyond the sea tangent. The earlier capture
used different vegetation. One treetop pixel became sky. There were
no record differences where both pixels were unpigmented terrain.

The next iteration of the cold survey took 524.6 s, down from 853.9 s.
Of 3,276 candidate pages, the rank and limb checks excluded 477.
The new altitude test rejected another 627. Page construction also
changed between runs. The full timing difference cannot be attributed
to the altitude check alone. These numbers cover one cold visibility
pass. The last resident page set occupied 1,014 MiB.

| 2560 by 1080 view | Eye altitude | Furthest voxel | Beyond sea tangent | Pages built | Cold seconds |
| --- | ---: | ---: | ---: | ---: | ---: |
| Skyline | 24 km | 713.665 km | 1,694 | 2,204 | 554.5 |
| Inlet | 8.2 km | 448.076 km | 3,665 | 771 | 215.6 |
| Coastal basin | 4.1 km | 353.404 km | 4,666 | 505 | 123.0 |

The coastal basin uses the final vegetation revision and the rainforest
seed, facing across the water towards drier ground. Its sea tangent was
228.602 km away. The farthest hit was 2,825.2 m above sea level. Every
one of the 2,200,341 surface hits in that shot was farther than 6 km.

The seed, lens, camera and weather are in tools/survey_sr71.sh. The
panoramas use the same native occupancy and include substrate, shoots
and tree geometry. The field of view and projection differ from the
cockpit, so individual hit distances cannot be compared pixel by pixel.

## December 24 flight pass

The SR-71 level view at 960 × 540 reached the same mountain at 718.485 km.
The latest cockpit pass produced 291,993 hits before aircraft compositing,
25,594 wet. 251 passed the 553.534 km sea tangent and three exceeded
700 km. Comparing the six integer words per pixel with the preceding
vegetation revision, every changed record had vegetation in one or both
images. The cold pass built 2,172 of 3,276 candidates in 502.25 s, including
627 rejections by the raw air certificate. The resident page buffers at
completion occupied 1,023 MiB. The time excludes startup and postprocessing.

An immutable page now assigns mixed slots directly from the sorted tile
list. The outermost nine rings only supply 64 m density to lighting. They
never need 16 m expansion. March is clipped to the 11..213 apron, and
the underwater curved continuation can travel at most five additional
tiles from the 16..208 core. Two tiles remain for neighbours and shadows.
For the 64 km curved cockpit and summit views, comparing full expansion
against the trimmed version also exercised the alternative wave and
crown traversal. Both final PNGs and both sets of six-word hit records
matched exactly. Total resident page storage fell from 1,590 to 1,433
MiB in the cockpit and from 868 to 780 MiB at the summit.

The projected canopy survey counts vertical columns with at least one
tree voxel. For the 1,024 m square forest, glen, islands and prairie
plots, the latest recruitment and lateral growth pass changed cover
from 28.18, 32.44, 34.44 and 2.50 percent to 32.07, 39.60, 37.74 and
2.50 percent respectively. Stronger canopy closure also increased the
8 m grid harmonic slightly. In the forest it now measures 8.81 and
8.19 percentage points, versus 19.68 and 19.65 on the earlier fixed
grid. In nine 960 × 540 comparison views the CPU audit matched 1,946,161
shoot samples (408,569 petals) and 1,077,129 atlas samples. These
are pixel observations from selected views, not a global census.

### Latest woodland and meadow passes

Four additional conifers can bend into asymmetric whorls or split
the leader into two competing crowns. With the same cameras and
plot footprints, glen cover rose from 39.60 to 40.62 percent,
meadow cover from 5.27 to 5.30 percent and prairie cover held at
2.50 percent. The wetland and clearings use clumping, light and rain
to determine recruitment. The same cell recipe runs on the CPU
and GPU. The last flowering pass increased the aerial meadow's petal
count from 30,423 to 59,496. Across all nine plots the final numbers
were 1,950,621 shoot samples with 750,731 petals, 1,075,463 atlas
samples and zero mismatches. The matched vegetation reel pairs
1,080 camera records, including the actual eye, direction, FOV,
range and seed. Both streams used 1,280 × 720 native pixels.

### Moving visibility

These timings used the SR-71 cameras on the integrated Radeon 760M,
960 × 540 native samples with 24 m steps. Each row excludes the cold
frame from the median over 17 subsequent frames. The game has other
costs including physics, aircraft and postprocessing. These numbers
include the final conifer and flower density changes. The cache budget was 2,048 MiB.

| Camera | Range | Cold seconds | Median ms | Resident pages MiB |
| --- | ---: | ---: | ---: | ---: |
| Summit | 24 km | 2.66 | 56.52 | 480 |
| Summit | 64 km | 4.45 | 77.11 | 806 |
| Cockpit | 64 km | 8.69 | 116.10 | 1,525 |

The slowest warm samples were 72.50, 100.52 and 193.68 ms. The previous
pass, using the same trees and fewer petals, measured medians of 56.43,
76.62 and 115.65 ms. The small differences are within the variation in
these short runs. The comparison isolates the final flower adjustment.
Earlier, the introduction of dense ground cover itself carried a much
larger cost.

All three use flat flight. The 64 km cockpit exceeds the default
1,024 MiB budget. Increasing the range without sufficient memory can
force reconstruction or decompression each frame. When the whole view
fits, consecutive resident passes share a submission. A probe for a
missing page flushes previous rank updates before testing visibility.
The curved path remembers successful source altitude bounds for a
given seed, but each frame recomputes its own visibility.

## Returning to distant peaks

Each range finder now emits a game launch command for the highlighted
voxel. The companion .visit.txt file records the launch for the
farthest surface hit. From a new camera 225 m back along the horizontal
bearing and 280 m higher, a 1600 × 900 game capture sampled a surface
within 0.319 m of the original cockpit target, 0.375 m for Skyline,
0.337 m for Inlet and 0.405 m for the coastal basin. These are minimum
3D distances over the new first-hit buffer. The centre of a new ray
need not pass through the original voxel. The viewer translates
coordinates between the spherical survey and the flat game using the
horizontal chart and radial altitude. It does not reproduce the global
line of sight inside the flat game.

The continuous flower ascent starts at (38372, 136.9, −37758) m in
seed 405369648 and ends at an elevation of 1586.9 m. All 810 frames
use a 54 degree vertical lens and the same 6 km view distance. The
playback rate is 30 frames per second. Frames were encoded offline.
