# Phase 1 mechanics on 6.4-changes

See [the latest measurements](#continuous-play-and-destruction) for the no-reset route and the timber stress test.

## Play

Run from `frontier/` after `cargo build --release --locked --bin frontier`. The two play launchers use separate save slots. The rotor has its own manual checkpoint. The remaining examples are unsaved.

| Command | What to try |
| --- | --- |
| `./tools/play_64.sh` | Charge the pick fully and strike stone. Collect fragments with **[**, preview a deck with **J**, and place it with **K**. |
| `./tools/world_64.sh` | Use **V** to board, **F** to walk ashore and **F7** near the plane. Save with **F5**, then restore with **F9**. |
| `./tools/rotor_64.sh --walk on` | **L** attaches a spring at the current angle and adds stops at ±60°. **M** drives, **B** brakes, **N** selects steady wind or weather, **R** reverses wind. Press **L** again to free the axle. **F5** saves the mechanism and **F9** reloads it. |
| `./tools/project.sh examples/house.json` | Watch the releases at the two scheduled post removals. |
| `./tools/project.sh examples/bridge.json --until 155` | Inspect the deck with the pier removed before the second load. |
| `./tools/grove_motion.sh 6 --repeat --seconds 24` | Walk past six simultaneous cuts with three further stump slices. Examine the summary beside the JSON report. |

## Mechanics and limits

With `FRONTIER_PICK_DRIVE=1`, full swings can continue to draw work from the wrist through the contact arc. The motor uses the pick's remaining mass and inertia, with limits of 54 N·m and 350 W. It cannot start a stalled or recoiling pick. The surviving front voxel defines the aim point. Damage and ejected fragments come from the same cell and bond model. `FRONTIER_PICK_PRY=1` enables the separate levering experiment.

Construction consumes a matching stack only after validating the bag, target cells and current occupied volume. Predicting future collisions is left to the simulation. The rotor demonstrates a grounded hinge on an authored shape. The stone base and blades block a walking player. The blade sweep treats the player as a fixed obstacle and stalls the axle on contact. The shaft checkpoint in `output/rotor64/shaft.bin` restores angle, speed, controls, spring and clock. World edits and weather history remain outside this fixture. Its brake can hold a displaced spring until the torque limit is exceeded.

A ground contact releases when staying on the arc would require pulling the body down. Contacts interrupted during a pivot return the gravity work associated with the unused drop. A compact group of touching bodies can retain its shared downhill motion after an impact in the first quarter of a tick. This extra sweep is limited to half a cell and eight members in scenes with up to 64 bodies and 128 events. Larger cases retain ordinary collision impulses and bounded separation. Overloaded splinters still use one-way contacts.

A wide object entering an edited pool can now produce a pressure impulse with its center over land. Edited boat columns resolve the actual connected run at each probe. Only displacement in generated ocean columns contributes to analytical wave slope. Native play can restore the last verified backup if the primary file disappears. The earlier startup segmentation fault has no confirmed root cause.

## Reproduction

Run one command at a time. The project examples and grove routes use native 6.25 cm cells, 6 km visibility, scale 1 and no shading or voxel appearance filters. The reference laptop uses a Radeon 760M with Mesa 25.2.8. The timing summaries omit the first six frames. Capture footage separately.

```sh
python3 tools/primary_visual_check.py --skip-build
./tools/grove_motion.sh 3
./tools/project.sh examples/house.json --frames 665 --warmup 5 --report output/house-1.json
python3 tools/mixed_64.py output/mixed-review target/release/frontier --cycles 2
```

The mixed runner uses fixed inputs, sandbox travel and a vessel reset. It checks rowing, hull damage, flooding, repair, bailing, swimming, boarding, ground movement, mining and persistence. The runner needs a new output directory each time. It cannot substitute for unrestricted play or approval of mining feel.

## What changed on December 22

The fixed-camera renderer can reuse visibility outside the projected bounds of a solid edit. It checks patch ownership, including air overrides that change the shader path. A camera move still requires new rays. Conservative tree bounds reject tiles that miss the canopy and stump. Each remaining ray uses the same native geometry. No LOD, meshes, resolution scaling or filters were added.

| Release route, 1280 × 720 | FPS | Median ms | p95 ms | p99 ms | Worst ms |
| --- | ---: | ---: | ---: | ---: | ---: |
| House, two support removals, earlier run without local repair | 60.01 | 16.66 | 17.12 | 17.42 | 86.53 |
| House, local repair on both edits | 60.18 | 16.67 | 17.10 | 17.50 | 29.50 |
| Walking, three trees, tile rejection off | 26.27 | 38.03 | 41.35 | 43.75 | 44.64 |
| Walking, three trees, tile rejection on | 27.23 | 36.69 | 39.74 | 41.40 | 42.98 |

These are individual engineering runs before the final contact revision. Use `FRONTIER_NATIVE_SOLID_REPAIR=0` or `FRONTIER_FLORA_TILE_SLABS=0` to disable the respective optimizations. The three-tree GPU tile pass went from 4.87 to 4.20 ms median. Tracing alone took 22.84 ms with tile rejection on. The proposed 20 ms p95 moving target remains open. The native grove PNG matched the checked-in reference byte for byte. The bridge at tick 155 also matched a full redraw.

The powered follow-through initially looked promising. Once the swing clock accounted for the motion actually allowed by contact, walking 1.025 m took 433 swings with 53 dry swings, versus 419 with 7 dry swings on the ordinary pick. The ordinary swing remains the default. Both picks retained all 89 cells.

## Contact measurements at 95b3294

The moving solver records contacts that changed the motion after a second collision query. A stale prediction can no longer block the remaining motion of the whole group. The extra sweep checks terrain, rigid supports and moving neighbors. Contact diagnostics retain at most 129 applied events per step, including the overflow marker.

| Walking route | FPS | Median ms | p95 ms | p99 ms | Worst ms | Cut to 1° |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Three trees, 15 s | 26.15 | 38.23 | 40.65 | 43.33 | 44.54 | 394–430 ms |
| Six trees, three more cuts, 45 s | 25.36 | 39.47 | 42.70 | 44.02 | 45.49 | 533 ms |

All three large bodies slept in the first run. Five of six slept in the second. One still rocked on two supports after 45 s, ending at 77.2° from upright. The camera traveled 17.61 m and 55.57 m respectively. These moving routes have a much higher GPU cost than the fixed-camera demonstrations.

```sh
./tools/grove_motion.sh 3 --seconds 15
FRONTIER_CONTACT_TRACE=1 ./tools/grove_motion.sh 6 --repeat --seconds 45
FRONTIER_PHYSICS_64=1 cargo test --release --locked -p frontier-renderer --lib ten_metres_inside_a_live_tunnel_in_one_hour -- --ignored --test-threads=1 --nocapture
```

The ordinary pick traversed 10.2125 m in 2,391.4 simulated seconds with 2,673 swings, 126 dry swings, 115,228 mined cells and 6,349 chips. All 89 tool cells remained. The controller targets a 12 × 33 cell face (0.75 × 2.0625 m), walks, crouches and continues cutting from inside. This proves passage for that controller. It does not certify a uniform tunnel cross-section. The powered experiment before the final contact revision traversed 10.025 m in 2,464.43 s, with 406 dry swings out of 2,779 and an intact pick.

The two-cycle mixed run completed 40 simulated seconds in 42.40 wall seconds, with ten pick impacts. Bailing reduced hull water from 36.4 to 13.6 L on lap one and 36.3 to 13.5 L on lap two. A separate 150-frame launch from a local copy of the populated river save loaded the reported waterfall, ran and saved successfully. It reported 4,256 rigid bodies, 59.72 FPS, 22.03 ms p95 and 45.75 ms maximum. The startup fault remains unreproduced.

[Watch the two live captures](reference/physics64/mechanics.mp4) from the fixed cameras in `tools/grove_64.sh` and `tools/project.sh examples/house.json`. The clip shows three trees falling and a roof dropping as supports are removed. The recording uses 30 fps at normal speed. Use the walking measurements above for camera motion.

## Continuous play and destruction

Run the following from `frontier/` with a fresh output directory. The game saves its own shared world inside that directory.

```sh
python3 tools/mixed_64.py output/continuous-review target/release/frontier --continuous
```

The script rows, shifts cargo, breaches and repairs the boat, bails, enters the water, travels to the parked DA62, boards, disembarks, walks, mines, collects debris, returns, throws the debris and boards the same boat. It uses **F** and ordinary flight controls to cross the valley. It checks the boat clock and bounds the camera travel per flight tick. It uses neither travel shortcuts nor a boat reset. This one-minute check omits the 30-minute storm and endurance requirements in the [release plan](PLAN_6_4.md).

Two-point supports now account for rolling resistance when a body hangs below its supporting edge. At a turning point the weight still has to be supportable on the next tick before a body sleeps. When a cluster gets stuck against the ground during the first quarter of a tick, the solver can also carry its remaining rotation around that contact. It preserves angular momentum about the contact, limits tip travel to half a cell, and rejects energy gains, tensile or excessive tangential reactions, and collisions against the terrain or other bodies. Members can separate on the next step.

A falling trunk also sweeps the final interval against splinters when it comes to rest between worker updates. The report's `mining.contact_worker` shows the number of published and discarded results, waiting frames, buffered time and clipped time. Dense splinter contacts remain one-way. No collision impulses are applied twice to compensate for delayed results.

The release verification covered 57 runtime checks and 61 focused renderer and physics checks. The river ledge fixture removed support under 341,139 native cells. The released stone dropped 6.062 m, both rigid bodies slept and the inlet retained 525 faces. The checks also cover a fast projectile striking the parked wing, simultaneous wing contacts, damage after restore, a walking obstruction in the rotor and exact native depth comparisons in edited and wet terrain.

The kernel recorded the earlier crash in `libXi.so.6.1.0`. Play now logs its process ID and the input, window and graphics initialization stages separately. The library location alone cannot establish the cause. No automatic crash retry is enabled.

### Latest laptop runs

The same Radeon 760M ran these routes one at a time. Times are frame intervals including presentation. Camera paths are time-based, so background scheduling, the cut order relative to contact publication and the exact poses can differ.

| Route | FPS | Median ms | p95 ms | p99 ms | Worst ms | Result |
| --- | ---: | ---: | ---: | ---: | ---: | --- |
| Walk past one tree, 15 s | 26.25 | 38.09 | 40.87 | 42.10 | 44.76 | Sleeping at 36.9° on surrounding supports |
| Walk past three trees, 15 s | 26.65 | 37.46 | 40.26 | 41.64 | 44.13 | Three sleeping, first degree in 373–410 ms |
| Walk past six trees, 45 s, three repeated cuts | 25.86 | 38.71 | 41.49 | 42.94 | 43.99 | Six sleeping, first degree in 462 ms |
| Rotor with walking enabled | 60.62 | 16.66 | 17.04 | 17.44 | 17.76 | 155-frame launch |
| Existing waterfall save, disposable copy | 60.57 | 16.63 | 19.86 | 26.88 | 32.63 | 4,256 bodies, 150-frame launch |

A second six-tree run with `--require-rest` also settled all six large pieces. It averaged 25.52 FPS with 42.25 ms p95 and 46.48 ms maximum. The first degree occurred at 653 ms. Both six-tree runs were below 50 ms per frame. The proposed 20 ms p95 is still out of reach in this view.

[Walking past the three-tree cut](reference/physics64/walking-trees.mp4) shows a separate live run recorded from the game window at normal speed. The video is encoded at 30 fps. The camera moves during the fall.

The one-tree, rotor and populated-save runs preceded the final pivot and water changes. The six-tree route did not trigger the worker split. The focused worker checks invalidate a stale batch and verify one publication and an empty job slot, including the case where the heavy body keeps moving. That evidence covers a bounded workload. It cannot guarantee arbitrary pile sizes.

```sh
./tools/grove_motion.sh 3 --seconds 15 --require-rest
FRONTIER_CONTACT_TRACE=1 ./tools/grove_motion.sh 6 --repeat --seconds 45 --require-rest
```

Use `--require-rest` for a long test. It fails if the final sample has no large pieces or a surviving large piece is awake. The ordinary shorter runs still report moving bodies.

Dry patches now keep cached native columns alongside sparse edits. The cache checks ownership changes even if the same patch was already dirty. A ray stepping to another column in the same 8 × 8 **cell** block can skip a repeated height bound test. It still intersects each candidate column. The three-tree comparison measured 22.73 ms median GPU trace time versus 23.42 ms with `FRONTIER_LOCAL_STAY=0`. The impact of sparse caching alone was small. The grove PNG matched the reference byte for byte. Maximum observed errors against CPU hits were 0.08 mm in the edited views, 1.45 mm on the ridge and 0.01 mm at the river.

### Water and reload

The flow solver now updates the existing face when the flow reverses. The donor and receiver exchange roles while velocity keeps its sign. A level face with no motion keeps its fractional credit if the donor has water available. Unsupported drops still go through the full solver. In `paired_flow_transport`, 900 steps produced the same inventory, active ordering, drops and five serialized checkpoints as the sequential reference. The last 180 ticks reached 71,699 active columns. Median time was 2.86 ms optimized and 3.51 ms for the reference. This comparison includes prior optimizations and uses the renderer test profile.

A 15.38 kg fragment thrown at the end of the continuous run was airborne at save time. In two reloads the worst frames were 407 and 477 ms. Both followed the same slow preparation step, and the hydraulic bed fingerprint remained unchanged after the fragment settled. The report now records the CPU component costs for the most expensive simulation frame as `peak_scene_frame_cpu_ms`. The values all come from that one frame.

Local bed updates now resurvey changed columns and repair connections touching changed geometry. They retain unchanged face momentum, inlet credit and active order. A changed source lineage, pending transport changes or more than 4,096 affected columns fall back to the full survey. The equivalence test compared an unchanged hydraulic bed, actual rubble at an inlet, water displacement and a serialized checkpoint after four more ticks. The local solver matched the full resurvey.

Two 100-frame reloads from fresh copies of the same checkpoint after the change took 67 and 75 ms preparing frame 16. Their worst intervals were 92 and 101 ms. Both runs ended with the thrown object asleep and no delayed simulation frames. The original 400+ ms stall did not recur. This remains a demanding view. Waterfall work accounted for 76 and 83 ms of the peak CPU simulation frames.

The final continuous run took 66.93 wall seconds for 60 simulated seconds. It logged 1,882 m of free-camera flight, 8.1 m of walking, five pick impacts, 218 mined cells, 15.38 kg collected and thrown, and an uninterrupted 60 s boat clock. Bailing reduced hull water from 36.4 to 13.6 L. Frame intervals after startup were 36.05 ms median, 62.49 ms p95, 86.98 ms p99 and 95.91 ms maximum. Scripted time advances by fixed steps. Zero pending time in this mode does not imply real-time speed.

### Remaining acceptance work

The 20 ms p95 target for moving views is open. The local smoke checks cannot certify other hardware, an uninterrupted half-hour in storm conditions, arbitrary player-built machinery or player satisfaction with the mining controls. The fixed installation treats a walker as an immovable obstacle. The 6.4 branch remains a trial.
