# Procedural creatures in MicroVoxel 6.8

`frontier-creatures` is a Rust library for procedural walking, swimming,
flight and articulated contact. Twelve example rigs use 6.25 cm cells. A seed
affects pigmentation, markings or anatomy depending on the rig. The
animals are stylized for legibility. The spider and beetle are deliberately giant.
The driver supplies a velocity, orientation goal and gaze. There are no
joint animation clips, keyed poses, prescribed body trajectories or
species branches in the solver.

Try [designing a creature with a prompt and live preview](../docs/CREATURE_DESIGN.md),
[building a creature from JSON](BLUEPRINTS.md) or
[steering around new construction](#routing-through-an-edited-world).

## Drive a rig

From `frontier/`, start the local interactive course with

```sh
./eval visual --creature humanoid --play --seed 68
```

Use **W/S** to walk, **A/D** to turn, **Space** to push, **P** for a
hard push with motors still engaged, **K** for a knockdown with brief
motor release, **M** to toggle the motors and **R** to reset. Drag to orbit
and scroll to zoom. **Escape** closes the demo. Try the same controls
with `fox`, `deer`, `spider` or `meerkat`. The course has a one-cell
stone ridge followed by a strip of ice. Press **X** to switch a moving
walker into passive rigid segments. Leave the motors on to try to get up
again, or turn them off with **M** to stay limp. **C** releases a limb while keeping
the separated parts in the simulation. **R** restores the walking rig.

Node and Chrome communicate over a private pipe. Rust handles the
physics at 240 Hz and sends poses and loads to the browser. No server
or open port is needed. The display can request up to 24 solver ticks
at once, so a machine below 10 fps will run in slow motion. Closing the
demo releases the evaluation lock. Use `--stills` on the humanoid for
a headless check of the keyboard and simulation path.

## Wildlife in Earth

For roaming and social steering, see the [herd policy](src/population/policy.rs)
and [module guide](../docs/MODULES.md). The simulation owns movement,
feeding, navigation, terrain edits and saved state.

Build once from `frontier/` after pulling changes. Then pick one launch command.

```sh
./eval quick launcher
./tools/play_earth.sh nature
./tools/play_earth.sh browse
./tools/play_earth.sh expedition
./tools/play_earth.sh expedition --seed 68
./tools/play_earth.sh expedition --fresh --seed 68
```

| Preset | What to look for |
| --- | --- |
| `nature` | Six deer graze a meadow as eight sun conures fly past. |
| `herd` | Watch the deer lower their heads, browse, look around and move on. |
| `browse` | One deer reaches for a low branch in a natural forest. Watch the first second. |
| `hunt` | A fox stalks four meerkats. Get between them or build cover to change the outcome. |
| `flock` | Eight conures steer around one another and turn back toward their home range. |
| `school` | Seven koi swim in a flooded valley. Try draining water or blocking a route. |
| `expedition` | Explore a random seed or supply one. Terrain, water and the world seed determine the groups. |

Click into the game and hold **Q** for a smooth 6× view. Zoom changes the
projection and mouse sensitivity. It leaves the animal poses, world clock
and reach alone. Use **F** to switch from free observation to a physical
walker. Approaching on foot can scatter a group. Digging, impacts and
blasts can alert nearby animals. Watch the response spread to neighbours
before they regroup. **F2** selects an animal, **F1** releases it.
In an expedition the first selection prefers the nearest animal whose
marker projects on screen. This selection test can see through terrain.

### What persists

Interactive **expeditions** save on a clean exit and resume when you launch
the same seed. Use **F5** to checkpoint sooner or **F9** to restore.
The expedition slot in `output/earth-play` is separate from the shared
manual slot. Pass `--fresh` before `--species` or `--seed` to skip automatic
load and save. This gives F5 and F9 their own manual expedition slot.
Fixed demonstrations and captures stay repeatable.

A grazing deer can remove natural flowers and leaves, including reachable
tree foliage. Its head follows a target using the neck solver. A bite at
an elevated target needs muzzle contact and a clear path. Each accepted
bite cuts a single native cell from the same terrain used by gameplay,
visibility and tree shadows. The cut survives streaming and reload.
A second deer cannot consume the same cell. Player overrides are protected.
Grazing on grass soil leaves the ground intact.

An expedition places candidates by world seed, 128 m territory, habitat and original
member slot. Before admitting a new group, the host checks for open
space, footing or water at the actual poses. During exploration the host
checks for new groups within 165 m horizontally. Each displayed frame
can try one new group after startup. On-screen arrivals are deferred.
Up to four nearby groups normally run at full speed. Two additional
slots let distant groups stay in play while new groups appear. Selected
animals and groups still in view can remain active beyond the load radius.
Nearby live groups exchange physical impulses and can see, evade, pursue
and catch one another across territories. Sensing and catches check the
current terrain for obstructions.

An unselected group can move to background simulation after all members
are beyond 270 m horizontally and outside the view. The game indexes
actual member positions for return visits. Broken joints, caught prey,
movement, steering and the rotation through groups survive saving.
Offscreen groups share 240 native group ticks per second, taking turns
of 60 ticks each. With N groups the average physics budget is 1/N per
group. Each group also tracks the elapsed world time since its last turn.
Appetite, alarms and family timers include time spent waiting for physics.
When a group wakes between turns it consumes the remaining elapsed time
once. The family clock carries that time to its next live update.

Healthy groups can advance together along their prior horizontal velocity
over a checked path. The estimate covers up to four seconds, stays near
home and preserves relative poses. Each planted paw needs support along
its path. A possible obstacle, change of medium or exhausted query budget
stops the estimate. For example, an edit anywhere in the world disables
the fast open-sea proof and can limit travel by a distant school.
An approaching group can enter the wake queue even if the player stands
still. The usual visibility and capacity checks still apply.

A missed turn never invents a kill, meal or terrain edit. Native solvers
handle contact and local hunting. Cross-group interactions require both
groups to be live. At 2,048 known groups or 48 MiB of background records
the game can stop admitting new groups to preserve earlier encounters.
Unvisited territories have no simulation.

### Distant observation

Hold **Q** to narrow the field of view continuously up to 6×. This changes
the projection used to render the scene. It leaves the radius for finding
new groups unchanged. For an upright subject at the centre of the image,
projected height in pixels is approximately
`height_px × subject_m × magnification / (2 × depth_m × tan(vertical_fov / 2))`.
At 1080p and 60° vertical FOV a 1 m subject at 1 km would occupy 0.94 px
at 1× and 5.61 px at 6×. Occlusion, contrast and motion affect visibility.

`territory::sightline` finds seeded proposals in a narrow horizontal strip
for a future distant observer. The strip can extend up to 8,192 m. The
1 km test checks candidate selection only. The game cannot yet reliably
reveal an unseen herd a kilometre away. A scope would need to gather
known animals at their current positions, skip their original spawn keys,
validate new placements, and render the resulting bodies against the same
terrain, plants and edits. Zoom and approach must retain each animal's
identity, condition and pose.

### Using the controllers

Call `Population::set_ecology(id, role, home)` after registering a walker.
Choose `Role::Grazer`, `Role::Prey` or `Role::Hunter`, and optionally
`set_herd` to split social groups. The Earth presets use deer, meerkats
or spiders, and foxes respectively. The host supplies the current
terrain through `Terrain`, including `forage` for plant queries.
For a particular plant, use `Population::set_browse_target` and inspect
`browse_target`. A target requests a reach. It never authorizes a cut by
itself. Use `notice` for a visible neighbour from another population.
Drain `pop_capture` at the end of each physics tick and hand the prey to
the articulation solver. A catch requires the hunter's muzzle to touch
a rounded trunk cell and a clear path through live terrain. Drain
`pop_event` to commit bites after checking the food is still present.
Earth removes actual natural leaves and flowers, preserves player-placed
cells and leaves supporting turf in place. This pass adds no regrowth.

Use `Flock::from_members` or `School::from_members` to supply a group
of flying or swimming rigs. `steer` provides the group decisions and
`command` blends in manual control before stepping individual bodies.
For a self-contained simulation use `step`. The social controller sets
targets. Feet, wings, fins and articulated contacts run on the existing
240 Hz solvers.

For an isolated four-part film run `./eval visual --creature ecosystem --film`.
For the same behaviours in Earth use
`./eval visual --creature nature --in-game --film` or replace `nature`
with any other preset above. The `browse` film also writes a self-contained
`output/engine/eval/browse-earth/browse.html` with a magnified view of
the same leaf before and after the bite. The camera-ray regression checks
the cell at that location before and after the edit.

After recording the six group films and the
lab reel, open the [wildlife player](physics.html?wildlife) locally. Run
`./eval visual --creature ecosystem --stills` to check playback, seeking
and final camera framing. This writes `output/engine/eval/wildlife-68.html`
beside the recordings. To include up to twelve location photos in that
player, run `./eval visual --creature expedition --in-game --seed 181`
with each desired seed before the final stills check. Add `--film` to
include a playable six-second encounter. The seed number opens the
latest still. These are useful starting points from the initial survey.

| Seed | Opening encounter |
| --- | --- |
| `986504528` | Conures flying above a coastal forest |
| `4048844075` | A herd grazing on open grassland |
| `1637181014` | A fox chasing three meerkats at the edge of the grassland |
| `181` | Deer among conifers |

On the fox seed all three meerkats were still fleeing after six seconds.
The fixed `hunt` demonstration recorded one catch in the same interval.

### Wildlife CPU measurements

On December 29, 2026, [`./eval perf --wildlife`](../EVALUATION.md) on
a Ryzen 5 7640U produced these CPU times in milliseconds per four
physics ticks. Both runs use the same behaviours. The comparison
disables the conservative walker occupancy test and the bird and fish
local material caches. Six seconds per scene gave 30 warmup samples
and 330 measured samples at 60 Hz. The two runs matched on serialized
motion and terrain edits at all 30 checkpoints per scene.

| Scene | Animals | Median with shortcuts disabled | Median with shortcuts enabled | p95 enabled |
| --- | ---: | ---: | ---: | ---: |
| Grazing deer | 6 | 1.937 | 0.399 | 0.964 |
| Fox and meerkats | 5 | 0.539 | 0.192 | 0.463 |
| Flying conures | 8 | 1.113 | 0.928 | 1.513 |
| Schooling koi | 7 | 0.967 | 0.606 | 0.642 |
| Meadow with conures | 14 | 3.374 | 1.639 | 2.523 |
| Resident expedition groups | 19 | 3.414 | 1.753 | 2.516 |

These timings include actor physics and CPU pose publication. They
exclude drawing, GPU uploads, the walking player, dynamic waves,
terrain rebuilds and new territory placement. They cannot predict FPS.
The expedition timing uses the meadow coordinates, independent of the
seed-68 expedition video.

One full rotation of 32 offscreen groups (157 animals) took 480 frames.
Each frame simulated four native ticks of one group. Each group received
0.25 s of native physics over eight seconds of world time. The following
separate CPU timings include cold handoffs.

| Offscreen work | Median ms | p95 ms | p99 ms | Maximum ms |
| --- | ---: | ---: | ---: | ---: |
| Before elapsed-time travel and family behaviour | 0.438 | 0.892 | — | 5.346 |
| First travel implementation | 0.463 | 1.141 | 15.314 | 29.483 |
| Bounded travel and family behaviour | 0.459 | 0.935 | 2.254 | 3.896 |

The initial travel limit counted individual probes while allowing repeated
occupancy page generation. A group now reuses up to 48 clear tiles,
budgets 48 pages and has 192 scalar probes for support and clearance.
Separate empty-world and open-sea tests can resolve larger volumes.
These limits apply to the travel estimate. They do not bound native
physics time or guarantee a maximum frame time. The final run accepted
18 group movements totalling 171.45 m. This sums each group's displacement
once. The short run recorded zero bites. Dedicated game tests cover
feeding and nest construction while offscreen. The 77 KiB checkpoint
reloaded in 2.39 ms from memory and serialized identically.

A separate 60 m/s round trip spent 57.6 ms total in territory scheduling
over 1,200 frames, with 19 admissions. Scheduling took 0.037 ms p95,
1.922 ms p99 and 3.872 ms maximum.
`./eval quick creature-game` also checks both 60 and 360 m/s routes for
changes in the set of projected part pivots immediately before and after
each scheduling call. These checks freeze poses and omit occlusion,
shadow visibility and subpixel coverage.

## Physics studies

From `frontier/`, build once and choose either the dunes or the underwater view.

```sh
./eval quick launcher
./tools/play_earth.sh companions
./tools/play_earth.sh wildlife
./tools/play_earth.sh pack
./tools/play_earth.sh beetle
./tools/play_earth.sh kingfisher
./tools/play_earth.sh trout
./tools/play_earth.sh burrow
./tools/play_earth.sh koi
```

The build step is only necessary after changing the source. The
`companions` preset starts with a sun conure and fox. The `koi`
preset starts underwater. For other
views, enable either or both independently, for example
`FRONTIER_CONURE=1 FRONTIER_FOX=1 ./tools/play_earth.sh flowers`.
The fox setting requests one to sixteen animals. `pack` requests the
maximum. `wildlife` uses the five built-in walkers. Set
`FRONTIER_WALKERS=fox,deer,spider,meerkat,humanoid` to choose the
order or repeat a name for multiple individuals. This overrides
`FRONTIER_FOX`. A nearby spawn site needs
an open spot and dry ground for each walker. `FRONTIER_KOI=1` needs a nearby
volume of water. The fish reads current water occupancy including edits.
The water surface occludes submerged animal models viewed from above.
Underwater, light attenuation on moving objects estimates the exit
distance using mean sea level for upward rays.
Actors use the game clock and native body renderer. They track terrain
edits, react to a walking player, and can receive hand, pick and blast
impulses. A moderate blow can weaken a motor or send an intact walker
into an articulated fall. A hard hit can release a joint. The loose parts
keep their cells, motion and colliders. Each hit tests the current pose.
Very fast wing motion can cross a contact between ticks. The joint model
does not let players carve individual cells out of a creature.

Click the game to capture the mouse. Outside a vehicle, press **F2**
to select or cycle the active creatures. Use the **arrow keys** to steer
the selected animal. **Page Up** and **Page Down** change altitude for
the conure or depth for the koi. Releasing the keys leaves the controller
in charge, with a zero speed request. The bird glides when airborne.
**F1** returns control to the animal. **F3** directs a ground animal to
the top face under the crosshair within 32 m. An amber ring identifies
the selected animal. A purple ring marks the goal. The rings are UI
markers and can remain visible through obstructions. The dedicated
excavation preset owns the meerkat's controls while the task exists.

In the fixed presets, **F5** saves the world and its inhabitants. Reopen the same
world and press **F9** to restore the saved group. Wildlife presets at
the same location share one world slot. Saving replaces the previous
group there, including any imported creatures. Save after the last
blast finishes. Only interactive expeditions autosave on exit. Creature state is
part of the same checksummed play file as terrain and water. Old saves
without actors still load. The host regenerates immutable models from
stable IDs and the world seed. It then restores the motor phases,
individual feet, current steering, physical segment state and broken joints.
For the exploration mode, see [what persists](#what-persists).

The motion lab isolates the controllers and contact cases. Open the
[film player](physics.html) after recording the twelve studies. Each
MP4 and 3D replay is written under `output/engine/eval/NAME-68/`.

```sh
for animal in conure climber koi shore crossing burrow pack injury collision beetle kingfisher trout
do
    ./eval visual --creature "$animal" --film || break
done
./eval visual --creature conure --stills
```

For the gallery, record four Earth clips using
`./eval visual --creature NAME --in-game --film` with `beetle`, `trout`,
`kingfisher` and `burrow`. The first three use 180 fixed game frames.
The burrow uses 720 frames at 3× playback to show 72 seconds of simulation.
The raw frames are temporary. Never use capture timing to estimate FPS.
Once all twelve motion studies, four Earth clips and the five
`--in-game` stills for `fox`, `koi`, `wildlife`, `pack` and `conure` exist, run
`CREATURE_GALLERY=1 ./eval visual --creature conure --stills`.
It writes a static site to `output/engine/eval/creature-gallery-68`,
checks playback and chapter seeking in Chrome and checks phone width.
The [public films](https://drewphi.github.io/microvoxel-gallery/creatures/physics/)
use that layout. A link ending in `#climber/6` opens the sixth trial.
Use `#burrow/earth` for the in-game excavation.

To export the separate synchronized comparisons, record both `--film`
and `--recovery` for the fox, deer, spider, meerkat and humanoid, the
deer `--herd` and the `--turntable`. Run
`CREATURE_GALLERY=1 ./eval visual --creature humanoid --stills`.
It checks all three players and stages `output/engine/eval/creature-walk-68/`.

| Study | What the solver is doing |
| --- | --- |
| `beetle` | Walks using the example JSON model and replans when a one-cell wall appears. |
| `kingfisher` | Uses the flight controller with wings, tail and body mass defined in a JSON model. |
| `trout` | Uses the same water forces as the koi with a separate tail, fin shapes and pigmentation. |
| `conure` | Launches, banks, glides, loses a perch, and attempts a landing with one weakened wing. The bird is enlarged to make a recognizable parrot at this voxel pitch. |
| `climber` | Uses a bar and rails, pushes up, lifts a weight, balances on a floating deck, then falls mid-stride and gets up again. |
| `koi` | Generates thrust from tail motion, changes depth and turns across a current. |
| `shore` | Walks into water, paddles and plants its feet again on the opposite bank. |
| `crossing` | Follows one forward velocity request down a stepped bank, through a 13 m channel and back onto land using two legs. |
| `burrow` | Digs through a bank in cross section, then follows a level route with a turn seen from above. Soil work is accelerated. |
| `pack` | Five seed-varied foxes forage, flee and navigate around a wall using local sensing. |
| `injury` | Reduces leg strength to 3.5%, then in a separate trial removes that limb. The detached limb inherits motion and can contact the ground and its former owner. |
| `collision` | Two articulated rigs collide. The first 65 frames play at quarter speed. |

Use `./eval visual --creature conure --play` for live flight. **W/S**
change the requested speed, **A/D** steer, **Space** launches and
climbs, **G** toggles gliding and **L** requests a landing. With
`--creature koi --play`, use **W** to swim, **A/D** to turn,
**Space** to rise, **Shift** to dive and **G** to coast. Both
support **P** for a lateral impulse, **M** for motors and **R** to reset.

To reproduce a fixed game capture, run `./eval visual --creature conure --in-game`.
Replace `conure` with `fox`, `pack` or `wildlife` for the dunes, or `koi` for the underwater view.
These commands build the renderer and use a temporary, unsaved session.
Each writes a scene image, capture metadata and `report.json` with part counts, ticks and positions
in its own `output/engine/eval/NAME-earth/` directory. The report also
counts weakened motors, released joints and paddling walkers.

## Watch and check

From `frontier/` run

```sh
./eval quick creatures
./eval visual --creature fox --seed 68
xdg-open output/engine/eval/fox-68/index.html
```

This builds a self-contained WebGL 2 replay. Drag to orbit, scroll to
zoom and scrub for individual frames. Skeleton mode shows the joints.
Yellow dots indicate a positive ground reaction and purple indicates
zero load. On quadrupeds the two dots on the right are the forefeet. Speed is
the magnitude of the base velocity in metres per second.

Choose **Side**, **Three-quarter** or **Above** below the timeline to
inspect the rig in its initial stance. Skeleton mode and the orbit and
zoom controls also work here. Select a movement or press Play to return.
The still pose comes directly from the rest offsets and IK.

Use `./eval visual --creature fox --film` to also generate
`fox.mp4`, eleven case JPEGs, a skeleton still and the three
standing views. This uses Node 22,
Chrome (`CHROME` may specify its path) and FFmpeg with libx264. One
seed reuses one directory. Frames go straight to the encoder. The
recorder removes its temporary profile on exit and replaces the film
only after encoding completes. Rebuilding just the page leaves any
previous film in place. Repeat the film command after changing the rig.

The default headless path uses software WebGL for portability. With
a local OpenGL driver, `CREATURE_NATIVE_GL=1 ./eval visual --creature
humanoid --film` lets Chrome use that driver. Capture time measures
browser rendering, frame readback and encoding. It gives no estimate
of Earth gameplay performance. Before replacing a movement or recovery
film, the recorder decodes a sample from each chapter.

For a side-by-side comparison, record each species once. The viewer
reads the four local files directly without copying or uploading them.

```sh
for animal in fox deer spider meerkat
do
    ./eval visual --creature "$animal" --seed 68 --film || break
done
xdg-open creatures/watch.html
```

Choose a movement to seek all four videos together. Click an animal
to enlarge it or follow its interactive rig link. To inspect another
seed append `?seed=123` to the local page URL. The video player
corrects playback drift above 75 ms. For individual frames, pause
and use the arrow keys. Once all four films exist, `./eval visual
--creature fox --stills` also verifies playback and captures a shared
`output/engine/eval/creatures-68.jpg` without encoding another film.

### Recovery and individual variation

```sh
./eval visual --creature humanoid --film
./eval visual --creature deer --herd
for rig in humanoid fox deer spider meerkat
do
    ./eval visual --creature "$rig" --recovery || break
done
xdg-open creatures/watch.html
```

Choose **Humanoid** to see the eight biped cases. **Getting up** plays
five synchronized 16-second films. Each starts on the side, then on
the back at 5 s. Motors stay off for the first half second of each
fall. At 10 s a fresh standing trial starts. A lateral impulse hits
0.6 s later and the motors go limp for 200 ticks to ensure a fall.
The rig attempts to stand and then walk. The three trials are
independent. There is no reset during a recovery. Each `--recovery`
capture writes `<rig>-recovery.mp4` alongside the movement film.
Each `--herd` uses the seed as a world seed and writes `herd.jpg` and
`herd.html` with 20 rest poses and their computed masses. It does
not simulate social behavior or inter-animal collisions.

### Comparing shapes

For one continuous orbit per animal in a single MP4, run

```sh
./eval visual --turntable --seed 68
xdg-open output/engine/eval/models-68.mp4
```

This refreshes the four HTML replays and all three model sheets. Each
rig appears in its initial stance for seven seconds at 60 fps. The camera
turns around the actual voxel parts. Its fixed framing accounts for the
projected extent of every cell throughout the orbit. The movement films
stay separate.

Use `--stills` in place of `--film` in the loop to capture just the
previews. Open [the model sheet](models.html) to compare all four
rigs. The camera and lighting for each angle stay fixed across revisions
of the same animal. Each animal has its own framing, so apparent size
on this sheet cannot be used to compare heights across species.

For a before-and-after study, keep a copy of the three reference JPEGs
(`side.jpg`, `quarter.jpg` and `above.jpg`) in a `before/` subfolder
of each animal's output directory before changing the shape. The sheet
automatically pairs all four when those images exist. After all four
captures, `--stills` also writes `models-68.jpg`, `models-68-side.jpg`
and `models-68-above.jpg` under `output/engine/eval/` for seed 68.
The captures never replace the copies in `before/`.

## Rigs

| Species | Anatomy and motion |
| --- | --- |
| Fox | Four short legs, a cream ruff, dark stockings and a compliant brush with a white tip |
| Deer | Long legs, hooves, a sloping neck, spotted coat and branching antlers |
| Spider | Eight splayed legs with upward bend poles and two alternating groups of four |
| Meerkat | Four legs, a facial mask, striped coat and a flexible black-tipped tail |
| Humanoid | Two legs with articulated knees and voxel boots, two three-part arms, a gaze-controlled head and a hiking jacket |
| Sun conure | Hooked beak, two segmented wings, grasping feet, graduated tail, warm head and blue-green flight feathers |
| Koi | Patterned body, steering fins and an articulated tail |

The animal builders define the trunk at landmarks along the spine
with `Paint::loft` in [anatomy.rs](src/anatomy.rs). Each landmark
gives the forward coordinate, back height, belly height and half-width
in native cells. The builder interpolates these quantities separately
and fills each elliptical cross-section with solid cells. This lets
the ribs deepen while the back stays level, or the waist narrow without
shrinking the whole animal. The coat can use location, distance from
the midline and seed. Repainting an occupied local cell replaces its
colour without adding mass. Shoulders and haunches on the upper legs
rotate with the limb. The trunk itself is still one rigid part.

Recheck motion after any silhouette change. Each part contributes mass,
and changing the underside also changes trunk contact. The creature
checks cover connected local parts, joint coverage during flexion,
symmetry of trunk occupancy, the waist between the two masses and
braking with each species on ice.

The following timings apply to movement films. The example input speeds
are for the meerkat. The fox and spider use 1.48 times that speed and
the deer and humanoid use 1.6 times that speed. The course uses the same cell size
for all five. A spider uses grouped swings at both demonstration speeds.
The humanoid alternates legs and uses a brisk walk for the fast gait.

| Start in film | Study | Input |
| --- | --- | --- |
| 0.0 s | Sand walk | Request 0.37 m/s with individual paw swings |
| 3.5 s | Fast gait | Request 0.78 m/s with diagonal pairs |
| 6.8 s | Up and over | Cross a one-cell ridge at 0.57 m/s |
| 10.8 s | Balance recovery | Apply a lateral impulse 4 cm above the base |
| 14.4 s | Braking on ice | Request 0.62 m/s, then zero over ice |
| 19.6 s | Motors off | Drop from six cells above standing height at quarter speed |
| 21.8 s | Lost footing | Remove the upper layer under both forefeet or both boots, then walk out |
| 25.0 s | Following a turn | Change the world-space direction and gaze with the skeleton visible in the film |

The lab creates a `frontier_world::World::empty` with a voxel course and
edits it using `set_batch`. It records solved transforms and loads at
30 frames per second. A small viewer traces the moving voxel boxes and
shadows in the browser. The distant scenery is decoration. Playback
does not run physics or measure the Earth renderer. For live wildlife,
choose **Wildlife** in the desktop launcher.

## Connect a controller

Build a `Rig` once per creature, using metres, kilograms and seconds.
Local +X is forward, +Y is up. Every `Part` holds body-local voxel
centres and 0xRRGGBB colours. The solver treats each paw as a
single contact sphere of radius half the pitch. A biped boot has a
contact sphere at each cell centred on its local Y=0 sole. Define a socket, bend
pole, two lengths, flexion limits, rest offset and load budget per limb.
Set the gait group for limbs that should lift together at speed. Use
chains for secondary motion. `ChainMotion::Follow` gives a tail inertial
lag, `Gaze` steers the terminal link and `ArmSwing` couples a lateral
arm socket to a biped's measured stance. This replaces the former
`Chain.gaze` Boolean. A two-legged rig can also carry a passive tail.
The six-legged test shows how to substitute a different limb layout.

```rust
use frontier_creatures::{Animal, Drive, PERIOD, meerkat};
use frontier_physics::Clock;
use frontier_world::World;
use glam::DVec3;

let rig = meerkat::rig(68);
let origin = support_point + DVec3::Y * rig.clearance;
let mut animal = Animal::new(rig, origin)?;
let mut clock = Clock::default();
let mut transforms = Vec::new();

// Each game update, using the same clock for the whole population.
let target = Drive { velocity: DVec3::X * 0.37, ..Drive::default() };
for _ in 0..clock.advance(elapsed_seconds, PERIOD) {
    animal.step(&world, target);
}
animal.poses_into(&mut transforms);
for (part, pose) in animal.rig().parts().zip(&transforms) {
    // Upload the local cells once. Update each part's rigid transform here.
    // pose.point(cell.center) maps a voxel centre into the world.
}
```

`world` can also be another implementation of `Terrain`. Query the
current material, including edits. The local floor query searches a
bounded vertical interval so a bridge roof cannot replace the floor
below it. Set `Drive::enabled` to false to remove motor forces. Pass
a world-space point and an impulse in N·s to `Animal::push`.

## Routing through an edited world

Use `route::Journey::new(goal)` for ground movement. Supply a floor
position in metres, including the Y of the intended floor. Use
`Journey::crossing(goal)` if the actor has a paddling controller and
the query returns liquid cells. Once per 240 Hz tick, call
`journey.tick(&terrain, &animal, 4)` and submit the returned drive to
`Animal::step`, `Paddler::step` or `Population::set_drive`. Check
`journey.status()` for arrival, a blocked request or a search limit.
Call `invalidate()` whenever relevant support or clearance changes.
Earth tests the world's edit journal for changes to solid or fluid
occupancy within the bounds of every probe since planning began. If the
journal expires, Earth replans. Ripples affect actual propulsion separately
from the underlying volume used for routing.

The search uses A* on native support faces. Horizontal edges visit
eight neighbours and a diagonal needs both side passages clear. The
heuristic uses costs of 10 and 14 for axial and diagonal motion. Level
changes incur an additional three per vertical cell. A node includes
height, so the path can use the inside of a tunnel, its roof or both.
The search tests the width and overhead clearance of an upright body.
The real legs, tail, traction and obstacles in motion can still prevent
arrival. The planner has no jumping, flight, climbing or timing model.

The last argument in the example above is the maximum number of heap
pops per tick, including superseded entries. Work per pop also depends
on the rig's footprint and the cost of native material queries. Search
stops at 16,384 discovered nodes or 131,072 cached column probes, checked
between expansions. Use intermediate goals on long routes. For control
over the planning budget without the drive controller, use
`route::Search` directly. Its `path()` returns floor positions in metres.
The save adapter stores paths and movement progress. A pending search
rebuilds its transient caches once at load from the saved origin and
work count. Held keys never become new key presses on load.

## How motion is produced

1. Every three engine ticks (240 Hz), revalidate the contacts. Pick a
   step using foot error, group, speed and support. Predict the next
   foothold, check for ledges, sample obstacles and lift a paw toward
   the target. When slowing, limit the predicted change in speed over
   a swing using the least grip under the planted feet. The force
   controller still receives the full stop request.
2. Estimate fore-aft slope and vertical clearance from the supporting
   feet. Convert velocity, height, heading and tilt errors into a desired
   force and moment. A projected gradient solve distributes this request
   over loaded feet. When every foot carries weight, start from the
   last measured load distribution. Cap each force by the limb budget and a friction
   cone. With no supporting feet the controller cannot propel the system.
3. Apply equal and opposite motor impulses to the floating base and paw
   masses. The engine contact solver handles static terrain reactions.
   Batch simultaneous trunk contacts before correcting penetration.
   Resolve reach stops, solve two-bone knees analytically, then advance
   damped chains. Chains retain passive damping and angular stops with
   the motors off. Contact corrections do not feed extra velocity into
   the next link. A foot can slip or miss its target.
4. Return poses in stable rig order. Cells rotate with their part and
   retain their native size. The replay rounds exported transforms for
   compactness. The simulation uses double precision.

### Balance on two legs

With two legs, the planner estimates touchdown from current velocity,
desired velocity and the pendulum time scale `sqrt(clearance / gravity)`.
It searches under the boot for the step height and lowers the hips
during walking to leave room for extension. The controller asks for a
reaction force and a moment about the base. The line of action must fit
under the supported portion of the boots. Friction limits horizontal
force and twist. Measured contact load limits ankle moments. Arm swing
responds to measured foot separation and velocity. There is no gait timer
driving the hands.

On stairs, a toe can hit a vertical face while the heel still carries
weight. The solver checks upward support separately from the deepest
penetration of the boot. The swing planner accounts for the toe sticking
out ahead of the ankle. The boots remain level, so short or very steep
treads can leave only a small part of the sole in contact.

### Walking through water

Use `swim::Paddler` for one walker or `Population::step_amphibious` for
a group. Return `Material::Water` for the flooded cells. Starting from
the feet, water loads change the forces the stance must carry. In deeper
water the controller compares displaced mass with the animal's mass.
It starts paddling at a higher fraction than it stops, so a small
change in immersion cannot switch the gait back and forth every tick.
The loaded feet can still push against the bank. A foot off the bottom
can generate thrust through a power stroke and a lower-drag return.

The `crossing` study uses 6.25 cm sand steps with four horizontal cells
per step, still water, and a forward velocity request of 0.55 m/s.
Boot loads drive the two indicators in the video. The study shows a
vertical kicking posture. The arms retain their walking controller.
The controller has no breathing or fatigue model. Heavy, narrow or
top-heavy bodies can roll or sink. Test the intended animal, current
and bank geometry together before relying on a route through water.

### Getting up

Use `Animal::with_pose` for an explicit orientation or
`Animal::fallen` to place a rotated rig over a horizontal support.
When the up vector drops below 0.6 along world Y, an enabled rig
lets rapid rotation settle, locates ground within reach, gathers its
feet and uses contact forces to turn and lift the trunk. The normal
gait resumes once it has sufficient height, uprightness and stability.
`Animal::recovering()` reports this interval. Tests cover left and
right sides, back, a lateral knockdown and a one-cell ledge across
six seeds per rig. The longer trials allow up to 7.5 seconds.
Another test keeps the motors enabled through impacts from both
directions on seed 68 and checks that the rig walks away. It uses a
larger impulse for the spider, which resists the standard hard push.
The solver also checks knee clearance during passive falls by rotating
the bend around the hip-to-foot axis, preserving both segment lengths.

## Choosing a physics model

Use `Animal` for the reduced legged solver. Group animals in
`population::Population` with stable IDs, set goals or override individual
drives. The local steering handles short detours around some walls and
gaps. Supply waypoints for larger routes. Contact between population
members acts on their trunks. The reduced injury path handles motor
weakness and removal of a whole leg while at least three remain.

Use `articulation::Scene` for independent segment inertia, native oriented
cube contacts, gripping and breakable joints. Insert a rig in a bind pose
or use `insert_animal` when a walking creature falls. The latter reads the
base, feet and chain velocities directly. It preserves linear momentum
and bounds kinetic energy. Differences in the two models' inertia can
require reducing angular momentum to stay within that budget. Use
`detach_leg` on the scene to separate one leg from a walking animal.
`insert_moving` remains available for two samples from an external pose
provider. It interprets changes in those poses as physical motion. An
independent object can be a single part passed to `insert_chain`. Angular
limits are relative to the bind pose. The scene infers knee limits from
leg flexion. Override a socket or hinge with `set_limit`. Use `follow` or
`drive` to request relative orientations with a torque limit, `reach`
for a bounded effort at an endpoint, and `grip_cell` or `grasp` only at
contact. `sever` leaves both sides simulated with stable part indices.
Grips recheck occupancy on every step. The reach, balance and grip
examples are in [climb.rs](src/climb.rs) and [balance.rs](src/balance.rs).
For an intact fall, retain the suspended `Animal` and create one
`articulation::GetUp` per handle. Its `step` advances the articulated
scene one tick, so use a dedicated scene per suspended animal and
do not also call `Scene::step`. On success the animal has inherited
the link poses and velocities. Return it to the population for the
next tick. On loss of support, with motors off or with a separated
joint, the controller keeps the body in articulated physics.

The host handles procedural generation and save versioning.
`checkpoint::Motion` reads into a fresh instance of the matching rig.
Recreate all live IDs before reading the population's steering state.
Use `write_fall` and `read_fall` with the original bind frames for
suspended walkers. Discard the candidate scene on any read error.
The [Earth loader](../renderer/src/creature_save.rs) demonstrates
the order and validation. An incompatible rig generator or a change
to the list of serialized fields requires a new save version.

For excavation use `dig::Excavator` for individual work strokes,
`dig::Tunnel` for a straight bank or `dig::TunnelPath` for level
waypoints. The path checks room for a turn including the tail, checks
support and resamples changed terrain. It cannot plan a route around
new construction or dig a sloping tunnel. In Earth, `./tools/play_earth.sh burrow`
assigns one meerkat a route into a specific surveyed dune. Every
successful stroke edits the native world. The digger stops when the
site is disturbed. Placed blocks are protected from this task. Ordinary
free-roaming animals do not excavate automatically. At this site
the generated dune uses the Stone material. The host treats only its
top 16 original cells as loose sediment. For the study, strokes can
clear a cell within 5.5 pitches of a braced forepaw at most once per
tick. The six-cell-wide corridor has no corresponding spoil pile.

To instrument one joint, call `set_break_limits` with the child index
and `BreakLimits::default()`. Read `joint_stress` after stepping. A force
or torque threshold can break that joint after a specified number of
consecutive overload ticks. Measurements use solved constraint impulses
averaged over each 1/240 s tick. The triggering sample stays available
after release. This models a structural load limit. Motor weakness uses
`strength` independently. Uninstrumented joints have no break thresholds.

The articulated solver samples contacts at adaptive substeps capped
at twelve per tick. Adjacent attached parts share their pivot and skip
mutual contact. Other pairs use separating axes with a limited contact
manifold. Fast crossings, slight overlap and joint error remain possible.
Large, completely filled rectangular parts use one equivalent box
against the other body's cells. Holes and irregular parts keep their
individual cell contacts. A separate projection corrects overlap and
joint drift after physical impulses have been measured. The correction
does not count toward the structural failure threshold.

The injury study uses `articulation::bridge::ContactBridge` for contact
between a reduced walker and a separate articulated leg. Reuse a bridge
and call `resolve(&mut walker, &mut scene)` before advancing both by a
tick. Each overlapping part pair contributes one representative contact.
Impulses reach the walker's base or individual paw. Positional repair
skips assemblies with active grips. For full link-by-link reactions
across multiple characters, insert all of them in one articulated scene.

Use `conure::Bird` for the reduced flapping model and `swim::Swimmer`
or `swim::Paddler` for swimming. Water forces use partial liquid-cell
overlap with an equal-volume axis-aligned approximation for rotated
cells. In Earth, water drag returns impulses to the local surface and
the next step can sample the resulting wake. This is a surface wave
response, not a volumetric pressure solve. The motion lab uses a prescribed current. Flight
estimates forces from the wings, stroke and relative airflow. The
controller supplies attitude and stroke targets. The reduced model
limits passive aerodynamic work in gusts and gradually loses lift at
high angles of attack.

For a floating object or articulated actor, register the scene handle
with `swim::Hydrodynamics`, then call `apply` before each `Scene::step`.
Detached links continue to receive loads. Use `apply_with_reactions` to
collect opposite pressure, drag and moment impulses per liquid cell.
The caller owns any change in the fluid state. In [the raft
example](src/balance/raft.rs), the deck and passenger both sample a
prescribed current. Call `SupportMotion::observe` for a platform after
each physics tick. `balance_moving` takes that history to measure drift
and effective gravity at the feet, including the effects of rotation.
`balance_on` works with just the current surface velocity. The passenger
has no constraint binding it to the deck.

## Simulation cost

Run `./eval perf --creatures` for CPU timings per four simulation ticks.
The flat benchmark can certify entire body boxes free of obstacles via
`Terrain::may_block`. Its default returns true, preserving all individual
queries. The 128-fox run measures roaming and includes worker startup.
The smaller counterflow run drives the animals together and counts actual
contact pairs. The mixed run uses eight beetles, eight kingfishers and
eight trout in separate lanes, including pose extraction and collecting
water reactions. It excludes contacts between actors. Route planning
measures a single search around a wall with four heap pops per tick.
None of these timings include world streaming, presentation or drawing.

The December 29, 2026 development run on a Ryzen 5 7640U used seed 68,
12 warm-up samples and 80 timed samples. Each sample advanced 1/60 s.

| Simulation | Workers | Median ms | 95th percentile ms |
| --- | ---: | ---: | ---: |
| 24 mixed JSON rigs | 1 | 0.886 | 0.901 |
| Route planning for one fox | 1 | 0.006 | 0.045 |
| Sun conure ascending | 1 | 0.021 | 0.022 |
| Swimming koi | 1 | 0.047 | 0.049 |
| Humanoid hanging from the bar | 1 | 0.143 | 0.165 |
| Humanoid balancing on the raft | 1 | 0.447 | 0.454 |
| 128 roaming foxes | 1 | 2.650 | 3.126 |
| 128 roaming foxes | 4 | 1.020 | 1.328 |
| 64 foxes running into each other | 1 | 3.381 | 3.826 |

Roaming produced zero contact pairs in the measured interval. The last
scenario peaked at 48 contact pairs in one tick. The two workloads
exercise different amounts of collision work. The four-worker run
checked its sum of positions against the serial run. Earth adds terrain
lookup, GPU transfers and drawing, so these numbers cannot predict game FPS.

## Reduced walking limits

This is a reduced mechanical model. The base uses fixed rest inertia
with mass from the proximal segments. Knees are reconstructed by IK.
Trunk cells and feet use sphere contacts. Feet stay level relative to
gravity, including while falling. Head, arm and tail links yield to
terrain without sending loads back through the trunk. Knee and arm
clearance corrections reduce self-intersections. Corners, boots and
folded limbs can still overlap. Sufficiently large
impulses or ledges can cause a fall. A rig can remain down if confined,
sliding on ice or unable to reach purchase. Very fast impacts can
cross thin obstacles between contact samples. The two-link approximation
omits the extra joints of real deer and spiders. Walking over moving decks,
dense crowds in procedural Earth and arbitrary limb losses on a
walking biped still need additional work.

## Reproducible individuals

Give each creature a persistent identity in its world. Pass both 64-bit
values to `individual_seed` whenever you generate that creature. For
example, this creates the 20 deer used in the herd checks.

```rust
use frontier_creatures::{deer, individual_seed, Morphology};

let world_seed = 68_u64;
let herd: Vec<_> = (0..20_u64).map(|id| {
    let seed = individual_seed(world_seed, id);
    let traits = Morphology::from_seed(seed);
    (id, traits, deer(seed))
}).collect();
```

Keep the original identity when sorting a herd, unloading an area or
restoring a save. The same world and identity regenerate the same
anatomy in this generator version, regardless of spawn order. The
32-bit appearance seed can collide, so save the full identity. For a
single handpicked individual, pass its appearance seed directly to
the species builder, for example `fox(68)`.

`Morphology` samples maturity, build, stature, muscle, bulk, pigment,
pattern and ornament on a 0–1 scale. They are correlated. For example,
maturity and build influence both stature and antler growth. Deer can
have bare heads, short spikes or branching antlers. Foxes vary in
ruff and brush shape, meerkats in muzzles and tail length, and spiders
in abdomen shape and leg span. No sex flag is required. These traits
describe one individual at generation time. They do not simulate aging,
breeding or inheritance.

The builders move anatomical landmarks, adjust limb reach and set
standing clearance while retaining 6.25 cm cells. Voxel counts and
part densities determine mass. Muscle affects the limb force limit,
with a minimum based on the individual's weight. Spawn each animal at
its own `rig.clearance` above the support surface.
