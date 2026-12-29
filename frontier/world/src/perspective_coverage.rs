//! Oblique perspective variant. Project a clipped tetrahedron by eliminating
//! reciprocal depth. No terrain meshes or subpixel ray walks in the bounds.
//! The coverage fractions here are for a finite 128×128 sample grid. They
//! are not continuous pixel integrals.

use super::{earth_remainder, sample, verify, Coverage, Mask, Plane, Sampler, LAST, N};

// Doubled local coordinates make all half-cell crossings integral. Eye
// components are even. Ray components have distinct powers of two, so
// crossings of different grid faces (odd coordinates) can never coincide.
struct Camera {
    eye: [i64; 3],
    base: [i64; 3],
}

#[derive(Default, Debug)]
struct SpanWork {
    page_boxes: usize,
    pages: usize,
    runs: usize,
    projected: usize,
    dda_cells: usize,
}

impl Camera {
    fn oblique(offset: [i64; 2], scale: i64) -> Self {
        let [x, y] = offset.map(|v| v * scale);
        let d = 4096 * scale;
        Self {
            eye: [126 - x, 126 - y, 126 - d],
            base: [x - 255, y - 254, d],
        }
    }

    // Project the intersection of world half-spaces c + g·p >= 0.
    // Let p = eye + t (base + [4u,4v,0]). Multiplying by s=1/t > 0
    // gives a*u + b*v + d + e*s >= 0. Every lower bound on s must
    // lie below every upper bound. The resulting inequalities in u,v
    // describe the projection exactly. s is positive because the whole
    // block is in front of the eye and depth increases along +Z.
    fn raster(&self, offset: [i64; 3], planes: &[([i64; 3], i64)], mask: &mut Mask) {
        let mut inequalities = [[0i64; 4]; 6];
        for (out, &(g, c)) in inequalities.iter_mut().zip(planes) {
            let mut d = 0;
            let mut e = c;
            for i in 0..3 {
                d += g[i] * self.base[i];
                e += g[i] * (self.eye[i] - offset[i]);
            }
            *out = [4 * g[0], 4 * g[1], d, e];
        }
        // At most 3 × 3 pairwise inequalities for six original planes.
        let inequalities = &inequalities[..planes.len()];
        let mut projected = [Plane { dx: 0, dy: 0, c: 0 }; 9];
        let mut len = 0;
        for &[a, b, d, e] in inequalities {
            if e == 0 {
                projected[len] = Plane {
                    dx: -a,
                    dy: -b,
                    c: -d,
                };
                len += 1;
            } else if e > 0 {
                for &[h, i, j, k] in inequalities {
                    if k < 0 {
                        projected[len] = Plane {
                            dx: k * a - e * h,
                            dy: k * b - e * i,
                            c: k * d - e * j,
                        };
                        len += 1;
                    }
                }
            }
        }
        for (v, row) in mask.iter_mut().enumerate() {
            if *row != u128::MAX {
                *row |= super::clear_interval(&projected[..len], v as i64, 0, N as i64, 0);
            }
        }
    }

    // A cheap projected rectangle for excluding children on refinement.
    // Projection x = ((X-eye.x)*base.z/(Z-eye.z) - base.x) / 4 is
    // monotone in X and monotone in Z for fixed X. Test both depth ends.
    fn touches(&self, offset: [i64; 3], size: [i64; 3], pending: &Mask) -> bool {
        let near = offset[2] - 1 - self.eye[2];
        let far = near + size[2];
        let range = |axis: usize| {
            let l = offset[axis] - 1 - self.eye[axis];
            let r = l + size[axis];
            let idx = |coordinate: i64, depth: i64| {
                (coordinate * self.base[2] - self.base[axis] * depth).div_euclid(4 * depth)
            };
            let lo = idx(l, near).min(idx(l, far)).clamp(0, N as i64);
            let hi = (1 + idx(r, near).max(idx(r, far))).clamp(0, N as i64);
            lo as usize..hi as usize
        };
        let x = range(0);
        let mask = super::span(x.start, x.end);
        pending[range(1)].iter().any(|row| row & mask != 0)
    }

    // Three outputs for the same native block. Independent box and
    // analytic intervals, plus the number of cells relevant to an
    // adaptive refinement of the previous level. Still evaluate excluded
    // cells here so the culling check cannot mask a disagreement.
    fn bounds(
        &self,
        field: &mut Sampler,
        origin: [i32; 3],
        k: u32,
        pending: &Mask,
    ) -> (Coverage, Coverage, usize) {
        let n = (1usize << k).min(N);
        let m = n as i64 * 2;
        let [neg, pos, _] = earth_remainder(k);
        let mut out = Coverage::empty();
        let mut boxes = Coverage::empty();
        let mut relevant = 0;
        for z in (0..N).step_by(n) {
            for y in (0..N).step_by(n) {
                for x in (0..N).step_by(n) {
                    let offset = [x, y, z].map(|q| 2 * q as i64);
                    let active = self.touches(offset, [m; 3], pending);
                    relevant += usize::from(active);
                    let d: [i64; 8] = std::array::from_fn(|i| {
                        let p = std::array::from_fn(|a| {
                            origin[a] + ([x, y, z][a] + ((i >> a) & 1) * n) as i32
                        });
                        field.partial(p, k)
                    });
                    if d.iter().all(|&v| v <= -i64::from(pos)) {
                        continue;
                    }
                    let cube = [
                        ([1, 0, 0], 1),
                        ([-1, 0, 0], m - 1),
                        ([0, 1, 0], 1),
                        ([0, -1, 0], m - 1),
                        ([0, 0, 1], 1),
                        ([0, 0, -1], m - 1),
                    ];
                    if !active {
                        let mut projected = [0u128; N];
                        self.raster(offset, &cube, &mut projected);
                        assert!((0..N).all(|j| projected[j] & pending[j] == 0));
                    }
                    if d.iter().all(|&v| v > i64::from(neg)) {
                        self.raster(offset, &cube, &mut boxes.certain);
                        continue;
                    }
                    self.raster(offset, &cube, &mut boxes.possible);
                    for [a, b, c] in [
                        [0, 1, 2],
                        [0, 2, 1],
                        [1, 0, 2],
                        [1, 2, 0],
                        [2, 0, 1],
                        [2, 1, 0],
                    ] {
                        // Within one ordered simplex, rounding a,b,c to
                        // native centers preserves their order, including
                        // ties. So the same gradient applies all the way
                        // to each voxel center despite half-cell halos.
                        let mut planes = [([0; 3], 0); 5];
                        planes[0].0[a] = -1;
                        planes[0].1 = m - 1;
                        planes[1].0[a] = 1;
                        planes[1].0[b] = -1;
                        planes[2].0[b] = 1;
                        planes[2].0[c] = -1;
                        planes[3].0[c] = 1;
                        planes[3].1 = 1;
                        let mut g = [0; 3];
                        g[a] = d[1 << a] - d[0];
                        g[b] = d[7 ^ (1 << c)] - d[1 << a];
                        g[c] = d[7] - d[7 ^ (1 << c)];
                        let h: i64 = g.iter().map(|v| v.abs()).sum();
                        // Native density is integral, so solid means >= 1.
                        planes[4] = (g, m * (d[0] - i64::from(neg) - 1) - h);
                        self.raster(offset, &planes, &mut out.certain);
                        planes[4] = (g, m * (d[0] + i64::from(pos) - 1) + h);
                        self.raster(offset, &planes, &mut out.possible);
                    }
                }
            }
        }
        for y in 0..N {
            boxes.possible[y] |= boxes.certain[y];
            out.certain[y] |= boxes.certain[y];
            out.possible[y] |= boxes.certain[y];
            assert_eq!(out.possible[y] & !boxes.possible[y], 0);
        }
        (out, boxes, relevant)
    }

    // Independent integer DDA. Enter the block's z slab, then keep
    // stepping even outside the x and y footprint until exiting z.
    fn native(
        &self,
        field: &mut Sampler,
        origin: [i32; 3],
        request: &Mask,
        visited: &mut usize,
    ) -> Mask {
        let mut mask = [0u128; N];
        for (v, row) in mask.iter_mut().enumerate() {
            for u in 0..N {
                if request[v] & (1u128 << u) == 0 {
                    continue;
                }
                let dir = [
                    self.base[0] + 4 * u as i64,
                    self.base[1] + 4 * v as i64,
                    self.base[2],
                ];
                let mut cell: [i64; 3] = std::array::from_fn(|i| {
                    ((self.eye[i] + 1) * dir[2] + (-1 - self.eye[2]) * dir[i])
                        .div_euclid(2 * dir[2])
                });
                assert_eq!(cell[2], 0);
                let mut next: [i64; 3] =
                    std::array::from_fn(|i| (2 * cell[i] - self.eye[i]) * dir[i].signum() + 1);
                while cell[2] < N as i64 {
                    if (0..N as i64).contains(&cell[0]) && (0..N as i64).contains(&cell[1]) {
                        *visited += 1;
                        let p = std::array::from_fn(|i| origin[i] + cell[i] as i32);
                        if field.highlands_solid(p) {
                            *row |= 1u128 << u;
                            break;
                        }
                    }
                    let mut a = 0;
                    for b in 1..3 {
                        if next[b] * dir[a].abs() < next[a] * dir[b].abs() {
                            a = b;
                        }
                    }
                    cell[a] += dir[a].signum();
                    next[a] += 2;
                }
            }
        }
        mask
    }

    // Resolve pending directions by projecting exact occupied X runs.
    // Work is counted separately from the DDA reference. A projection
    // is substantially more expensive than one native occupancy lookup.
    fn runs(
        &self,
        field: &mut Sampler,
        origin: [i32; 3],
        mut pending: Mask,
        work: &mut SpanWork,
    ) -> Mask {
        let request = pending;
        for z in (0..N).step_by(8) {
            if pending.iter().all(|r| *r == 0) {
                break;
            }
            for y in (0..N).step_by(8) {
                for x in (0..N).step_by(8) {
                    work.page_boxes += 1;
                    let offset = [x, y, z].map(|q| 2 * q as i64);
                    if !self.touches(offset, [16; 3], &pending) {
                        continue;
                    }
                    work.pages += 1;
                    let page =
                        field.solid_page(std::array::from_fn(|i| origin[i] + [x, y, z][i] as i32));
                    for (dz, bits) in page.into_iter().enumerate() {
                        for dy in 0..8 {
                            let mut row = (bits >> (8 * dy)) as u8;
                            while row != 0 {
                                let dx = row.trailing_zeros();
                                let width = (row >> dx).trailing_ones();
                                row &= !super::span(dx as usize, (dx + width) as usize) as u8;
                                work.runs += 1;
                                let start = [
                                    offset[0] + 2 * dx as i64,
                                    offset[1] + 2 * dy as i64,
                                    offset[2] + 2 * dz as i64,
                                ];
                                let w = 2 * width as i64;
                                if !self.touches(start, [w, 2, 2], &pending) {
                                    continue;
                                }
                                work.projected += 1;
                                let planes = [
                                    ([1, 0, 0], 1),
                                    ([-1, 0, 0], w - 1),
                                    ([0, 1, 0], 1),
                                    ([0, -1, 0], 1),
                                    ([0, 0, 1], 1),
                                    ([0, 0, -1], 1),
                                ];
                                let mut covered = pending.map(|r| !r);
                                self.raster(start, &planes, &mut covered);
                                pending = covered.map(|r| !r);
                            }
                        }
                    }
                }
            }
        }
        std::array::from_fn(|i| request[i] & !pending[i])
    }
}

#[test]
#[ignore = "requires Earth. Run ./eval quick optics"]
fn perspective_bounds() {
    assert!(super::earth::enabled());
    // Forward depths of 128 m and 6,144 m at the reference pitch.
    for scale in [1, 48] {
        for offset in [[1024, -512], [-2048, -4096], [4096, 1024]] {
            let camera = Camera::oblique(offset, scale);
            let mut counts = [0u32; 4];
            let mut box_counts = [0u32; 4];
            let mut relevant_counts = [0usize; 4];
            let mut adaptive = [0u32; 4];
            let mut total = 0;
            let mut hits = 0;
            for seed in [0, 1, 1718846597, 0x80000000, u32::MAX] {
                let recipe = crate::highlands::recipe(seed.into());
                let mut field = Sampler::new(recipe);
                let site =
                    [0, 1].map(|a| (recipe.site_hash([0, 0, a], 702) & 0x1ffff) as i32 - 65536);
                let origin = sample(&mut field, site);
                let reference = camera.native(&mut field, origin, &[u128::MAX; N], &mut 0);
                let mut pending = [u128::MAX; N];
                for (i, k) in [8, 7, 5, LAST].into_iter().enumerate() {
                    let (bounds, boxes, relevant) = camera.bounds(&mut field, origin, k, &pending);
                    verify(&boxes, &reference);
                    verify(&bounds, &reference);
                    relevant_counts[i] += relevant;
                    for j in 0..N {
                        pending[j] &= bounds.possible[j] ^ bounds.certain[j];
                        adaptive[i] += pending[j].count_ones();
                    }
                    box_counts[i] += (0..N)
                        .map(|y| (boxes.possible[y] ^ boxes.certain[y]).count_ones())
                        .sum::<u32>();
                    counts[i] += (0..N)
                        .map(|y| (bounds.possible[y] ^ bounds.certain[y]).count_ones())
                        .sum::<u32>();
                }
                total += N * N;
                hits += reference.iter().map(|r| r.count_ones()).sum::<u32>();
            }
            assert!(hits > 0 && (hits as usize) < total);
            println!("perspective depth={}m {offset:?}/4096 native_hits={hits}/{total} unresolved at k=8,7,5,3 box={box_counts:?} analytic={counts:?} adaptive={adaptive:?} relevant_cubes={relevant_counts:?}",128*scale);
        }
    }
}

// At 768 m forward depth (24,576 half cells), this approximates 1080p
// with a 60° vertical field of view. At t=24,576/59,872, a 16-sample
// pixel subtends 16*4*t/2 = 13.135 native widths. Use only the middle
// 4×4 pixels. Even at ±0.5 slope all rays cross the full Z interval
// inside the block, so cropping cannot create a spurious silhouette.
#[test]
#[ignore = "requires Earth. Run ./eval quick optics"]
fn flight_pixel_coverage() {
    use super::Stats;
    assert!(super::earth::enabled());
    let crop: Mask = std::array::from_fn(|v| {
        if (32..96).contains(&v) {
            super::span(32, 96)
        } else {
            0
        }
    });
    let mut stats: [Stats; 5] = Default::default();
    let mut unresolved = [0u32; 5];
    let mut fallback = 0;
    let mut work = SpanWork::default();
    for seed in [0, 1, 1718846597, 0x80000000, u32::MAX] {
        let recipe = crate::highlands::recipe(seed.into());
        let mut field = Sampler::new(recipe);
        for site_id in 0..4 {
            let site =
                [0, 1].map(|a| (recipe.site_hash([site_id, 0, a], 702) & 0x1ffff) as i32 - 65536);
            let origin = sample(&mut field, site);
            for [x, y] in [[2, -1], [-3, -4], [4, 2]] {
                const Z: i64 = 24576;
                const D: i64 = 59872;
                let camera = Camera {
                    eye: [126 - Z * x / 8, 126 - Z * y / 8, 126 - Z],
                    base: [D * x / 8 - 255, D * y / 8 - 254, D],
                };
                let exact = camera.native(&mut field, origin, &crop, &mut 0);
                let mut pending = crop;
                let mut guaranteed = [0u128; N];
                for (i, k) in [8, 7, 5, LAST, 0].into_iter().enumerate() {
                    if k == 0 {
                        // Exact fallback only on unresolved sample positions.
                        let hits = camera.native(&mut field, origin, &pending, &mut 0);
                        for v in 32..96 {
                            fallback += pending[v].count_ones();
                            guaranteed[v] |= hits[v];
                            pending[v] = 0;
                        }
                        assert_eq!(guaranteed, exact);
                    } else {
                        let (out, _, _) = camera.bounds(&mut field, origin, k, &pending);
                        for v in 32..96 {
                            guaranteed[v] |= out.certain[v] & pending[v];
                            pending[v] &= out.possible[v] ^ out.certain[v];
                            assert_eq!(guaranteed[v] & !exact[v], 0);
                            assert_eq!(exact[v] & !(guaranteed[v] | pending[v]), 0);
                        }
                        if k == 5 {
                            let hits = camera.runs(&mut field, origin, pending, &mut work);
                            assert_eq!(
                                hits,
                                camera.native(&mut field, origin, &pending, &mut work.dda_cells)
                            );
                        }
                    }
                    for v in (32..96).step_by(16) {
                        for u in (32..96).step_by(16) {
                            let count = |m: &Mask| {
                                m[v..v + 16]
                                    .iter()
                                    .map(|r| (r & super::span(u, u + 16)).count_ones())
                                    .sum::<u32>()
                            };
                            let lo = count(&guaranteed);
                            let width = count(&pending);
                            stats[i].add(256, lo, lo + width, count(&exact));
                            unresolved[i] += width;
                        }
                    }
                }
            }
        }
    }
    assert_eq!(fallback, unresolved[3]);
    println!("768m exact residual after 2m: {work:?}");
    for (i, s) in stats.iter().enumerate() {
        assert!(s.mixed > 0);
        let mean = s.width as f64 / (s.mixed as f64 * 256.);
        println!(
            "768m stage={} exact={}/{} mixed_width={mean:.5} mixed_tight={}/{} uncertain={}/{}",
            ["16m", "8m", "2m", "0.5m", "native"][i],
            s.exact,
            s.beams,
            s.tight,
            s.mixed,
            unresolved[i],
            s.beams * 256
        );
    }
}
