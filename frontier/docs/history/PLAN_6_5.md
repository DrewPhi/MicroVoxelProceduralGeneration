> **Historical record.** For 6.8 development follow the [current guides](../../DOCUMENTATION.md). Commands and priorities below belong to this snapshot.

# MicroVoxel 6.5 architecture checklist

Branch `6.5-changes` starts at e916bc8. Keep exact 6.25 cm cells, six kilometres, scale 1, no mesh conversion, no LOD and no filtering. Changes must preserve deterministic saves and visible hits. A checked item needs an exercised implementation.

- [x] 1. Isolate legacy experiments and consolidate the production configuration.
- [x] 2. Invalidate collision, support, terrain and water work by affected region.
- [x] 3. Budget work by physical footprint, separately from storage.
- [x] 4. Give procedural and stored geometry a common volume query interface.
- [x] 5. Compress mixed-material bodies without losing individual cell identity.
- [x] 6. Aggregate mass, first moments and inertia across regions.
- [x] 7. Retain structural connectivity between cuts and invalidate affected areas.
- [x] 8. Share detached geometry through ownership changes, fracture and saving.
- [x] 9. Integrate general bounded 3D functions into terrain queries and projects.
- [x] 10. Use conservative bounds to skip proven empty or uniform regions.
- [x] 11. Retain contact dependencies and invalidate only affected sleepers.
- [x] 12. Intersect settled geometry and water locally with exact displacement.
- [x] 13. Reuse verified visibility work during motion and recheck exposed rays.
- [x] 14. Move simulation ownership into a renderer-independent runtime.
- [x] 15. Verify performance, compatibility and native images on the consolidated build.

## Qualification

Run serially. Record exact scope, frame percentiles, worst stalls, simulation debt and remaining limits. Distinguish offline extraction, motion and end-to-end gameplay.

- [x] Release 1, 10, 100 and 409.6 million cells through impact and settlement.
- [x] Walking six-tree, river obstruction and mixed continuous play.
- [x] Thousands of sleepers with a local disturbance.
- [x] Exact cave, overhang, edit, water and moving-view comparisons.
- [x] Checkpoint continuity and headless execution.

## How the pieces fit

Start with [play commands](PLAY_65.md), the [grotto project](../../examples/grotto.json) or [its native capture](../../reference/physics65/grotto.png). Run `tools/verify_65.sh` from `frontier/` for serial qualification. It requires a Vulkan adapter and a graphical session. It writes a separate output directory per run. The large quarry is an opt-in test outside this script.

| Item | Implementation and boundary |
| --- | --- |
| 1 | `play_65.sh` pins the native pipeline and strips inherited experiment switches. The settings window hides incompatible controls in this mode. Old launchers and saves remain accessible. |
| 2 | `World::edit_cursor` checks source identity across vegetation, rock formations, topology and edit history. Unrelated or expired histories cause full invalidation. Collision and support caches discard changed columns. Water repairs changed intervals. |
| 3 | Displacement scheduling uses the clipped physical footprint. Packed fractures stay on workers even when the body has a tiny word buffer. This scheduling applies to these paths, with synchronous reconciliation of changed dams. |
| 4 | `world::volume::Volume` supports native samples, vertical intervals, uniform proofs and disjoint box visits. Project fields and stored world queries share this contract. Existing GPU traversal and rigid colliders keep specialized data paths. |
| 5 | Exact material runs and native brick payloads preserve pigment, holes and material. Hash matches require equality. A sparse body can still have many distinct bricks. |
| 6 | Density-weighted runs provide rigid mass and inertia. The runtime mass query merges cuboids in a binary tree, including first moments and parallel-axis shifts. Tests split and recombine stone and wood regions. |
| 7 | Support workers retain column spans and edit-tile indices across cuts. They recheck grounding so that removing a distant footing can release a whole component. Cache admission caps include 8,192 columns and 256 edit tiles. The first large connectivity search still scales with reachable columns. |
| 8 | Detached runs feed compressed bodies directly. Equal sibling payloads share copy-on-write storage and GPU uploads. Restore reconstructs sharing from saved geometry. Mixed saves use FVFALL07. This still involves packing, and arbitrary child fragments can require distinct data. |
| 9–10 | Ordered terrain layers add or excavate bounded shapes, including overhangs. Conservative interval tests skip known regions, with exact sampling at uncertain leaves. The shared authoring limit is 262,144 cells. This does not replace the six-kilometre landscape generator. |
| 11 | A changed support propagates through occupied two-metre buckets with a contact halo. The broad phase may revisit neighbours. Body-list replacement still rebuilds the index. |
| 12 | Upright pieces project intervals directly. Rotated pieces use exact collider queries inside clipped brick coverage. Tests compare against dense displacement, close an inlet, conserve water and reload the dam. |
| 13 | The toroidal cache retains overlapping dry columns and their 32/128-cell roof maxima. A wet-tile bitset replaces one encompassing rectangle. Current-pose rays still determine every new view. |
| 14 | `runtime::simulation` owns project ticks, pause, publication, retry and headless sequencing. Its host interfaces keep graphics optional. The game adapter still provides rigid dynamics, mining and save callbacks. |
| 15 | Release measurements below separate CPU work from displayed frame intervals. |

## Reproduction details

The renderer test binary uses a release profile with the renderer crate at opt-level 1 and 16 codegen units to limit build memory. The game executable uses the unmodified release profile. The test timing includes synchronous worker waits when indicated. The rendered runs use 1280 × 720, scale 1, on a Radeon 760M with Mesa 25.2.8. They omit six startup frames. These timings describe one laptop.

The 6.4 and 6.5 arch PNGs had identical SHA-256 `23d7ae51e775f01ecbb63537e03dbab62af80107e86d3e85ee3ff958888aa9fb`. At the grotto, the upward ray from one metre hit stone at 1.84375 m. The sample region weighed 269.140625 kg. The headless checkpoint returned identical query output on restore.

### Generated quarry

Each fixture cuts a last pillar in generated stone above a one-metre clearance. The test waits for workers, checks that a real impact occurs, verifies cell count and mass conservation, and requires every resulting body to sleep. All four hit at tick 28 and finished in 38–40 ticks with two sleeping pieces. Times below are milliseconds from the final CPU run.

| Native cells | Cut | Support search and release | Pack | Contact p95 | Contact max | Total impact solve | Fracture wait |
| ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 1 M | 0.39 | 33.57 | 0.36 | 0.195 | 0.236 | 1.19 | 1.97 |
| 10 M | 1.62 | 173.42 | 1.25 | 0.178 | 0.358 | 1.27 | 7.54 |
| 100 M | 6.83 | 655.22 | 7.23 | 0.467 | 0.558 | 1.15 | 29.01 |
| 409.6 M | 14.77 | 1,967.95 | 22.12 | 0.420 | 0.651 | 1.12 | 75.32 |

The largest box uses 512,000 runs and 100,000 brick entries. Its repeated solid payload occupies 4,096 words. That number excludes the grid, spans, terrain overrides and support search. The earlier run took 1.79 s to release the same box. The largest remaining cost is discovering and transferring the disconnected region. These are controlled CPU fixtures. They do not establish end-to-end mountain gameplay FPS or the cost of arbitrary material boundaries and shattering.

### Play measurements

| Scene | FPS | Median ms | p95 ms | p99 ms | Worst ms |
| --- | ---: | ---: | ---: | ---: | ---: |
| Walking past three simultaneous cuts, 6.4 A | 26.13 | 38.14 | 41.39 | 42.59 | 44.13 |
| Same walk, 6.5 A | 25.95 | 38.42 | 41.80 | 42.87 | 45.62 |
| Same walk, 6.5 B | 26.19 | 38.10 | 40.96 | 42.34 | 43.69 |
| Same walk, 6.4 B | 26.07 | 38.27 | 41.76 | 43.35 | 46.49 |
| Six trees with three recuts, 45 seconds | 25.52 | 39.35 | 42.26 | 43.82 | 47.20 |
| Six trees with contact tracing, 75 seconds | 25.39 | 39.37 | 42.66 | 44.28 | 45.96 |
| Populated river save | 38.31 | 24.15 | 41.87 | 61.60 | 68.79 |
| Laser ledge | 56.42 | 16.92 | 26.83 | 51.24 | 113.37 |
| Populated river, consolidated build | 40.38 | 23.15 | 36.48 | 58.21 | 59.73 |
| Laser ledge, consolidated build | 56.57 | 16.92 | 24.99 | 49.43 | 123.31 |

An initial pair of walks measured 27.36 and 25.69 FPS. Repeating in the order above gave 26.10 and 26.07 FPS on average. There is no demonstrated overall frame-rate gain. The walking grove remains below 30 FPS. In the 45-second trial five of six large pieces slept. A separate traced run first reported all six asleep at simulation time 45.006 s, with 24 of 25 total bodies asleep at the end. The contact worker reported zero clipped or buffered time. Release timing depends on worker scheduling and contacts. The serial runner allows 75 seconds for the settlement check.

The laser cut 97 supporting cells, released 341,139 cells after 652 ms and dropped them 6.06 m into two sleeping pieces. The mixed route consumed 59.54 wall seconds for 60 simulation seconds at 30 Hz fixed input, flew 1.88 km, walked 8.10 m, struck five times and collected and threw the same 15.38 kg. This measures fixed-input throughput. It does not establish the absence of wall-clock debt in arbitrary play.

### Checks

* 60 enabled runtime tests passed, with two ignored. Six targeted world checks and 31 distinct renderer checks passed, including the opt-in quarry and water fixtures.
* A local cut woke one of 2,049 sleepers. A separate stack test removed the floor and then the supporting body. The packed dam agreed with walking collision and dense displacement. All 439 pieces settled in the obstruction test, closing 529 of 529 inlet faces.
* The 1,024 and 2,048 column cache variants produced byte-identical warm and forced-cold linear depth captures after moving across tile boundaries in both directions. The wet view had 262 water hits among 322 CPU reference hits. The maximum observed depth difference for that view was 0.00001 m.
* Legacy rigid checkpoints, mixed-material fragments, paused and live project releases, stale worker rejection and the interrupted checkpoint recovery fixture passed. The latter deliberately interrupts a worker and tests the retry.
* After consolidating the support source guard into the world edit cursor, the normal release build passed both play profiles. The arch and grotto captures matched their prior PNGs exactly, headless query output matched after reload and the laser fixture settled both pieces again after a 604 ms release delay.
