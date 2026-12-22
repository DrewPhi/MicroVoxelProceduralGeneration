# Phase 1 mechanics on 6.4-changes

## Play

Run from `frontier/` after `cargo build --release --locked --bin frontier`. The two play launchers use separate save slots. The remaining examples are unsaved.

| Command | What to try |
| --- | --- |
| `./tools/play_64.sh` | Charge the pick fully and strike stone. Collect fragments with **[**, preview a deck with **J**, and place it with **K**. |
| `./tools/world_64.sh` | Use **V** to board, **F** to walk ashore and **F7** near the plane. Save with **F5**, then restore with **F9**. |
| `./tools/rotor_64.sh` | **L** attaches a spring at the current angle and adds stops at ±60°. **M** drives, **B** brakes, **N** selects steady wind or weather, **R** reverses wind. Press **L** again to free the axle. |
| `./tools/project.sh examples/house.json` | Watch the releases at the two scheduled post removals. |
| `./tools/project.sh examples/bridge.json --until 155` | Inspect the deck with the pier removed before the second load. |
| `./tools/grove_motion.sh 6 --repeat --seconds 24` | Walk past six simultaneous cuts with three further stump slices. Examine the summary beside the JSON report. |

## Mechanics and limits

With `FRONTIER_PICK_DRIVE=1`, full swings can continue to draw work from the wrist through the contact arc. The motor uses the pick's remaining mass and inertia, with limits of 54 N·m and 350 W. It cannot start a stalled or recoiling pick. The surviving front voxel defines the aim point. Damage and ejected fragments come from the same cell and bond model. `FRONTIER_PICK_PRY=1` enables the separate levering experiment.

Construction consumes a matching stack only after validating the bag, target cells and current occupied volume. Predicting future collisions is left to the simulation. The rotor demonstrates a grounded hinge on an authored shape. The model is a mechanism test and has no player collision or persistent mounting. Its brake can hold a displaced spring until the torque limit is exceeded.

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

## Final contact revision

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

The final mixed run completed 40 simulated seconds in 42.40 wall seconds, with ten pick impacts. Bailing reduced hull water from 36.4 to 13.6 L on lap one and 36.3 to 13.5 L on lap two. A separate 150-frame launch from a local copy of the populated river save loaded the reported waterfall, ran and saved successfully. It reported 4,256 rigid bodies, 59.72 FPS, 22.03 ms p95 and 45.75 ms maximum. The startup fault remains unreproduced.

[Watch the two live captures](reference/physics64/mechanics.mp4) from the fixed cameras in `tools/grove_64.sh` and `tools/project.sh examples/house.json`. The clip shows three trees falling and a roof dropping as supports are removed. The recording uses 30 fps at normal speed. Use the walking measurements above for camera motion.
