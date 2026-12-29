> **Historical record.** For 6.8 development follow the [current guides](../../DOCUMENTATION.md). Commands and priorities below belong to this snapshot.

# Volumetric fBM experiment

Try the [wild landscapes and native vegetation](FBM_WILD.md) in the standalone viewer.

See [moving-camera measurements and alpine terrain](FBM_MOTION.md) for the latest experiment and launch command.

See the [visibility experiments](FBM_EXPERIMENTS.md) for the faster cached path, exact jumps, beam tests and point-query results.

This standalone renderer generates a 6 km landscape from 3D density. The ordinary game still uses its existing world. Run from the frontier directory with the game toolchain.

```sh
cargo build --release --locked -p frontier-renderer --bin volume_fbm
./target/release/volume_fbm --play --size 640x360
./target/release/volume_fbm --play --size 640x360 --eye 30,435,-120 --aim 710,255,540
./target/release/volume_fbm --play --size 640x360 --eye 416,-185,256 --aim 500,-120,-160
```

Fly with WASD, Space and left Ctrl. Hold left Shift to accelerate. Use arrows to turn, Home to reset, F12 to save a frame and Esc to close. The viewer allows flight through solid rock. In headless mode each frame advances by speed / 60 metres. Set `--speed 0` for a static camera.

![Seed 19 from the valley](../../reference/fbm3d/valley.png)

## Shape and appearance

At integer cell centre p, solid rock means D(p) > 0. Cells are 6.25 cm across.

```text
D(p) = -192 p.y + 1024 C(p / 1024) + sum over k=3..9 of 2^k N_k(p / 2^k)
```

C interpolates fixed 3D control values at 64 m intervals. Each value combines five seeded 3D noise layers at 64, 128, 256, 512 and 1024 m. Cubic easing of the input noise and folding the middle three layers into ridges give the mountains longer connected crests. Only the knot calculation uses easing. The resulting knots are integers and define the broad field everywhere. Each fine N uses its own 3D hash with lattice values in [-A, A-1]. A is 32 for k=9,8, 16 for k=7,6,5 and 8 for k=4,3. The smallest noise lattice spacing is 50 cm.

The same interpolation rule applies at all distances. Each cube has six coordinate orderings, each specifying four interpolation weights. These are mathematical domains. The renderer traces native voxel cells directly without terrain meshes, a 2D base heightfield or any distance-based detail switch.

After tracing, central differences of the broad field and local noise gradients drive slope, snow retention, exposed rock and vegetation colour. The native face contributes to lighting. Six density probes toward the sun approximate shelter. These shading queries leave the hit cell unchanged. The previous [ridge](../../reference/fbm3d/ridge.png) and [overhang](../../reference/fbm3d/overhang.png) are from commit 86e4856. The new terrain changes the world for the same seed.

## Why skipping is safe

* On a dyadically aligned cube up to 64 m wide, the ordering of two coarser fractional coordinates is fixed if their coarse offsets differ. For equal offsets the local coordinate ordering determines it. Every resolved interpolant is therefore affine on each of the six local simplices. Their sum including the vertical bias reaches its extrema at cube corners.
* At 64 m spacing C plus the scaled bias fits a signed 16-bit integer over the resident vertical range. The remaining seven octaves have combined absolute value at most 28,352 density units. If the largest corner value times 1024 plus 28,352 is nonpositive the entire tile is air. Empty tiles can be skipped together.
* For uncertain tiles bound each forward derivative by the largest nonnegative parallel edge difference. Evaluated finer octaves each add at most 2A-1 per axis. Call these bounds L, the partial density S and the remaining absolute bound T. An axis-aligned forward box of extents e inside this tile is air whenever S + T + dot(L,e) <= 0. Choose positive integer weights w from the ray direction. For nonnegative B = -S-T use e = floor(w B / (1 + dot(L,w))), clipped to the tile. The shader checks the predicted quotient with integer products. If S > T the current cell is solid. Otherwise resolve more octaves when the sign is uncertain or the certified skip is short.
* Floating point predicts a box exit and integer residuals correct rounding. All simultaneous cell crossings advance together. The hit normal uses X, Y, Z tie priority across all crossed faces, independent of the box that produced the jump. This removed two different pixel colours in the 720p comparison between the simple and optimized traversals.
* The active GPU grid is 9,922,500 bytes. A background worker reuses overlapping CPU knots and computes entering slabs after a shift of 12 tiles. The entire grid is retagged and uploaded. The old grid covers up to 16 tiles of motion including the sun probes. Teleports or outrunning the worker can still block. A CPU copy and temporary replacement grids require additional memory.

## Verification

```sh
cargo run --release --locked -p frontier-world --example volume_theory
./target/release/volume_fbm --size 384x216 --frames 7 --audit 251
./target/release/volume_fbm --size 384x216 --eye 416,-185,256 --aim 500,-120,-160 --audit 251
./target/release/volume_fbm --size 31x17 --eye 0,740,0 --aim 0,400,1000 --seed 1337 --audit 3
./target/release/volume_fbm --eye -780,490,-1740 --aim -780,490,100 --frames 91 --speed 600 --out output/a.png
./target/release/volume_fbm --eye -780,490,-840 --aim -780,490,100 --out output/b.png
cmp output/a.png output/b.png
```

The theory example checked 598,016 native samples against interval bounds. In a 32 m survey, 254 of 4,096 vertical lines had multiple crossings. At x = 416 m and z = 256 m the native scan found seven boundaries, including an air gap between -215.625 m and -166.125 m. The audit compares first cells or misses against independent CPU traversal along quantized GPU directions. The final two renders compare a 900 m flight with a freshly centred grid.

All 838 sampled rays matched. The streamed and fresh PNGs matched byte for byte. The background swap took 0.66 ms of foreground preparation in the final run, with 13.20 ms p95 and 21.71 ms maximum wall time across the measured flight frames. Preparation excludes the background job and GPU completion.

## Radeon 760M results

Serial Vulkan release runs on RADV, seed 19, one primary ray per pixel and 6 km range. Timings cover headless terrain rendering and waiting for completion. They exclude initial setup and PNG encoding. The [revised ridge](../../reference/fbm3d/ridge-revised.png) used the same flight as the old executable from 86e4856. The terrain itself changed. These means cover 20 frames after two warmups.

| Default flight | Original 3D | Revised 3D |
|---|---:|---:|
| 640×360 | 31.96 ms | 16.15 ms |
| 1280×720 | 101.89 ms | 48.70 ms |

A stationary comparison uses the same pose, projection, resolution and far plane, with 22 timed frames in each program. The two generators produce different worlds. The original flight starts underground in the heightfield world, so this comparison uses a higher viewpoint. The 2D program is the standalone polynomial heightfield renderer. Its ice palette now matches its shader to prevent a CPU indexing panic.

| Stationary median wall time | 2D | 3D | Ratio |
|---|---:|---:|---:|
| 640×360 | 5.80 ms | 17.05 ms | 2.94× |
| 1280×720 | 16.65 ms | 57.01 ms | 3.42× |

```sh
cargo build --release --locked -p frontier-renderer --bin polynomial_ground --bin volume_fbm
./target/release/volume_fbm --size 1280x720 --frames 22
./target/release/volume_fbm --size 1280x720 --frames 22 --eye 30,435,-120 --aim 710,255,540
./target/release/polynomial_ground --width 1280 --height 720 --frames 30 --speed 0 --turn 0 --seed 19 --eye -780,1200,-840 --target 0,520,100
./target/release/volume_fbm --size 1280x720 --frames 24 --speed 0 --eye -780,1200,-840 --aim 0,520,100
```

In a temporary shader comparison using the revised field and identical lighting, the original box traversal and in-loop shading took 108.66 ms median at the stationary 720p pose. The optimized path took 57.01 ms and produced an identical PNG. A separate flat-colour diagnostic before the face tie fix saved about 2 ms. Further gains probably require sharing visibility work between rays or caching tighter density bounds near surfaces.

## Remaining limits

The field can still produce detached rock, angular cliffs and enclosed cavities. Camera position snaps to cell centres, direction is quantized at 2^-22, range clipping uses floating point and camera coordinates are limited to ±500 km. The game still needs integration with collision, terrain edits, water, vegetation, persistence and destruction. These numbers cannot predict full-game FPS.
