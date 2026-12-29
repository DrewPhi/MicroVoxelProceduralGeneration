> **Historical record.** For 6.8 development follow the [current guides](../../DOCUMENTATION.md). Commands and priorities below belong to this snapshot.

# Play MicroVoxel 6.5

From `frontier/`, build once and launch one profile.

```sh
cargo build --release --locked --bin frontier
./tools/play_65.sh
```

The river starts with the pickaxe and quarry saw. Hold **Z** to cut rock. Use **F** to toggle walking. For the shared simulation with the rowboat and DA62, run `./tools/play_65.sh world`. Use **V** to board the boat and **F7** near the aircraft. **F5** saves and **F9** restores.

The profiles use separate files under `output/play65/`. Old save directories are untouched by default. To try an older session, copy the file first and set `FRONTIER_WORLD_SAVE` for river or `FRONTIER_SHARED_SAVE` for world to the copy. Mixed-material bodies can require a newer reader.

The launcher pins native 6.25 cm voxels, 6 km rays and full resolution. Use `--help` for display size, weather, pose and reporting options. Renderer experiments stay accessible in `./run.sh`. See the [bounded terrain example](PROJECTS.md) and [architecture checklist](PLAN_6_5.md).


## Procedural cliff caves

Run `./tools/play_65.sh karst` to start in free flight facing a cave in the seed 19 mountains. Click to capture the mouse. Fly forward with **W** and look up under the overhang. Turn around inside for a view back across the valley. Press **F** to try walking once near the floor.

This preview uses `output/play65/karst-19.bin`. The river and DA62 profiles continue to use their original terrain. See [the generator and measurements](KARST.md).
