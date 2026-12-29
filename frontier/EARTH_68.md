# Playing Earth 6.8

See [desktop controls](DESKTOP_68.md), [matched captures](SURVEY_68.md) and
[Evaluation](EVALUATION.md). The [original field notes](docs/history/EARTH_68.md)
retain geological surveys, presets and historical measurements.

From `frontier/`, build once and choose one of the starts below. Use the
plain command for a random seed.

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
and press **F5** again. See [building and checkpoints](COLLISIONS_68.md).

Try `./tools/play_earth.sh waterfall --seed 44`. Click to capture the
cursor, fly down to the pool and press **F** to walk. In deep water
use **Space** to rise and **Ctrl** to dive.
For open sea, replace `waterfall` with `ship`, `rowboat` or `jetski`.
The ship and rowboat have separate saves. The jet ski has none.
See [watercraft controls and saves](WATER_68.md).

## Wildlife

`./tools/play_earth.sh companions` starts in the dunes near a fox and a
sun conure. `./tools/play_earth.sh koi` starts just below the ocean
surface with a swimming koi. The desktop menu has a **Wildlife**
option with an **Animals** menu and a [creature designer](docs/CREATURE_DESIGN.md).
Choose **Wildlife → Design**, enter `newt` and press **Go** for a group of
three grazing animals. Reopen the same seed and exported design to resume.
Try
`./tools/play_earth.sh wildlife` for all five walking rigs and a conure
or `./tools/play_earth.sh pack` for up to 16 foxes and a conure.
Use `./tools/play_earth.sh burrow` to watch a meerkat excavate one
surveyed dune. It can be interrupted by contact or a change to the site.
The `beetle`, `kingfisher` and `trout` presets load the
[JSON examples](creatures/BLUEPRINTS.md) embedded in the engine.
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
[motion lab and filmed examples](creatures/README.md#physics-studies).

## Build and demolish

Choose **Build** in the desktop launcher or start one of these scenes
from the checkout. The timber lookout has a practice charge at the base.

```bash
./tools/play_earth.sh demolition --seed 44
./tools/play_earth.sh hangar
```

Click to capture input. **F4** fires the practice charge from outside
the aircraft. **G** throws a separate bomb. Wait for any active bomb,
flash and pending cut to finish before triggering the charge. The lookout
takes the same optional strength and seed as the bomb mode.
Use **F5** and **F9** for its own manual checkpoint. The hangar starts a fresh
session with a parked DA62, 64 suspended panels and 64 loose blocks. Its roof
charge is fixed at 125×. The optional strength changes the thrown bomb.
The hangar does not save the aircraft or offer the ordinary mining checkpoint.

In playable native terrain, press **0** on the number row to open or close
the construction tool. Aim at an exposed face and press **K** to set the
first corner. Aim along that face's plane and press **K** again to commit.
Use **Backspace** to cancel. Build within 8 m. A selection can enclose
up to 16,384 cells including any air in its bounding box.
Cut and copy measure depth inward from the chosen face. For a wall
four cells thick, choose depth 4 to copy both sides.

| Keys | In build mode |
| --- | --- |
| **1–7** | Fill with grass, soil, stone, wood, sand, snow or ice |
| **8** | Switch between adding outward and cutting inward |
| **9** | Switch between a rectangle and a straight beam |
| **− / =** | Decrease or increase depth in native cells |
| **U** | In fill or cut mode, bore a 7 × 7 square at the selected depth through the first standing or detached solid |
| **C**, **K**, **K** | Select a box of placed material to copy. Preserve the empty openings |
| **, / .** | Rotate a stamp in quarter turns. **K** places another copy |
| **End**, **Insert**, **Home** | Cycle the 16 local blueprint slots, save into an empty slot or load a preview |

Press **C** while stamping to select another source. With a clipboard,
**C** in fill mode recalls it. **Home** replaces the current clipboard.
World saves exclude the clipboard. To keep a copy across restarts,
press **Insert** while stamping. The current
orientation becomes the starting orientation on recall. Occupied slots
cannot be replaced. Saved assets live in `output/blueprints/` in a checkout.
Boxes and stamps draw from a creative supply. The **J** deck tool spends
material collected with **[**. See [construction contacts](COLLISIONS_68.md)
for ownership and clearance rules.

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

A bomb slows and sinks in still water.
The blast cuts standing terrain, placed blocks and plants. It skips water
cells and triggers a support check. A bomb can stick to a moving piece
and strike it once on detonation, possibly breaking it. A pressure pulse
also reaches nearby exposed pieces, loose chips and supported vehicles.
Shielding is sampled before cutting. The crater can leave up to 32 real
collectible chips. The remaining direct cut material leaves play.
Unsupported walls, roofs and trees can fall as separate bodies. A charge
cuts through detached voxel structures at their pose on detonation. The
fragments inherit the latest motion when the cut finishes. Loose chips
and aircraft use separate impact models. Use **U** for a precise moving cut.

To try collisions where falling structures can shove a walking player, run
`FRONTIER_WALKER_IMPACTS=1 ./tools/play_earth.sh demolition --walk on`.
This experimental response is off by default. It has no crush injury model.
Saves with new body pigment data need a build that reads `FVFALL08`.
This version also reads older body records.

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

## What determines the view

* The [volume source](world/src/volume_fbm.rs) adds the
  [Earth controls](world/src/earth.rs) to the 64 m knots. A seed rotates the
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
  [broadleaf generator](habitat/src/canopy.rs) grows a
  curved stem, primary branches, secondary forks and leaf clusters.
  For bounded memory these are a finite set of procedural crowns in the
  existing voxel atlas. Individual sites reuse rotated and reflected forms.
  The game reads the same voxels for tree collisions and destruction.
* Seasonal snow, surface pigments, litter, rock beds and treeline are
  procedural visual responses. Snow pigment is not accumulated snow mass.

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
occupies real, editable cells. Use **F5/F9**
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
[Aircraft Studio](docs/history/VISUAL_PREVIEW.md#sr-71a-inspection) to pose or inspect the aircraft.
