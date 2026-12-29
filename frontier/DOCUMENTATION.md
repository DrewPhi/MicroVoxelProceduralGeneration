# MicroVoxel 6.8 guide index

Run commands from `frontier/` on `6.8-changes`. To play from a checkout,
build with `./eval quick launcher` and run `./target/release/frontier --launcher`.
Use `./tools/play_earth.sh` for a fresh seed or `./tools/play_earth.sh --seed 44`
for a repeatable world.

## Development

| Task | Guide |
| --- | --- |
| Start work on this branch | [Agent instructions](AGENTS.md) and [engine principles](MICROVOXEL_PRINCIPLES.md) |
| Replace a renderer, solver or gameplay policy, change a save format or roll back | [Module ownership and replacement](docs/MODULES.md) |
| Run focused checks, compare builds and measure frame time | [Evaluation](EVALUATION.md) |
| Capture and replay matched camera views | [Aerial surveys](SURVEY_68.md) |
| Build and control a creature | [Creature physics and behavior](creatures/README.md), [model format](creatures/BLUEPRINTS.md), [designer](docs/CREATURE_DESIGN.md) |
| Author a project or drive the editor | [Project format](PROJECTS.md), [command protocol](EDITOR.md), [Studio preview](STUDIO.md) |

## Play and inspect

| Task | Guide |
| --- | --- |
| Choose a desktop package or start a new world | [Desktop launcher](DESKTOP_68.md) |
| Fly, explore caves, find wildlife or use a bomb | [Earth controls](EARTH_68.md) |
| Build, save, restore or investigate an impact | [Construction and checkpoints](COLLISIONS_68.md), [destruction and debris](DESTRUCTION_68.md) |
| Investigate a waterfall, wave or vessel | [Water in Earth](WATER_68.md) |

See the [module verification report](docs/MODULE_VERIFICATION.md) for the
paired flight timings and desktop comparisons from the module split.

## Earlier work

[Historical records](docs/history/README.md) include the renderer studies,
prior branch plans, superseded launch instructions and older measurements.
The `research/` and `reference/` trees include experimental notes and fixtures.
Use the current [evaluation interface](EVALUATION.md) for new evidence.
Keep dated measurements tied to the engine and settings that produced them.
