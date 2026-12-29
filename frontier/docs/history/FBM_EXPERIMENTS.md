> **Historical record.** For 6.8 development follow the [current guides](../../DOCUMENTATION.md). Commands and priorities below belong to this snapshot.

# Exact visibility experiments

The [theory study](EXACT_FBM_VISIBILITY.md) asks how much information is needed to find the first occupied voxel. These tests use the existing 3D fBM field, 6.25 cm cells and 6 km range. All results are for standalone terrain rendering on AMD Radeon 760M, Vulkan RADV. The full game's physics, edits, vegetation and water remain separate.

## Fly the two views

![Snow spire](../../reference/fbm3d/spire.png)

```sh
cargo build --release --locked -p frontier-renderer --bin volume_fbm
./target/release/volume_fbm --play --cache --beam 8 --size 1280x720 --seed 325 --eye -780,390,-840 --aim 0,140,100
```

![Alpine basin](../../reference/fbm3d/basin.png)

```sh
./target/release/volume_fbm --play --cache --beam 8 --size 1280x720 --seed 1234 --eye -780,350,-840 --aim 0,135,100
```

Use the arrows to turn, WASD to move, left Ctrl and Space to descend and ascend, and left Shift to accelerate. For a smaller window try 960x540. Omit both acceleration flags for the low-memory traversal. All acceleration modes use the same native field. These are actual renderer captures. The two stationary views took 22.01 and 21.48 ms median. Moving forward 20/60 m per frame in the spire view averaged 21.48 ms over 40 measured frames, down from 38.39 ms in 1ef6b29. The final frames matched byte for byte.

## 1. How many point values are necessary?

On each ray the CPU enumerated all native cells including the portion behind the first hit. Each consecutive step was given a weight equal to the sum of absolute per-axis slope bounds for its crossed axes. For each axis the bound uses the maximum absolute parallel edge difference of the containing 64 m tile plus 249 for unresolved detail. The survey verifies the inequalities at every step. All policies receive the resulting ordered metric free of charge. This gives a stronger model than a single global slope, but fewer deductions than access to the whole generator.

The offline minimum is greedy furthest-reaching interval cover of the air prefix plus one witness for a hit. The median policy probes both sides of the metric midpoint and splits by index. Forward probes the first unresolved point. Forecast probes about two-thirds of the previous radius beyond that point, falls back if necessary and merges adjoining proven intervals. Prediction alone never clears a cell.

| Camera | Minimum | Median search | Forward | Forecast |
|---|---:|---:|---:|---:|
| High, seed 19 | 1,506 | 7,732 | 2,571 | 2,155 |
| Spire, seed 325 | 1,593 | 8,353 | 2,846 | 2,301 |
| Cliff, seed 19 | 1,844 | 8,815 | 3,329 | 2,378 |
| Basin, seed 1234 | 1,567 | 7,996 | 2,759 | 2,169 |
| Total | 6,510 | 32,896 | 11,505 | 9,003 |
| Multiple of minimum | 1.00 | 5.05 | 1.77 | 1.38 |

There were 68 rays per view and 38,229,930 cells in total. The survey compares distinct queries. It pays the cost of building whole paths offline. It does not establish a GPU runtime bound. The result favors a forward search with a verified prediction. The offline solver, median search and forecast were also checked against exhaustive witness subsets on small paths with uneven weights.

```sh
cargo test --release --locked -p frontier-renderer --bin volume_fbm -- --test-threads=1
# Add the spire or basin pose above with --exact for those two cases.
./target/release/volume_fbm --size 128x72 --frames 1 --cache --beam 8 --certificates --audit 137 --eye -780,1200,-840 --aim 0,520,100
./target/release/volume_fbm --size 128x72 --frames 1 --cache --beam 8 --certificates --audit 137 --eye 416,-185,256 --aim 470,-120,-170
```

## 2. Longest local jump

The GPU starts with a weighted box. With `--exact`, the first exterior cell is checked against the original growth budget using exact axis crossing counts. Spare budget buys another box, or one cell if necessary. The loop finishes at the first event exceeding the budget, leaving the tile or exceeding range. Each iteration either makes a certified jump or terminates. This attains the maximal prefix under the supplied local nonnegative slope bounds. It can still miss opportunities available from better information.

The default weighted path is also exact about visibility. It spends less work on maximizing individual steps. Both use the asymmetric upper tail 27,336 and a separate lower magnitude 28,352. The shader checks the sign after groups of octaves.

## 3. Shared ray proofs and exact cache

`--beam 8` groups up to 64 adjacent rays. A compute pass bounds the actual quantized directions in each tile, rounds outward and includes half-cell displacement. Each 32 m parameter slab uses a conservative box around the ray bundle. Inside each intersected 64 m tile, a plane anchored at a nearby corner bounds the coarse field using the maximum oriented edge difference per axis. Maximizing this plane over the clipped box plus the remaining upper tail proves air. Oversized or uncertain slabs return control to native traversal. This is a conservative box relaxation of the paper's frustum test. The whole prepass is included in timings.

`--cache` shares exact field work between rays and frames. For ambiguous 64 m tiles, the GPU caches 5×5×5 knots at 16 m spacing including two more noise layers. The nested simplices preserve the piecewise affine sum exactly. At these positions all terms are multiples of 256, so the stored integer division loses no information. The shader still resolves the finer terms wherever they can affect occupancy. No distance-based choice of geometry, filtering or terrain meshes are involved.

## GPU comparison

Run `./tools/bench_fbm_visibility.sh` from the frontier directory. The serial script checks a PNG and a diagnostic digest of RGB, depth and first occupied cell for each configuration. Diagnostic dispatches run separately. Seed 19, eye (-780,1200,-840), aim (0,520,100), 1280×720, 22 measured stationary frames per mode in each run. Wall times include waiting for GPU completion and exclude startup, readback and PNG encoding. Step counts are outer per-ray iterations only. They exclude prepass work and the extra checks inside exact jumps.

| Mode | Steps/pixel | Median ms | Repeat median ms |
|---|---:|---:|---:|
| Polynomial heightfield | — | 16.22 | 16.23 |
| Uncached 3D | 33.69 | 56.93 | 57.01 |
| Longest jump | 29.64 | 58.16 | 58.12 |
| Shared 8×8 | 24.07 | 55.61 | 55.65 |
| Cache | 31.12 | 33.47 | 33.31 |
| Cache + 4×4 | 18.67 | 32.44 | 32.30 |
| **Cache + 8×8** | **20.58** | **31.30** | **30.73** |
| Cache + 16×16 | 25.92 | 31.93 | 32.76 |
| Cache + 8×8 + longest jump | 18.06 | 33.57 | 33.65 |

The fastest variant still needs about 1.9 times the 2D wall time in this view. The 2D and 3D generators produce different worlds. These short runs cannot establish an architectural lower bound. All eight 3D variants matched, including a comparison to the previous build's PNG. The spire, basin, cliff and a fourth scene with seed 2026 also matched the previous renderer at 720p. Another 204 CPU rays checked partial beam tiles and an axis-aligned camera, in addition to the 272 survey rays.

## Residency and motion

The high view used 81,452,708 extra GPU bytes for the cache including its lookup and spare slots, plus a 57,600-byte prefix buffer and the original 9,922,500-byte grid. The CPU keeps mapping data too. The initial cached dispatch took 96.66 ms in the first comparison, after 132.51 ms of foreground preparation. Buffer sizes depend on scene complexity. If a device's storage binding limit is exceeded, omit the optional cache.

A background worker retains the slots of overlapping tiles. A 900 m flight at 640×360 updated 6,885 slots after filling 126,278 at startup. The worst measured frame was 12.39 ms with reuse versus 52.74 ms in the initial full-rebuild experiment. A deliberate 1 km per frame stress test reached 90.17 ms. Both final frames matched freshly centred renders. Teleports and growth beyond allocated capacity can still stall.

```sh
./target/release/volume_fbm --cache --beam 8 --size 640x360 --eye -780,490,-1740 --aim -780,490,100 --speed 600 --frames 91 --out output/moving.png
./target/release/volume_fbm --size 640x360 --eye -780,490,-840 --aim -780,490,100 --frames 1 --out output/fresh.png
cmp output/moving.png output/fresh.png
```
