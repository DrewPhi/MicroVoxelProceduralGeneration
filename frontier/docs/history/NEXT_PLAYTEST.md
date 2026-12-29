> **Historical record.** For 6.8 development follow the [current guides](../../DOCUMENTATION.md). Commands and priorities below belong to this snapshot.

# MicroVoxel • Next playtest

Continue on `6.3-changes` from `4b5e9d7`. The [mining](MINING_6_3.md) and [raft](WIND_WAVES.md) playtests record the current changes. The [6.3 plan](PLAN_6_3.md) defines the original scope and the [review](REVIEW_6_3.md) records the evidence. A check here means a result has been measured or reviewed. A passing simulation test alone cannot establish that mining feels good.

**First playable goal** — Walk up to natural stone, swing from the shoulder, knock off a recognizable chip, enlarge the same divot, then free a slab by cutting beneath it. Keep the pick usable. Walk on the slab, mine it again, save and return. An instant mountain cut is an optional stress test.

## First session • Mining

### 1. Establish the comparison

- [x] Rerun the existing headless checks with the locally built renderer test executable. The seed 19 mountain sweep removed 244 cells in 96 charged swings and produced 241 loose pieces. The mixed bank yielded 601 cells and seeded ground 941 cells in 144 swings each. The red pick retained all 89 cells in both 144-swing tests. The native terrain and debris separation test also passed.
- [x] Check the [long test](../../renderer/src/mining.rs) at the baseline. It moved across a grid of targets and replaced the pick every 96 swings. The recorded 9,000-swing result of 10,149 cells covers excavation over time. It cannot measure the life of a single pick or progress into one hole.
- [ ] Capture a baseline video and per-swing measurements on a flat stone wall, a sloping face, soil and detached rock. Use both a fixed target and a sweep across fresh targets. Count misses separately from contacts and distinguish swings from simulation frames that changed cells.
- [ ] For each swing log contact point, tip or shaft, speed normal to the face, available work, broken bonds, excavated volume, connected chip sizes, cavity width and depth, and remaining head and handle cells. Include frame times and worker delays. Record time to make a usable step and a player-sized opening.
- [x] Add a timed test through untouched stone, including charged swings, walking, headroom and a final check of the player's position.

### 2. Make the swing readable

- [ ] Tie the charge, shoulder draw, accelerating arc, contact, follow-through and recovery to the same physical pose. Test low ceilings, looking down, walls at arm's length and moving targets. Avoid a visible jump back to rest.
- [ ] Let the point bite, the side glance and the handle bump or stop. Keep the actual swept tool in charge of contact. Test a deliberate miss and a blocked swing. Neither should remove stone behind the obstruction.
- [ ] Try quick strikes for trimming and full strikes for excavation. Check timing against the previous 0.70 s full charge. Give impacts distinct sound, recoil and chip direction for stone, soil, grazing hits and empty swings.
- [x] Add a repeat input with the same charged swing and cancel on focus loss. Keep the manual swing.

### 3. Make repeat hits excavate connected divots

- [ ] Compare the current pick with a tapered point and a wider wedge using equal input and matched mass where possible. Keep the authored color strength, geometry, balance and actual contact. Measure head shape independently of changes to the rock.
- [ ] Instrument the [fracture loop](../../renderer/src/pickaxe.rs). Count contacts stopped by exhausted energy, insufficient load, release of the struck cell or the ten-bond iteration limit. Check whether a local sampling boundary cuts off a plausible fracture.
- [x] Prototype cracks that spread from the contact toward nearby free surfaces and meet existing cracks. Debit fracture and chip motion from the blow. Preserve intact material beyond the damaged region. Compare with the same strikes on previously untouched stone.
- [ ] Compare a few versions of a charged blow on ordinary stone. A starting visual target is a shallow notch about 3–5 cells across (19–31 cm) where the rock gives way. Depth, shape and timing should vary with the material, angle and nearby damage. Never subtract a fixed sphere or guarantee excavation on a miss.
- [ ] Watch one, three and ten blows from the same camera. Look for visible progress into the face, chips with volume, and an edge the player can deliberately undercut. Test cracks across save and reload and after the rock detaches.

### 4. Keep the tool dependable

- [x] Verify one reinforced pick retains every tool voxel through 9,000 surface swings and separately through one simulated hour of tunnelling.
- [ ] Run a single reinforced pick through an ordinary mining session without replacement. Log the first damaged bond, lost tip, performance drop and unusable swing. Repeat at an awkward angle and against resistant material.
- [ ] Tune the default pick for reliable everyday use. Keep weak materials and badly supported designs meaningful. Compare a stronger collar with more forgiving tool damage. Preserve recoil and account for dissipated energy even when the head survives.
- [x] Preserve physical bond failures only. Exclude durability meters, age-dependent wear, automatic replacement and random failure. Compare weaker connections under identical strikes. The current world save omits equipped tools.

### 5. Review before expanding the scope

- [ ] Deliver matched first-person clips with game input and unmodified simulation, plus a compact table of excavation, tool survival, frame time and peak active fragments. Measure performance without frame recording. Label any presentation effects.
- [ ] Play through the undercut, collapse, walking, re-mining and restart sequence. Verify mass accounting, no duplicate bodies and no tunneling. Run the existing mining, support, checkpoint and debris tests.
- [ ] Keep changes to swing, fracture, tool durability and rendering independently reversible. Keep the previous settings available for direct comparison. Review the feel of the first ten swings before tuning a long progression system.

## Remaining engine checklist by original phase

| Phase | Already demonstrated | Remaining work and evidence to collect |
|---|---|---|
| 0 · Reference | Twelve locked views on the Radeon 760M | Compare continuous movement, sudden turns, stops, returns, teleports and camera changes during edits. Check frame spikes and memory. Repeat on a discrete GPU when available. |
| 1 · Footprint | Loss of surface contrast diagnosed, filter disabled | Keep it off. Check thin branches, snow, oblique stone, coast and water in motion before approving any appearance change. |
| 2 · Exact rendering | Identical brick data can be shared. Offscreen chips can skip upload. | Profile native terrain traversal, repeated work after edits and vegetation. Skip only proven misses. Compare hits and final pixels frame by frame. Resolve solid interior face errors before adopting the fast interval path. |
| 3 · Engine organization | Combined saves and deterministic restart fixtures | Separate simulation from drawing in small steps. Compare identical inputs at different display rates and test old saves. Track delayed simulation work. |
| 4 · Editing and mining | Local edits, persistent cracks, support jobs and rubble wake-up | Complete the mining checklist above. Stress rapid overlapping cuts while a prior support job runs. Prevent stale results and lost edits. |
| 5 · Structural failure | Connectivity, bending loads and several support failure tests | Extend progressive shear, splitting and failure at multiple heights. Exercise partial supports, arches and diagonal cuts. Record when large searches fall back to connectivity alone. |
| 6 · Fracture and debris | Large blocks can detach and split. Small pieces can sleep. | Reproduce fragment lockup and repeated splitting. Track energy through contact, permit separating neighbors to move, wake resting debris on excavation and prevent runaway tiny bodies. Retest the full nine-second impact and long mining session. |
| 7 · Local water | Source accounting, drainage, fractional storage and a floating raft responding to rendered storm waves | Test a larger hull and a passenger. Extend the local wave field across moving regions. Leave astronomical tides out of scope. Reconcile the cellular simulation and spillway transfer rules. Verify gravity, lateral spreading, finite pools settling, capped sources and blocked inlets against a per-tick volume ledger. |
| 8 · Distant waterfalls | Selected reaches keep running while the camera is away | Exercise five active falls, including budget saturation. Observe from 6 km where visible, approach, turn back, dam the inlet and reload. Verify matching world ticks and no camera-triggered restart. |
| 9 · Water and rubble | A fitted dam closes the inlet and can be reopened | Remove synchronous riverbed stalls. Conserve displaced water and exchange momentum with moving rock. Let natural rubble divert a river, overtop, drain and survive a reload. |
| 10 · Visuals and integration | Optional lighting studies and separate replay clips | Review chip shadows, fresh rock, crack visibility, physically released voxel chips, wet surfaces, simulated water, caves, roots, canopy and clouds. Record one complete natural collapse, diversion, excavation and restart. Keep canyon shape changes lower priority. |

## Performance and visual checks

- [ ] On the same hardware, repeat paired walks before and after each change. Previous candidate medians were 29.76 ms at 720p and 56.92 ms at 1080p. Report median, p95, p99 and worst frames for ordinary mining and large events separately.
- [ ] Investigate the late collapse first when profiling debris. The nine-second test ended with 3,386 bodies, of which 3,144 held fewer than ten cells. In seconds 5–9 the median frame took 146.11 ms. During the separate river landing, three frames exceeded 500 ms. Isolate support, collisions, fracture, river survey and GPU costs.
- [ ] Retain native 6.25 cm cells, 6 km view, meshless rendering and no display LOD or footprint smoothing. Compare speed changes with identical inputs, simulation state, resolution and samples. Review intentional visual changes separately.
- [x] Check free disk space before recording. Keep the final movies, settings, timing logs and save fixtures. Clear temporary frame sequences after verifying the encodes.
