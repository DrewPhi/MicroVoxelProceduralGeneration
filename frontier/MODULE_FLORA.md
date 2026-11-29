# Shared native vegetation at a 6 km horizon

Shared native vegetation is the default for Eroded terrain with 6.25 cm
voxels. Use `--module-flora` to select it explicitly when benchmarking.
Terrain, grass, and woody vegetation use the same radial view distance.

Each 12 m world-space site has a deterministic chance of growing a woody
plant. Grove density and the canonical root's moisture, temperature, ground
material and terrain height determine what can grow there. Mature stands can
include broad-crowned deciduous trees, conifers, riparian alder, and wind-pruned
trees at the cold fringe. Woody strokes and foliage clusters generate the
shared voxel archetypes. Each site keeps its archetype at every distance.

The GPU makes root and visibility decisions from the existing terrain
controls. A projected rectangle schedules rays for a plant. Each ray checks
a shared atlas of native 4³-cell bricks, skipping empty 16³-cell blocks and
bricks. Occupied envelopes for 32-cell vertical bands reject empty space below
wide crowns. Solid terrain hits shorten the rays where applicable. The GPU
retains the shared atlas and recomputes a compact list of visible sites as
the camera moves.

Dense overlaps use depth-sorted screen tiles. If a tile overflows, the
bounded subset supplies a first-hit candidate. The remaining rectangles
can use that hit to reject occluded voxels early, while the complete
fallback resolves closer hits and preserves instance-order depth ties.

Grass blades and occasional flowers are deterministic native columns in
the five-cell ground band. The terrain relief atlas includes exact cover
heights at leaves and conservative combined relief-and-cover extrema at
coarser nodes. Those nodes skip empty intervals. Use `--native-shading-filter on`
to filter grass color and normals by projected size. Intersections and edits
use native cells. Shorter 4×4 screen beams, interval leaps, and 16×2 compute
groups are scheduling and empty-space skipping choices.

Picking and wood collision use the same world-cell source. Edited columns
carry their revised soil and ground cover. Sparse world-cell overrides
hide the edited voxel in a single plant instance without modifying the
shared archetype. A GPU test compares 3,185 first-hit rays in each of two
edit states against the independent CPU world DDA. Its fixture includes
grass and woody hits.

This experiment uses one sample per pixel for the performance measurements.
Existing multisampling and postprocessing can be used separately. Dedicated
foliage shadows, temporal foliage filtering, and cross-session edit
persistence remain outside this launch mode. [Finite renderer and source
research](EXACT_VEGETATION.md)

## Eroded climate update on Radeon 760M

The Ryzen 5 7640U and Radeon 760M ran the old and revised Eroded generators
in A/B/B/A order using release builds, the native renderer, a 6 km horizon,
one sample per pixel, and the procedural sky. Runs used the same cameras
and seeds, with two runs per build and 229 post-warmup frame intervals per
run. Values below are the median of the two run percentiles, in milliseconds.

| Route | Resolution | GPU p50 old → new | GPU p95 old → new | GPU p99 old → new | Presented p95 old → new |
| --- | --- | ---: | ---: | ---: | ---: |
| Foothill flight at 80 m/s, seed 271339879 | 1280×720 | 27.46 → 29.16 | 29.42 → 31.38 | 29.73 → 32.21 | 31.79 → 33.76 |
| Woodland walk with stops, seed 1601932663 | 1280×720 | 9.02 → 12.27 | 17.60 → 22.76 | 17.83 → 23.23 | 19.64 → 24.79 |
| Foothill flight at 80 m/s, seed 271339879 | 1920×1080 | 59.31 → 62.04 | 62.32 → 65.18 | 64.06 → 66.66 | 65.29 → 68.28 |
| Woodland walk with stops, seed 1601932663 | 1920×1080 | 19.64 → 20.38 | 35.71 → 40.69 | 36.25 → 43.19 | 37.61 → 43.73 |

Wider crowns raise the cost of the dense 720p woodland view. Its vegetation
GPU p95 rose from 6.33 to 9.90 ms. Foothill flight remains dominated by
ground traversal. Peak process RSS across the two routes increased by
roughly 57–87 MiB, including the revised generation and stream working set.

## Original Radeon 760M results

Ryzen 5 7640U, Radeon 760M Vulkan with Mesa RADV 25.2.8. All runs used
release builds, a 6 km radial horizon, native output resolution, and one
visibility sample per pixel. The test series used fixed seeds and camera
poses. Weather simulation, NAADF, and shadow rendering were disabled.
The atmospheric run additionally enabled the atmosphere and the engine's
edge filter.

| 6 km scene | Resolution | GPU full-render p95 | Presented frame p95 |
| --- | --- | ---: | ---: |
| Riverside bank, 80 m/s | 1280×720 | 15.08 ms | 17.54 ms |
| Aerial transit, 2.15 km along the route | 1280×720 | 19.05 ms | 21.71 ms |
| Steep wooded valley | 1280×720 | 29.84 ms | 32.60 ms |
| Steep valley with atmosphere and edge filtering | 1280×720 | 30.02 ms | 32.70 ms |
| Steep wooded valley | 1920×1080 | 67.10 ms | 69.27 ms |

The 720p runs collected 74–124 presented intervals after warmup. The steep
valley reached 35.39 ms p95 while a test build competed for the CPU.
During the quiet transit, the terrain window published twice, including
startup, and the worst frame interval was 51.35 ms. The plant pass itself
took 1.5–3.2 ms GPU p95 at 720p. Terrain and ground-cover traversal remain
the main cost in steep views.

The woody atlas uses 1.02 MiB, with 18.32 MiB total for woody placement,
visibility buffers, and unedited storage. Adding exact grass bounds and
coverage increases the terrain relief texture by 10.67 MiB. The final GPU
edit test matched coverage and distance to within 0.02 mm in its fixture
and observed 985 changed pixels after cuts. A separate 4× MSAA smoke
capture reached the same horizon.

## Launch

Run from `frontier/`.

```sh
cargo build --release --locked --bin frontier

./target/release/frontier --preset eroded --seed random --module-flora \
  --capture-far 6000 --width 1280 --height 720 --msaa 1 --naadf off
```

## DA62 runway launch

Seed 7 places a 520 m dirt runway at world coordinates (3856, 3072) m.
This command starts in the DA62 pilot seat with regional weather and the
6 km native terrain and vegetation path.

```sh
./run.sh --preset eroded --seed 7 --module-flora --aircraft da62 \
  --flight-parked --flight-view pilot --weather regional \
  --capture-far 6000 --width 1280 --height 720 --msaa 1 --naadf off
```

Use `--flight-walkup` in place of `--flight-parked` to start beside the
aircraft. Open a door with **O** and board with **V**. The flight controls
include **Shift/Ctrl** for both power levers, **Q/E** for ground steering,
**Z/X** for flaps, **S/W** for pitch, **G** for gear and **C** for camera.
`--seed random` selects a fresh world and searches for a dry runway site.

## Reproduce the valley benchmark

```sh
./target/release/frontier --preset eroded --module-flora \
  --seed 4788417784819070747 \
  --eye -6388.69,1429.56,519.53 --target -6886,376.25,2859 \
  --capture-far 6000 --width 1280 --height 720 --msaa 1 \
  --naadf off --weather off --terrain-shadows off --atmosphere off \
  --render-scale 1 --benchmark-input-lock --uncapped --warmup 25 \
  --frames 140 --route static --report /tmp/module-flora-valley.json

cargo test --release --locked -p frontier-world --lib shared_models_and_grass
cargo test --release --locked -p frontier-renderer --lib \
  modular_flora_depth_and_cut_cells_match_world_raycast -- --ignored
```
