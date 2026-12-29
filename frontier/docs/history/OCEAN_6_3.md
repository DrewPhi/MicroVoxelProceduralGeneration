> **Historical record.** For 6.8 development follow the [current guides](../../DOCUMENTATION.md). Commands and priorities below belong to this snapshot.

# Analytical ocean · MicroVoxel 6.3

Run from `frontier` after rebuilding with `cargo build --release --locked --bin frontier`.

```sh
tools/ocean_63.sh bay
tools/ocean_63.sh raft
tools/ocean_63.sh islands --weather regional
tools/ocean_63.sh beach --weather convective --weather-wind 23,9
tools/ocean_63.sh flight
```

These start in flight with a 6 km viewing distance and native 6.25 cm voxels. The preset adds a 15,6 m/s background wind to give the sea immediate energy. The raft is a passive single-plank buoyancy probe. Keep the raft session separate from saves. The ordinary DA62 runway launch also uses the new ocean. Set `FRONTIER_OCEAN=0` for the old local surface behavior.

## Where waves exist

The analytical field applies to generated wet columns with a resting head at sea level. This includes disconnected depressions filled to sea level. Dry terrain, edited columns and explicitly owned flows retain their own representation. The [local interaction solver](WIND_WAVES.md) still handles impacts and elevated lakes. Ocean wind no longer kicks the small interaction patch. A local impact adds its signed displacement to the background sea.

The field uses four directional swells and four shorter crossing waves. Each has a fixed world-space phase gradient, a seed offset and a deep-water gravity-wave frequency. The wave profile is a periodic piecewise parabola. Integer evaluation on both CPU and GPU rounds the sum once per column. The short waves have a quarter of the paired swell's amplitude. Excursions are limited to one third of available depth above the last wet cell. A shallow shelf can therefore look calmer than the sea beyond it.

Wind is sampled at 10 m elevation on a world-aligned 16 × 16 grid spaced 1,024 m apart. The grid covers the entire view, including the native renderer's 7 km maximum radius. Each node stores four energy values. Upwind neighbors contribute at approximate group speed and energy relaxes toward wind forcing over 18 seconds or decays over 120 seconds. The nodes update about four times per second. Amplitudes are interpolated spatially. Phase advances every simulation frame. With weather disabled there is a steady background breeze. The grid carries its overlapping history across camera moves. New nodes start at local wind equilibrium. Leaving the region and returning, or reloading a save, can lose storm history.

## Rendering and physics

The shader expands traversal bounds for possible crests and troughs. An open-sea ray can skip columns only while the wave slope bound and vertical rounding allowance keep them below it. Refracted rays can skip a fully submerged interval when the bed, slope and absence of edits and local disturbances certify it. Mixed shore tiles retain the general traversal. No wave mesh or distance-dependent wave spectrum is used. Reflected lighting uses the directional slopes on top faces. Side faces and intersections keep the stepped geometry.

Walking, submerged camera detection, water contacts and rigid-body buoyancy query the same displaced water cells. The field describes elevations, with no full parcel velocities, global volume ledger, breaking surf, inundation of dry land, tides or hydrodynamic shelter behind islands. Waves cannot transport a persistent wake between interaction patches. Thin objects can be washed over. A boat with controls and a walkable passenger deck remains separate work.

## Verification

Run the regular renderer tests, then use the hardware check to compare the native shader against a CPU voxel walk. The hardware check requires a Vulkan-capable device.

```sh
cargo test --release --locked -p frontier-renderer --lib
cargo test --release --locked -p frontier-renderer --lib -- --ignored --nocapture --test-threads=1 ocean_gpu_matches displaced_voxels_match
tools/benchmark_ocean_63.sh output/ocean-benchmark
```

An optional second argument to the benchmark script specifies a previous executable for the baseline. With no second argument it uses the runtime switch in the same executable. The previous build can reuse an unchanged static surface in fixed views. The moving route also exercises a changing camera. Reports include the presentation interval, GPU pass timings and a frame budget counter. Capture and timing runs must be separate.

The hardware test evaluates a 12 km line through deep water at one-metre intervals, with negative and positive coordinates. It checks all 12,001 sampled native column displacements against the CPU. It also traces through combined analytical waves and an actual local impulse, including 96 shallow-angle primary rays beyond the impact area. The direct height comparisons at 6 km do not test every possible ray from a camera 6 km away.

To record the 25-second comparison use `tools/preview_ocean_63.sh output/ocean-film` with FFmpeg, libx264 and drawtext available. The script keeps the raw frames and run data. It crops the two halves of the opening comparison equally and adds shot labels. The remaining clips are full frame. The preview uses fixed simulation time and cannot establish live frame rate.

## Laptop benchmark · 20 December 2026

Radeon 760M integrated graphics, Vulkan RADV, Mesa 25.2.8. Compared the release executable from `6d87a7a` with the analytical ocean. Both runs used 1280 × 720, seed 7, 6 km, native resolution, one sample and the shading filter off. Recording was disabled. Each run requested 120 frames and discarded 15 warmup frames, leaving 104 presentation intervals. The elevated view is stationary. The low flight uses the regional weather model with a 35 m/s camera route.

| View | Old median (ms) | Ocean median (ms) | Ocean p95 (ms) | Ocean p99 (ms) |
|---|---:|---:|---:|---:|
| Shore | 8.23 | 25.29 | 27.26 | 27.42 |
| Elevated | 10.51 | 22.47 | 22.80 | 22.93 |
| Open water | 8.31 | 21.35 | 22.07 | 22.22 |
| Low flight | 13.62 | 25.48 | 27.04 | 27.47 |

Every measured analytical ocean frame exceeded the 16.67 ms budget. This remains the main performance limitation. The stationary cameras favor the old renderer's reuse of unmoving water. These small tests do not bound the cost of rough seas, cockpit rendering or dense debris.

All 746 active renderer tests passed. Two additional hardware tests passed. The ocean comparison comprised 12,001 direct samples and 162 primary or underwater ray queries. The maximum measured ocean ray error was 0.022 mm.

## Rowing in open water

Build with `cargo build --release --locked --bin frontier` from `frontier/`.
Run `tools/rowboat_63.sh calm`, then try `storm`, `beam` and `gale`.
Click to capture the mouse. Look around to orbit the boat. Hold W or S
to row forward or backward, and A or D for differential strokes. R relaunches
at the initial heading in the current sea. Restart for the original wave phase.

The storm and beam presets share location, weather and wave timing. Only the
starting heading changes by a quarter turn. The boat can yaw freely. For a
matched eight-second run with both oars pulling, use each preset in turn.

```sh
FRONTIER_FIXED_REPLAY=1 tools/rowboat_63.sh storm --benchmark-input-lock \
  --uncapped --warmup 0 --route static --route-clock frame \
  --route-step 0.03333333333333333 --frames 240
cargo test --release --locked -p frontier-renderer --lib rowboat::tests::heading_sweep -- --ignored --nocapture
```

The sweep varies the starting wave phase in 1.7-second increments. It holds
air drag inputs fixed and compares bow-first and broadside starts with a
third broadside run using calm waves. A capsize records the first time the
boat's up vector points below the horizon, even if it later recovers.

The 120 Hz integrator samples the current ocean field across the voxel hull
and enclosed air, with an 85 kg seated load. Blade immersion and velocity
drive thrust. Drag, wave slope forces and flooding are approximations.
Water over the rim reduces trapped buoyancy uniformly. There is no internal
sloshing, drainage, rendered rower, terrain contact or wake feedback.
The experiment starts in deep water on seed 7 and uses no player save.

### Wakes and floating objects

The hull and blades return their drag and thrust reactions to the local
shallow-water solver. A pair of transverse flows at each end of the hull
models how displaced water parts and rejoins during travel. A wading player
and moving rigid bodies use the same wet-face impulse solver. For loose
objects the engine estimates drag from up to 12 moving probes per sweep,
with up to 32 horizontal pushes per presentation frame near the viewer.
Existing impact splashes are handled separately.

One 128 × 128 patch covers 8 × 8 metres at native resolution. Its overlap
retains heights and face velocities as it moves. Deep water damps outgoing
waves near the edges. Closed banks still block flux. The patch balances
whole voxel transfers in each connected basin. Reflections also use the
fractional height from the pressure solver, packed into three spare bits
per column. Ray hits still use the same integer surface as collision.
The rowboat samples the incoming ocean swell for stability and sends
its reaction into the patch. Its own wake does not feed back into its oars.

Loose rigid bodies use material mass, submerged solid volume and a centre
of buoyancy. On first immersion, bodies with a bounding box up to 131,072
cells also build a map of potential air pockets. A flood fill at the
current orientation excludes submerged spaces reachable through openings.
Straight open channels drain freely. Flooding and draining are instantaneous
for these generic bodies. Larger debris retains solid-volume buoyancy.
The dedicated rowboat has its own slower flooding and interior rendering.
The general calculation affects physics only.

For the comparison, use the eight-second replay command above with
`calm` and set `FRONTIER_RECORD_FRAMES` to a separate output directory
per build. For timings omit that variable, use `--warmup 30` and add
`--report output/rowboat63/timing.json`. The report's
`voxel_ripples.physics_total_ms` measures patch advancement only.

### Wake replay measurements

Ryzen 5 7640U, Radeon 760M, Vulkan, 1280 × 720, native 6.25 cm cells,
seed 7, 240 fixed simulation frames at 30 Hz, 30 warmup frames, uncapped
presentation, recording disabled. These are frame intervals in milliseconds
from individual runs. Hardware power and clock variation can affect them.

| Replay | Median | p95 | p99 |
|---|---:|---:|---:|
| Calm, 03f7b19 | 15.60 | 16.41 | 16.66 |
| Calm, wakes | 16.26 | 17.96 | 19.86 |
| Storm, 03f7b19 | 20.56 | 23.29 | 23.58 |
| Storm, wakes | 25.26 | 29.66 | 29.80 |

The first wake renderer took 19.81 ms in calm water and 27.29 ms in the
storm at the median. Deep-water rays now use the local maximum crest and
trough in the clearance calculation. Storm performance remains below 60 FPS.

## Skipping stones and free-surface impact

From `frontier/`, build and run the fixed throws with recording disabled.

```sh
cargo build --release --locked --bin frontier
mkdir -p output/skip63
for mode in flat round steep slow nospin; do
    tools/skip_63.sh "$mode" --report "output/skip63/$mode.json" \
        2> "output/skip63/$mode.log"
    grep 'Skip trial' "output/skip63/$mode.log"
done
```

Each presentation advances 1/90 second. The camera follows the body over
seed 7 at the open ocean site. The 270 frames cover three simulated seconds.
The benchmark waits for pending local water columns at tick boundaries to
make the wake response independent of recorder speed. Interactive play
continues polling asynchronously. Set `FRONTIER_RECORD_FRAMES` to a fresh
directory to capture a throw. Play the resulting PNGs at 30 fps for a
one-third-speed replay.

All modes use ordinary detached stone bodies. At native size the flat
21-cell specimen weighs 13.59 kg and the round 19-cell specimen weighs
12.29 kg. Both launch from 40 cm above mean sea level with a 21° tilt.
The shallow launch velocity is (26, −1.55, 0) m/s and the spin is
210 rad/s around the local up axis. The steep control uses (18, −18, 0)
and the slow control uses (4, −1.55, 0). The no-spin control changes only
the initial angular velocity. A counted skip requires an upward pressure
impulse followed by a rising tick without that impulse, a centre rise
exceeding one voxel, and bounding-box clearance over the water at the
centre exceeding one voxel. The entry list can include a final failed
skip. Reported distance is horizontal travel along the throw through
three seconds or until the centre passes a metre below sea level.

### Model and limits

Fast, unanchored detached bodies near water split a 90 Hz tick into up to
32 steps based on translation and rotation. Each step tests exposed voxel
faces in the top two cells of water, including local waves and edited
water layers. A face moving into water receives normal pressure from
its approach speed. Flow along a downward-facing face adds planing
pressure weighted by projected area and body volume. The resultant
changes linear and angular momentum. An energy bound limits the impulse
on light objects. The opposite impulse drives the existing wake solver.

This is an approximate pressure model with finite sampling, empirical
coefficients and a two-cell surface layer. Fine features or very fast
crossings can still be missed. The solver uses the existing 96-cell
buoyancy sampling budget for larger objects. The pressure model applies
to the detached-body solver. Aircraft, the dedicated rowing integrator
and separate chip simulations retain their own force models.

### Measured throws

Ryzen 5 7640U and Radeon 760M, 1280 × 720, native Vulkan renderer, seed 7,
clear weather, no recording or warmup. Each row is a single release run.
Rigid timings cover the detached-body step while the throw is active.
Frame timings include presentation, water and camera motion across all
270 frames, including time after a stone has sunk.

| Mode | Skips | Travel (m) | Rigid median / p95 (ms) | Frame median / p95 / p99 (ms) |
|---|---:|---:|---:|---:|
| flat | 2 | 49.28 | 0.174 / 0.436 | 15.87 / 18.62 / 28.58 |
| nospin | 2 | 28.74 | 0.142 / 0.286 | 14.84 / 17.98 / 28.19 |
| round | 0 | 9.12 | 0.272 / 0.520 | 14.48 / 18.24 / 28.37 |
| slow | 0 | 2.00 | 0.236 / 0.403 | 14.96 / 20.59 / 28.16 |
| steep | 0 | 1.99 | 0.477 / 0.557 | 14.65 / 20.30 / 29.84 |

The flat throw entered at 0.144, 1.378 and 2.000 seconds. The first two
contacts led to clear skips. The last contact did not clear the threshold.
The run missed the 16.67 ms frame budget 60 times in 269 measured intervals.
These results describe one wave sequence and one object at a time.
