# MicroVoxel engine principles

Project direction agreed on 2026-12-24. Apply this to engine research, implementation and review, including a successor to Frontier 6.8.

**Build a beautiful, fully destructible world of tiny cubic voxels that feels like the same place on foot and in flight.** A player should be able to spot a mountain from the air, land beside it, walk into a cave, tunnel through the ridge, take off again and see the opening they made.

## What every implementation must preserve

1. **Native microvoxels everywhere.** The reference cell is a 6.25 cm cube (16 cells per metre). Keep one uniform native grid throughout a world, including distant and underground regions. Individual blocks and faces should be evident up close. Preserve direct voxel rendering for terrain and vegetation without replacing them with meshes.
2. **Expressive, genuinely volumetric worlds.** The representation must support multiple surfaces in one vertical column, caves, arches, overhangs, cliffs, tunnels and arbitrary excavation. A height field can guide regional geology but cannot define the limits of the world.
3. **Deterministic procedural generation.** The seed, generator version and world settings define the base world at every integer cell. Generation order, thread scheduling, camera path, cache residency and render quality must never change it. Support arbitrary seeds within the declared seed domain and continuous exploration throughout the supported coordinate range, without artificial tile borders or handpicked showcase dependencies.
4. **Everything is destructible, without exception.** Every physical object and every part of the environment must support native-scale destruction. This includes terrain interiors, distant mountains, vegetation, structures and vehicles. A procedural rule, repeated model or distant representation cannot make anything immune to edits. Destroying one instance must leave other instances intact. Changes must survive unloading, regeneration and revisits.
5. **One authoritative world.** Rendering, picking, collision, physics, lighting and editing must use the same spatial coordinates and agree on the current world state. Apply edits and simulation changes consistently. A cached image or approximate representation must never dictate a gameplay result.
6. **Real-time operation on consumer hardware.** Judge performance during ordinary movement, changing views, streaming, flight and destruction. Stationary results alone cannot establish playability.

## Beauty is a design requirement

Aim for breathtaking Earth-like landscapes at every scale. Look for convincing mountain silhouettes, connected valleys and watersheds, distinct geological forms, varied coasts and believable transitions between climates. On the ground, look for natural plant spacing, local variation, grounded roots, legible block faces, cave depth and lighting that responds to the landscape and its destruction.

Judge new generators on unselected seeds as well as curated scenes. Inspect the same region from altitude, during descent and on foot. A generator that produces spectacular isolated views but repetitive everyday terrain needs more work. Treat visible generation grids, square vegetation patches, straight tile seams and unintended rows of trees as defects.

## Rendering freedom and its limits

**A display LOD is allowed only if its use is imperceptible.** This revises the earlier blanket ban on LODs. The authoritative native world never changes resolution. Exact rendering remains the reference against which a display approximation must earn its place.

Acceleration hierarchies, lossless compression, exact occupancy caches, temporal reuse, antialiasing, reconstruction, variable internal resolution and display LODs are all open to investigation. No particular technique or native output resolution is mandatory. Preserve the tiny-block appearance wherever it is resolvable.

Reject visible popping, morphing, thinning vegetation, missing silhouettes or openings, streaming holes, ghost trails, smearing, objectionable shimmer and any visible reduction in quality during movement. Camera motion must be continuous below one voxel. Use atmosphere for believable light and weather. Never use forced fog to conceal missing geometry.

Evaluate transitions in motion, including fast approaches, banking, reversals, stopping and restarting. A pair of attractive stills cannot establish that an LOD is invisible. If an approximation fails at a supported speed or altitude, fix it or remove it from that operating range.

## Design for flight and configurable scale

- **Flight simulation is a core use case.** Establish reliable subsonic flight at ordinary altitudes, including low passes, takeoff, landing and transitions to walking. Keep high-altitude supersonic flight as an explicit research goal. Consider it when choosing coordinate precision, traversal, streaming and prediction. Prove its feasibility separately before promising it.
- **6.25 cm is the baseline.** Design toward a selectable voxel size per world. Keep physical dimensions and speeds in real units and derive conversions, tolerances and traversal bounds from the configured pitch. Document any fixed-size assumptions. Changing pitch by distance is not world configuration.
- **Performance targets remain open.** Report actual hardware, resolution, quality, view distance, speed, altitude, memory, cold readiness, frame-time percentiles and stalls. Earlier proposed FPS, distance and loading numbers are provisional benchmarks until explicitly adopted.

## Freedom to replace the implementation

New mathematics, world representations and generator versions may produce entirely different terrain from the same 6.8 seed. **Preserving existing generated landscapes is not required.** Keep old fixtures as comparison evidence. Identify world versions explicitly so changed content cannot be mistaken for a regression or a speedup.

Every subsystem, language and graphics API is open to replacement, including a complete rewrite when experiments justify it. Prototype the riskiest idea first. Compare alternatives under the same constraints and report measured results separately from estimates.

## How to decide whether a change is ready

1. **Check world correctness.** Compare native queries across generation orders, cache eviction, page boundaries and edit histories. Cut through a boundary, leave, return and verify the result in rendering, picking, shadows and collision.
2. **Check appearance.** For an unchanged world, replay matched cameras and lighting against an exact native reference. Compare first hits for exact paths and inspect motion for display approximations. For a new generator, compare terrain diversity and beauty across equivalent scene types and random samples.
3. **Check real workloads.** Measure walking, turning, dense vegetation, caves, destruction, flight and cold streaming separately. Include worst stalls and failure cases. Keep capture overhead separate from timing.
4. **Decide from evidence.** Explain what improved, what regressed and what remains unproven. A faster result that silently removes content or weakens a core requirement fails the comparison.

For the current Frontier implementation, see [Evaluation](EVALUATION.md) for the available checks.
