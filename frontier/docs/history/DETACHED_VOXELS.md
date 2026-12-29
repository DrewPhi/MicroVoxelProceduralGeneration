> **Historical record.** For 6.8 development follow the [current guides](../../DOCUMENTATION.md). Commands and priorities below belong to this snapshot.

# Detached native voxels

Removing a group's last structural support releases its occupied native cells as a rigid body. A single group can contain several materials. Removing a mature trunk can release its branches and crown together. Terrain excavation, player cuts and aircraft craters use the world support solver. Support search and body preparation run off the game thread. The game publishes the standing-world removal and the prepared body together. If another edit changes structural support during preparation, the worker checks the recorded cuts against the new world.

The 6.3 mining worker also tests finite horizontal sections above a cut.
A sufficiently eccentric load can break a narrow joint before its last
cell is removed. A failed support remains a physical chip. Large or uncertain
sections fall back to connectivity. The [6.3 review](STATUS_6_3.md) describes
search bounds, the control switch and benchmark results. Homogeneous
terrain runs provide their mass and brick extrema directly. A disjoint
removal can be replayed during publication if the change journal still
covers it. Conflicting edits trigger a new search.

## Motion and contact

A cell is 0.0625 m on each side. The center of mass and the full three-dimensional inertia tensor include each occupied cube's material density, its own rotational inertia, and its displacement from the mass center. World positions use double precision. Geometry and contact samples use body-local coordinates. The solver advances orientation as a quaternion at 90 Hz and integrates body-frame angular momentum through the implicit midpoint rule. Its matching quaternion update preserves free rotational energy and world angular momentum. An off-center collision can impart torque around independent axes. Newly split pieces inherit the parent's rigid point velocity and angular velocity.

For terrain contact, each occupied spatial bin contributes actual extremal voxel corners in eight diagonal directions. Blocking wood and stone carry a crown's load. A foliage-only group has its own boundary samples. Each sample sweeps through canonical native material along its trajectory. Rotation whose straight chord would deviate by more than 1/16 of a cell receives additional sweep segments. Contact forces on large irregular groups are an approximation based on these boundary samples. Collision sweeps interpolate the shortest rotation between successive 90 Hz poses. A part turning more than half a revolution in one tick can miss intermediate contacts. The visible geometry, materials, pigments, mining targets and settled walking colliders retain their native resolution.

A single contact can pivot the body about a vertex. Two contacts can form a tipping edge. The solver tests the horizontal projection of the mass center against the contact polygon and stores the supporting native points. A supporting face applies friction to translation and twist. A vertical wall lets a falling body slide down. A submerged stone can descend to solid bed contact. Occupied boundary points on an awake body also disturb an exposed water surface within 12 m of the player. A curved sweep can detect a rotating treetop or wingtip entering a one-cell sheet while the mass center stays dry. The impulse depends on the descending point speed and represented mass. The wave solver uses one 8 m patch and deposits the nearby contacts on its chosen water layer. The rigid solver estimates displaced volume from canonical water at up to 96 occupied cell centers. Buoyancy acts through the submerged center and exponential drag damps linear and angular motion. A change in water occupancy can wake a floating material resting on a bed. These body forces do not displace the simulated river volume. The same sample order is reconstructed from native grids on load.

Airborne groups use swept bounds to select candidate pairs. Relative voxel sweeps determine collision order and impulses. Small groups use all occupied corners for these pairs. Settled groups supply fixed collision surfaces. Mining a resting piece or removing its footing wakes it. A resting piece provides a fixed support during the contact impulse. Hard terrain, resting-body, and moving-body contacts also send force and torque into the existing native face-bond solver. The contact's closing speed, effective mass, and dissipated energy bound how much work can enter both surfaces. When enough bonds fail, the pieces keep their voxel words, local frame, and inherited motion. The same excavation rule as aircraft impacts can remove terrain at the actual point of contact. A new unsupported group can fall and cause further damage.

The renderer keeps each body's material and pigment words in compact native bricks. Motion updates the pose. Falling and settled bodies cast directional shadows from those same bricks. Foot collision tests the settled native cells in their rotated frame. Live-water saves flush pending support and fracture work. `FVFALL03` stores the quaternion, angular velocity, support points, native material and pigment words, and partially broken faces. Readers also accept the earlier fixed-axis body formats `FVFALL01` and `FVFALL02`. Ordinary play keeps its bodies for the session.

The solver checks the native voxels around each impact. It uses a local
stress solve and preserves cracks between contacts. It does not solve
weight-induced failure in an otherwise stationary intact hillside. The
rigid-body broad phase uses the rotated native extents plus an arc margin.
Moving-pair rays outside a target's own voxel bounds skip the native DDA.
These bounds leave the occupied shapes and exact collision probes in place.

In the controlled impact fixtures, a gentle wooden landing stayed in one
piece. The hard wood fixture split into three. The same stone body removed
113 cells from soil and zero cells from stone. Another impact fractured a
settled wooden body. A real detached procedural alder dropped 9 m under
gravity split into five pieces and retained every original wood cell. Its
first 189 simulation steps measured 1.39 ms CPU p95 on the Ryzen 5 7640U.
The separate normal hand-cut replay settled in 15.22 simulated seconds
with 0.60 ms CPU p95. These measurements exclude rendering.

## CPU measurements

The following paired measurements used an AMD Ryzen 5 7640U, the same optimized CPU test harness, one pinned CPU, and four runs of each implementation in alternating order. Each entry is the median of the four run statistics. The comparison held the earlier 3D rotation integrator fixed to isolate packing and contact lookup. The optimized column reserves compact brick storage before writing each occupied word, caches the canonical material colors and shares one bounded canonical contact cache across active groups. Both retain the same occupied cells and packed dimensions.

| Workload | Earlier | Optimized |
| --- | ---: | ---: |
| 912,464-cell arch, body preparation | 60.905 ms | 35.367 ms |
| Arch, physics step p50 | 0.112 ms | 0.091 ms |
| Arch, physics step p95 | 0.242 ms | 0.199 ms |
| Arch, slowest physics step | 1.099 ms | 0.688 ms |
| 17 aircraft-shaped groups, body preparation | 3.925 ms | 3.150 ms |
| All 17 groups, physics step p95 | 0.949 ms | 0.758 ms |
| All 17 groups, slowest physics step | 2.865 ms | 2.540 ms |

The arch comes from Eroded seed `5000165341421166568` near `(-5997.84, 680.99, 31288.28)` m. The test removes the actual supporting native cells, then raises the released arch two metres and gives it angular velocity about three axes to exercise rotation and recontact. Its 462 occupied bricks take 4,737,572 bytes, with 584 contact probes. It settled on three verified world contacts after 449 ticks. World support extraction on the final cut took a median 770 ms on the worker in that comparison. Direct brick filling removed the former staging vector of at least 13.9 MiB for this body. The active scene shares 4,096 canonical cell-cache entries across bodies.

A free-rotation regression also spins rods 24, 100 and 360 cells long about a nonprincipal axis at 13 rad/s. Over 900 ticks, the fractional change in rotational kinetic energy stayed below 0.000005 for all three rods.

The second workload takes 41,362 occupied native cells from 17 actual Skyhawk model parts. It distributes the parts above a floor at world coordinates `(+1000000000, 68, -1000000000)` m and gives them independent orientations and angular velocities. These fixtures use stone density to exercise the general solver. All parts remained finite, settled on verified support within 897 ticks and held exactly the same poses for the next 90 ticks.

A subsequent measurement used the final implicit rotation integrator, with CPU frequency sampled every 50 ms. In a trial with the pinned core above 3.6 GHz for at least 92% of samples (median 4.64 GHz), arch preparation took 36.98 ms and its p50/p95/max physics costs were 0.100/0.206/0.709 ms. All 17 airframe-shaped bodies took 3.19 ms to prepare together and 0.011/0.887/3.120 ms per step. The arch rested on the same three native cells as the earlier integrator, with its mass center displaced by less than 0.00002 m. Simultaneous integrated-GPU work can reduce this laptop's CPU clock to approximately 1.4 GHz. In a slower trial, final arch and group p95 rose to 0.616 and 2.682 ms.

A separate production release replay flew the actual DA62, Skyhawk and Scout into a runway with their aircraft aerodynamics, material fracture, excavation and wake effects active. The resulting debris counts were 115, 101 and 73. The debris-update p95 values were 0.940, 0.656 and 0.582 ms respectively in that run. The three deterministic crash fingerprints matched the previous replay.

The normal hand-strike replay released 130,197 alder cells in 267 bricks (1,224,464 bytes) and used 536 boundary probes. The packing and cache trial measured 16.95 ms for support search, 7.97 ms for packed body preparation and 0.178 ms p95 for the physics step. A separate final-integrator run during GPU work measured 47.13 ms, 26.60 ms and 0.631 ms respectively. In the occupied walking workload on that slower run, 1,024 settled groups plus 64 moving groups took 0.865 ms p95 per physics step, and the same scene with all groups settled took 0.0077 ms p95.

A dry-water observation replay used 128 moving native groups with 26 boundary probes each. A broad phase checks the actual native lattice water heads and caches nearby one-metre edit boxes. In dry air the p50/p95 took 0.011/0.016 ms, compared with 0.307/0.374 ms for direct point observation. Beside an edited dry surface the same groups took 0.017/0.077 ms. Observing 1,024 groups that had settled on actual supports took 0.000017 ms per frame. Separate regressions passed a complete one-cell sheet in a single step and dropped a native log tip and a separated Skyhawk wingtip through water with both centers dry.

## Reproduction

Run on the CPU without setting capture variables. The two large geometry tests are ignored by default.

```sh
cargo test --release -p frontier-renderer --lib falling_body::scale_replay -- --ignored --nocapture --test-threads=1
cargo test --release -p frontier-renderer --lib native_tree_last_hand_strike_falls_and_rests -- --ignored --nocapture
cargo test --release -p frontier-renderer --lib settled_and_moving_voxel_groups_with_a_walker -- --ignored --nocapture
cargo test --release -p frontier-renderer --lib wreckage_replay_benchmark -- --ignored --nocapture
cargo test --release -p frontier-renderer --lib falling_body::impact::tests -- --nocapture
cargo test --release -p frontier-renderer --lib detached_alder_dropped_from_a_ledge_fractures_on_real_terrain -- --ignored --nocapture
cargo test --release -p frontier-renderer --lib water -- --include-ignored --nocapture --test-threads=1
```

To capture the natural alder through the real renderer, set `FRONTIER_FALL_CAPTURE_DIR` to an output directory before running its replay. Set `FRONTIER_FALL_CAPTURE_FRAMES=1` to also write a 12 fps sequence. The capture checks the near-cut silhouette and pigment against the standing tree and compares the moving and resting shadow depth against the standing-only canopy.
