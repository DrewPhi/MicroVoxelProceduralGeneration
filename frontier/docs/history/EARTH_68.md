> **Historical record.** For 6.8 development follow the [current guides](../../DOCUMENTATION.md). Commands and priorities below belong to this snapshot.

# Earth · experimental flyovers

See the [engine principles](../../MICROVOXEL_PRINCIPLES.md), the
[6.8 overhaul findings](OVERHAUL_68.md) and the [evaluation guide](../../EVALUATION.md).

From `frontier/`, build the local launcher and start a fresh seed.

```bash
./eval quick launcher
./tools/play_earth.sh fjord
./tools/play_earth.sh
./tools/play_earth.sh --seed 452910505
```

Local 6 km Earth play defaults to Adaptive sampling and integrated meadow
lighting in desktop downloads, command-line play and development builds.
For the native control use
`FRONTIER_SAMPLING=native ./tools/play_earth.sh --seed 452910505`.
An explicit sampling mode also needs `FRONTIER_EVAL_MEADOW=1` to enable the
meadow filter. `./eval quick launcher --shaders` reloads local shader
files during development. The ordinary build embeds those same sources.
Both builds share the same executable path.

## Checkpoints and water

Wildlife expeditions autosave on normal exit unless started with `--fresh`.
Other Earth presets start fresh. On land, press **F5** to save
your position, edits, loose pieces and local water in `output/earth-play/`.
Relaunch the same seed and spring layout, then press **F9** to restore.
If a bomb is armed or a blast is still cutting, wait for it to finish
and press **F5** again. See [building and checkpoints](../../COLLISIONS_68.md).

Try `./tools/play_earth.sh waterfall --seed 44`. Click to capture the
cursor, fly down to the pool and press **F** to walk. In deep water
use **Space** to rise and **Ctrl** to dive.
For open sea, replace `waterfall` with `ship`, `rowboat` or `jetski`.
The ship and rowboat have separate saves. The jet ski has none.
See [watercraft controls and saves](../../WATER_68.md).

## Wildlife

`./tools/play_earth.sh companions` starts in the dunes near a fox and a
sun conure. `./tools/play_earth.sh koi` starts just below the ocean
surface with a swimming koi. The desktop menu has a **Wildlife**
option with an **Animals** menu and a [creature designer](../CREATURE_DESIGN.md).
Choose **Wildlife → Design**, enter `newt` and press **Go** for a group of
three grazing animals. Reopen the same seed and exported design to resume.
Try
`./tools/play_earth.sh wildlife` for all five walking rigs and a conure
or `./tools/play_earth.sh pack` for up to 16 foxes and a conure.
Use `./tools/play_earth.sh burrow` to watch a meerkat excavate one
surveyed dune. It can be interrupted by contact or a change to the site.
The `beetle`, `kingfisher` and `trout` presets load the
[JSON examples](../../creatures/BLUEPRINTS.md) embedded in the engine.
Drop a local model file into the launcher to use an edited copy.
The [public player](https://drewphi.github.io/microvoxel-gallery/creatures/physics/)
has model downloads and footage captured in Earth.

Click to capture the pointer. With no vehicle active, press **F2**
to select an animal, then use the arrows to steer. Use **Page Up**
and **Page Down** to climb or dive. Aim at the top of a solid cell
within 32 m and press **F3** to send a walker there. The amber marker
tracks your selection. The purple marker shows the goal. Press **F1**
to let the animal move on its own. The burrow preset reserves its
meerkat for the digging task.

For another location, set
`FRONTIER_CONURE=1`, `FRONTIER_FOX=1` or `FRONTIER_KOI=1` before the
launch command. The fox needs open dry ground and the fish needs
enough water near the camera. The surface obscures the fish from above.

For a custom group, use `FRONTIER_WALKERS=deer,meerkat,deer,humanoid ./tools/play_earth.sh companions`.
Each entry gets a persistent ID. A missing spawn site leaves that slot
vacant. Wildlife presets in the same world share one save slot. The
saved roster takes priority when you restore with **F9**.
Manual checkpoints include actuator damage, detached limbs, motion and
steering. Worlds without creatures still use the old file layout.

For interactive obstacle courses and flight or swimming trials, see the
[motion lab and filmed examples](../../creatures/README.md#physics-studies).

## Throwable bombs

Run `./tools/play_earth.sh bomb` for a fresh random Earth near the
ground. Add a positive whole-number strength, as in `./tools/play_earth.sh bomb 250`.
The engine accepts positive unsigned 64-bit values with no gameplay cap.
Use `./tools/play_earth.sh bomb 25 --seed 44` to repeat a seed.
Click to capture the cursor, aim and press **G** to throw. Press **G**
again to detonate early. Otherwise the bomb explodes after three seconds
or 0.85 seconds after striking a solid surface, whichever comes first.

Strength multiplies the spherical volume. The default radius is 20 cells
(1.25 m). At 25× the radius is about 3.66 m. The actual number of cells
removed depends on how much of the sphere contains terrain or vegetation.
Large blasts process in batches, beginning at the impact point. The next
bomb becomes available once the flash and all batches finish. Very large
values can stall the game, take impractically long or exhaust memory
as terrain edits accumulate.

In the unreleased checkout, a bomb slows and sinks in still water.
The blast cuts standing terrain, placed blocks and plants. It skips water
cells and triggers a support check. A bomb can stick to a moving piece
and strike it once on detonation, possibly breaking it. Nearby loose
pieces and vehicles receive no radial blast.

## Caves, caverns and ravines

```bash
./tools/play_earth.sh cave
./tools/play_earth.sh arch
./tools/play_earth.sh cave --seed 44
./tools/play_earth.sh cavern --seed 44
./tools/play_earth.sh ravine --seed 44
```

With the same seed, `cave` looks in through an entrance and `cavern`
looks out from under its roof. Try `arch` for a straight flight through a
ridge. It seeks open sky at both ends and checks five parallel rays
through the rock, one on centre and four offset by two metres.
`ravine` looks along a low reach between steep banks. Omit the seed to
try another world. The previous fixed ravine camera is available as
`gorge`.

The launcher builds a small Rust scout on first use. For an arch it
first ranks regions by variation in the existing rock altitude bound.
All four modes inspect the 3D field in up to 72 regions, check the
approach against native rock and place the camera in flight mode.
The search can miss suitable places.
If no through route is found, try `cave` on the same seed.
Its visibility checks apply to rock. They do not guarantee headroom for a
player or exclude plants. A named view never alters the seed or terrain.

The same bending fracture systems that separate karst towers can now
open up along two inclined soluble beds. Their spacing depends on local
uplift and strain. Crossings favour higher vaults. Erosion weakens as
the rock cover increases. Side valleys expose some tubes, while others
remain entirely buried. In warm, seasonally dry sedimentary beds, gullies
fork along joints and widen in weaker layers. These are procedural
erosion rules evaluated in the 3D density field. They do not run a
groundwater or flash flood simulation.

For a repeatable flight through the high window in the survey, start
here and fly straight ahead. These are camera coordinates only.

```bash
./tools/play_earth.sh --seed 1720973128 --eye -16978,1818,-17024 --target -17098,1818,-17024 --sun-azimuth 339 --sun-elevation 21
```

### Surveying another set of worlds

The section tool accepts one row of `seed x z` per region. Coordinates
are 64 m units. For the repeatable 48-region survey used in this revision,
run the following from the frontier directory.

```bash
rustc -O --edition 2021 tools/earth_sections.rs -o target/release/earth_sections
python3 - <<'PY' > target/earth-centres.txt
import random
rng = random.Random(79078056125)
for _ in range(48):
    print(rng.getrandbits(32), rng.randint(-1380, 1380), rng.randint(-1380, 1380))
PY
target/release/earth_sections 64 < target/earth-centres.txt > target/earth-sections.bin
python3 tools/earth_passages.py target/earth-sections.bin
```

Each 4.096 km square contains 4,096 columns. At 64 m spacing between
26 m and 3,162 m elevation, the survey follows face-connected air
controls at or below −48 signed density. It counts columns with an
overhead rock control of at least +48 and a route through that air to
a column clear to the top of the sample. The count rose from 20 columns
in 5 regions to 764 in 21 across the same 196,608 columns. Those counts
measure the prevalence of large openings. A single cave may cover many
columns. Narrow tunnels can fall between samples.

## Relief, coast and climate revision

Try `horn` for the snow divide, `arete` to fly along its crest, `cliffs`
for a drowned valley and `estuary` for a branching tidal inlet. For a
closer view try `flowers`, `glade`, `understory` or `treetops`. The launch
names select a seed, eye, aim and sunlight. No terrain code reads these
names. To see the wider mountain panorama use the existing long range
option with `./tools/play_earth.sh horn --capture-far 24000`.

The same seed can give different relief and habitats after this revision.
The pictures and surveys linked in older sections record earlier versions.
The standard game and saved Highlands worlds remain separate.

* Broad air masses establish a growing season across several ranges.
  Upwind water supplies humidity, mountain barriers reduce it and local
  drainage modifies what reaches the roots. The climate map shows
  potential habitat. Actual cover also depends on the exposed rock,
  grade, snow and plant placement.
* Tilted folds produce a short steep face and a longer back slope. Glacial
  bowls cut into divides from competing directions. In drier provinces
  differential erosion exposes beds of varying resistance. Fractures
  and local runoff steer small side valleys.
* Sediment builds banks outside the active bed. Access to a downstream
  submerged receiver controls tidal widening. The drainage graph sees
  a bounded neighbourhood. A low flooded basin can still be isolated
  from the sea. An inland channel need not carry live water.

### Follow a spring

`./tools/play_earth.sh waterfall --seed 44` visits a local stream. For the
original view of the outlet, use `./tools/play_earth.sh spillway` on seed 12.
To restore an older waterfall checkpoint in the local build, run
`./tools/play_earth.sh spillway --seed 44` with your original seed
in place of 44, then press **F9**.

The tour surveys wet terrain for a ledge with both a low rim and
lower ground downstream. Two headwaters, two pools and their spillways
feed the lip on seed 12. The search follows native rock columns, with
a cost for cutting, filling and turning. A channel must
descend or stay level. Its wet layers overlap through every step.

Local beds and standing water use native edits with a current field.
The existing live solver handles the falling jet. Unsupported banks,
excessive carving or a lack of downhill terrain can leave a closed
pool. Tree and undergrowth removal count towards the excavation limit,
so adding flora can change the selected location. This change affects
the local waterfall tour only. It does not
simulate discharge across the whole atlas.

### What changed across the atlas

The paired atlas uses 32 fixed squares of 32 km per side. Each pair
samples the same 321 × 321 positions at 100 m spacing, including ocean.
Land slope is the angle of the gradient of the upper surface at this
spacing. This survey measures broad relief and misses small cliffs.

| Measure | Before | Revised |
|---|---:|---:|
| Land share | 81.17% | 76.51% |
| Land below 5° | 57.3% | 48.6% |
| Land steeper than 30° | 8.7% | 9.0% |
| Regions with both hot desert and low tundra | 27 | 4 |
| Regions with both hot desert and rainforest | 27 | 14 |
| Mean potential zones per region, including sea | 13.59 | 9.88 |

All 14 classes occur across the sample. The regional counts flag abrupt
climate combinations, even when only one sample belongs to a class.
They do not measure how often two classes share a boundary.

To compare against a previous 50 m atlas, use fresh output directories.
These commands expect a built `climate_survey` example and two game
binaries. The camera finder uses relief from both surveys to avoid
placing a camera inside a cliff. Its subjects are selected for interest.

```bash
python3 tools/earth_change.py output/revision/maps --atlas output/random-atlas --paired output/revision/oldmaps
python3 tools/earth_scenery.py output/revision/maps output/revision/routes --per-type 4
python3 tools/flyover.py output/revision/before --binary "$OLD_GAME" --replay output/revision/routes/frames.jsonl --keep-similar
python3 tools/flyover.py output/revision/after --replay output/revision/routes/frames.jsonl --keep-similar
```

## Earlier regional surveys

Start with `./tools/play_earth.sh plains` to fly towards the measured
lowland. Try `rolling`, `prairie`, `foothills`, `meadow`, `steppe` or
`plateau` for quieter terrain and `alpine`, `karst` or `summit` for
active mountain regions. These are ordinary coordinates on Earth seeds.

Choose a starting view by name. These are camera and light presets on ordinary seeds.
The following six links show the initial 6.8 captures at 1280 × 720.
For the additional [climate views](https://drewphi.github.io/microvoxel-gallery/climates.html),
run `./tools/play_earth.sh` with `taiga`, `desert`, `rainforest`, `savanna`,
`tundra` or `marsh`.

[fjord](../../reference/earth68/fjord.jpg) · [divide](../../reference/earth68/divide.jpg) ·
[estuary](../../reference/earth68/estuary.jpg) · [plains](../../reference/earth68/plains.jpg) ·
[canyon](../../reference/earth68/canyon.jpg) · [forest](../../reference/earth68/forest.jpg)

The initial preview used unsaved worlds. Earth selects a process-wide
generator at startup.
Do not set FRONTIER_EARTH globally or reuse saves from the other generator.
The original Highlands launcher, Studio and the authored projects retain
their existing defaults. Earth uses the same 6.25 cm cells, 6 km range and
exact volume traversal. Regional data is evaluated in world coordinates.

## Geological provinces and relief surveys

The Earth preview regenerates existing seeds. The camera labels and earlier
capture links below describe the builds that made those images. A saved
flight still uses the same positions, but the ground underneath has changed.

The generator computes continuous fields at the 3D control knots. A broad
continental platform can raise an entire plain. Regional tectonic forcing
uses a cubed smooth response to concentrate uplift across connected folds.
Rock age, resistance and moisture determine how much dormant relief survives
exponential weathering. The age is a relative geological proxy. No calendar
or history of plate motion is stored. The short wavelengths of the coarse
fBM decay faster on old ground. The renderer and collision sampler still
share the native detail tail, at all distances.

Each contributing runoff path carries a sediment load for the same bounded
number of steps as discharge. As the gradient decreases, material settles
on low banks and protects them against incision. The inner bed retains a
clear passage. Near sea level, discharge and rock structure can reopen an
estuary on a stable platform. These are static erosion and deposition
estimates. Their volumetric effect is bounded and they do not constitute a
mass-conserving river simulation.

### Reproduce the measurements

The following commands run serially. The first survey repeats the 36
unselected regions. The second samples a separate set of 12 regions.
Each directory must be new. All random centres are chosen before sampling,
including centres over water.

```bash
cargo build --release --locked -p frontier-world --example climate_survey
python3 tools/earth_relief.py output/regions
python3 tools/earth_relief.py output/independent --count 12 --stream earth-independent-2
python3 tools/fit_relief.py output/mapzen --fetch
```

The calibration command needs Python, NumPy, Pillow for the initial download,
and rustc. Omit `--fetch` when reusing local reference grids. It works on
a temporary copy of the world crate, compares five starting models and
performs a coordinate search. Each candidate runs in a new process with
independent terrain caches. It prints the best observed vector. It never
applies edits to the source tree.

Six [Mapzen Terrain Tiles](https://registry.opendata.aws/terrain-tiles/)
provide local examples of Kansas, Iowa, Kentucky, Vermont, Colorado and
Austria. See the [terrain data credits](https://github.com/tilezen/joerd/blob/master/docs/attribution.md).
The samples have weights of 15, 15, 25, 20, 15 and 10 percent respectively.
These weights express a landscape preference and do not estimate the global
frequency of any biome. Elevations in each 10 km square use 100 m spacing.
Resampling the real data and using the uppermost voxel in each game column
can give different results near cliffs and overhangs.

Fitting uses 96 separate one-kilometre squares from the earth-training1
stream. The loss combines approximate one-dimensional Wasserstein distances
for slope, local relief, elevation and the fraction of gentle 500 m squares.
Their normalizing scales are 10 degrees, 200 m, 1000 m and one. Their
weights are 0.35, 0.30, 0.10 and 0.25. A gentle square has all 25 cells
dry with slope below 8 degrees. Local relief measures maximum minus minimum
of 121 sampled heights in a fully dry 1 km square. Slope averages opposing
edge gradients and requires all four corners to be dry. The thresholds
describe survey results. They never select geometry or set quotas.

### Results from the province pass

| Survey measure | Original 36 | Same 36 with provinces | 12 other seeds |
|---|---:|---:|---:|
| Median slope on dry ground | 25.54° | 3.45° | 4.25° |
| Dry cells below 3° | 4.87% | 45.79% | 40.62% |
| Dry cells at or above 20° | 60.55% | 18.08% | 18.34% |
| Median local relief | 589 m | 66 m | 85 m |
| Dry 1 km squares under 30 m relief | 1 / 2136 | 559 / 2477 | 170 / 944 |
| Gentle 500 m squares, including water in denominator | 1.94% | 40.42% | 37.25% |
| Maximum sampled elevation | 2895 m | 2925 m | 2587 m |
| Weighted distribution distance | 1.554 | 0.298 | 0.233 |

Absolute elevation is the weak point. The scaled elevation distance rose
from 0.50 to 0.66 in the matched set. The two high-altitude references
carry substantial weight. These are measurements on a small regional
sample, with correlated cells. They do not certify global Earth realism.
Only the separate training stream enters the coordinate search. Both
survey sets were viewed during visual iteration.

In region 05, a finer 25 m survey of the 4.9 km square starting at
X −31131, Z −50388 on seed 3643886052 found elevations of 130.81 to
158.44 m. Smaller features can still occur between samples. Use
`tools/flyover.py --keep-similar` when replaying fixed camera grids
to retain similar ocean views without relaxing obstruction checks.

## Rock, water and vegetation

Start with `./tools/play_earth.sh karst`. To change the view, use one of
these names in place of `karst`. The seed, starting camera and lighting
are the only differences between these launches.

| Preset | Landscape |
| --- | --- |
| `karst`, `grove` | A tropical divide at sunset and a lower approach through the forest |
| `caldera`, `crater` | A snow-rimmed hollow and flooded coastal depressions |
| `cirque`, `highpass`, `sound` | A high ridge, snow pass and a drowned valley |
| `mesa`, `erg`, `salt` | Bedded cliffs, wind-shaped sand and pale salt flats |
| `shingle`, `mineral`, `heath` | Black shore, stained shallows and a cold coastal heath |
| `reef`, `delta` | Broken shoals and sediment bars |

The generator uses the same 3D rock field for flight, excavation and
collision. These processes alter its density before the support check.
They do not choose a biome ID or place a premade landmark.

| Condition | Effect in the volume |
| --- | --- |
| Warm rain on soluble rock | Intersecting joints weather faster than resistant cores, opening low valleys among towers. |
| Dry, tilted sedimentary beds | A hard cap survives above branching ravines. Sand in sheltered basins masks the ledges and builds asymmetric, wind-aligned ridges. |
| Cold, uplifted rock | Adjacent hollows retreat towards a divide, leaving narrow ridges and notches. Ice-fed valleys can be cut below the sea. |
| A weak roof within a volcanic province | Material subsides above a shallow pocket. Some bowls breach on one side or flood at sea level. |
| Clear, warm, shallow shelves | Carbonate builds up unevenly towards the surface. Freshwater, deep channels and basalt interrupt growth. |
| Slow, high-discharge reaches | A secondary bed can split from a bend and return downstream. Material accumulates outside the incised beds. |

The [Li River panorama](https://commons.wikimedia.org/wiki/File:1_pano_xinping_yangshupo.jpg)
and [Sossusvlei aerial photograph](https://community.naturephotographers.network/t/aerial-view-of-sossusvlei/33719)
guided the spacing between rock masses and the contrasting slopes of
sand ridges. These are visual references. Coordinates and source images
play no part in the generator.

The sea still fills low ground at a common datum. An isolated body of
water in these surveys can be a flooded depression. River beds above
sea level may be dry. The sediment, mineral, snow and ice rules represent
a static history of a landscape. They do not simulate sediment transport,
coral populations, volcanic eruptions or moving glacier fronts.

The vegetation sampler uses moisture, local stand conditions, elevation
and a deterministic maturity value. Branches and foliage grow into a
finite set of reusable voxel forms. This gives related trees in a stand
different silhouettes, with some repeated shapes. The fixed root cells
can still be visible in open woods. In shader code, reserve level 10 for
terrain controls. CPU habitat noise must use a hashed level on both paths.

## Catchments and volcanic shores

The following presets fly over ordinary Earth seeds. They supply a camera,
seed and, in some cases, a sun angle. They have no special terrain rules.

| Launch with `./tools/play_earth.sh` | What to look for |
| --- | --- |
| `riverbend`, `glen` | A flowering river valley and red slopes in low sun |
| `lagoon`, `vents` | Mineral staining where fracture and groundwater fields coincide |
| `basalt`, `stacks` | Dark shingle, sea cliffs and resistant rock left offshore |
| `trough`, `icefield` | Snow-fed valleys, debris margins and blue ice |
| `isles`, `rainshadow`, `barrens` | Forested inlets, cold coasts and dry land |

Rain and the water equivalent of snowfall accumulate along the drainage
network. Elevation samples upwind of each node modify the precipitation
budget before routing. Below 295 m, correlated variation in the resistance
of lowland deposits deflects runoff. The effect fades to zero at sea level.
A basin may escape across a single erodible saddle if there is a lower
outlet. The proposals use the same pre-breach levels and are applied
together before routing by steepest descent. Deep basins
can remain closed. The number of contributing upstream steps is bounded
so that every tile can be generated independently.

Near sea level, small streams cut narrower banks and shallower beds.
Large catchments retain open mouths and glacial troughs can extend out
to sea. This reduces parallel fingers of flooded terrain along low coasts.

A cold catchment can widen a trough below the current snowline. The ice
material also checks altitude, slope, sky exposure and local warmth. Melt
and sediment are visual approximations. Thermal provinces, fracture
intersections and recharge affect rock and vent depressions. Mineral
colour follows exposed banks and shallow water. The basalt surface
fractures are a material pattern on native rock. They do not generate
individually removable polygonal columns. The thermal and glacier fields
are static. There is no heat solver or time-dependent glacier flow.

The GPU receives a 225 × 225 slab of four 8-bit weights, packed after
the existing climate data. Its 202,500 bytes describe materials. World
occupancy still uses signed 3D samples and the same native detail tail.
Construct a playable world with `frontier_habitat::world(seed)` or
`frontier_habitat::airfield(seed, strip)`. Both install the same native
flora provider. `frontier_world::World::highlands(seed)` supplies bare
terrain for tools and tests. Keep placement thresholds in
[habitat.rs](../../habitat/src/habitat.rs) and [shoots](../../habitat/src/highlands_shoots.rs)
synchronized with [trace.wgsl](../../renderer/src/bin/volume_fbm/trace.wgsl).

### Find and film new locations

From this directory, use a fresh output path on each run. Prospecting
and planning run on the CPU. The survey and film require the game GPU.

```bash
cargo build --release --locked -p frontier-world --example climate_survey --example earth_prospect
cargo build --release --locked -p frontier-tools --bin frontier
python3 tools/earth_expedition.py output/plan --seed 7743 --regions 64 --views 2
python3 tools/flyover.py output/flight --replay output/plan/frames.jsonl --sun 237 22
python3 tools/earth_film.py output/tour.mp4 --sequence output/flight 0,1,2
```

The scout samples a regular subset and oversamples rare combinations.
Survey labels rank candidates. A warm and wet candidate may be a bare
cliff, and a high recharge value does not guarantee a flooded pool.
Comparisons can use a saved older launcher with `--binary` and replay
the same flight file. To produce a portable slider gallery, run
`python3 tools/compare_flyovers.py output/review.html --panel Views output/old output/flight`.
A clip uses the same world seed and lighting as its survey. The camera
moves along a short arc, raised as a whole for clearance. Use
`--orbit 1250` to keep a point 1,250 metres ahead in the centre while
moving sideways around it. Use `--connect` for a sequence of two or more
views on the same seed. The camera passes through them in the given order,
taking `--duration` seconds per segment. Keep the waypoints close enough
that the approach and turns are clear. Movie time is
independent of capture time. Do not use encoded frame rate as a benchmark.

### Historical inland route

Start at `./tools/play_earth.sh inland` on seed 1335306987 and head
southwest. Turn west and then north. The preset `narrows` starts near
the final bend. The same sun angle is used throughout. This route predates
the geological age field and now crosses much gentler terrain.

The 19 recorded cameras span one continuous flight. They are stored in
`reference/earth68/inland`. Reproduce the individual views and the
90-second flight with these commands.

```bash
python3 tools/flyover.py output/inland-views --replay reference/earth68/inland/frames.jsonl
python3 tools/earth_film.py output/inland.mp4 --width 1920 --crf 22 --duration 5 --connect --sequence reference/earth68/inland 0,1,2,3,4,5,6,7,8,9,10,11,12,13,14,15,16,17,18
```

### Intermediate measurements before the landform pass

With the previous 81-layer Earth build frozen, measure 160 seed regions
using the prospect sampler starting at 680. The 7,840 systematic sites
exclude the extra samples targeting rare features. Thirteen sites combined
recharge above 0.18 with ground within 23 m of sea level. This is a
candidate rate in a spatially correlated sample, not a count of springs.

Of 36,013 above-datum routing nodes in the central 16 × 16 nodes per
region, disabling and enabling the breach pass gave 429 and 331 sinks
respectively. Nodes reaching a marine outlet in 16 steps rose from
9,859 to 10,671. For a separate check, select outgoing reaches of the
new network with positive source level below 110 m and discharge above
6. Sample both builds at the same 17 positions per cubic centreline,
including both ends. Of 1,410 reaches, 97.09% before and 98.23% after
had ground below sea level at all 17 probes. Across the 23,970 probes
the rates were 98.02% and 99.59%. These paths favour the new network,
and the test cannot detect gaps between probes or verify elevated water.

The same three 720p routes as the range study on the Radeon 760M,
including presentation. These short flights vary in scene content.

| Route | Median ms before / after | P95 ms before / after | Peak RSS MiB before / after |
|---|---|---|---|
| Needles | 12.80 / 14.20 | 14.99 / 16.82 | 212 / 214 |
| Valley | 25.23 / 24.72 | 27.97 / 27.27 | 211 / 214 |
| Crest | 15.85 / 15.75 | 18.57 / 18.48 | 212 / 215 |

Standalone 320 × 180 audits at stride 557 compared 104 rays above the
old ceiling and 104 over a forested estuary. All matched native CPU
traversal, including 12 plant hits. Both views had zero unresolved
pixels. The survey captured 24 HD views, 36 low-sun views, 60 selected
daylight views and 48 ordinary views with matching cameras. The ordinary
panel took 27.73 s including seed changes. The previous 81-layer build
took 28.35 s in an earlier run. This is offline throughput.

### Conservative empty-air bound

The smoothed noise lattice ranges from −1 to 127/128. Its partial
derivative along any axis has magnitude at most 3, since adjacent
interpolated corner values differ by at most 2 and the cubic smoothstep
derivative peaks at 1.5. Work at y = 28 in 64 m knots. The whole interval
from 0 through 55 moves by at most 28 × 0.14 in the province frame.
For the warped fold coordinate, add the horizontal contribution from the
bounded warp to its direct vertical contribution. Take the upper end
of each increasing term, the smallest possible absolute fold argument
and omit the negative part of the shoulder. This bounds the existing
air-saturation test. No change is made to the support stencil or guard
layer. On 160 survey regions this avoided 78,568,770 of 146,800,640
nonnegative raw evaluations. Cache overlap uses its own reuse rule.

All 180 encoded images and pose logs were byte identical before and
after enabling this bound. The five panels together took 118.18 s
before and 111.92 s after including setup and JPEG encoding.

## Mountain ranges

The range revision changes unsaved Earth seeds. Historical galleries and
timings below describe earlier builds. Run the same survey against two
binaries when comparing versions.

* Uplift varies across a seed-rotated province. Fold axes bend through
  depth. A slowly varying vertical coordinate in the broad field lets
  the shoulders extend for kilometres. Oblique fBM, tilted rock beds,
  fractures and karst still vary in all three dimensions.
* Warped headwaters follow an integrated square-root incision profile.
  Cold, wet terrain widens cirques. Talus, salt marsh and wind-scoured
  snow respond to local slope, temperature, moisture and exposure.
* [Drainage](../../world/src/drainage.rs) surveys the mass at two depths at
  jittered sites roughly 512 m apart. Each site selects its steepest
  strictly descending neighbour or ends in a sink. Up to 16 upstream
  steps contribute rainfall, with a halo around each 8.192 km cache
  tile. The strongest incoming branch guides bends at confluences.
  A common non-increasing reference bed joins reaches. Actual banks
  vary in three dimensions. Flow changes channel width and nearby
  humidity. No 2D map supplies authoritative occupancy.
* This models erosion, with limits. The final surface can contain
  rapids, local rises and dry channels. It does not run a planet-wide
  fluid solver or fill upland rivers to a supplied water level. Sea
  level floods lower channels. The live spring and edits are separate.
* Earth uses 81 control layers from −24 through +56 in 64 m intervals.
  The upper face is 3674 m above sea level. Two guard intervals leave
  a nominal coarse envelope of 3546 m. The signed control range fits
  the same 16-bit bricks. Original Highlands uses 49 layers. The Earth
  top feeds world queries, traversal, lighting, plant roof searches
  and the standalone viewer. Do not change the layer count without
  checking the aligned 16-cell skip hierarchy and packed arithmetic.
* At the 64 m control lattice a retained core must reach bedrock with
  downward steps and at most two lateral detours. At every such edge
  the 16 m interpolation stays above 4 × 28 − 96 = 16, enough for
  the entire fine tail. The native tests also walk the actual cells
  on two summit paths. Weak fringe points must touch a rooted core.
  This can reject long cantilevers and does not prove that all fine
  surface fragments are attached. Player edits remain independent.
* The CPU sampler memoizes tagged 3D controls. Above the entire local
  positive displacement budget, raw air saturates before evaluating
  the fine structure. The render grid reuses its raw allocation for
  supported density after the last foundation read.

### Repeat the relief study

```bash
cargo build --release --locked -p frontier-world --example climate_survey
python3 tools/mountain_survey.py
cargo test --release --locked -p frontier-world --test earth_ranges -- --test-threads=1
```

The survey measures 97 × 97 upper-envelope samples with 64 m spacing,
clipped at sea level, across each of four 6.144 km squares. For D(L),
pool absolute elevation differences at separation L on the two horizontal
axes and take their 90th percentile. Relief is P95 minus P5 in metres.
The ratio D(128)/D(1024) helps detect excessive local steepness. It
cannot diagnose caves or determine visual quality alone.

| Seed | Previous relief | New relief | Previous ratio | New ratio |
|---|---:|---:|---:|---:|
| 3278674121 | 989 | 1752 | 20.5% | 16.9% |
| 2471023367 | 778 | 891 | 19.1% | 18.7% |
| 351464525 | 906 | 1005 | 25.1% | 25.0% |
| 3254563416 | 970 | 2037 | 22.3% | 17.4% |

The previous column uses the 49-layer range build. The six selected [Mapzen elevation](https://registry.opendata.aws/terrain-tiles/)
regions span 13.2–21.5%. Their resolution, summit centring and geology
vary. The four game regions were used for tuning.

The lowland survey uses 20 × 31 points in each of 12 downstream
corridors selected for strong flow. Use `python3 tools/mountain_survey.py
--lowlands` to report how much terrain lies below sea level. The previous
build measured 15.66%, the first broad channel pass 48.37% and the revised
channel pass 30.74%. After the estuary changes the mean was 25.00%.
The sample describes only those twelve corridors.

### Paired flights

Run `tools/verify_ranges.sh OLD_LAUNCHER NEW_LAUNCHER NEW_DIRECTORY`.
Radeon 760M, 1280 × 720, 80 m/s, 209 measured intervals per flight after
30 warmup frames. Times in milliseconds include presentation. Both
builds render different terrain at identical camera positions. Workload
changes are part of the result. These short flights do not establish
sustained streaming performance.

| Route | Median before / after | P95 before / after | P99 before / after |
|---|---|---|---|
| Needles | 21.79 / 12.81 | 24.58 / 15.13 | 25.36 / 15.35 |
| Valley | 26.72 / 25.85 | 29.59 / 28.65 | 30.45 / 29.48 |
| Crest | 20.95 / 15.91 | 24.15 / 18.34 | 25.27 / 18.92 |

Peak process RSS increased from 186–188 MiB to 210–212 MiB. Capturing
48 separate seeds at 640 × 360 took 28.35 s compared with 22.17 s before.
This includes rebuilding the landscape for each view. At a camera elevation
of 2436 m above sea level, all 58 sampled rays in the 320 × 180 audit
agreed with native CPU traversal. The audit visited 6,610,523 CPU cells.

## What determines the view

* The [volume source](../../world/src/volume_fbm.rs) adds the
  [Earth controls](../../world/src/earth.rs) to the 64 m knots. A seed rotates the
  folding axes. Three-dimensional shelf, belt and fracture fields change
  local relief, slope and variation with depth. All fine octaves, the
  conservative unresolved tail and density queries remain
  in the original representation. Vertical profiles can cross rock repeatedly.
* A warped trough field cuts high valleys and widens in low coastal terrain.
  The sea occupies low cuts. These are analytical formations. The game
  still generates a separate local watershed and spring when it finds a
  suitable spawn. There is no planet-wide hydrology or time-stepped erosion.
* Climate samples the regional uplift field upwind at four distances on the
  same 512 m climate lattice consumed by plant placement and shading. This
  is a climate proxy. It does not run a live weather simulation per seed.
* Moisture, warmth, altitude and a site hash select growth forms. The
  [broadleaf generator](../../habitat/src/canopy.rs) grows a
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

[Three camera pairs at the same lighting](../../reference/earth68/comparison.jpg)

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

The [reference manifest](../../reference/earth68/regions.csv) lists 186 selected
photographs in 30 search regions, with page URLs and local file hashes.
The images themselves are local to the development machine under
`reference/earth68/photos/`. The geographic names describe search groups.
They are not verified coordinates. The original 18-photo pilot is separate.

Run from the frontier directory with the release launcher built.

```bash
python3 tools/flyover.py output/engine/ecology --earth --seed 68 --count 84 --per-seed 1
python3 tools/survey_review.py output/engine/ecology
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
`heather`, `poppy`, `lupine`, `spires`, `needles`, `gorge`, `basin`,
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

## SR-71 terrain survey

From the frontier directory, launch a fresh Earth world or repeat a seed.

```bash
./tools/play_sr71.sh
./tools/play_sr71.sh --seed 8 --flight-view pilot
```

The launcher prints the seed, runway center and elevation. The survey samples
both axes near the origin and at seeded alternatives within 58 km per axis,
looking for low relief, dry ground and gentle departure corridors. It grades a
4,200 × 60 m strip at the chosen site, raising the surface above water where
necessary. Use `--start-xz X,Z` to change the search center. A runway
occupies real, editable cells. In the unreleased checkout, use **F5/F9**
while piloting to save and restore a separate flight checkpoint. Restoring
requires the same terrain edits. Save on foot to keep your ground edits.

Click to capture input. Hold Shift to reach full power. Around 170 kt on
the speed indicator, hold S to raise the nose toward 10–12 degrees, then
release. Press G once clear to retract the gear. Use W/S for pitch, A/D
for roll, Q/E for steering and rudder, Ctrl to reduce power and Space for
wheel brakes. C switches between cockpit and chase. L toggles free look.
H captures heading and altitude. Manual control cancels hold. Check ahead
for mountains before engaging it.

The top strip reads equivalent knots, altitude in feet and Mach in hundredths.
The lower instruments include angle of attack in degrees, vertical speed in
hundreds of feet per minute, attitude, heading with a home pointer, airspeed,
altitude and paired engine indications. RPM and exhaust temperature are
power-based estimates. The jet uses simplified aerodynamic and thrust curves,
with no fuel burn, detailed inlet simulation or component breakup.

While stopped, O opens both canopies and V steps out or boards beside the
pilot station. Use 7 and 8 to toggle the individual engines. In the pilot
view, use L to look left and down and Tab to use the cockpit cursor. Drag
the paired throttle handles separately. The small handle left of the panel
controls the landing gear. Reheat begins above 83% simulated engine output.
The HLD and AOA lamps indicate hold and stall warning. See
[Aircraft Studio](VISUAL_PREVIEW.md#sr-71a-inspection) to pose or inspect the aircraft.
