> **Historical record.** For 6.8 development follow the [current guides](../../DOCUMENTATION.md). Commands and priorities below belong to this snapshot.

# MicroVoxel 6.4 • Unified physics

**Proposed implementation and qualification plan** · 16 phases · Baseline `6.3-changes` at `7de96c5eadd421b32d8f95e0aa7fc9d7451c821a`

The 6.4 release demonstration is a boat built from ordinary voxel bodies. Load one side with rock. Row into the swell. Cut a hole below the waterline. Watch the hull list as water enters, beach it on a bank, then patch and bail it. Save halfway through. The same boat must finish the same sequence after reload. The same contact, water and fracture code must also handle a loose plank, a falling boulder and a damaged aircraft wing.

**Release rule.** Give every physical quantity one owner. Migrate one interaction at a time. Require evidence of correct motion, equivalent work, native visual fidelity and equal or better performance before switching a default. Keep a known-good path until the replacement passes. All thresholds below are proposals to freeze in Phase 0. [Qualification results and remaining work](STATUS_6_4.md) track the current trial. Each checklist item groups several requirements. Open items can have passing subtests.

## What stays fixed

- Preserve native occupied cells, material, pigment, holes, cracks and edit coordinates. Keep the default 6.25 cm grid and test configurable grids. Keep the 6 km view, native resolution, existing shading settings, no meshing, no LOD and no footprint merging.
- Keep resting objects present, solid, mineable and recoverable. Sleep means skipping validated work. Looking away must never decide whether a bridge collapses, a boat drifts or a waterfall drains.
- A bond fails under load. No durability timer, random snapping, decorative sub-voxel dust or artificial bounce count. A chip must come from actual material. Preserve useful excavation speed and hand clearance.
- Preserve weather-driven ocean motion, persistent source-fed waterfalls and finite water where supply is limited. No obligation to simulate the entire ocean cell by cell. No dependency on a terrain generator rewrite or instantaneous mountain deletion.
- Keep the branch and player saves intact during planning. At implementation start preserve the exact baseline binary and use protected copies of saves. The 6.4 trial uses a dedicated `6.4-changes` branch based on the pinned 6.3 tip. No automatic promotion to main.

## Where 6.3 actually starts

Paths are relative to `frontier/`. Renderer module names refer to `renderer/src/`. The historical reports cover different builds. Re-run them on the pinned commit before accepting comparisons.

| Area | Existing behavior or risk | 6.4 decision |
|---|---|---|
| Materials | `world/src/mechanics.rs` already has density and joint strength. Ordinary wood is 600 kg/m³. The rowboat uses 355 and an 85 kg passenger. | Preserve the boat as a calibrated timber variant and explicit payload. Test ordinary wood separately. |
| Time and gravity | Detached bodies and water voxels use 90 Hz, flight, rowing and waves 120 Hz, pickaxe 240 Hz. Walking uses 20 m/s², flight and debris 9.80665. | Keep rates initially. Declare intentional controller acceleration and preserve jump feel before reviewing gravity changes. |
| Motion | `falling_body.rs`, `rigid_rotation.rs` and `falling_contacts.rs` handle detached bodies. `destruction.rs`, chips, flight and rowing also advance state. | Establish one writer per moving object. Retain efficient specialized data layouts. |
| Water | `displacement.rs` handles generic pockets up to a 131,072-cell bounding box. Rowing separately calculates flooding and renders a dry interior. | Separate exact shell topology, trapped air, internal water mass and visible wet cells. Test both sides of the size boundary. |
| Impact | `hydrodynamics.rs` uses up to 96 sampled cells, two surface layers and 32 substeps. Other paths can estimate wakes from probes. | Reuse measured contact impulses. Detect missed thin impacts. Validate sampling against exhaustive small-body references. |
| Ocean and wake | `ocean.rs` shares integer phases with WGSL. `voxel_waves.rs` uses one moving 128² patch covering 8 m square. | Protect the analytical background. Add local disturbances only once, then test independent simultaneous events. |
| Mining and support | `pickaxe.rs`, `body_fracture.rs`, `impact_support.rs` and world support code share parts of the model. Loose chips and larger bodies have different capabilities. | Unify contact work, bond costs, ownership transfer and wake rules. Keep interval storage for large releases. |
| Saving | World saves cover several physical systems. Weather, wave history, tool state and session controls have had separate lifetimes. | Inventory the actual format and version durable state. Explicitly define which transient state is needed for a reproducible restart. |

## Target architecture

**One owner per fact.** The world owns solid identity, source rules, revisions and static connectivity. A CPU physics library owns active body state, contacts, joints, fluid state and integration. The runtime schedules inputs, environment samples, workers and checkpoints. The renderer reads immutable snapshots. The first change is a boundary inside the current code. Extract a workspace crate when the boundary compiles headlessly without pulling in the window system or GPU.

| Contract | Must contain | Must prevent |
|---|---|---|
| Body handle and shape | Stable ID plus generation, canonical cell or span store, local origin, shape revision, payloads | Reusing stale contact points after a split |
| Mass properties | SI mass, centre of mass, symmetric inertia tensor, inverse for mobile degrees of freedom | Counting the passenger, cargo or flooded water twice |
| Environment query | Position, simulation time, edit and field revisions, occupancy, medium, stage, flow, pressure inputs | Reading a newer crest for rendering than for contact at the same tick |
| Interaction | Pair IDs, contact point, time interval, force or impulse, torque, work, cause, unique event ID | Applying both a force and its already integrated impulse |
| Change set | Old revision, source cells, resulting bodies, cracks, mass transfers, invalidation region | Rendering both a parent and its detached children |
| Snapshot | Tick, body transforms, occupancy changes, water epoch, visibility-independent event sequence | Camera or GPU completion order changing simulation outcomes |

**A single step.** Read input at its timestamp. Sample the environment at the requested time. Predict swept bounds. Find potential contacts. Resolve contact intervals and constraints in stable order. Exchange equal and opposite impulses between finite participants. Integrate each body once for the interval. Debit fracture work before granting separation energy. Apply topology changes atomically. Refresh affected support and fluid boundaries. Publish a coherent snapshot. Trace the accounting at each boundary.

A stationary bank, a source block, an analytical ocean and a player actuator exchange momentum or energy with the model. Book these as external inputs or sinks. In a closed tank, changes must balance internally. A prescribed ocean has no finite global mass to conserve. Account separately for the local disturbance, exchange across its boundary and any water captured by a hull.

**Keep the equations specialized.** The common rigid step integrates linear and angular momentum. A wing section can still compute aerodynamic loads from its lift curve. A blade can return a drag impulse at its actual position. A tool grip can impose a constraint. The terrain can reuse a proof of static equilibrium. No object needs a global loop over every voxel per frame.

## How a phase earns completion

Each phase has three acceptance checks. A checked item means a reviewer can open the named evidence for a candidate commit. Code written, tests skipped, a single fast run, or a good-looking recording alone cannot close a phase. For each phase record the owner, baseline and candidate hashes, data set, commands, artifact paths, first mismatch, measured costs, unresolved defects and reversal procedure.

Use **observe → compare → opt in → default → retire** for every change of ownership. During comparison only the incumbent writes the world. The candidate receives a frozen copy of identical inputs. Never measure production performance with both solvers running. Route a whole interacting group through one solver when splitting ownership would double-apply an impulse. Roll back at a checkpoint boundary, keeping the failing replay.

## Phase 00 — Freeze the reference

**Question.** Can the same build reproduce its own results, including a bad frame?

- [ ] Archive the unmodified release binary, symbols where available, lockfile, toolchain, launch scripts, GPU and driver IDs, world versions and small representative saves. Hash the actual executable and record every setting. Keep an untouched pre-instrumentation binary.
- [ ] Record the full benchmark matrix below. Add a neutral trace adapter to 6.3 where a required counter is missing. Compare instrumented and original outputs and quantify instrumentation overhead. Run ten identical-build pairs per core route to establish noise.
- [ ] Publish `baseline.json`, replay inputs, a visual contact sheet and a failure demonstration. Changing seed, scale, solver flags, time step or frame count must invalidate a pair. Deliberately injected dropped work and a known delay must fail the appropriate gates.

**Stop condition.** An unstable route stays unqualified. Diagnose the instability or define the statistical comparison before testing candidates. Do not silently widen tolerances.

## Phase 01 — Map ownership and make physics replayable

- [ ] Trace the player, tool, loose chip, detached stone, rowboat, aircraft, local water and waterfall from input through integration, rendering and saving. Identify every writer, clock, unit conversion and implicit side effect. Include the main loop in `lib.rs`.
- [ ] Add a headless runner with tick-stamped controls, world snapshots, state digests, checkpoint seeking and a report of the first divergent body, cell, field or impulse. Test cold and warm start. Record asynchronous work completion separately from requested simulation time.
- [ ] Replay empty terrain, a rock throw, a pick stroke, a boat stroke and a runway roll with 30, 60, 90, 120 and irregular presentation rates over equal simulated time. Repeat with different worker counts. Publish the ownership map and reproducer. Disabled tracing must allocate nothing per tick.

## Phase 02 — Establish units, materials and one simulation timeline

- [ ] Define metre, second, kilogram, radian, cell-centre and face-boundary conventions. Keep world positions precise at distance. Centralize gravity, density, elastic response, friction, strength, fracture energy and medium properties. Tag calibrated gameplay parameters and independent pigment effects.
- [ ] Schedule 90, 120 and 240 Hz work on a shared integer timebase. A 720 Hz counter represents these intervals as 8, 6 and 3 units. Dispatch only due jobs. Local impact substeps subdivide their own interval. Keep slower weather and hydraulic clocks rational. Report backlog, catch-up and any time discarded.
- [ ] Compare free fall, jump apex and hang time, underwater movement, swing duration, wing loading, loaded boat draft and a 30-minute clock trace against the reference. Introduce one 250 ms presentation stall. All scheduled work must be accounted for and recovery must be bounded.

**Decision point.** Keep the current character feel and calibrated timber unless a separate tuning experiment earns approval. Never hide a balance change inside a unit conversion.

## Phase 03 — Share body identity and mass properties

- [ ] Build one immutable shape interface for voxel arrays, sparse bricks and uniform spans. Compute mass, centre, inertia, occupied bounds and exposed-face caches from source geometry. Include off-axis payloads with the parallel-axis theorem. Tie cache lifetimes to shape and material revisions.
- [ ] Validate a single cell, block, asymmetric hammer, hollow shell, loaded skiff, wing section and large slab against analytical or exhaustive references. Repeat with negative coordinates, shifted pivots, non-default cell size, rotated bodies and checkpoint restore.
- [ ] Compare construction time, bytes per live and sleeping body, cache reuse and rebuilds after removing one voxel. Test 1, 100, 1,024 and 10,000 sleepers. Large spans must not expand into a dense bounding box. Publish one body inspection report including component mass contributions.

## Phase 04 — Share spatial queries and collision candidates

- [ ] Give walking, mining, rigid bodies and fluid contacts one revision-aware query layer for solid occupancy, wet occupancy, swept bounds and moving-body lookup. Retain narrow-phase methods suited to a capsule, rotating tool or voxel group. Keep static and dynamic indexes separate.
- [ ] Compare candidate rejection with brute-force enumeration over randomized small worlds. Include fast thin sheets, detached rotating corners, two bodies entering one cell, existing overlap, overhangs, caves, edited banks, aircraft gear and a player stepping onto moving debris. A rejected true contact fails the phase.
- [ ] Benchmark empty space, the 1,024-body sleeping fixture, dense rubble and moving clusters. Report tested pairs, rejected pairs, exact cell tests, memory and stale references. Rebuild only dirty regions. Verify distant camera motion causes zero body wake-ups by itself.

## Phase 05 — Unify rigid integration, contact and joints

- [ ] Start with existing detached-body rotation. Standardize forces, impulses, impact points, constraints, friction, restitution and contact work. Preserve angular momentum when rewinding to a collision. Add continuous sweeps for cases where bounded substeps alone miss a contact.
- [ ] Port detached stone and timber first, then debris and chips. Test sliding, rolling, spinning, stacking, wedging, friction cones, slope rest, pile collapse, doors, hinges and off-centre blows. Keep collision filters explicit. Verify that waking a support invalidates dependent sleepers.
- [ ] Publish the conservation suite, stack drift after ten minutes, pile throughput, contact solver iterations, time per awake body, island sizes and worst-frame trace. Repeat across worker orders. Compare with the previous path in isolation and inside the renderer.

**First playable checkpoint.** A player mines a rock, pushes it down a slope, walks over it, saves and reloads. The object's identity, motion and weight survive the entire sequence.

## Phase 06 — Give water one query and accounting model

- [ ] Map ownership across `world/src/fluid.rs`, `physical_fluid`, `moving_water`, `discrete_water`, `procedural_water` and the live renderer paths. Document which modes can coexist. Define column intervals for caves, overhangs and stacked water. Specify precedence for terrain, edits, reservoirs, waves, airborne water and solid occupants.
- [ ] Return medium, surface elevation, velocity, density, depth, bed, source policy and epoch from one CPU query. Verify GPU integer interfaces against this contract. Keep analytical swell, finite flow, airborne packets and wave displacement in their respective representations. Distinguish actual water transfer from a moving surface.
- [ ] Run dry edits, thin sheets, sealed tanks, a source-fed reach and camera travel from shore to 6 km. Compare vertical and grazing rays, transmitted rays, negative coordinates, changing wind, wet banks, recentering and one-cell gaps. Require exact occupancy and material identity, plus the established GPU depth tolerances.

## Phase 07 — Derive flotation and flooding from geometry

- [ ] Share submerged volume, centre of buoyancy, current-relative drag and torque. Use closed-form integration for fully covered rigid spans where valid. Compare partial immersion with an exhaustive reference. Cache topology, never a wet mask without a water epoch.
- [ ] Replace the generic pocket size cliff with sparse connected voids and explicit openings. Model finite inflow, escape of air, bailing, carried water mass and payload shift. A dry compartment excludes exterior water from view and physics. Carry water exactly once when exchanging between a compartment and the sea.
- [ ] Compare equal exterior shapes made of wood and stone, a sealed shell, a bottom puncture, an open cup, a tilted rim, two separated compartments, a patched hull and a cargo transfer. Exercise bounding boxes of 131,071, 131,072 and 131,073 cells plus an elongated sparse case. Record draft, righting torque, time to flood, dry-interior pixels and memory.

**Review demonstration.** Make the same shell float, take on water, and recover after repair and bailing. A solid stone control must sink. The geometry and load alone select the result.

## Phase 08 — Unify impact pressure and wakes

- [ ] Generalize `hydrodynamics.rs` into a provider consumed by any eligible submerged surface. Separate hydrostatic lift, steady drag, transient entry and planing. Use velocity at each face including rotation relative to water. Attribute each contribution once. Use continuous crossing checks when the 32-step cap could miss a sheet.
- [ ] Exchange the reaction with the water solver at the actual contact location and time. Prevent a second probe-based splash for that contact. Measure the error introduced when mapping 3D momentum into a horizontal shallow-water field. Keep a separate residual for vertical splash, unresolved turbulence and external momentum.
- [ ] Replay the five rock throws plus a held-out sweep across shape, spin, speed, incidence, water phase and material. Add a symmetric plate, edge-on plate, stationary submerged body, rising body and covered pool. Compare peak pressure, impulse, torque, air time, splash origin, total energy and cost per active face. Show where 96 samples differ from exhaustive evaluation.

**Performance experiment.** Compare identity-cached faces, batched wet-column queries, and conservative dry rejection separately. Include cache construction and eviction. Keep the simplest combination that passes the paired test. Never special-case the benchmark stone.

## Phase 09 — Couple rivers, waves, shore and simultaneous wakes

- [ ] Carry overlapping heights, flux and basin ownership through patch moves. Support two independent disturbances beyond the old 8 m square, then converging wakes. Use sparse active regions, shared boundary flux and explicit handoff. Avoid changing the analytical phase when regions split or retire.
- [ ] Test a lake outlet with finite supply, an explicit replenishing source, a blocked waterfall, an overtopping dam, a drained pool, a moving solid displacing film and a newly opened tunnel. Account for upstream storage, airborne cells, downstream exports, trapped water and source injection. Keep persistent reaches active offscreen.
- [ ] Benchmark one, two, five and sixteen active sources, still water, gusts, storm crests and a 6 km fly-away and return. Walk, row and drop stone into the same reach. Require no double crest, disappearing wave at a handoff, source-free water creation, or camera-dependent drainage. Film overhead and waterline views.

## Phase 10 — Move rowing and character interactions onto the shared system

- [ ] Rebuild the demonstration dinghy as an ordinary body with calibrated timber, three seats, explicit load, oar pivots and blade geometry. Let controls prescribe joint motion and bounded work. Use shared buoyancy, compartment water, wake reactions, terrain contact and collision. Retire the boat-specific dry mask only after generic interiors render correctly.
- [ ] Drive standing, wading, swimming, jumping, boarding and moving-deck contact from the same medium and support queries. Separate the rendered eye from the collision body. When boarding, transfer rider mass and momentum once. When leaving, inherit the velocity at the actual seat or deck point.
- [ ] Replay forward, reverse, asymmetric strokes, idle drift, beaching, cargo shifts, flooding, player boarding and a swimmer alongside a moving hull. Repeat calm, bow-first, beam and gale runs over matched phases. Compare directional risk across the wave set. A prescribed flip or guaranteed immunity fails review.

**Second playable checkpoint.** Swap the rowboat for a user-built shell with the same mass properties. It should float, react to cargo, leave a wake and collide with shore without a boat-specific physics flag.

## Phase 11 — Connect atmosphere, aircraft and water loads

- [ ] Supply air density, wind, gusts, altitude and weather time through an environment interface. Keep atmospheric evolution and existing flight calibration. Evaluate lift, drag, propulsion and control deflection on wing sections. Route results to the common body at physical stations.
- [ ] Migrate ground and gear contacts first, then motion, then structural loads. Split a wing and transfer its mass, pose, velocity and spin exactly once. Recompute remaining mass and aerodynamic area. Expose the same assembly to water entry and floating wreckage.
- [ ] Replay DA62 runway acceleration, held-key rotation, climb, trim, stall and recovery, crosswind landing, asymmetric thrust, gear collapse, belly contact and a crash into water. Track takeoff distance, lift-off speed, climb, heading, stall onset, impact energy and detached mass. Preserve the existing flight tests in `aircraft.rs`. Inspect cockpit and external recordings.

**Boundary.** A common force interface does not establish that arbitrary voxel wings will fly accurately. Geometry-derived aerodynamic coefficients, a dedicated seaplane and full fluid dynamics remain separate research unless tested against independent references.

## Phase 12 — Unite mining, fracture and structural support

- [ ] Route grip loads, tool contact, rock entry and structural impacts through one contact-work calculation. Charge a bond once. Keep pigment-dependent strength and real tool geometry. Preserve sharp and blunt heads, off-centre strikes, shaft strikes, weak necks and deliberately bad designs.
- [ ] Integrate local chipping, cracking, support invalidation, large splits and debris release. Transfer each removed cell to a chip, a body, collected inventory or explicit excavation output. Preserve inertia and velocity on splits. Include fracture work, recoil, gravity and heat loss. Keep quiet distant terrain asleep.
- [ ] Compare chips per impact, work per broken bond, failed swings, face clearance, actual tunnel width and height, walkable metres per hour and strong-tool survival. Run the 97-cell pillar, hundred-metre slab, loaded bridge, uncut mountain and two-hour mining fixtures. Check that a collapsing rock can strike another support and enter water in the same sequence.

**Gameplay gate.** Measure the final walk with real loose rubble blocking the path and with the original controlled tunnel fixture. Publish both. A larger hole that cannot be traversed is a failed gameplay result. No invisible removal of rubble to improve the score.

## Phase 13 — Close the loop on persistence and asynchronous work

Start save-format tests in Phase 1 and extend them on each change. This phase closes the integrated migration.

- [ ] Version the checkpoint schema. Cover IDs and generations, shape and bond state, rigid motion, payloads and joints, carried water, world edits, sources, fluid clocks, weather phase, residual time and pending transactions. Classify every remaining transient. Rebuild derived indexes from their inputs.
- [ ] Compare uninterrupted and restored play from mid-swing, mid-skip, near capsize, under a falling slab and during a waterfall blockage. Vary worker order and inject a terrain edit while support computation is outstanding. Retry stale work without duplicate publication. Interrupt a save and verify the last valid save still loads.
- [ ] Load protected 6.3 fixtures, migrate copies, save twice and verify stable canonical state. Measure save latency, peak transient memory, file size and time to first interactive frame. Reject wrong seeds, changed source settings, truncation and corrupt payloads without modifying the original file.

## Phase 14 — Scale mixed workloads and remove bottlenecks

- [ ] Profile real critical paths, worker queues and GPU waits before optimizing. Try shared shape caches, sleeping islands, compact spans, deterministic parallel contact batches and bulk wave queries independently. Track bytes per active object and invalidation cost. Every cache key must include all relevant revisions.
- [ ] Double load until a limit is reached. Plot frame time versus awake bodies, candidate pairs, exposed wet faces, active columns, support regions and concurrent sources. Track the first saturation point and recovery after the load stops. Catch queued work that outlives the measured event.
- [ ] Run the combined scenario below for 30 minutes and the mining soak for two simulated hours. Repeat with renderer on and off. Stress low frame rates, worker stalls, teleports and memory pressure. Degrade optional diagnostics first. If essential work cannot keep up, report simulation debt and fail the load tier.

**Optimization order.** Eliminate redundant work, reuse proven results, bound empty space, improve memory locality, then parallelize independent groups. Reserve GPU compute experiments for measured bottlenecks. Include transfer, synchronization and integrated-GPU bandwidth costs.

## Phase 15 — Qualify the release and retire duplicates

- [ ] Run every protected route against the frozen baseline and previous accepted phase. Require green evidence for each subsystem with legacy switches disabled. Exercise all save paths and both CPU and hardware GPU checks. Publish failures and inconclusive runs next to successes.
- [ ] Record matched views of all three playable checkpoints. Review control feel, flicker, gaps, displaced water, scale and timings at full speed and slow motion. Get explicit review of intentional differences. Preserve historical captures.
- [ ] Remove duplicate integrators, obsolete material tables and dead switches in separate reversible changes. Re-run the suite after deletion. Retain legacy save readers and the external reference binary. Publish the architecture map, replay bundle, migration notes, known limits and rollback procedure. A merge is a separate release decision.

**Third playable checkpoint.** Complete the loaded, breached, repaired boat demonstration and the mixed-world sequence. An isolated boat demo cannot waive a failing walking, flight or mining result.

## Build order and failure containment

| Milestone | Unlocks | Failure response |
|---|---|---|
| A · 00–02 | Comparable evidence and stable time | Keep all production physics unchanged until the reference is trustworthy |
| B · 03–05 | One rigid motion path | Keep unsupported body families on the previous complete path |
| C · 06–10 | Shared wet contacts and a generic boat | Restore the previous fluid and body pair together if accounting fails |
| D · 11–12 | Flight, mining and destruction | Keep calibrated flight and bond providers while correcting the common integration |
| E · 13–15 | Durable state and scale | Keep new saves isolated and withhold promotion |

Start the water query work after Phase 2 and the fracture accounting design after Phase 3. Both can run alongside rigid-body work. Switching dynamic ownership waits for Phase 5. Aerodynamic force comparison can start at Phase 5. Water landings wait for Phase 8. No phase may change both the meaning of a metric and the release threshold that judges it.

## Benchmark protocol

### Reference and candidate

Use three comparisons. **A/A** measures noise and determinism. **A/B** compares the pinned 6.3 revision with the current candidate, so small regressions cannot compound invisibly. **Previous/B** identifies the cost introduced by the latest change. Label every result with the exact revisions. Never use a test-profile executable to claim production speed.

1. Use the Ryzen 5 7640U and Radeon 760M Vulkan laptop as the primary gate. Record OS, adapter, driver, CPU power profile, plugged-in state, temperature, clocks when available, Rust version, build flags, binary hash and configuration. Separate hardware reports by device. Reject software rendering for hardware claims. Record missing secondary hardware as unverified.
2. Freeze inputs and initial state. Match cell scale, seed, edit history, weather phase, controls, camera, FOV, range, image size, quality, sample count, caches and resource limits. Test 1280 × 720 and 1920 × 1080 at 1× with MSAA 1, NAADF off and the native shading filter off. Add a default-settings lane if defaults differ.
3. Measure unloaded cold start separately. For sustained routes, precondition the laptop, warm up 10 seconds, then collect at least 60 seconds and 2,000 measured intervals per run. Extend both to equal work. Keep short fixtures intact from the first input. Repeat fresh throws, takeoffs and collapses to collect enough active intervals. Preserve the first failure and the worst frame.
4. Alternate order AB then BA. Use three pairs for triage, ten independent pairs for release and up to twenty if uncertain. Use separate processes, isolated saves and equivalent cache state. No compilation, video, capture readback or unrelated workloads during timings. Reject invalid runs by predeclared causes, such as adapter change or thermal throttling. Preserve rejected results and rerun the pair.
5. Run a deterministic fixed-tick workload, a fixed-camera graphics workload and an interactive wall-clock workload separately. In interactive mode require real-time progression with no accumulated debt. A fixed 90 Hz replay displayed at 63 FPS advances only 0.70 simulated seconds per wall second. Measure whether gameplay can actually schedule multiple ticks per frame.
6. Record one instrumented trace separately for diagnosis. Include task spans, waits, command submission, GPU timestamps, event IDs, tick lag, per-worker totals and a hash of the physical state. Record p50, p95, p99, maximum, counts over 16.67, 33.33 and 50 ms, and the longest consecutive hitch. Percentiles are frame intervals in ms. Report equivalent median FPS as 1000 divided by median ms.

### Four measurement lanes

| Lane | Hold constant | Measure | Why |
|---|---|---|---|
| Kernel | Identical geometry and recorded queries | ns/sample, bytes read, allocations, p95 | Expose a slow field query or face calculation |
| Headless world | Same initial snapshot, inputs, ticks and event boundaries | CPU ms per simulated second, critical path, worker time, state digest, final debt | Prevent offloading expensive work past the timer |
| Rendered replay | Same simulation state stream and camera route | CPU submit, GPU pass time, frame distribution, memory and visual diffs | Separate rendering cost from changed trajectories |
| Interactive play | Same actions and real-time duration | Input-to-visible latency, input-to-contact, missed deadlines, control response, task throughput | Catch a smooth-looking replay that plays slowly |

For a change that legitimately produces more debris, publish two runs. The first replays identical geometry and events. The second uses identical input with natural outcomes. Track total cost and cost per active cell, pair and event. Never use the normalized result alone to approve a slower player experience.

### Proposed release thresholds

These margins express measurement uncertainty. The target for every protected workload is **equal or lower time**. Do not spend the margins as a recurring allowance. Compare each route, resolution and device separately.

| Metric | Proposed gate |
|---|---|
| Correctness and visual identity | Zero unexplained missing or duplicated cells, wrong material hits, stale updates or invalid saves. Zero unreviewed differences in protected views. |
| Frame and simulation time | Paired median change ≤ 0% for p50, p95 and p99. One-sided 95% upper confidence bound ≤ +2%, +3% and +5% respectively. Apply the same p50 and p95 rule to CPU physics per simulated second and GPU frame time. |
| Hitch and responsiveness | No rise in median paired share above 16.67 or 33.33 ms. No new reproducible >50 ms stall. No extra tick of input latency or longer recovery from a deliberate burst. Inspect every new worst-case event. |
| Capacity | No reduction in the largest completed load tier at equal quality and latency. No dropped required contacts, skipped simulation time, smaller active world, hidden queue growth or unfinished jobs at exit. |
| Memory | No unexplained retained growth across equal cycles. Target equal or lower steady and peak RSS and GPU memory. Investigate any increase. A >5% median increase blocks release. Track shared-memory use without adding overlapping CPU and GPU totals. |
| Saves and streaming | No new visible pause or regression in p95 save, load, resurvey or support publication latency. Report file size, migration time, blocked time and background completion separately. |
| New capabilities | Where A cannot do the work, require the old workload to pass independently. Show incremental cost relative to B with the feature disabled, expected interaction capacity and a predeclared absolute limit. |

Calculate each run's percentile, then the paired change `100 × (B/A − 1)`. Resample **pairs of runs** 10,000 times with a recorded seed. Report the median paired change and the 95th percentile of resampled medians as the one-sided upper bound. Use paired absolute differences for zero baselines and rates. For short events, resample independent launches and report sample counts. Avoid treating consecutive frames as independent experiments.

- **Pass** when all hard checks and per-route timing gates hold. Claim an improvement only when the upper bound is below zero and the effect exceeds measured A/A variation.
- **Investigate** when uncertainty crosses the margin or a positive point estimate could be noise. Collect the second batch, inspect hot frames and rerun. An unresolved comparison remains open.
- **Fail** on a repeatable regression, missing work, incorrect state or visibility violation. Isolate the change. Repeat the last accepted run. Keep the old path available while fixing the cause.

**Absolute targets.** Track 16.67 ms at 720p and 33.33 ms at 1080p as practical p95 goals. Several existing scenes already miss these. A parity pass in a slow scene still carries an absolute performance deficit. For new interactions start with a proposed 2 ms p95 foreground physics envelope per 60 Hz frame in normal play and 4 ms in a mixed encounter, measured on the laptop. Meter queued work and simulation rate separately. Revisit these provisional allocations only after Phase 0 and prior to feature work.

### Correctness oracles

- **Identity.** Canonicalize discrete state in stable ID and cell order. Compare every tick on the same build and device, plus checkpoint round trips. For extraction phases demand the same recorded events and numerical equality wherever arithmetic order is preserved. When order changes, require documented tolerances and locate the first divergence.
- **Conservation.** Test isolated systems without gravity, then with accounted gravity, motors, player input, fracture losses, inflows and outflows. Mass ledger is exact for integer cells and finite fluid units. For momentum and energy use double-precision reference sums. Start with a relative residual limit of 0.01% per isolated event and 0.1% per closed ten-second trial, scaled by incoming absolute contributions. Establish dimensional absolute floors for near-zero cases using a higher-precision reference before testing candidates.
- **Convergence.** Compare full, half and quarter time steps, exhaustive exposed faces and denser water samples. For ordinary nonchaotic fixtures target position differences below one quarter cell and rotation below 0.5° after one second. Test the cap explicitly. A missed face, tunnelling or energy creation fails even if the trajectory average passes.
- **Chaotic events.** A different capsize or fracture tree can be valid after an intentional model change. Compare paired starts over at least 32 held-out phases or seeds, show individual results, distributions and uncertainty, then inspect outliers. Predefine acceptable outcome ranges from the old model and an independent physical reference. Keep calibration seeds separate.
- **Visuals.** Preserve packed primary hits, linear RGB, decoded output and camera metadata on unchanged routes. Add final visible object IDs, post-water depth, solver tick and motion history. Capture the same world with frozen state to isolate rendering changes. Compare native water rays against CPU occupancy, with material identity and the existing 2 mm water depth error limit. Record normal-speed motion and slowed impacts, including approach, stop, reverse and return. Do not replace a failing reference image.

## Protected benchmark matrix

An existing fixture is a starting point. Items described as new require a harness. Run every affected row plus the dry walking control for each change. Run the full matrix before a milestone becomes default.

| ID | Scenario and scale | Required evidence |
|---|---|---|
| B01 | Phase 0 walk, woods, coast, snow, falls and spawn at both resolutions | Locked hits and RGB, moving pan, warm and cold timing, GPU pass attribution |
| B02 | Idle, walking, sprint, jump, crouch if supported, swimming, boarding, teleport and return | Grounded path, eye smoothing, capsule clearance, wet fraction, input latency and stale-query count |
| B03 | Single cell, asymmetric tool, 16,383/16,384/16,385-cell packing transition, giant arch and far-origin rotation | Mass and inertia reference, no layout-dependent cracks, build cost, memory per body |
| B04 | 1–10,000 sleepers and 1/8/32/128/512 active bodies in empty space and dense piles | Broad-phase pairs, actual contacts, wake count, jitter, penetration, time per island and load limit |
| B05 | Five `skip_63.sh` throws, then plate and sphere controls, reverse spin and 1/8/32 simultaneous throws | Entry times, skips, peak heights, travel, impulse work, p95 per throw, one-sheet crossing, stable replay |
| B06 | Floating log, solid and hollow stone, puncture, open rim, cargo, repair and bailing | Draft, heel, flood volume, leak rate, pressure centre, material ownership, visible dry interior |
| B07 | `rowboat_63.sh` calm, storm, beam, gale plus matched phases, rowing backward, turn and coast | Stroke work, relative velocity, roll and pitch, first capsize, flooded mass, comparison with wind-only control |
| B08 | Walk, swim, oar, hull and debris disturbances. Two separated patches meet and diverge | Zero net spurious units per basin, seam errors, reaction balance, active cells, GPU upload and frame cost |
| B09 | 6 km ocean views, open water, coast, shoals, negative coordinates, changing wind and low flight | Phase continuity, CPU/GPU parity, visual sweep and storm p95, maximum spike at a field shift |
| B10 | Seed 19 river, 1/5/16 sources, rain, blockage, draining reservoir, open and sealed cave | Complete water budget, source continuity, resurvey cost, offscreen return and saved state |
| B11 | Strong and weak pick, blunt and sharp profiles, shaft hit, 96 swings, an hour of walking excavation, two-hour soak | Hit rate, force and broken bonds, traversable metres, actual chip count, passable floor and memory slope |
| B12 | Seed 19 ledge, 24 overlapping cuts, anchored and unsupported controls, hundred-metre slab | Release time, duplicate count, component mass, contact work, river response, render and worker spikes |
| B13 | DA62 and Skyhawk control cases, runway, takeoff, trim, stall, crosswind, gear, asymmetric thrust and wing loss | Existing flight envelopes, force and torque by contributor, contact impulses, seat acceleration and offscreen wreckage |
| B14 | Interrupted saves, stale worker completion, world mismatch, old saves, restored wake, replay from arbitrary ticks | First differing tick, file sizes, restore time, explicit rejection reasons, no lost motion or duplicate bodies |
| B15 | New combined 30-minute route and repeated hot restart | Work completed, frame and input tails, peak memory, task backlogs, maximum sustained rate and final state |

### Mixed-world release demonstration

Use one persistent seed 19 river scene with a confirmed channel, verified support and fixed weather timeline. Save the initial state and route. Record the sequence once as input and once as world states. Separate a controlled rock impact from an aircraft crash so the first failure can be located.

1. **Minutes 0–5.** Walk from dry ground through knee-deep water. Strike a bank, pick up a real released stone, throw it through the wake, then load cargo aboard a generic hull.
2. **Minutes 5–10.** Row into and across growing waves. Move cargo. Beach the boat, board again and pass a waterfall. Keep a distant monitored source flowing.
3. **Minutes 10–15.** Cut a supporting pillar. Follow the release, fragmentation, water displacement and partial dam. Measure the delay from contact to the first visible reaction and to settled flow.
4. **Minutes 15–20.** Breach a compartment. Repair and bail it. Walk across grounded debris. Save at a defined active tick and continue past it.
5. **Minutes 20–25.** Compare the restored trajectory with the uninterrupted run. Fly the camera 6 km away and return. Check the offscreen water and support state against a paired run with the camera left behind.
6. **Minutes 25–30.** Replay a damaged wing or aircraft entering the river. Remove the blockage. Let debris settle and compare the final water, material and momentum ledgers. Repeat from a hot restart.

If inventory throwing, repair controls or boarding are unavailable, use a deterministic actuator that calls the same physical API. Label this a physics demonstration. Keep human interaction acceptance open until the controls themselves are playable.


## Reference measurements and replay commands

Use the following observations to catch setup mistakes. Regenerate every reference for qualification on the same laptop, driver, power profile and binary configuration as its candidate. These are historical observations from different runs.

| Source in the repository | Observation | What remains to prove |
|---|---|---|
| `OCEAN_6_3.md`, skip run | Flat throw skipped twice over 49.28 m. Without spin it skipped twice over 28.74 m. Round, slow and steep controls produced zero skips. | Reproduce the fixture, then vary wave phase, orientation, mass and material. Two skips alone can hide bad energy transfer. |
| Same flat run | Frame p50/p95/p99 of 15.87/18.62/28.58 ms. Rigid p50/p95 of 0.174/0.436 ms. 60 of 269 frame intervals missed 16.67 ms. | A short single-body run cannot establish capacity. Measure the frame tail, GPU time and simultaneous impacts separately. |
| `OCEAN_6_3.md`, earlier wake build | 720p calm p50/p95/p99 of 16.26/17.96/19.86 ms and storm 25.26/29.66/29.80 ms. | Budget storms separately. Profile water, weather and shading before attributing the difference to physics. |
| `MINING_6_3.md` | The hour test advanced 16.025 m over 3,990 swings. A separate two-hour test produced 12,974 pieces with 185 awake at peak. | Keep the walkable cross-section, tool condition and recovery checks. Measure full release gameplay separately from the test harness. |
| `REVIEW_6_3.md` | Seed 19 used a 97-cell pillar supporting a 341,139-cell ledge. | Time the entire release, fall, collision and return to rest. Include all deferred work. |

### Existing entry points

Run from `frontier-main/frontier` with a fresh output directory per attempt. Build each revision in isolation. Verify the executable path selected by every wrapper. The following are starting points for Phase 00. GPU captures require the laptop's Vulkan session.

```bash
cargo build --release --locked --bin frontier --bin landscape
python3 -B tools/test_phase0.py
tools/replay_63.sh
mkdir -p output/check-63
tools/skip_63.sh flat --report output/check-63/flat.json
tools/pick_63.sh replay output/check-63/pick
FRONTIER_FIXED_REPLAY=1 tools/rowboat_63.sh storm \
  --benchmark-input-lock --uncapped --warmup 0 --route static \
  --route-clock frame --route-step 0.03333333333333333 \
  --frames 240 --report output/check-63/storm.json
```

- Check free space before any gallery run. With adequate space, use `python3 -B tools/phase0.py capture output/check-63/native --lock reference/gallery/phase0-760m.json` on the matching configuration. Retain the historical lock unchanged. Keep hashes, manifests, compact diffs and failures. Rotate disposable raw frames after verification.
- For a short walking smoke test use `python3 -B tools/compare_63.py NEW_OUTPUT PATH_TO_BASELINE PATH_TO_CANDIDATE --repeats 3`. Its short route cannot qualify frame tails. The first mode in `tools/benchmark_ocean_63.sh` disables the ocean. Keep it as a feature-cost experiment only.
- Check the test profile and ignored cases in `tools/replay_63.sh`. Separate functional results from full optimization timings. Point play sessions at a disposable `FRONTIER_WORLD_SAVE` and retain read-only copies of historical fixtures.

### First six changes to review independently

1. Freeze the 6.3 binary, environment, saves and native captures. Record which fixtures reproduce and investigate mismatches.
2. Introduce a paired runner, provisionally `tools/compare_64.py`, and validate on A/A, an injected stall, a missing simulation tick and a changed image. The runner is in the trial branch.
3. Add read-only counters for ownership, timing, work queues and physical state to the reference harness. Quantify their overhead.
4. Record tick-indexed inputs. Reproduce one walking route, a skip and a pillar cut across two fresh processes.
5. Introduce unit and material adapters with compatibility values. Review density and controller differences in isolated calibration replays.
6. Cache mass properties on an ordinary mined piece. Compare every edit against a full recomputation and follow that piece through sleep and reload.

Stop the first review cycle here. A defensible baseline, a runner that can detect a deliberately bad result and one correct object lifecycle make the larger migrations independently testable.
