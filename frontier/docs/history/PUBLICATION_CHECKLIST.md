> **Historical record.** For 6.8 development follow the [current guides](../../DOCUMENTATION.md). Commands and priorities below belong to this snapshot.

# MicroVoxel publication checklist

**Current milestone — prove the mechanics in normal play.** The [6.4 qualification report](STATUS_6_4.md) keeps the trial opt-in. This checklist proposes the next release decisions. It does not promote a build, close the [6.4 plan](PLAN_6_4.md), or assign a release date.

| Decision | Required evidence |
| --- | --- |
| Start the AI editor | Gates 1–3 pass. A developer can build and exercise mechanics through the engine API. |
| Start the first game | Gate 4 passes. A developer and an agent can independently create, change and debug a small project. |
| Invite outside developers | Gate 5 passes. The first game runs as a separate project and a clean installation can reproduce it. |
| Publish the engine | Gate 6 passes for every advertised platform. Tag the exact reviewed build. |

Work in order. During mechanics work, expose ordinary engine commands, IDs, events and diagnostics as needed. Defer MCP, model integration, chat and editor UI until the mechanics pass. Keep rendering and simulation usable without an AI account.

For each completed item, link the build and shortest useful evidence beside the box. Record any exceptions with an owner and user-visible limitation. A partial result stays open. Use focused checks during development and repeat the full matrix for release candidates.

## Current engineering work

[Phase 1 measurements](MECHANICS.md#continuous-play-and-destruction) include two six-tree recut runs with all large pieces asleep, the [walking demonstration](../../reference/physics64/walking-trees.mp4), a one-minute no-reset route, and a populated save. The [mining trial](MECHANICS.md#contact-measurements-at-95b3294) covers a 10 m tunnel with automated aim. The controls are in [Play](MECHANICS.md#play).

[Playable project examples and commands](PROJECTS.md) cover part placement, loading, failure, a finite channel and a driven hinge. [Measurements and remaining limits](PROJECTS.md#qualification) cover movement, repeat cuts, checkpoints and rendering on the reference laptop. These are partial results for Gates 1–3. The original input-library crash, sustained mixed play, frame times during motion and the complete external project API remain open.

## Evidence already in hand

- [x] [Mass destruction, waterfall repair and river rendering](MECHANICS.md#mass-destruction-and-river-rendering) include a 341,139-cell quarry release, simultaneous trunk blasts and four matching native images. Large recut stalls, delayed timber motion and the moving frame target remain open.

- [x] [Recorded three- and six-tree falls](../../reference/physics64/grove.mp4) at normal speed. [Measurements and launcher](PHYSICS_6_4.md) at `44e1ff1` cover fixed cameras on a Radeon 760M at native 720p and 6 km. The six-tree take averaged 60.1 FPS with one 41.88 ms frame.
- [x] [Documented 6.4 qualification and outstanding work](STATUS_6_4.md), including save reload, water transport, mixed play and the limits of the performance evidence.

The first result proves that trees can fall while the renderer keeps up in those views. The newer moving tests above measure camera motion separately. Prolonged destruction and cross-platform performance still need evidence.

## Gate 1 — Make destruction predictable and fun

- [ ] Define material properties, units and defaults for mass, friction, compression, tension, shear and fracture. Let object shape, joints and grain affect failure. Use the same definitions for generated and player-built objects.
- [ ] Demonstrate a loaded bridge, a cantilever, a cut tree and an undermined stone ledge. Remove supports in different orders. Show which bonds failed and why. An intact support carries weight, a severed part falls, and a blocked pivot cannot generate energy.
- [ ] Mine a walkable tunnel with ordinary player input. Record tunnel dimensions, time, swing count and tool failures. A sound pick survives routine use, a weak design can fail under load, and every ejected chip comes from removed voxels. Get player approval for pace and feel.
- [ ] Fell one, three and six trees while walking, turning and continuing to cut. Track cut-to-motion delay, trunk tilt, settling and simulation time alongside frame time. Re-cut a fallen trunk and reload it.
- [ ] Scale up to a collapsing building, a vehicle impact and repeated demolition in the same area. Check penetration, tunneling, runaway energy, unsupported pieces, sleeping and waking. Verify that looking away does not change structural outcomes.
- [ ] Resolve or explicitly qualify overload behavior. In 6.4, dense timber splinters can skip detached-body collisions and background work can lag. Protect player, tool, structural and vehicle contacts, expose the backlog and verify that it drains.

**Pass when** the player can predict, observe and reuse the result of a collapse. Instant mountain removal and parity with another game are outside this release gate.

## Gate 2 — Make the world work as one simulation

- [ ] Walk, crouch, swim, climb out, carry, place, join and detach objects. Verify clearance, input response and camera behavior around moving bodies and debris.
- [ ] Build a raft and a hollow hull from ordinary materials. Test floating, loading, flooding, capsizing, recovery and sinking. Verify that waves, wakes, drag and wind affect custom objects as well as built-in vehicles.
- [ ] Compare a finite pond with a source-fed river. Breach a dam, divert flow, travel away and return. Account for stored, supplied and escaped water. Inspect wave and waterfall continuity from the shore to the full view distance.
- [ ] Finish the uninterrupted [6.4 integration route](PLAN_6_4.md) and player review. Exercise mining, throws, hull damage, river travel, storm handling and aircraft interaction without resetting actors between stages. Record any legacy paths still required.
- [ ] Reproduce or bound the reported startup crash with protected copies of persistent waterfall saves. Exercise interrupted writes, damaged saves and migration. Recover the last valid checkpoint without silently discarding edits.
- [ ] Save during fracture, flooding and vehicle motion. Reload and compare identities, poses, inventory, terrain, water and pending work. Repeat after leaving the area and after a long session.

**Pass when** one persistent world supports the sequence without a reset, lost state or a reproducible crash. Decide explicitly whether fire, thermal simulation, erosion or multiplayer are needed by the first game before expanding scope.

## Gate 3 — Prove performance and separate the game API

- [ ] Preserve 6.25 cm native voxels, 6 km visibility, native resolution, no mesh conversion, no LOD and no footprint merging. Run the [unfiltered native visual check](PRIMARY_VISUAL_CHECK.md), then inspect moving views, caves, snow, riverbed boundaries, water squares and fresh cuts. Compare cached and full redraws.
- [ ] Pin a baseline and repeat the same input routes in release builds. Cover cold start, walking, turning, flight, destruction and a populated save. Record CPU, GPU, driver, resolution, seed, build, frame p50/p95/p99/max, input latency, simulation debt, memory and disk growth. Record video separately from timing.
- [ ] Agree on supported tiers before scoring. Proposed starting target for ordinary play on the reference laptop at native 720p is p95 at or below 20 ms, p99 at or below 33.3 ms, no recurrent 50 ms stalls and no growing simulation backlog. Report stress limits separately. Repeat at native 1080p on a discrete GPU and a second GPU vendor. Retain the original 6.4 comparison criteria for its sign-off.
- [ ] Give the runtime ownership of world state, simulation time and entity lifetimes. Run a headless scene and a rendered scene through the same game commands. Compare resulting edits, bodies and events.
- [ ] Expose stable entity IDs, units, coordinates, material and component schemas, queries, events, input actions, audio, camera, save/load and project configuration. Define versioning and useful errors for invalid commands.
- [ ] Create a small external fixture project containing a tool, a jointed object and a custom rule. Load, run, inspect, undo and replay it without editing renderer internals or adding special cases for the fixture.

**Pass when** the core mechanics, moving-camera budgets and external fixture pass together. Only then start the AI tooling.

## Gate 4 — Build an AI-native development environment

**Design principle.** A manual editor action, a script and an agent call should use the same validated engine operation. Keep the project portable. Treat MCP as one adapter to that API so Codex and other clients can use it.

- [ ] Let a fresh agent discover the project, engine version, capabilities, component types, units, examples and selected objects. Return scoped summaries and stable references for large assets or voxel regions.
- [ ] Provide a headless command interface and a local MCP server. Support project and scene queries, ray picks, object creation, material and joint edits, script changes, play, pause, fixed stepping, input replay, captures, profiling and packaging.
- [ ] Return structured results with affected IDs, validation errors, proposed changes, actual outcomes and evidence paths. Supply screenshots, collision traces and stress overlays on demand. Bound output size and long-running jobs.
- [ ] Preview multi-step edits on a checkpoint. Show project and scene diffs, validate against the current revision, apply atomically, cancel, undo and redo. A stale agent edit cannot overwrite a simultaneous manual edit.
- [ ] Scope tools to the open project. Separate inspection, edits, code execution, network access and publication. Keep credentials out of project files and logs. Require explicit approval for destructive or external operations. Treat imported content as untrusted data.
- [ ] Build a central playable viewport, left scene hierarchy and asset browser, right property and material inspector, and a collapsible bottom dock with Codex chat, logs, profiler and history. Include a voxel brush, joint editing, selection, play/pause/step and a clear choice to keep or discard play-mode changes.
- [ ] In chat, attach the current selection, camera, diagnostic or screenshot. Show the plan, live operations, cancel control, before/after preview and a single undoable change. Restore context after reopening the project. Keep manual editing available if the assistant disconnects.
- [ ] Demonstrate the same project from the GUI and a second compatible client. Disconnect midway through an edit, resume safely and verify that retrying does not duplicate objects.

### Acceptance task for the editor

Start with an empty project and give the assistant this request.

> Build a wooden footbridge across this river. Let me walk across it, remove the middle support, and watch what breaks. Put a boat downstream so I can collect the debris.

- [ ] The agent inspects the river, proposes a design, builds it from ordinary components and runs a crossing and collapse test. It shows a real capture, measured frame times and any failed checks.
- [ ] The developer selects a beam and asks, “Why did this break? Make it stronger without changing its material.” The agent cites the observed load and failure, previews a geometry change and reruns the same test.
- [ ] Undo restores the previous bridge. A saved project reopens and plays with the assistant offline. No engine source edits or scripted collapse are needed.

## Gate 5 — Build the first game privately

**Proposed first game — a river survival sandbox.** Confirm the game concept at this gate. A small complete loop will reveal missing engine features faster than a catalog of disconnected demos.

- [ ] Define the player goal, failure condition, recovery and a 15–30 minute first session. Suggested loop: harvest timber, mine stone, build a crossing, survive a storm and salvage a damaged structure.
- [ ] Implement the game in its own project using the public API and editor. Put reusable fixes in the engine and game-specific rules in the project.
- [ ] Ship a playable build with onboarding, remappable controls, readable UI, audio settings, pause, save slots, restart and a clear ending. Run it without the editor or an AI connection.
- [ ] Have an unfamiliar player complete the loop on a clean machine. Have another developer change a rule and export a new build from the documented workflow. Track blockers and fix the recurring ones.

## Gate 6 — Publish a reproducible release

- [ ] Declare supported operating systems, GPU backends, minimum hardware, known limits and compatibility policy for projects, saves, plugins and agent tools.
- [ ] Build and install from a clean checkout on each advertised platform. Verify packaged assets, offline play, updates, rollback, crash reporting choices and save recovery.
- [ ] Publish a quickstart, starter project, API and MCP examples, editor walkthrough, migration guide, troubleshooting notes and instructions for reporting a reproducible bug.
- [ ] Audit dependency and asset licenses, attribution, bundled files, assistant data flows and opt-in telemetry. Exclude private saves, credentials, caches and scratch recordings.
- [ ] Run final visual, performance, persistence and editor checks on the candidate. Resolve release-blocking crashes, data loss and permission failures. Attach the exact results and remaining limitations.
- [ ] Obtain maintainer approval for the release commit, tag, binaries, checksums, release notes, sample game and support channel. Keep a tested rollback build.

**Release decision record** — fill in at each milestone.

| Gate | Commit | Evidence | Remaining limitations | Reviewer and decision |
| --- | --- | --- | --- | --- |
| 1 · Destruction | | | | |
| 2 · World integration | | | | |
| 3 · Runtime and performance | | | | |
| 4 · AI editor | | | | |
| 5 · First game | | | | |
| 6 · Publication | | | | |
