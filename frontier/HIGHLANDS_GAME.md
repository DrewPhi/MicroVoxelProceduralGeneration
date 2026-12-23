# Playing the volumetric Highlands

Build the game from the `frontier` directory on `experiment/volumetric-fbm`.

```sh
cargo build --release --locked -p frontier-tools --bin frontier
./tools/play_highlands.sh random
```

This selects a fresh unsigned 32-bit seed, surveys the volumetric field for visible land and starts in free flight. The terminal prints the seed and a command to return to that world. For example, `./tools/play_highlands.sh random --seed 230714` loads the same terrain and its dedicated save. Put the seed immediately after the mode.

Click to capture the mouse. Use WASD to fly, Space and Ctrl to climb and descend, Shift to accelerate and F to switch between flight and walking. Descend near the ground before switching to walking. Esc releases the mouse.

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
* The game resolves ray depth into its scene depth buffer for tools, loose bodies and vehicles. Sparse 8³ pages encode excavation, construction and fluid overrides. A bounding tree lets rays skip untouched areas. Rebuilding this index after changes costs time proportional to the edit history or more, so large saves need separate profiling.
* Ocean rendering reads the game's analytical wave coefficients and up to four published local wake grids. Wakes override the smooth-wave traversal bound inside their footprints. The initial flood rule fills empty space below sea level. The spawn check can dry small sealed regions after proving a complete six-connected rock boundary. It leaves edited, unknown and large components alone.

## Performance

A moving camera traces fresh rays. For identical projection, eye cell and terrain, the renderer can cache the native hit position, face, pigment and depth after a second identical frame. Edits and window changes invalidate that history. Lighting and water still update every frame. The water pass can cache the fixed-point oscillator values within 16 m along each horizontal axis of a near-sea camera. Rays outside the cache evaluate the same expression.

To collect frame intervals for a short flying route, run the following on an otherwise idle machine.

```sh
./tools/play_highlands.sh high --route fly --route-clock frame --route-speed 65 \
  --route-step 0.0166666667 --benchmark-input-lock --uncapped --warmup 18 \
  --frames 115 --report output/highlands-flight.json
```

### Radeon 760M snapshot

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

The game uses the Highlands sky and vegetation. Individual plant cells participate in collision and edits. When a trunk is cut the game expands the affected tree from the atlas, runs its wood support and foliage ownership rules, and records removed cells as native edits. The new airstrip and spring sites use their own save identities. The spring survey places one local headwater, sill and pool where supported by the 3D rock. A connected wet channel supplies a gravity-driven jet. The free-fall cells are shared by collision queries and drawing. This is a steady-flow boundary with a receiving basin, without a global river network or a mass-conserving simulation of the entire catchment. The older heightfield's drainage graph and saved waterfall anchors are specific to that generator. Terrain-only captures in the standalone viewer do not exercise game physics.
