# Wild landscapes in the volumetric viewer

Build from the frontier directory. The scene launcher uses an existing release binary when available, so rebuild after shader or source changes.

```sh
cargo build --locked --release -p frontier-renderer --bin volume_fbm
./tools/fbm_wild.sh arch
./tools/fbm_wild.sh cavern
./tools/fbm_wild.sh ravine
```

Fly with WASD, Space and left Ctrl, hold Shift to accelerate and use arrows to turn. F12 captures a frame. The viewer allows flight through rock. Other scenes include `mesa`, `forest`, `spire`, `fjord`, `high` and `level`. Choose a second argument to run a headless mode.

```sh
./tools/fbm_wild.sh arch render
./tools/fbm_wild.sh high bench
./tools/fbm_wild.sh ravine audit
```

Render saves a 1920 × 1080 image. Bench measures a moving 1280 × 720 view over 40 frames following two warmup frames. Audit compares native first hits with a one-cell CPU traversal. Images go to output/wild by default.

## How generation works

The experimental `--wild` option selects rotated 3D ridge noise, a packed density cache, fractures and gallery carving. A slowly changing 3D fault field cuts through the mountain mass. Two more noise fields create large connected cavities near their zero contours. Their intersection with the exterior produces arches and grottoes. Connectivity and structural stability are unconstrained. The result still uses the original fine octaves and 6.25 cm voxel traversal over 6 km.

Regional warmth and moisture come from the game's seeded Eroded climate model on a world-aligned 512 m lattice. The viewer discards the returned ground elevation. Local 3D noise, elevation, slope, shelter and rock layers shape the material transitions. The sea is a translucent shading layer at −90 m. The renderer records the underlying hit depth. The standalone viewer has no fluid physics, dynamic weather, collision or editing.

Add `--trees` to use the game's original generated plant cells and colors. Four models include two conifers, an aspen and an alder. The renderer indexes these voxels in sparse 4 × 4 × 4 pages. Each empty page stores a conservative clearance to the nearest occupied page. A 16 m cube contains four jittered sites. Root and crown tests bound the unresolved density octaves, reject steep rock and sample available light above each site. Canopy shadows approximate the crowns. The fixed vertical planting intervals can bury part of a trunk, and sparse overhead probes can miss a thin ceiling.

Tree traversal uses direct or exact stepping. The predictive rock-only solver and the offline certificate survey are unavailable with trees. The CPU audit also evaluates the plant sites and tests the original voxel occupancy in the atlas. The tree paths and the climate lattice are specific to this experiment. The regular game continues to use its existing terrain.

## First landscape study

The following frames are direct 1920 × 1080 captures from the viewer. The forest and flooded cavern are in the same world, seed 93.

![Conifers above the sound](reference/fbm3d/wild-forest.png)

![Flooded cavern](reference/fbm3d/wild-cavern.png)

![Sandstone arch](reference/fbm3d/wild-arch.png)

## Validation

The plant atlas test checks that each source model voxel remains addressable. The packing test covers the original, rotated and carved worlds. The standalone CPU audit uses the terrain density and independently reconstructs site eligibility. Three sampled views of the ravine, arch and forested ledge matched 645 first hits, including 41 plant hits. A separate moving ravine run matched 215 sampled rays. The 900 m streaming check below exercises the density cache, climate grid and root masks together.

```sh
mkdir -p output/wild
target/release/volume_fbm --size 640x360 --wild --trees --stats --frames 1 \
    --eye -780,490,-840 --aim -780,490,100 --out output/wild/cold.png
target/release/volume_fbm --size 640x360 --wild --trees --stats --frames 91 --speed 600 \
    --eye -780,490,-1740 --aim -780,490,100 --beam 8 --adaptive --temporal --split 56 \
    --out output/wild/flight.png
cmp output/wild/cold.png output/wild/flight.png
```

Check both geometry digests as well as the PNG. Startup, interactive presentation and full-game simulation costs are separate from the measured render loop.

## Moving frames on Radeon 760M

Release Vulkan runs on the integrated GPU, 1280 × 720 with all landscape options, 40 measured frames per route. Each run advances the camera by one third of a metre per frame. The earlier [baseline study](FBM_MOTION.md) uses a different world and simpler lighting. These timings show the cost of the current viewer, and cannot isolate individual effects.

| Scene | Median ms | p95 ms |
| --- | ---: | ---: |
| level | 24.54 | 25.91 |
| high | 41.09 | 43.38 |
| cavern | 34.18 | 34.65 |
| ravine | 40.38 | 41.56 |
| arch | 48.65 | 50.55 |
