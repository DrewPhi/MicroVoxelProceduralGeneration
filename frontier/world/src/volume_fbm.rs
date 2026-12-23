//! Experimental volumetric source. Integer coordinates address voxel centres.
//! Broad noise is sampled on fixed 3D knots. The sum and each detail
//! octave interpolate their values over the six tetrahedra
//! selected by the ordering of the three local coordinates.
pub const FIRST: u32 = 14; // 1024 metres
pub const LAST: u32 = 3; // 0.5 metres
pub const TREND: i32 = 192;
fn amplitude(k: u32) -> i32 {
    match k {
        14.. => 128,
        13 => 112,
        12 => 96,
        11 => 64,
        8..=10 => 32,
        5..=7 => 16,
        _ => 8,
    }
}
fn hash([x, y, z]: [i32; 3], seed: u32) -> u32 {
    let mut h = (x as u32).wrapping_mul(0x9e3779b9)
        ^ (y as u32).wrapping_mul(0x85ebca6b)
        ^ (z as u32).wrapping_mul(0xc2b2ae35)
        ^ seed;
    h = (h ^ (h >> 16)).wrapping_mul(0x7feb352d);
    h = (h ^ (h >> 15)).wrapping_mul(0x846ca68b);
    h ^ (h >> 16)
}
#[derive(Clone, Copy)]
pub struct Recipe {
    pub seed: u32,
    pub oblique: bool,
}
pub fn knot(q: [i32; 3], seed: u32) -> i32 {
    Recipe {
        seed,
        oblique: false,
    }
    .knot(q)
}
impl Recipe {
    /// Shape the long waves at fixed 64 m knots. Cubic easing is applied
    /// only here. The reconstructed field stays affine within each simplex.
    pub fn knot(self, q: [i32; 3]) -> i32 {
        let seed = self.seed;
        let mut sum = 0;
        for k in 10..=FIRST {
            let n = 1 << (k - 10);
            // Rotate successive ridge octaves about different diagonal axes.
            // Orthogonal rows preserve wavelength. The half-knot offsets break
            // coincidence of the eased lattice planes between octaves.
            let ridge = (11..=13).contains(&k);
            let [x, y, z] = q.map(f64::from);
            let (base, frac) = if self.oblique && ridge {
                let r = match k {
                    11 => [
                        2. * x + 2. * y - z,
                        -x + 2. * y + 2. * z,
                        2. * x - y + 2. * z,
                    ],
                    12 => [
                        2. * x - y - 2. * z,
                        2. * x + 2. * y + z,
                        x - 2. * y + 2. * z,
                    ],
                    _ => [
                        x + 2. * y + 2. * z,
                        -2. * x + 2. * y - z,
                        2. * x + y - 2. * z,
                    ],
                };
                let pos = r.map(|t| (t / 3. + 0.5) / n as f64);
                (pos.map(|t| t.floor() as i32), pos.map(|t| t - t.floor()))
            } else {
                (
                    q.map(|x| x >> (k - 10)),
                    q.map(|x| f64::from(x & (n - 1)) / n as f64),
                )
            };
            let f = frac.map(|t| t * t * (3. - 2. * t));
            let h = |i: i32, j: i32, l: i32| {
                let v = hash(
                    [base[0] + i, base[1] + j, base[2] + l],
                    seed ^ k.wrapping_mul(0x27d4eb2d),
                );
                (v as i32 & 255) as f64 - 128.
            };
            let mix = |a: f64, b: f64, t: f64| a + (b - a) * t;
            let row = |j, l| mix(h(0, j, l), h(1, j, l), f[0]);
            let plane = |l| mix(row(0, l), row(1, l), f[1]);
            let v = mix(plane(0), plane(1), f[2]);
            // Fold the middle wavelengths into interconnected ridges.
            let r = if self.oblique && ridge {
                // A rounded fold keeps the ridge continuous through zero.
                (46. - (v * v + 144.).sqrt()) * 1.45
            } else if ridge {
                (43. - v.abs()) * 1.45
            } else {
                v
            };
            sum += (r * amplitude(k) as f64 * n as f64 / 128.).round() as i32;
        }
        sum
    }
}
fn interpolate(p: [i32; 3], k: u32, value: impl Fn([i32; 3]) -> i32) -> i32 {
    let n = 1 << k;
    let mut q = p.map(|v| v >> k);
    let mut axes = [0, 1, 2];
    axes.sort_unstable_by_key(|&i| -(p[i] & (n - 1)));
    let mut left = n;
    let mut total = 0;
    for i in axes {
        let weight = p[i] & (n - 1);
        total += (left - weight) * value(q);
        q[i] += 1;
        left = weight;
    }
    total + left * value(q)
}
impl Recipe {
    fn partial(self, p: [i32; 3], k_min: u32) -> i64 {
        let seed = self.seed;
        let coarse = interpolate(p, 10, |q| self.knot(q));
        -i64::from(p[1]) * i64::from(TREND)
            + i64::from(coarse)
            + (k_min..10)
                .map(|k| {
                    let a = amplitude(k);
                    i64::from(interpolate(p, k, |q| {
                        (hash(q, seed ^ k.wrapping_mul(0x27d4eb2d)) as i32 & (2 * a - 1)) - a
                    }))
                })
                .sum::<i64>()
    }
    pub fn density(self, p: [i32; 3]) -> i64 {
        self.partial(p, LAST)
    }
}
pub fn density(p: [i32; 3], seed: u32) -> i64 {
    Recipe {
        seed,
        oblique: false,
    }
    .density(p)
}
pub fn bound(k: u32) -> i32 {
    (LAST..k).map(|j| amplitude(j) << j).sum()
}

/// On a dyadically aligned cube of side 2^k, all coarser tetrahedra
/// subdivide conformingly. Extrema of their sum occur at its corners.
/// The unresolved tail is bounded by the absolute octave amplitudes.
pub fn bounds(origin: [i32; 3], k: u32, seed: u32) -> [i64; 2] {
    assert!((LAST..=10).contains(&k) && origin.iter().all(|v| v & ((1 << k) - 1) == 0));
    let mut lo = i64::MAX;
    let mut hi = i64::MIN;
    for i in 0..8 {
        let p = std::array::from_fn(|axis| origin[axis] + (((i >> axis) & 1) << k));
        let v = Recipe {
            seed,
            oblique: false,
        }
        .partial(p, k);
        lo = lo.min(v);
        hi = hi.max(v);
    }
    [lo - bound(k) as i64, hi + bound(k) as i64]
}

#[test]
fn packed_knots_are_lossless_for_both_recipes() {
    for oblique in [false, true] {
        let recipe = Recipe { seed: 325, oblique };
        for y in [-24, -1, 0, 1, 24] {
            for x in -16..16 {
                let p = [x * 256, y * 1024, (x + 3) * 256];
                let d = recipe.partial(p, 8);
                let packed = i16::try_from(d >> 8).unwrap();
                assert_eq!(i64::from(packed) * 256, d);
                assert!((recipe.density(p) - d).abs() <= i64::from(bound(8)));
            }
        }
    }
}
