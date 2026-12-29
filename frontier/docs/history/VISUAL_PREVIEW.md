> **Historical record.** For 6.8 development follow the [current guides](../../DOCUMENTATION.md). Commands and priorities below belong to this snapshot.

# Interactive visual preview

From `frontier/`, launch `./run.sh` to walk in a fresh Eroded world.
The launch prints the seed. Pass `--seed INTEGER` to return to that world,
or add `--flight-walkup` to start beside the Skyhawk on a dirt runway.

The default uses the meshless 6.25 cm native terrain renderer and shared
native vegetation out to 6 km. Surface shading filters are off. Play starts
with regional weather, volumetric clouds, a day/night cycle, and 1× sampling.
Press **F4** for the weather radar.

Use `--weather off` for the procedural sky, `--naadf on` to add the nearby
volumetric renderer, or `--native-shading-filter on` to filter voxel shading
by its projected size. `--rolling-terrain` selects the sampled heightfield
renderer and `--packed-terrain` selects the mesh renderer. Other terrain
presets and comparison scenes have their own defaults. Rebuild with
`cargo build --release --locked` after source changes because the launcher
prefers an existing release binary.

## Eroded climates and habitats

Eroded climate is a seeded regional field. The same prevailing-wind moisture
and elevation-adjusted warmth shape the terrain, its ground cover, plant
placement, and the regional weather inputs. Windward uplift increases
precipitation and the lee is drier. Dunes need a dry, sufficiently warm basin.
Steppe shrubs and riverbank vegetation occupy the transition from dry land
to forest. Crown width, tree species, forest gaps and litter all respond to
the same habitat.

Cooler landscapes can progress from boreal fringe through low Arctic heath
or alpine tundra to rock and ice. Exposed high slopes shed snow. Cold, wet
cirques collect perennial snow and glacial ice. Snow and ice add whole editable
cells above the original mineral bed. They are deterministic world-generation
features. The weather simulation continues to drive clouds and precipitation.

Try these sites in the native Eroded world.

```sh
./run.sh --seed 1601932663 --start-xz 37121,39342
./run.sh --seed 1601932663 --start-xz -37984,23824
./run.sh --seed 1601932663 --start-xz -40079,-20934
```

The generator version changed. Saved seed and coordinate pairs now generate
the revised Eroded relief, watercourses, and vegetation. The other terrain
recipes retain their source versions. Legacy inventory payloads still load.

## Wading and swimming

This generated pond in Eroded seed 83 has a shallow approach and a deeper
middle. Start on its eastern bank and walk toward the water.

```sh
./run.sh --seed 83 --eye -10990.8,103.60,-28155.93 \
  --target -11014,102,-28155.93 --red-pickaxe
```

**WASD** moves, **Ctrl** dives, and **Space** swims up. The submerged part
of the player determines how much drag and buoyancy they experience.
Footsteps, swim strokes, and falling debris push whole 6.25 cm water voxels
between wet columns. Watch the stepped crests spread away from each impact.
Reflections and refraction follow the changing voxel faces.

Use the pickaxe to open a notch below the surface at the bank. The local
flow worker moves water through the opening and publishes the wet cells.
It activates around wet edits and exchanges mass inside at most eight
1 m³ tiles. The rest of the pond uses the generated stage, and the local
flow state lasts for the session. [Water simulation details](LIVE_WATER.md)

## Mining in the world

Run `./run.sh --red-pickaxe` to start in the native Eroded world with the
reinforced red pick. A normal launch starts bare-handed. Click the window
to capture the mouse. Aim at a nearby voxel, hold **left mouse** to charge,
and release to strike. The targeted face is outlined. The ring around the
crosshair appears while you hold the button and fills in 0.7 seconds.

The pick follows a simulated swing and hits the occupied voxels along its
path. Bare hands use a shorter reach and less impact energy. Both strikes
use the same color-based bond solver. Sand and soil yield more readily than
gray rock. Highly saturated red belongs to the reinforcement range, while
natural terrain strength uses its base pigment before biome shading and
lighting. A crack on the targeted face means some of its bonds have failed.
Spread your swings across the opening and approach from different angles to
clear space for the pick. Removing the final support under a connected group
of voxels lets the whole group fall. Cut across the trunk to bring down a
tree with its branches and crown. Airborne groups can strike each other.
An off-center hit can turn a group about all three axes. A group tips about
a corner or edge until its contacts carry its center of mass.
Settled wood and stone can support the player and other loose bodies.
Mining their footing lets them fall again. Aim at the exposed face of a fallen
log or rock to strike it again. The face outline turns with the body. Ordinary
play keeps these bodies for the session. A live-water checkpoint also stores
their occupied cells, pigments, cracked faces and rigid-body motion,
so a falling or settled structure resumes from its saved pose. See the
[detached-body physics and CPU measurements](DETACHED_VOXELS.md).

### Torches

On foot in the native Eroded world, click to capture the mouse. Aim at the
top of a solid voxel within four metres and press **B**. The five-voxel
torch casts warm light on nearby terrain, plants and shallow riverbeds.
Aim at the torch and press **B** again to collect it. Removing a piece of
its handle or its flame also extinguishes it. A session supports eight lights.
Torch brightness falls off with distance. Local emitters do not cast
their own occlusion shadows.

## Voxel pickaxe lab

Run `./run.sh --pickaxe-demo`. Hold the left mouse button over the scene to
wind up, then release to swing. Use the color swatches to change the head,
handle, front layer, or backing. **Handle length** sets the actual handle
to 6–18 voxels. The bench repositions the grip to keep the target in reach.
**Player strength** scales the swing torque from 0.25× to 3×. The panel
reports pick mass and the speed, time, and energy at the first hit.
Changing the length or a color
resets the bench. Press **R** to reset with your current settings. The target
selector includes an exposed
backing, a weak facing over the same backing, an off-center lip, and a
block made entirely from the front color.

The pickaxe has a tapered point, a short rear chisel, a reinforced collar,
and an adjustable handle. Each native voxel carries its authored RGB color.
A continuous palette curve yields its strength. Each shared face
takes the lower rating of the two colors. Lighting only affects the displayed
color. Pieces become independent bodies and keep their colors and identity
when they settle.

To replay a full windup and three seconds of simulation without a window,
run `./run.sh --pickaxe-demo --simulate 720`. Add `--capture /tmp/pickaxe.png`
for a GPU image of the final pose. Use `--head EEEAE1 --handle EEEAE1 --target gray`
to try an all-white pick against the exposed gray backing. Use
`--handle-voxels 16 --player-strength 1.5` to replay a specific setup.

To chip the original solid gray wall, use **All red**, **Bare backing**,
an **11-voxel** handle, and **2×** strength. The same setup chips a
solid wall with the maximum-strength red at **3×**. A full-windup
replay leaves the pick intact in both cases.
Try `./run.sh --pickaxe-demo --target gray --head FF0000 --handle FF0000 --player-strength 2`.
Use `--backing FF0000 --player-strength 3` to try the red wall.

The 11-voxel pick weighs about 3.6 kg in the lab. The swing accelerates
under torque and coasts through contact with its remaining momentum.
For calibration, manually swung sledgehammers in the Kansas Geological
Survey tests hit at roughly 10–12 m/s. The lab uses an approximate grip
and a fixed contact duration to convert the impulse into a bond load.
[Measured hammer speeds and energies](https://www.kgs.ku.edu/Publications/OFR/1992/KGSOFR1992-21.pdf)

## Aircraft studio

Launch `./run.sh --model-preview` to inspect the Skyhawk in Frontier's aircraft
renderer. Drag to orbit or look around in a seat, right-drag to pan, and scroll
to zoom. The studio has orthographic reference views, pilot, rear-seat and
panel and controls views, cutaways, part isolation, adjustable lighting and
pose sliders. Small cockpit hardware uses 7.8125 mm voxels on the aircraft's
local grid. The cabin shell and exterior use 6.25 cm voxels.
Use the display selectors in a cabin view to preview either instrument page.
The controls view frames both yokes at full travel. The model inspector
reports yoke clearance and framing at the default pilot FOV.

For repeatable headless captures, run
`./run.sh --model-preview --view orbit --door 1 --cutaway left --capture /tmp/skyhawk.png`.
Run `./run.sh --model-preview --help` for camera and rig parameters and
`./run.sh --model-preview --inspect` for native voxel counts and rest bounds.

The local `tools/frontier_mcp.py --aircraft-only` stdio server exposes
`inspect_aircraft_model` and `render_aircraft_preview`. The render tool returns
up to six PNG views from the current release binary. It works without an X11
window. After an edit, rebuild the release binary before capturing again.

The design uses the newer 172S high-wing silhouette, four-seat cabin and
dual-screen layout from the [Textron Skyhawk product card](https://cessna.txtav.com/-/media/cessna/files/product-cards/piston/skyhawk_product_card.pdf).
The exterior paint and flight display graphics are Frontier artwork.

### DA62 model

```sh
./run.sh --model-preview --aircraft da62
./run.sh --model-preview --aircraft da62 --view panel
./run.sh --model-preview --aircraft da62 --view orbit --cutaway left --door 1 --rear-door 1
```

The DA62 uses 6.25 cm voxels for the airframe, 1.56 cm for the contoured
seat upholstery, and 7.8 mm for the cockpit hardware. It has two three-blade
propellers and seven seats. The studio can pose its three
doors, gear, control surfaces, center sticks, and independent power levers.
The two displays can cycle through Frontier's instrument pages in the studio.
The DA62 can also spawn as a playable aircraft in the world.

```sh
./run.sh --preset seeded-world --seed 1878846491374251281 --aircraft da62 --flight-walkup
./run.sh --preset alpine --seed 9 --aircraft da62 --flight-view chase --flight-altitude 850
```

Press **V** to board at the cabin. Use **Shift** and **Ctrl** for both
power levers, or press **Tab** and drag the levers separately with the cockpit cursor.
**7** and **8** toggle the left and right engine. **G** cycles the gear
in flight and **C** changes the camera. Use **Z/X** for flaps, **O** for
the doors while stopped, and **Space** for the wheel brakes.

The DA62 uses the same 120 Hz solver with its own wing and tail sections,
a fixed 1,999 kg loading, and two 180 hp engine models. Each nacelle
generates thrust, reaction torque, and local propwash independently.
Gear position affects drag, ground contact, and the pilot's gear readout.
The stall horn follows the airflow at a modeled detector on the left wing.
Flaps raise maximum lift and shift the angle at which airflow separates. The flight HUD shows true airspeed alongside the main airspeed
readout, which is equivalent airspeed. Compare true airspeed with Diamond's
cruise figures. [DA62 flight manual, stall warning system](https://www.manualslib.com/manual/1626359/Diamond-Da-62.html?page=469) · [Diamond cruise performance](https://info.diamondair.com/Brochure_DA62_2023.pdf)
The structure transfers loads through the wing spars, engine mounts,
T-tail, and landing gear. Separated assemblies fall and collide in the
edited voxel world. These are game simulation parameters and structural
strengths calibrated for the game. [Diamond specifications](https://www.diamondaircraft.com/en/private-owners/aircraft/da62/tech-specs/)

The dimensions and door placement follow Diamond's drawings. The blue and
silver livery is Frontier artwork based on the supplied exterior photograph.
[Technical three-view](https://www.diamondaircraft.com/en/private-owners/aircraft/da62/tech-specs/)
· [Cabin and upholstery reference](https://www.diamondaircraft.com/fileadmin/diamondaircraft/documents/da62/DA62_Exterior_and_Interior_Design_2024_SCREEN.pdf)

To compare the DA62 with the manufacturer's original 711×400 drawing, capture
the default orthographic views with the gear down. Use the same directory for
both images.

```sh
mkdir -p output/da62-profiles
./run.sh --model-preview --aircraft da62 --view front --distance 14.6 --width 1600 --height 1000 --capture output/da62-profiles/front.png
./run.sh --model-preview --aircraft da62 --view side --distance 11.2 --width 1600 --height 1000 --capture output/da62-profiles/side.png
python tools/da62_profile_compare.py /path/to/diamond-drawing.png output/da62-profiles output/da62-profiles/overlay
```

The comparison registers to wheel contact and the aircraft centerline or nose.
It saves a uniform-scale overlay, a second overlay scaled to both printed
dimensions, a translucent render, and errors in original drawing pixels.
The front error samples the outer wings. The side error samples the upper and
lower outline over fixed intervals that avoid the wheels and propeller.
Optional isolated front captures named `left-propeller.png` and
`right-propeller.png` add measured blade sweeps at the same camera setting.

Pass `"aircraft": "da62"` to the aircraft studio MCP preview or inspector.

Start on foot beside the voxel Skyhawk on a tested natural strip with
`./run.sh --preset seeded-world --seed 1878846491374251281 --flight-walkup`.
Click to take control. Walk up to either cabin door and press **V** to board.
**Shift** increases throttle and **Ctrl** decreases it. Releasing either
holds the power setting. **Q/E** operate the rudder and steer on the ground.
**A/D** roll left/right. **W/S** pitch down/up. **Z/X** extend/retract the
flaps in 10° steps. **Page Up/Down** adjust nose-up/down trim. **Space**
applies wheel brakes. Tap pitch, roll, or rudder for a small deflection, or
hold for roughly one second to reach full travel. The surfaces return to
neutral when released. Holding **Space** builds brake pressure gradually.

For departure in Frontier, use full power, steer down the strip, and ease
**S** through rotation. The natural-strip test uses 10° flaps and starts
raising the nose at roughly 45 kt before climbing out. For a landing, find a
long dry stretch, reduce power, level the wings, approach around 60–70 kt,
then ease the nose up
to arrest the descent. Idle the throttle and brake after touchdown. **V**
steps out when stopped and leaves the plane where you parked it. Natural
strip selection checks a 360 m dry corridor near spawn, with a 288 m
search if a longer strip is unavailable.

**C** switches pilot/chase view. In the pilot seat, open **Esc → Cockpit
camera** to adjust the side offset, height and fore/aft position. **Reset
pilot view** restores the starting position. Press **L** to toggle freelook. **O**
operates the doors when stopped. **H** engages heading/altitude hold in flight.
**[ / ]** tune COM. The left display starts on Flight and the right starts on
Terrain. **N** cycles the left display and **M** cycles the right through Flight,
Terrain, Weather and Systems. Flight shows attitude, airspeed, altitude and
heading. Terrain shows the north-up chart, contours, surface water, ownship and
the launch point. Systems shows COM, power, flaps, trim and hold status.
On Weather, **K** cycles radar products. The round airspeed, attitude and
altitude backup instruments sit flush in the same face as the screens.

With the pilot view active, press **Tab** to release the mouse over the
cockpit. The view stays where you were looking and the flight controls
stay active. Hover over a control to identify it, then click or drag it.
Press **Tab** again to capture the mouse. Drag downward to pull a knob
or upward to push it. The black throttle and red mixture knob slide in and out of the dash.
Click the ignition key, avionics rocker, or white flap selector to operate
them. **Insert / Delete** also adjust mixture, **I** operates ignition, and
**U** toggles avionics. The flap selector cycles through the same detents as
the keyboard flap controls.

In Frontier, pulling mixture to cutoff stops the engine. Push it back in
and operate the ignition to restart. Lean settings affect simulated thrust
and propeller sound. The starter is represented by one action. Turning
avionics off blanks the two displays and releases heading/altitude hold.
The modeled push-pull directions follow the
[FAA reciprocating-engine control reference](https://www.faa.gov/sites/faa.gov/files/regulations_policies/handbooks_manuals/aviation/amt_general_handbook.pdf).

Press **Y**, or select **Show airflow** in the Esc menu. Cyan voxel tracers
illustrate the approximate flow around the airframe. Green lift and amber
drag arrows show the section forces calculated by the flight model. Lift
arrows turn red as a section stalls. The overlay works in pilot and chase
views. **Flight sound** in the Esc menu mutes or restores the synthesized
propeller, wind, suspension and wheel noise, stall horn, buffet and impact
cues. Changes in the loads at the pilot's seat add a cabin thump and panel
rattle. Linux playback uses PulseAudio or PipeWire's PulseAudio service.
The cockpit and chase cameras follow rapid aircraft motion with a short
lag. Press **J** or select **Camera inertia** in the Esc menu to switch
between the damped and rigid views.

### Airframe damage and wreckage

The rolling-terrain flight mode accumulates damage from local airflow,
maneuvers, landing loads and impacts. The wings flex under load. Creaks
build near yield and a sharp sound marks a separation. Detached sections
and loose skin voxels inherit the motion at the tear and continue to fall
outside the camera view. They can strike the terrain, split further and
settle. Wreckage and voxel scars persist when you leave and return during
the same session.

To test a terrain strike on a flat, editable fixture, start the following
flight and click the game window. The initial descent is resolved by the
regular flight controls, aerodynamics and terrain contacts.

```sh
./run.sh --scene adaptive --terrain-recipe legacy --amplitude 0 \
  --flight-view chase --eye 0,32,0 --target 0,12,24 --atmosphere on
```

The solver uses calibrated structural joints and boundary contact samples
from the voxel model. The 6.25 cm aircraft voxels are assigned to structural
assemblies, with load-bearing members and skin sharing the load at each
joint. Detached assemblies use rigid-body dynamics and material-dependent
terrain edits. The report includes fragment positions, settled state, and
the number of removed terrain cells.

Use `--flight-parked --flight-view pilot` to start seated or
`--flight-view chase` to start airborne. Replace the seed with `random` for
a different world.

## Flight physics

The Skyhawk integrates three translational and three rotational degrees of
freedom at a fixed 120 Hz. Its 28 wing, tail and fin sections share the
render model's geometry and hinge travels. Each section uses local airflow
from translation, rotation, wind and propwash to apply a force and a torque
about the center of gravity. The model also includes propeller and engine
reaction, altitude-dependent air density, sprung wheels, steering and brakes.
Terrain contact samples the edited voxel world. The model parameters allow
fuel and payload mass and location to affect the center of gravity and inertia.
The playable aircraft starts with a fixed loading.

Flight-model references include the [JSBSim force and moment formulation](https://jsbsim-team.github.io/jsbsim-reference-manual/user/concepts/forces-and-moments/),
the [Cessna 172S operating handbook](https://edwardsfss.com/wp-content/uploads/2024/01/Cessna-172-Pilot-Operating-Handbook.pdf),
and [NASA general-aviation spin flight tests](https://ntrs.nasa.gov/citations/19870007382).
The clean, idle-power steady lift peak scaled to 2,550 lb gives 52.9 kt at
sea level. The longitudinal model balances lift, thrust and drag at
125.5 kt in full-power sea-level trim. Separated flow, wake effects, and
high-angle control authority use engineering approximations. The spin test
demonstrates in-game autorotation. Spin rates and trajectories still need
aircraft-specific flight-test validation.

Use this launch for extra altitude during stall experiments.

```sh
./run.sh --preset seeded-world --seed 1878846491374251281 --flight-view chase --flight-altitude 1600
```

Reduce power, use back pressure to increase angle of attack and add rudder
as the stall develops. In the deterministic test, releasing the rudder while
holding back pressure sustains about 1.9 rotations over seven seconds in
either direction. Neutralizing the ailerons, opposing the rotation and
releasing back pressure restores attached flow, after which the test returns
to wings-level flight. All of these inputs use the normal flight update.

Add `--flight-wind 3.5,0,0` for a 3.5 m/s wind along the world's +X axis.
Wind moves air relative to each aerodynamic section. The runtime uses a
constant wind setting and the section sampler can also accept spatially
varying wind. The graphics cloud settings control visual clouds.

```sh
cargo test --release --locked -p frontier-renderer --lib aircraft::tests -- --nocapture
cargo test --release --locked -p frontier-renderer --lib flight_tick_budget -- --ignored --nocapture
```

The rolling renderer shades static water from cached depth and bed color.
NAADF adds precise bed refraction and nearby reflection, then fades these
details at its coverage edge. Coarse samples can miss narrow rivers, and
edits remain visible within the local exact window. Live water, packed
quality probes, a requested view distance beyond 9 km, and a requested
NAADF radius above 512 voxels automatically select the packed renderer.

Press **Esc** to open or close settings. Sun elevation/azimuth, exposure, haze
density/height falloff, cloud coverage/speed and overcast update live. **Clear air
· disable atmosphere** removes atmospheric compositing for an unobscured terrain
check. Regional weather drives cloud density, precipitation, and local wind
from the same simulation. [Weather controls](WEATHER.md) lists the launch
options and radar pages.

Image quality and loading controls take effect with **Apply quality & loading**.
Applying rebuilds the streaming configuration while retaining the current seed
and camera pose; allow terrain to refine after a change. The overlay shows frame
time, pending work, refinement readiness and memory counters.

| Control | Effect |
|---|---|
| Terrain error (px) | Packed terrain only. Lower values request finer geometry and may reduce FPS. |
| View distance (m) | Changes how far terrain coverage is requested. |
| Render scale | Sets internal scene resolution; the settings overlay stays at output resolution. |
| MSAA | Selects off or 4× edge coverage sampling. |
| Filter distant voxel detail | Filters distant appearance while keeping canonical voxel identity. |
| Workers | Sets CPU preparation concurrency within the available worker limit. |
| Refinements / batch | Sets refinement selections per coherent loading transaction. |
| Cache budget (MiB) | Sets the in-memory terrain cache budget. |
| Upload / frame (MiB) | Sets the per-frame upload budget. |

Click the view to capture the mouse. Use WASD to move, the mouse to look,
Space/Ctrl to move vertically and Shift to accelerate. This is a free-fly
preview without player collision. Press **F12** to save a PNG capture.

The landforms are the existing Regional composition. The new painting derives
grass, soil and exposed rock from landform slope, elevation and continuous
moisture; it does not generate independent brown/gray lowland patches. Each
native voxel keeps one material on all its faces apart from lighting. Legacy
remains available with `--terrain-recipe legacy`; see the
[painting checkpoint](REGIONAL_PAINTING.md) for source identity and tests.

This checkpoint focuses on visual review; optimization is postponed. The workspace passes 276 tests (7 deliberately ignored), including shader validation.
The fixed Legacy player-view check differs from the previous baseline in only
two pixels by one 8-bit level; geometry and source remain unchanged.
GPU menu smoke checks exercised Esc, Resume and changing MSAA through Apply.
A separate GPU capture verified clear air at 75% render scale with MSAA off.
This is not a sustained performance or production-quality certification. Water, drainage simulation and weather physics are not implemented.


Final preview captures (generated locally, ignored by Git):

- `output/visual-preview/player-final.png`: seed 7, 1280×720, 4×MSAA,
  3px requested terrain error, 4km clip, eye 1.7m above terrain.
- `output/visual-preview/aerial-final.png`: same source, aerial camera, 6km clip.

These show the current Regional landforms with conservative meadow cover.
Bare rock requires steep slopes; altitude alone no longer paints a hill gray.

### SR-71A inspection

Use the local release build from the Frontier directory.

```bash
./target/release/frontier --model-preview --aircraft sr71 --engine --power 1 --right-power 1 --gear 1 --yaw 140 --pitch 14 --target 0,0,-2
./target/release/frontier --model-preview --aircraft sr71 --view controls
./target/release/frontier --model-preview --aircraft sr71 --view rear-seat
```

The aircraft MCP server accepts `"aircraft":"sr71"` for inspection and rendering.
Restart an existing MCP connection to refresh its aircraft list. The studio
poses the same geometry as the game. Its power controls select steady engine
output immediately. In flight, each engine spools up and down separately.

Use `left_door` for the pilot canopy and `right_door` for the rear canopy.
Use `door` to move both. The external shell uses the 6.25 cm lattice with
fine fittings. The canopies and cabin hardware use sub-cell geometry. The
inspector reports null for the interior voxel pitch because these surfaces
do not use a uniform second grid. Part bounds refer to the rest pose.

The model uses the [NASA aircraft dimensions](https://www.nasa.gov/wp-content/uploads/2021/09/495839main_fs-030_sr-71.pdf),
the [SR-71 inlet schedule](https://www.enginehistory.org/Convention/2014/SR-71Inlts/SR-71Inlts.shtml)
and the [Smithsonian aircraft](https://www.si.edu/object/nasm_A19920072000)
as references. The rear scope displays range and bearing to the departure
point. It does not simulate reconnaissance sensors.
