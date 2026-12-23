# Earth · experimental flyovers

From the frontier directory, build the release launcher and start a fresh seed.

```bash
cargo build --release --locked -p frontier-tools --bin frontier
./tools/play_earth.sh fjord
./tools/play_earth.sh
./tools/play_earth.sh --seed 452910505
```

Choose a starting view by name. These are camera and light presets on ordinary seeds.
The links open game captures at 1280 × 720.

[fjord](reference/earth68/fjord.jpg) · [divide](reference/earth68/divide.jpg) ·
[estuary](reference/earth68/estuary.jpg) · [plains](reference/earth68/plains.jpg) ·
[canyon](reference/earth68/canyon.jpg) · [forest](reference/earth68/forest.jpg)

This is an unsaved preview. It selects a process-wide generator at startup.
Do not set FRONTIER_EARTH globally or reuse saves from the other generator.
The original Highlands launcher, Studio and the authored projects retain
their existing defaults. Earth uses the same 6.25 cm cells, 6 km range and
exact volume traversal. Regional data is evaluated in world coordinates.

## What determines the view

* The [volume source](world/src/volume_fbm.rs) adds the
  [Earth controls](world/src/earth.rs) to the 64 m knots. A seed rotates the
  folding axes. Three-dimensional shelf, belt and fracture fields change
  local relief, slope and variation with depth. All fine octaves, the
  conservative unresolved tail, support stencil and density queries remain
  in the original representation. Vertical profiles can cross rock repeatedly.
* A warped trough field cuts high valleys and widens in low coastal terrain.
  The sea occupies low cuts. These are analytical formations. The game
  still generates a separate local watershed and spring when it finds a
  suitable spawn. There is no planet-wide hydrology or time-stepped erosion.
* Climate samples the regional uplift field upwind at four distances on the
  same 512 m climate lattice consumed by plant placement and shading. This
  is a climate proxy. It does not run a live weather simulation per seed.
* Moisture, warmth, altitude and a site hash select growth forms. The
  [broadleaf generator](renderer/src/bin/volume_fbm/canopy.rs) grows a
  curved stem, primary branches, secondary forks and leaf clusters.
  For bounded memory these are a finite set of procedural crowns in the
  existing voxel atlas. Individual sites reuse rotated and reflected forms.
  The game reads the same voxels for tree collisions and destruction.
* Seasonal snow, surface pigments, litter, rock beds and treeline are
  procedural visual responses. Snow pigment is not accumulated snow mass.

## Repeat the survey

```bash
python3 tools/flyover.py output/engine/earth --earth --count 84 --per-seed 1
python3 tools/flyover.py output/engine/classic --no-earth --replay output/engine/earth/frames.jsonl
python3 tools/survey_review.py output/engine/earth output/engine/classic
```

Select a new destination for each run. Replay normally inherits the source
generator. Explicit flags override that choice. Large terrain changes can
bury a camera. Replay records those cases instead of moving it. For
comparisons between distant versions, take independent clearance surveys
and use the higher of the two camera altitudes for both images.

The optional CPU sampler accepts one space-separated seed, X and Z in
meters per line. Run it once with FRONTIER_EARTH=0 and once with
FRONTIER_EARTH=1. It checks the cells on both sides of each sampled rock
surface and reports approximate local relief.

```bash
echo '452910505 -36095 17435' | FRONTIER_EARTH=1 cargo run --release --locked -p frontier-world --example relief
```

## First comparison

[Three camera pairs at the same lighting](reference/earth68/comparison.jpg)

Survey seed 68, one camera per world, 84 worlds. All 84 passed image checks
in 43 seconds at 640 × 360, including some open ocean. Seventeen selected
pairs were also inspected at 1280 × 720 with both cameras at the higher
of the two flight altitudes. Twelve original control JPEGs were byte identical
with the experiment disabled.

Each region was sampled on a 7 × 7 grid with 500 m spacing. After clamping
submerged heights to sea level, the difference between the 45th and 5th
ordered heights measured local relief. Median relief fell from 383 to 320 m.
The count below 125 m with at least 40 dry samples rose from zero to eight.
Regions above 400 m went from 33 to 35. Six Earth regions had four or fewer
dry samples. All 4,116 surface checks passed in each world.

The small diagnostic used 18 real photographs from six groups. RGB balanced
accuracy went from 63.9% to 50.8%, blurred grayscale from 37.1% to 48.6%.
Both are nearer chance. With so few independent photographs and variable
folds this cannot establish photorealism. The two surveys use the same seed
and horizontal coordinates but adapt altitude to the terrain.

### Frame intervals in milliseconds

Radeon 760M, Vulkan, 1280 × 720, native detail, 6 km, uncapped. Each stationary
game run used 30 warmup frames and 119 measured intervals including presentation.
Both worlds used the same camera and default sun, even for views whose launcher
presets use a lower sun. Scene content differs. This does not isolate GPU cost
or test fast streaming.

| View | Highlands median | Earth median | Highlands p95 | Earth p95 |
| --- | ---: | ---: | ---: | ---: |
| Fjord | 6.55 | 8.10 | 7.76 | 10.06 |
| Forest | 6.39 | 7.62 | 6.83 | 9.24 |
| Divide | 6.11 | 4.73 | 6.59 | 5.73 |
| Plains | 6.48 | 7.23 | 6.90 | 9.17 |
