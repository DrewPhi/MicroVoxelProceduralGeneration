> **Historical record.** For 6.8 development follow the [current guides](../../DOCUMENTATION.md). Commands and priorities below belong to this snapshot.

# Frontier 6.6 developer preview

Build a game by supplying a project file and, optionally, a controller that
speaks JSON lines. The player and the headless host use the same executable.
Projects can start with an empty lattice or a generated world. A native cell
is 0.0625 m. Highlands retains its 6 km view and native first-hit traversal.

## Try the examples

From this directory on Linux, use Bash and a Vulkan graphics session for
live play. Headless runs require the executable's system libraries and no
graphics session. The puzzle uses Python 3 with the standard library.

```bash
./tools/project.sh examples/destruction.json
./tools/project.sh examples/mechanical.json
./tools/project.sh examples/highlands.json
./tools/play_highlands.sh random
```

The lookout loses a section of its central post after two simulation seconds. The lift
moves water and drives opposing shafts. The Highlands arch has a gate
that opens after three seconds. For a first custom game, copy a project
and script outside the installation and pass their paths to the launcher.
Use absolute paths for viewer capture and report outputs.

```bash
python3 examples/gate_game.py --checkpoint output/shot.bin
./tools/project.sh examples/highlands.json --restore output/shot.bin
./tools/project.sh examples/mechanical.json --headless 150
./tools/project.sh examples/highlands.json --commands examples/highlands-edit.jsonl
```

See [project authoring](PROJECTS.md), [the editor protocol](../../EDITOR.md)
and [Highlands play](HIGHLANDS_GAME.md). The engine treats a project as
data. Review external controller scripts before running them. A snapshot
belongs to the exact project file used to create it. Keep it with the file.

## Engineering scope

| Phase | Implementation and verification |
|---|---|
| 1. Baseline | Compare the native Highlands flight, turn, forest, water, runway, vehicle, cut and reload routes using tools/verify_highlands.sh. |
| 2. Volume interface | Volume covers samples, uniform proofs, disjoint boxes, solid boxes and intervals. Overlay supports explicit air carving and Region shares immutable sources. |
| 3. Authored worlds | The empty generator uses sparse edits and explicit anchors. It allocates no Highlands density grid or flora atlas. |
| 4. Simulation ownership | Runtime owns project scheduling, actions, components and transactions. A host supplies rigid dynamics, checkpoint encoding and presentation. |
| 5. Storage | Static and moving volumes share solid traversal and mass reduction. Moving models retain local brick and span data. Archived quarry interiors use 64 column bits per full page in staging. |
| 6. Movement | Projection epochs let translated beams reuse direction extrema. Each eye must still pass the integer slab test. New targets invalidate hit history. Crown bounds retain a weak identity after publication. |
| 7. Destruction | Authored blasts release connected native fragments and recheck support. Fracture assigns orphan foliage with an exact nearest-limb search and stable ties. |
| 8. Contacts | Deduplicate changed support columns and skip redundant fully sleeping substeps. Repeated stale contact jobs recover on the current world. |
| 9. Water and wind | Finite reservoirs, displaced volume, guided buoyancy, wind torque and pump work feed project simulation. |
| 10. Components | Material density, fixed shafts, geared coupling, guides and motors are specified in project data. |
| 11. Developer API | Rust runtime and JSON lines provide commands and inspection. A Python game scores demolition without engine changes. |
| 12. Headless | Fixed ticks with recorded inputs and reproducible checkpoint continuation are tested on the same build. |
| 13. Persistence | Whole-project checkpoints, live restore and bounded transactional undo/redo include solver state. |
| 14. Inspection | Queries, assertions, event reports, motion and rigid digests can be consumed by automated clients. |
| 15. Distribution | The archive includes an executable, launchers, examples, documentation and file checksums. Verify from an external directory with three independent projects and a two-storey collapse replay. |

## Reproduce from a source checkout

Use the workspace Rust toolchain. Run one command at a time.

```bash
./tools/check_66.sh
archive=$(./tools/package_66.sh)
./tools/verify_66.sh "$archive" --gpu
./tools/verify_highlands.sh --built
```

Omit `--gpu` for the package's headless checks. Archives target the build
platform. Do not redistribute without reviewing third-party licensing and
system requirements. The game scripts and editor are a foundation for a
later graphical editor. The renderer crate still hosts the native falling
body solver and interactive vehicles. The deterministic project runner
covers project mechanics and detached bodies, with no promise of lockstep
between different CPU architectures or live weather and input sessions.
Large excavations remain bounded by support search, fragment count, contact
work and device memory. The package makes no universal frame-rate guarantee.
