> **Historical record.** For 6.8 development follow the [current guides](../../DOCUMENTATION.md). Commands and priorities below belong to this snapshot.

# Native game projects

An experimental project is a JSON file containing an empty or generated site, a camera, optional authored parts and an ordered schedule. The project runs against the normal native voxel world. No build step is required to change a project. Compile the runner once with `cargo build --release --locked --bin frontier` from this directory.

[Watch 24 seconds of live gameplay](../../reference/physics64/project.mp4) at normal speed. The four cuts show the bridge, lodge, finite channel and rotor with the motor off. Each take was captured from a separate running instance with the HUD hidden.

## Play and inspect

```bash
./tools/project.sh examples/bridge.json
./tools/project.sh examples/house.json
./tools/project.sh examples/arch.json
./tools/project.sh examples/dam.json
./tools/rotor_64.sh
```

These scenes are separate from your play save. In the bridge project a 9 kN load is applied to the deck twice. Between those measurements a pier is removed. Two subsequent loads test the remaining overhangs. The house project takes out two eastern posts at 2 and 6 seconds. The support solver determines which other cells fall. The dam project removes part of a retaining wall at 2 seconds in a small reserved channel. Its positive X end is a metered outlet.

The rotor is a separate wind fixture with a fixed axle. Press **L** for spring return with mechanical stops. Press **N** to switch between weather and steady wind, **R** to reverse the wind, **M** to toggle the motor and **B** to brake. Air forces are computed on exposed voxel faces and integrated with the shared hinge motor limits. Use `./tools/rotor_64.sh --walk on` to walk into the base or stall a paddle. The player acts as a stationary obstacle during each sweep. Press **F5** to save the mechanism to `output/rotor64/shaft.bin`. Press **F9** to reload it, including after a restart. Move away from the paddle if the saved pose would overlap you. The checkpoint covers the shaft and controls only. Weather and world changes are separate.

## Work without a window

See [programmatic project control](../../EDITOR.md) for a JSONL command stream, versioned edits, blasts, assertions, undo and redo, and opening a checkpoint in the game.

```bash
./tools/project.sh examples/bridge.json --headless 181 --query examples/queries.json
./tools/project.sh examples/dam.json --headless 150 --checkpoint output/dam-state.bin
./tools/project.sh examples/dam.json --headless 90 --restore output/dam-state.bin
```

A headless tick is 1/60 second. Zero ticks inspects the initial project. The runner writes a final JSON object to standard output. Diagnostics and scheduled changes go to standard error. A resume advances the requested number of **additional** ticks. Use a distinct checkpoint file. Keep the manifest identical, including whitespace. Checkpoints are for the headless project clock and are separate from ordinary play saves. Headless stepping uses the mining rigid solver with background work drained at tick boundaries. It does not run a display, interactive controls, regional weather or the entire vehicle loop.

The scene query reports units and coordinate frames. The [example query batch](../../examples/queries.json) also illustrates material properties, authored part membership, cell occupancy, a bounded histogram, a static ray and nearest part lookup. Static queries report the world after handoff. A matching voxel is identified by authored position and material. Replacing it with identical material can look like the original. Live dynamic poses are reported separately for up to 64 bodies, with run-local IDs. Do not reuse these IDs after restoring.

## Author in the volumetric Highlands

[The meadow gate](../../examples/highlands.json) places a stone arch over a timber gate. Its terrain layers clear a passage and lay the footings. The gate is removed at tick 180. Run a live preview or inspect the same cell before and after that tick.

```bash
./tools/project.sh examples/highlands.json
./tools/project.sh examples/highlands.json --headless 180 --query examples/highlands-queries.json --checkpoint output/highlands-gate.bin
./tools/project.sh examples/highlands.json --headless 1 --restore output/highlands-gate.bin --query examples/highlands-queries.json
```

Set `"generator": "highlands"` in a version 1 manifest to use the 3D field. The generator uses a 32-bit unsigned seed. Existing projects default to `eroded`. Both modes use native X and Z cell addresses in `site`. The optional Highlands field `site_y` sets the absolute native Y cell of the project origin, so a room can be placed under an overhang without projecting onto its roof. Sea level is zero. Omit `site_y` for the generated visible top. In Highlands, use explicit air terrain layers to clear plants or rock before placing parts. Every layer, footing and solid part counts toward the existing cell budget.

## Build a world from empty space

[The demolition project](../../examples/destruction.json) places a lookout on an anchored slab. At tick 120 a charge severs the central post. Step through the release or play it live.

```bash
./tools/project.sh examples/destruction.json
./tools/project.sh examples/destruction.json --headless 120 --query examples/destruction-queries.json
./tools/project.sh examples/destruction.json --headless 121 --query examples/destruction-queries.json
```

Set `"generator": "empty"` to start with air everywhere, including below Y zero. Use a 32-bit unsigned seed. The optional `site_y` defaults to zero. The GPU traces the exact authored voxel pages and skips terrain generation, vegetation and ocean resources. The sky is still visible. Water comes from explicit cells, tanks or a channel. A static water layer has no independent wave solver.

Use `anchors` to pin up to 4096 local cell positions. During a support search, a connected component is grounded if it reaches an occupied anchor. Removing the solid at that location breaks its connection. Refilling the site restores it. Parts are static until an edit triggers a support search. Place anchors inside your ground slab even when you use `foundation` to extend individual columns down to it.

A scheduled `{"tick":120,"op":"blast","at":[0,14,0],"radius":7,"impulse_ns":650}` uses local native cell coordinates. The charge cuts a sphere of radius 1–24 cells and ejects its blocking voxels as connected fragments within eight radial sectors. It rejects more than 128 direct fragments or a charge touching a reserved mechanism or water endpoint before changing any cells. The support solver independently releases unsupported pieces outside the charge. The impulse budget is 0–1,000,000 N·s, distributed by mass with a 20 m/s limit on each cell's radial contribution. Opposing contributions can cancel. The rigid solver applies the resultant at the charge center. This models a prescribed cut and ejecta. It does not compute a pressure wave or infer a fracture radius from explosive energy.

## Author a fixture

Start from [bridge.json](../../examples/bridge.json). Set version 1, the world seed, horizontal site in native X and Z cells, and eye and target in meters relative to the center of the datum cell. The default datum Y is the generated visible top. Parts use local cells. By default each part fills an axis-aligned box starting at `at`, with three positive dimensions in `size`. IDs are unique ASCII letters, digits, underscores or hyphens. A foundation extends downward to a blocking surface within 512 cells. In Eroded worlds it can clear generated grass. Placement rejects overlapping solid cells, occupied terrain and water. All parts are staged before publication.

The [stone arch](../../examples/arch.json) ([in-game capture](../../reference/physics64/arch.png)) uses a bounded 3D function. The [grotto](../../examples/grotto.json) ([in-game capture](../../reference/physics65/grotto.png)) uses the same sampler to change the generated terrain. Run these from `frontier/`.

```sh
./tools/project.sh examples/grotto.json
./tools/project.sh examples/grotto.json --headless 0 --query examples/grotto-queries.json
```

Optional `terrain` entries apply in list order before `parts`. Each entry has a project-local `at`, a `size` in cells, a blocking material, `water` or `air`, and a `field`. Use an air layer to excavate existing terrain. Within a field, `subtract` only masks writes from `union`. Cells in the opening keep whatever was there before. Terrain layers have no removable part ID. Use `parts` for named objects or foundations.

A field accepts up to 64 primitives, including at least one in `union`. Each primitive uses metre offsets from the box centre, in X, Y, Z order. Subtract `center`, subtract the horizontal displacement `lean` times the relative height, then divide each component by its corresponding `radii`. Lean defaults to [0, 0]. Centres and lean components have magnitude at most 1,000,000. Radii range from 1e-9 to 1e6. For absolute normalized coordinates x, y, z, the supported shapes include their boundaries.

| shape | inside when |
| --- | --- |
| ellipsoid (default) | x² + y² + z² ≤ 1 |
| box | max(x, y, z) ≤ 1 |
| diamond | x + y + z ≤ 1 |
| torus | (√(x² + z²) − 2)² + y² ≤ 1 |

Mounting writes native cells once. The sampler skips a box only when bounds prove the entire result. Uncertain regions subdivide down to voxel centres. All bounding boxes, including empty space, count against the shared project budget. A foundation grows down only from occupied bottom cells. Outside the boxes the landscape is unchanged.

The `mass` query uses the same half-open `min` and `max` as `bounds` and the same 4,096-cell limit. It returns the blocking cells’ kilograms, centre in metres relative to the datum cell centre, and a column-major inertia tensor about that centre in kg·m². Empty regions return null. Moving actors are separate from the world query.

| Action | When it runs |
| --- | --- |
| `load` | Sample a downward point load in newtons at a deck bottom cell. The axis is x or z. A section over capacity can fracture. The load lasts for this evaluation. |
| `remove` | Remove a complete matching part by ID, then check the remaining native supports. A conflicting edit is reported and left intact. |
| `blast` | Cut and eject a sphere of solids, then check structural supports. See [demolition](#build-a-world-from-empty-space). |
| `breach` | Open the supplied 24 × 12 × 10 cell channel at its dam. Reserve empty space at the optional local `channel` coordinate. |

Actions at the same tick run in manifest order. Tick 0 precedes the first simulation step. Projects are limited to 1 MiB, 1,024 parts, 262,144 bounding-box and footing cells and 4,096 actions. A query batch is limited to 64 commands and 64 KiB. These limits bound the project tools. They do not limit the size of a generated world.

### Structural model

Edited rectangular decks support vertical loading, bending and shear with simple bearings and cantilever overhangs. A standing walker contributes 85 kg plus carried material. Support checks use a sampled center-foot contact, at most ten times per second. Complex shapes fall back to ordinary structural support. The section model does not solve torsion, lateral bracing or arbitrary elastic assemblies.

### Relevant source

- [Project loader and command schedule](../../runtime/src/project.rs)
- [Native blueprint previews and authoring history](../../world/src/construction.rs)
- [Material calibration](../../world/src/mechanics.rs) and [beam stress](../../world/src/beam.rs)
- [Finite channel](../../world/src/dam.rs) and [wind rotor](../../runtime/src/rotor.rs)
- [Renderer adapter](../../renderer/src/project_host.rs) and [project checkpoints](../../renderer/src/project_checkpoint.rs)

## Qualification

Run the following commands individually after building. The first three measure frame intervals with a walking camera. The repeat trial removes three more horizontal slices from the stumps. Cutting a trunk after it has fallen is a separate case.

```bash
./tools/grove_motion.sh 1
./tools/grove_motion.sh 3
./tools/grove_motion.sh 6 --repeat --seconds 24
./tools/project.sh examples/house.json --frames 665 --warmup 5 --report output/house.json
./tools/project.sh examples/dam.json --until 240
FRONTIER_NATIVE_FLUID_REPAIR=0 ./tools/project.sh examples/dam.json --until 240
python3 tools/primary_visual_check.py --skip-build
```

`--until` stops the project schedule and channel after exactly that many ticks. The camera, player and already released bodies remain live. A structural action runs on a worker in the interactive viewer. Its prepared bodies and native terrain rows are discarded if another edit invalidates that revision. A camera recenter invalidates rows prepared in the old window. The headless runner performs the work synchronously.

### What to inspect

- **Bridge**. Check the recorded section and utilization for the 9 kN load. With the pier in place utilization was 0.083. After removal it reached 1.367 and released a section of 34 cells. The two later overloads released another 4,080 cells.
- **Water**. For the supplied finite channel, tick 240 held 231 of the initial 336 cells of water and the outlet had discharged 105. Checkpointing at tick 150 and resuming for 90 ticks returned the same final JSON as stepping all 240 ticks. A live replacement in the gate cancels the scheduled breach. The reserved source and outlet must remain open.
- **Mining**. To try levering after a full strike, launch `FRONTIER_PICK_PRY=1 ./tools/play_64.sh`. A seated point needs clearance and a supported stone edge. The collision sweep limits grip rotation to 0.15 radians and the torque budget to 60 N·m. One successful pry ends the swing. It remains experimental. In the one-meter scripted tunnel trial the original swing took 419 strokes in 380.27 simulated seconds. Levering took 415 strokes in 371.55 seconds and detached 79 cells through 59 work-bearing pries. Both retained 89 of 89 tool cells. The small benefit leaves pacing open for player review.
- **Collisions**. Overlapping moving bodies can separate by at most 1/16 of a voxel per correction. The split depends on inverse mass. This preserves the center of mass and adds no kinetic energy, but a glancing correction can change orbital angular momentum. Dense timber still uses one-way chip contacts as described in [6.4 physics](PHYSICS_6_4.md#large-collapses-and-save-recovery).
- **Saves**. Ordinary play keeps one verified generation alongside a slot as `.previous`. A recognized torn record can recover from it with a warning. Unknown file formats are rejected. This protects the save and leaves the reported startup crash under investigation.

The project editor supports save-local rigid labels and undo of whole simulation commands. The original headless summary still reports run-local IDs. General game rules, arbitrary jointed construction and a full uninterrupted vehicle and water route remain open. The [publication checklist](PUBLICATION_CHECKLIST.md) tracks those decisions.

### Local measurements on December 22, 2026

Release build on AMD Radeon 760M integrated graphics with RADV and Mesa 25.2.8. Native 1280 × 720, 6 km horizon, 6.25 cm cells, both filters off. Each run had its own process. Video capture was separate. These short measurements include presentation and exclude warmup.

| Trial | FPS | p50 ms | p95 ms | p99 ms | Max ms |
| --- | ---: | ---: | ---: | ---: | ---: |
| Walk and turn, one cut | 25.83 | 38.56 | 42.39 | 43.29 | 44.36 |
| Walk and turn, three trees | 25.18 | 39.68 | 43.19 | 44.61 | 45.20 |
| Walk and turn, six trees plus three recuts | 24.76 | 40.63 | 44.04 | 45.85 | 48.49 |
| Populated save copy, fixed view, 4,256 rigid bodies | 60.2 | 16.68 | 17.09 | 23.14 | 33.04 |
| House, fixed view with both post removals | 58.94 | 16.66 | 17.15 | 17.55 | 143.03 |
| Dam, fixed view with the channel stopped at tick 240 | 60.28 | 16.67 | 17.12 | 17.37 | 20.60 |

The house still stutters on large releases. The worst frame improved from 311 ms in the first synchronous version to 143 ms in the final local run. The single trunk reached one degree in 247 ms and slept at 37 degrees. Inspect its supports. The three-tree run reached one degree in 410–449 ms and finished at 81–92 degrees. In the six-tree trial the camera traveled 29.2 m, the first degree took 628 ms, and final trunk angles ranged from 45 to 103 degrees. Some pairs still had repeated contacts at the beginning of a step. The moving trials miss the proposed 20 ms p95. Use `FRONTIER_CONTACT_TRACE=1` for sampled support and moving-pair diagnostics. The launcher checks that motion started. Inspect the final supports separately.

In channel projects the finite simulation owns water transport. The normal local-flow worker is disabled for the scene to avoid simulating those cells twice. The unfiltered tick-240 image matched byte for byte with local fluid repair enabled, disabled, and with all native frame reuse disabled. The [native grove](../../reference/physics64/native-grove.png) also matched the earlier native capture. These comparisons cover two fixed views. The previously reported square boundaries in snow and open water still need reproduction.

The focused check ran 21 world tests, 53 runtime tests, one two-storey collapse integration, 36 renderer and physics checks and the separate optional one-meter tunnel trial. All 112 passed. Three ignored tests in the selected suites were left out. The GPU traversal checks covered 252 hit samples per edited view, 139 ridge hits and 322 river hits including 262 wet hits. The maximum observed depth difference was 1.45 mm across those views. This sample does not certify the entire terrain.

## Build a powered lift

[The mechanical project](../../examples/mechanical.json) runs a 60 Hz installation in an empty world. A motor and wind drive two counter-rotating shafts. A positive-displacement pump draws from one vessel and raises a wooden slider in the other. Replace its material with stone to see it sink, or set `torque_nm` to zero to isolate wind power.

```bash
./tools/project.sh examples/mechanical.json
./tools/project.sh examples/mechanical.json --headless 120 --checkpoint output/lift.bin
./tools/project.sh examples/mechanical.json --headless 120 --restore output/lift.bin
```

Read `mechanisms.tanks` and `mechanisms.shafts` in the output. The two water inventories should sum to 1.95 cubic metres within floating-point roundoff. Checkpoints store shaft angles and angular speeds, water volumes, float positions, velocities and sleep counters at full precision.

The optional `mechanisms` object accepts the following fields. Use unique mechanism IDs of 1–64 letters, digits, underscores or hyphens. All positions and sizes use native cells relative to the project origin.

| Field | Contract |
| --- | --- |
| `wind_m_s` | Constant world-space air velocity, default zero. Magnitude ≤ 150 m/s. |
| `tanks` | Each tank specifies `id`, minimum corner `at`, interior `size` and initial `water_m3`. Side lengths are 1–256 cells. Capacity reserves space for a fully submerged slider. |
| `slider` inside a tank | Optional centered block with `size`, solid `material` and initial `bottom_m` above the floor. Leave space for vertical travel and a gap for water beside the block. |
| `shafts` | Each entry specifies `id`, axle center `at`, solid `material` and vane `radius` of 3–24 cells. A shaft reserves a square of side 2 × radius + 3, three cells deep, centered on the axle. Positive rotation follows the right-hand rule around +Z. Set `pitch` to true for pitched vanes. Optional drive limits are `speed_rad_s` (±100), `torque_nm` (0–100000) and `power_w` (0–1000000), all defaulting to zero. |
| `gears` | Pair a `driver` and `follower` by ID. The signed `ratio` multiplies driver angular velocity. Its magnitude must be 0.01–100. Each shaft supports one gear pair. |
| `pumps` | One per independent `shaft` or geared pair. Positive turns transfer `litres_per_turn` (0.0001–10000) between distinct tank IDs `from` and `to`. Pumps act in manifest order. |

Up to 64 tanks and shafts combined share the project's 262144-cell budget. Keep the reserved interiors and shaft volumes empty on placement. The editor protects these volumes. A direct in-game change inside a reserved volume stops the whole installation on its next tick, preserving the player's edit and releasing the remaining cells as static world content. An unrelated edit leaves it running.

The model uses fixed axles, ideal gear constraints and vertically guided blocks. Air pressure acts on exposed faces. Gear engagement dissipates slip energy. Pump flow is limited by available shaft travel, lifting work, supply and capacity. Hydrostatic depth accounts for displaced water. A guide rests after 60 quiet ticks and wakes on transfer. Native occupancy changes only when the surface, slider or vane crosses cell boundaries. Use the continuous inventory for volume accounting.

Tank boundaries are implicit and the visible casings are separate authored parts. Removing a casing alone does not drain the vessel. Use the finite channel project for a breach. The installation does not model pipe turbulence, individual gear teeth or impulses from a moving blade to the player.
