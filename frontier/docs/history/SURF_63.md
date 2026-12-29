> **Historical record.** For 6.8 development follow the [current guides](../../DOCUMENTATION.md). Commands below belong to the original study.

# 6.3 coastal waves

Native ocean scenes now use the same analytical run-up at every distance.
The camera only selects which columns need evaluating. Run these from
`frontier/` after building the release launcher.

```sh
tools/surf_63.sh sand
tools/surf_63.sh low
tools/surf_63.sh point
tools/surf_63.sh dune
FRONTIER_FIXED_REPLAY=1 tools/surf_63.sh traverse --benchmark-input-lock --uncapped --route fly --route-speed 2.7 --route-clock frame --route-step 0.03333333333333333 --frames 240
```

The last command crosses the former fixed beach in eight simulated seconds.
The ocean clock and weather still control the phase. No coastal state is
initialized as a beach enters the field of view.

## Water heights

The CPU and shaders sample the same world-space wave and terrain controls.
Only corners with water at sea level contribute to coastal run-up.
Interpolation tapers the extra excursion to zero near the landward edge.
The original deep-water displacement survives unchanged. In shallows, half
the excursion beyond the previous depth cap reaches the beach at full
coastal support. This coefficient is a tuning choice. A trough can expose
the original seabed. The final height is clipped to the actual native bed.

This models wetting and drying analytically. It does not transport a
conserved volume along the coast, track a stranded pool, solve wave
reflection, or flood arbitrary inland channels. Low pockets within the
coastal footprint can appear wet even when a small ridge separates them
from the incoming wave. Edited columns and waterfall openings retain
their existing paths. There is no distance-based transition to a different
shoreline model.

## Comparisons

* `FRONTIER_SURF=0 tools/surf_63.sh sand` restores the depth-limited ocean.
* `FRONTIER_SURF=1` selects coastwide run-up, the default.
* `FRONTIER_SURF=-1051,-978.375 tools/surf_63.sh sand` enables the old
  finite-volume test at the specified world coordinates in metres. Its
  224 × 224 columns cover 14 × 14 m and exchange water at 120 Hz. That
  mode takes over the supported-flow buffer and requires an unedited
  preview without mining or saves. Its side boundaries can reflect waves.

Run `tools/benchmark_surf_63.sh output/coast-ab /path/to/previous/frontier`
with a baseline supporting the fixed test. The script uses the old test
for the three beach routes before the change and global waves afterwards.
Both binaries use their default ocean on the open and flight routes.
The five comparisons use matched camera paths, weather and simulation
times. Each discards 30 warm-up frames with recording disabled.

The local cache stores exact heights and depths in one 32-bit word per
native column. Values outside its ranges use the general tracer.
`FRONTIER_NATIVE_COLUMN_CACHE=0` forces that tracer for comparison.
