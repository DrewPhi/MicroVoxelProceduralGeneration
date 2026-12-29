> **Historical record.** For 6.8 development follow the [current guides](../../DOCUMENTATION.md). Commands and priorities below belong to this snapshot.

# 6.4 qualification report

**Decision — keep the trial opt-in.** The playable branch is `6.4-changes`. The [launch guide, ownership and rollback notes](PHYSICS_6_4.md) cover controls, persistence and system boundaries. The [original plan](PLAN_6_4.md) is the acceptance contract. A checked box below applies to the named experiment only. Full retirement of the old paths requires the remaining gates and player review.

## December 22 player review

[Watch the current build](../../reference/physics64/review-rc.mp4) · [Run data and native buffer digests](../../reference/physics64/qualification-rc.json) · [Launch and controls](PHYSICS_6_4.md)

Run `tools/world_64.sh` in `frontier/` for the shared river. The fixed-input recording shows mining at 0:00, the longer flat throw at 0:04, cargo and a breached punt at 0:07, the river at 0:18 and a broadside capsize at 0:23. The video plays at simulation speed. It cannot establish responsiveness. The green material edge on the riverbed remains visible.

### Changes since e2a98de

* Simultaneous parked wing impacts now enter the shared constraint solve. A moving body passing through another actor's final position at a different time no longer generates a stationary collision.
* Cargo changes in a neighbouring compartment preserve compressed air in a sealed tank. Loading also tolerates the small negative timer residue from old saved pick swings. New swings clamp the exhausted timer at zero.
* Waterfall saves preserve pending landing impulses, focus and clock across reload. The reader still accepts version 1. Persistent workers can publish independent reaches and share transport when free-slot allocation is independent. The single-source case keeps its existing worker. Native grid queries skip decimal boundary correction for the exact power-of-two cell size.
* A rendered input route verifies oar work, hull damage, water entry, DA62 boarding and walking to an actual mining impact on every lap. The player steps back and re-aims if a swing misses for two seconds. This affects the test driver only.

### Release checks

| Rendered run | Result |
|---|---|
| Shared world, seed 19, Radeon 760M, 720p, 6 km | 90 laps, 54,000 input ticks, 921 impacts, 24,089 voxels excavated, three repositionings. Zero rejected inputs. |
| Throughput | 1,800 simulated seconds at 0.864× wall speed. Last 10,000 frame intervals measured 36.14 ms p50 and 81.85 ms p95. Peak process RSS was 784 MiB. Second-half RSS trend was approximately flat. |
| Dispatch through present return | 2,076 scripted batches. 42.22 ms median and 81.86 ms p95. Device latency and scanout excluded. |
| Waterfall, 3 pairs against be9f752 | 90 s per run, first 10 s excluded, AB BA AB. Run medians for p50, p95 and p99 changed from 22.55 / 58.19 / 70.14 to 22.94 / 44.56 / 55.51 ms. Frames above 50 ms fell from 863 to 236. |
| 6.3 gameplay comparison | One pair on each of 14 routes at 720p and 1080p. Largest p50 increase was 7.54% on storm at 720p. Boat and stone trajectories differ. These short runs flag areas to investigate. |

The waterfall median of paired changes was +0.22% with a +2.27% upper bound. Paired p95 improved 23.42% and p99 improved 20.73%. The third control had an unusually slow 35.45 ms median. All three trial runs kept up with wall time without delayed physics frames. The strict equal-or-faster gate remains open.

The renderer suite passed 899 tests per switch setting. The workspace and integration checks, eleven Python checks, paired flow, source capacity, mixed wing smoke, six hardware water checks and 96-tick deck replay passed. All 12 gallery views matched at the two resolutions. Restarted and uninterrupted waterfall runs matched at tick 742 in checkpoint bytes, mass accounting, PNG and linear RGB.

A copy of the 16,739,528-byte endurance save reopened for 240 real-time frames. Cumulative mining counters and the sleeping body survived. The waterfall advanced from tick 161,999 to 162,818.

The full release CPU source ramp used 360 steps per count with publication every step. At 1, 2, 5 and 16 pinned sources, p95 measured 1.75, 6.54, 12.51 and 14.75 ms. Serial controls took 1.74, 6.59, 13.68 and 51.44 ms. Both histories matched through a 6 km camera excursion and restoration. Five and sixteen still exceed the 11.11 ms interval at 90 Hz. The isolated transport comparison at 71,699 active columns took 2.54 ms median versus 3.13 ms reference. These CPU timings exclude drawing.

The rendered endurance run uses sandbox travel and vessel resets. It complements the headless dam and wing scenarios. The uninterrupted six-part demonstration in the plan, wider performance qualification, player review and retirement of legacy paths remain open. Keep the trial opt-in.

## Waterfall performance and replay

[Run data and frame digests](../../reference/physics64/waterfall-64.json) · [Controls and sustained test](PHYSICS_6_4.md)

### Interactive river

Seed 19, Radeon 760M, 1280×720, native 6.25 cm grid, 6 km, one source, no input, no discarded frames at startup. The six processes used the constrained resource profile, a fresh save and 180 uncapped frames each in A B C C B A order. Times in milliseconds are means of each build's two per-run statistics. Full GPU includes the visibility pass. These launches preceded the replay scheduling fix below.

| Build | Frame p50 | Frame p95 | Frame p99 | Full GPU p50 | CPU preparation p50 |
|---|---:|---:|---:|---:|---:|
| A · be9f752 | 33.61 | 46.29 | 61.73 | 32.29 | 18.54 |
| B · 6b547cb | 37.42 | 54.78 | 68.52 | 35.54 | 22.68 |
| C · optimized | 32.79 | 35.73 | 60.47 | 31.98 | 14.27 |

C recovered the short-run deficit on this scene. Only two runs per build are available here, and frame count fixes neither simulated duration nor camera pose. The 16.67 ms p95 target remains out of reach. A separate 60-second development-profile run completed 2,208 measured intervals, 5,398 waterfall steps and reached 77,951 active columns. It ended with 5.86 ms of fractional time and zero delayed frames. Frame p50/p95/p99 were 26.12/47.45/57.13 ms. Peak process RSS was 610 MiB. The longer moving view and different resource profile preclude direct comparisons with the table.

### Longer river comparison

Three fresh 90-second pairs against A alternated launch order AB, BA, AB. These used the development profile with unchanged native grid, scale and distance. Frame statistics below exclude the first 10 seconds. GPU statistics include startup frames. The table gives the median of the three per-run percentiles. Throughput and hitch counts combine all measured intervals.

| Build | Frame p50 | Frame p95 | Frame p99 | GPU p50 | Frames/s | Frames over 50 ms |
|---|---:|---:|---:|---:|---:|---:|
| A · be9f752 | 22.56 | 58.38 | 69.84 | 22.36 | 36.93 | 970 of 8,859 |
| Final trial | 22.87 | 44.18 | 56.41 | 22.01 | 39.54 | 227 of 9,487 |

The first longer trial at `9422850` had a 1.44% slower median and 22.72% lower p95. The final build keeps landing and publication work on the same worker, removes a redundant scan for drying columns and uses exact integer coordinates when preparing the GPU buffer. Its median paired change was +1.39% for p50, −24.32% for p95 and −20.15% for p99. The 95% upper bound for p50 was +3.67%. **The strict median gate remains open.** This sample is useful for triage. It cannot establish release parity across routes or hardware. The older build and the trial drift through slightly different views. All three final runs balanced the water inventory and wake impulses with zero delayed frames.

### Changes and checks

* Wet interior columns skip faces owned by their neighbours. Reverse flow, cliffs, dry edges and reservoirs use the full transfer rules. The paired solver compared every update, emitted unit and five checkpoints over 900 steps. Cardinal drops use the same cell boundary and tie rules as the general ray query.
* One sufficiently busy pinned source can advance alongside wakes and rowing on a reusable worker. No tick stays in flight across a scene boundary. On landing ticks the main thread joins after advancing waves and before moving the boat. Changed beds and small jobs use serial ordering. Spawning a new thread per tick made the frame tail worse and was discarded. In reports, the falls bucket measures exposed wall time, including the wait for completion. Some water computation overlaps the wake and boat buckets.
* Boat probes reuse static column support and validated empty cells. Wake sampling keeps all four regions, native seam lookups and signed sub-cell lighting. Empty holds cannot introduce liquid in front of land or sky. The model pass still draws the solid hull.
* All 12 protected views matched at 720p and 1080p. Six hardware GPU tests passed, including the walking routes under the waterfall. The rotated hull checks reported zero material mismatches in 3,028 rays. The 330-frame custom punt sequence matched the previous build frame for frame. The existing 96-tick input trace and a new 18-tick recording both replayed successfully.
* The first river captures ran 984 versus 987 water steps over 330 frames. Background discovery finished on different frames and the cameras separated by up to 1.56 mm. Fixed replays now wait for outstanding surveys before the next slice. Interactive discovery remains asynchronous. Two fixed reruns and the final build each completed 987 ticks and matched all 330 camera positions and image hashes.
* The final check passed 2,154 Rust test executions across configurations, 11 Python tests and two additional solver and scaling tests. The last paired interval reached 71,699 active columns with reference and optimized step medians of 3.22 and 2.59 ms. The 360-tick source ramp had p95 times of 1.80, 6.61, 13.86 and 15.27 ms at 1, 2, 5 and 16 sources. The last two exceed 11.11 ms. These are diagnostic CPU-profile results with publication on every tick. Source count alone does not specify the wet area or number of active drops.
* The abrupt green edge at the river bend follows a generated sand-to-soil boundary on the riverbed. A refracted ray probe located it at the same pixel on four image rows. Terrain generation is unchanged.

## Integration at 6b547cb

[Watch the 29-second review](../../reference/physics64/review-8b77e2e.mp4) · [Results by build and route](../../reference/physics64/integration.json) · [Controls and replay](PHYSICS_6_4.md)

The clip was recorded at `8b77e2e`. It shows mining at 0:00, the flat throw at 0:04, the custom punt taking cargo, flooding and bailing at 0:07, river travel at 0:18 and the broadside storm at 0:23. There is a sharp green boundary left of the hull at 0:19.5. The older preview shows the same feature at 0:12.5. The later riverbed probe above identifies the material boundary. The recording does not establish input feel or frame rate. Rebuild it with the commands below, using the 6.3 control and the recorded revision as A and B.

```bash
python3 -B tools/record_64.py output/review "$A" "$B" --scenes pick flat hull-punt hull-river beam
python3 -B tools/preview_64.py --review output/review output/review.mp4
```

### What changed

* The parked aircraft sweep follows both endpoints. A moving wing can hit a resting rock. An isolated rock and piece of wreckage can continue after a collision and hit another stationary body in the same step. Nearby moving obstacles, wet terrain and larger chains still force a conservative stop.
* The primary and underwater viewing paths now test solid hull cells and dry compartments. Tests include the rotated water surface, bench and keel. The renderer still uses native voxel rays.
* Disconnected water jobs keep their initial state, edits and pending time. The local fluid checkpoint can recover after a timeout. A rejected support result leaves the cuts available for retry. A fresh river upload cannot alias an older save with the same map layout.
* Each active spillway column keeps its transfer state and connectivity together. The solver keeps the donor order. Unchanged fixed reaches can reuse their publication between 90 Hz transport ticks.
* The first instrumented live runs lost 38 and 37 wake impulses while a survey was pending. The bounded queue now accepts 240 entries per region, enough for eight impulses per 120 Hz slice for 250 ms. Both final runs had **zero queue overflow** and no rejected regions. The solver still suppresses very small impulses. The residual account includes vertical momentum unavailable to the shallow solver.

### Checks and limits

* `tools/replay_64.sh check` passed 11 Python checks and 2,148 Rust test executions, including 892 renderer tests in each switch state. Counts include repeat executions across modes. The first cache test tried to replace a stone cell with stone. Its revised fixture requires the world revision to change before asserting a fresh upload.
* `tools/replay_64.sh gpu` passed all six selected Radeon Vulkan checks. The bundled deck trace reproduced 96 ticks on the final executable in a private software display. An older fleet test save converted and reopened at `8b77e2e`. These checks used temporary saves.
* All 36 native captures matched the lock during integration. One final pass over the 12 views at `8b77e2e` matched too. The last CPU changes at `6b547cb` enlarged the queue, reused river samples and accelerated collision probes strictly inside a cell. The gallery does not exercise the whole moving river scene.
* Fourteen 720p fixed-input comparisons with the frozen 6.3 build used `8b77e2e`. The flat stone skipped twice and reached 56.39 m, up from 49.28 m. The broadside storm capsized the boat after 1.80 s. The head-on gale capsized the baseline and spared the trial hull in this pair. The mining route removed 221 cells versus 277. At 1080p, all 14 camera paths and reported gameplay results matched between `8212da1` and `6b547cb`, excluding timing fields. Each route ran once per build during other CPU work. These are behavior checks.
* At `8212da1` the two-hour headless mining test completed 9,000 swings with 234,436 cells excavated and 14,317 pieces. The historical 54,000-frame mixed test passed its gate and restore checks. The new wing fixture also passed its 1,080-frame smoke run. The first extended wing attempt ended on SIGTERM after its first reported segment. The final run at `6b547cb` completed all 54,000 frames in 1,474 s. Both histories preserved the 5 kg section, measured the same 72.52 N·s accumulated impulse magnitude and produced identical checkpoint bytes. The gate changed from 534 to 401 to 531 open faces. The mid-breach save encoded in 15.8 ms and restored in 476 ms. These times include a scripted headless workload and are unsuitable for estimating display frame rates.
* The final standalone sleeper ramp first carried work into idle at 8,192 bodies on this machine. At 10,000, the 37.9 ms backlog drained in four idle ticks. The film test checked per-tick balances, active inventory, emitted parcels and five serialized checkpoints over 900 ticks. The final interval reached 71,699 active columns.

### Live river timing

Two fresh saves per build, seed 19, native 1280×720, 6 km, no input, 180 uncapped frames and no discarded warmup. Run order was A B C C B A. Values are arithmetic means of the two per-run statistics, in milliseconds. The GPU column uses the report's isolated GPU mean. The machine was free of the other test runs.

| Build | Frame p50 | Frame p95 | Frame p99 | GPU | CPU preparation p50 |
|---|---:|---:|---:|---:|---:|
| A · be9f752 | 36.03 | 52.77 | 62.86 | 19.35 | 21.29 |
| B · 8212da1 | 39.78 | 60.86 | 70.13 | 20.58 | 25.07 |
| C · 6b547cb | 39.35 | 56.46 | 66.23 | 20.23 | 23.01 |

Mean frame p50 improved 1.1% and p95 improved 7.2% relative to B. Mean frame p50 remained 9.2% slower than A. Waterfall transport, parcels and publication occupied about 18.3 ms per frame in C. Neither C run accumulated a complete slice of debt. The moving boat covers different distances in real time. These short measurements cannot establish sustained parity. Longer matched timing, rendered stress runs, input latency, remaining workload tiers and explicit player review still block promotion. Keep the fallback paths available.

## Earlier preview

[Watch the 26-second gameplay preview](../../reference/physics64/preview.mp4) · 720p at 30 fps. Clips from the recorded trial at `fa630b5` show the pickaxe, flat throw, calm rowing, river, beach and broadside storm. To rebuild it, run `python3 -B tools/preview_64.py output/movies output/preview.mp4` after recording.

## Integrated physics changes since be9f752

[Launch and controls](PHYSICS_6_4.md#one-shared-world) · [Test commands and measurements](../../reference/physics64/passes.txt)

* **Time and contact.** The shared world advances in 120 Hz slices. Connected rock contacts solve together. A second batch handles contacts among the boat, wreckage and rocks. Shared constraints support friction, angular motion and limited motor work. Walking, tools and parked aircraft still have specialized contact code.
* **Fracture.** Secondary hits can remove supports and start new falls. Split bodies inherit cracks, motion and material. The support worker handles more than eight sections by recycling cached data. Stale replies trigger another query. Fragment ejection still approximates the energy split.
* **Flotation and water.** Separate compartments can flood and vent independently. Two tilt modes approximate liquid motion in each. The character and loose chips can query dry cells in a moving hull. Four local wake regions share the same native occupancy rules. A measured impact can disturb water six kilometres away. A fifth disturbance can wait for a later contact or displace an old patch. The analytical ocean covers the wider view.
* **Vehicles and player.** G transfers the passenger between the seat and standing on the boat. Cargo affects the load. Oars use submerged geometry. Aircraft sample local air along the wings. Parked aircraft can take damage from rocks. Loose bodies and wreckage respond to the atmosphere.
* **Persistence and cost.** The fleet record includes scene time and pending work on the clock. Older fleets retain local phases. The renderer packs waterfall columns once per presentation. The wake solver integrates every cell and skips rounding work on cells that remain at zero whole-cell displacement.

The [96-tick input recording](../../reference/physics64/deck-trip) covers the rowboat, standing, sitting, swimming and switching to the DA62 and back. The run uses F8 and F10 for travel. Replay checks field hashes in a fresh process. A separate virtual-display check loaded a copy of an older fleet save, wrote the new format and resumed it in another process. Both checks use software Vulkan for correctness only.

**Performance remains open.** On the Radeon 760M, the shared river at native 720p took 36.67 and 36.89 ms per median frame at `8ebc036`, compared with 32.36 and 33.27 ms at `be9f752`. The mean of the two medians rose about 12%. The 95th percentiles rose from 35.43 and 50.52 ms to 58.79 and 61.52 ms. Reported wake CPU time dropped from about 2.30 ms per frame in the first implementation to 1.54 ms after the optimization. The two new runs ended with less than one slice pending. These short real-time runs start with a fresh save and no rowing input. The moving boat covers different distances. They cannot establish cross-device performance or isolate the remaining cost.

## Shared river, aircraft and mining

[Controls and replay](PHYSICS_6_4.md#one-shared-world) · [Selected checks](../../reference/physics64/shared.txt)

* The opt-in shared game starts at a generated river with a working waterfall, a rowboat, the red pickaxe and a DA62 on a dirt runway. A rendered input check left the boat, swam, saved, restored, visited the runway and entered the cockpit. A new process resumed in the cockpit. The player then exited and reboarded the boat. F8 and F10 were used for travel. This checks ownership across the two launches. It does not exercise the whole journey on foot.
* The scripted tunnel run with stone density reached **10.2125 m in 40 min 36 s** of simulation. The pick retained 89 of 89 cells over 2,722 swings. The controller pushed fragments 131 times and never collected them. It removed 52 additional cells from inside. Only the starting chamber was prepared. Human aim and play feel still need review.
* Boat, oars, swimmer, aircraft and loose bodies read local water motion. Wakes and active water preserve outstanding solver time. Small fragments sample every cell up to 343. A buoyant sleeper can lift from intact support when flooded. A failed swap test exposed a stale sleeper index after collection. The index now follows the moved piece.
* The pick and swimmer can impart momentum to the hull. Loose rocks can strike both a moving boat and detached aircraft parts. Native gaps remain open. The current solver visits actor classes in order. Two collisions in one step can still depend on that order. Rotation during a sweep and the time remaining after impact are approximate.

At eddbe93, 63 focused checks passed. Three longer stress cases were excluded. The [bundled input recording](../../reference/physics64/river-trip) reproduced all 64 ticks across a fresh launch and playback. A second recording started from a previous save and matched all 12 ticks. The source stayed byte-identical. Truncating the recording at a tick boundary failed playback. Flipping one bit in the expected vessel digest identified the vessel at tick zero. Both runs used software Vulkan. These short checks cover six groups of simulation fields on one build.

The earlier performance tables and captures below apply to their listed builds. No release speed or visual equivalence claim applies to the shared build.

## Digging, walking and closed tanks at 53768df

[Selected measurements](../../reference/physics64/field-tests.txt) include the CPU suites, the controlled river rerun and the GPU checks. The 838 standard renderer tests passed separately with both physics settings. The extended run passed 32 renderer cases plus the impact and mountain checks. Five hardware GPU checks passed. All [36 locked views](../../reference/physics64/feet-native.json) matched the earlier 04ff580 hit, linear RGB and image hashes. These captures cover fixed scenes. The new interactions still need visual review in play.

* The continuous mining controller chooses the next aim from the terrain, holds repeat and uses normal movement and collision. Only the starting chamber is pre-cut. It reached **10.0875 m in 42 min 16 s** and removed another 41 cells from inside. The run recorded 2,818 swings, 114,190 excavated cells, 6,392 fragments, 143 pushes and all 89 pickaxe cells. It used no pickups. This is one scripted seed and tool. It measures feasibility under accurate aim. Human effort and satisfaction remain open.
* One tap sent a 0.647 kg stone 81 cm down the slope. Five taps moved an 11.65 kg rock 13 cm before it wedged. Both conserved mass and inspection labels, matched after mid-motion restore and supported a walker after settling.
* The 188-byte walking record reproduced 240 movement ticks across stepping, jumping, crouching and swimming. A separate restore checked the edit differences used by terrain and vegetation caches. An operating-system restart with rendered interaction remains open.
* The sealed tank reached 110.62 kPa at a 1 m keel depth and 149.26 kPa at 5 m. An exposed vent released pressure. One isothermal pocket and a level local waterline limit the approximation.
* The 1144849 mixed river rerun passed 54,000 headless frames with matching restored histories. Compilation overlapped this run, so use the earlier timings below. The current isolated scale test still misses the 11.11 ms budget at 16 reaches, measuring 16.04 ms p95. An experimental arithmetic change and higher worker limits showed no consistent benefit and were dropped.

## Short route comparison at 53768df

[560 launches against frozen 6.3](../../reference/physics64/feet-routes.json) used the Radeon 760M, ten alternating pairs per route and size. Only ten rows matched both camera and outcome. The other 18 involve changing throws and boat paths. None of the ten matched rows passed every timing threshold. These are short runs without warmup. No sustained or cross-device claim follows.

| Matched route | p95 frame change | 95% upper bound | Extra intervals over 50 ms |
|---|---:|---:|---:|
| pick-720 | -0.95% | +0.42% | +0 |
| shore-720 | +0.70% | +1.24% | +5 |
| open-720 | +1.64% | +2.05% | +3 |
| flight-720 | -0.34% | -0.18% | +5 |
| islands-720 | -0.68% | +0.19% | +4 |
| pick-1080 | +1.72% | +9.73% | +0 |
| shore-1080 | +0.62% | +0.79% | +6 |
| open-1080 | -0.46% | +0.52% | +4 |
| flight-1080 | -0.13% | +0.84% | +2 |
| islands-1080 | -0.05% | +0.22% | +3 |

Across those 100 matched pairs there were 210 versus 242 frames over 50 ms. The first measured interval accounted for 48 versus 80 of these. All subsequent intervals together had 162 in each build. The initial difference clustered on the four clear-weather ocean routes. Those use a synchronous first forecast for deterministic replay. This is a possible contributor, with no causal attribution or inference about interactive startup yet. Keep first-frame cost visible. Investigate it separately from steady play before changing the solver.

## Swimming, custom vessels and weather at 1144849

[Watch the 20-second gameplay recording](../../reference/physics64/boarding.mp4). The first boat has dynamic oar sweeps. At two seconds the rider leaves the seat and holds the swim-up control. At four seconds the rider reboards. At nine seconds the video switches to the wider [editable punt](../../examples/punt.hull), with the same 1,570 timber cells in a different shape. The second sequence adds ballast, opens nine hull cells, shifts the cargo, patches and bails. Each source capture contained 330 distinct frames at 720p, 30 simulation frames per second, 6 km range and native shading. Timings include capture overhead and are excluded from speed comparisons. To reproduce, select `--scenes hull-boarding hull-punt` in tools/record_64.py and `--hulls` in tools/preview_64.py.

[Targeted test excerpts](../../reference/physics64/vessels.txt) cover the following observations.

* **Displacement.** Both hulls use the same native geometry inputs for occupied cells, mass, inertia, displacement and bank checks. Filling all 3,306 interior cells put the timber punt at 1,028.20 kg and an otherwise identical stone punt at 1,907.88 kg, including the 85 kg rider. Both displaced at most 1,190.43 kg. Released from rest one metre underwater, their centres reached −0.20 m and −6.25 m in four seconds. This is a flooded test. Dry stone weighs 1,100.75 kg and has little reserve before overtopping.
* **Transfer.** The seated passenger leaves with the velocity of the seat. Reboarding combines momentum and books the mass once. The gunwale crossing is an external action. The swimmer collides with the current hull pose. Moving deck support, reciprocal collision with a swimmer and continuous contact with the blades remain open.
* **Atmosphere.** A 12,233,031-byte DA62 checkpoint took 56.10 ms to encode and 35.33 ms to restore in memory. The trial matched 180 more frames of aircraft and ocean state and the final atmosphere bytes. A separate moving regional forecast matched its unpublished step and four following solver steps. The measured 55.05 ms was time to CPU weather availability, excluding file reads, GPU upload and presentation. New interactive hull and mining saves include the weather record. Full simultaneous play across all three modes remains separate work.
* **River.** At 71,699 active columns the reference and optimized transport loops measured 3.67 and 3.36 ms p95 respectively. In the 900-tick comparison the ordered active lists, depths, released drops and balances agreed every tick. Checkpoints were compared every 180 ticks. The 16-reach case still took 16.07 ms p95 per tick.

## Laptop measurements at 04ff580

[240 gameplay launches](../../reference/physics64/crawl-routes.json) compare 1732aee and 04ff580 with 6.4 enabled on both sides. Each row uses ten alternating pairs on the Radeon 760M. All paired paths and outcomes matched. All [36 native scenes](../../reference/physics64/crawl-native.json) also matched the preceding candidate. The five GPU water tests passed. The tests are short, including the initial gameplay input.

| Route | Frame p95 ms | Paired p95 change | 95% upper bound | GPU p95 change | Extra frames over 50 ms | All short timing limits |
|---|---:|---:|---:|---:|---:|---|
| pick-720 | 13.96 | -1.63% | +0.80% | -0.02% | +0 | Open |
| flat-720 | 18.87 | -0.04% | +0.05% | -0.10% | +0 | Open |
| calm-720 | 18.89 | +0.15% | +0.55% | +0.02% | +0 | Open |
| beam-720 | 29.17 | -0.07% | +0.16% | -0.18% | +0 | Pass |
| open-720 | 21.05 | +0.35% | +0.80% | +0.54% | +0 | Open |
| shore-720 | 20.66 | -0.22% | +0.61% | +0.21% | +0 | Open |
| pick-1080 | 30.14 | -1.67% | -0.44% | -0.18% | +0 | Open |
| flat-1080 | 39.99 | +0.06% | +0.46% | +0.08% | -1 | Open |
| calm-1080 | 34.65 | -0.27% | +0.43% | -0.32% | +0 | Pass |
| beam-1080 | 56.98 | -0.08% | +0.30% | -0.05% | +24 | Open |
| open-1080 | 43.55 | +0.07% | +0.48% | -0.03% | +0 | Open |
| shore-1080 | 45.97 | -0.13% | +0.97% | -0.19% | -1 | Open |

Only beam at 720p and calm at 1080p passed every short timing limit. At 1080p the broadside storm spent 56.98 ms at p95 and crossed the 50 ms threshold 24 extra times across the ten repeats. Pickaxe p95 improved at both resolutions, though 720p p99 rose 3.92%. The strict release gate remains open.

[80 further launches](../../reference/physics64/hinge-routes.json) compare both oar modes on the same 04ff580 executable. Use `--both64 --hull --hinges --scenes calm beam --pairs 10` with tools/physics_routes_64.py. The loaded calm boat covered 4.36 m with the current controls and 3.17 m with the hinges, which supplied 817.2 J. The broadside fixture capsized at 4.52 and 4.62 seconds respectively. Paired p95 changes in calm and storm were +0.74% and −0.97% at 720p, −0.69% and +0.07% at 1080p. All follow-camera paths differed, so these compare gameplay cost with different visible work.

## Tunnel clearance

[Two excavation and traversal runs](../../reference/physics64/crouch.txt) used the walking controller with live collisions after the scripted cut. The 16.025 m tunnel required crouching after upright pushing stalled at 0.9 m. The walker made 131 contacts that supplied 27.61 J without gathering any rubble. In the separate 1.0875 m tunnel, crouching reached 0.9625 m. Gathering and dropping ten fragments behind the walker completed the crossing. Both tests now require reaching the end while conserving chips. These runs exercise traversal after excavation. They do not time a player manually clearing the face during each swing. The workspace passed with 813 active renderer tests in each mode.

## Water, flight and excavation at 963f045

[Side-by-side DA62 footage](../../reference/physics64/flight.mp4) shows eight seconds in the cockpit and the same eight seconds in chase view. Seed 7, neutral controls, weather clear, 1280×720 native rendering and 6 km range. Both 6.4 cameras ended at exactly the same position, speed, pitch and roll. The 6.3 endpoints differed by less than 1.1 mm from 6.4. [Full-precision endpoints](../../reference/physics64/flight.json) include binary hashes. These recordings include readback. Exclude their timings. Use the corrected recording script with `--scenes da62-pilot da62-chase`, then `tools/preview_flight_64.py` with the recording directory and output MP4.

[Workspace and scale results](../../reference/physics64/union.txt) include 812 active renderer tests with each switch setting, 31 scale checks and five hardware water tests on the Radeon 760M. [All 36 locked captures](../../reference/physics64/union-native.json) match [1732aee](../../reference/physics64/local-native.json) for hits, linear color and decoded pixels. The capture suite covers fixed reference scenes. It does not establish that every moving object has an identical trajectory.

- **Crash recovery.** The generated river test reached water and began separation at tick 10. Checkpoints on ticks 8, 24 and 120 yielded 124 matching continuation ticks. The 71 bodies accounted for 1,998.9998 of 1,999 kg. The fixture uses still air, a cloned world and synchronized wake surveys. The player can load while aboard. The test also exercises the wreckage-only codec after losing the pilot.
- **Rowing.** In 12 trials per heading, the experimental hinges changed broadside capsizes from 4 to 7. Head-on storm and calm crossings each stayed at zero. In flat water the limited drive moved the boat 4 m forward or backward over eight seconds, down from about 5 m. Mid-stroke restore passed. The 10-minute energy test uses a fixed mount. The live boat still prescribes vertical dip.
- **Excavation.** The 3,990-swing fixture removed 163,957 cells into 9,108 pieces and retained 89 tool cells. A walker could cover 16.025 m through the cut with loose collisions disabled. With frozen rubble the result was 0.775 m. Physical pushing reached 0.9 m and gathering from that position failed to extend it. The two-hour stress trial had 1.316 ms p95 and 10.872 ms maximum updates. Worker cost is separate.
- **Capacity.** Sixteen pinned reaches measured 16.56 ms p95 per simulation tick over four seconds. A 90 Hz tick has 11.11 ms available. The 409.6-million-cell slab measured 0.633 ms p95, 2.059 ms maximum update and 108 ms of separate worker drain through the first split.

## Local shader follow-up

[160 further short launches](../../reference/physics64/local-routes.json) use the same cae5af8 reference and specialize the shader for unsaved sessions without explicit anchors. These launches cannot request more than five sources. Launches with world saves, water saves or anchor settings keep the full shader. All paired cameras and outcomes matched. Median paired frame p95 changes were +0.01%, −0.02%, −0.15% and −0.21% at 720p for ocean, shore, pickaxe and flat throw. At 1080p they were −0.36%, +0.25%, +0.63% and +0.61%. The largest positive median was smaller in this batch. The strict equal-or-faster criterion still fails. The full workspace, long replay, 36 locked views and hardware interface checks below precede this specialization. Only the release build and these gameplay routes were repeated after it.

## Persistent reaches at c2a0466

[Capacity and restart records](../../reference/physics64/pinned.txt) cover four seconds at 90 ticks per simulated second. The benchmark builds distinct physical reaches across seed 19, flies a second observer 6 km out and back, restores that history on tick 180 and compares water totals and published buffers each tick. End saves must match byte for byte. The observer with the restart uses the serial scheduler. A separate 54,000-tick mixed replay also passed. Its checkpoint took 483 ms to restore.

| Fixed reaches | CPU tick p50 / p95 ms | Serial p95 ms | Peak airborne cells | Final upload bytes |
|---|---|---|---|---|
| 1 | 1.26 / 2.27 | 2.29 | 1,796 | 1,328,744 |
| 2 | 3.17 / 7.84 | 7.79 | 3,072 | 1,972,212 |
| 5 | 9.29 / 16.05 | 16.23 | 3,072 | 4,865,808 |
| 16 | 9.20 / 16.36 | 60.41 | 3,070 | 4,484,032 |

The first three tests use the original scheduling policy. Parallel publication increased the two-source cost in an experiment. Fixed sessions above five allocate the free parcel slots before transport, rotating first priority by tick. Unused reservations become available next tick. Up to six workers advance independent beds and prepare column maps. Empty 8×8 blocks omit their cell arrays. All 4,269,056 column values matched a dense reference. The original dense attempt fit only 11 maps with 301,299 fallback runs. The packed test fit 16 with no fallback. Denser domains can still exhaust the buffer. The measured p95 at five and sixteen sources exceeds the 11.11 ms simulation budget. These are diagnostic CPU costs excluding GPU rendering.

[36 locked native views](../../reference/physics64/pinned-native.json) matched cae5af8. [160 short launches](../../reference/physics64/pinned-routes.json) matched camera and outcome in each pair. Frame p95 moved from −1.44% to +1.90% across open ocean, shore, pickaxe and flat throw at two resolutions. Six of the eight medians increased. These routes measure the cost on existing gameplay. They do not stress 16 visible waterfalls.

## Slab cold start at cae5af8

The first contact loop used to construct all 32 plant models even for a probe high above a single rock. Native cell queries now reject heights outside tested bounds and share individual models with the render atlas. Tests cover both rock scales. [All 36 locked views](../../reference/physics64/flora-native.json) match 4078bd6 and the historical lock in hit buffers, linear RGB and decoded pixels. The five hardware water checks, both renderer switch settings and the scale suite passed.

[Ten alternating fresh-process pairs](../../reference/physics64/slab.csv) compare 4a2bfc5 (stack-test) with cae5af8 (flora-test) in the renderer diagnostic profile. Each process ran the ignored hundred_metre_slab_impacts test with FRONTIER_PHYSICS_64, FRONTIER_PHYSICS_TIMING, FRONTIER_IMPACT_JOINTS and FRONTIER_JOINT_RECOIL set to 1. The median worst update fell from 799.24 to 1.91 ms. First contact-loop time fell from 799.20 to 0.70 ms. Median update p95 rose from 0.585 to 0.593 ms and the separate synchronous worker drain rose from 102.09 to 105.71 ms. Every run split on frame 84 with three identical reported masses, 192 terrain edits and 409,600,000 cells. The test ends after the first split. A renderer that already loaded the full plant atlas will not see this cold-start saving.

## Stack support and storage order

[Ten-minute replay and scale checks](../../reference/physics64/stacks.txt) cover 16 four-body columns, two storage orders and both switch settings. No pose changed over 54,000 idle ticks. Removing one foundation in the reversed legacy list took three extra ticks to release the top. In 6.4 all four blocks fell on the first tick in both orders. Each dropped 625 mm and settled with 0.875 mm gaps. The other 60 bodies stayed fixed. The test measures axis-aligned stacks. Elevation order does not establish the support graph for overhangs or cyclic contacts.

The 10,000-body probe took 0.0401 ms idle p95, 3.74 ms for one edit and 20.93 ms cold p95 in the diagnostic profile. The 9,000-swing run removed 207,537 cells compared with 207,526 in the earlier run. The workloads differ slightly. The slab stress case still took 813 ms at worst.

## Editable hull at 04b8b06

[160 hardware runs](../../reference/physics64/hulls.json) compare e8dd3b5 to 04b8b06 with ten alternating pairs at each resolution. Each scripted eight-second trial loads ballast, removes nine floor cells, shifts cargo, patches the hull and starts bailing. The new hold samples exterior head at each opening before exchanging water. All 80 paired follow cameras diverged. Frame timings include changes in visible workload.

| Weather | Final fill before → after | Peak roll before → after | Paired frame p95 at 720p / 1080p |
|---|---|---|---|
| Calm | 6.3% → 6.3% | 8.4° → 8.4° | +0.08% / +0.28% |
| Beam | 100% → 100% | 179.9° → 179.9° | −0.50% / −0.66% |
| Storm | 5.6% → 5.6% | 29.1° → 29.1° | +0.89% / −0.03% |
| Gale | 14.3% → 14.5% | 48.7° → 49.1° | +0.55% / −0.19% |

All beam trials capsized at 4.52 s and all other trials stayed upright. This is one wave phase per scene. The broader heading sweep remains a separate test. The hardware shader returned the correct dry classification for 12,108 probes of a rotated, breached hull in both optical modes. These probes check membership, not the final composited image. Both switch settings passed 792 active renderer tests, alongside 16 physics tests, the nine targeted boat checks and a 1,080-tick restart replay.

```bash
python3 -B tools/physics_routes_64.py output/hulls path/to/old/frontier path/to/new/frontier --both64 --hull --scenes calm beam storm gale --heights 720 1080 --pairs 10
python3 -B tools/report_routes_64.py output/hulls.json output/hulls
```

## Follow-up at e8dd3b5

* **Water entry.** Large shapes now sample exposed native faces, preserving surface area separately for each normal. A 409.6 million cell slab used 3,072 pressure samples with 0.497 ms setup. Partial immersion and torque still depend on where the samples fall. At the substep limit, fast faces integrate the time spent crossing wet intervals along a linearized path. The [first experiment](../../reference/physics64/pressure-routes.json) also applied this below the limit and shortened the no-spin throw from 30.01 to 27.51 m.
* **Moving ocean.** [Ten alternating pairs per throw](../../reference/physics64/pressure-retest.json) at 720p against 0e504ba matched trajectories and outcomes in all five cases after restricting the sweep. The flat stone skipped twice over 55.33 m and the no-spin stone skipped once over 30.01 m. Paired p95 changes ranged from −0.59% to +0.40%. These short runs compare two trial builds. The original 6.3 performance gate remains open.
* **River transport.** [Ten paired CPU runs](../../reference/physics64/film.json) improved median paired p95 by about 2–3% across five growth intervals. The test compares each tick with the sequential implementation through a restart, including parcel order and film state. Specializing the four directions kept the update order intact. Quiet-column caching and an arithmetic shortcut were slower and discarded.
* **Persistence.** Both active wakes now travel with a trial boat save. A continuation test checks 80 ticks and rejects changed bed geometry. Weather and independent world saves still need coordination.
* **[Full replay and test excerpts](../../reference/physics64/recheck.txt).** The 54,000-tick paired-history run restored at the breach in 470 ms. The open face count went from 534 to 401 to 531. The final five minutes took 37.07 ms p95 for both histories combined. A single history spent 16.43 ms on average in waterfall work alone. These are headless diagnostic measurements.

## Historical evidence by phase

This earlier snapshot predates the shared-world and waterfall passes above. See the December review for the latest coverage and open gates.

| Phase | Implemented and exercised | Remaining release gate |
|---|---|---|
| 00 · Reference | Preserved local 6.3 binaries at `7de96c5`, hashes, lock, adapter, contact sheet and 36 native captures. Ten alternating identical-build pairs at two resolutions on 14 short routes plus sustained walking. Tests reject injected delays, frame-count changes and changed views. | B01–B15 still need sustained coverage, instrumentation overhead and input latency. Some reference boat trajectories vary between launches. |
| 01 · Ownership | Headless physics crate and [writer map](PHYSICS_6_4.md). Compare first differing samples at 30, 60, 90, 120 Hz and irregular cadence for free fall, tool, throw, boat and runway. Seek through a saved throw. Record and check shared game inputs at 30 Hz, including held controls, weather, walking, wakes and falling cells. | End-to-end input recording for arbitrary sessions, every worker order and field-level divergence tracing. |
| 02 · Time and units | Integer 720 Hz clock with 8, 6 and 3 unit intervals for 90, 120 and 240 Hz. Presentation debt survives a 250 ms stall. Boat elapsed time reaches 1,800.00 s at 54,000 presentations. Shared play uses 120 Hz scene slices and saves residual time on the 720 Hz clock. | Standalone modes retain compatibility timing. Audit slow displays and remaining controller calibrations. |
| 03 · Mass | Shared mass moments, parallel-axis and rigid rotation calculations. Preserve compact stone spans. Tagged fragments use material density, centre of mass and inertia through reload and throw. Test shifted cargo and carried liquid. F6 reports totals for loaded hull, plane, loose solids, chips and wreckage. Each has a fresh runtime ID and shares the contact node format. | Persistent inspection labels still cover detached solids only. Revision tracking differs between shape representations. |
| 04 · Queries | Compare the moving index against 3,840 exhaustive pairs, including fast rotation. All 349 contact pairs and fractions match. Real supports retain collision for 10,000 sleepers. A 6 km observation jump wakes none. The moving index supplies swept candidates for aircraft, hull and wreckage interactions. | Some character and chip queries use separate indices. Rotational sweeps have bounded subdivisions. |
| 05 · Rigid contacts | Shared force, work, torque, rotation, point constraints and bank response. Support removal drops stacks. Swept rock contacts share a lattice test across hulls and aircraft wreckage. Tested pile and airframe behavior, walking on settled stones and driven oar hinges. The constraint graph supports point contacts, axis constraints and limited motors. Equal-time native pairs and mixed vessel, rock and wreckage contacts use connected components. | Walking, tools and the parked plane still resolve outside the two batches. A dry, isolated rock and wreckage pair can reach a second target. Dense and wet chains still stop conservatively. |
| 06 · Medium | Water lookup distinguishes free surfaces, stacked layers and lids. GPU checks cover moving water, optical rays, the ocean and a walk under a waterfall. Dry compartments exclude exterior water in character and loose-body samples. | Specialized experimental water launchers still have distinct storage and edit APIs. |
| 07 · Flotation | Sparse trapped-air search beyond the previous dense limit. The trial hull accepts off-axis cargo, a nine-cell breach, patching, water mass, bailing, sealed tank compression, vent reopening and save/restore. The importer supports multiple compartments. Water, air and two tilt modes per hold survive reload. | GPU probes cover rotated hold water and opaque walls. Freeform construction, breaking waves inside holds and broader hull size measurements remain open. |
| 08 · Impacts | Pressure centroid and reaction, current-relative approach, separate effect of spin. Five throws, 672 pressure cases and a contact-cost probe. | Above 4,096 cells the face quadrature remains bounded. Swept pressure at the 32-step limit approximates rotational motion. Initial impulse accounting tracks vertical residuals. Full 3D liquid motion and general slam loads remain open. |
| 09 · River and waves | Two independent 128² wake regions 10 m apart, overlapping column inheritance, analytical swell, source accounting, dam/reopening and resurvey. One, two, five and sixteen pinned reaches with distant-camera restart. Four local regions can be active and restored. Measured pressure reactions are independent of camera distance. | Under slot pressure, new disturbances can be refused or an older region recycled. Overlapping patch shifts preserve matching columns. Arbitrary flux conservation at eviction and sustained 16-source performance are open. |
| 10 · Rowing and character | Playable boat in ocean, channel and beach, controls, line, bank collision and timed flooding. In 12 wave phases per test, 4 beam-on capsizes, zero bow-on, zero calm. G stands on the seat or reboards. Carried mass follows the passenger. Wet blade area comes from blade cells. | The passenger stays upright. Seat location and blade mounts remain prescribed. |
| 11 · Aircraft | Flight loads, damaged station masks, attached and detached water interactions, runway trace and existing wreckage tests. Airframe stations, chips, loose solids and wreckage use the same atmospheric samples. Rocks can damage the parked DA62 and knock it into motion. | The parked sweep follows the moving aircraft until first contact. Joint transforms and subsequent impacts in the same slice remain approximate. |
| 12 · Mining | Pigment and tool geometry, support and recoil checks, native chips, ledge, slab and tunnel fixtures. Reopening a plugged inlet after restore works. A moving controller dug over ten metres with live debris. Shared impacts emit native terrain pieces. Cracks transfer across detachment. Split work and motion residuals are recorded. Section checks continue past eight searches. | The secondary ejection model is approximate. Compare human aim and tool feel across terrain and pick designs. |
| 13 · Persistence | Versioned rigid, tool and trial hull records. Restored 6.3 ledge, interrupted a temporary write, checked unchanged source, rejected invalid inputs, and obtained identical migrated bytes after reload. The shared save now keeps the scene clock, loads and independent compartments. Stale support answers retry and a failed worker restores its outstanding cuts. | Standalone trials retain independent files. Exercise more worker orderings, restart points and interactive load tails. |
| 14 · Capacity | Settling and wet-face profiles, two-hour mining and a 30-minute river simulation including save, restore, a 6 km camera excursion and two concurrent histories. Rendered river runs reached 90 seconds. | Longer rendered mixed soak, remaining load doublings, worker starvation, memory pressure and sustained throughput limits. |
| 15 · Qualification | Published reproducible tests, matched captures, hardware comparisons, launch controls and known failures. | Performance gates below, explicit player review and missed tests above block changing defaults, deleting compatibility paths or merging. |

## What the measurements mean

- [x] **Baseline and noise.** AMD Ryzen 5 7640U and Radeon 760M, Vulkan RADV, AC, powersave governor. See [setup](../../reference/physics64/baseline.json), [short A/A](../../reference/physics64/routes-noise.json), [sustained A/A](../../reference/physics64/noise.json) and [gallery](../../reference/physics64/gallery.jpg). The gallery lock is the historical 760 m test. The gameplay comparisons use 6 km, render scale 1, MSAA 1 and no native shading filter.
- [x] **Production comparison at `fa630b5`.** All 36 [locked captures](../../reference/physics64/native.json) matched. The [560 short launches](../../reference/physics64/routes.json) compare 14 routes at 720p and 1080p with ten pairs per route. Each run lasts 210–270 frames. The follow cameras change when the stone or boat moves differently. Use the per-run outcome and trajectory indices before interpreting timing.
- [x] **Sustained walking at the same revision.** [Forty launches](../../reference/physics64/walk.json) of 3,600 frames each, 560 warmup frames and 3,039 measured intervals. Table entries are medians of run percentiles in ms. Percentages are medians of paired changes, which can differ from ratios of the two columns.

| Resolution | 6.3 p50 / p95 / p99 | 6.4 p50 / p95 / p99 | Paired p50 / p95 / p99 | Change in hitches over 50 ms |
|---|---|---|---|---|
| 720p | 20.846 / 21.492 / 21.736 | 20.856 / 21.533 / 21.777 | +0.046% / +0.164% / +0.249% | 0 |
| 1080p | 40.017 / 41.124 / 41.501 | 40.042 / 41.132 / 41.552 | +0.093% / −0.003% / −0.008% | 0 |

- [ ] **Equal-or-faster.** Positive medians fail the strict rule even if their upper bounds are small. Identical-build controls also produce small positive changes. Walking misses the 16.67 ms target on both builds. The short 1080p mining p95 moved +3.80% with a +10.95% upper bound. Its identical-build p95 varies widely. All 210 recorded mining PNGs matched across versions, including the 28 impacts, 277 detached cells and 15 pieces.
- [x] **Camera experiment.** Two skips in both flat trials, 49.28 m versus 55.33 m in 3 s. The short 1080p p95 rose 4.69%. In the [40-launch diagnostic](../../reference/physics64/isolation.json), hold the rendered eye path constant and toggle the 6.4 physics in one binary. GPU p95 rose 6.27% on the original path and 6.50% on the candidate path. Rigid p95 changed by about 0.02 ms. Changing the eye alone reduced p95. The visible stone, active water and wakes still differ, so this isolates camera motion only.
- [x] **Rejected optimization.** Testing separate horizontal bounds for the two wakes in the shader increased p95 by 0.64%, 0.67% and 0.89% in [60 matched 1080p runs](../../reference/physics64/wake-experiment.json). Removed that experiment. The retained path uses a shared conservative envelope and separate occupied cells.

## Final physics checks at `4078bd6`

The [selected test output](../../reference/physics64/validation.txt) includes the diagnostic profile and sample counts. CPU library times use reduced optimization for the renderer. Compare them within that profile only. Flag-specific tests can skip their own assertions in compatibility mode.

- [x] **Pressure.** The old 96 volume samples missed 27 nonzero reference loads in 96 cases on a 16³ box. In the trial, pressures on bodies through 4,096 cells use actual exposed faces, cached at first entry. All five rectangular cases agreed with exhaustive loads across 480 combinations of angle, speed, spin and water height. The larger depth cache cut p95 in the 4,096-cell probe from 1.52 to 0.74 ms with unchanged peak impulse. This recovers formerly omitted work at a cost. The 4,913-cell probe still uses only 23 sampled faces. Buoyancy quadrature remains separate.
- [x] **World integrity.** The interrupted ledge write preserved 11,733,295 original bytes. A 6.4 save occupied 11,733,584 bytes, took 30.26 ms to commit and 339.42 ms to restore in this run. The second save was identical. A separate 439-piece dam closed 529 faces. Mining after restart reopened one.
- [x] **Capacity.** Ten thousand supported stones took 20.69 ms on the worst cold step and 0.037 ms at idle p95. Removing a single support cost 3.67 ms. The separate 409,600,000-cell stone fixture split in 108.9 ms, excluding cuts. This exceeds a frame budget. Five surveyed reaches took 5.73 ms per tick with 3,072 peak parcels. Only three of those reaches emitted airborne water in the fixture.
- [x] **Mining.** One simulated hour, 3,990 swings, 155 dry swings, 163,957 excavated cells, 9,108 pieces and 16.025 m walked. The scripted player uses floor-to-head clearance and the settled-material query. Separate two-hour test, 9,000 swings, 207,526 excavated cells, 12,974 pieces, 185 peak awake. CPU p95 1.34 ms, worst frame 18.73 ms.
- [x] **Mixed river.** The scripted 54,000-frame simulation took 1,360.87 s. Each frame satisfied the finite water budget. Inlet faces went from 534 to 401 and recovered to 531. The mid-breach checkpoint encoded in 16.45 ms and restored in 467.93 ms. Original and restored histories agreed at subsequent segment boundaries. The final five minutes measured 38.70 ms p95 with both histories running and a 592 ms maximum. One history spent 16.81 ms on the waterfall on average, including 13.22 ms of film work. This leaves limited headroom. See the [precise fixture scope](PHYSICS_6_4.md#replay-lanes).
- [x] **GPU.** Five tests, including a 6 km phase check and native water interfaces for two wakes ten metres apart. Maximum ray error 0.020 mm on the separated wakes. Both 1,514-ray river checks had zero mismatches and maximum error 0.666 mm.
- [ ] **Visual review.** Nine 720p clips, 2,430 native frames in [the recording manifest](../../reference/physics64/recordings.json), captured at `fa630b5` or on the baseline. They are separate from timing. Review samples show the beam-on boat rolling between 1 and 2 seconds and the beach landing around 7–9 seconds. The river clip shows a strong color boundary around 5 seconds. [6.3 also shows the boundary without a boat](../../reference/physics64/river-63.png) at eye (1869.28766, 142.916937, 3665.249725), target (1867.28766, 140.916937, 3669.249725) in eroded seed 19 with physical surf and ocean. It persists under both transmission settings. The later refracted ray check traced this to a riverbed material boundary. Player sign-off remains open.

## Reproduce

Use the [launch guide](PHYSICS_6_4.md) for build and CPU/GPU checks. For paired measurements, put the two independently built executables outside Cargo's target directory. Supply clean output paths. In the example `A` is the pinned 6.3 executable and `B` is the trial under review. Rerun the same controls with A on both sides and the short route runner's `--aa` option for the noise floor. Use `--both64` for comparisons between two trial builds. Keep recording and compilation outside timing windows.

```bash
python3 -B tools/physics_routes_64.py output/compare "$A" "$B" --pairs 10
python3 -B tools/report_routes_64.py output/compare.json output/compare --require-full
python3 -B tools/compare_64.py output/walk "$A" "$B" --physics64 --repeats 10 --frames 3600 --warmup 560
python3 -B tools/report_walk_64.py output/walk output/walk.json
python3 -B tools/phase0.py capture output/locked --binary "$B" --physics64 --repeats 3 --lock reference/gallery/phase0-760m.json
python3 -B tools/record_64.py output/movies "$A" "$B"
```

To isolate the flat throw after collecting the two primary trajectories, build a separate executable with `cargo build --release --locked --bin frontier --features frontier-renderer/skip-camera-replay`. Copy it to `$D`, then run `python3 -B tools/skip_camera_64.py output/isolate "$D" output/compare`. It rejects a changed eye path or mismatched throw result. Rebuild without the feature before normal play.

## Rebuilt release checks

The final release executable at `4078bd6` has SHA-256 `502dcdef53377584d4379b5730b3765001e7274132219581ed8875bbe6ff176d`. After the pressure change, all [36 native captures](../../reference/physics64/final-native.json) matched the previous candidate and historical lock, including the primary hits, linear RGB and decoded pixels. The [80-launch retest](../../reference/physics64/final-routes.json) compared this binary directly with the frozen 6.3 build. It is a targeted repeat. The earlier sustained walking measurements apply to `fa630b5`.

| 1080p · ten pairs each | Frame p50 | Frame p95 | p95 upper bound | GPU p95 | Same view and outcome |
|---|---:|---:|---:|---:|---|
| Flat throw | −0.92% | +4.58% | +4.99% | +5.02% | No |
| Mining | −0.60% | −0.06% | +1.20% | −0.23% | Yes |
| Open ocean | +0.82% | +0.91% | +1.84% | +0.93% | Yes |
| Broadside storm | +0.63% | +0.80% | +1.19% | +0.77% | No |

Mining timing varies between batches. The throw slowdown repeated, even though its p50 decreased. Prioritize wet rendering during water entry and the finite film update before expanding the active body count or switching defaults.

[Five additional 720p walking pairs](../../reference/physics64/final-walk.json) on the rebuilt executable used the same 3,600-frame runs and 560-frame warmup. Paired p50, p95 and p99 changed by +0.149%, +0.028% and +0.243%, with no additional hitches over 50 ms. The p95 upper bound reached +3.229%. Five pairs are below the ten-pair minimum. Keep this result separate from the earlier sustained launch set.

**Final video verification.** Re-recorded all nine clips using the rebuilt trial and the frozen 6.3 control. [All 2,430 frame hashes](../../reference/physics64/final-media.json) matched their own earlier recordings, including all 1,710 trial frames used as sources for the preview. This checks repeatability within each version. The stone and boat differ between versions.
