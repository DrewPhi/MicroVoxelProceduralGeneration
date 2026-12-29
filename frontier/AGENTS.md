# Working on MicroVoxel 6.8

Run commands in `frontier/`. Read the [engine principles](MICROVOXEL_PRINCIPLES.md)
for the design goals, [module guide](docs/MODULES.md) for ownership and
[Evaluation](EVALUATION.md) for available checks. The [guide index](DOCUMENTATION.md)
lists current controls and technical resources. Earlier plans and experiments
in `docs/history/`, `reference/` and `research/` are historical evidence only.

## Changing the engine

- Keep terrain, vegetation, arbitrary construction and destruction authoritative
  on the native 6.25 cm grid. Keep world generation deterministic across seeds,
  cache states and generation orders. Preserve volumetric openings and edits
  across unloading and reloading. Display optimizations must look continuous
  in motion. Never use display history for picking, collision, water or AI.
- Change the owning implementation first. For an alternative algorithm, use
  the existing contract and select it at compile time. Keep graphics and
  window dependencies out of `world`, `physics`, `habitat`, `runtime`,
  `creatures` and `renderer/src/simulation/`. Lend views through
  `scene_view::Consumer`. Earth display and capture share `earth::Backend`
  and `earth::Survey`. Avoid new copies or dynamic dispatch in hot loops.
- Preserve tick order, conservation, worker revision checks and save identity.
  A contract change includes callers, a substitution or compatibility test
  and updated documentation. Review the generator, appearance and save
  versions separately. Test restoration and the next mutation.
- Keep unrelated work separate. Where practical, commit a new implementation
  with its tests before selecting it as the default. Record how to revert
  the selection and any effects on existing saves.

## Verifying a change

1. Use only `./eval` for evaluation. Start with `./eval quick`. Select explicit
   areas from the module guide after a commit or when automatic selection
   misses a dependency. Run `./eval quick tools` for boundary and guide checks.
   Build the embedded launcher with `./eval quick launcher`. For local shader
   iteration `--shaders` writes the same executable path. Rebuild without
   that flag before timing or packaging.
2. Use `./eval visual` for appearance, fixed cameras, native hits and motion.
   Include fresh seeds for generator changes. Use `./eval perf` for timing.
   Keep GPU jobs serial and separate capture from timing. For a desktop
   comparison, preserve the old binary and pass `--sampling default` and
   `--baseline`. Report hardware, resolution, route, quality, frame-time
   percentiles and limitations. Distinguish measurements from predictions.
3. Reserve `./eval regression` and `./eval release` for major milestones.
   Skip standalone benchmark scripts, alternate evaluation pipelines and
   full workspace suites during routine development. Check free space before
   films or builds. Reuse `target/` and keep generated files out of Git.
4. Update the relevant guide when a command, default, owner or contract
   changes. Keep these instructions short and link to the source of detail.
   Preserve historical measurements with their original context.
