> **Historical record.** For 6.8 development follow the [current guides](../../DOCUMENTATION.md). Commands and priorities below belong to this snapshot.

# Earth flight and vegetation

Launch from the frontier directory after building the 6.8 release launcher.

    tools/play_earth.sh flowers
    tools/play_earth.sh understory
    tools/play_earth.sh treetops
    tools/play_earth.sh meadow
    tools/play_earth.sh rainforest
    tools/play_earth.sh waterfall --seed 44
    tools/play_sr71.sh --capture-far 24000

The last command increases flight range. The initial view determines whether the
runtime prepares the rolling grid or the larger paged cache. Each page uses the
same native cells. Movement can expose a missing page, and a cache that cannot
fit the active set can cause severe frame spikes. Choose the distance before
launch. The 800 km option is an offline experiment.

## Regenerating the regional atlas

    cargo build --locked --release -p frontier-world --example climate_survey
    python3 tools/earth_sample.py --count 32 --intervals 640
    python3 tools/atlas_views.py output/random-atlas

The survey draws 32 unrelated seeds and map centres. Each tile is 32 km wide
and uses 640 intervals per axis. Each top surface query uses the actual world.
An elevation map cannot represent overhangs or multiple cave floors. Zones are
a classification of the thermal and moisture indices. Placement additionally
tests the volume around each root. The field atlas uses a separate 6 km
in-engine camera for each view. Every flight includes its launch command.

Use a fresh --out directory after changing the seed sequence, the sampler
or the climate model. A repeat invocation in the same directory retains
completed regions so an interrupted capture can resume.

### Sample 240668

The full area is 32,768 km² and 81.16% of it is land. Of this land 56.3%
has a gradient below 5° and 9.5% exceeds 30° at the grid spacing. Potential
tundra and alpine zones together account for 32.0% of land. Local gradients
can be steeper at native spacing. The area percentages describe these
32 regions only.

## Vegetation

The ground-cover algorithm uses a 6.25 cm column for each candidate stem.
Roots require an unbroken path through the allowed density band to solid
terrain. CPU queries and the GPU use the same signed integer thresholds.
The per-brick climate mask is conservative and independent of the eye.
It can eliminate whole groups of candidates, including in high cold air.
The close-up colours come from grass blades and blooms. Aerial views
still show soil, stone, moss, leaf litter, snow and other surface pigments.

Tree models are grown procedurally into a shared voxel atlas. Warm wet soils
allow forked leaders, broadleaf crowns and understory sprays. Narrower and
younger trees use more of the available range of root positions. Site size
remains a constraint. A 384 m square plot has 2,304 sites on each potential
root layer. Crowns must stay within their site. The canopy metric counts
vertical columns occupied by tree material including wood, irrespective of
height, and excludes the grass layer.

    FRONTIER_EARTH=1 target/release/examples/cover_survey forest < plots.txt
    python3 tools/survey_flora.py --out output/flora/survey --frames 16 --audit > output/flora/survey.log

Each plots.txt row is a seed, X and Z in metres and a short plot name.
Build the cover_survey renderer example before running the commands.
The hit audit checks each GPU shoot and plant hit against the CPU.
It cannot detect a hit missed by both paths or establish frame time
for an entire game with simulation and post-processing.

## Water

A local supplied spring, channel and plunge pool are still tied to the
Highlands watershed. The jet solver samples trajectories across fifteen
lanes of the edited inlet. Wet depth determines critical inlet speed.
Thickness decreases along the inward normal as gravity accelerates
the sheet. Obstacle queries are lazy and invalidated by world revision.
The moving water and collision snapshot share the same sorted cells.
A dam removes supply and reopening it restores the jet. This model has
no downstream volume accounting or global cascade simulation.

## Reviewing captures

Open `output/random-atlas/index.html` for the 32-region survey. The
links below each map lead to the corresponding cameras. If a previous
survey exists in `early/`, matched captures have a comparison slider.
The gallery pairs only equal seeds, positions, directions, lens angles
and ranges. Rebuild the HTML without rerendering with

    python3 tools/atlas_views.py output/random-atlas --publish-only

In humid stands, seeded trees can claim a fraction of the small shrub
sites. Wet broadleaf stands put out additional leaders and lateral forks,
and some older conifers retain a broad lower skirt. The column draw stays
fixed across vertical layers so a trunk does not change family as it
crosses the 16 m boundary. The collision lookup, cast shadows and ray
queries use the resulting native cells. The 8 m horizontal site layout
still constrains where crowns can grow, and regular spacing can show
through in dense stands.

## Irregular woodland

Each 64 m tile contains eight strips with independent transverse cuts.
The strip direction alternates by seeded tile. In native cells, cut i is

    128 i + clamp(drift, -16 min(i, 8-i), 16 min(i, 8-i))

The cuts stay ordered, at least 112 cells apart, and the largest shift
is 63 cells. The inverse lookup tests the two nearest nominal cuts.
A crown may overhang its 16 m root stencil but stays inside the assigned
strip rectangle, even after rotation. Both sides of a 64 m tile boundary
use the original fixed cut. Beam intersection proofs include a 63-cell
margin. Empty-column rejection tests the surrounding eight columns too.

Open `output/flora/stands/index.html` for projected canopy cover. Each map
covers 1,024 m per side. Each half-metre pixel counts the occupied native
columns in its 8 by 8 footprint, including woody stems. The two grid
columns in density.csv measure the amplitude of the 8 m spatial harmonic
in percentage points. A lower value indicates less alignment along that
axis. It says nothing about density or canopy shape by itself.

## Close flights

Open `output/earth-flight.html` to play the film sequences locally. The
video encoder receives each native frame directly from the renderer. The
playback rate is independent of how long each frame took to compute.
The water at the woodland spring uses a separate live game capture.

For an overhead flight above the trees, use a recorded Earth survey and
its slot numbers. For example, with the local land survey present, run

    python3 tools/earth_film.py output/canopy.mp4 --sequence output/flight-new/land 3,5,7,9 --follow --clearance 19 --speed 23 --duration 6 --fps 30 --width 1920

The optional ground-following camera asks for the native column under
every planned frame. A zero fixed altitude in the flyover protocol now
returns that roof alone and leaves the capture file untouched. The planner
bounds the climb between successive frames, then spreads the climb over
nearby frames. For an envelope h with adjacent differences <= c, each
term h[i+k] + c |k| is at least h[i]. A positive weighted average therefore
preserves clearance at the samples. The result follows terrain and sea
level, so the film tool reserves at least 16 m for the tree atlas. It
does not perform continuous collision detection between movie frames.

For the local spring, run `./tools/play_earth.sh waterfall --seed 44`.
The latest sheet scatters into native cells on impact. Discharge,
deflection and obstacle contacts determine the trajectory and appearance
of the splash. The fixed supply and receiving pool remain local boundary
conditions.

## Meadow layers

A broad rosette and a flowering spike share the same root eligibility,
climate and colour rules. Wet clumps can put more energy into a central
flower spike or a longer fan of leaves. Species and profile depend on the
horizontal colony and climate so they cannot switch halfway up a stalk.
Every shoot must still find solid soil within 18 native cells. A cut in
the stem or its supporting soil interrupts that path. Individual blades
and petals are queried procedurally, without an instance per stem.

## Keeping the far boundary out of a survey shot

For a fixed camera lens, let V be half the vertical field of view, A
the viewport aspect and P the downward angle from horizontal. The
minimum downward component across a downward-facing image occurs at
an upper corner. Write this as d = sin(P - V) / sqrt(1 + A² sin²(V)).
At ray length L from an eye of radius R the squared radius is
R² + L² - 2 R L d. For a target shell of radius S the downward component must
therefore be at least (R² + L² - S²) / (2 R L). The film tool uses a
64 m margin below sea level and ends the calculation 4 m before the
far clip. It raises the depression by a single constant over the entire
shot, preserving the planned angular motion. This is a camera framing
option. It makes no change to terrain geometry, haze or ray traversal.

    python3 tools/earth_film.py output/coast.mp4 --sequence output/flight-new/sound 1,2,3,4,5,6,7,8 --connect --duration 10 --fps 30 --width 1920 --far 80000 --curved --cache-mib 3600 --crf 21 --frame-surface --fov 50
