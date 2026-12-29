> **Historical record.** For 6.8 development follow the [current guides](../../DOCUMENTATION.md). Commands and priorities below belong to this snapshot.

# Procedural cliff caves in 6.5

Build with `cargo build --release --locked --bin frontier` in `frontier/`. Start with `./tools/play_65.sh karst`. A second site is almost five kilometres away.

```sh
./tools/play_65.sh karst --eye 1088,327.875,-3997 --target 1088,327.875,-4037.625
```

## What is global

Every loaded mountain uses the same seeded function, independent of camera distance or project bounds. A sample in solid terrain can have air below and solid rock above. The same functions produce the entrance, floor and underside of an overhang. Existing roofs bound every ray because this pass only subtracts material. The shader still resolves the native voxel hit at 6.25 cm. There are no distance-based geometry switches, meshes or smoothing passes.

The generator hashes a globally aligned 128 m square, jitters an anchor on the original control grid, and measures the slope on two axes. Above 32 m elevation, a steep enough slope can host a gallery. The hash sets its length, width, bend, tilt and height. Two bands of rock relief perturb a tapered cross-section. Integer operations agree in [Rust](../../world/src/karst.rs) and [WGSL](../../renderer/src/karst.wgsl). Each column has a half-open air interval. A ray can enter laterally, descend through a mouth to the floor or rise into a ceiling. Near and distant traversal both evaluate the function. Edited columns incorporate the same endpoints before processing player edits.

Use `cargo run --release --locked -p frontier-world --example gallery_probe -- 19` to search for views. The probe tests one point in each of 4,096 squares over an 8.192 km square. It found 1,794 columns with a potential interval and 153 candidate camera views. An interval may be entirely above or below the surface. These counts do not measure the number of accessible caves.

## Limits

This is a global procedural carving pass over the existing terrain. One generated interval per column cannot express stacked passage systems. The 128 m regions keep each gallery bounded and separate, and the dominant slope axis can bias orientation. Lake and river beds with standing water keep their original occupancy. The preview excludes graded runways. Water routing and the regional sky model still start from the original surface. Cave daylight uses burial depth as an approximation. Visibility of small isolated unsupported remnants and natural-looking entrances across biomes need further play review.

## Verification

The world test visits six sites, compares column and point samples immediately around each boundary, raycasts up into the ceiling, places wood and removes it. The Vulkan test uses a 6,000 m far plane and compares 322 sampled rays per view with CPU traversal. Maximum measured depth discrepancies were 0.00002 m at the entrance, 0.00001 m under the roof and 0.00001 m after placing a block. The existing terrain edit, ridge, water and moving-cache tests also passed.

```sh
cargo test --release --locked -p frontier-world --lib -- karst_world_queries --test-threads=1
cargo test --release --locked -p frontier-renderer --lib -- karst_native_gallery_depth --ignored --test-threads=1 --nocapture
```

### In-engine captures

[Uncut hillside](../../reference/physics65/gallery-before.png) · [Same camera with the gallery](../../reference/physics65/gallery-after.png) · [Approach](../../reference/physics65/gallery-hillside.png) · [Looking out](../../reference/physics65/gallery-inside.png) · [Desert site](../../reference/physics65/gallery-desert.png)

### Long-range check

From `-5175,4040,960` looking at `-453,609,960` with a 1.2° vertical field of view, the central sample hit at 5,835.583 m on the original terrain and 5,842.175 m with the gallery. At 1280 × 720, 13,879 rays extended more than one metre and none shortened by more than one metre. This measures depth at a distance where haze obscures the entrance in ordinary colour captures. Both runs kept the 6 km far plane.

### Moving camera

On a Radeon 760M, Mesa 25.2.8, the following routes ran serially at 1280 × 720. Each has 180 frames with seven startup samples excluded, at a fixed step of 1/60 s of route time. There was no frame reuse. Terrain, flora, shutter pose and draw distance were held constant for both versions of the approach.

| Route | FPS | Median ms | p95 ms | Worst ms |
| --- | ---: | ---: | ---: | ---: |
| Hillside A, original | 60.55 | 16.62 | 17.48 | 21.09 |
| Hillside A, galleries | 40.08 | 25.00 | 28.06 | 29.73 |
| Hillside B, galleries | 41.10 | 24.40 | 27.21 | 28.41 |
| Hillside B, original | 60.85 | 16.61 | 18.11 | 21.05 |
| Entering a gallery, first implementation | 12.97 | 55.70 | 163.56 | 168.26 |
| Entering a gallery, cached openings | 60.44 | 16.65 | 17.29 | 18.49 |

The local cache stores exact holes and intersects guaranteed empty intervals at 8, 32 and 128 cells. A ray segment skips a block only when its entire height range is clear. The default local allocation grows from 4.07 MiB to 32.53 MiB in this profile, including the increase from 1,024 to 2,048 columns per side. Distant columns still evaluate the function on demand. The measured cost on wide views is the main reason this remains optional.

To reproduce, use these arguments from the game directory. Change the environment flag between 0 and 1. The entrance route starts at `-483,610.125,960` with target `-442.375,610.125,960` and speed 13. The uncarved route would run into the rock.

```sh
FRONTIER_KARST=1 FRONTIER_PHYSICS_64=1 ./run.sh --preset eroded --module-flora --seed 19 \
  --eye -582,658,991 --target -432,611,952 --capture-far 6000 --width 1280 --height 720 \
  --msaa 1 --naadf off --voxel-filter off --native-shading-filter off --render-scale 1 \
  --weather off --walk off --route fly --route-clock frame --route-speed 12 \
  --route-step 0.0166666667 --frames 180 --warmup 6 --report output/karst-flight.json
```

Both supported local cache sizes passed the gallery depth and moving-camera tests. After crossing cache boundaries in either direction, the warm and forced-cold renders had identical depth samples. The ordinary arch capture with karst disabled still matched the pre-change reference byte for byte.
