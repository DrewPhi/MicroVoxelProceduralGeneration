> **Historical record.** For 6.8 development follow the [current guides](../../DOCUMENTATION.md). Commands and priorities below belong to this snapshot.

# Highlands and Wild in the volumetric viewer

Highlands is the current experimental landscape. It traces native 6.25 cm cells out to 6 km. The rock comes from a three-dimensional density function, including caves, overhangs and the first surface. Weather, illumination and vegetation have their own fields. The viewer supports free flight, screenshots, deterministic movies and native ray checks. For collisions, mining, building, saves and ocean physics, use the [experimental game launcher](HIGHLANDS_GAME.md).

## Quick start

From the `frontier` directory, rebuild the viewer after pulling changes. The launchers only build when the executable is missing.

```sh
cargo build --release --locked -p frontier-renderer --bin volume_fbm
FBM_SEED=44 ./tools/fbm_wild.sh find-meadow play
```

Fly with WASD, rise with Space, descend with left Ctrl, accelerate with Shift, turn with the arrows and save a frame with F12. The free camera can pass through rock.

See [other starting views](#explore-highlands), [the continuous flight](#continuous-flight) and [current measurements](#meadow-and-woodland-survey). The earlier studies below record experiments on older versions.

## Search a new seed

```sh
FBM_SEED=8423 ./tools/fbm_wild.sh find-arch play
FBM_SEED=3129 ./tools/fbm_wild.sh find-summit play
FBM_SEED=8423 FBM_REFLECTIONS=1 ./tools/fbm_wild.sh find-cavern play
FBM_SEED=19 ./tools/fbm_wild.sh find-gorge play
FBM_SEED=19 ./tools/fbm_wild.sh find-forest play
FBM_SEED=3129 ./tools/fbm_wild.sh find-desert play
FBM_SEED=8423 ./tools/fbm_wild.sh find-meadow play
FBM_TOUR=discovery FBM_FRAMES=300 FBM_SIZE=1920x1080 tools/highlands_reel.sh output/discovery
```

Pass `--find arch`, `--find summit`, `--find cavern` or `--find gorge` with `--highlands --seed N` instead of eye and aim coordinates. The viewer prints the selected camera. The search ranks features within 96 control intervals of the world origin on each horizontal axis. It uses the actual supported 3D controls. The highest occupied control in each column is a search aid only. The camera is then checked against the full density field. A seed can lack a suitable opening. The search never carves or places geometry.

Use `--find forest`, `--find desert` or `--find meadow` with `--highlands --trees` to look for a group of trees, desert plants or wildflowers. The search ranks candidate neighborhoods by rainfall, elevation and relief. In up to 48 of them it evaluates the actual planting rules, checks model heights and samples the approach to the subject at intervals of about one voxel. Camera selection takes place once before the GPU scene loads. The viewer reuses the same plant atlas for rendering. The close-up `bench` mode turns 24 degrees from a fixed point. A slow translation alone can give an optimistic timing because the viewer places the camera at the center of its current native cell. Sub-cell translations repeat the previous ray origin.

To film all seven searches, use Survey. It finds a summit, woodland, meadow, desert, cavern, gorge and stone arch. This example uses the optional water reflections. The export advances at a fixed 30 frames per simulated second.

```sh
FBM_REFLECTIONS=1 FBM_TOUR=survey FBM_FRAMES=150 FBM_SIZE=1920x1080 tools/highlands_reel.sh output/my-survey
```

Use `--pan 36` for a stationary 36-degree horizontal sweep with slow starts and stops. The camera points along the chosen aim halfway through. Negative angles reverse the movement. The vertical viewing angle stays fixed. Use two or more headless frames, with no additional camera path or speed.

The Discovery tour searches on launch. For a single automatic flight use

```sh
target/release/volume_fbm --highlands --trees --wind 4,5 --seed 3129 --find arch --fly-through \
    --frames 300 --fps 30 --size 1280x720 --beam 4 --temporal --split auto \
    --movie output/my-arch.mp4 --out output/my-arch.png
```

An arch needs two approaches, open sky beyond the roof, and a connected span across a vertical section. With `--fly-through`, the camera follows a straight horizontal line and continues 160 metres past the opening. The search checks native rock cells and, with `--trees`, vegetation and mineral models along that line, including side neighbors at diagonal ties. Summit, gorge and cavern views use sample points every four metres over the first 192 metres. These searches do not certify collision clearance for a player or vehicle.

## Explore Highlands

Use a named starting view in place of a seed search, for example `./tools/fbm_wild.sh skybridge play`.

| Region | Starting views |
| --- | --- |
| Alpine peaks and pine forests | `pinnacle`, `monolith`, `flutes`, `timberline`, `glacier` |
| Arches | `skybridge`, `archway`, `forestbridge`, `snowgate`, `seaarch` |
| Caves and stone formations | `cenote`, `vault`, `dripstone`, `grotto`, `portal` |
| Flooded gorges and sea caves | `sandstone`, `narrows`, `keyhole`, `spillway` |
| Coastlines | `outcrop`, `sandbar`, `marram`, `strand`, `cove`, `lagoon`, `headland` |
| Underwater and looking up through waves | `swim`, `surface`, `shallows`, `seaweed`, `seagrass` |
| Flowering hillsides | `lupines`, `poppies`, `meadow` |
| Arid landscapes | `dune`, `ochre`, `arroyo`, `agave`, `yucca` |
| Long views | `caldera`, `bridge`, `daybreak` |

Each listed scene selects Highlands and a sun angle automatically. Earlier scene names default to Wild. Set `FBM_RECIPE=highlands` and a wind vector in metres per second to try an earlier camera in the new landscape.

```sh
FBM_RECIPE=highlands FBM_WIND=12,15 ./tools/fbm_wild.sh high bench
FBM_WIND=20,26 FBM_CLOUDS=.92 ./tools/fbm_wild.sh outcrop play
FBM_REFLECTIONS=1 FBM_WIND=2,1 ./tools/fbm_wild.sh sandstone play
FBM_REFLECTIONS=1 FBM_TOUR=channels FBM_SIZE=1280x720 FBM_FRAMES=150 tools/highlands_reel.sh output/channels
FBM_TOUR=passage FBM_SIZE=1920x1080 FBM_FRAMES=2400 tools/highlands_reel.sh output/highlands-passage
FBM_TOUR=summits FBM_SIZE=1920x1080 FBM_FRAMES=300 tools/highlands_reel.sh output/highlands-summits
FBM_TOUR=habitats FBM_SIZE=1920x1080 FBM_FRAMES=180 tools/highlands_reel.sh output/highlands-habitats
FBM_TOUR=submerged FBM_SIZE=1920x1080 FBM_FRAMES=180 tools/highlands_reel.sh output/highlands-submerged
```

### Continuous flight

Passage follows a single 6.79 km flight on seed 554. It starts above the peaks and flies beneath two natural arches, with a turn along the coast between them. To measure the same motion without encoding a movie, run

```sh
target/release/volume_fbm --route tools/highlands_passage.txt --seed 554 --highlands --trees \
    --wind 7,9 --sun -69,12 --clouds .56 --size 1280x720 --frames 2400 --fps 30 \
    --beam 4 --temporal --split auto --out output/last720.png
```

For custom headless flights, give `--route` a whitespace-separated file of increasing times followed by eye XYZ and target XYZ in metres. Use at least two rows. Lines can contain # comments. The first and last times map to the first and last frames. Each segment follows a cubic Hermite curve with shared velocities at the knots. The path can overshoot, so check camera clearance when editing. Frame count and fps control playback duration. This option replaces the other camera and speed flags.

The Summits tour starts among the pines, circles a peak on seed 93, passes a sea stack on seed 321 and descends beneath the arch on seed 554. The Habitats tour follows lupines and yucca down to a sinkhole, an underground lake, a cave mouth and two coastal views. Exports use a fixed clock at 30 fps by default. Choose a fresh output directory to repeat the export. Use `bench` to measure live frame time separately.

## Earlier Wild views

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

![Conifers above the sound](../../reference/fbm3d/wild-forest.png)

![Flooded cavern](../../reference/fbm3d/wild-cavern.png)

![Sandstone arch](../../reference/fbm3d/wild-arch.png)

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

### Vegetation traversal

The renderer uses the remaining width along each axis of a known empty 4 × 4 × 4 plant page. For rays outside the plant bounds it only restricts the axis that proves separation. Both optimizations stop at the planting site boundary. The release comparison below used the same settings as above and compared each final PNG byte for byte with commit `4d478ba`.

| Route | Previous median ms | New median ms | Previous p95 ms | New p95 ms |
|---|---:|---:|---:|---:|
| High | 40.44 | 37.00 | 42.58 | 38.65 |
| Level | 24.26 | 22.79 | 25.05 | 24.32 |
| Arch | 48.19 | 45.01 | 49.06 | 46.12 |
| Ravine | 40.32 | 34.66 | 41.60 | 35.46 |
| Cavern | 33.62 | 32.14 | 34.49 | 33.12 |

For paired runs, save the reference executable before rebuilding the candidate. Run these sequentially from the frontier directory.

```sh
FBM_BINARY=output/reference-binary tools/bench_fbm_wild.sh output/reference
tools/bench_fbm_wild.sh output/candidate output/reference
```

### Directional clearance and beam refinement

Both the page and voxel levels of the plant atlas now encode clearance for each of eight directions. An independent summed-volume test checks every stored bound against occupied cells. Mixed pages keep their native color words and use the otherwise empty words to store distances.

The ray queue stores the pixel and three integer crossing counts, reducing allocation from 32 to 16 bytes per pixel. At the first occupied cell the shader reconstructs the latest plane crossed, breaking simultaneous crossings in X, Y, Z order. An eye inside solid terrain keeps its initial face. The beam pass checks planting masks before expanding a slab around possible roots. When the first plane bound fails, the shader tries the slab centre and then shorter steps.

| Route | Median ms | p95 ms |
|---|---:|---:|
| High | 33.86 | 37.57 |
| Level | 20.74 | 22.77 |
| Arch | 37.08 | 39.44 |
| Ravine | 32.21 | 33.35 |
| Cavern | 28.36 | 29.42 |

These 40-frame release samples used the same Radeon 760M scene settings. The five final PNGs matched the previous vegetation pass. The moving ravine audit matched 215 rays, including 15 plant intersections. The 900 m flight matched the fresh view in color, geometry and depth.

### Packed corner reads and vectorized simplex evaluation

The shader now shares coordinate products across four simplex corners. Face reconstruction happens at hits, so continuation records only need the three crossing counts and a pixel index. Directional clearance skips empty plant cells.

| Scene | Previous median (ms) | Median (ms) | p95 (ms) |
| --- | ---: | ---: | ---: |
| High | 37.00 | 24.86 | 28.20 |
| Level | 22.79 | 15.24 | 18.56 |
| Arch | 45.01 | 28.38 | 30.95 |
| Ravine | 34.66 | 24.38 | 26.40 |
| Cavern | 32.14 | 20.71 | 22.03 |

Radeon 760M, 1280×720, 40 measured frames per scene against 3ed4c1b. All five final PNGs matched byte for byte. The moving ravine and 900 m streaming checks also passed.

Two longer level flights measured 15.11–15.50 ms median and 18.55–18.72 ms p95. The 2D reference measured 16.82–16.95 ms median and 17.90–17.91 ms p95 along the same track. The worlds differ, so this only compares the cost of these two views. High aerial views remain substantially more expensive in 3D.

### Highlands detail field

Use `FBM_RECIPE=highlands ./tools/fbm_wild.sh ravine` or pass `--highlands` directly to the viewer. The default `--wild` remains reproducible. Switching recipes changes the world, including the exact rock surfaces under vegetation.

At the origin, reflecting two integer coordinates can cancel both sign changes when XOR combines the axis products. For example, odd x and y have identical bit changes under negation after multiplication by odd constants. Highlands adds a different phase to each axis product, then uses the upper bits of one mixed product for the 0.5–32 m wavelengths. The native integer interpolation, octave amplitudes and conservative bounds stay the same. In the seed 19 lattice at octave 5, comparing samples in [-48,47]³ with their reflections through the Z axis gave Pearson correlations of 0.331 before and 0.0003 after. This measures the lattice, not a complete biome or a universal statistical guarantee.

With identical lighting and camera tracks, the first release build of Highlands measured 22.56, 13.50, 24.86, 23.24 and 19.07 ms median for high, level, arch, ravine and cavern respectively. Wild measured 24.73, 14.91, 28.58, 25.34 and 20.81 ms in the same session. This includes changes to the field and ray workloads. All five Wild frames still match f164f08. The Highlands ravine audit matched all 215 sampled CPU rays, including 17 plant intersections.

### Highlands lighting and terrain

Rebuild the viewer before running these examples. The sun azimuth turns from +X toward +Z in degrees. Elevation ranges from 1 to 90 degrees. Cloud cover ranges from 0 to 1.

```sh
FBM_RECIPE=highlands FBM_SUN=93,10 FBM_CLOUDS=.57 ./tools/fbm_wild.sh level
FBM_RECIPE=highlands FBM_SUN=148,32 FBM_CLOUDS=.52 ./tools/fbm_wild.sh cavern render
```

The same cloud field drives the sky and direct sunlight. Water glints follow the sun. The ocean is still a visual surface in this viewer. Haze approaches the sky or distant ocean radiance at 6 km. No ray switches terrain representation or voxel spacing.

The generator conditions only the 64 m noise controls. A fixed six-neighbor stencil reduces isolated spikes. A face-connected component with fewer than 24 solid controls and no deep core is removed. This bounded test can leave larger floating masses or small disconnected bits created by the remaining detail octaves. It does not simulate structural collapse.

Each 16 m control samples all eight surrounding 64 m corners using trilinear weights. A single rounding converts the result to quarter units. For every axis the difference of two successive quarter samples before rounding is a convex combination of the four parallel edge differences. Their extrema are integers. Since nearest rounding with a fixed tie rule is monotone and commutes with integer translations, the same extrema enclose the rounded difference. This lets the beam pass use the original slope bounds and a new quarter-grid center probe. Native cells still evaluate the complete 3D field inside the resulting simplices.

Streaming keeps the conditioned controls before the connectivity check, so newly exposed regions see the same boundary data as a fresh build. The CPU ray audit retains a copy of the active climate during a handoff. In a 640×360 stress test flying 1,960 m at 1,200 m/s, two earlier prefetch runs measured maximum frame times of 11.5 and 12.6 ms. Both matched a fresh final view in color, geometry and depth. First preparation remained around 400 ms on this machine.

With sun and sky enabled, release medians on the five 720p flights were 21.91, 13.26, 25.90, 24.69 and 20.49 ms. All five original Wild frames matched f164f08. The revised Highlands ravine matched 215 CPU rays including eight plant intersections. A separate audit during a live handoff matched 29 rays.

### Rooted vegetation

Highlands uses sixteen native `living_flora` assets, including ferns, rushes, grass and edelweiss, plus two palm and two cactus forms built with connected voxel strokes. Warm lowlands favor palms. Sparse saguaros grow in dry valleys. Plants keep their full size even near the top of a layer. Adjacent vertical layers share a byte per horizontal site. One bit selects the layer and seven bits locate the last tested solid candidate. This keeps the original four bits per site on average. Indices 1–85 address ordinary roots spaced three cells apart, 86–106 and 107–127 address palms and cacti at twelve-cell intervals. This puts an ordinary root within four cells of tested air, or sixteen cells for a desert or coastal trunk. The column can have further crossings above that point. Leaves keep their original pigment and two flags for leaf lighting and snow exposure. The occupancy and empty-page tests cover twenty plant models and four mineral deposits.

The initial Highlands root masks raised the 64 m cache stride with trees from 71 to 95 words. The current stride is 97 with the rock mask described below. The cavern used 88.3 MB for this buffer, up from 68.7 MB. The moving ravine check matched 215 CPU rays including eleven plant hits. Wild retains the original four assets, packing and colors.

The root column is shared vertically. A candidate must have rock at the bottom and air at the top, so consecutive layers cannot both use the same column. A crown can extend into the layer above, even across a 64 m boundary. Traversal considers both sources. The highest root offset is 252 cells and the tallest model has 219 cells. The maximum spill is 215 cells. An air-only neighbor reserves a conservative 224 cells without allocating a rock brick.

For overhead clearance the generator checks the density of the trilinear reference at every 64 m horizontal grid plane above the site, sampled at the root column rounded down to 25 cm. This is an ecological heuristic. Small overhangs in the finer field can still escape detection. Six coastal and desert locations matched 1,218 sampled CPU rays. A 1,960 m streaming check crossed three cache boundaries and matched the fresh endpoint in depth and color.

The 125 packed controls leave an unused halfword. One bit per 16 m horizontal column in that halfword lets beams skip empty canopy searches before testing the complete model bounds. An audit across timberline, forest and arch matched 645 CPU rays including 116 plant hits. Of those, 33 reached the next 16 m layer, including three across a 64 m boundary.

### Wind-driven water

Set `--wind X,Z` in metres per second on Highlands to use the engine's analytic ocean. The viewer supplies a uniform vector. The phase, eight wave components, integer sampling and amplitude response are shared with the game. Headless runs start at `--time` seconds and advance at 60 steps per second. Interactive play uses elapsed time. Omit wind for the flat reference surface.

```sh
FBM_RECIPE=highlands FBM_SUN=172,9 FBM_WIND=12,15 FBM_TIME=9 ./tools/fbm_wild.sh fjord
```

The viewer finds the first water boundary with the same quantized direction and integer crossing order as rock. It skips only boxes certified clear by the phase increments and exact oscillator rounding allowance. The CPU audit checks the first change in water occupancy before rock, including rays that start submerged. The geometry digest remains the rock and vegetation result so wave motion can be compared independently of terrain.

The 3D viewer uses the deep-water field clipped by terrain. It has no near-shore flow solver, run-up, boat wakes or fluid interactions yet. Air and water meet at a common world sea level of −90 m, so galleries below that level can appear flooded even without a path to the ocean. Water shading uses surface slopes and approximate terrain shadows.

Wind (12,15) m/s on the five 720p flight tracks measured 23.61, 15.03, 25.84, 25.93 and 20.74 ms median respectively. At the fjord waterline, the short run measured 18.56 ms flat, 20.48 ms in light wind and 21.93 ms with (12,15) m/s wind. The five 321×181 audit tracks matched all 470 sampled CPU rays including 239 water transitions. The tracks cover upward, downward, level, storm and aerial rays. The original five Wild outputs still match their reference PNGs.

### Capture a route

```sh
./tools/highlands_reel.sh output/my-reel
```

Requires FFmpeg with libx264. This command exports a series of headless shots plus the last native PNG of each shot. It concatenates the shots without frame interpolation. Use a fresh output directory for each take. Capture skips the benchmark summary because reading and encoding every frame changes the workload.

For a single custom track, `--end-eye` and `--end-aim` interpolate camera and target positions from start to finish. An omitted endpoint stays fixed when the other endpoint is supplied. Without endpoints, `--speed` moves along the original sightline. The headless simulation step is 1/`--fps` seconds (default 60). The viewer renders each cell hit before it sends RGB pixels to the encoder.

```sh
target/release/volume_fbm --highlands --trees --beam 4 --temporal --split 100 \
  --seed 19 --eye -640,-87.5,576 --aim -740,-90,576 \
  --end-eye -650,-88,577 --end-aim -740,-82,568 \
  --sun 172,9 --wind 12,15 --time 9 --frames 150 --fps 30 \
  --size 1280x720 --movie output/inlet.mp4 --out output/inlet.png
```

### Reusing integer clearance

After rounding a safe box down to native cells, the traversal subtracts its exact slope cost. It spends the remainder on whole cells in X, Y, Z order. A zero-cost axis can extend to the nearest tile or plant boundary. Every accepted box still satisfies the original inequality.

| Wind (12,15) m/s, 720p | Previous median (ms) | Median (ms) | p95 (ms) |
| --- | ---: | ---: | ---: |
| High | 23.61 | 21.62 | 24.69 |
| Level | 15.03 | 12.79 | 17.21 |
| Arch | 25.84 | 23.89 | 26.27 |
| Ravine | 25.93 | 22.40 | 24.07 |
| Cavern | 20.74 | 18.98 | 20.55 |

Each row uses 40 measured release frames. Both sets of five final images (Wild and Highlands with wind) matched the respective previous output. The moving ravine CPU check used 6,333 GPU iterations across 215 rays, down from 7,095. The original game's independent ocean regression checked 24,197 comparisons on the Radeon 760M with a maximum reported ray error of 0.022 mm.

### Highlands shelter and light from openings

A grid update now dispatches two GPU passes. The first records the highest solid crossing of each control column for sky access only. The second estimates indirect illumination through eight directions at three distances and direct sun visibility at four distances. Each control stores four lighting channels in one word. The additional buffers total 10,125,000 bytes. Terrain, vegetation and water still intersect the original native cells. The light field is approximate and small occluders can leak light.

Highlands starts preparing the next window six tiles from center. The hard limit of twelve leaves space for the light probes beyond the 6 km horizon. A 1,960 m flight at 1,200 m/s crossed three handoffs and matched a fresh render at the endpoint. Direct light on terrain and water also checks distant ridges. The canopy uses taller sky probes to reject trees under cavern roofs.

### Highlands gallery

Try `tools/fbm_wild.sh daybreak play` after rebuilding the release viewer. These locations default to Highlands with wind (8, 6) m/s. The preset supplies the camera, seed and sun angle. Set `FBM_WIND`, `FBM_SUN` or `FBM_CLOUDS` to change conditions.

| Scene | View |
| --- | --- |
| timberline | Snowy conifers |
| glacier | Alpine cirque |
| daybreak | Sunrise on the coastal ridge |
| caldera | Layered sandstone and distant islands |
| bridge | Channel through the headland |
| portal | A passage in a high cliff |
| headland | Sea level beneath overhanging sandstone |

The lighting normal uses derivatives of a cubic interpolant through the same noise controls for wavelengths of 4–32 metres. This removes large triangular jumps in illumination. The native voxel face still contributes to the normal. The sign tests, field and cell size are unchanged. With seed 337 at daybreak (960×540), the 348,998 geometry hits retained depth digest `30d5b0f21b756a1f`.

### Coastal flight and moving weather

```sh
FBM_TOUR=coast FBM_SIZE=1920x1080 FBM_FRAMES=150 FBM_FPS=30 \
    tools/highlands_reel.sh output/highlands-coast
```

This exports six five-second shots. Each starts with a fresh terrain seed or viewpoint. The camera passes the alpine ridge, the spruce grove, the cliff passage, turquoise shallows, rough water and the red coastline. Use a new output folder on subsequent runs. The capture log warns when the eye cell lies inside a solid.

Wind moves the cloud sheet, its shadows and the small ripples. Wind and cloud cover are independent controls. Try `FBM_RECIPE=highlands FBM_SUN=-51,24 FBM_CLOUDS=.92 FBM_WIND=20,26 FBM_TIME=9 tools/fbm_wild.sh fjord play`. The color of the sky, haze and incident light changes with heavy cover. Reflections use sparse probes into the 3D terrain. Whitecaps and foam are shading effects. Wave lighting uses the derivative of the parabolic oscillator before integer rounding. All visibility and CPU queries still evaluate the integer water surface.

### Matched tracks

Build both release binaries with `cargo build --release --locked -p frontier-renderer --bin polynomial_ground --bin volume_fbm`. Run `python3 tools/compare_highlands.py output/medium-tracks` with a fresh output path. Flights run serially and save both viewers' logs and screenshots. Both tracks use seed 19, a 6 km horizon, 1280×720, 60° vertical field of view and 90 measured poses separated by 1/3 m horizontally. The volume viewer snaps the eye to a native cell. The 2D viewer uses continuous camera positions. The 2D timing includes a small diagnostics readback each frame and the final color readback. The 3D timer ends before image readback. These are viewer wall times for different scenes, not a pure solver comparison.

The first Radeon 760M run after adding moving clouds used trees, clouds and wind (12,15) m/s in Highlands. Level flight measured 14.11/16.88 ms median/p95 against 16.84/17.80 ms for polynomial ground. The high view measured 22.16/25.72 ms against 16.44/17.42 ms. Neither track measures long-distance streaming stalls or interactive game physics.

### Cell-local affine bounds

Inside a packed 16 m cell, sort the native offsets as h ≥ m ≥ l. A box extending at most floor(min(h − m, m − l) / 2) cells along each axis cannot invert this ordering. Even when two coordinates coincide at the boundary, the linear pieces agree. Over this box, the three edge differences in sorted order give the exact coarse gradient. The solver adds the same bounds as before for every resolved finer octave and the same density allowance for every unresolved octave. It falls back to the whole-cell bound when the local box is too short. The selection heuristic only affects cost.

The high-view comparison used 13.81 steps per pixel in the last frame versus 14.62 with the whole-cell bound. The five moving Highlands captures and the five original Wild reference captures matched their respective pre-change images. CPU enumeration agreed on 860 sampled rays across high flight, the ravine, timberline and portal, including 96 vegetation hits and 88 ocean crossings.

### Adaptive long-ray scheduling

`--split auto` uses the beam's proven empty prefix to decide when to move an unfinished ray to the continuation queue. The cursor, material evaluation and native voxel field are identical. Early regrouping helps open views while deferring it helps dense foliage. Numeric thresholds and `--split 0` still select fixed scheduling and single-pass traversal. The launchers use auto by default and accept `FBM_SPLIT` for comparisons.

After the local gradient and scheduling changes the moving track comparison measured 12.02/15.72 ms median/p95 in level flight, versus 16.77/17.89 ms in polynomial ground. The high view still cost 20.26/23.39 ms versus 16.32/17.40 ms. A 401×229 test with adaptive beams, wind and trees matched all 88 CPU samples and the full color and geometry digests with auto, fixed 100 and single-pass scheduling.

### Curved density between control knots

Highlands uses a bounded cubic correction at 16 m knots. For each contributing 64 m corner, form the three axial second differences of density including vertical bias. For each axis with fractional coordinate t, subtract t(1−t)/2 times the trilinearly interpolated second difference. This gives the cardinal cubic on an isolated axis and drops mixed terms in 3D. Restrict the result to the range of participating corners, ignoring zero weights so adjacent blocks agree on shared faces. Finally cap the change from the linear reference at 80 quarter units. This preserves the existing air and solid classifications at whole-block scale. No distance enters this function.

The CPU uses integer arithmetic with a common denominator of 512 for the quarter-unit result. The expansion kernel shares the eight values and their curvature vectors across 125 lanes. Beam bounds include the full possible change of 80 × 256 in addition to the noise tail. The offline certificate comparison instead derives slopes directly from the corrected 16 m lattice. The outermost horizontal ring lacks a complete stencil and is rebuilt on handoff before becoming visible. A 1,960 m flight across three handoffs retained the exact fresh depth and image at the endpoint. At 640×360 it took 6.66 ms median and 8.43 ms p95 on Radeon 760M, with trees and without wind.

### Beam endpoint and rock occupancy

For a direction magnitude d on one axis and a certified Q22 parameter u, the native crossing count is floor((d × u + 2²¹)/2²²). Split d into a high part and its low ten bits. The high part times u fits in 32 bits. Fold its low twelve bits into the low product before rounding. This jumps directly to the cell at the end of the empty beam, even at a simultaneous crossing. The first hit still determines the canonical depth and face.

Each Highlands tree brick also keeps a 64-bit rock mask. A bit can be clear if every one of the eight 16 m corners is at most −14. The maximum positive contribution from unresolved octaves is 3,528, below 14 × 256. Beam tests intersect this mask with the clipped volume after checking the root and crown masks separately. Individual pixels still use the native field.

The high track cache increased from 101,336,468 to 103,029,988 bytes. In 400×225 moving audits, steps per pixel fell from 19.17 to 18.23 in high flight, 28.67 to 24.84 at the arch, 23.39 to 20.71 in the forest and 16.29 to 15.49 underground. The full geometry, depth and color digests matched. All 860 sampled CPU rays agreed and a three-handoff flight matched its fresh endpoint.

### Seven-biome capture

```bash
FBM_TOUR=biomes FBM_SIZE=1920x1080 FBM_FRAMES=150 tools/highlands_reel.sh output/highlands-biomes
```

The seven shots cross a snow ridge, a wooded gorge, a dry wash, a sandstone inlet, a grotto, a palm-lined lagoon and sunset islands. At 30 fps this produces a 35-second movie. For individual flights use `tools/fbm_wild.sh lagoon play`, `arroyo`, `ochre` or `grotto`.

Broadleaf sprays extend from real leaf cells. The plant atlas samples nine upward directions at four fixed distances per occupied native voxel and stores local sky access in three bits alongside its original color. A face is one of six axis normals, so the geometry cache fits the result in its existing 32-bit material and face word. Repeat frames at 641×361 matched uncached first frames in the forest and ravine. CPU rays also matched all 645 sampled hits and misses across the forest, ravine and lagoon.

### Visibility history under motion

The initial beam pass staggers its padding across three vertical regions. Subsequent passes bias the proof volume along measured travel. Each axis stores its own margin. A turn can discard that prediction, and every reuse checks the absolute displacement plus angular spread over the full saved prefix against each margin. Only the amount of empty space proved in advance can change. There is no image interpolation.

In a GPU timestamp diagnostic with 40 measured moving frames, high-flight p95 fell from 24.43 to 22.62 ms and level-flight p95 from 16.29 to 15.03 ms. The average beam pass fell from 0.94 to 0.55 ms and 0.94 to 0.53 ms respectively. Two 123-frame turning tracks at 641×361 matched fresh renders in geometry, depth and color, including the flight across streaming boundaries.

### One-sided crossing count

For an exit parameter n/d, count the crossings on an axis of magnitude v as floor(v × n / (2d) + 1/2). At this range the predicted half-product is below 99,000 cells. Bias the prediction by 1/4 instead of 1/2 before truncating. An error less than 1/4 in the half-product leaves only two possibilities, the correct count or one below it. The wrapped residual v × n − 2 × count × d is small and signed. If it is at least d, add one. This keeps ties inclusive and removes the downward correction.

A four-million-case CPU stress run perturbed each predicted minimum by up to three binary32 steps and compared the result with 64-bit rational arithmetic for in-range exits. Maximum measured prediction error was 0.0312 cell rounded up. The five ocean views matched 470 CPU rays with 239 water crossings. All five moving Highlands final images matched the previous shader.

### Surf and wet rock

Try `tools/fbm_wild.sh cove play` or `tools/fbm_wild.sh strand play`. The wave surface uses the shared integer ocean field. The color of shallow water and the swash now use a proxy for rock proximity evaluated at the first wet cell. Using the length of the viewing ray below the surface for this previously drew a diagonal seam across shallow coves. That length still controls attenuation along the optical path.

The proxy samples the local 3D density, with fine octaves contributing close to contact. For blocks certified as air it uses the trilinear reference. The weight on local detail vanishes at a shared air face because each contributing corner there is at most −28. All weights are independent of camera distance. Wet sand responds to the crest and the wave amplitude bound. These terms affect shading only. The field does not simulate wave refraction, breaking or deposition.

A seven-second camera pass with 210 frames over the sandstone cove had the same endpoint hit and depth digest before and after. The 40-frame GPU diagnostic measured 16.96 ms for the main ray pass on the fjord, previously 16.99 ms, and 23.37 ms at the headland, previously 23.24 ms. Those numbers exclude the other compute passes and host work.

### Underground deposits

Use `tools/fbm_wild.sh cenote play` for an opening to daylight, `vault` for a large chamber or `dripstone` for a coastal overhang. The tree-enabled Highlands viewer also places native mineral deposits. These are anchored voxel models, separate from the mathematical density field.

Hanging formations reverse the sign test for a fixed subset of columns and bracket a solid attachment at the top of the deposit. A column's orientation never changes between layers, preserving the shared root byte. On suitably moist floors below a roof the smaller sites can grow upward. Their short-site codes reuse the ranges assigned to palms and cacti on larger sites. Four model variants use the same directional clearance atlas, with a reserved material value for mineral lighting. A connectivity test traverses all occupied cells from the anchor using face neighbors.

At five locations 2,570 sampled CPU rays agreed, with 189 mineral intersections. The five 720p release tracks with wind took 20.16, 12.06, 24.27, 22.48 and 18.98 ms median over 40 measured frames. These tests exercise the viewer. Gameplay collision and destruction do not yet consume its placement data.

### Cave illumination and bedding

Iron-rich streaks follow a vertically stretched field through the same folded beds that reach the cliffs. Calcite lenses and reflected blue light from low chambers give scale to long walls. Sheltered views sample up to five 54 m intervals of the sky access and sunlight volume along each sightline. The last interval stops at rock or water. The effect fades with exposure to open sky. This is approximate single scattering with a fixed maximum path length.

Back-facing rock can skip direct-shadow probes when its direct light term is zero. With this optimization the five moving final frames matched the fully shaded reference images. The 1,960 m streaming flight also matched the fresh endpoint. The Rust viewer now supplies the atlas variant count when composing the shader.

### Sandstone passage

Use `tools/fbm_wild.sh archway play` to approach the arch, or `tools/fbm_wild.sh dune play` to inspect the beach. For a continuous 20 second flight through the opening, run the following with the latest release binary.

```sh
FBM_TOUR=archway FBM_FRAMES=600 FBM_SIZE=1920x1080 tools/highlands_reel.sh output/highlands-arch
```

The Highlands 16 m controls now cap the sum of curvature and the first two detail layers using the maximum signed density h among contributing 64 m corners. The ceiling is 8 max(h,0) − 14. A fully air-side face stays negative because −14 × 256 + 3528 < 0. At h ≥ 27 the natural upper bound 4h + 93 already satisfies the ceiling. This one-sided change preserves the air-skipping proof. It also limits a weak spur where it meets a cliff. The 2 m pigment derivative now uses the same continuous interpolation as the coarser pigment layers to remove triangular color facets.

In a 96 m cube around (592,160,176) on seed 51 the detached count at 50 cm lattice vertices fell from 18,173 to zero. In five 192 × 77 × 192 grids at 16 m spacing, 758 of 2,664,712 positive samples became air. These checks do not guarantee connectivity at native voxel resolution. A second site on seed 19 still contains small disconnected pieces at 50 cm spacing.

### Control grid preparation

Octave 10 falls exactly on a lattice vertex, so its hash can be rounded directly with the original tie rule. Row bands distribute the near-surface support searches across available workers. A two-bit sign mask on each four-corner column serves both adjacent cubes. The mixed list feeds the cache allocator without rescanning the volume. Capacity includes the 30 × 30 climate apron before upload.

An isolated CPU check of seeds 51, 19 and 337 took roughly 115–140 ms per initial grid after these changes, down from 230–240 ms. The density and slot map checksums matched on initial grids and shifts by (9,0,4) controls. A 1,960 m stress flight ended with identical geometry, depth and color, including a comparison against the freshly loaded destination. The five original Wild captures also matched. These savings primarily affect world entry and streaming work.

### Valley mist

Try `FBM_CLOUDS=.68 tools/fbm_wild.sh caldera play` at low sun or `FBM_CLOUDS=.86 FBM_WIND=16,20 tools/fbm_wild.sh bridge play` in overcast conditions. Below 48% cover the additional mist is zero.

The vertical profile is 6h(1−h) on a finite layer. Horizontal density varies with the wind as (1 + 0.73 cos u)(1 + 0.81 cos v), where u and v are oblique linear phases. Expanding the product yields four harmonics. Clipping the sightline to the layer and the nearest visible rock, plant or sea leaves the first three moments of each harmonic over a symmetric interval. The shader uses a series near zero frequency. A separate float32 formula check against 80-point quadrature over 32,768 intervals found a maximum normalized mass error of 0.0000018. This is an illumination model. It does not alter occupancy, water or visibility certificates.

The cloud shader projects a brighter upper surface over the advected base. Cloud shadows and water reflections use the same base coordinates. The upper shape is an optical approximation. At zero cover the sky, shadows and water all omit cloud contributions. On a 60-frame sky-heavy level track at 54% cover, the two-surface experiment took 11.96 ms median compared with 11.85 ms for the earlier sheet and 12.58 ms for a four-layer trial.

### Desert vegetation

Try `tools/fbm_wild.sh agave play` for flowering rosettes or `tools/fbm_wild.sh yucca play` for branching desert trees. Two forms of each share the existing dry-site selection and root slots. Agaves occupy narrow sites that previously stayed empty. Wide sites split between saguaro and yucca. All four use connected strokes of native cells, including the flower stalks. Only models 20 through 23 use the stone pigment marker and count as minerals in the native ray audit.

The eight sampled desert views matched 768 independent CPU rays including 74 plant hits.

### Tree and understory shadows

The viewer projects all occupied model cells into a 128 × 256 orthographic depth map for each of eight site orientations, once at the chosen sun angle. At one byte per texel, 28 variants add 7 MiB. The canopy lighting lookup walks planting cells toward the sun for up to 28 m from each shaded surface, at every viewing distance. Terrain and foliage use four adjacent light-map depth comparisons. This estimates direct illumination. The ray hit, pigment and voxel coordinates still use the native occupancy atlas. Changing sun direction at runtime would require refreshing the maps.

All 215 audited overhead-sun rays at timberline matched, including 77 vegetation hits. The 1,960 m stress flight matched a fresh render. A 90-frame moving comparison at 720p on the Radeon 760M measured median/p95 of 12.28/15.25 ms for level Highlands versus 16.92/18.07 ms in polynomial ground, and 19.89/23.13 versus 16.63/17.72 ms looking down. The high view remains slower. These viewers share camera tracks and render different worlds.

### Prediction regression

An early version stored a forward-shifted beam centre but bounded its slabs around the eye. Reuse could then certify more empty space than was actually checked. The shader now uses the predicted centre for both operations. In a 100-frame descent on seed 899 the original diverged on frames 19–27. At frame 19, seven pixels changed color. The corrected version matched the direct reference on every frame of that descent, reverse flight, sandstone approach and ravine test at 321 × 181. The final comparison in `tools/bench_fbm_motion.sh` retains the first failing frame and checks the complete geometry, depth and color digest.

### Cliff joints and surface lighting

The Highlands curvature stencil also measures how strongly the density changes horizontally compared to vertically. Steep walls receive cuts along oblique, vertically extended 3D noise fields. At each 16 m knot the cut can remove at most three quarters of the density magnitude beyond 15 units and stays within the original two-octave interval. The entire uncertain band stays unchanged. This protects the signs and connectivity of the 16 m controls. At finer scales, the surfaces can still change topology. A half-meter survey around (−816,64,144) on seed 19 found 2,433 isolated samples after the change.

Broad incident lighting uses derivatives of the carved field. The shader gathers eight corners plus four neighbors per axis. It interpolates differences from their interval centres across tile faces, falling back to a one-sided difference against an uncached homogeneous neighbor. Pigments and finer lighting still evaluate the local detail. All 19 camera paths passed a terrain clearance survey at steps of at most 3.125 cm per axis. Four native ray audits matched across the agave, vault, high and portal locations.

### Crossings

Run `tools/fbm_wild.sh forestbridge play`, `tools/fbm_wild.sh snowgate play` or `tools/fbm_wild.sh seaarch play` to explore the three coastal passages. To export all three continuous flights at 30 frames per second:

```sh
FBM_TOUR=crossings FBM_SIZE=1920x1080 FBM_FRAMES=360 tools/highlands_reel.sh output/highlands-crossings
```

The export samples a fixed clock. Use the interactive viewer or benchmark for frame timing.

### Terrain handoff

The worker prepares immutable density and a private source buffer for the slot map. The render thread copies the map into the live cache only after accepting the matching grid. A discarded prediction cannot overwrite any active slots. Synchronous initial loads and teleports still pay the full preparation cost. A 2.4 km flight on seed 554 at 720p measured 0.03–0.09 ms of foreground preparation across four ordinary handoffs, down from 1.77–5.68 ms. This excludes the GPU copy, expansion and lighting. An experimental wrapping light volume reduced refresh work but gave no consistent frame-time improvement across six flights, so the full lighting pass remains.

The worker copies overlapping runs of control values by row and regenerates alignment-dependent tags. Empty ancestors are tested largest first. A 16³ region certified empty is marked once and its aligned descendants can skip the test. On seed 554 the median for fifteen warm CPU builds fell from 30.19 to 27.25 ms. Density, foundation and slot-map digests agreed for 48 builds across four recipes/seeds, including single-column overlaps, diagonal shifts and teleports. The 1,960 m flight through three refreshes matched a fresh render in geometry, depth and color.

### The shore below the treeline

Try `tools/fbm_wild.sh outcrop play`, `tools/fbm_wild.sh marram play` or `tools/fbm_wild.sh sandbar play`. Wind can be set with `FBM_WIND=11,12`.

The 16 m band from −96 to −80 m includes the sea at −90 m. It uses the same terrain sign checks and sites as the forest. Each accepted site gets a tested attachment point. Rounded blocks extend three or nine native cells into the bank. Dune grasses grow on sheltered sites above the normal wash. All six models have face-connected cells and use the native page atlas, beam checks and shadows. Four stone variants also carry a one-byte Manhattan distance per native cell, capped at ten, adding 1,486,848 bytes in total. The first ocean crossing queries this distance to shade local foam. The rocks do not redirect or reflect the analytical wave field.

Five 640×360 views on seeds 44, 93, 337 and 19 matched 890 CPU rays including 18 mineral and 34 vegetation intersections. On 42-frame 720p routes with wind (9,7), the foam lookup changed median frame time from 24.41 to 24.46 ms at the strand and 24.23 to 24.56 ms at the cove.

### Fragile ledges

Seed 19 had two detached slabs and smaller fragments near (−816, 64, 144). The earlier ceiling only considered the 64 m corners. The new rule inspects the 16 m controls before the five fine octaves are added. A value from −13 through 14 with no face neighbor above 14 is lowered toward −14, within the original negative octave allowance. The neighbor test uses the original controls in one simultaneous pass. At a shared face it only examines directions along that face. A shared edge similarly uses just that edge. This keeps duplicated values independent of which brick computes them.

Across 35 boxes of side 96 m, a half-meter scan found 2,433 detached positive samples before the change and zero afterwards. The survey followed the edges of the simplex lattice and counted components missing the box boundary. Of the original 86,897,559 positive samples, 14,223 changed, including some on connected terrain. This method does not prove global connectivity or eliminate all fragments. For three specific boxes on seed 19 the regression checks every vertex of the last octave. The field is affine on each simplex, so the negative maxima in those boxes rule out even a single native terrain voxel. The matching cliff view passed 298 CPU rays before and after. Four additional views passed 860 rays.

Reproduce the view with `target/release/volume_fbm --highlands --trees --beam 4 --temporal --split auto --wind 9,6 --sun 145,32 --size 1280x720 --seed 19 --eye -809,52,127 --aim -802,64,145 --frames 1 --speed 0 --audit 3101 --out output/ledge.png`.

### Opaque ocean paths

For a ray from above the entire wave envelope, the first wet cell must occur by height −1440 − peak − 1 in native units. After another 4,320 cells of path the bottom weight is at most 0.48 exp(−108), less than half the smallest positive float32. Project this depth onto Y with four cells of slack for discretization and direction rounding. Color-only frames can stop tracing rock there. The first ocean crossing, all visible rock, transmission through shallow water and surface lighting use the same native queries. Underwater cameras, depth captures, statistics and CPU audits keep full traversal. Changing the wave bound or requesting a depth capture invalidates a clipped geometry cache entry.

This comparison exposed a separate bug. A ray can enter a trough on the first cell beyond the oscillator envelope. Exiting without testing that known wet cell reported sky or seabed. The same issue applied to a crest from underwater. The motion script checks a seed 19 ray at pixel (43,25) that previously missed the crossing at step 11,222.

With the crossing fixed, all color digests matched on 270 frames with and without the opaque-path exit at 481×271. The routes included calm water, a stationary shoreline, a storm descent through the surface, a fast streaming flight and two aerial views. The 90-frame Radeon 760M comparison at 720p measured 11.50/14.30 ms median/p95 versus 16.79/18.04 for 2D in level flight, and 16.80/20.13 versus 16.47/17.64 looking down. The two programs render different worlds on matched camera tracks.


### Alpine snow and camera paths

Wind-scoured ribs and cooler snow in sheltered grooves use elongated 3D fields fixed to world coordinates. The material depends on local slope, climate, exposure and stone. Snow on upper branches also depends on sky access. These terms affect the pigment of the actual voxel hit. They do not change terrain geometry.

Headless paths accept `--mid-eye` with `--end-eye` and `--mid-aim` with `--end-aim`. The middle position lies on the curve at half time. Each curve adds 4t(1−t) times the displacement from the straight midpoint to the specified midpoint. Omitting a midpoint preserves linear interpolation on that track. All 26 scripted paths cleared the terrain when sampled at steps of at most half a native cell on each axis.

### Hillside flora

Four flowering forms reuse the game's native flower and grass generators. Each small clump has five shoots linked by creeping stems to the tested root. All clump voxels connect to the anchor through face neighbors. The shader reuses the finest two relief bands to distribute green shoots, straw and soil pigments on the terrain. Bright flowers use the same highlight response as sunlit rock.

For close views, run `tools/fbm_wild.sh lupines play`, `tools/fbm_wild.sh poppies play` or `tools/fbm_wild.sh meadow play`. The four sampled views matched 768 CPU rays including 120 plant intersections.

### Underground lighting

Calcite bands follow sheltered bedding and mineral stains in the rock. Hanging deposits use the top of their native voxel model for contact shading. Directional near-field fill and a cool tint near sea level help show the fluting in the stone. The camera adapts to a dark chamber using the existing sky and lateral opening probes at the eye. This is a shading approximation. It does not simulate bounced light transport or adapt over time.

The seven Habitats paths cleared a terrain scan at half-cell steps per axis. The scan checks rock. Watch the rendered paths as well to check vegetation clearance.

### Submerged visibility

A color-only ray can stop searching for terrain after 8,200 native cells if the entire first 8,192 cells (512 m) stay below the lowest possible trough. Four vertical cells cover direction rounding and the eye cell. The slowest underwater extinction coefficient is 0.003 per cell. Even a background value of 16 contributes less than 3.5e-10 at that distance, below half an f32 step at the blue asymptote 0.097. Green and red decay faster. The final RGB8 result is unchanged. Surface crossings remain exact, and depth captures still query all six kilometres.

Ten 45-frame tracks produced the same frame color hashes with both underwater exits disabled and enabled. They included a dive, a submerged turn, calm and stormy seas and a stationary underwater camera. For repeatable tests `swim`, `surface`, `sandbar` and `outcrop` bench mode follows a fixed track at 30 simulation steps per second. The default downward gaze on the sandbar previously flew into the ground.

```sh
FBM_FRAMES=135 FBM_WIND=12,15 tools/fbm_wild.sh swim bench
```

The 720p swim median on the Radeon 760M went from 28.96 to 25.55 ms in the shader comparison. The release binary measured 25.87 ms on this route and 16.81 ms looking up through the waves.

### Seabed light

Run `FBM_WIND=10,13 tools/fbm_wild.sh shallows play` to look down through shallow water. The shader back-projects the voxel toward the sun through a level interface with a relative index of 0.75. The determinant of a local footprint estimate controls how much direct light reaches the sand. The curvature estimate uses the four short wave phases and periodic harmonics for smaller ripples. This is an approximation to light focusing. Those harmonics only affect lighting, and the integer wave surface stays unchanged. Beach shell and gravel colors use existing material fields.

### Seagrass

Two submerged plant forms grow from the same face-connected root system. The survey uses a solid native cell in the open coastal layer, from 96 m below datum to just over 92 m below datum. Mean sea level is 90 m below datum. The deepest model placement cannot conflict with an embedded rock because rock origins start at cell 54 in this layer, and these roots stop at cell 51. The geometry stays fixed while underwater light moves over it. An eight-view sample matched all 600 native CPU rays, including 81 plant hits. The Submerged tour dives from above the bay, crosses a pair of plant beds and rises back into sunlight.

### Empty-space checks while turning

The beam pass only accepts slabs spanning at most two 64 m tiles on each axis. It reads the eight possible air tags together, repeating a valid tile along axes without a split. The high bit denoting potential crowns cannot prove empty space. If any tag needs a closer check, one bit per split dimension enumerates each distinct tile in X, Z, Y order. The original rock and canopy tests still decide the result.

During three 80-frame turns at 720p, mean GPU time in this pass fell from 4.52 to 2.94 ms above seed 19, 3.33 to 2.18 ms at the skybridge and 3.91 to 2.61 ms in the forest. The final images matched. A 641×361 flight with three terrain refreshes also matched the fresh endpoint in geometry, depth and color. All five archived Wild frames matched, plus 860 sampled native rays across four Highlands views.

### Crossing seas

In `FBM_WIND=20,26 FBM_CLOUDS=.77 tools/fbm_wild.sh bridge play`, the old foam mask traced a white lattice across the inlet. Turning off the deep-water breaker contribution alone removed it. The new mask uses the signed forward slope along the wind, crest height and local gust structure. The separate swash and rock contact terms stay intact. Three wind settings matched 645 sampled native rays, including 71 ocean crossings.

### Wind-sheared storm bands

```sh
FBM_TIME=7 FBM_WIND=20,26 FBM_CLOUDS=.83 tools/fbm_wild.sh flutes play
```

Above 57% cover, the shader progressively adds dark banks to clouds, sunlight occlusion and reflections. Two moving phases u and v define a density (1 + cos u)(1 + cos v)/4. A vertical shear inclines the rain bands with the wind. Each phase is affine along a camera ray. The four oscillatory terms integrate to cos(midpoint phase) times sinc(half the phase change), with the small-angle limit near zero. The path ends at the first visible surface, the cloud plane or the view limit. This models atmospheric light attenuation and scattering only.

A float32 check against 96-point quadrature on 65,536 paths found a maximum mean-density error below 0.00000155. At 720p, the change in median frame time on the bridge, skybridge and outcrop at 83% cover was +0.45, +0.32 and −0.08 ms. The high and level tracks at 45% cover reproduced their reference frames.

### Conifer silhouettes

Three more native crowns grow in whorls from a tapered trunk. A tall pine, a longer spruce skirt and a shorter bent fir share the face-connected brush with the coastal plants. Cold exposed tips collect more snow. Rays outside a plant's bounds that point away from any separating plane skip that instance only until the next site wall.

The four forest audits matched 860 sampled CPU rays including 233 plant hits. Of those hits 85 reached crowns across a 64 m tile boundary. The original five Wild captures still matched. In the preliminary 720p comparison the denser tree forms added about 1.5 ms per frame at the snow line and in the ravine. The direction check recovered roughly 0.7–1.2 ms there, with run-to-run variation.

### Broadleaf crowns

Aspen, alder and shrub sprays follow a short stem out of an existing leaf, then fork into four connected fans at different heights. The atlas grows by 1,066,240 bytes across the whole scene. The original cells win overlapping writes. Changes in median frame time were within 0.22 ms on the snow line, ravine, forest and high flights on this machine.

### Streaming on the Passage route

During brick expansion the GPU collects up to 64 candidate planting cells in workgroup memory and assigns one invocation per quadrant. A group of 125 lanes strides over the list until every candidate has been processed. The existing root search and bit representation stay the same. Bitwise OR makes the output independent of append order.

At every 16 m control point, the 16 m octave contributes a single vertex. For the 32 m octave each fractional coordinate is zero or one half. The simplex interpolation therefore has at most two nonzero weights, between the lower vertex and the vertex offset by the three parity bits. When all bits vanish the endpoints coincide. In 16 m density units the combined contribution is the sum of the three integer samples, including the repeated vertex.

In a timestamped 480-frame run of Passage at 960×540 on the Radeon 760M, mean GPU expansion across 11 terrain refreshes fell from 2.456 ms to 1.743 ms with parallel roots and to 1.596 ms with both changes. These numbers cover the expansion kernel alone. The end image matched, as did hashes of the full cache at 12 Highlands and 8 Wild snapshots across four seeds. A separate experiment moving old lighting through the retired slot table cost more than rebuilding it and was discarded.

### Matched banked camera tracks

Run `python3 tools/compare_highlands.py output/turns --turns` after building both release viewers. Both now call the same Rust camera function for 98 poses, advance horizontally at 10 m/s and time frames 8 through 97. The two extra tracks turn 38 degrees with up to 19 degrees of bank. For custom headless comparisons use `--turn DEGREES` with `--fps 30` in the volume viewer. This selects horizontal travel along the initial heading, even with a downward pitch. Regular headless flight keeps the original speed along the view direction. The earlier comparison started the 3D run six poses later to align the measured frames, so its final weather time was 0.2 s earlier.

First four-track run on the Radeon 760M, 720p, 90 measured frames each. Different landscapes and readbacks remain as described above.

| Track | Column median / p95 ms | Volume median / p95 ms |
| --- | --- | --- |
| Level | 16.73 / 17.84 | 12.29 / 13.62 |
| High | 16.48 / 17.44 | 16.94 / 18.96 |
| Bank | 14.14 / 17.00 | 14.87 / 16.05 |
| High sweep | 17.89 / 20.94 | 21.57 / 23.05 |

### One-bounce reflections

Use `--reflections` with `--highlands --wind X,Z`, or set `FBM_REFLECTIONS=1` in either launcher. This is optional. Channels follows the sandstone bridge, narrow gorge, cove, keyhole, flooded cavern and headland. Set the flag to zero for the same tour with the usual sky and shore lighting.

The primary pass leaves a token in each unfinished water pixel. The token stores the wave crossing's axis and its exact integer count on that axis. The second pass uses the same integer crossing rule to reconstruct the full cell. Saving the original axis also preserves floating-point distance at ties. In diagnostic runs the shader repeats the surface walk to check the cell, crossing count and distance. An unresolved reflected ray or a failed check marks the pixel unresolved.

The second ray starts at that first wet cell. It follows the wave normal through the same rock, plants and shading as a primary ray. Its path plus the camera-to-water distance stays inside the 6 km coverage radius. At the limit the reflected light approaches sky radiance through haze. Facets angled into the water use a local color estimate for adjacent waves. There is no recursive wave reflection or second atmospheric mist integration. Underwater views keep their original transmission and internal reflection model.

On Radeon 760M with wind (4, 6) and 60 moving frames per track at 720p, the separate water pass saved 1.8–3.9 ms median against the first implementation. Reflections still have a substantial cost.

| View | Standard median / p95 ms | Reflections median / p95 ms |
| --- | --- | --- |
| Sandstone | 19.59 / 21.20 | 25.41 / 26.34 |
| Narrows | 17.28 / 19.23 | 22.23 / 23.55 |
| Headland | 23.03 / 24.34 | 33.83 / 35.39 |
| Level | 11.45 / 14.51 | 16.83 / 18.37 |
| High | 16.62 / 20.36 | 21.43 / 23.76 |

Six native first-hit checks matched 1,290 CPU rays including 451 water crossings. The CPU check covers primary rays. GPU diagnostic comparisons cover the deferred water entry. A separate 641×361 sandstone check compared the final color and geometry digests across single-pass, fixed-split and temporal automatic scheduling.

### Meadow and woodland survey

Highlands now uses 45 native models. Individual flower patches combine the game's grass and wildflower recipes, varying stem heights and adding a second species. Three flowering shrub recipes occupy a subset of wide sites on moderately dry, open slopes. The plant code shares a height range with the palm family. A disjoint site hash selects between them. The CPU ray check uses the same rule. Both direct visibility and sun occlusion can read the root and the layer below from one packed word when the current layer is odd.

With wind, clouds, trees and no secondary reflections, the 720p comparison used eight warmup frames and 90 measured frames on each track. These are wall times on one Radeon 760M. The cameras match across the two viewers, but the worlds, features and readback paths differ. The percentages compare median time per frame.

| Track | Column median / p95 ms | Volume median / p95 ms | Change |
| --- | --- | --- | --- |
| Level | 16.74 / 17.92 | 11.62 / 13.85 | −30.6% |
| High | 16.51 / 17.44 | 16.88 / 19.01 | +2.2% |
| Bank | 14.22 / 16.51 | 14.73 / 16.11 | +3.7% |
| High sweep | 17.76 / 20.94 | 21.59 / 23.09 | +21.5% |

Heavy foliage and sweeping views still cost more than the straight level track. In separate 54-frame 720p turns, the forest and hillside near a meadow took 25.96 and 28.91 ms median. A slower translation can repeat camera cells and make the median look much faster, which is why close-up benchmarks rotate. Broader predicted ray bundles, immediate exits from fully shaded probes and a camera-wide empty cube produced mixed or negative timing changes and were left out.

Across the 2,400-frame Passage route at 720p on the same laptop, excluding the first two frames, the median was 20.56 ms, p95 was 28.72 ms and the slowest frame took 36.72 ms. The flight crossed 11 grid replacements. Foreground preparation at those handoffs took 0.06 to 5.24 ms. The film export uses a fixed simulation clock and is separate from these measurements.

With the new atlas and paired reads, all 2,795 sampled first hits matched the CPU reference across seven land scenes and six scenes with reflections. The CPU check covers the primary rays. The five older Wild reference images still matched byte for byte. A 1,960 m flight with three grid replacements matched a fresh render at the same endpoint in geometry, depth and color.
