# 6.3 shoreline experiment

Build the release launcher and run these commands from `frontier/`. Both use
the same seed, view, wind and native rendering settings.

```sh
FRONTIER_SURF=0 tools/surf_63.sh sand
tools/surf_63.sh sand
```

The optional first argument selects `sand`, `low`, `point` or `dune`. The
launcher sets `FRONTIER_SURF=x,z` in metres. Without that setting the
ordinary ocean path stays active. Keep the experiment separate from saves,
mining and spillway scenes. It takes over the supported-flow rendering buffer.

The test area is a fixed 14 × 14 m square of 224 × 224 native columns.
The analytic sea drives the one-metre-deep boundary. At 120 steps per
simulated second, the solver accelerates flow across each shared face
according to head difference and available flow depth. The higher bed
acts as a sill. Each face debits one column and credits its neighbor.
The open sea can supply or receive water. The other edges are closed.

Depth remains fractional internally. The camera sees the same rounded
whole-cell heights used by surface and occupancy queries. A column under
half a voxel deep appears dry and retains its remaining volume. Run-up
statistics use these visible heights. Peak coverage counts simultaneous
wet columns on initially dry ground. Drainage counts unique columns that
became wet and subsequently dry at least once over the entire replay.

This experiment assumes a fixed bed and a single surface per column.
Side boundaries can reflect waves and leave a visible seam. There is no
overturning surf, spray, erosion or two-way feedback into the offshore
field. Extending it along a coastline requires connected domains and
support for edits and other water sources.
