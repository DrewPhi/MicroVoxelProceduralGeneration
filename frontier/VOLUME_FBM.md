# Volumetric fBM experiment

This standalone renderer tests whether the entire landscape can come from 3D noise. The ordinary game still uses its existing world. Run from the frontier directory with the game toolchain.

```sh
cargo build --release --locked -p frontier-renderer --bin volume_fbm
./target/release/volume_fbm --play --size 640x360
./target/release/volume_fbm --play --size 640x360 --eye -544,-214,0 --aim -300,-112,250
cargo run --release --locked -p frontier-world --example volume_theory
```

Fly with WASD, Space and left Ctrl. Hold left Shift to accelerate. Use arrows to turn, Home to reset, F12 to save a frame and Esc to close. The viewer allows flight through solid rock. In headless mode each frame advances by speed / 60 metres. Set `--speed 0` for a static camera.

## Field

The lattice spacing is 1/16 m. At integer voxel centre p the rule is

```text
D(p) = -192 p.y + sum over k=3..14 of 2^k N_k(p / 2^k)
solid(p) = D(p) > 0
A_k = 128 >> floor((14-k)/3)
```

Each N is value noise from a separately seeded hash of all three coordinates. Its integer lattice values lie in [-A, A-1]. This finite fBM variant has a stepped amplitude falloff and linear interpolation in the six coordinate orderings of each cube. The tetrahedra only define interpolation weights. The compute shader traces native cubes directly. No triangles represent terrain. The vertical bias guarantees sky and deep rock. There is no height map, carve pass, or distance-dependent choice of octaves. The smallest noise lattice spacing is 50 cm. Surface occupancy is evaluated on 6.25 cm cells.

## Why work can be skipped

* Within an aligned cube of side 2^k, the ordering of two coarser fractional coordinates is fixed if their coarse offsets differ. For equal offsets the local coordinate ordering determines it. Each coarse interpolant is therefore affine on each of the six local simplices. Their sum including the vertical term reaches its extrema at cube corners.
* At 64 m spacing the five broadest octaves and bias are exactly divisible by 1024 at each grid vertex. Their sum divided by 1024 fits a signed 16-bit integer in the resident vertical range. Interpolating these values recovers the same coarse sum. The remaining seven octaves together have absolute value at most 48,000 density units. A maximum corner value times 1024 plus 48,000 at or below zero certifies the whole tile as air. Adjacent certified tiles can be skipped together.
* For uncertain tiles each axis derivative of the coarse field equals one of the four parallel edge differences in that tile, in density units per cell. Sum the positive maxima in the three travel directions to bound growth per unit of maximum-axis displacement. Each evaluated finer octave adds at most 3(2A-1) to that bound. With partial density S, residual bound T and growth bound L, a forward box of radius r is air if S + T + Lr <= 0. Clip the box to the current tile. A lower bound above zero proves an immediate native hit. Otherwise resolve more octaves, down to a single exact sample if necessary.
* A ray jumps to the first cell outside a certified box. Floating point predicts a crossing, then integer residuals correct rounding and simultaneous face crossings. The camera starts at a voxel centre. The audit checks the GPU's quantized direction against CPU traversal one cell at a time. Range clipping on GPU uses floating point at 6,000 m.

This construction depends on the nested interpolation rule. Replacing it with cubic smoothing or arbitrary domain warping would require new bounds.

## Results on Radeon 760M (Vulkan, RADV)

Seed 19, one ray per pixel, 6 km range. Serial release runs with `--frames 12` move forward 20/60 m per frame. Times include queue submission and blocking for completion. They exclude setup, two initial frames, readback and PNG encoding. These short headless measurements only cover the terrain pass.

| View | Size | Mean ms | Median ms | Max ms | Farthest hit (final frame) |
|---|---|---:|---:|---:|---:|
| [Ridge](reference/fbm3d/ridge.png) | 1280×720 | 99.19 | 98.89 | 100.39 | 5999.87 m |
| Ridge | 640×360 | 32.06 | 31.73 | 35.18 | 5999.63 m |
| [Overhang](reference/fbm3d/overhang.png) | 640×360 | 28.01 | 27.88 | 32.43 | 643.37 m |

The theory example checked 598,016 native samples against interval bounds. In a 32 m survey 324 of 4,096 vertical lines had multiple crossings. At x = -544 m and z = 0 m the native scan found seven boundaries. The overhang camera is in the air gap between -377.8125 m and -157.5 m.

The following checks matched CPU first cells or misses for 838 sampled rays. The first command sampled 331 rays, visiting 23,246,787 CPU cells versus 17,856 GPU loop iterations. Individual iterations have different costs. The viewer also ran with `--play --frames 4 --size 384x216`.

```sh
./target/release/volume_fbm --size 384x216 --frames 7 --audit 251
./target/release/volume_fbm --size 384x216 --eye -544,-214,0 --aim -300,-112,250 --audit 251
./target/release/volume_fbm --size 31x17 --eye 0,740,0 --aim 0,400,1000 --seed 1337 --audit 3
# Same final view with different cache origins. These two PNGs matched byte for byte.
./target/release/volume_fbm --eye -780,490,-1740 --aim -780,490,100 --frames 2 --speed 54000 --out output/a.png
./target/release/volume_fbm --eye -780,490,-840 --aim -780,490,100 --out output/b.png
cmp output/a.png output/b.png
```

## Remaining limits

The 9,922,500-byte terrain grid rebuilds synchronously after roughly 1 km of horizontal motion. Preparation took about 77–89 ms in the timed views. Stream entering slabs in the background before using this in a game. Subcell camera motion, a faster near-surface path and broader checks around grazing rays and the range limit still need work. The direction is quantized at 2^-22 and the preview restricts camera coordinates to ±500 km.

The field can form detached rock, sharp diagonal facets and enclosed cavities. Shading is illustrative. The production systems for materials, vegetation, water, physics, edits and saves still need a shared density query before this could replace the world generator.
