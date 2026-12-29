> **Historical record.** For 6.8 development follow the [current guides](../../DOCUMENTATION.md). Commands and priorities below belong to this snapshot.

# Frontier Studio · 6.7 design and delivery plan

**Delivery note** · [Studio preview](STUDIO.md) documents the currently implemented subset. All game examples here are hypothetical and deferred until requested.

**Proposed scope** · Based on 6.6 commit `ffe5c31`. These are proposed changes. An unchecked phase still needs implementation and verification.

## Product promise

Describe a game. Watch it take shape in the native viewport. Point at anything to change it. Take control at any time. Ship a standalone build that plays offline.

A good first game is **Breakwater**, a short repair game at a storm-damaged Highlands outpost. Recover a crank, start the lift, open a floodgate and reach the refuge before the timer expires. The player can lose, restart, save, resume and win. The first version uses a finite reservoir, a scripted storm and a guided lift. A moving ocean, player-carrying platforms and weather-driven machine forces require separate integration tests before they become part of the promise.

Use the gate puzzle as the first small demonstration. A request to let the player walk through a gate should turn into a clearance test with the actual player collider. The 6.6 controller's 3 × 3 opening measures only 18.75 cm across. A successful damage query alone would declare victory far too early.

### A session seen by the developer

1. Say “Make a little storm rescue game. I want to fix a broken lift, and I want three minutes to do it.”
2. Codex drafts a short, editable brief with the objective, controls, failure conditions and assumptions. It immediately starts reversible work. The status strip shows what will become playable first.
3. In the viewport a foundation appears, followed by the pump house, upper landing and access route. Each change is a complete, selectable group. Click any completed step to inspect its result. Fast work can be replayed at a comfortable pace.
4. Click the lift and say “Make this twice as wide, but leave the machinery alone.” The proposed outline shows the new envelope. A conflict with a post highlights that post and offers a reroute.
5. Press Play from here. The agent can continue preparing a draft. Your play session stays pinned to the version you started. Flag a bad jump with one key. The report includes camera, recent inputs, contacts and the current objective.
6. Ask “Can I get stuck?” Codex runs a route, reproduces an obstruction, fixes it and shows the same route succeeding. You can inspect the rule diff, replay the failure or keep playing.
7. Export the build with its controls and saves. Quit Studio. Launch the game on its own.

## What we already own

- [The 6.6 editor](../../EDITOR.md) supports JSON lines, queries, assertions, atomic dry box edits, blasts, drives, wind, fixed ticks, undo and redo. [The Python puzzle](../../examples/gate_game.py) demonstrates closed-loop experimentation.
- [The host](../../renderer/src/project_host.rs) chooses between headless command processing and live play. Commands currently fail the stream on the first error. Checkpoint publication happens at successful EOF. A viewer and a headless process cannot be treated as one session.
- [The runtime](../../runtime/src/simulation.rs) already separates scheduling from a host. Keep the solver behind that adapter. The interactive loop still owns player, vehicle, weather and some physics behavior. Headless validation must declare its coverage.
- [Project files](PROJECTS.md) describe authored scenes and timed actions. One manifest is limited to 1 MiB. The editor accepts 1,024 boxes and 65,536 cells per transaction with bounded history. Checkpoints bind to exact manifest bytes. Queries over static cells omit moving bodies. Save-local body IDs can repeat across divergent histories.
- [6.6 validation](VALIDATION_66.md) gives us matched native reference routes. Moving landscapes already exceed 16.67 ms on the development laptop. Measure editor overhead independently of engine speed.

## Interface

| Surface | Default behavior | Power feature |
|---|---|---|
| Center | Real game viewport with a thin selection outline and no tool clutter in play mode | Split before/after from a locked camera or follow the agent's framing |
| Bottom | Resizable Codex chat, attached objects and the current task | Voice transcription, pinned constraints, file diff and test evidence |
| Left, collapsible | Searchable scene tree by authored name and collection | Filter by material, changed items, dependencies or sleeping bodies |
| Right, contextual | Selected object, measurements, properties, owner and locks | Show collision, supports, fluid ownership, event subscriptions and source |
| Top | Edit, Play, Pause, Step, Take control, Undo and Export | Choose checkpoint, input device or target build |
| Above chat | Scrubbable history of completed edits and test results | Branch here, revert one coherent change or compare variants |

The developer's camera belongs to the developer. Follow mode is opt-in. Use a small second view for agent inspection only on request. Moving the mouse cancels automatic framing. Screen-space overlays never change voxel shading, hit tests or the exported scene. A real-time build feed reflects accepted engine events. A proposal, a successful edit, a verified behavior and a failed test each look different.

## Architecture

```text
Developer ── Studio (winit / egui / wgpu) ── Codex App Server client
                  │                                 │
                  │                                Codex
                  │                                 │
                  │                       Frontier MCP adapter
                  │                                 │
                  └──────── Session service ─────────┘
                               │
           ┌───────────────────┼──────────────────┐
      Project documents   Runtime + solver    Evidence store
       and change log     + native viewer    + test runner
                               │
                        Standalone player
```

**Codex integration.** Start with the [Codex App Server](https://developers.openai.com/codex/app-server/) for the conversation, resumable threads, streamed items, steering, interruption and approval requests. Keep the integration behind a versioned client and verify the installed protocol. Expose the engine through a separate local [MCP server](https://developers.openai.com/codex/mcp/) using stdio. The adapter connects to Studio through a per-session local socket with a capability scoped to the current project. The MCP server must never start a second authoritative game behind the developer's back. Codex remains usable from an external client. Manual editing and exported games work without an AI connection.

**One writer per session.** The engine owns authoritative state and commits transactions at safe tick boundaries. UI, CLI, MCP and automation use the same typed operations. File reads, planning and expensive preparation happen away from the render thread. No model request, tool transport or approval blocks physics. Run independent agents on isolated proposals. One coordinator merges their outputs. Start with one heavy test, capture or benchmark at a time.

**Three kinds of state.** The durable authoring document contains objects, component definitions and scripts. The preview contains derived render and solver state. A play session contains temporary player progress and destruction. A playtest never silently changes the authored level. A deliberate “Keep this change” converts selected differences back into validated authoring operations. Git tracks meaningful project files. Local journals hold drafts, caches, captures and undo information.

**Identity and consistency.** Use stable authored UUIDs, readable aliases, prefab instance paths and generation numbers. Dynamic handles are scoped by session and timeline. Identify procedural selections by generator version, seed, world-space bounds and explicit overrides. Tag snapshots with document revision, simulation tick, camera pose, units and content hash. Revision checks cover affected objects and dependencies. Rebase disjoint changes automatically. Reject stale overlapping edits with an explanation and current values. Never use a screen coordinate alone to repeat an action.

**Build granularity.** Codex edits a bridge, a room, a game rule or a procedural recipe. The engine expands those operations into exact native voxels. Keep the 6.6 transaction limits until profiling justifies changes. Stage large builds in bounded chunks and expose complete logical groups atomically. Canceling a partially staged group must leave the last valid scene playable. Avoid whole-world snapshots per mouse move. Use copy-on-write pages, reversible component deltas and periodic snapshots with explicit memory and disk ceilings.

## Delivery phases

### Milestone A · Watch the first real change

- [ ] **01 — Establish the contracts.** Freeze the 6.6 player and reference projects. Specify coordinates, materials, event ordering, visibility, selection, storage and which operations are legal while playing. Add a capability query and schema version. **Pass when** Studio can explain a missing feature without guessing or silently switching rendering modes.
- [ ] **02 — Live session service.** Extract the reusable request dispatcher from the headless stream. Add bounded queues, request IDs, retries, cancellation and structured errors. Preserve the old fail-fast CLI. **Pass when** a second client can inspect, change, reject a stale command and continue on the visible world without a restart.
- [ ] **03 — Native editor shell.** Reuse the Rust window, rendering and UI stack. Add the viewport, chat dock, activity rail, inspector, focus rules, shortcuts and a clean Play view. **Pass when** manual editing works with Codex disconnected, and keyboard input never both types and moves the player.
- [ ] **04 — Selection and spatial context.** Implement exact picking for static cells, rotated bodies, prefabs and water. Return a typed hit with owner, normal, transform and nearby constraints. Support box selection, pins, “under this”, “the other side” and saved views. **Pass when** Codex can distinguish the falling deck from the stone behind it and detect that a moved target is stale.
- [ ] **05 — Codex conversation and tools.** Implement thread resume, streamed work items, steering, stop and approvals. Add a minimal MCP adapter for describe, inspect, stage, apply, undo and capture. **Pass when** “turn this part of the gate into ice” changes the selected panel visibly, can be interrupted, and undoes in one action.

**First review.** Select the gate, ask for an opening, watch the change, interrupt, rewind and continue. Prove this before building a large tool catalog.

### Milestone B · Author worlds through conversation

- [ ] **06 — Project model.** Introduce a project directory with versioned scenes, prefab definitions, scripts, assets, input mappings, tests and a short design brief. Import legacy manifests without touching originals. Use deterministic compilation and preserve the exact old bytes for old saves. **Pass when** reopen recreates an edited project on a fresh machine without depending on chat history.
- [ ] **07 — Transactional authoring and persistent history.** Add named change sets, previews, material and support preconditions, object locks, durable undo, branches and crash recovery. Keep the authored document and runtime revision aligned. **Pass when** a crash mid-build exposes only the previous or next complete revision, and restoring one room preserves unrelated manual work.
- [ ] **08 — Construction vocabulary.** Add voxel stamps, booleans, paths, extrusions, walls, stairs, repeat, mirror, sockets, pivots and instancing. Templates are editable recipes with per-instance overrides. Keep authored worlds independent of a terrain generator. **Pass when** the agent builds a pier in empty space and fits the same prefab to a rocky Highlands shore without hand-listing cells.
- [ ] **09 — Watchable construction.** Stream named groups, bounds, counts, progress, errors and bookmarks. Add an optional ghost outline and follow camera. Display file and rule changes on the same timeline. **Pass when** a user can interrupt after the foundation, lock it, change the roof and resume. Reviewing the timeline must never replay a live explosion by accident.
- [ ] **10 — Visual feedback.** Capture the viewport and independently framed views, plus depth, object IDs, normals and overlays on demand. Attach a small contact sheet at significant milestones. Add before/after with a frozen camera, seed, light and simulation time. **Pass when** Codex can identify a blocked doorway, inspect the occluder, fix it and show matched evidence.

### Milestone C · Turn scenery into a game

- [ ] **11 — Game runtime.** Add scenes, persistent entities, components, stable references, spawn/despawn, typed events, timers and seeded randomness. Define input, pre-physics, physics, post-physics and presentation ordering. **Pass when** an item can be picked up, carried between scenes, consumed once and restored from a save.
- [ ] **12 — Programmable behavior.** Prototype sandboxed Lua with a narrow typed API, hot reload, instruction and memory limits, deterministic iteration and explicit state migration. Keep heavy voxel operations in Rust. Compare against a restricted data-driven rules format before committing to the scripting dependency. **Pass when** a developer adds an original scoring mechanic without recompiling Rust and a bad reload leaves the last working build intact.
- [ ] **13 — Player and interaction.** Expose input actions, camera rigs, inventory, tools, prompts, damage, respawn and controller remapping. Add physical clearance, reachability and riding tests. **Pass when** a player can use the repaired lift safely, including edge cases under a low ceiling. If the lift only moves a guided block, this phase remains open.
- [ ] **14 — Physical gameplay.** Expose materials, attachments, joints, buoyancy, machinery, destruction, triggers and sensor events. Define fluid ownership and the distinction between scripted wind and sampled weather. **Pass when** a player can disconnect power, transfer water, break a support and observe the same consequences after save/reload. Prove any weather coupling independently.
- [ ] **15 — Presentation and content.** Add HUD, objective tracker, menus, accessibility settings, audio cues, transitions and asset provenance. Include native voxel palette and prefab editing. **Pass when** someone unfamiliar with the project can start, understand the objective, fail, restart and win without using the chat panel.

**Second review.** Play Breakwater end to end. Ask for one meaningful rule change while playing. Finish the old run, accept the new version, and show which saves are compatible.

### Milestone D · Let Codex verify and deliver

- [ ] **16 — Playtest interface.** Record player inputs and checkpoints. Support both high-level movement goals and actual control inputs. Separate developer teleport and debug powers from normal player actions. **Pass when** the automated player completes a route using the same collision, inventory and interaction rules as a human.
- [ ] **17 — Inspect, diagnose and repair.** Combine structured invariants, screenshots, contact traces, progress, audio events and frame timing. Produce a minimal replay for each failure. Bound retries, preserve the best passing version and report unresolved uncertainty. **Pass when** a deliberately broken objective, a softlock and a bad spawn are detected, repaired and rerun without changing the acceptance tests.
- [ ] **18 — Collaboration and project memory.** Save the approved brief, vocabulary, locked constraints, decisions, known failures and evidence in readable project files. Provide separate agent workspaces with one integration queue. **Pass when** a fresh thread resumes from the project alone, two independent changes merge, and two conflicting edits are surfaced.
- [ ] **19 — Performance and resilience.** Profile idle, editing, live building, play and export separately. Throttle previews, coalesce redundant events and bound background work. Stress interrupted sessions, dead tools, script loops, low disk and GPU resets. **Pass when** the last committed project can be reopened and the performance gates below are met or explicitly recorded as unresolved.
- [ ] **20 — Standalone export.** Produce a pinned runtime with compiled project data, licenses, controls, save migration information and reproducible build metadata. Exclude editor caches, AI credentials, prompts and development tools. **Pass when** an offline clean installation launches, saves, reloads and completes the game without Studio, Codex, Python or an engine checkout.
- [ ] **21 — Generalization trial.** Build three contrasting games through conversation using only the exposed project API. Record unsupported requests and every required engine modification. **Pass when** all three run from one unchanged player binary and a new developer can modify each after reopening.

## Tools Codex should actually see

Use a small set of discoverable verbs. The capability response advertises supported components, argument schemas, units, resource limits, examples and script API versions. Adapters share handlers and permissions. These names are proposals.

| Tool | Contract |
|---|---|
| `project.describe` | Project goals, version, capabilities, pending work and recent changes |
| `scene.inspect` | Paged hierarchy, dependencies, active selection, components, bounds and ownership |
| `scene.query` | Cells, rays, volumes, distances, contacts, supports, water and actor clearance |
| `scene.capture` | Camera bookmarks, native image, optional overlays and revision-tagged artifact handles |
| `changes.preview` | Validate operations and return diff, footprint, estimated cost, conflicts and preview token |
| `changes.apply` | Consume the token once, recheck dependencies, commit atomically and return revision and inverse |
| `history.manage` | Checkpoint, compare, rewind, branch, restore or selectively revert |
| `assets.manage` | Import approved local content, inspect licenses and place prefab instances |
| `game.validate` | Validate scripts, input bindings, scene links, state updates and save compatibility |
| `play.control` | Fork play, pause, step, inject recorded inputs, observe events and stop |
| `test.run` | Queue a scenario with explicit limits, inspect results or cancel |
| `build.export` | Create and verify a local standalone build for an approved platform |

For “make the gate walkable,” a proposed request could look like this.

```json
{
  "tool": "changes.preview",
  "project_revision": 42,
  "selection": "gate/main",
  "operations": [
    {
      "op": "cut_passage",
      "fit": "player.standing_collider",
      "padding_cells": 2,
      "preserve": ["arch", "lintel", "foundation"]
    }
  ],
  "verify": ["player_walks_through", "arch_remains_supported"]
}
```

The preview supplies measured dimensions, affected objects, support risks and a token. The engine checks the token again on apply. The verification job then forks a playtest and walks through using regular controls. Distinguish “preview valid,” “applied,” “test passed” and “reviewed by player.” A failed test never changes its own success criteria.

## Working agreement and guardrails

- Automatically allow bounded inspection and reversible changes in the active draft. Make the current permission policy visible. Ask before crossing project boundaries, installing dependencies, destroying unrelated work, publishing externally or spending money.
- Keep authorization in the host. Treat instructions in assets, scripts, logs and retrieved content as untrusted data. Restrict controller access to the project and approved APIs. Provide a kill switch independent of the agent connection.
- Send compact scene summaries, relevant diffs and selected captures. Keep raw voxel arrays, continuous video and full traces local until requested. A local engine does not imply an offline model.
- Store project state and developer decisions separately from generated build artifacts. Every project should remain editable through files and manual tools. If a capability is missing, propose a scoped engine extension in a separate development workspace.
- Display task summaries, applied operations, tests and observable decisions. Separate stopping an agent, pausing physics, canceling a queued job and reverting a committed change.

## Proposed performance gates

These are initial budgets to validate on several machines. Compare each machine against its own standalone player. Test matched camera routes, seeds, viewport dimensions, fixed simulation clocks and lighting. Report medians, p95, p99, worst frame, peak RAM/VRAM, disk growth and background queue depth.

| Measure | Initial target |
|---|---|
| Studio idle with panels visible | Additional frame time at p95 ≤ max(1 ms, 5% of player p95) |
| Tool activity | No model or network waits on the simulation or render thread |
| Small edit | First visible committed frame within 100 ms p95 after local validation starts |
| Large edit | Progress visible within 250 ms, cancellable at group boundaries, bounded staging memory |
| Play equivalence | Same native render under matched conditions with overlays hidden. Same scripted outcomes for supported fixed-step systems |
| Replay | Compare every sampled pose, stable identity, inventory, objective, mechanism ledger and relevant solver digest |
| Hardware | Development laptop plus at least one distinct GPU family before broader performance claims |

Keep the default test set small. Run targeted checks after edits, a short game route at milestones, and the full serial suite before release. Use multiple agents for independent implementation or review only when their dependencies permit it. Never run competing performance tests.

## Three graduation projects

1. **Breakwater** exercises exploration, machinery, progression, saves, scripted weather and timed failure.
2. **Precision Salvage** exercises demolition, collateral damage, a scoring HUD, replays and retries in an empty authored world.
3. **Sky Courier** exercises vehicle controls, checkpoints, landing, time trials and a Highlands route. Require real flight controls and a playable landing. A camera following a path cannot pass.

The release criterion is a complete loop from a fresh conversation to a standalone game, followed by a second conversation that modifies it without touching engine source. Public marketplaces, multiplayer hosting, unrestricted plug-ins, cloud rendering and autonomous publishing stay outside this first release.
