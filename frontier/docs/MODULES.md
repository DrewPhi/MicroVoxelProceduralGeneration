# Updating MicroVoxel 6.8

Run commands from `frontier/`. Read [the engine principles](../MICROVOXEL_PRINCIPLES.md)
and [evaluation guide](../EVALUATION.md) first. All paths below are relative
to the workspace.

See the [integration measurements](MODULE_VERIFICATION.md) for the first
module split and its remaining limitations.

## Choosing the smallest change

Use the existing module when changing a formula. For a competing algorithm,
implement its interface alongside the current implementation, test it through
the same owner, and change its type selection or host wiring. Rust resolves
these choices at build time. Rebuild the game to switch. No library loader, plugin ABI or
per-cell registry is involved.

| Work | Interface and selection | First checks with `./eval quick` |
| --- | --- | --- |
| Earth visibility, shading and composition | `renderer/src/earth.rs` defines `Backend` and `Survey`. Change its private `Active` alias. `highlands.rs` implements the current pass. | `tools renderer` |
| Render a different view of a session | Implement `scene_view::Consumer`. `gpu/upload.rs` consumes the desktop scene. `app/present.rs` selects the consumer. | `tools renderer creature-game` |
| Camera and interaction | `renderer/src/camera.rs` owns rays. `native_eye.rs` specifies the native eye. Implement `player_edit::EditResidency` for bounded editing. | `renderer destruction` |
| Surface waves, wakes and ripples | `physics/src/liquid/wakes.rs` defines `Solver<SIDE>`. Change `EarthWakeSolver` in `renderer/src/voxel_waves.rs`. | `physics water` |
| Local finite water and breaches | `world/src/fluid/solver.rs` defines `BulkSolver`. Change `EarthBreachSolver` in `renderer/src/play_water.rs`. Other callers can use `FluidWorld::step_with_solver`. | `earth water` |
| Rigid contacts, joints and hinges | `physics/src/contact.rs` defines `Solver` and `EngineSolver`. Use `Graph::solve_with` to try one alternative locally. | `physics destruction aircraft` |
| Impact energy and material response | `renderer/src/destruction_damage.rs` defines `TerrainDamage`. Select `EarthTerrainDamage` in `destruction.rs`. | `destruction aircraft` |
| Construction and moving edits | `world/src/construction.rs` owns Blueprint and EditPreview. Apply player reach, supply and clearance at `renderer/src/mining_build.rs`. Route bores through `body_carve.rs` and radial cuts through `body_sphere.rs`. Validate the original owner and apply motion only at fracture publication. The Build launcher and `./eval visual --construction` exercise player commands. | `destruction renderer tools` |
| Excavation and exposed bodies | `world/src/excavation.rs` certifies page candidates. The habitat provider must include nonblocking plants in `excavation_candidates`. Only certify `clear_atlas_tile` for a 32³ tile with no atlas geometry at all. When uncertain, return false and allow exact sampling. `mining_bomb_pressure.rs` owns pre-cut allocation. `support_blast.rs` spends release work only after publication. Use scene-local reports and preserve checkpoint compatibility. | `destruction aircraft water`, then `physics-load` |
| Aircraft and rubble | `lattice_jobs.rs` gathers native hits in stable order. Keep rewinds and the impulse graph serial. Apply secondary load after the solve in `actor_breakage.rs`. Compare the same six seconds using `./eval perf --hangar --profile-collapse` with and without `--serial-aircraft`. | `aircraft destruction` |
| Structural publication and project edits | `renderer/src/edit_cache.rs` binds a `Builder` and its payload. Implement `EditStage` on the live cache. | `renderer destruction runtime` |
| Animal roaming and social direction | `creatures/src/population/policy.rs` defines `HerdPolicy` and `EngineHerd`. Use `Population::step_with`, `advance_with` or `step_near_water_with` for a local trial. | `creatures creature-game` |
| Plant and rock model geometry | `habitat/src/habitat.rs` defines `ModelSource` and `GameModels`. `models_with` builds an isolated atlas. | `flora aircraft destruction renderer` |
| Simulation scheduling and replay | `physics/src/presentation.rs` owns `SceneTime::admit_frame`. `runtime/src/simulation.rs` owns project scheduling. | `physics runtime renderer` |
| Window, controls, capture, packaging | `renderer/src/app/` owns launch, controls, streaming, edits and presentation. `renderer/src/gpu/` owns device, uploads, pass ordering and capture. | `tools renderer launcher` |

The table describes the interfaces in this build. The classic rolling terrain
fixtures, full graphics API, terrain generator, ocean spectrum, supplied
waterways, internal body fracture and animal gait solvers have their own
implementations. Replacing any of those may require a new interface. For
example, a different Earth density function must agree with the GPU evaluator,
bounds, edit rules and source identity. A new water transport policy need
only implement the transport contract if its state still fits that contract.

## Data flow and ownership

1. `frontier_world::World` owns native material and edit identity. Construct
   playable worlds through `frontier_habitat::world` or `airfield` so collision,
   harvesting, light queries and drawing use the same procedural flora.
   `World::empty` is also valid for construction.
2. `app/present.rs` requests time from `SceneTime` and passes each admitted
   slice to `app/scene.rs`. Playback, controls, device readiness and audio
   belong to the host. Pausing, zero steps, catch-up and a restored fractional
   tick are different cases. Keep a single admission decision.
3. `simulation::Session<E>` owns the live world and actors. Its methods in
   `simulation/{movement,actors,water}.rs` take physical inputs, weather
   snapshots and optional edit preparation. Keep the previous water
   publication available for buoyancy. Process impacts while body indices
   still match the sweeps. Only then finish pending fracture and advance
   water. Project-owned channels and tanks advance their own ledger once.
4. `Session::publish` lends the latest world, physical and display cameras,
   bodies, vessel, mining models and water to a consumer. The borrow ends at
   return. Store derived data under a matching source and revision, never
   pointers to actors. The headless inspector test demonstrates native picking
   before construction, after movement and after removal.
5. The GPU host publishes model and water data, updates its derived caches,
   encodes visibility and draws against the shared depth attachment. It also
   composes the sky, instruments, UI and captures. A render pass receives an
   immutable world and a short-lived `earth::Context`. The live app and surveys
   use the same selected Earth backend.

`world` and `physics` have no engine dependencies. `habitat` depends on
`world`. `runtime` and `creatures` may consume `world` and `physics`.
`frontier-renderer` still packages both the application and the GPU code.
Keep GUI, device and shader dependencies out of the CPU crates. The source
checks in `tools/test_module_boundaries.py` flag direct imports and manifest
edges. Rust visibility, type checking and substitution tests enforce the
interfaces. The source checks alone cannot prove full isolation.

## Replacing the Earth pass

1. For an AA or lighting experiment, start in `highlands_sampling.rs` or
   the corresponding shader. Keep `tools/evaluate.py`'s `SHADERS` list in
   sync with worktree-loaded files. A new visibility algorithm with different
   resource ownership can live in a sibling module registered in `earth.rs`.
2. Implement `Backend` for the new type. Report its actual name, range and
   optional stage labels. Match camera conventions, format, samples and
   depth. Honor empty-source builds, arbitrary edits, water, hull exclusions
   and moving casters. Signal receiver replacement to rebind shadow textures.
   Use `water_view::Surface` to read field, hull and packed displacements.
   For airborne instances the supplied jet precedes local spray. The two
   slices can be iterated without concatenation.
3. Implement `Survey` so validation exercises the same code. Reset all
   seed-dependent state on a seed change. Explicitly reject unavailable
   diagnostics. An old cache or silently substituted renderer invalidates a
   comparison. `Installed::get` and `get_mut` expose only the two traits.
4. Change `type Active`, build and compare. Keep native occupancy, the Q19
   eye, Q22 center ray and source version unchanged for display-only work.
   Preserve exact edits, shadows and geometry across moving views. Test a
   still, motion, close construction and a fresh session after a seed change.

## Replacing a solver or generator

- **Water.** `OpenFaces` enumerates active, loaded, permeable face pairs.
  `BulkFlux` owns capacity and source reservations. Do not spend incoming
  mass again in the same tick. A wake solver borrows a patch and returns
  `Publication::Transfers` or `Crests`. Respect native depth, ceiling, basin
  conservation and closed faces. Pressure and step height are scratch.
  Occupancy, continuous height, edge speed and credit, wind and phase must
  survive restart. Preserve the worker's stale-result rejection and rollback.
  Test a changed bed, negative cell coordinates, a sleeping region, a
  checkpoint under load and resuming with the previous solver.
- **Contacts and breakage.** A contact kernel returns the impulse on A and
  energy loss. The graph applies the reaction and owns ordering and motor
  budgets. Terrain damage supplies a coupling fraction, work per voxel and
  an optional threshold. The host charges actual work once per cell and
  owns removals and ejecta. Keep detached-body bond propagation separate.
- **Worker edits.** A `Builder` owns a cheap snapshot and produces CPU data.
  `EditStage` publishes on the owner thread. Keep lineage and revision checks
  ahead of any replacement. The rolling window accepts prepared overlays.
  When replacing that cache, also wire the provider in `app/scene.rs`,
  `app/present.rs` and the deferred commit checks in `app/edits.rs`.
  Earth consumes world revisions directly. A draft replacement resets the
  project schedule through `Host::replace_draft`.
- **Wildlife.** `HerdSense` contains the pre-step neighborhood. Return a
  deterministic `HerdCourse`. Manual drives, urgent reactions, feeding,
  pursuit and physical steering remain with the host. Test serial and parallel
  behavior plus restoration. Rig definitions belong in the [creature
  framework](CREATURE_DESIGN.md).
- **Vegetation.** Supply root-relative native voxels and optional shoots.
  Preserve each atlas slot's role, attachment and dimensions. The shared
  packer produces pigments, bounds, clearance and lighting inputs. Check all
  eight orientations, placement, gameplay removal and the shadow map. A new
  slot layout also affects the shader and CPU placement code.

## Versioning, comparison and rollback

Keep each change reviewable with one purpose per commit. Put a new
implementation and its tests in one commit. Put the default selection and
its measurements in a following commit when practical. To roll back a
selection, revert its commit or restore the earlier type alias and rebuild.
Keep generated captures, binaries and target directories out of Git.
Track source assets and intentionally curated fixtures.
A selection rollback is safe for saved work only when it can read all saved
state and the intended simulation rules still match.

Keep generator, display and checkpoint versions independent. Changes to
deterministic native occupancy require reviewing `CLASSIC_SOURCE_VERSION`
or `EARTH_SOURCE_VERSION` in `world/src/highlands.rs`, including CPU/GPU
agreement and old-world compatibility. Display changes use appearance or
shader cache identity. A new persisted field requires an explicit format
decision at the owning codec, such as `FLUID_SCHEMA_VERSION`, `FVFLEET2`
or `FVHOST01`. Timed local water writes `FVPOND02` and the untimed format
uses `FVPOND01`. Keep a legacy decoder or reject the old format
before mutation. Add a restore test with the next tick or edit. Never claim
replay equivalence from a matching schema alone.

Save a known-good embedded binary before changing the selection. For an
Earth or water change, a compact verification sequence is

```sh
./eval quick launcher
mkdir -p output/engine
cp target/release/frontier output/engine/baseline
# Make the change here.
./eval quick tools renderer water physics
./eval visual --water-scene waterfall --seed 44 --sampling default
./eval visual --creature browse --in-game --film
./eval perf --sampling default --workload terrain --baseline output/engine/baseline
```

Compare fixed camera and seed, world and display versions, GPU, resolution,
quality, p50/p95/p99 and memory. Use `--workload motion` for walking and banking
and `--workload sonic` for high-speed streaming. Check interactive physics
separately from terrain timings. Run GPU jobs serially. Reserve
`./eval regression` and `./eval release` for major milestones. Keep all
evaluation behind `./eval`.
