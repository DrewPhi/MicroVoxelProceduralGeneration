# Procedural creatures in MicroVoxel 6.8

`frontier-creatures` is a Rust library for procedural walking, swimming,
flight and articulated contact. Seven example rigs use 6.25 cm cells. A seed
affects pigmentation, markings or anatomy depending on the rig. The
animals are stylized for legibility. The spider is deliberately giant.
The driver supplies a velocity, orientation goal and gaze. There are no
joint animation clips, keyed poses, prescribed body trajectories or
species branches in the solver.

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

## Physics studies

From `frontier/`, build once and choose either the dunes or the underwater view.

```sh
./eval quick launcher
./tools/play_earth.sh companions
./tools/play_earth.sh wildlife
./tools/play_earth.sh pack
./tools/play_earth.sh koi
```

The build step is only necessary after changing the source. The
`companions` preset starts with a sun conure and fox. The `koi`
preset starts underwater. For other
views, enable either or both independently, for example
`FRONTIER_CONURE=1 FRONTIER_FOX=1 ./tools/play_earth.sh flowers`.
The fox setting requests one to sixteen animals. `pack` requests the
maximum. `wildlife` uses all five land rigs. Set
`FRONTIER_WALKERS=fox,deer,spider,meerkat,humanoid` to choose the
order or repeat a name for multiple individuals. This overrides
`FRONTIER_FOX`. A nearby spawn site needs
open spot and dry ground for each fox. `FRONTIER_KOI=1` needs a nearby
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

On foot, **F5** saves the world and its inhabitants. Reopen the same
world and press **F9** to restore the saved group. Save after the last
blast finishes. The game does not autosave on exit. Creature state is
part of the same checksummed play file as terrain and water. Old saves
without actors still load. The host regenerates immutable models from
stable IDs and the world seed. It then restores the motor phases,
individual feet, current steering, physical segment state and broken joints.
An unloaded region has no background wildlife population or ecology.
The active group remains simulated until the session ends.

The motion lab isolates the controllers and contact cases. Open the
[film player](physics.html) after recording the eight studies. Each
MP4 and 3D replay is written under `output/engine/eval/NAME-68/`.

```sh
for animal in conure climber koi shore burrow pack injury collision
do
    ./eval visual --creature "$animal" --film || break
done
./eval visual --creature conure --stills
```

Once all eight movies and the five `--in-game` captures for `fox`, `koi`,
`wildlife`, `pack` and `conure` exist, run
`CREATURE_GALLERY=1 ./eval visual --creature conure --stills`.
It writes a static site to `output/engine/eval/creature-gallery-68`,
checks playback and chapter seeking in Chrome and checks phone width.
The [public films](https://drewphi.github.io/microvoxel-gallery/creatures/physics/)
use that layout. A link ending in `#climber/6` opens the sixth trial.

| Study | What the solver is doing |
| --- | --- |
| `conure` | Launches, banks, glides, loses a perch, and attempts a landing with one weakened wing. The bird is enlarged to make a recognizable parrot at this voxel pitch. |
| `climber` | Uses a bar and rails, pushes up, lifts a weight, balances on a floating deck, then falls mid-stride and gets up again. |
| `koi` | Generates thrust from tail motion, changes depth and turns across a current. |
| `shore` | Walks into water and switches to paddling as buoyancy replaces support through the feet. |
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
use **Fox + bird** or **Koi** in the desktop launcher.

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
new construction or dig a sloping tunnel. Earth’s free-roaming
meerkat uses the walking controller. It needs a digging task from
the game developer before it will excavate.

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
contact pairs. Neither includes world streaming, presentation or drawing.

The December 29, 2026 development run on a Ryzen 5 7640U used seed 68,
12 warm-up samples and 80 timed samples. Each sample advanced 1/60 s.

| Simulation | Workers | Median ms | 95th percentile ms |
| --- | ---: | ---: | ---: |
| Sun conure ascending | 1 | 0.020 | 0.021 |
| Swimming koi | 1 | 0.044 | 0.046 |
| Humanoid hanging from the bar | 1 | 0.144 | 0.206 |
| Humanoid balancing on the raft | 1 | 0.475 | 0.511 |
| 128 roaming foxes | 1 | 2.040 | 2.566 |
| 128 roaming foxes | 4 | 0.818 | 1.128 |
| 64 foxes running into each other | 1 | 2.366 | 2.821 |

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
terrain without sending loads back through the trunk. Limbs may
intersect one another, corners can clip, and sufficiently large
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
