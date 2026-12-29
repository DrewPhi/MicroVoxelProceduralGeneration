> **Historical record.** For 6.8 development follow the [current guides](../../DOCUMENTATION.md). Commands and priorities below belong to this snapshot.

# MicroVoxel 6.3 review

The playable revision is `721e1f0` on `6.3-changes`. This is a review build. The long collapse, water coupling and visual acceptance criteria are still open. Keep the visual baseline and `main` unchanged until review. The [development plan](PLAN_6_3.md) gives the original acceptance criteria. [The earlier audit](STATUS_6_3.md) retains the footprint study and measurements from the first preview.

## Play the collapse

Build the native binary once from this directory and launch the demonstration.

```bash
cargo build --release --locked --bin frontier
./tools/ledge_63.sh
```

Click to capture the mouse. Keep the crosshair on the thin pillar and press **Z** once. The saw takes out the 97-cell pillar. A 341,139-cell overhang drops about 6 m into a running river. The overhang and its flat footing are a test construction on the generated seed 19 river. The demo starts with the pillar intact. It gives each launch its own save in `output/play63/ledge.*/session.bin`. To resume, set `FRONTIER_WORLD_SAVE` to the existing file before launching the same script.

For free play run `./tools/play_63.sh`. Quit normally to save and launch again to resume `output/play63/river-19.bin`. Use an unused path in `FRONTIER_WORLD_SAVE` for a new world. The free-play launcher starts near a generated waterfall with native 6.25 cm cells, 6 km range, full 720p resolution, one sample and the footprint filter off. Both launchers enable impact joints, separation using residual energy, the red pickaxe and the quarry saw. Only the ledge launcher enables cut lighting. The regular game launcher keeps its previous defaults.

* Aim at a vertical **stone** face within 64 m. **X** cuts horizontally. **Z** cuts vertically. On a floor or ceiling the two keys span the X and Z axes respectively. Each press removes connected stone in a slot two cells thick, up to 97 cells across and 192 cells deep. The blade follows the normal of the selected face. It stops at gaps and ignores disconnected stone. A nearer rigid body or solid non-stone target blocks the cut. The pickaxe can still mine detached rock.
* The slot is excavation. Removed stone counts toward the mining total and leaves the world. Unsupported material around the slot becomes physical debris. Both tools share crack invalidation, wake-up and support publication. A single cut cannot guarantee failure if other supports remain. Set `FRONTIER_QUARRY_SAW=0` to disable the keys.
* With a fresh free-play save, `FRONTIER_WATER_ANCHORS=auto` surveys generated channels once within 6 km of spawn and selects the nearest verified lip. `auto:5` requests up to five. An empty survey reports an error. The original global launcher still uses nearby discovery unless configured. Explicit anchor lists and automatic saves use separate configurations.

## What the game saves

* The file contains the world recipe and seed, native terrain overrides, tree masks, standing cracks, rigid bodies with their own cracks, loose chips with pigment and motion, wet and dry overrides, local fluid mass, pending tile activations and the pinned spillway clocks, film, face state, stores and airborne water. The save waits for outstanding support, fracture and tile work. A checksum, grid, source settings and surveyed bed protect against loading the wrong state.
* The camera, waves on the surface, weather, equipped tool and unfinished swing are session controls. They are outside this save. Keeping a waterfall running before the player arrives requires its anchor. Without anchors the combined file still covers terrain and local water, while undiscovered spillways remain transient. The existing water-only save and the discrete-water driver remain separate modes.
* A settled body's actual occupied cells block a pinned spillway. The hydraulic copy uses the walking collider, including partially overlapping rotated voxels. Mining or waking that body refreshes the bed. The original edit map never gains a second copy of the body. A changed reach can still cause a synchronous resurvey. When the bed changes, displaced film fills available adjacent faces first, then other open capacity. Sealed excess stays in upstream storage. Moving solids do not yet push every swept unit of water with reciprocal momentum.

## Results on the Radeon 760M

The [machine-readable measurements](../../reference/gallery/release-63-760m.json) record the binary, device, camera route, timings and hashes. Rust 1.99.1, Ryzen 5 7640U, Vulkan RADV and Mesa 25.2.8 were used. All 12 locked captures matched the original terrain hits, uncompressed linear RGB and displayed pixels. These are six scenes at two resolutions. They cover selected views on one device. A discrete GPU was unavailable.

The walking comparison alternated executables for three pairs per resolution, with the same route and render settings. Times are milliseconds. Entries are the medians of the three runs' percentiles. The walking route uses default settings and excludes the quarry and persistent falls.

| Walk | Median | p95 | p99 |
|---|---:|---:|---:|
| 720p baseline | 29.91 | 31.69 | 33.44 |
| 720p candidate | 29.76 | 31.11 | 33.20 |
| 1080p baseline | 56.37 | 60.08 | 62.20 |
| 1080p candidate | 56.92 | 59.10 | 60.50 |

The change in the median was below 1% in either direction. No repeatable general speedup is established. Native 1080p remains slower than 30 FPS here. One 1080p baseline run had an 84.59 ms p99. The full trial series is in the JSON.

### Destruction and stalls

The production executable replayed fixed input with readbacks disabled for timing. The intervals include presentation and waits for structural work. The simulation clock advances independently of wall time. The total sums measured frame intervals, excluding startup, file I/O at exit and the gap across a restart. The recordings were made separately.

| 720p fixed replay | Median ms | p95 ms | p99 ms | Worst ms | Interval total |
|---|---:|---:|---:|---:|---:|
| [Earlier impact](../../reference/gallery/impact-63-760m.json) at `c63c708`, 0–5 s | 45.55 | 1,260.23 | 1,790.28 | 1,948.37 | 47.20 s |
| Mountain impact, 0–5 s | 13.12 | 87.75 | 174.16 | 264.82 | 4.41 s |
| Same impact, 5–9 s | 146.11 | 323.39 | 349.38 | 355.29 | 19.63 s |
| River ledge, 0–3 s | 13.37 | 29.50 | 635.34 | 685.73 | 4.33 s |

* At five seconds the 100 m block has split into 294 bodies. The save fell from 62,901,416 to 8,457,201 bytes. Peak host memory in the new run was 588 MiB. Changes include shared stone storage, parallel contact detection, revised crushing costs and separation. The physics changes produce different debris from the same initial conditions, so the timing difference includes simulation changes.
* The first 150 frame hashes and final save match a restart at frame 90. The next 120 recorded frames started from the five-second checkpoint. The timing and recording passes produced identical saves for each segment. At nine seconds there were 3,386 bodies, only 438 resting and 3,144 with fewer than ten cells in their stored grids. Peak host memory reached 1,022 MiB. The straight openings and largely upright sections are visible in the film. Real-time sustained collapse remains the largest performance problem.
* In the ledge replay three frame intervals near landing exceeded 500 ms. Bed projection and resurvey still happen synchronously. The next profiling pass should time the individual causes of those stalls. The full 180-frame recording and timing run ended with identical saves. A separate live test clicked into the window and pressed **Z**. It removed exactly 97 cells, then saved two resting bodies. Reopening that save on the Radeon reproduced the mining counters and continued the active flow.

### What was tested

The release checks ran in batches. All 1,058 active workspace library tests, eight integration tests, 13 selected Vulkan replays, 14 larger opt-in simulation and quarry checks and seven Python tests passed. The default library command skips 94 optional cases. The selected runs exercise a subset of them. The two-hour soak is 432,000 simulated steps without rendering. It performed 9,000 swings, excavated 10,149 cells and retained 9,824 loose pieces and 1,166 cracks. Excavating frames took 2.77 ms at p95 and 4.16 ms at p99 in this run. The test site produced no large detached bodies. Five pinned spillways took 7.43 ms per tick and used the 3,072-parcel pool. Two beds carried supported film only, including when run alone.

## Evidence by phase

| Phase | Evidence and limits |
|---|---|
| 0 · Reference | Six locked scenes at two resolutions on a Radeon 760M. Full temporal ownership tracking and a discrete-GPU pass remain open. |
| 1 · Footprint | The earlier term-by-term study identified the loss of face lighting, pigment and normal contrast. The default stays off. |
| 2 · Exact visibility | Loose fragments outside the four camera planes skip upload. Immutable identical brick payloads can share an address after comparing every word. No mesh conversion, distance switch, change to pixel sampling or change to canyon generation. |
| 3 · Shared state | The combined checkpoint reuses existing rigid, plant, terrain, local water and spillway codecs. The replay compares two independent game processes to a continuous session. |
| 4 · Editing | Sustained excavation and the native arch exercise publication, local edit invalidation, waking, and persistent rubble. No guarantee under endless conflicting writes to the same support. |
| 5 · Structural failure | Load redistribution now includes both bending axes and the product of inertia. Diagonal supports and disjoint simultaneous failures have order-reversal controls. Limits remain eight searches, one failing height per batch, 512 contacts, 65,536 spans and 4,194,304 loaded cells per search. Larger searches fall back to connectivity. No universal shear or strain solver. |
| 6 · Debris | The long soak exercises the mining and physics loop without rendering. A 100 m quarry removes real generated stone. A separate airborne block measures impact on a real slope. The two-hour soak contains small cuts. Large impacts still cause long frames. |
| 7 · Water | Source accounting, drainage and capacity checks run separately from the waterfall. Tile transport now saves fractional mass and unsent excavations. The two fluid solvers still use different representations. |
| 8 · Persistence | Fixed reaches advance without a camera trigger. Connectivity now uses one byte per bed column. Bed edits keep unaffected face velocity and inlet credit. The earlier five-reach test only produced airborne releases on three reaches. |
| 9 · Coupling | The saw cuts a ledge over flowing water. A separate fitted dam of 439 falling stones closes all 529 upstream faces and reopens after excavation. Full-scale diversion by an arbitrary natural cliff remains open. |
| 10 · Review | The optional lighting studies cover standing cuts, loose stone, canopy, roots and spray. The review includes collapse, river, arch and cloud movies. Dust, the complete natural cliff sequence and visual approval remain open. |

## Quarry and river tests

The generated mountain test cuts a 100 × 50 × 20 m chamber around 409,600,000 cells of native stone, then removes the last pillar. Two runs took 1.54 and 1.76 s for detachment. The 512,000 vertical runs do not require expanding the interior to individual point edits. Only untouched deep stone is eligible for compact excavation. The cavity archive (`FVVOID01`) retains the intervening air. Later point edits take precedence. This test measures extraction alone. The film of the same size solid starts above ground after release.

A separate real 25 × 10 × 5 m underground cut uses 5,120,000 cells. After 10 frames of falling it saves and resumes, advances another 40 frames, and compares the state to an uninterrupted run with the camera near the river. The rock travels 0.999 m. A running river elsewhere in the same world persists through this sequence. A separate dam test checks that shutting off all 529 faces prevents new upstream supply, that existing water continues to fall and that reopening restores the source. There is still water on the bed after eight seconds.

The 439-piece rubble case starts with fitted stone columns two cells above the surveyed inlet. They close every opening. The test saves, reloads, checks the walking collider and strikes one resting stone to reopen a face. It verifies a complete blockage, with a deliberately shaped dam. The taller playable ledge falls farther but leaves the inlet count unchanged.

## The river replay

The large test uses a flat plinth and a two-cell prop on the generated river. The release is an 81 × 12 × 81 stone plate, about five metres across. It falls just two cells. The 78,732-cell body splits into two and both pieces sleep after 11 frames. The count of open inlet faces goes from 530 to 529. After a checkpoint and another 90 simulation ticks, a mining strike creates a third piece and restores 530 openings. This exercises an obstruction. The small travel, weak visible splash and nearly intact silhouette are obvious in the slow replay.

The [production restart comparison](../../reference/gallery/release-63-760m.json) uses an earlier exported river plate as a compatibility fixture. The game quits at tick 585 with 2,983 airborne units. On restart it reaches tick 832 with 2,965 airborne. The 5,674,406-byte file, mass ledger, linear RGB and final PNG match the uninterrupted control. Two separate recordings from opposite banks also produced identical saves after 60 frames. Fixed replays finish pending fracture work after consuming water sweeps. Interactive play continues to poll workers asynchronously.

## What the cliff tests measure

The new stone representation applies only to disjoint native runs of a single stone material. A full brick references shared immutable words. Bricks with holes keep independent data. Collision, selection and rendering still use the original cell coordinates. Splitting connects overlapping vertical intervals through intact faces and retains cracks inside each child. A separate test removes a single interior cell before splitting and checks that the hole and its neighbors survive. A new `FVFALL04` section carries compact spans. Older versions remain readable. A separate `FVFALL05` variant stores the permutation if sorting would otherwise change contact tie order. Ordinary ordered bodies still use `FVFALL03`.

The `FRONTIER_SOLID_INTERVALS=1` experiment is off by default. It is restricted to completely filled volumes with a single packed color and material. It changes the ray intersection calculation, so it is excluded from default performance claims. For the two slab poses the CPU check intersects the analytic box in double precision and uses the most frequent observed flat color for each face. It can detect interior shading errors. It cannot establish exact cell identity or correct lighting for arbitrary bodies.

### Dynamic failure on a real mountain

A second run starts a 100 × 50 × 20 metre uniform body above the original mountain on seed 19. Gravity moves the body 9.56 m before the first split on frame 84 at 60 Hz. The ordinary impact patch breaks off a single 0.647 kg chip. With `FRONTIER_IMPACT_JOINTS=1`, the same collision releases two large pieces of roughly 183 and 82 million kg plus the chip. The ground excavation reaches its existing 192-cell limit. The test counts exactly 409,600,000 cells in the children and compares their rigid and fracture checkpoint byte for byte after loading. The stored single-precision masses sum to about 7.35 kg below the original 265 million kg because of rounding.

This is a gameplay experiment on large uniform stone. After spending local fracture work it estimates bending about two horizontal axes, accounts for the footprint of the actual contact face, and checks whether remaining dissipated energy can open a stepped joint. The fracture worker resolves connected components on the original intervals. The plane is prescribed by the contact side and section geometry. This is a limited model of a weathered joint. It does not propagate arbitrary cracks through mixed geology or solve a full stress field. Packed storage starts at 16,384 eligible native cells. The large joint test still requires one million. The test with the missing interior voxel also covers low energy, low force and centered compression controls.

### Stability during a split

An experimental impact initially made long, thin fragments spin much faster than the incoming energy allowed. Rewinding a predicted pose to the contact time kept its old world-space spin. That could redirect spin about the long axis of a splinter into rotation about its short axis. The correction carries the spin in body coordinates to the new contact pose. Support friction projects angular momentum onto the surface normal using the inertia tensor. Both preserve or reduce the energy of the operation in the regression test. A fast sweep also falls back to scanning the resting bodies directly if a search of mostly empty buckets would be more expensive.

The launcher enables `FRONTIER_JOINT_RECOIL=1`. Once the joint has consumed the estimated work of opening its faces, the largest two pieces can recover 6% of the surplus as separation. Both must carry at least 5% of the parent mass. The impulses act in opposite directions on the line between their centres. The implementation accounts for relative speed, and the tests check energy, linear momentum and angular momentum. The percentage is a gameplay choice. Set the variable to `0` to compare with simple velocity inheritance or turn off `FRONTIER_IMPACT_JOINTS` to use only local fracture.

## Review the appearance

The color switches are independent and off by default. Set one environment variable to `1` at launch.

| Switch | What to inspect |
|---|---|
| `FRONTIER_GEOLOGY` | World-locked seams and wet rock on native terrain |
| `FRONTIER_CUT_LIGHT` | Sky and contact light around edited columns, body-local mineral grain on detached stone |
| `FRONTIER_CANOPY_LIGHT` | A short sun ray through the same plant's live voxel grid and darker trunk bases |
| `FRONTIER_CLOUD_INTEGRATION` | Twice the integration samples for static clouds. Look at horizontal banding on the return from the snow ridge |
| `FRONTIER_BACKLIT_SPRAY` | Scattered sunlight and reflected sky on airborne water |

The local [offline gallery](output/release63/MicroVoxel-6.3/index.html) and [ZIP](output/release63/MicroVoxel-6.3.zip) are generated artifacts outside Git. The first two movies use this build. The other five are labeled earlier studies. The lighting review contains the original 720p PNGs. Hold the image or space bar to compare with default shading. The canopy test checks native terrain hit records. The river tests check the entire simulation file in addition to recording the changed pixel count. These checks do not prove that every individual plant or water hit is identical.

## Reproduce the comparisons

Run in this directory with the toolchain and Vulkan environment from [the original setup](PHASE0_6_3.md). Use a fresh directory for each run. The export creates a new file and refuses to overwrite an existing fixture.

```bash
cargo build --release --locked --bin frontier
tools/replay_63.sh
mkdir -p output/review
FRONTIER_EXPORT_RIVER_FIXTURE="$PWD/output/review/river.bin" \
    cargo test --release --locked -p frontier-renderer --lib \
    --config 'profile.release.package.frontier-renderer.codegen-units=16' \
    --config 'profile.release.package.frontier-renderer.opt-level=1' -- \
    falling_rock_blocks_a_real_inlet --nocapture
python3 -B tools/water_replay.py output/review/resume --world --fixture output/review/river.bin
python3 -B tools/river_review.py output/review/appearance output/review/river.bin
python3 -B tools/phase0.py capture output/review/stills --lock reference/gallery/phase0-760m.json --repeats 1
```

For the heavy slab stress test pass the renderer test executable printed by the preceding Cargo command to `python3 -B tools/slab_replay.py output/review/slabs PATH_TO_TEST_BINARY`. The full stone block shares one 4,096-word payload across 100,000 native bricks. It also retains a vertical span per column, spatial indices, physics and brick metadata. It uses a Vulkan device and reports synchronized offscreen draw times. The production route benchmark uses the separate [paired comparison tool](../../tools/compare_63.py).

### Export and record the stress cases

Set `testbin` to the renderer test executable from Cargo. These tests use the existing native game save reader. Each input file is immutable during the recording. The film tool works on its own copy. Run the test exports in an empty directory.

```bash
FRONTIER_EXPORT_RIVER_FIXTURE="$PWD/output/review/plate.bin" \
    "$testbin" --ignored --nocapture five_metre_river_impact
FRONTIER_EXPORT_ARCH_FIXTURE="$PWD/output/review/arch.bin" \
FRONTIER_EXPORT_CLIFF_FIXTURE="$PWD/output/review/stone.bin" \
    "$testbin" --ignored --nocapture --test-threads=1 \
    giant_arch_mass_properties hundred_metre_slab_impacts
"$testbin" --ignored --nocapture split_a_hundred_metre_stone_slab
python3 -B tools/water_replay.py output/review/large --world --fixture output/review/plate.bin
python3 -B tools/film_63.py output/review/inlet river --fixture output/review/plate.bin \
    --eye 1840.99,161.2,3641.5 --target 1845.9,159.8,3639.84
python3 -B tools/film_63.py output/review/water falls --fixture output/review/large/launch.bin --frames 120
python3 -B tools/film_63.py output/review/arch arch --fixture output/review/arch.bin \
    --eye=-5985,687.2,31277 --target=-5997.86,682.3,31288.36 --frames 120
python3 -B tools/film_63.py output/review/turn snow
python3 -B tools/film_63.py output/review/clouds snow --clouds
FRONTIER_IMPACT_JOINTS=1 "$testbin" --ignored --nocapture hundred_metre_slab_impacts
python3 -B tools/film_63.py output/review/break cliff --fixture output/review/stone.bin \
    --eye=1936,1220,-147 --target=1875,1185,-250 --frames 150 --joint --recoil --cut-light
python3 -B tools/cliff_replay.py output/review/impact output/review/stone.bin --recoil
mkdir output/review/ledge
FRONTIER_EXPORT_LEDGE_DIR="$PWD/output/review/ledge" \
    "$testbin" --ignored --nocapture cut_the_river_ledge_from_a_camera
python3 -B tools/film_63.py output/review/ledge-movie river \
    --fixture output/review/ledge/release.bin --eye 1858,166,3626 \
    --target 1844.40625,165.1,3639.84375 --frames 180 --cut-light
```

The camera for the river test is beside the plate. The fall view begins with an already running waterfall. The arch is a natural rock on seed 5000165341421166568 with its supports cut. The replay lifts the detached stone two metres and gives it an initial spin to test landing. The 100 m test uses a rectangular solid above a generated mountain. Its shape is deliberately simple so the exact cell count, mass and face intersections can be checked.

The recorder copies the actual presentation surface after compositing. It requires an 8-bit copyable surface. Its temporary PNGs are encoded into an MP4 without interpolation. Raw frame hashes are in `frames.json`. Add `--keep-frames` to keep the lossless PNGs. For timing run the same arguments into a fresh folder with `--timing` to disable frame readback and encoding. Fixed-clock playback waits for the structural workers, which makes impact stalls measurable.

Recreate the six stills at both resolutions using the [Phase 0 guide](PHASE0_6_3.md) with one repeat. Use the Phase 0 walking binary in the paired benchmark. Capture the 150-frame timing with the same flags as the film plus `--timing --physics-timing`. The [evidence checker](../../tools/review_results_63.py) takes the five directories for stills, paired walking, cliff restart, cliff timing and river restart in that order. For the additional segments use `--continuation TIMING FILM --ledge TIMING FILM`. The continuation uses the output of the uninterrupted 150-frame run as its fixture and records another 120 frames. It checks the instrumented still and walking binaries against their separate locks.

### Earlier measurements on the Ryzen 5 7640U and Radeon 760M

The [first paired timing run](../../reference/gallery/paired-63-760m.json) compared the binary at `2d608b4` to the original Phase 0 binary, before the optional large impact and cloud experiments. Walking p50 went from 28.21 to 28.19 ms at 720p and 56.36 to 54.60 ms at 1080p. At 1080p p99 increased from 60.60 to 61.66 ms. There is no general speedup claim. The [native comparison records](../../reference/gallery/native-review-63-760m.json) include the uncompressed still hashes, scene settings for the movies and arch samples.

The reduced-optimization renderer test harness is separate from the production binary. Its CPU, GPU and whole-game timings have different scopes.

* Three isolated arch runs had median extraction 187.24 ms, preparation 38.46 ms and p95 physics step 0.249 ms. The first preview recorded 391 ms, 31.7 ms and 0.213 ms respectively. Extraction improved but still misses the 100 ms target.
* The [slab comparison](../../reference/gallery/stone-63-760m.json) used 720p offscreen draws after release. The default took 197 ms to prepare the 409.6-million-cell solid and 6,416,384 bytes to upload. Across the entire fixture, peak host process memory was 442 MiB. The default median synchronized draw was 8.61 ms. The optional single interval took 4.03 ms. Both timings omit the normal presentation and postprocessing paths. The paths differed on 1,568 and 1,821 pixels. The face check found 1,568 and 1,819 unexpected interior colors on the original brick path and one and two on the experimental path. Neither is pixel-perfect.
* The two-hour mining test ran 432,000 simulation frames with rendering disabled. It removed 10,149 voxels in 9,000 swings, left six awake pieces out of 9,824, peaked at 76 awake, and round-tripped 1,166 standing cracks in a 1,624,636-byte save. The p95 time for an excavating frame was 1.85 ms, p99 2.18 ms and maximum 4.84 ms. This site had no large detached bodies. Five pinned reaches cost 6.75 ms per 90 Hz tick and hit the shared 3,072-parcel cap.
