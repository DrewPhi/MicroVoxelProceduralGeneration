# Earth · experimental flyovers

From the frontier directory, build the release launcher and start a fresh seed.

```bash
cargo build --release --locked -p frontier-tools --bin frontier
./tools/play_earth.sh fjord
./tools/play_earth.sh
./tools/play_earth.sh --seed 452910505
```

Choose a starting view by name. These are camera and light presets on ordinary seeds.
The following six links show the initial 6.8 captures at 1280 × 720.
For the additional [climate views](https://drewphi.github.io/microvoxel-gallery/climates.html),
run `./tools/play_earth.sh` with `taiga`, `desert`, `rainforest`, `savanna`,
`tundra` or `marsh`.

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

## Ecology iteration

The first Earth revision is preserved at 76d3956. This revision uses the
same opt-in launcher. Changing the world generator can change the ground
below an existing camera. Recheck clearance when reusing a survey.

The heat and moisture bands now influence dry sand crests and low, wet
coastal depressions in the underlying 3D rock field. These shapes are
analytical. No sand transport or freshwater flow is simulated by this step.
The 512 m climate samples include marine moderation, a warm interior
evaporation term and windward uplift. Root placement responds to a stand
field that also darkens the forest floor. The canopy generator adds a
low spreading umbrella form and a tall humid evergreen. Tree positions
can move further toward the edges of their 8 m sites. These cells still
bound crown extent, so some regular spacing remains.

The Earth shader uses local moisture, available clearance and temperature
to approximate sediment and water colour. It also varies shore materials,
vegetation colour and atmospheric haze. These are optical changes only.
The existing wave and buoyancy models remain in use.

### Repeating the measurements

The [reference manifest](reference/earth68/regions.csv) lists 186 selected
photographs in 30 search regions, with page URLs and local file hashes.
The images themselves are local to the development machine under
`reference/earth68/photos/`. The geographic names describe search groups.
They are not verified coordinates. The original 18-photo pilot is separate.

Run from the frontier directory with the release launcher built.

```bash
python3 tools/flyover.py output/engine/ecology --earth --seed 68 --count 84 --per-seed 1
OPENBLAS_NUM_THREADS=1 python3 tools/earth_probe.py output/engine/ecology reference/earth68/regions.csv
PYTHONPATH=tools python3 - <<'PY' >output/engine/locations.txt
from flyover import random_views
for slot, attempt, request in random_views(69, 1600, 1, False):
    if attempt == 0:
        print(*request[:3])
PY
FRONTIER_EARTH=1 cargo run --release --locked -p frontier-world --example climate_survey <output/engine/locations.txt
```

The location survey estimates climate at the ground under the camera.
The labels group conditions for inspection. They do not assign a biome
to a whole frame or prove the presence of any species. Slopes, exposure,
soil, local noise and altitude all affect the actual visible vegetation.
Use a separate sample for deliberately selected climate extremes.

The 1,600 diagnostic positions in the latest run included 305 marine sites.
Of the remaining sites, 338 were potentially alpine, 214 tundra, 142 cold
desert, 118 hot desert, 114 boreal, 94 temperate forest, 59 open woodland,
52 grassland, 49 rainforest, 40 seasonal forest, 36 savanna, 29 cold steppe
and 10 wetland. The 39 targeted cameras were chosen before the final
lowland edits. The location under a camera can change between revisions.

For a second panel, save the previous launcher before rebuilding and pass
its path explicitly. The script records the hash of the binary actually used.

```bash
python3 tools/flyover.py output/engine/first --binary output/engine/survey68/beforebio --seed 703 --earth --count 48 --per-seed 1
python3 tools/flyover.py output/engine/second --replay output/engine/first/frames.jsonl
```

### Expanded classifier results

The same four-unit MLP and five grouped folds used the new 186-photo set
for each row. All 84 world cameras used the same absolute poses. Each
location group and game seed has equal weight within its class.

| Revision | RGB balanced accuracy | Blurred grayscale |
| --- | ---: | ---: |
| Initial Earth | 78.76% | 70.79% |
| Climate, species and shore materials | 78.07% | 74.22% |
| Root distribution, sand and lowlands | 78.24% | 72.28% |
| Fuller crowns, soil and aerial light | 70.89% | 67.90% |

A lower value toward chance indicates less separation under this diagnostic.
The classifier can exploit camera framing, lighting or compression. Reusing
these views to guide changes makes them development data. The second panel
checks generalization to new game seeds only. It uses the same photographs
and refits the classifier with grouped cross-validation.

On the 48 additional seeds, the initial Earth build scored 80.70% RGB and
72.41% grayscale. The last pass scored 71.45% and 66.85%. All 48 camera
positions and directions matched. The 84-view batch took 43.04 s, compared
with 42.99 s initially. The twelve legacy control JPEGs remained identical.
The ground envelope and gameplay point probes agreed in all 4,116 sampled
columns in the revised world.

| View | First Earth median ms | Latest median ms | Latest p95 ms |
| --- | ---: | ---: | ---: |
| Fjord | 8.10 | 8.76 | 9.75 |
| Forest | 7.62 | 7.22 | 9.16 |
| Divide | 4.73 | 5.05 | 5.97 |
| Plains | 7.23 | 8.64 | 10.64 |

Same short stationary protocol and default sun as above. Frame times
include presentation. The most visible remaining limitations are regularly
spaced trees, sparse tropical crowns, similar horizons, and wet ground
without a complete floodplain or watershed simulation.

## Wildlands iteration

The comparison baseline for this pass is commit 5b10ce3. New views remain
inside the opt-in Earth generator. The original Highlands defaults are unchanged.

### Visual references

These are examples from the separate 52-image review set. They were used
to judge composition and form. They are excluded from the fixed classifier
panel. No photograph or plant model is sampled by the game.

- [Denali](https://www.mensjournal.com/travel/how-to-see-denali-alaska)
  and [Cairngorms heather](https://cairngorms.co.uk/news/its-a-cairngorms-winner)
  informed the mixture of rusty shrubs, pale sedges and flowering heath.
- [Lake Elsinore from the air](https://www.photopilot.com/blog/lake-elsinore-super-bloom-from-above/)
  and [California wildflowers](https://www.grahamowengallery.com/photography/Flowers/california_wild_flowers_6.html)
  inspired branching bands of bloom with open ground between them.
- [Patagonian rock towers](https://www.planetmountain.com/en/photos/74903)
  informed the narrow spines and cross-cutting saddles in resistant belts.
- [Icelandic channels](https://androloria.com/blogandroloria/2022/12/27/aerial-photography-in-iceland)
  inspired the lowland bars and uneven channel widths.
- [Amazonian canopy](https://www.joemichael.co.nz/the-majestic-samauma)
  informed the tall evergreen form and vegetation under its crown.

### How to interpret the results

The density changes operate on the existing 3D control knots. Fracture
strength varies by region and joint fields change with depth. A valley
can split and rejoin around an exposed bar. The sea fills cuts below
sea level. These branches do not route upstream runoff or transport sediment.

Flower colonies grow from connected roots and stems into leaf voxels.
Four procedural forms reuse the existing small plant slots. Ground pigment
also represents patches of low plants between those colonies. It responds
to moisture, exposure and openings in the local tree cover. Both layers
are active at every distance. Autumn colours are spatial variation, with
no seasonal clock. The atmosphere uses more valley mist under humid cloud.

### Fly and compare

[Highlights](https://drewphi.github.io/microvoxel-gallery/wild.html) ·
[29 camera pairs](https://drewphi.github.io/microvoxel-gallery/wild-pairs.html) ·
[84 fixed views](https://drewphi.github.io/microvoxel-gallery/wild-survey.html)

Run `./tools/play_earth.sh bloom` or substitute `autumn`, `scarlet`,
`heather`, `poppy`, `lupine`, `spires`, `needles`, `ravine`, `basin`,
`channels` or `canopy`. The highlights were selected deliberately.
The gallery sliders include 17 original comparison views and 12 additional
locations chosen after looking at the survey.

### Measurements

At each of the same 1,600 positions used in the ecology survey, sample
ground height 128 m to either side along X and Z. For each axis take the
absolute value of the two neighbouring heights summed minus twice the
centre height. Average these two values. This second difference measures
abrupt height changes in metres. Group sites by their original elevation.

| Elevation in m | Sites | Previous median | New median |
| --- | ---: | ---: | ---: |
| 0–90 | 257 | 6.50 | 7.81 |
| 90–350 | 638 | 12.42 | 12.95 |
| 350–600 | 228 | 31.69 | 44.87 |
| Above 600 | 172 | 51.31 | 65.76 |

The separate 84-region test verified gameplay material on both sides of
4,116 rock surfaces. Twelve legacy captures were byte identical. The 84
fixed cameras took 43.79 s. The original 84 and second 48 camera panels
retained the same seeds, positions and directions across this change.

| Panel | Previous RGB | Wildlands RGB | Previous gray | Wildlands gray |
| --- | ---: | ---: | ---: | ---: |
| 84 | 70.89% | 70.91% | 67.90% | 67.72% |
| 48 | 71.45% | 70.34% | 66.85% | 66.01% |

The unchanged classifier and 186 photographs show little movement. Both
sets of game images have now been inspected during development.

| View | Ecology median ms | Wildlands median ms | Wildlands p95 ms |
| --- | ---: | ---: | ---: |
| Fjord | 8.76 | 9.70 | 10.18 |
| Forest | 7.22 | 7.39 | 8.53 |
| Divide | 5.05 | 4.86 | 5.86 |
| Plains | 8.64 | 8.25 | 10.08 |

The same stationary protocol includes presentation and changing scene
content. These timings do not cover streaming or destruction.
