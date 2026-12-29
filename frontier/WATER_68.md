# Water in Earth 6.8

From `frontier/`, build with `./eval quick launcher`. Run one of these commands, then click in the window. Keep the seed to return to the same launch.

| Start | Try this |
| --- | --- |
| `./tools/play_earth.sh waterfall --seed 44` | Fly down to the pool. Press **F** to switch to walking and wade across with **WASD**. In deep water hold **Space** to rise or **Ctrl** to dive. Free flight does not push water. |
| `./tools/play_earth.sh ship --seed 44` | Sail USS *Constitution*. Tap **W/S** to set or shorten sail. Once moving, steer with **A/D** and center the wheel with **Space**. **C** changes views. **V** lets you walk the deck or retake the nearby wheel. See [earlier sailing trial](docs/history/CONSTITUTION.md). |
| `./tools/play_earth.sh jetski --seed 44` | Hold **W** for throttle, **A/D** to steer, **Shift** for boost and **S** to brake or reverse. **C** changes cameras. |
| `./tools/play_earth.sh rowboat --seed 44` | Row with **W/S**, steer with **A/D** and reset with **R**. Watch the water at the oar tips. |

Water presets start fresh. Wildlife expeditions have a separate autosave. On land, including at the waterfall, press **F5** for a [manual checkpoint](COLLISIONS_68.md) in `output/earth-play/`. Relaunch the same seed and spring configuration and press **F9** to restore the player, edits, loose bodies and local water. The falling sheet and spray regenerate from the restored channel, so their motion can restart.

For an older Earth waterfall checkpoint, use `./tools/play_earth.sh spillway --seed 44` with your original seed before **F9**. This selects the previous spring layout. Without a seed, `spillway` retains its seed-12 scenic view.

Watercraft launch separately. `renderer/src/ocean_launch.rs` checks sea clearance for the seed. On the ship, **F5/F9** save and restore just the vessel in `output/earth-ship/44.bin` for this seed. The wind, waves and your position on deck belong to the session. The jet ski has no checkpoint.

## What moves

* **Sea.** The eight wind-driven wave components from the sailing trial still drive buoyancy. `renderer/src/ocean.rs` also estimates water velocity from their phases, with motion decreasing at depth. Swimmers feel horizontal drift. Debris and aircraft use the moving water for drag through `renderer/src/medium.rs`. Boats retain their own drag models. The frigate uses 27 buoyancy probes.
* **Waterfall.** The stream in `renderer/src/highlands_play.rs` follows gravity. Its impact drives pressure waves in the pool. Wading and swimming also disturb exposed water. `renderer/src/highlands_water.rs` checks each supplied column against the current solids and water. Place stone in the channel to displace water or split the sheet. Mining a new opening can release local flow. The spring keeps supplying water. The pool response does not redirect the incoming jet or drain an upstream reservoir.
* **Wakes.** The [wake solver](physics/src/liquid/wakes.rs) selected in [voxel_waves.rs](renderer/src/voxel_waves.rs) advances the upper 42 cm of water at 120 Hz in up to four 8 × 8 m regions. Local lift is limited to eight cells (50 cm) either way. Whole 6.25 cm cells change occupancy for contacts and rendering. Smaller pressure changes tilt reflections in `renderer/src/bin/volume_fbm/trace.wgsl`. Passing ripples leave no permanent terrain edits.

## Local water after a cut

The mine uses a separate 10 Hz [bulk solver](world/src/fluid/solver.rs) for breached channels.
[play_water.rs](renderer/src/play_water.rs) selects the transport rule. The
[simulation](renderer/src/simulation/water.rs) advances water and the
[display view](renderer/src/water_view.rs) lends the results to the renderer.
See [module ownership](docs/MODULES.md) before replacing either solver.
Bulk water keeps at most eight 16³ regions resident (each 1 m³ here).
Each cell holds up to 256 mass units. Any positive mass counts as wet
in the world. Dormant water, dry overrides and displaced water stay in
the checkpoint. These regions are distinct from the 120 Hz wake tiles.

A full set of nearby sleeping regions used to leave a ninth breach
waiting indefinitely. A queued breach can now retire a sleeping region
that shares no face with it. That preserves immediate donors. A request
that cannot fit in the stored history cannot block another request
that already has a record. Reopening an isolated cell with stored
displacement also wakes it. An active region is never evicted just to
admit a neighbor. Sustained activity can still delay a cut, and a full
history can prevent a fresh allocation.

For horizontal flow, consider four cells in a checkerboard of masses
2 and 0. Pairwise proposals made from the starting snapshot can move
both units from each wet cell and swap the pattern forever. After gravity
transfers, let `g` be the current mass difference across a proposed face,
including earlier reservations. Cap each lateral transfer `q` at half
the positive difference rounded down. Still cap by the unspent original
source mass and unreserved destination capacity. Every positive lateral
transfer then decreases the sum of squared masses by `2q(g − q)`.
Gravity lowers the vertical mass moment. Together these rule out a cycle
in a finite closed domain after external forcing and displacement stop.
Integer ties follow deterministic face order. Existing saves retain
their mass, though their subsequent flow can change.

## Earlier trials

The frigate's walking check shares the native rows and plank widths of
each deck with the hull builder. It checks the whole stance near the bow.
Stairs have their own support. Ship buoyancy still uses exterior wave
heights. Only the rowboat has a dry compartment mask in the sea renderer.
Water can clip through the frigate's lower decks. The frigate tracks
flooding as bilge mass. The jet ski and ship use separate launch modes
from the mining tools.

The Earth rowboat uses hinged oars and a floodable hold. **V** leaves the seat or boards from alongside. **H** opens or patches a breach. Hold **B** to bail. While seated, **F5/F9** save and restore the hull and water in `output/earth-rowboat/44.bin`. The water trace reads the moving compartment mask from `renderer/src/rowboat.rs` to keep the sea out of dry cells. Water carried above the outside waterline contributes weight but has no separate visible surface.

The older shoreline run-up model in `tools/surf_63.sh` assumes one seabed per column. Earth clips waves to its 3D terrain, including caves and overhangs. For a saved world with a boat and aircraft together, `./tools/play_highlands.sh shared` opens the separate Highlands game.

## Check the motion

```sh
./eval quick water renderer
./eval visual --water-scene waterfall --seed 44 --ticks 60
```

The live capture writes `scene.png` and `report.json` under `output/engine/eval/water-waterfall-*/`. `highlands_spring.airborne_cells` counts the jet. A positive `native_volume.water_surface.peak_channel_changed_cells` shows that the pool or channel changed whole cells. A wake can change reflections before it moves a whole cell. The `highlands_contacts_use_published_wake` tests check that wet cells agree with contacts, solid edits win and sea motion decays with depth.

## Open sea measurements

The original wake survey in `renderer/src/voxel_waves.rs` inspected up to 128 × 128 × 18 cells whenever a moving craft needed a fresh region. On unedited Earth, `world/src/highlands.rs` can now certify the entire region as open sea. The solver then starts with the same depth and headroom throughout. Uncertain regions and worlds with edits still use the cell survey. The `earth_ocean_launch_matches_exact_wake_scan_and_respects_edits` test compares all 16,384 columns between the two paths at one surveyed launch.

These are single captures on a Ryzen 5 7640U with Radeon 760M graphics (Vulkan, RADV). Each command runs the game at a fixed simulation step of 1/30 s with zero warmup and renders one additional capture at the final state. The linear RGB file decodes an 8-bit target. The paths below are relative to `output/engine/eval/`.

```sh
./eval visual --water-scene jetski --seed 1139517886 --width 960 --ticks 90 --meadow --sampling adaptive
./eval visual --water-scene ship --seed 8 --width 640 --ticks 480 --meadow --sampling adaptive
./eval visual --water-scene rowboat --seed 44 --width 640 --ticks 150 --meadow --sampling adaptive
```

The table gives **total main-thread milliseconds across each run**, before → after, from `report.json` under `scene_cpu_ms`. The ocean timer includes waiting for the survey worker during fixed replay, updating the wind-driven waves and preparing any dry hull mask. Interactive play polls the worker. The wakes timer covers local pressure updates separately.

| Capture | Earlier folder | Updated folder | Ocean (ms) | Wakes (ms) | Whole-cell transfers in both runs |
| --- | --- | --- | ---: | ---: | ---: |
| Jet ski, 960 × 540 | `water-jetski-zgswom98` | `water-jetski-3viwotoh` | 830.30 → 10.32 | 39.38 → 54.14 | 27,600 |
| Ship, 640 × 360 | `water-ship-v7y5neim` | `water-ship-r016j2dm` | 311.51 → 11.69 | 175.91 → 174.33 | 246,900 |
| Rowboat, 640 × 360 | `water-rowboat-7sfitkwk` | `water-rowboat-04lqtbx6` | 13.57 → 5.35 | 85.02 → 94.43 | 64,888 |

All three pairs matched on every recorded eye position and yaw, the complete `wake_impulses` and `native_volume.water_surface` reports, final active column count and transfer count. Each final PNG and linear RGB buffer matched byte for byte. The jet ski and ship state reports also matched. The rowboat logs agree on leaving and reboarding, 16.27 J of oar input and 0% flooding. Both rowboat runs rejected the same 48 tiny impulses. The captures do not record every intermediate cell or the full rowboat state.

The ocean timer fell most for the jet ski, which covered 36.06 m in three seconds. The wakes timer increased in two pairs. These runs include startup and replay waits, so they cannot establish an interactive frame rate.

The updated ship capture still had 160 intervals over 16.67 ms out of 479. At this step, fixed replay waits for a new sail volume every third frame in `renderer/src/frigate_gpu.rs`. The broader `frame_observations.frames[].vegetation_ms` timer, which includes model preparation and uploads, read 26.6–57.8 ms on all 159 scheduled updates after startup. It stayed below 1.7 ms on the remaining 320 frames. Interactive play checks for finished sails without waiting.

## Next checks

1. **Separate the waits.** Measure survey work, rig generation, upload bytes and replay waits independently. For large saves, check a distant edit, an edit inside a crest and an F9 rollback against a fresh `renderer/src/highland_edits.rs` tree. Keep full refresh on an expired journal or changed source.
2. **Account for work and timing.** `renderer/src/wave_impulses.rs` records the initial kick to at most 8.5 cm of water. Vertical impulse drives radial outflow and remains in the residual. Whole-cell transfers balance within each basin. Neither check measures energy lost to speed limits, damping or retiring a patch. Compare hull work with wave energy on the 120 Hz clock before changing drag or feeding a vessel its own wake.
3. **Connect shores and hulls.** Test grounding and overhead clearance separately. The frigate takes 15 bed samples roughly eight times per second and lacks a swept mast collision test. At a shoal or breach, track the connected wet interval and pass water through its open faces once. Keep separate layers beneath overhangs.

## Appendix — Verification targets for a unified water solver

`./eval quick water physics renderer` checks existing flow, wake, contact and load cases. The visual runs above check what reaches the screen. **The following CPU tests are proposed.** They are outside the current selections in `tools/evaluate.py`. Use 6.25 cm cells, 120 Hz updates and unrounded water heights.

* **Still water.** Adapt the [SWASHES lake tests](https://arxiv.org/pdf/1110.0288#page=8) to submerged and partly exposed steps. Start with zero velocity and depth `max(0, level − bed)`. With no forcing, expect zero peak speed and level drift to roundoff and no shoreline changes over 1,200 steps.
* **[Mass balance](https://web.mit.edu/13.021/demos/lectures/lecture3.pdf#page=4).** Place and remove a block, breach a hull, then save and reload. Each tick, independently sum resident, dormant, displaced, airborne and onboard water once. Require the integer total to equal initial mass plus imports minus exports.
* **[Wave period](https://coastal.ceg.tudelft.nl/book/2a_pre_knowledge_waves.html) and [wall reflection](https://ocw.mit.edu/courses/2-20-marine-hydrodynamics-13-021-spring-2005/b9fe0992f1502e0c704359a2f7ecc56c_lecture21.pdf#page=2).** In an 8 m tank of depth `h = 0.25 m`, disable wind, damping and edge absorption. Start at rest with a 1 mm cosine displacement, first at wavelength 8 m, then 2 m. Project elevation onto that cosine for five periods. Report amplitude loss separately from frequency error against `ω² = gk tanh(kh)`, where `k = 2π/λ`. Compare the existing shallow wake model separately to `ω² = ghk²`. Expect zero wall flux, maximum oscillation at the wall and a node λ/4 away.
* **[Floating hull](https://docs.qblade.org/src/theory/hydrodynamics/hydrostatics/hs.html).** Float an upright 250 kg box with vertical sides and a 1 m² base in a 2 × 2 m tank without overflow. At 1,000 kg/m³ and 9.81 m/s², equilibrium requires 2,452.5 N of lift, 25 cm draft and a 6.25 cm rise from the original waterline. Push the box down one cell and release it. From release, compare the change in total hull and water momentum with [gravity and tank impulses](https://web.mit.edu/13.021/demos/lectures/lecture3.pdf#page=5).
