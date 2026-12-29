# Make a procedural creature from JSON

Start with the [jewel beetle](examples/beetle.json). Its body shape,
six legs, colours and articulated head come from that file. The same
solver also walks bipeds and quadrupeds. Try the [kingfisher](examples/kingfisher.json)
for flight and the [rainbow trout](examples/trout.json) for swimming.
The [newt](examples/newt.json) carries its back legs on a bending spine.
The [adder](examples/adder.json) uses the spine alone to move.
There is no animation timeline.

In the desktop launcher, drop a local `.json` file into the menu.
The launcher checks the model, chooses a matching habitat and shows
its name. Press **Go** to use that definition for this session.
Drop the file again after editing it. No files are installed by the import.

Inspect any model in the lab. Use `--film` for a recording or omit
`--play` to get an interactive HTML replay.

```sh
./eval visual --model creatures/examples/kingfisher.json --play
./eval visual --model creatures/examples/trout.json --film
./eval visual --model creatures/examples/beetle.json --seed 69
./eval visual --model creatures/examples/adder.json --play
./eval visual --model creatures/examples/newt.json --play
./eval visual --model creatures/examples/trout.json --in-game --film
```

The last command records six seconds in Earth. It chooses a fixed habitat
from the file, checks that the game actually spawned the named model
and writes `output/engine/eval/custom-earth/custom.mp4`. A new custom
recording replaces the previous one.

From `frontier/`, build the launcher once and try the sample.

```sh
./eval quick launcher
./tools/play_earth.sh beetle
./tools/play_earth.sh kingfisher
./tools/play_earth.sh trout
```

Change a copy of the file and run the same binary with the edited copy.

```sh
cp creatures/examples/beetle.json /tmp/walker.json
./tools/play_earth.sh creature /tmp/walker.json
./tools/play_earth.sh creature creatures/examples/adder.json
./tools/play_earth.sh creature creatures/examples/newt.json
./tools/play_earth.sh creature fly creatures/examples/kingfisher.json
./tools/play_earth.sh creature swim creatures/examples/trout.json
```

**F2** selects a creature. Steer with the arrow keys, or aim at the
ground and press **F3** for a walker. **Page Up/Down** change altitude
or depth. **F1** releases it. Use **F5** on foot to
save. **F9** in the same world restores the original definition and
motion even if you have since edited or moved the file. Wildlife
presets and imported models in the same world share one save slot.
Saving another group there replaces the previous one. Start a fresh
session to see the new definition.

To compare individuals in a mixed group, set both environment variables.

```sh
FRONTIER_CREATURE_FILE=/tmp/walker.json FRONTIER_WALKERS=custom,fox,custom ./tools/play_earth.sh companions
```

Each slot has a stable identity. Multiple custom slots share the file
and generate distinct individuals. The built-in beetle is the fallback
when the file variable is absent. An unreadable or invalid file stops
launch with an error. Walkers still need an open, dry spawn site.
Set `FRONTIER_FLYER_FILE` and `FRONTIER_SWIMMER_FILE` to replace
the bird and fish when those slots are enabled. One flying and one
swimming slot are available alongside up to sixteen walkers.

## Coordinates and dimensions

All lengths in the file are in **cells**. Local +X is forward, +Y is
up and Z runs across the body. The model origin is the centre of the
trunk's local frame. The host chooses the physical cell pitch. Earth
uses its native world pitch. A walker on a level surface starts with
its origin `clearance` cells above the floor.

| Field | Meaning |
| --- | --- |
| `version` | Use 1 for this format. |
| `controller` | `walk` (default), `fly` or `swim`. |
| `name` | A short printable name of up to 48 UTF-8 bytes. |
| `density` | Default mass density in kg/m³, 25 to 3000. Flyers can use values down to 1. |
| `clearance` | Rest height of the trunk reference point, 1 to 32 cells. Legless crawlers can use 0.5. |
| `stride`, `lift` | Horizontal step length and maximum lift, 0.25 to 20 and 0.25 to 12 cells respectively. |
| `swing_seconds` | Nominal paw transfer time in seconds, 0.04 to 2. |
| `palette` | A map from paint name to two colours in `#RRGGBB` syntax. Pigment varies between them by individual. |
| `body` | Ordered solid ellipsoids in trunk coordinates. Later colours replace earlier ones without duplicating mass. |
| `legs` | Two to twelve for walkers after expanding pairs, two for flyers, empty for swimmers and legless crawlers. |
| `chains` | Up to 24 links total. Optional for walkers. See the required order for wings and fins below. |

For example, this shape can be one entry of `body`.

```json
{"center":[-2,1,0],"radii":[4.2,1.9,2.8],"growth":[1.1,0.9,0.8],"paint":"shell"}
```

Centres are integer triples. The solver places a cell wherever the
sum of squared normalized distances along X, Y and Z is at most one.
A radius of 0.5 on every axis gives a single voxel. Each radius gains
`growth × (bulk − 0.5)` cells, with bulk in [0, 1] derived from the
seed. Growth is optional and may be negative. Keep effective radii
between 0.25 and 12. Test small and large individuals to catch accidental
gaps. Parts stay rigid even when the painted shape has disconnected islands.

## Legs and appendages

```json
{"pair":true,"socket":[2,0,1.5],"foot":[6,6],"pole":[0,1,0],
 "lengths":[4,6],"group":0,"paint":["throat","legs","joint"]}
```

The socket uses trunk coordinates in the straight rest pose. The two foot coordinates are X and Z.
At rest a foot centre sits half a cell above the floor. The knee
bends toward the pole direction. The two bone lengths must be whole
numbers from 1 to 24. At rest their flexion must be within 0 to 157
degrees. Leave some slack so a paw can reach uneven ground. A mirrored
pair reflects the socket, foot and pole across Z and flips the low bit
of the gait group. Alternate groups along the body to alternate support.
Omit `pair` for an individual leg. Paint names apply to the upper leg,
lower leg and paw in that order.

Use an optional per-leg `density` array such as `[430,850,1250]`
to give those three parts separate densities in kg/m³ (1 to 3000).
`upper` and `lower` accept arrays of shape records. They add
volume or paint over the central rod. For either bone the first cell
centre is `[0,0,0]` and the next is `[0,-1,0]`. A paired leg mirrors
the shapes across local Z. For a two-legged walker, `boot` shapes
extend the foot. Keep every cell at Y ≥ 0. At Y = 0 each boot cell
can carry load. All other walkers use one contact per paw.

A chain begins at its trunk `socket`. Each link gives an `offset`
relative to the previous link or socket and a `shapes` array in the
new link's own coordinates. `motion` may be `follow`, `look`, `spine`
or `swing`. Use `swing` for a biped with a lateral shoulder socket.
`stiffness` controls the spring response. Choose 0 to 100. See the
example head for a complete chain. Give a link its own `density` from
1 to 3000 to change its mass without changing its appearance.

### Flexible backs and legless movement

With `"controller":"walk"`, one chain can use `"motion":"spine"`.
Each vertebra points toward the tail. Use `"offset":[-1,0,0]` for
one-cell spacing, or another distance from 0.75 to 4 cells along −X.
Choose `stiffness` from 1 to 100.

For a legged creature, place the legs in the straight bind pose as
usual. Each socket attaches to the trunk or the vertebra closest along
X. Ties favour the trunk, then the earlier vertebra. The newt starts
its spine at `[-1,0,0]` with one-cell spacing. The hind-leg sockets at
`[-3,0,±2]` attach to the second vertebra. They move with its rotation
and position. Foot placement, changes of slope and turning supply the
bend targets. The same attachments carry over to a passive fall.
`Rig::leg_parent` gives the parent index in the published pose array.

For a legless crawler, use `"legs":[]` and exactly one chain with
`"socket":[0,0,0]` and 5 to 24 vertebrae. Paint the head in `body`.
Use `clearance: 0.5` for a one-cell-thick body centred on Y = 0.
The horizontal velocity request steers a travelling wave of bend
angles. A longer `stride` lengthens the wave, more `lift` increases
lateral bending, and `swing_seconds` limits cadence. Start with the
adder's values of 3.5, 1.1 and 0.21. Actual speed depends on traction
along and across the scales. A free-falling animal can flex without
accelerating its centre of mass horizontally.

The crawler solves one mass per part and samples terrain contacts
at the painted cells. It approximates self-contact with one sphere
per part. Keep vertebrae narrow and close to their origins. The
controller lacks independent roll muscles and cannot reliably scale
vertical voxel faces. Use the articulated solver for separate rigid
segments, contact torques and severing.

### Wings and fins

For `fly`, supply four chains in order. The head and tail each have
one link. The right wing (+Z) and left wing (−Z) each have two.
Paint wings in the extended horizontal position. The model derives
lifting area from the cells at local Y = 0. Each lifting cell must be
outboard of its shoulder. The two links can meet at an edge but cannot
claim the same lifting area twice. Layers above and below add mass.
Inspect the loaded wing and the actual takeoff. A valid
shape may be too heavy to fly.

For `swim`, use an empty `legs` array and three chains. The tail
has three links. Each pectoral fin has one. The tail socket and
offsets point toward −X. The first fin extends toward −Z and the second
toward +Z. Keep their cubes separate in the resting pose so the same
water volume cannot contribute buoyancy twice. Density around 1000 kg/m³ gives neutral
buoyancy when fully submerged. Keep the gait fields in version 1
even for a fish. The swimming controller ignores the walking gait.

The loader rejects unknown fields, invalid numbers, unknown paints,
unreachable rest positions and excessive geometry. Limits are 16 KiB
of input, 8,192 candidate cells across the ellipsoid bounding boxes
and 2,048 occupied cells per rig. Parsing success alone says nothing
about balance, available force, clearance, natural proportions or gait.

## Integrate with Rust

Use the same call for all examples. Supply a trunk origin in metres,
the current terrain, and a velocity request appropriate for the medium.

```rust
use frontier_creatures::{blueprint::Blueprint, individual_seed, Drive, Flow};
use glam::DVec3;

let model = Blueprint::parse(json_text)?;
let seed = individual_seed(world_seed, actor_id);
let mut actor = model.spawn(seed, 0.0625, trunk_origin)?;
let mut poses = Vec::new();

// Once per 240 Hz tick in your host.
let command = Drive { velocity: DVec3::X * requested_speed, ..Drive::default() };
actor.step(&terrain, command, Flow { wind, current });
actor.poses_into(&mut poses);
for (part, pose) in actor.rig().parts().zip(&poses) {
    // Reuse part.cells and update the rigid pose for this frame.
}
```

Use `Creature::step_with_reactions` to gather the reaction on the water.
Apply those impulses after stepping the group. Use `push` for impacts.
The flyer takes the linear impulse only. A negative vertical request
asks for a landing. Zero speed in the air requests a glide. Use
`checkpoint::Motion` to restore the motor state into a fresh instance
of the same model, seed and scale. Store those inputs separately.
The common controller advances one actor. It does not resolve collisions
between different actors on its own.

For the [population and articulated solvers](README.md#choosing-a-physics-model),
use `model.build(seed, pitch)?` to get a `Rig` instead.
For more complex boots or arbitrary segment cell sets, build a
`Rig` directly in Rust. Different pitch values change mass, inertia and the
distance covered by a stride. Retune the gait when changing scale.
