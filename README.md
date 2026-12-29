# MicroVoxel · Earth 6.8

Explore a procedural, editable world built from 6.25 cm voxels.
[Download the desktop preview](https://github.com/DrewPhi/MicroVoxelProceduralGeneration/releases/latest)
or [browse the gallery](https://drewphi.github.io/microvoxel-gallery/).
The [desktop guide](frontier/DESKTOP_68.md) covers platform support, controls and saves.

## Run from source

Use the Rust toolchain pinned in [frontier/](frontier/). For Linux development
dependencies see [Evaluation](frontier/EVALUATION.md).

```sh
cd frontier
./eval quick launcher
./target/release/frontier --launcher
```

To start directly in a random world, use `./tools/play_earth.sh` from
`frontier/`. Add `--seed 44` to repeat a world. Try [flying](frontier/EARTH_68.md#sr-71-terrain-survey),
[construction and destruction](frontier/COLLISIONS_68.md) or
[watercraft](frontier/WATER_68.md). Local Earth play uses Adaptive sampling
and integrated meadow filtering by default.

## Working on the engine

Start with the [current guides](frontier/DOCUMENTATION.md),
[agent instructions](AGENTS.md) and [module ownership](frontier/docs/MODULES.md).
The active workspace is `frontier/`. Older engines and [historical studies](frontier/docs/history/README.md)
remain available for comparison.

## Creature physics · 6.8

[Watch the creature studies](https://drewphi.github.io/microvoxel-gallery/creatures/physics/)
or [compare five recoveries side by side](https://drewphi.github.io/microvoxel-gallery/creatures/?recovery).
In the [desktop preview](https://github.com/DrewPhi/MicroVoxelProceduralGeneration/releases/latest),
choose **Wildlife**, pick a scene and press **Go**. Click inside the game,
press **F2** to select an animal and use the arrow keys to steer.

The [Rust framework](frontier/creatures/README.md) drives voxel bodies at
240 Hz from contacts and motor targets. [Make a creature from JSON](frontier/creatures/BLUEPRINTS.md)
and drop the file into the launcher to try it in Earth.

## Aerial survey · 6.8

[Fly the Earth world](frontier/EARTH_68.md) with a preset view or a fresh seed.
Browse the [Wildlands highlights](https://drewphi.github.io/microvoxel-gallery/wild.html),
[29 matched comparisons](https://drewphi.github.io/microvoxel-gallery/wild-pairs.html)
and [84 fixed views](https://drewphi.github.io/microvoxel-gallery/wild-survey.html).

Previous galleries include the [ecology comparison](https://drewphi.github.io/microvoxel-gallery/biomes.html),
[climate samples](https://drewphi.github.io/microvoxel-gallery/climates.html)
or [84 random worlds](https://drewphi.github.io/microvoxel-gallery/atlas.html).

[Capture random landscapes and replay the same cameras](frontier/SURVEY_68.md) for visual comparisons.

[License](LICENSE)
