# The native world in 6.8

`frontier_world::World` is the authority for native materials and edits.
Earth uses 6.25 cm cells. Query the volume when looking for rock, caves,
openings or player changes. A ground height cannot represent multiple
surfaces at one location. Construct the playable world with
`frontier_habitat::world` or `airfield` to include vegetation.

See the [module guide](../docs/MODULES.md) for ownership, native queries,
generator identity and bulk fluid transport. Use [Evaluation](../EVALUATION.md)
from `frontier/`. Start with `./eval quick earth` and add `flora`, `water`
or `destruction` for the systems affected by a change.

The [earlier fixture notes](../docs/history/WORLD_FIXTURES.md) describe
the canonical smoke scene, FBM and Alpine Meadow experiments.
