> **Historical record.** For 6.8 development follow the [current guides](../../DOCUMENTATION.md). Commands and priorities below belong to this snapshot.

# Frontier 6.3 development plan

Branch `6.3-changes` starts at `34b7b94322d99815ceca99c008ebb2548b18190c`. This document proposes work and acceptance tests. See the [Phase 0 measurements and replay guide](PHASE0_6_3.md) for the first inspection checkpoint.
See the [current 6.3 review](REVIEW_6_3.md) for playable changes, measurements and open release checks. The [first preview](STATUS_6_3.md) preserves the earlier benchmarks and footprint study.

## What stays fixed

- Keep one world at 6.25 cm per cell, a 6 km view, and the meshless native path for terrain, vegetation, edits, debris and water. No display LODs, distance swaps, mesh proxies, impostors, crossfades or fog used to hide missing work. Preserve real holes, thin features, distant moving water and native picking.
- Match today's default with native shading filtering off. Hold resolution, pixel samples, weather, camera, seed and simulation tick fixed. No resolution scaling, smoothing, previous-frame color substitution or subpixel error allowance to claim speedups.
- Group computation only where every affected ray retains its original result. An acceleration structure can answer “definitely empty” without drawing anything. An uncertain answer always continues the original traversal.
- Internal physics groups may represent many cells. They never replace the visible cells. Activation is driven by physical events and edits. Camera distance must not change the shape, break strength or visible flow.
- Separate optimization commits from intentional art changes. Compare art changes against the locked baseline before adopting any new reference.

## Phase 0 — Lock the reference and establish costs

- [x] Reproduce the legacy primary check and lock repeated native stills at two resolutions.
- [x] Detect deliberately wrong hits and preserve original 720p image bytes.
- [x] Run CPU ray, GPU terrain, thin vegetation, water, structural and edit fixtures.
- [x] Diagnose the historical stuck walking camera and fix the benchmark clock.
- [x] Record three cold and warm shader-cache pairs at both resolutions on the corrected lane.
- [x] Compare the footprint switch on matched frames and prepare the visual inspection.
- [ ] Review snow, coast and water with Drew before changing the visual baseline.
- [ ] Expand timing beyond the walking lane and cover the full stop, return and teleport in continuous native playback.
- [ ] Add per-pixel final water, cell and plant identity, simulation tick, queue age and peak device memory telemetry.
- [ ] Record the modified-cliff sequence and repeat on a discrete GPU when available.

Start with [the existing primary check](PRIMARY_VISUAL_CHECK.md) and its exact spiky-terrain comparison. Add full-range Eroded replays for trees (271), waterfall (19), coastal flight (3173833221548272236), walking (14834147253706129668), snow ridges and the modified cliff. Include spawn, walking, a slow subpixel pan, stop, reverse, rapid turn, low flight and teleport. Cross the same landmarks in both directions. Include a one-cell hole, thin trunk, bridge, overhang, edited tower and grazing sunlight.

Record commit, adapter, driver, seed, recipe, native lattice selection, active shader flags, camera matrices, water tick, edit revision and cache state. The generic renderer labels in [capture metadata](../../renderer/src/lib.rs#L1857) conflate native and sampled paths. Record the actual pipeline and distinguish voxel_filter from native_shading_filter. Capture native cell, face, depth, material, water ownership, vegetation identity and final color. Lock random sequences and time. Keep an independent short-ray CPU oracle for difficult cases and a bypass switch for each acceleration.

Measure 720p and 1080p on the 760M and a discrete GPU when available. Use paired cold and warm runs, three repeats, matched route ticks, fixed quality and separate recording runs. Log frame p50/p95/p99, worst frame, per-pass GPU time, CPU waits, peak RAM/VRAM, upload bytes and work queue age. The December 1 saved runs guide investigation only. Reproduce them before claiming a gain. A 16.67 ms frame is a goal to test on named hardware.

**Exit** — Repeated baseline runs agree or nondeterminism is isolated. A deliberately wrong hit fails the comparison. Publish the baseline and replay commands.

## Phase 1 — Diagnose the footprint issue

The native shading switch defaults off in [settings](../../renderer/src/settings.rs#L198). [Terrain shading](../../renderer/src/native_lattice.wgsl#L1584) uses projected footprint to attenuate the detail gradient. It also affects grain, rock bands, fractures, forest floor and face lighting. [Foliage](../../renderer/src/module_flora.wgsl#L875) changes cluster contrast. This can soften the image even with identical hit geometry. The off path still uses pixel_width for fine pigment weighting at [line 1664](../../renderer/src/native_lattice.wgsl#L1664). A different grain term uses its own footprint at line 1795. Check their material branches separately. Keep conservative traversal bounds independent of all shading controls.

Replay the same pan with the flag off and on, then isolate one term at a time in diagnostic builds. Compare hit buffers, edge contrast, thin branch visibility, detail in oblique slopes and per-frame color differences. Check whether removing residual fades improves the preferred image or causes sparkle. Do not remove them as part of a speed change.

**Exit** — Identify which terms explain the visible difference with side-by-side stills and synchronized video. Keep the preferred off baseline intact throughout optimization.

## Phase 2 — Accelerate exact rendering

1. **Vegetation first.** Split the recorded placement tile time into candidate generation, projection, overlap, occlusion, memory traffic and synchronization. Count duplicate work and empty tiles. Cache immutable seed-derived instances with stable IDs and local revision keys. Recompute view-dependent projection and visibility. Compact nonempty work, keep deterministic tie order and conservatively reject only fully hidden tiles. Include wind and edited bounds.
2. **Terrain traversal.** Inspect existing beam, interval, column-cache and ray-resume paths in [native lattice](../../renderer/src/native_lattice.wgsl#L1160). Count steps and divergence by scene. Test shared conservative bounds for neighboring rays over the same segment. Skip only when *all* rays provably miss all relevant occupied intervals. Otherwise subdivide the work or use existing per-ray traversal. Round bounds outward and handle boundary ties, negative coordinates, near-horizontal rays and edits. Never share a sample merely because rays hit the same material.
3. **Reuse.** Start with a stationary camera and extend [local water repair](LIVE_WATER.md) to edits and moving bodies using old and new bounds. Under motion use a previous hit as a search hint only. Prove the current ray's earlier path clear and recompute the hit. Recompute lighting when sun, shadows or materials change. Include newly exposed pixels and reflection/refraction rays. Fall back immediately when proof costs too much.
4. **Large edits.** Instrument [edit arena](../../renderer/src/native_edit_arena.rs#L220) fallback counts, fragmentation, header capacity and CPU/GPU transfer time. Compare paged allocation and dirty-range writes against full staging. Publish matching geometry, edit and visibility revisions together. Do not display a partial collapse.

**Exit** — Require zero changed hit records and zero changed final pixels against the deterministic same-device reference for speed-only changes. Compare every frame, including edits and reverse passes. Investigate baseline instability separately. Keep only repeatable wins after including validation overhead. If skipping cannot be proven, keep tracing. No promised speedup.

## Phase 3 — Consolidate the engine in small steps

Map the default launcher through world, renderer, mining, contacts, support and water. Inventory alternative backends, fixtures, flags and save readers. Move pure simulation types and replay tests out of the renderer behind small interfaces, one subsystem per commit. World owns canonical cells and revisions. Simulation owns time, damage, bodies and water. Rendering consumes coherent read-only snapshots and changed bounds. Preserve old worlds and keep research paths available for comparison until their callers and fixtures are covered. No bulk deletion.

Add fixed-step replays, stable event ordering, simulation debt counters and a catch-up policy that carries outstanding work. Run the same inputs with different presentation rates. Separate loading and simulation budgets.

**Exit** — Headless replay of a cut, fall, splash and save/reload matches the previous behavior before physics changes. Compare old checkpoint fixtures and default visuals.

## Phase 4 — Make sustained editing reliable

[Support publication](../../world/src/structural_support.rs#L290) currently checks shared edit identity. [The worker](../../renderer/src/impact_support.rs#L108) can retry after intervening edits. Measure retries under continuous cutting and unrelated distant edits. Track read dependencies including searched supports, empty boundaries, tree masks and footing cells. Return local deltas, validate dependencies and merge into the current world. Never overwrite unrelated edits with a worker snapshot. Coalesce repeated cuts, preserve impulses and give aging regions scheduling priority. For continuously conflicting regions serialize a short local batch at a simulation tick boundary.

Use compressed spans and brick masks throughout detachment. [Current extraction](../../world/src/structural_support.rs#L342) enumerates every released cell. Compute mass and inertia from uniform runs where possible, retaining pigments and exceptions. Publish the removed occupancy and new body atomically.

**Exit** — A long moving cut produces visible releases before input ends. Distant edits do not restart local work. No duplicated or vanished cells, stale supports or unbounded backlog. Compare the existing 912,464-cell arch fixture, including peak temporary memory.

## Phase 5 — Load-bearing rock and progressive failure

Keep the current exact connectivity test as a fast release path. Build a sparse graph around affected structures using connected components within bricks and exact face connections across bricks. Never fuse disconnected pieces sharing a brick. Store mass, center of mass, contact area, section geometry, material, damage and persistent cracks. Include loads extending beyond the immediate edit. Expand the solve to stable anchors when boundary forces remain uncertain.

Start with self-weight and bending in a cantilever. Add compression, tension and shear limits, then redistribute load after failure in deterministic batches. Split stressed regions along native faces. Calibrate rock, soil, wood and ice separately. Keep untouched generated worlds stable and reseed the solve after excavation, impacts or added weight. Test one-cell supports, wide pillars, a stone arch, a bridge and a tree rooted on a slab.

**Exit** — Weak supports fail under increasing load, strong controls remain stable, unloaded cracks persist and repeated runs agree. Measure time from edit to first crack and first moving body. Treat 100 ms to first response as a prototype target.

## Phase 6 — Cliff-scale fracture, collision and debris

Reuse rotation, sleeping, swept contact and impact fracture from [detached voxels](DETACHED_VOXELS.md). Begin with a 5 m block, then the arch, a 25 m slab and finally a 100 × 50 × 20 m section (409.6 million cells if solid). Use compressed compound bodies with native ray queries. Refine contacts near thin obstacles and high-energy impacts. Test rotating concave pieces and large piles. Budget broad-phase pair checks, contact work and fragment creation.

Index small loose pieces spatially. Sleep and store settled pieces with their transforms and exact occupancy, preserving picking, walking, shadows, water obstruction and wake-up after excavation. Do not silently discard gameplay mass. Dust and decorative chips may have independent lifetimes.

**Exit** — Compare mass, momentum and energy accounting across splits, test secondary impacts and run a two-hour mining soak. Track active versus sleeping costs, memory growth and save size. Aim for under 2 ms main-thread structural work per frame and 30 FPS during the large collapse on a declared target machine. Report failures as well as successes.

## Phase 7 — Persistent rivers and voxel cellular automata

Start with the [existing spillway and wave tests](LIVE_WATER.md). The current system already supplies upstream head and exports downstream flow. The 8 m surface disturbance patch, edited water and falling parcels have different responsibilities. Document which solver owns each cell and each boundary transfer before combining them.

- Give springs explicit world-space source cells with a target head and maximum discharge. Admit only available capacity through open faces. Track external input and downstream export. Let unsupplied pools spread and settle. A blocked spring must not inject into solids or stack water indefinitely.
- Prototype a sparse 3D cellular automaton using integer fill units and six face neighbors. Propose gravity transfers first, then lateral pressure equalization and bounded pressure relief for enclosed water. Resolve competing transfers against donor volume and receiver capacity simultaneously. Carry fractional flow residuals, use deterministic tie breaking and test directional bias. Compare a momentum-carrying version against the current spillway before replacing it.
- Schedule changed cells and neighbors only. Sleep at equilibrium, wake on source, pressure, terrain or body changes. Exchange boundary flux exactly once per tick. Store source state, fill, residuals, in-flight water and tick in saves. Never let the surface wave patch count the same water twice.
- Verify each tick that initial storage plus imports equals current storage plus exports, including airborne parcels, unsettled transfers and displacement. Test a sealed tank, finite draining lake, joined containers, a spring-fed river, blocked inlet, dam breach and a diverted channel.

**Exit** — No negative fills, overfilled cells, spontaneous water creation or perpetual oscillation in closed fixtures. Seed 19 and 40961 maintain the existing ledger and reach tests. Turning off a source lets finite water drain naturally.

## Phase 8 — Waterfalls that exist before arrival

The current nearby solver shares up to 3,072 airborne parcels across four reaches. Instrument discovery latency, reach eviction and missed distant flows. Separate discovery from camera proximity. Index spillways deterministically from generated channels and edits. Persist their inlet, outlet, bed, flow state and simulation time.

First keep one fall running independently of the camera and expose its actual occupied native spans to all rays. Then test five simultaneous visible reaches. For unchanged repeating flows, investigate storing losslessly compressed sequences of native occupancy and simulation state only if an exact repeat can be demonstrated. Index by world tick, never camera distance. If no repeat exists, continue the solver. A dam, diversion, upstream change or interaction invalidates dependent future states at the causal tick. Resume from the same state. No decorative curtain, camera-triggered restart or distant replacement.

**Exit** — Watch from 6 km where resolvable, fly to the lip, turn away, return, and compare both viewpoints at the same tick. Block the inlet while watching from afar. Verify the last water falls, the pool receives it and the channel dries or diverts. Repeat with save/load and multiple falls. Measure memory and simulation cost. If exact persistent flow exceeds budget, report the supported reach count before changing scope.

## Phase 9 — Couple water, rubble and the landscape

Compute submerged volume from occupied cells, buoyancy at the displaced center, bounded drag and reciprocal water impulses. Reserve displaced liquid before committing new solid occupancy. Route excess to connected free space or store it under pressure with explicit accounting. Wake sleeping water when rubble settles or is removed. Test a floating log, sinking boulder, blocked chute, lake formation, overtopping and sudden release. Add erosion only after the closed-volume and debris tests pass.

**Exit** — The cliff falls into a river, changes its course, and survives save/reload with matching water, damage and collision state. The player can walk on and excavate the pile.

## Phase 10 — Visual polish and integration

Stage separately reviewable changes to terrain self-shadowing, contact light, cave darkness, geological strata aligned with fracture strengths, wet rock, roots, canopy light, cloud intersections, exposure, dust, spray and fresh fracture faces. Render native surfaces throughout. Compare synchronized walking, flight and destruction footage against the approved reference, including dim interiors and backlit waterfalls. Accept visual changes independently from speed results.

Run the complete cliff replay from cold spawn through sustained cutting, failure, collision, flooding, walking, mining, checkpoint and reload. Publish per-phase timings, memory, comparison captures, known failures and rollback points. Run workspace tests and compatibility fixtures on the supported toolchain. Merge to main only after review of the branch and evidence.

## Delivery order

Phases 0–2 establish visual trust and measured performance. Phase 3 provides shared simulation boundaries. Phases 4–6 and 7–8 can then progress independently against those boundaries. Phase 9 joins them. Phase 10 delivers art and integration review. Keep a runnable branch after every step. The first implementation slice is a deterministic native capture and hit comparison plus the vegetation tile timing breakdown.
