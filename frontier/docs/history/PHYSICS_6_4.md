> **Historical record.** For 6.8 development follow the [current guides](../../DOCUMENTATION.md). Commands and priorities below belong to this snapshot.

# MicroVoxel 6.4 physics trial

[Sail USS Constitution](CONSTITUTION.md) with `tools/constitution_64.sh` for the separate life-size wind and wave trial.

Run these from `frontier/` on branch `6.4-changes`. Build with the Rust toolchain used for the project, a hardware Vulkan device and the checked-in Cargo lockfile. The measured laptop uses Rust 1.99.1. The 6.3 reference is revision `7de96c5eadd421b32d8f95e0aa7fc9d7451c821a`.

```bash
cargo build --release --locked --bin frontier --bin landscape
tools/world_64.sh
tools/hull_64.sh calm
tools/hull_64.sh beach
tools/hull_64.sh river
tools/hull_64.sh beam
tools/play_64.sh
FRONTIER_PHYSICS_64=1 tools/skip_63.sh flat
```

For a fresh mining save, `FRONTIER_WATER_ANCHORS=auto:16` requests up to sixteen generated reaches within 6 km of spawn. Availability depends on the seed and site. Existing worlds retain their saved survey. Explicit anchors are semicolon-separated world positions in metres, each in x,y,z order. Choose distinct physical falls. Ordinary nearby discovery stays capped at five. Larger fixed sessions share 3,072 airborne cells and can exceed the 90 Hz tick budget.

Choose one launcher at a time. The dedicated hull and mining launches retain independent saves. The hull is a trial fixture. The ordinary boat, weather and flight launchers still accept their 6.3 arguments. Set `FRONTIER_PHYSICS_64=1` to select candidate integrations for an existing launcher. In an unconfigured launch the switch is off. The shared math extraction and shader data layout apply to both modes.

## Ride the Jet Ski

Run `./tools/jetski_64.sh` for a sunny ride or append `calm`, `storm` or `gale`. You start aboard in open water. [Watch a ride](../../reference/physics64/jetski.mp4).

Hold **W** to accelerate and steer with **A/D**. Hold **Shift** for up to four seconds of boost and release it to recharge over eight seconds. Try tapping **Space** during a hard turn to slide the stern out, then release it to regain grip. **S** brakes and then reverses. **E** raises the bow and **Q** lowers it. Cross a wave at speed for airtime.

**C** toggles chase and handlebar views. Use the mouse to look around, scroll to change chase distance and press **Home** to recenter. **F1** shows controls and **I** hides the instruments. **R** resets the trip at the last deep-water checkpoint and turns you around.

This standalone trial uses a simplified planing model. Five points sample the live ocean, the stern intake loses thrust out of water, and the craft leaves impulses in the local wake simulation. A leading terrain probe stops the ride at shore. The trial has no dismount, hull damage or shared-world save.

## One shared world

Launch `tools/world_64.sh` after building. Click to capture the mouse. The seed 19 river, its active waterfall, the pickaxe, a rowboat and a parked DA62 share the player, world edits, weather, water and save slot. Custom designs also work with `FRONTIER_HULL_FILE=examples/punt.hull tools/world_64.sh` on a fresh slot.

| Action | Control |
|---|---|
| Row and steer | W/S and A/D |
| Leave the boat or board from alongside | V |
| Stand on the middle seat or sit back down | G near the seat. G still controls the landing gear in flight. |
| Inspect the shared scene | F6 reports body counts, mass, momentum, kinetic energy and pending simulation time in the terminal. Aim at a detached solid for its saved number. |
| Rise in water or dive | Space or Ctrl |
| Toggle walking and free camera while ashore | F |
| Mine | Hold middle mouse for repeated swings |
| Collect or release nearby fragments | Hold [ or ] |
| Throw a collected fragment | Hold Y for up to 0.8 s and release. A blocked launch leaves it in the bag. |
| Visit the parked plane or return alongside the boat | F8 or F10 while outside both vehicles. These are explicit sandbox travel shortcuts. |
| Board the DA62 by the door or exit when stopped | F7 |
| Checkpoint or reload the entire scene | F5 or F9 |

Use `FRONTIER_SHARED_SAVE=output/play64/another.bin tools/world_64.sh` for a separate slot. Startup loads and clean exit saves `output/play64/shared-19.bin` by default. Only a new world creates both vehicles. The aircraft can be destroyed. To preserve a checkpoint across later play, back up the slot before launching. Keep older worlds in their original launcher.

The shared save includes one vehicle section (`FVFLEET2`, with a reader for `FVFLEET1`) under the mining checksum and atmosphere envelope. It records the unloaded passenger spin or seated mass, hull geometry, oar hinges, aircraft, wreckage and control ownership. The scene records its integer tick and fractional or overdue time. Older fleet records start a fresh scene clock while preserving their local solver phases. The shared water record carries the ocean and wake clocks once. Terrain and runway identity are checked before exchanging the live scene. Active water tiles use `FVPOND02`. Tagged debris stores each material. Use 6.4 to reload new records. An older chip without material metadata retains its earlier mass model.

### Record a shared-world issue

Run from `frontier/` with a new directory for each recording.

```bash
tools/trace_64.sh record output/first-trip
tools/trace_64.sh play output/first-trip
```

A 96-tick recording exercises rowing, standing and sitting, swimming, runway travel and cockpit controls. Play it with `tools/trace_64.sh play reference/physics64/deck-trip --width 640 --height 360`. The comparison uses exact field hashes. A changed solver or different floating-point behavior can cause a mismatch.

Click once and use movement, look, the left or middle mouse button, rowing controls, gathering, throwing and the vehicle shortcuts. Press Escape to finish even if the normal HUD still lists settings. Playback stops automatically. Use the same executable and repeat any simulation options. The wrapper copies the starting save and optional hull into the recording directory. Both runs autosave to temporary copies. Recordings can contain world data. Keep them private if the save is private.

This diagnostic mode advances 1/30 s per rendered frame. It waits for pending mining and local water work and uses the replay weather schedule. It excludes settings, editor actions, instrument pointer input, F5/F9, screenshots and key repeats. It ignores live motion during playback. New `FVINPUT3` recordings check the tick, capture state and input bytes before dispatch. They also track focus resets and inspection. Clean shutdown writes the tick count. The terminal reports the first divergent tick (starting at zero) and field group. The six original checks cover camera and seat, vessel, terrain, mining and debris, aircraft and water counters. The five additional groups cover held controls and clock, walking pose and velocity, weather and wind, native wake heights and falling water cells. Old `FVINPUT2` recordings still compare the original six groups. These checks sample physical state and do not certify identical pixels or worker scheduling. Keep diagnostic mode out of timing comparisons.

### Sustained rendered river

Run `python3 -B tools/soak_64.py output/river-soak target/release/frontier --seconds 1800` with a fresh output directory. This starts a real window with an isolated save. Leave the controls untouched. The report covers end-of-run simulation debt, observed frame intervals, weather and process memory. The camera travels with the drifting boat. Use the deterministic replay for identical inputs.


### Simulation order

In interactive shared play, elapsed time enters one scene clock. A clock unit lasts 1/720 s. The scene advances in six-unit slices, with up to twelve slices per presentation. Extra time waits for the next frame. Body and tool deadlines remain at 90 and 240 Hz. Fixed traces normally run four slices per recorded frame. Standalone 6.3 comparison routes keep their original scheduling.

For shared play, the JSON interactive_physics totals include restored scene time. Outstanding time includes fractional slices. A delayed frame has at least one complete slice left to process. Peak debt and delayed frame counts cover this process only.

The collision graph stores world-space centres, velocities, spin and inverse inertia. A single process ID namespace covers the loaded vessel, aircraft, loose solids, chips and wreckage. New objects and restored copies get fresh runtime IDs. Persistent inspection numbers continue to refer to detached solids. A moving-body batch groups simultaneous contacts by connected component. A second batch orders the interactions between loose solids, the vessel and wreckage. A rock can strike a moving, unpiloted DA62. The sweep uses both poses, stops the plane at the first hit and rechecks subsequent paths against that pose. Hits can detach live parts. A knocked plane resumes flight and braking integration. The walker, tool and parked plane still have their own interaction order.

Shared terrain impacts collect pieces from the actual removed cells. The solver carries pre-existing cracks into the new bodies. A stale support answer is retried against the new world. The work report measures the current session. The save stores the resulting physical state.

### Contacts and restore boundaries

The shared scene checks the space between the hand and target before gathering, dropping or throwing. A pick can push the hull. It cannot cut the vessel. A moving hull can strike a stationary swimmer. The upright character receives friction when standing on a loaded contact and releases it on a jump. Vessel and wreckage sweeps check individual occupied cells against loose rigid solids. Translation uses continuous overlap intervals. Rotation is subdivided and the first impact can shorten the remaining motion. An isolated dry rock and wreckage pair can continue to a second stationary target after impact. A conservative volume check stops this continuation near terrain, water, other moving actors or a nearby hull. Longer chains remain approximate.

The checkpoint drains support, split and local water work. If the local water worker disconnects or misses the five-second checkpoint deadline, its reply channel is retired. The checkpoint retains the original fluid state, pending edits and unspent time for retry. A rejected fresh support computation fails the save and keeps its cuts pending. It keeps admitted solver time. Time spent outside the game, held controls, a partially charged throw, camera pointer grabs and graphics uploads are transient. Reload reconstructs the scene and clears the live controls. A swing that already began has physical state in the tool record. Collected pieces keep their materials and mass. The bag contributes to the seated load and changes the walking speed and reaction to contact.

## Mining and aircraft controls

### Build from salvage

In `./tools/play_64.sh`, collect matching solid fragments with **[**, then press **J** to preview a deck. Aim at an exposed edge within 2.35 m. **K** places a strip from the available material and **J** leaves build mode. The footprint must be loaded, empty and clear of actors. A successful placement consumes whole matching pieces from the bag. The new terrain can immediately fail under load. Authoring undo applies to static blueprints, and gameplay construction uses physical inventory.

The [native project guide](PROJECTS.md) covers the bridge, lodge, dam, rotor, headless runs, scene queries and project checkpoints.

The [optional levering trial](PROJECTS.md#what-to-inspect) uses the same material bonds as the strike. Start with `FRONTIER_PICK_PRY=1 ./tools/play_64.sh` to try it. Standard swings remain the default.

### Large collapses and save recovery

Before replacing an intact 6.4 play slot, the engine retains its last verified generation as `.previous`. On recovery check the warning and the last edits before continuing. An unknown file format is rejected.

The [moving-camera trials](PROJECTS.md#qualification) report longer frames than the fixed cameras below. Keep the two measurements separate.

In standalone interactive 6.4 mining, 128 or more moving bodies can run on a background thread. One batch owns a snapshot of the terrain, contacts, air and published water state. It publishes the complete result together. Terrain changes, strikes and replacement bodies invalidate stale work. Walking, aiming and saving use the last published state. A checkpoint never includes a partially evaluated contact batch. The game continues to render while the solver works. Under sustained overload, detached objects can move in slow motion. Fixed replays and shared vehicle worlds retain synchronous contacts.

Run `./tools/grove_64.sh` to watch a live cut through three generated trunks. Use `./tools/grove_64.sh ridge` for three isolated conifers or `./tools/grove_64.sh six` for the denser six-tree shoreline. The camera stays fixed and the cut fires two seconds after play begins. The launcher uses an unsaved scene. To measure it, run

```bash
./tools/grove_64.sh --frames 540 --warmup 5 --report /tmp/frontier-grove.json
```

The trial prints wall time since the cut, rigid body count, and the height in meters and tilt in degrees of each large piece. Check the first visible movement, all three tilts at two and four seconds, frame percentiles, and the worst frame around release and landing. A high presentation rate alone can hide stalled objects. The camera and cut are scripted. The normal support worker, contacts, gravity, fracture and native rendering determine the fall.

The [20-second clip](../../reference/physics64/grove.mp4) samples the live game window at 30 FPS and plays at normal speed. These are game frame intervals measured during the full takes on a Radeon 760M at 1280×720 with 6 km visibility. The report drops six startup observations. These fixed viewpoints benefit from native frame reuse. Camera travel and other hardware can give different results.

| Scene | Frames | Average FPS | 99th percentile | Longest frame |
| --- | ---: | ---: | ---: | ---: |
| Lakeside, three trunks | 474 | 60.2 | 17.68 ms | 23.42 ms |
| Ridge, three trunks | 464 | 60.2 | 18.70 ms | 23.22 ms |
| Shoreline, six trunks | 644 | 60.1 | 20.22 ms | 41.88 ms |

With a stationary camera, a change confined to woody plants can reuse native terrain hits. This requires the same ground source and air above ground cover in both snapshots for every changed override. Standing vegetation is redrawn. Moving the camera or changing the ground invalidates the result. Set `FRONTIER_NATIVE_FRAME_REUSE=0` to compare against full redraws.

Mature trunks begin rotating around the cut. A stationary pivot can only convert the actual drop in center of mass into additional kinetic energy, even when a collision truncates the swing. For blunt impacts on wood, the wood present in the local seven-cell-wide contact region limits the energy available for excavation and bond failure. Compression absorbs work before bonds break. Focused tool hits retain their own path. Detached pieces share batches of up to 128 native transforms, with separate per-piece visibility and shadow flags.

When at least 256 timber splinters coexist in a standalone session and fewer than 128 other bodies are awake, limbs and other heavy objects advance on the foreground clock. Splinters of up to 32 wood cells plus foliage run separately against terrain, wind and water. In overload mode they sweep against snapshots of larger detached bodies and land on settled pieces. Large bodies receive no recoil from these chips, and chip-to-chip collisions are skipped. They retain their individual geometry and save records. Sleeping chips remain available for walking and mining. A distant fixed waterfall can show its previous complete frame while the next transport step runs. The game joins that work before the next scene update or checkpoint.

For a repeatable tree fall, run the ignored renderer test `native_tree_last_hand_strike_falls_and_rests` with `FRONTIER_PHYSICS_64=1`. Its physics timings include waiting for fracture jobs. To measure interactive stalls, repeat the same camera and frame count from separate copies of a checkpoint. `FRONTIER_PHYSICS_TIMING=1` reports foreground time spent running or submitting contacts and publishing results. Use frame intervals and the rigid-body clock together to distinguish responsiveness from simulation throughput.

During ordinary 6.4 play, saving retains one validated prior generation beside the primary slot with a `.previous` suffix. If the primary has a torn record or bad checksum, loading that generation gives a warning about missing recent edits. A seed mismatch still fails. Protect both files before changing versions.

To measure moving views, use `./tools/grove_motion.sh 3` or `./tools/grove_motion.sh 6 --repeat`. Each uses a disposable scene, real walking input and camera turns. Read the reported cut-to-one-degree interval alongside frame times. A trunk can still stall later. Inspect the tilt logs and test repeated cuts separately from single cuts.

The automatic waterfall message identifies the selected reach. The next startup message confirms that the play session loaded before the window and GPU are created. On Linux, if startup ends with a segmentation fault, check the corresponding process and library with `journalctl -k -b --grep='frontier.*segfault'`. Keep the original save when diagnosing a failure.

### Controls and checkpoints

In `tools/play_64.sh`, press **F** to switch to walking. Hold **Ctrl** to crouch under low ceilings on dry ground or in shallow water. This lowers the head and camera by up to 0.625 m and limits speed to 2 m/s. The player stays crouched under an obstruction after release. In swimming depth Ctrl still dives. Look down at loose chips. Hold **[** to gather and **]** to put them back. The bag holds 12 litres of whole fragments within 1.85 m reach. Their cells and colors survive a save. Carried mass changes walking speed. Foot contact pushes loose pieces during walking. Larger rubble can still block the passage. Aim at a detached rigid body and press **F6** for a terminal report of material counts, mass, inertia and bounds. The saved object number follows that piece through a mining reload. The separate runtime ID changes on load so pending contacts cannot bind to a restored body.

In native 6.4 mining, **F5** saves the terrain, tools, debris, water, atmosphere, player camera and walking controller. **F9** restores them, discarding cuts made after the save. Finish pending edits and teleports first. An explicit checkpoint stops an unlocked camera route. Locked benchmark routes keep the saved player separate. The optional FVFEET01 record adds 188 bytes. Older saves without this record use the launch position. The river launcher reads its configured save on startup and writes on clean exit. Without an explicit world path, manual checkpoints use `output/play64/mining-{seed}.bin` with no automatic load or save.

During a 6.4 flight, **F5** writes a checkpoint under `output/play64/` by seed and model. **F9** loads it while aboard the same model. This includes the camera, aircraft, detached wreckage and, when present, the analytical ocean and local wakes. Terrain must still match. Wait for pending support cuts to finish. The live weather session restores the forecast, clock debt and interpolation history. Finite spillways, shoreline experiments and edits to the world still have separate lifetimes. Loading clears held keys. Use a separate save directory for older builds.

## How to try the hull

Click to capture input. W and S drive the oars forward and backward. A and D steer. Try a calm launch before running beam or gale. Press L to load 72 stone cells on one side. J moves them to the opposite side and K unloads them. Look for the list, the shape of the cargo and the position of the waterline. H removes nine actual floor cells. Let water enter for a few seconds, press F5 and watch how the load affects draft. H again patches the opening. Hold B to bail. F9 returns to the saved hull and sea state. R resets the hull. M attaches or releases a line near the launch buoy. Row into the bank in the beach launch.

Try `FRONTIER_BOARDING=1 FRONTIER_OAR_HINGES=1 tools/hull_64.sh calm`. Click to capture input. Press **V** to step over the side, hold **Space** to swim up and use **Ctrl** to dive. Move alongside an upright boat and press **V** again to board. Reboarding requires a seat within 2.15 m horizontally, 1.85 m vertically and a relative speed below 8 m/s. The unattended hull keeps moving and flooding. Controls, cargo, bailing and hull saves require a seated player. **R** resets the trial and returns you to the boat. The seat and gunwale transition is instantaneous. Hull collision uses the current pose with native plank cells. The oars do not strike swimmers and the boat cannot act as a walkable moving platform yet.

For dynamic sweep, launch `FRONTIER_OAR_HINGES=1 tools/hull_64.sh calm`. Keep the flag when loading a hinged save. A motor drives each oar about the pin with a 95 N m torque limit and a 150 W power limit. The downward dip still follows the stroke cycle.

These are controlled actuator inputs. Loading supplies external mass, patching supplies planks and the pump removes water. There is no connection to a player inventory. The line is an invisible unilateral constraint at the bow with a maximum pull of 2,600 N. The stock hull starts with an 85 kg rider, two driven blades and one vented hold. The submerged blade cells determine the working area and pressure centre. Automatic loading and bailing run only in the fixed trial replay.

## Build a different hull

From the `frontier` directory run the following command.

```bash
FRONTIER_HULL_FILE=examples/punt.hull FRONTIER_OAR_HINGES=1 tools/hull_64.sh calm
```

Copy [the punt file](../../examples/punt.hull) to try new designs. Each line specifies a material or role and two inclusive XYZ corners. One cell is 6.25 cm. Positive Z points forward. Boxes can fill a single cell. Change the timber, its paint or the material, or move the walls. The punt uses the stock timber count but a different footprint. Mass, centre of mass, inertia, contact points and displacement follow the model. A stone shell can float if the air volume is large enough.

The importer accepts up to 64 KiB within X ±10, Y 0…9 and Z ±26. Supply a solid seat over X −3…3, Y 5, Z −2…2 and leave the space above clear. Keep one connected structure and at least one hold. Compartments must remain identifiable through all supported ballast and breach configurations. A `lid` marks a virtual closure over an upward opening. A `port` marks exterior blocks removed by H. A `cargo` box identifies space for stone ballast mirrored by J and L. The loader checks all cargo and breach combinations before launch. F5 embeds the source in FVHULL07. F9 reloads the saved design even if the launch file has since changed. Blade mounts, the seat and the drag calibration are common to the trial. There is no freeform in-game construction tool yet.

To try a divided hull on a **new slot**, run the following command. Change the save name if the file already exists.

```bash
FRONTIER_HULL_FILE=examples/bulkhead.hull FRONTIER_SHARED_SAVE=output/play64/bulkhead.bin tools/world_64.sh
```

Press H to open the aft compartment. The watertight wall keeps the forward compartment separate. Each compartment has its own ingress, trapped air, venting, load and free surface. A pair of damped tilt modes approximates slosh. The mass calculation integrates the wetted depth of each run. Dry interior tests use occupied cell centres in the tilted hull. They exclude the exterior ocean from the player and loose fragments. This approximation has no breaking waves inside the boat. Sealed gas uses an isothermal model. `FVHULL09` stores compartment water, pressure state and surface motion when needed. `FVLOAD01` carries the bag load.

## State ownership

Paths under renderer are relative to `renderer/src/`. The core crate `physics/` depends on math types. Rendering, input, procedural terrain and worker management stay outside it.

| State and units | Writer and step | Readers and persistence |
|---|---|---|
| Interactive time in nanoseconds | Viewer in lib.rs passes elapsed duration to physics/src/presentation.rs. Admit up to 100 ms per frame and keep excess. Minimized intervals pause. | JSON interactive_physics tracks requested, admitted, outstanding and maximum debt. Fixed routes use their declared frame step. This is admission telemetry, not proof all downstream solvers drained. |
| Rigid time in 1/720 s units | physics/src/lib.rs Clock stores whole deadlines and fractional input. Detached solids use 8 units, boats and aircraft use 6. | Local actor clocks receive time from the shared scene in interactive play. A pick laboratory replay uses 3 units. The live pick stroke and the fluid worker retain their own accumulators. |
| Position, spin and inertia | World points use f64 metres. Body-local vertices and most velocities use f32. physics/src/mass.rs joins kg, centres and kg m² tensors. rotation.rs handles free drift and torque. | rigid_rotation.rs stores tensors per unit mass. flight_dynamics.rs and rowboat.rs pass physical moments to the shared rotation code. Contact arms are measured from the current mass centre. |
| Material | world/src/mechanics.rs supplies density. Tool and terrain bond rules use their own pigment conversions. | Keep calibrated plank density of 355 kg/m³ and character acceleration of 20 m/s². Gravity for flight is 9.80665 m/s². Rowing still uses 9.81. |
| Contact | falling_contacts.rs indexes body candidates, destruction.rs sweeps probes and rigid_rotation.rs bounds chord error. boat_bank.rs uses those sweeps and physics/src/contact.rs with a fixed boundary. | collision_cache.rs checks world lineage and revision. Each sampled native cell has a validity bit. A statically supported body stays in query results. Body-specific resting and fracture rules remain. |
| Character and tools | walking.rs owns physical eye and support. mining.rs owns stroke, terrain damage and dropped pieces. pickaxe.rs resolves the tool lattice. | The displayed eye may smooth a step. mining_tool_save.rs writes the physical state of the tool. Key state stays local. World edits invalidate the previous water and support observations. |
| Detached solids | falling_body.rs stores pose, velocity, world angular velocity, support and shape. displacement.rs finds trapped air. hydrodynamics.rs computes loads on wet faces. | falling_checkpoint.rs retains relative birth order, native pigments, cracks and timing. Absolute IDs are allocated per process. Dense and sparse pocket searches are distinct. |
| Aircraft | aircraft.rs steps controls and loads. flight_dynamics.rs applies section aerodynamics. aircraft_water.rs samples attached stations under the same mask that controls damage. | Fragment water loads live in fragment_water.rs. A detached node leaves the parent sample set. Aircraft cockpit, damage and control state have no unified world checkpoint yet. |
| Ocean and atmosphere | world_weather.rs publishes atmosphere snapshots. Fixed candidate replays without mutable weather checkpoints hold an early forecast until its epoch. ocean.rs evolves the energy grid and evaluates an analytical field. | Camera-relative integer shader addresses recover world-space phases. This extends the swell across the 6 km view. Atmospheric and hydraulic clocks remain independent. |
| Wet occupancy | medium.rs consults Surface plus World. voxel_waves.rs checks the shore and sea bands and falls back to canonical water. A solid lid stops the free-surface search. | A moving interface changes occupancy locally. It does not generate a river source. Drag uses the sampled current. Impact pressure distinguishes translating faces from pure spin. |
| Local wakes | voxel_waves.rs and wave_regions.rs integrate up to four local 128×128 regions when enabled. Each publishes whole-cell offsets plus a lighting residue. native_lattice.rs uploads changed regions into four 16 KiB slots. | The local domain is bounded. On overlap, the new region inherits heights, edge velocities and fractional transfers where columns agree. Cells outside the retained region are not a persistent global fluid grid. The impact detector still has a distance limit. |
| Finite flow | water_voxels.rs owns airborne parcels and spillway.rs owns film, inlet supply, pressure storage and downstream outflow. play_water.rs owns the local edit worker. | Pinned reaches run outside the camera. The film tracks debit separately from newly received volume. New and restored observations carry the same pending gate cells. Airborne terrain queries use tagged native pages. |
| Editable hull | rowboat.rs updates loaded mass and buoyancy. physics/src/hold.rs integrates partially filled layers. boat_river.rs checks generated water depth, and boat_bank.rs resolves soil contact. | boat_save.rs writes layout, water, body pose, angular motion, line state, stroke, integer time and ocean energy. Each opening samples the exterior head. Native water rays traverse a packed map of solid hull cells and liquid compartments. A single level hold uses a fractional plane. Tilted and divided rooms use the native dry-cell mask. Slosh uses two damped modes. |

## Save boundaries and rollback

* `tools/play_64.sh` uses `output/play64/river-19.bin`. The ocean and beach share `output/play64/hull.bin`. The channel has its own `output/play64/channel.bin`.
* To try a legacy world, copy a matching seed 19 save into an empty trial directory. Preserve the source. World readers recognize the earlier rigid prefixes and optional tool state. A newly written timed body uses FVFALL06. The optional native tool block uses FVPICK01. The hull session uses FVHULL04 and reads FVHULL03, with inner variants FVHULL05 for overflow and FVHULL06 for hinged oars. Older executables may reject these records.
* Saving a mining world drains outstanding support, split and local flow work. Saving the standalone boat does not serialize the rest of a world. Its F9 restore rebuilds the ocean and models, restores the saved wake regions after checking the water bed (older FVHULL03 files start with clear wakes) and restores the interactive atmosphere in new sessions. Exact replay claims refer to the specified scripted forcing.
* New 6.4 mining and hull files wrap the previous record in FVPLAYW1. Flight uses FVFLYW02. Retain the same climate configuration on load. Weather-off restores the solar clock only. Older files without weather keep the launch atmosphere. A weather save waits for queued work and includes outstanding clock debt. Static image captures with no live worker cannot export a live atmosphere. Input, GPU uploads and pending instrument images are transient.
* Stop at a checkpoint and keep the candidate save. Return to the original working tree or a build of the pinned 6.3 revision and use the untouched 6.3 save directory. Turning the candidate flag off alone does not restore the historical executable or reverse a save migration.

## Replay lanes

For an ordinary change, choose the affected subsystem. For example, run `tools/replay_64.sh focus hull` after changing buoyancy. Other targets are `mining`, `water` and `flight`. Each runs regular candidate tests only. Use `check` before integration or after changes to shared code. Run the relevant stress case when the risk involves scale or time. Reserve full repetitions and hardware comparisons for release decisions or a reproducible regression.

Compare the same workload before and after on each device. Record adapter, driver, resolution and both build hashes. Separate differing trajectories from matched work. For a timing spot check, start with one affected route and one resolution. Short results are diagnostic. A laptop result alone cannot establish performance on other GPUs. Keep simulation results independent of adapter, frame rate and worker count. Avoid per-device branches and quality changes.

```bash
tools/replay_64.sh check
tools/replay_64.sh scale
tools/replay_64.sh gpu
tools/replay_64.sh smoke
tools/replay_64.sh mixed
tools/replay_64.sh wing-smoke
tools/replay_64.sh wing-mixed
```

The check lane includes both switch states and integration tests. Scale includes expensive ignores. GPU requires real hardware. Smoke runs 1,080 presentations and mixed runs 54,000 at 30 Hz. The renderer library tests use a reduced compiler optimization setting for build turnaround. Only the separate uninstrumented release executables are used in frame-time comparisons.

The mixed run drives a scripted seed 19 reach. It checks the integer water balance every frame. The original and restored histories run together after the breach. The second half's frame times therefore include two worlds. Identical checkpoint bytes are required after each remaining segment, including a segment in which one history observes the river from six kilometres away. This is a headless test with a tethered hull, scripted rock insertion, a constructed slab and partial gate, a wet capsule and a DA62 left aileron lattice with stone material. It does not exercise a player boarding, an inventory transaction, a full aircraft crash, or the camera-dependent rendering path.


### Aircraft river replay and work reports

The wing variants keep the same timing and gate sequence. They release a detached DA62 station over water, checkpoint the wreckage in flight, restore it in a separate history and compare the two outcomes through impact. The fixture initiates the detachment. The field tests for a parked wing collision exercise release under contact separately.

A shared-world report uses a fresh save path for each run. For example, run the following commands from this directory.

```bash
slot=$(mktemp -d)
FRONTIER_SHARED_SAVE="$slot/river.bin" tools/world_64.sh --frames 180 --uncapped --warmup 0 --report "$slot/report.json"
```

* `scene_cpu_ms` contains cumulative wall times inside scene updates. The falls group includes transport, parcels, bed updates and packing. These times overlap other threads and GPU work.
* `water_work` reports active source count, wet film columns and the water tick. The game can publish at 120 Hz while the river transports water at 90 Hz. A fixed river reuses an unchanged publication only while the world revision, water tick and output mode all match. A restored river generates a fresh upload.
* `wake_impulses` accounts for momentum requested, deposited, rejected and still queued. The residual includes the vertical component the shallow layer cannot store. The radial projection describes lateral motion from a vertical hit. Values in fields ending in `_ns` inside this object are newton-seconds. They describe the initial kick before subsequent damping. Pressure events without a specified impulse are excluded. These session counters reset on restore.

### Rendered shared-world endurance check

Run a single 20-second lap first. Each invocation needs a new output directory. The longer command visits 90 mining targets in the same world. Both use a private save inside the output directory.

```bash
python3 -B tools/mixed_64.py output/trial-lap target/release/frontier
python3 -B tools/mixed_64.py output/trial-long target/release/frontier --cycles 90
```

A lap rows, shifts cargo, breaches the hull, patches and bails, disembarks into water, boards the parked DA62, walks to a dig site and mines. It uses sandbox travel between locations and resets the vessel. Weather and terrain edits carry over. Check `run.log` for each lap's activity and `summary.json` for throughput, memory, time accounting and the final checkpoint size. The fixed 30 Hz input schedule can run faster or slower than wall time. Use `tools/soak_64.py` for wall-clock debt.

The report's `input_to_present` interval starts at the oldest input dispatch in each batch and ends when present returns after a simulation step. Percentiles cover the latest 4,096 batches. The count and peak span the run. This excludes device polling before dispatch, GPU completion and panel scanout. Scripted and live inputs are labeled separately.

The new waterfall checkpoint section (`FVSPL002`) includes pending landing disturbances and the update clock. The reader accepts `FVSPL001` with empty pending disturbances. Keep a copy before opening a world if you need to return to an older binary.
