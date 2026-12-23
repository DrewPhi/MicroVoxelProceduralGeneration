# Programmatic project control

Run an existing project without a window, check its behavior and open the resulting scene in the game. Each project uses the native voxel field and the same structural handoff, rigid solver, channel and mechanism ticks used by the live project host. Keep the project JSON alongside the checkpoint. The loader verifies the exact original manifest bytes.

```bash
./tools/project.sh examples/highlands.json --commands examples/highlands-edit.jsonl --checkpoint output/gate.bin
./tools/project.sh examples/highlands.json --restore output/gate.bin
```

The [gate example](examples/highlands-edit.jsonl) turns a small wooden panel into ice. At tick 180 the scheduled removal detects the replacement. The script checks that 990 of 1,008 original cells still match, rewinds both the simulation and the edit, then reapplies the edit at tick zero. The preview starts with that new panel.

Use `-` for stdin. Each nonblank line carries one JSON object. Read one flushed JSON response on stdout before sending the next command. Routine engine diagnostics go to stderr. A failed command returns `ok:false`, the input line number, error, current tick and version, then exits nonzero. A successful EOF publishes the optional checkpoint. If a command or assertion fails, the previous checkpoint stays intact. The protocol accepts data only and has no command for arbitrary file or shell access.

```bash
./tools/project.sh examples/highlands.json --commands - --restore output/gate.bin --checkpoint output/demolition.bin <<'JSONL'
{"op":"query","query":{"op":"scene"}}
{"op":"blast","at":[0,8,0],"radius":3,"impulse_ns":10,"if_version":0}
{"op":"step","ticks":20}
{"op":"motion","start":0}
{"op":"describe"}
JSONL
```

## A game outside the engine

The [Python gate game](examples/gate_game.py) uses only the standard library. It raycasts into the Highlands gate, tries successively larger charges and rewinds each failed attempt. It scores the first clean opening by how much of the original gate survives. Change the puzzle in Python without recompiling the engine.

```bash
python3 examples/gate_game.py --checkpoint output/shot.bin
./tools/project.sh examples/highlands.json --restore output/shot.bin
```

Copy the script and project to a game directory and use `--engine /path/to/frontier --project /path/to/highlands.json` to run them from another directory.

## Control a mechanism

[The lift script](examples/lift-controls.jsonl) disconnects the motor, raises the wind to 24 m/s, verifies the wind before and after a rewind and lets the installation run for two seconds. Open the checkpoint to continue with the same controls.

```bash
./tools/project.sh examples/mechanical.json --commands examples/lift-controls.jsonl --checkpoint output/wind.bin
./tools/project.sh examples/mechanical.json --restore output/wind.bin
```

## Commands

Successful responses include `ok`, the number of completed 60 Hz ticks in `tick`, editor `version`, available `undo` and `redo` counts and a `result`. The version starts at zero for each command stream. Every successful mutation increments it, even an undo. Pass the version last observed as `if_version` to prevent a stale transaction, blast, drive or wind change. The clock can move backward through undo.

| Command | Input and result |
| --- | --- |
| `describe` | Returns project state including pending action count, active mechanisms where present, water balance, terrain and fluid edit counts, falling and resting body totals and a digest of rigid and mining state. |
| `query` | Put one [scene query](examples/queries.json) in `query`. Static cell and ray queries exclude moving bodies. |
| `assert_cell` | Check a local cell at `at` against `material`. |
| `assert_query` | Run `query`, select a JSON Pointer within its result and compare with `equals`. Missing paths fail. Use `"pointer":""` for the entire result. |
| `motion` | Page through up to 64 moving or sleeping bodies from optional zero-based `start`. Positions are world meters. Save-local `body_id` labels follow each surviving rigid body across editor checkpoints. A rewind followed by a new branch can reuse discarded labels. Keep labels scoped to one timeline. |
| `transaction` | Submit `edits` containing nonoverlapping boxes. Each has local minimum cell `at`, positive extents `size`, original material `expect` and replacement `material`. The editor checks every box against the original state before writing, then resolves support at cuts. The result includes the number written and a sample of releases. |
| `blast` | Apply a radial charge at project-local cell `at` with `radius` in cells and `impulse_ns` in N·s. The structural solver checks remaining supports. Inspect the result for released volumes, then step for motion. |
| `drive` | Give a `shaft` ID, target `speed_rad_s`, torque limit `torque_nm` and power limit `power_w`. Matching the [project bounds](PROJECTS.md#build-a-powered-lift) is required. Zero torque lets a shaft coast. |
| `wind` | Set `wind_m_s` for all installed shafts. Return the updated mechanism state. The velocity is independent of regional weather. |
| `step` | Advance by 1 to 216,000 additional `ticks`. Each tick drains pending work. Returns totals and up to 16 sampled updates. |
| `undo`, `redo` | Move by one complete transaction, blast, drive, wind or step command. Restores the native checkpoint including scheduled actions, simulation clock and bodies. New edits or steps discard future history. Saving stores the current state. Undo history is local to the editor process. |

Each line including its newline may use up to 1 MiB. A transaction may include up to 1,024 boxes totaling at most 65,536 cells, within 16,384 cells of the datum on each axis. The transaction edits static dry occupancy, with air or blocking materials as destinations. Water sources, outlets and mechanism regions are reserved. The caller handles dynamic actor clearance. The editor retains up to 32 snapshots across both history stacks within 64 MiB and caches the current state separately. It rejects any command whose starting or resulting snapshot exceeds that budget. Ordinary `--headless` runs have separate checkpoint limits and skip history.

Release reports give the number of bodies in `released_count`, native cells in `released_cells`, their mass in `released_kg` and the count of compressed terrain intervals in `released_terrain_runs`. The first 64 bodies include world-space bounds, pivot, mass and cell count in `released_sample`. A release report describes the moment of detachment. Subsequent motion is available through `motion`.

## Rust hosts

Use [frontier_runtime::editor](runtime/src/editor.rs) for typed `Command` and `Edit` values or JSONL. Start with a freshly mounted [Session](runtime/src/project.rs), the matching `World` and an implementation of `Dynamics`. Construct `Editor::new`, issue individual `execute` calls or stream with `run`, then call `finish` to publish. Rust callers can inspect errors and continue after a rejected edit. [The engine adapter](renderer/src/project_host.rs) supplies native checkpoint serialization, save-local body labels and physics. Hosts that only need fixed stepping and queries can use [simulation](runtime/src/simulation.rs) directly.

Replay uses a fixed step, explicit command order and the original seed. Compare equivalent routes on a given build. A rigid digest covers the native mining solver state. Verify authored occupancy, mechanisms and water separately with queries. The runner omits player input, the regional weather loop and vehicle controls. It does not guarantee identical floating point output across CPU architectures.
