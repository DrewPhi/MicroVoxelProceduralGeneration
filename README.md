# MicroVoxel Procedural Generation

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

[Fly the experimental Earth world](frontier/EARTH_68.md) with 24 preset views or a fresh seed.
Browse the [Wildlands highlights](https://drewphi.github.io/microvoxel-gallery/wild.html),
[29 matched comparisons](https://drewphi.github.io/microvoxel-gallery/wild-pairs.html)
and [84 fixed views](https://drewphi.github.io/microvoxel-gallery/wild-survey.html).

Previous galleries include the [ecology comparison](https://drewphi.github.io/microvoxel-gallery/biomes.html),
[climate samples](https://drewphi.github.io/microvoxel-gallery/climates.html)
or [84 random worlds](https://drewphi.github.io/microvoxel-gallery/atlas.html).

[Capture random landscapes and replay the same cameras](frontier/SURVEY_68.md) for visual comparisons.

## Frontier Studio 6.7 preview

Run `cd frontier && ./tools/studio.sh` to open Sandstone in the native editor. See the [Studio guide](frontier/STUDIO.md) for Codex setup, controls, draft storage and Linux packaging.

## Play Frontier

[Engine publication checklist and AI editor roadmap](frontier/PUBLICATION_CHECKLIST.md)

The Frontier game engine lives in [`frontier/`](frontier/). By default it
opens a random Eroded world with exact 6.25 cm terrain, native vegetation out
to 6 km, and regional weather. Native shading filters are off.

```sh
cd frontier
cargo build --release --locked --bin frontier
./target/release/frontier
```

Try a destructible structure with `./tools/project.sh examples/bridge.json` from `frontier/`. It uses its own world and leaves play saves alone. The [project guide](frontier/PROJECTS.md) includes the house collapse, dam breach, wind rotor and headless commands.

Use `--seed INTEGER` to revisit a world, `--rolling-terrain` for the sampled
heightfield renderer, or `--packed-terrain` for the mesh renderer.
See the [controls and launch options](frontier/VISUAL_PREVIEW.md).

## Try 6.3

After building Frontier, run `./tools/ledge_63.sh` from `frontier/` to try a
fresh quarry demonstration. Click to capture the mouse and press **Z** while
aimed at the support. Run `./tools/play_63.sh` for a persistent seed 19 river
world. The [6.3 review](frontier/REVIEW_6_3.md) covers controls, save files,
measurements and known limitations.

## Legacy engine

![A voxel mountain valley, grasslands and lake, captured at 1440p in the native mesh renderer](assets/cover.png)

An experimental Rust foundation for an Earth-like voxel world, built without a
game engine. The current default explores a geographic terrain atlas with
**6.25 cm native voxels**, connected drainage, climate-informed materials and
coherent distant terrain LOD. The launcher starts in a **2 km × 2 km valley**
with a cached local erosion and deposition prototype.

Voxel size and landscape compression are independent settings in **Esc → World**.
World Scale `10` compresses source terrain distances tenfold while keeping voxel
centimeters and player size fixed. The full atlas surrounds the inspection valley;
the new erosion refinement is currently bounded to that valley. The earlier
procedural terrain generator and real-data import remain available.

[Latest valley screenshots and capture settings](assets/valley/README.md) show
current terrain honestly: curved rivers and local detail have improved, while
river terraces, distant facets and broad material regions still need work.

The native **wgpu + winit** engine uses cached terrain patches, shared GPU buffers
and local LOD transitions. Near the player it merges exposed faces while preserving each
voxel's color. World generation, collision and picking share the same integer grid;
untouched terrain stays procedural and only edits need persistent storage.

Walk and jump through the world as a procedural voxel character, with first-person
and third-person views. Press **Esc** to tune terrain detail, native render radius,
cache size and haze while watching frame times. A starting point for exploring terrain, biomes, lighting,
sky and future simulation.

[Developer guide](guide_for_devs.md) · [Project notes](agent_context/README.md) · [MIT license](LICENSE)

The native preview includes selectable mesh and experimental voxel ray-casting
terrain backends (`--renderer mesh|ray`, or the Esc menu), with shared procedural
world data and player collision. See [the developer guide](guide_for_devs.md) for
build instructions and reproducible renderer comparisons.
