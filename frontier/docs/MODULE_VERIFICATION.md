# 6.8 module split verification

29 December 2026. The baseline was the embedded desktop executable from
`27306a8`. The candidate uses the engine through `ae242c9`. The evaluation
changes through `be0f656` add the paired desktop setting and verify history
resets. See [module ownership](MODULES.md) for the contracts and
[Evaluation](../EVALUATION.md) for the commands.

## Paired frame intervals

Linux, AMD Ryzen 5 7640U, integrated Radeon 760M, RADV Mesa 25.2.8,
Vulkan, 1280 × 720, 6 km range, 6.25 cm cells, source version 65578,
appearance version 10. Both builds used the embedded Adaptive renderer
with integrated meadow filtering. Captures and timings ran separately.

`./eval perf --sampling default --workload terrain --baseline /path/to/original/frontier`
was repeated with each workload below. The harness alternates order by
route, checks camera and GPU settings, and counts intervals including
presentation. Each row gives one matched pair. Terrain, motion and sonic
have 89 measured intervals per build, stream has 329 and sonic40 has 129.
All times are milliseconds. Lower is faster.

| Workload | Route | Original p50 / p95 / p99 | Updated p50 / p95 / p99 | p95 change | Updated peak interval | Active buffers MiB |
| --- | --- | --- | --- | ---: | ---: | ---: |
| terrain | flowers | 14.41 / 16.56 / 18.03 | 14.52 / 16.43 / 17.94 | -0.8% | 17.94 | 293.2 |
| terrain | woodland | 18.00 / 20.82 / 22.07 | 18.20 / 20.56 / 21.38 | -1.3% | 21.38 | 300.1 |
| terrain | cliffs | 11.19 / 13.52 / 14.55 | 11.65 / 13.44 / 13.66 | -0.6% | 13.66 | 348.6 |
| motion | glade | 13.87 / 17.00 / 18.11 | 13.97 / 17.00 / 17.68 | 0.0% | 17.68 | 300.1 |
| motion | canopy | 16.46 / 21.70 / 24.53 | 16.35 / 21.65 / 23.13 | -0.2% | 23.13 | 301.6 |
| motion | crossing | 9.77 / 12.87 / 18.30 | 9.81 / 13.50 / 16.15 | +4.9% | 16.15 | 293.3 |
| stream | sound | 14.49 / 16.79 / 20.43 | 14.15 / 16.83 / 22.07 | +0.3% | 23.37 | 313.9 |
| stream | saddle | 12.47 / 15.14 / 18.36 | 12.56 / 15.06 / 18.64 | -0.5% | 19.90 | 314.9 |
| stream | dash | 6.28 / 8.21 / 11.05 | 6.22 / 8.58 / 11.19 | +4.5% | 11.98 | 293.3 |
| sonic | sound | 38.05 / 43.17 / 46.26 | 38.16 / 42.54 / 45.68 | -1.5% | 45.68 | 313.9 |
| sonic | saddle | 31.68 / 36.19 / 38.18 | 31.12 / 36.55 / 40.09 | +1.0% | 40.09 | 314.9 |
| sonic | dash | 8.78 / 12.94 / 15.93 | 8.79 / 12.16 / 16.65 | -6.0% | 16.65 | 293.3 |
| sonic40 | sound | 14.73 / 17.93 / 21.83 | 14.76 / 18.45 / 23.04 | +2.9% | 24.15 | 313.9 |
| sonic40 | saddle | 13.20 / 15.76 / 20.22 | 12.45 / 16.29 / 21.24 | +3.4% | 21.47 | 314.9 |
| sonic40 | dash | 5.92 / 8.70 / 12.19 | 5.96 / 8.86 / 11.44 | +1.8% | 12.14 | 293.3 |

All 15 pairs passed the existing +10% p95 threshold. The largest p95
increase was Crossing. A second motion pass measured 13.36 ms before and
13.13 ms after on that route, a 1.7% decrease. Short runs vary. These
samples cannot establish zero overhead or an improvement on other GPUs.
The reported active buffer sizes and reconstruction counters matched
exactly within each pair. Active buffers exclude other allocations,
driver memory and CPU usage.

Both sonic workloads move a scripted camera at 1,000 m/s. At 30 simulated
Hz each step exceeds the 32 m history limit. Both versions rendered 120
fresh full frames. The first validation attempt incorrectly required
interleaving. The table uses a new comparison with an explicit full-frame
requirement. At 40 simulated Hz the step is 25 m and both versions used
interleaved frames. Simulation frequency and measured presentation rate
are separate. These flights do not time a physical aircraft or a busy
wildlife scene.

## Appearance and state

- `./eval visual --water-scene waterfall --seed 44 --sampling default`
  produced an identical PNG. Both runs recorded 6,566 changed channel
  cells, 3,026 active ripple columns and 90,692 transfers.
- `./eval visual --creature browse --in-game --film`, the `school`
  equivalent and `expedition` with `--species creatures/examples/newt.json
  --seed 68` produced byte-identical 180-frame MP4s and final PNGs.
  The deer study verified leaf removal at the same native cell.
- `./eval visual --desktop` passed. The menu, wilderness and two runway
  images matched pixel for pixel. The third runway differed at one pixel
  by one channel level. Pilot differed at 554 pixels by up to three levels.
  Walk-up differed at 5,295 of 921,600 pixels by up to eight levels out
  of 255. These captures do not establish bitwise desktop determinism.

## CPU coverage

Focused `./eval quick` runs covered `tools`, `earth`, `physics`, `runtime`,
`water`, `creatures`, `creature-game`, `flora`, `destruction`, `aircraft`,
`renderer` and the embedded `launcher`. Tests include alternate policies,
borrowed scene inspection, publication after edits and checkpoint restores.
The desktop tests used Linux. Other operating systems, long stress runs,
an entirely different graphics API and heavy simultaneous destruction
remain outside this comparison.
