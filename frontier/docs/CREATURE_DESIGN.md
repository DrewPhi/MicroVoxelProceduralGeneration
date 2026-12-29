# Design a creature in Earth

Open the desktop launcher and choose **Wildlife → Design**. In a checkout, run the following commands from `frontier/`.

```sh
./eval quick launcher
target/release/frontier --launcher
```

You can also open a design directly. This command leaves the menu open for inspection.

```sh
FRONTIER_DESIGN_PROMPT='green newt land group 3' target/release/frontier --launcher
```

On Linux with X11, `./eval visual --desktop --design 'newt'` captures the preview window. Inspect `designer.png` in the printed folder to check the layout.

Enter `gold beetle 8 legs grass grazer herd of 4 nest breed name Amber` and press **Apply** or **Enter**. Drag the preview to orbit, use **Pause** to inspect the feet, **Push** to apply an impulse and **Vary** to sample another individual. Choose a world seed or leave it blank for a random world, then press **Go**.

The preview runs one physical animal on a level floor or in a water tank. It uses the same creature controller and 6.25 cm cells as Earth. Lighting, terrain, social behavior and the individuals that spawn in the world can differ. **Vary** changes only the preview.

## Local commands

The text box uses a small, deterministic vocabulary. It works offline. Choose a starting body once, then apply short edits. Selecting a template again starts from its original definition. **Examples** fills the text box so you can edit a command before applying it.

| Try this | Result |
| --- | --- |
| `beetle` | One jewel beetle in a fixed demo |
| `paint shell #8e41df` | Change both endpoints of the beetle's shell pigment |
| `wider 8 legs stride 3 lift 1.5 swing 0.16` | Adjust the trunk, support pattern and gait of the current walker |
| `wild group 3 burrow breed name Indigo` | Give that design an Earth population and a name |
| `solo` | Remove the population settings and return to the fixed demo |
| `green newt land group 3` | Start three breeding grazers with flexible spines |
| `red adder hunter sand pack of 3` | Start a legless predator on sand |
| `blue kingfisher flock of 5` | Start a flying group |
| `teal trout school of 6` | Start an underwater group |

- **Color** accepts red, orange, yellow, gold, green, teal, blue, purple, violet, pink, white, black, brown or `#RRGGBB`. A color alone tints the design while preserving markings. For an exact pigment use `paint`, a key listed under **Examples**, and a color.
- **Shape** accepts `wider`, `slimmer`, `longer` or `taller`. Each edit adjusts trunk radii. A walker with at least two mirrored leg pairs accepts an even count from `2 legs` to `12 legs`. Limb proportions and joint placement still have to pass the physical checks.
- **Motion** accepts `density` in kg/m³, `stride` and `lift` in cells and `swing` in seconds. Use the walking gait settings on walkers. `name` consumes the rest of the line.
- **Population** accepts `wild` for four founders or `group 1` through `group 8`. The words `herd`, `pack`, `flock` and `school` also set group size. Habitat, diet, shelter and breeding commands create a wild population automatically. `no den` and `no breeding` turn off their respective features.

The [newt](../creatures/examples/newt.json) already specifies three breeding grazers on land. A color or shape edit preserves those settings. Use `newt group 1 no breeding` for one wild founder or `newt solo` for the fixed demo. The other starting templates default to solo.

An invalid edit leaves the last preview in place. Correct or clear the text before starting the game. **Go** applies pending text first. An invalid file drop clears the current selection.

## Export, edit and resume

**Export JSON** writes a new file and displays its path. The folder is `.microvoxel/creatures/` under the first available location among `LOCALAPPDATA`, `XDG_CACHE_HOME`, `HOME` and `USERPROFILE`. Keep a copy with your project. Drop the exported or edited `.json` into the launcher to load it again. Files must be UTF-8 and at most 16 KiB.

A single model without a `wildlife` field uses its controller's fixed demo. For a population, add a top-level section to an existing [creature blueprint](../creatures/BLUEPRINTS.md). This example shows just the extra field for a walker.

```json
{
  "wildlife": {
    "habitat": "grass",
    "group": 4,
    "diet": "plants",
    "den": "nest",
    "breed": true
  }
}
```

| Controller | Habitat | Supported settings |
| --- | --- | --- |
| `walk` (also newt and adder) | `land`, `grass`, `sand`, `snow` | Defaults are `land`, `forage`, `none` and `false`. Use `grazer` for diet `plants`, `hunter` for diet `prey`, or `forage`. Dens can be `nest`, `burrow` or `none`. A legless animal requires `none` because building and digging require braced limbs. Breeding needs at least two founders. |
| `fly` | `air` | Use the default diet, den and breeding settings. The physical model needs two legs, a head, a tail and two articulated wings. |
| `swim` | `water` | Use the default diet, den and breeding settings. The physical model needs a three-link tail, two fins and no legs. |

The prompt supplies the matching air or water habitat. Specify that habitat explicitly when hand-editing a flyer or swimmer. A habitat does not change the controller. Use the [template files](../creatures/examples) to change anatomy beyond these commands.

A custom expedition adds one species alongside native wildlife. Founders need suitable ground, flight clearance or water. The camera looks for a nearby group and may open on native wildlife if it cannot find a clear view. A nest, a birth or a successful hunt depends on the group's situation. Choose a different seed or a broader habitat such as `land` if you cannot find your animals.

Hold **Q** to zoom. **F2** selects a creature, the **arrow keys** steer, **Page Up/Down** change altitude or depth, **F3** sends a walker toward the ground under the cursor and **F1** releases control. On foot use **F5** to save and **F9** to restore. Interactive expeditions autosave on exit. Reopen with the same world seed and the exact exported definition. Changing even the JSON formatting changes the expedition's save slot. The desktop launcher and a checkout normally use different working directories for saves.

## Replay a population

Point `species` at an exported wild design. Run from `frontier/`.

```sh
species="creatures/examples/newt.json"
./tools/play_earth.sh expedition --species "$species" --seed 2715813613
./eval visual --creature expedition --species "$species" --in-game --seed 2715813613
./eval visual --creature expedition --species "$species" --in-game --seed 2715813613 --film
```

Try seed `2715813613` for a clear view on sand, `44` for snow and `68` for grazing among tall flowers. The opening camera can search up to 1.8 km for a clear view of a land species. If a whole group is obscured, it tries to frame one animal. The search leaves the plants, spawn positions and population radius unchanged.

The evaluation captures a fresh world without loading or updating your interactive expedition slot. It checks the named model, active custom groups, world positions, simulation ticks and camera immersion. It fails if no custom group is active. The counts describe the loaded territories at capture time. They do not measure how many animals were visible on screen.

The still, report and optional six-second video go to `output/engine/eval/species-earth-2715813613/`. Reusing that seed replaces the same capture files. Omit `--seed` for the default seed 68 and `species-earth/`. To inspect only the physical model, use `./eval visual --model "$species" --in-game`.

## Shelters and families

Expedition walkers can change the terrain themselves. Building a shelter requires legs. A legless animal can breed when its trunk has dry ground contact. A nesting animal moves six nearby natural leaves or flowers into a small ring on supported, empty cells. A burrower digs a shallow scrape with twelve reachable strokes. The longer tunnel demonstration remains a separate activity. On Earth, the game estimates sand and snow habitat from elevation, rainfall and temperature because the native terrain stores both as stone. Digging into this stone requires a dry dune surface. Existing player edits are protected.

Animals pause work when threatened, injured or under player control. The group can abandon a blocked site and try elsewhere. Completed strokes persist with the terrain, including partial shelters. Each group can make up to 96 strokes. Background time advances the family clock, but each terrain change still needs a fresh physical check.

Breeding requires two healthy nearby founders of the same species. Grazers need a feeding event and hunters need a catch for each birth. Foragers need local cover or a shelter. If the design specifies a shelter, it must be intact near the pair. Either partner can supply access to the resource. Once the territory clock reaches 20 seconds, a qualifying pair can start a 45–60 second wait. Delivery needs a dry standing position clear of terrain, the walking player, the family and other live groups. If all positions are blocked, the pair can wait through a save and reload. The group waits at least 60 seconds after a birth before starting again.

Each group can add two independently seeded, full-size animals. Their parents and identities survive saving and loading. Growth, inherited traits and breeding by offspring are outside this model. Wildlife reports list cumulative `births`, `dig_cuts` and `nest_cells` for each active group.
