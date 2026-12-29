> **Historical record.** For 6.8 development follow the [current guides](../../DOCUMENTATION.md). Commands and priorities below belong to this snapshot.

# Moving through 3D fBM terrain

This is the standalone terrain experiment. The game continues to use its existing world. All paths here use 6.25 cm voxels out to 6 km. There are no meshes, distance-dependent octave cutoffs, filtered geometry or history blends.

![Seed 325 with rotated ridges and alpine materials](../../reference/fbm3d/oblique-spire.png)

```sh
cargo build --locked --release -p frontier-renderer --bin volume_fbm
target/release/volume_fbm --play --size 1280x720 --cache --beam 8 --temporal --split 56 --alpine --oblique --seed 325 --eye -780,390,-840 --aim 0,140,100
```

![Seed 1234 with the same settings](../../reference/fbm3d/oblique-basin.png)

Use `--seed 1234 --eye -780,350,-840 --aim 0,135,100` for the basin. Compare the original [spire](../../reference/fbm3d/spire.png) and [basin](../../reference/fbm3d/basin.png) at the same camera positions.

* `--oblique` changes the world. It rotates and offsets the 128, 256 and 512 m noise lattices independently and rounds the fold at ridge crests. The 64 m knot spacing, linear tetrahedral reconstruction and seven finer octaves remain. The CPU audit and streaming worker use the selected recipe. A spawn can now land inside rock. Some angular silhouettes and detached pieces remain possible.
* `--alpine` changes only appearance. Slope, exposure and local noise vary snow accumulation. Material lighting relies less on discontinuous knot gradients. A highlight shoulder keeps detail in sunlit snow. Distant haze and directional cloud noise give the sky more depth. The lighting is approximate.

## Performance

Run `tools/bench_fbm_motion.sh` from the frontier directory. On the Radeon 760M with Vulkan RADV, 1280 × 720, seed 19, 40 measured moving frames, the high view gave these wall times in milliseconds. Each row starts from the cached 8 × 8 beam configuration. The timing excludes startup and capture readback. The first dispatch with cache expansion took about 97 ms. This test measures standalone rendering without game simulation or screen presentation.

| Variant | Median | p95 |
| --- | ---: | ---: |
| Original cached path | 31.49 | 32.45 |
| Packed knots | 33.22 | 34.77 |
| Adaptive beams | 31.83 | 33.25 |
| Temporal reuse | 31.50 | 32.21 |
| Prediction | 35.21 | 36.31 |
| All four | 36.90 | 38.17 |
| Resume long rays after 56 iterations | 28.59 | 29.85 |
| Same split with alpine materials | 29.27 | 30.45 |
| Original cached path again | 31.79 | 32.42 |
| 2D heightfield reference | 16.48 | 17.51 |

Two follow-up runs added temporal reuse to the split. The original landscape took 27.94 ms median and 28.98 ms p95. With both alpine materials and rotated terrain those times were 28.03 and 28.78 ms.

The high view starts at the same position and orientation with 1/3 m of travel per frame. The 3D camera descends along its look direction. The 2D camera travels horizontally. The two fields give different visibility workloads.

On a second, horizontal track at 720 m elevation the measured frames follow the same nominal path, allowing for the 3D eye snapping down to the voxel grid. Terrain still differs between renderers.

| Level track | Median | p95 |
| --- | ---: | ---: |
| 2D heightfield | 16.63 | 17.77 |
| Original 3D cached path | 19.79 | 21.99 |
| Same field with split and temporal reuse | 18.05 | 20.41 |
| Split and temporal reuse with both visual options | 17.43 | 20.28 |

The new landscape was within 5% of 2D median time on this route. Only the two rows on the original 3D field isolate acceleration. The high view remains much more expensive. Forty frames on one integrated GPU are a local comparison, and other routes or devices may favor different settings.

## What helped

* `--split 56` queues the still-active rays at iteration 56, then resumes them in contiguous groups. This reduces idle lanes when a few expensive rays outlast their neighbors. Each job preserves the integer cursor, pixel, face and time. The queue reserves 32 bytes per pixel plus a header. The threshold is tunable and workload dependent.
* `--temporal` pads an empty beam by 16 cells. It keeps the proof only when eye displacement plus outward direction spread times the proven length fits that padding, with bounds rounded outward. An identical camera in this immutable viewer can reuse hit cells, faces and depths and still shade every pixel. This uses another 16 bytes per pixel. An editable world would need invalidation on terrain changes. For the stationary high view, the warm median with the split and temporal options was 2.89 ms versus 31.70 ms without them. This number only applies to unchanged poses.
* `--packed` stores two signed controls per word. The absolute bound is 4 × (3488 + 24 × 192) + 96 = 32480, within i16. The high-view brick buffer fell from 81,452,708 to 46,255,308 bytes. This excludes the grid, queue and history. Unpacking cost a little time.
* `--adaptive` subdivides sufficiently spread, unfinished beams once. The extra dispatch and proof work largely canceled the savings.
* `--predict` tries a forward sample and requires a reverse slope bound covering the entire gap. When that fails it retries at the original cell. The extra arithmetic and divergent retries made this slower. Separately dispatching shading also gave no reliable improvement and was dropped.

## Correctness checks

The motion script checks final PNGs against the original cached path and hashes hit flags, occupied cell coordinates and depth bits in a separate diagnostic pass. For material changes it ignores color. The 900 m streaming check compares a packed, subdivided, temporal flight against a fresh uncached frame. At this endpoint pixel 176670 crossed X and Y together. Before the fix, different jump lengths led to slightly different rounding of the same rational distance. The renderer now uses the canonical face for final depth.

An additional odd-sized image exercises edge groups and both signs of world coordinates. The sampled CPU audit visited 7,275,115 cells on 103 rays. These checks cover the sampled rays and frames. Other rays and devices may behave differently.

```sh
target/release/volume_fbm --size 347x181 --frames 4 --speed 20 --stats --audit 613 \
  --seed 1234 --eye -780,350,-840 --aim 0,135,100 --alpine --oblique \
  --packed --beam 8 --adaptive --temporal --predict --split 56 --out output/audit.png
```
