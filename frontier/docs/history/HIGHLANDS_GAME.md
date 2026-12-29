> **Historical record.** For 6.8 development follow the [current guides](../../DOCUMENTATION.md). Commands and priorities below belong to this snapshot.

# Playing the volumetric Highlands

Build the game from the `frontier` directory on `experiment/volumetric-fbm`.

```sh
cargo build --release --locked -p frontier-tools --bin frontier
./tools/play_highlands.sh random
```

This selects a fresh unsigned 32-bit seed, surveys the volumetric field for visible land and starts in free flight. The terminal prints the seed and a command to return to that world. For example, `./tools/play_highlands.sh random --seed 230714` loads the same terrain and its dedicated save. Put the seed immediately after the mode.

Click to capture the mouse. Use WASD to fly, Space and Ctrl to climb and descend, Shift to accelerate and F to switch between flight and walking. Descend near the ground before switching to walking. Esc releases the mouse.

### Play a scouted location

Use any of the 42 Highlands locations from [the viewer gallery](FBM_WILD.md) with game controls, physics and a separate save per location. The launcher converts the camera height and sun angles automatically. Use `./tools/play_highlands.sh view` to list the locations.

```sh
./tools/play_highlands.sh view skybridge
./tools/play_highlands.sh view sandstone
./tools/play_highlands.sh view pinnacle
./tools/play_highlands.sh view lupines
```

[Skybridge](../../reference/highlands/skybridge.png) and [sandstone](../../reference/highlands/sandstone.png) are 1280×720 captures from the game.

### Other starts

Use `./tools/play_highlands.sh waterfall` to inspect a supplied stream from close up. Add `--seed NUMBER` to survey another seed. A bounded survey can miss a suitable ledge. Random exploration still opens when no spring is found.

Use `./tools/play_highlands.sh runway scout` or `./tools/play_highlands.sh runway da62` to start on the 520 × 24 m island runway in seed 8. Shift and Ctrl control throttle, Q and E steer, S pitches up and C changes the camera. Add `--flight-walkup` to start beside the aircraft. The runway uses an integer box with native markings and editable cells. Its foundation and surface belong to the collision field and GPU traversal.


To keep the boat, tools and aircraft together, use `./tools/play_highlands.sh shared`. This mode has its own seed 8 checkpoint. V boards or leaves the boat. When out of a vehicle use F8 to visit the aircraft or F10 to visit the boat. F7 enters or leaves the aircraft. F5 saves the shared world and F9 reloads it.

The default `./tools/play_highlands.sh` meadow starts on foot with the red pickaxe. Click to capture the mouse. Hold and release the left button for a swing or hold the middle button for repeated swings. With the mouse captured, X and Z make horizontal and vertical quarry cuts through connected stone. The landscape survey starts use free flight. Try `./tools/play_highlands.sh forest`, `arch`, `high` or `shore`. For a windy sea try the following.

```sh
./tools/play_highlands.sh shore --weather rain --weather-wind 8,16
```

For an open-water launch use `./tools/play_highlands.sh rowboat`, `./tools/play_highlands.sh jetski` or `./tools/play_highlands.sh ship`. These start at the same deep-water site on Highlands seed 8 and disable saves. Add `--weather rain --weather-wind 8,16` to try rougher conditions.

The launcher reserves `output/highlands-play/<start>-<seed>.bin` for these worlds. Set `FRONTIER_HIGHLANDS_SAVE=off` for a fresh visit. Explicit camera poses, seed overrides on the fixed presets, benchmarks and captures skip the automatic save. If you supply weather or wind options, reuse those options on reload. The ordinary game launchers retain their original generator.

## What is shared

* Both the [viewer](FBM_WILD.md) and the game sample the same 3D fBM rock, plant atlas and climate grids. Game sea level is zero. Add 90 metres to viewer Y coordinates when transferring a location. The game uses 6.25 cm cells and a 6 km range. The grids accelerate traversal without substituting coarser terrain.
* Collision, edits and support queries use native occupancy. A column's highest surface is useful for surveys but cannot determine whether a point inside a mountain is rock. Ordered vertical runs preserve openings, floors and ceilings.
* The game resolves ray depth into its scene depth buffer for tools, loose bodies and vehicles. Sparse 8³ pages encode excavation, construction and fluid overrides. A bounding tree lets rays skip untouched areas. Small changes refit affected ancestors and upload dirty ranges. New pages append in batches. A journal miss, a change to the compressed excavation archive or substantial rollback can still trigger a full rebuild. Completely dry excavated leaves in the initial tree use 32 bytes each, down from 544. Building the tree still uses temporary expanded CPU pages.
* Ocean rendering reads the game's analytical wave coefficients and up to four published local wake grids. Wakes override the smooth-wave traversal bound inside their footprints. The initial flood rule fills empty space below sea level. The spawn check and a single background survey while travelling near or below sea level dry small sealed regions only after proving a complete six-connected rock boundary. The survey rejects edited, unknown and large components and discards results invalidated by nearby changes.
* Watercraft sample connected water runs and the bed beneath each probe, so a cave roof above the water does not ground the hull. The jet ski checks the draft and restart band near the surface. The ship still uses discrete hull probes.
* Wind advects the clouds. The atmosphere uses the weather simulation’s interpolated cloud water, excess vapour, rain, daylight and moonlight. The plant shadow atlas refreshes on a worker after roughly two degrees of sun movement. The sky is a procedural rendering of local conditions. It does not ray march the entire regional weather field.
* [Authored projects](PROJECTS.md) can select the Highlands generator. The gate example uses an explicit vertical origin, collision, material queries and checkpointable actions.

## Checking a build

Run `./tools/verify_highlands.sh` to build and run the focused tests, compare authored checkpoint queries, fly and walk fixed routes, visit the runway, restore a waterfall and a shared world, and compare the laser excavation before and after reload. Pass `--built` to use an existing release executable and skip compilation and unit tests. The script takes the same serial lock as `tools/verify_65.sh`. Reports go to a new directory under `output/engine`. Keep game saves outside the report directory.

To cut six trunks in the live forest, use the unsaved seed 19 start below. The benchmark surveys nearby trees, cuts through wood 24 native cells above each root after two seconds, and leaves motion to the ordinary game solver. The terminal records tilt in tenths of a degree for detached bodies larger than 500 cells.

```sh
FRONTIER_HIGHLANDS_GROVE=1 FRONTIER_HIGHLANDS_SAVE=off ./tools/play_highlands.sh forest
```

## Performance

A moving camera traces fresh rays. For identical projection, eye cell and terrain, the renderer can cache the native hit position, face, pigment and depth after a second identical frame. Edits and window changes invalidate that history. Lighting and water still update every frame. The water pass can cache the fixed-point oscillator values within 16 m along each horizontal axis of a near-sea camera. Rays outside the cache evaluate the same expression.

To collect frame intervals for a short flying route, run the following on an otherwise idle machine.

```sh
./tools/play_highlands.sh high --route fly --route-clock frame --route-speed 65 \
  --route-step 0.0166666667 --benchmark-input-lock --uncapped --warmup 18 \
  --frames 115 --report output/highlands-flight.json
```

### Integration checks on Radeon 760M

All timings below are uncapped game frame intervals at 1280×720 including presentation. A 14-second stationary forest trial cut 315 wood cells and produced six detached bodies within 0.41 s. Five tipped, one remained upright and one body later split. Six of the seven resulting bodies slept at the end. Across 2,059 measured intervals the median was 6.40 ms, p95 was 7.74 ms and the worst interval was 33.4 ms. Stationary viewing allows native hit reuse. The separate moving tests trace fresh rays.

The moving trial follows the same 10.01 m camera flight with and without the six cuts. Each pass uses 449 rendered frames, 18 warmup frames and 430 measured intervals. The 2 s cut trigger follows real time, so small timing differences affect the exact frame of first motion.

| Forest flight | Median ms | p95 ms | p99 ms |
| --- | ---: | ---: | ---: |
| Intact before the optimization | 28.24 | 31.97 | 32.99 |
| Six cuts before the optimization | 29.46 | 47.89 | 49.63 |
| Intact after the optimization | 27.95 | 31.38 | 31.92 |
| Six cuts after the optimization | 28.06 | 33.99 | 35.10 |

The longest measured interval in the optimized cut was 39.07 ms. A worker inspects candidate plant instances and checks the atlas against actual excavations. It can shorten the traversal bounds of a standing tree only above its highest remaining cell. A missing entry, a hash collision or a stale result uses normal traversal. This changes neither the voxel field nor the detached bodies. Up to 128 instances can be accelerated at a time.

```sh
FRONTIER_HIGHLANDS_GROVE=1 FRONTIER_HIGHLANDS_SAVE=off ./tools/play_highlands.sh forest \
  --route fly --route-speed 1.4 --route-clock frame --route-step 0.0166666667 \
  --uncapped --warmup 18 --frames 449 --report output/highlands-grove.json
```

Omit `FRONTIER_HIGHLANDS_GROVE=1` and change the report path for the intact control.

In the earlier 6.5 grove with a walking camera, the first 75-second repeat-cut run left two of six large bodies active. A unit test reproduced a two-contact lock on a sloping support. The solver now releases an unloaded contact before recomputing the step if staying pinned would require a tensile force. The first run lacked contact tracing, so the exact cause of that run's failure is unknown. With the fix and contact tracing enabled, the 75-second repeat reached rest for all six large bodies at 25.38 FPS overall, 42.56 ms p95 and 45.85 ms worst. The contact worker reported zero clipped and buffered time. Contact order can vary across runs.

A separate streaming flight advanced 1,837 metres in 335 rendered frames. The fixed camera step was 50 ms at 110 m/s. Across 318 measured intervals the median was 23.40 ms, p95 was 27.09 ms and the longest interval was 28.67 ms. This measures the cost of fast camera travel with fixed sampling. The simulated speed differs from wall-clock speed.

```sh
./tools/play_highlands.sh high --route fly --route-speed 110 --route-clock frame \
  --route-step 0.05 --benchmark-input-lock --uncapped --warmup 16 --frames 335 \
  --report output/highlands-stream.json
```

The first density window now builds alongside plant shadows and graphics pipeline creation. In paired startup captures the second observed frame interval fell from 180.70 to 44.34 ms in the meadow laser scene and from 155.92 to 26.22 ms on the seeded flight. A further initialization interval around 100 ms remained on both routes. These observations include startup and are excluded from the steady-state table.

The 6.5 arch and grotto PNGs retained their earlier SHA-256 values. The authored Highlands gate restored at tick 180 with 75 kg of timber in the query box. One tick later the gate was gone, leaving air and no mass in that box. A copy of a previous weather-wrapped Highlands save for seed 2191689967 reopened with its original spring.

The last replay of the 6.5 ledge cut through 97 support cells in 0.54 ms. The 341,139-cell mass released after 672 ms, dropped 6.06 metres and settled in two bodies. That trial averaged 56.95 FPS, with p95 of 22.83 ms and a worst frame of 129.19 ms. The 60-second boat, aircraft and mining route ran at 1.006 times real time with five pick impacts.

The continuous 6.5 mixed-input route, the legacy quarry release through 409.6 million cells and the walking grove exercise shared mechanics on the earlier generator. The large release case is a CPU test. Rendering a detached mountain at interactive rates remains unverified.

### Final game passes on Radeon 760M

The serial game checks used 1280×720, 6 km, native 6.25 cm cells and 88 measured intervals after 16 warmup frames per route. The laser pass ran for six seconds with 20 warmup frames. Values include presentation. The three columns give milliseconds after warmup.

| Scene | Median | p95 | Worst |
| --- | ---: | ---: | ---: |
| Seed 230714 moving flight | 23.53 | 26.18 | 26.81 |
| Meadow walk and turn | 31.38 | 34.86 | 35.61 |
| Forest turn | 20.62 | 25.22 | 27.86 |
| High flight | 19.69 | 22.57 | 23.39 |
| Shore in rain | 12.50 | 13.71 | 13.77 |
| Parked Scout | 5.89 | 6.86 | 7.14 |
| Waterfall | 7.59 | 8.85 | 9.07 |
| Restored waterfall | 7.21 | 8.86 | 9.30 |
| Shared launch | 6.19 | 9.45 | 10.84 |
| Restored shared launch | 8.55 | 10.46 | 12.79 |
| Meadow laser | 6.71 | 7.79 | 22.47 |
| Restored laser cut | 6.66 | 7.93 | 8.42 |

The laser removed 36,469 cells in 18.74 ms of synchronous cut work. The decoded linear image matched exactly after reload. Seed 230714 now has 75,654 generated edits and a different starting ledge. Its earlier 38,944-edit flight is not a matched comparison. The seed 44 waterfall had 107,914 generated edits. Both starts found all six channel and lake features.

### Earlier Radeon 760M snapshot

Uncapped 1280×720 game frame intervals in milliseconds, including presentation. Each run discarded 18 startup frames. These are short development measurements, with 96 measured intervals for the high flight, coast, jet ski and ship and 176 for the other routes. The watercraft launches used no steering inputs.

| Scene | Median | p95 |
| --- | ---: | ---: |
| High flight at 65 m/s | 19.73 | 23.36 |
| Arch flight at 65 m/s | 25.22 | 28.09 |
| Forest turn and return at 1 m/s | 25.17 | 28.99 |
| Meadow walk and turn at 3 m/s | 30.18 | 35.14 |
| Stationary shore in rain | 12.55 | 13.68 |
| Jet ski in rain, wind 8,16 | 28.27 | 31.27 |
| Rowboat | 12.83 | 15.66 |
| Sailing ship | 17.29 | 20.28 |

The previous eroded generator measured 22.75 ms median on the high flight with the same camera path and a different landscape. Before caching, the Highlands high flight took 19.76 ms, the stationary shore took 29.75 ms and the jet ski took 39.27 ms. These comparisons do not establish a universal speed advantage.

A separate 520-frame run aimed down from the meadow with walking disabled. The automatic quarry trial removed 36,469 native stone cells in 22.5 ms of synchronous cutting work. This excludes subsequent support processing, GPU upload and presentation. Three measured intervals exceeded the frame budget. The saved cut matched the live capture pixel for pixel after reloading. This exercise does not establish the cost of detaching a mountain.

### Random-world checks

On the same adapter, a moving survey of seed 230714 at 52 m/s measured 22.53 ms median and 25.26 ms p95 over 88 intervals. The scene included 38,944 edits for the stream and about 570 airborne water cells. The stationary waterfall view on seed 44 measured 7.08 ms median and 8.30 ms p95 with hit reuse. The flight and stationary timings measure different workloads.

```sh
./tools/play_highlands.sh random --seed 230714 --route fly --route-clock frame \
  --route-speed 52 --route-step 0.0166666667 --benchmark-input-lock \
  --uncapped --warmup 16 --frames 105 --report output/highlands-survey.json
```

## Experimental boundaries

The game uses the Highlands sky and vegetation. Individual plant cells participate in collision and edits. When a trunk is cut the game expands the affected tree from the atlas, runs its wood support and foliage ownership rules, and records removed cells as native edits. The new airstrip and spring sites use their own save identities. New random and waterfall worlds survey one catchment near the start. Where the rock supports it, two tributaries, two small lakes and two spillways feed the main channel. Otherwise the survey falls back to a single spring or an unsupplied landscape. Seed 44 in waterfall mode has the full network. Earlier saves retain the original spring geometry. The stable source replenishes missing water without replacing a solid dam. A connected wet channel supplies a gravity-driven jet whose speed varies with local sill depth. The free-fall cells are shared by collision queries and drawing. This is a steady-flow boundary with a receiving basin, without a global river network or a mass-conserving simulation of the entire catchment. The older heightfield's drainage graph and saved waterfall anchors are specific to that generator. Terrain-only captures in the standalone viewer do not exercise game physics.
