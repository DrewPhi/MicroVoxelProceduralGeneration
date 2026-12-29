> **Historical record.** For 6.8 development follow the [current guides](../../DOCUMENTATION.md). Commands and priorities below belong to this snapshot.

# MicroVoxel 6.3 • Mining playtest

From the frontier directory build with the workspace Rust toolchain. The launcher reuses the release executable, so rebuild after code changes.

```sh
cargo build --release --locked --bin frontier
tools/pick_63.sh
```

Click to capture. Hold the left mouse button to raise the pick and release to strike. Full charge takes 0.55 s. Hold the middle button to keep swinging. Releasing it cancels the next windup. Each swing uses the current aim, and an in-flight blow runs to completion. Move the point across the face to make room for the shoulder and clear the floor as you advance. Aim at the edge of a previous cut to exploit existing cracks.

This starts in flight over real seed 19 mountain stone. For walking and persistent water, use the [existing free-play launcher](REVIEW_6_3.md). Use a fresh save path to keep other worlds separate. See [wind and floating wood](WIND_WAVES.md) for the raft tests.

## What breaks

The occupied tool cells set the mass and inertia. Contact uses the swept surface of the physical tool including its sides and shaft. The wrist rotates while the shoulder translates the grip. A configured response interval spreads the reaction through the handle. Color sets the breaking load of each bond using the weaker of its two endpoints. The grip can still lose a poorly attached head. There is no wear counter or random failure.

A pick blow samples a seven-cell-wide volume around the actual impact. It follows the calculated elastic response through connected neighbors and charges work for intact bonds crossing the boundary of the flake. The same fracture rule applies to detached rocks in their local frame. Bare hands and structural impacts keep the previous solver. Actual released cells form the moving chips. The backing redirects the initial velocity away from the cut, with energy taken from the blow. Chips retain their full voxel geometry. They collide with terrain and can settle and wake. Loose chips do not yet collide with each other or provide a walkable rubble surface. Large detached bodies have separate collision and support handling.

## Repeatable checks

```sh
cargo test --release --locked -p frontier-renderer --lib -- mining::tunnel --include-ignored --nocapture
cargo test --release --locked -p frontier-renderer --lib -- repeated_swings_on_uncut_mountain --ignored --nocapture
cargo test --release --locked -p frontier-renderer --lib -- two_hours_of_mountain_mining --ignored --nocapture
tools/pick_63.sh replay output/mine-timing
tools/pick_63.sh replay output/mine-film --record
```

Use new output directories. The replay holds the continuous input for seven seconds at a fixed camera. It cannot open a player save. The timing run excludes frame recording. The other run writes numbered PNGs. Both print a JSON report including mining counters.

The tunnel benchmark carves a starting chamber and uses ordinary repeated swings into untouched generated stone from its entrance. It uses exact knowledge of obstructions to choose its next aim and walks with the normal collision controller. It measures simulated time including charging, recovery and movement. The final check walks up to the face. This is a reproducible excavation test. Human aiming time, mining enjoyment, rendering cost and loose-chip pile obstruction require separate evaluation. The two-hour surface test moves between sites and uses one reinforced pick for all 9,000 attempts.

## Measurements on 6.3-changes

| Automated test | Before | This pass |
|---|---:|---:|
| Seed 19 outcrop, 96 swings | 244 voxels | 3,571 voxels |
| Mixed bank, 144 swings | 601 voxels | 5,178 voxels |
| Seeded ground, 144 swings | 941 voxels | 9,765 voxels |

The outcrop test moves the aim between swings. It produced 189 loose pieces with 112 awake at the peak. The bank and ground tests each opened a 9 × 9 cell shaft, respectively 10 and 12 cells deep across the entire opening. All three ended with 89 of 89 tool cells. The seven-second camera replay stays on one target and produced 277 detached voxels in 15 pieces. A swing can make several contacts.

The long surface test issued 9,000 fully charged blows at different positions over 432,000 simulation frames. It injects the charge time through press and release timestamps. Use the separate walking test to estimate real excavation pace. The pick retained all 89 cells, 207,526 voxels came loose, 12,974 loose pieces accumulated, 185 were awake at the peak and 14 structural bodies remained. The 9,981,379-byte world checkpoint survived a byte-identical reload and re-encode. The equipped pick is outside that checkpoint. Keeping all tool cells does not rule out a cracked bond.

For this run the headless mining step took 0.30 ms at the median, 1.55 ms at p95, 3.72 ms at p99 and 53.27 ms at worst. This measures the foreground call with the renderer test crate built at optimization level 1. Compilation and other tests overlapped parts of this run. Rendering and asynchronous support work have separate costs.

The walking test reached **1.0875 m** after 248.88 simulated seconds of excavation (272 swings, 5 without removal) and **16.025 m** after 3,600.7 seconds (3,990 swings, 155 without removal). The hour run released 163,957 cells in 9,108 pieces. Each test then allows three seconds for the final walk to the face. The earlier 20.15 m trial used a different shoulder path with greater camera obstruction. The final pick remains prominent very close to a wall.
