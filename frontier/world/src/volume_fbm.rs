//! Experimental volumetric source. Integer coordinates address voxel centres.
//! Broad noise is sampled on fixed 3D knots. The sum and each detail
//! octave interpolate their values over the six tetrahedra
//! selected by the ordering of the three local coordinates.
#[path = "earth.rs"]
pub mod earth;
pub const FIRST: u32 = 14; // 1024 metres
pub const LAST: u32 = 3; // 0.5 metres
pub const TREND: i32 = 192;

// Three nested 3D fields at 8 m, 2 m and 0.5 m. The finest tetrahedra
// and the native sampling pitch are unchanged. Concentrating power at
// these scales reduces the derivative envelope of the unresolved sum.
// Levels 6 and 4 are exact refinements of their parents.
const EARTH_AMPLITUDE: [i32; 8] = [0, 0, 0, 8, 0, 20, 0, 18];

/// Unresolved Earth density below a dyadic control level, for `k <= 8`.
/// Return the negative magnitude, positive magnitude and maximum change
/// along one native axis. A draw from [-a, a-1] contributes 2*a-1 to
/// the latter at every spacing.
pub const fn earth_remainder(k: u32) -> [i32; 3] {
    assert!(k <= 8);
    let [mut neg, mut pos, mut slope] = [0, 0, 0];
    let mut j = LAST;
    while j < k {
        let a = EARTH_AMPLITUDE[j as usize];
        if a > 0 {
            neg += a << j;
            pos += (a-1) << j;
            slope += 2*a-1;
        }
        j += 1;
    }
    [neg, pos, slope]
}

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
// Two odd axis products at -x and -y can cancel both sign changes
// under XOR. Independent phases break that symmetry at the origin.
// Match simplexCorners in the volume_fbm viewer, including wrapping.
fn detail_hash([x, y, z]: [i32; 3], seed: u32) -> u32 {
    let a = (x as u32).wrapping_mul(0x9e3779b9).wrapping_add(0x7f4a7c15);
    let b = (y as u32).wrapping_mul(0x85ebca6b).wrapping_add(0x38123da7);
    let c = (z as u32).wrapping_mul(0xc2b2ae35).wrapping_add(0xb2f4ba3b);
    let h = a ^ b ^ c ^ seed;
    (h ^ (h >> 15)).wrapping_mul(0x846ca68b) >> 26
}

fn lattice(base: [i32; 3], frac: [f64; 3], seed: u32) -> f64 {
    let f = frac.map(|t| t * t * (3. - 2. * t));
    let h = |i: i32, j: i32, l: i32| {
        let v = hash([base[0] + i, base[1] + j, base[2] + l], seed);
        (v as i32 & 255) as f64 - 128.
    };
    let mix = |a: f64, b: f64, t: f64| a + (b - a) * t;
    let row = |j, l| mix(h(0, j, l), h(1, j, l), f[0]);
    let plane = |l| mix(row(0, l), row(1, l), f[1]);
    mix(plane(0), plane(1), f[2])
}
// Long connected fractures follow near-zero contours of a vertically
// stretched 3D field. A second pair of fields carves galleries where
// two level sets approach each other, opening windows at cliff faces.
fn karst([x, y, z]: [i32; 3], seed: u32, rock: i32) -> i32 {
    let [x, y, z] = [x, y, z].map(f64::from);
    let noise = |p: [f64; 3], salt| {
        lattice(
            p.map(|v| v.floor() as i32),
            p.map(|v| v - v.floor()),
            seed ^ salt,
        )
    };
    let warp = noise([x / 5.3, y / 7., z / 6.3], 0xc80537af);
    let fault = noise(
        [x / 10. + warp / 520., y / 36. + 0.31, z / 10. - warp / 650.],
        0xff703682,
    );
    let cut = (1. - (fault / 23.).abs()).max(0.);
    let mut d = rock - (cut * cut * (3. - 2. * cut) * 690.) as i32;
    // Avoid sampling passages outside the geologically active band.
    if (-6. ..=5.).contains(&y) && d > 192 * y as i32 - 96 {
        let a = noise([x / 4.6 + 0.3, y / 3.6, z / 5.4], 0xd413f021);
        let b = noise([z / 6., y / 3.2 + 0.74, x / 7.], 0x840152fe);
        let radius = (a * a + b * b).sqrt();
        let roof = (radius - 29. - warp * 0.24) * 9.
            + (fault.abs() - 52.).max(0.) * 6.
            + (y.abs() - 4.).max(0.) * 110.;
        d = d.min((y * 192. + roof.max(-310.)) as i32);
    }
    d.clamp(-3488, 3488)
}
#[derive(Clone, Copy)]
pub struct Recipe {
    pub seed: u32,
    pub oblique: bool,
    pub wild: bool,
    pub highlands: bool,
}
pub fn knot(q: [i32; 3], seed: u32) -> i32 {
    Recipe {
        seed,
        oblique: false,
        wild: false,
        highlands: false,
    }
    .knot(q)
}
impl Recipe {
    /// Shape the long waves at fixed 64 m knots. Cubic easing is applied
    /// only here. The reconstructed field stays affine within each simplex.
    pub fn knot(self, q: [i32; 3]) -> i32 {
        if !self.highlands {
            return self.raw(q);
        }
        self.support(q, |p| foundation(p, |n| self.raw(n)) - TREND * p[1]) + TREND * q[1]
    }
    pub fn support(self, q: [i32; 3], value: impl Fn([i32; 3]) -> i32) -> i32 {
        if self.highlands && earth::enabled() {
            earth::rooted(q, value)
        } else {
            supported(q, value)
        }
    }
    pub fn raw(self, q: [i32; 3]) -> i32 {
        self.raw_for::<false>(q)
    }
    fn raw_for<const POINT: bool>(self, q: [i32; 3]) -> i32 {
        let seed = self.seed;
        let earth = self.highlands && earth::enabled();
        // Explicit bedrock and sky outside the active geological band.
        if earth && (q[1] <= -10 || q[1] >= earth::TOP) {
            return if q[1] < 0 {
                0
            } else {
                (earth::TOP - 2) * TREND
            };
        }
        if earth {
            return earth::rock::<POINT>(q, seed, |youth| self.coarse(q, true, youth));
        }
        let sum = self.coarse(q, false, 1.);
        if self.wild {
            karst(q, seed, sum)
        } else {
            sum
        }
    }

    fn coarse(self, q: [i32; 3], earth: bool, youth: f64) -> i32 {
        let seed = self.seed;
        // Octave 10 lands exactly on a lattice vertex. Its amplitude
        // scales by 1/4, with nearest ties rounded away from zero.
        let h = (hash(q, seed ^ 10u32.wrapping_mul(0x27d4eb2d)) as i32 & 255) - 128;
        // Weathering attenuates short wavelengths first. Only the coarse
        // source is shaped here. Native detail octaves and bounds are shared.
        let persistence = 0.63 + 0.37 * youth;
        let mut sum = (((h + 2 * h.signum()) / 4) as f64 * persistence.powi(4)).round() as i32;
        for k in 11..=FIRST {
            let n = 1 << (k - 10);
            // Rotate successive ridge octaves about different diagonal axes.
            // Orthogonal rows preserve wavelength. The half-knot offsets break
            // coincidence of the eased lattice planes between octaves.
            let ridge = (11..=13).contains(&k);
            let [x, mut y, z] = q.map(f64::from);
            // Keep large structures vertically coherent. The oblique
            // middle octaves retain fractures, shelves and overhangs.
            if earth {
                y *= if k >= 13 { 0.32 } else { 0.73 };
            }
            let (base, frac) = if earth && k == 14 {
                let p = [
                    (0.8 * x + 0.6 * z) / 16.,
                    y / 16. + 0.37,
                    (0.8 * z - 0.6 * x) / 16.,
                ];
                (p.map(|v| v.floor() as i32), p.map(|v| v - v.floor()))
            } else if self.oblique && ridge {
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
            let v = lattice(base, frac, seed ^ k.wrapping_mul(0x27d4eb2d));
            // Fold the middle wavelengths into interconnected ridges.
            let r = if self.oblique && ridge {
                // A rounded fold keeps the ridge continuous through zero.
                (46. - (v * v + 144.).sqrt()) * 1.45
            } else if ridge {
                (43. - v.abs()) * 1.45
            } else {
                v
            };
            sum += (r * persistence.powi((FIRST - k) as i32) * amplitude(k) as f64 * n as f64
                / 128.)
                .round() as i32;
        }
        sum
    }
}
// Six face neighbors in the fixed 64 m control lattice.
fn neighbors(p: [i32; 3]) -> impl Iterator<Item = [i32; 3]> {
    (0..6).map(move |i| {
        let mut q = p;
        q[i / 2] += if i % 2 == 0 { -1 } else { 1 };
        q
    })
}

/// Condition isolated impulses in the broad noise before adding detail.
/// The linear vertical trend passes through this stencil unchanged.
pub fn foundation(q: [i32; 3], raw: impl Fn([i32; 3]) -> i32) -> i32 {
    let adjacent = neighbors(q).map(&raw).sum();
    foundation_stencil(raw(q), adjacent)
}

/// Apply the same seven-control filter to pre-indexed dense grids.
#[inline]
pub fn foundation_stencil(centre: i32, neighbours: i32) -> i32 {
    (neighbours + 16 * centre + 11).div_euclid(22)
}

/// Remove small detached formations. A viable path uses only controls
/// that stay solid under the entire noise tail. Air-side fringe controls
/// may touch such a path but never bridge two rock components.
/// The search is bounded in world space, independent of tile residency.
pub fn supported(p: [i32; 3], value: impl Fn([i32; 3]) -> i32) -> i32 {
    support_search(p, &value)
}
fn support_search<T: Fn([i32; 3]) -> i32>(p: [i32; 3], value: &T) -> i32 {
    const SIZE: usize = 24;
    const CORE: i32 = 28;
    const DEEP: i32 = 768;
    let v = value(p);
    if v <= -CORE || v >= DEEP {
        return v;
    }
    if v < CORE {
        return if neighbors(p).any(|n| value(n) >= CORE && support_search(n, value) >= CORE) {
            v
        } else {
            -40
        };
    }
    // In deep material a straight downward path often reaches a
    // known core. This is just a witness for the same graph search.
    let mut below = p;
    for _ in 0..6 {
        below[1] -= 1;
        let d = value(below);
        if d >= DEEP {
            return v;
        }
        if d < CORE {
            break;
        }
    }
    let mut frontier = [p; SIZE];
    let mut count = 1;
    let mut index = 0;
    while index < count {
        for n in neighbors(frontier[index]) {
            let d = value(n);
            if d < CORE {
                continue;
            }
            if d >= DEEP {
                return v;
            }
            if frontier[..count].contains(&n) {
                continue;
            }
            frontier[count] = n;
            count += 1;
            if count == SIZE {
                return v;
            }
        }
        index += 1;
    }
    -40
}

// The trilinear density at a 16 m knot has denominator 4^3. Round
// once, to quarter control units, just as in the GPU expansion.
#[cfg(test)]
fn quarter(q: [i32; 3], mut value: impl FnMut([i32; 3]) -> i32) -> i32 {
    let f = q.map(|v| v & 3);
    let mut total = 0;
    for mask in 0..8 {
        let mut w = 1;
        let p = std::array::from_fn(|i| {
            let b = (mask >> i) & 1;
            w *= if b == 0 { 4 - f[i] } else { f[i] };
            (q[i] >> 2) + b
        });
        if w > 0 {
            total += w * value(p);
        }
    }
    (total + 8) >> 4
}

// Limit the difference from the linear reference in 16 m control units.
// The beam pass accounts for this whole interval on each side.
pub const CURVE: i32 = 80;

/// Add the pure axial second-difference terms of cardinal cubic
/// interpolation to trilinear interpolation. The mixed terms are
/// omitted. Zero-weight vertices must not affect the face extrema.
fn sculpt(q: [i32; 3], mut value: impl FnMut([i32; 3]) -> i32) -> (i32, i32, i32) {
    let f = q.map(|v| v & 3);
    let mut sample = |p: [i32; 3]| value(p) - TREND * p[1];
    let mut base = 0;
    let mut correction = 0;
    let mut cliff = 0;
    let mut low = i32::MAX;
    let mut high = i32::MIN;
    for mask in 0..8 {
        let mut weight = 1;
        let p = std::array::from_fn(|axis| {
            let bit = (mask >> axis) & 1;
            weight *= if bit == 0 { 4 - f[axis] } else { f[axis] };
            (q[axis] >> 2) + bit
        });
        if weight == 0 {
            continue;
        }
        let v = sample(p);
        low = low.min(v);
        high = high.max(v);
        base += weight * v;
        let mut delta = [0; 3];
        for axis in 0..3 {
            let t = f[axis];

            let mut prev = p;
            let mut next = p;
            prev[axis] -= 1;
            next[axis] += 1;
            let (a, b) = (sample(prev), sample(next));
            delta[axis] = (a - b).abs();
            let d2 = a + b - 2 * v;
            correction += weight * t * (4 - t) * d2;
        }
        // Interpolate exposure from the same stencil as curvature.
        let slope = delta[0] + delta[2] - delta[1];
        cliff += weight * ((slope + 40) >> 2).clamp(0, 64);
    }
    let linear = (base + 8) >> 4;
    let curved = (32 * base - correction + 256) >> 9;
    let shaped = curved
        .clamp(4 * low, 4 * high)
        .clamp(linear - CURVE, linear + CURVE)
        + TREND * q[1];
    // Unsupported faces stay air even after all five remaining octaves
    // (positive tail 3528 < 14 * 256). Above 26 the ceiling is inactive since
    // shaped density <= 4*high and the next two octaves add at most 93.
    (shaped, 8 * high.max(0) - 14 + TREND * q[1], cliff >> 6)
}

fn interpolate(p: [i32; 3], k: u32, mut value: impl FnMut([i32; 3]) -> i32) -> i32 {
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
    pub fn site_hash(self, cell: [i32; 3], salt: u32) -> u32 {
        hash(cell, self.seed ^ salt.wrapping_mul(0x27d4eb2d))
    }
    /// Integer simplex numerator for native vegetation. The denominator is
    /// 64 << k. Geometry decisions share this value with trace.wgsl.
    pub fn habitat_scalar(self, p: [i32; 3], k: u32) -> i32 {
        self.habitat_scalar_relative(p, k, [0; 3])
    }
    /// Evaluate at p + origin * 2^k without forming a potentially wider
    /// native coordinate. The lattice indices still fit signed 32 bits.
    pub fn habitat_scalar_relative(self, p: [i32; 3], k: u32, origin: [i32; 3]) -> i32 {
        interpolate(p, k, |q| {
            let cell = std::array::from_fn(|i| q[i] + origin[i]);
            (self.site_hash(cell, k) as i32 & 127) - 64
        })
    }
    pub fn habitat_noise(self, p: [i32; 3], k: u32) -> f32 {
        self.habitat_scalar(p, k) as f32 / (64 << k) as f32
    }
    pub fn partial(self, p: [i32; 3], k_min: u32) -> i64 {
        let coarse = if self.highlands {
            interpolate(p, 8, |q| {
                let shape = sculpt(q, |j| self.knot(j));
                if k_min <= 8 {
                    self.quarter_knot(q, shape, |j| self.knot(j))
                } else {
                    shape.0
                }
            })
        } else {
            interpolate(p, 10, |q| self.knot(q))
        };
        self.finish(p, k_min, coarse)
    }
    fn detail(self, p: [i32; 3], k: u32) -> i32 {
        let a = if self.highlands && k < 8 && earth::enabled() {
            EARTH_AMPLITUDE[k as usize]
        } else {
            amplitude(k)
        };
        if a == 0 { return 0; }
        let salt = self.seed ^ k.wrapping_mul(0x27d4eb2d);
        interpolate(p, k, |q| {
            let v = if self.highlands {
                detail_hash(q, salt)
            } else {
                hash(q, salt)
            };
            // Use all six bits for non-binary amplitudes. The centered
            // bins are symmetric about -0.5, including extreme bins.
            if (a as u32).is_power_of_two() {
                (v as i32 & (2 * a - 1)) - a
            } else {
                ((v as i32 * a + (a >> 1)) >> 5) - a
            }
        })
    }
    fn raw_quarter(self, q: [i32; 3], (base, cap, cliff): (i32, i32, i32)) -> i32 {
        let p = q.map(|x| x * 256);
        // Oblique sheets of weakness stretch vertically through the
        // cliff. Erosion stays inside the existing two-octave bounds.
        let relief = (self.detail(p, 9) + self.detail(p, 8)) >> 8;
        let [x, y, z] = p;
        let joint = [x + (z >> 1) + 3919, (y >> 3) + 1163, z - (x >> 1) + 671];
        let tooth = [joint[0] + 4181, joint[1] + 203, joint[2] + 1821];
        let crease = (self.detail(joint, 9) >> 8) + (self.detail(tooth, 8) >> 8) / 2;
        let cut = (122 - 6 * crease.abs()).clamp(0, 112);
        // Keep the full unresolved band unchanged. Strong controls
        // retain their sign even after all finer octaves.
        let signed = base - TREND * q[1] + relief;
        let spare = 3 * (signed.abs() - 15).max(0) / 4;
        let erosion = ((cliff * cut) >> 6).min(spare);
        cap.min(base + (relief - erosion).max(-96))
    }
    // A weak knot can form an island as the shorter bands arrive.
    // Look for a face-adjacent knot which stays solid throughout their
    // entire range. Stay on the smallest 64 m face containing q, so
    // every brick that shares q sees exactly the same candidates.
    fn quarter_knot(
        self,
        q: [i32; 3],
        shape: (i32, i32, i32),
        mut control: impl FnMut([i32; 3]) -> i32,
    ) -> i32 {
        let result = self.raw_quarter(q, shape);
        let signed = result - TREND * q[1];
        if !(-13..=14).contains(&signed) {
            return result;
        }
        for axis in 0..3 {
            if q[axis] & 3 == 0 {
                continue;
            }
            for delta in [-1, 1] {
                let mut n = q;
                n[axis] += delta;
                let form = sculpt(n, |p| control(p));
                if self.raw_quarter(n, form) - TREND * n[1] > 14 {
                    return result;
                }
            }
        }
        // Spend at most the original 32 m and 16 m negative budget here.
        (TREND * q[1] - 14).max(shape.0 - 96).min(result)
    }
    fn finish(self, p: [i32; 3], k_min: u32, coarse: i32) -> i64 {
        let end = if self.highlands && k_min <= 8 { 8 } else { 10 };
        -i64::from(p[1]) * i64::from(TREND)
            + i64::from(coarse)
            + (k_min..end)
                .map(|k| i64::from(self.detail(p, k)))
                .sum::<i64>()
    }
    pub fn density(self, p: [i32; 3]) -> i64 {
        self.partial(p, LAST)
    }
}
/// Independent CPU sampler for repeated native-cell queries. Cache only
/// immutable world knots. The ray order and all sign tests stay exact.
pub struct Sampler {
    recipe: Recipe,
    controls: std::collections::HashMap<[i32; 3], i32>,
    raw_cache: Vec<([i32; 3], i32)>,
    quarters: Vec<([i32; 3], i32)>,
}
impl Sampler {
    pub fn new(recipe: Recipe) -> Self {
        Self {
            recipe,
            controls: Default::default(),
            raw_cache: if recipe.highlands && earth::enabled() {
                vec![([i32::MAX; 3], 0); 16384]
            } else {
                Vec::new()
            },
            quarters: vec![([i32::MAX; 3], 0); 4096],
        }
    }
    pub(crate) fn trim_controls(&mut self) {
        if self.controls.len() >= 32768 {
            self.controls.clear();
        }
    }
    pub fn control(&mut self, p: [i32; 3]) -> i32 {
        // Cache the overlapping seven-point foundation stencils along
        // support paths. Full coordinate tags make collisions harmless.
        let cache = std::cell::Cell::from_mut(self.raw_cache.as_mut_slice()).as_slice_of_cells();
        let recipe = self.recipe;
        *self.controls.entry(p).or_insert_with(|| {
            if cache.is_empty() {
                return recipe.knot(p);
            }
            let raw = |q: [i32; 3]| {
                let [x, y, z] = q;
                let slot = &cache[((x & 15) + 16 * (z & 7) + 128 * (y & 127)) as usize];
                let (key, d) = slot.get();
                if key == q {
                    return d;
                }
                let d = recipe.raw_for::<true>(q);
                slot.set((q, d));
                d
            };
            // Only the root needs its full foundation. Other samples
            // in earth::rooted are compared solely against CORE = 28.
            // Below TOP the signed raw neighbours are >= -576. Trend
            // cancels on the symmetric stencil and 16*254 - 6*576 = 608,
            // enough to round to 28. Never cache this lower bound.
            recipe.support(p, |q| {
                if q != p && (-11..earth::TOP - 1).contains(&q[1])
                    && raw(q) - TREND * q[1] >= 254
                {
                    return 28;
                }
                foundation(q, raw) - TREND * q[1]
            }) + TREND * p[1]
        })
    }
    pub fn probe(&mut self, p: [i32; 3]) -> i64 {
        i64::from(interpolate(p, 10, |q| self.control(q))) - i64::from(p[1]) * i64::from(TREND)
    }
    /// Exact Highlands occupancy. Most samples along walking sweeps and
    /// rays are certified by the 16 m controls without hashing all octaves.
    pub(crate) fn highlands_solid(&mut self, p: [i32; 3]) -> bool {
        debug_assert!(self.recipe.highlands);
        let mut d = self.partial(p, 8);
        if earth::enabled() {
            for k in [7, 5, 3] {
                let [neg, pos, _] = earth_remainder(k+1);
                if d > i64::from(neg) || d <= -i64::from(pos) { return d > 0; }
                d += i64::from(self.recipe.detail(p, k));
            }
            return d > 0;
        }
        let mut tail = i64::from(bound(8));
        for k in (LAST..8).rev() {
            if d > tail || d <= -tail {
                return d > 0;
            }
            d += i64::from(self.recipe.detail(p, k));
            tail -= i64::from(amplitude(k) << k);
        }
        d > 0
    }

    /// Exact 8³ occupancy from the eight vertices of one finest cube.
    /// Word z, bit x + 8*y. The caller supplies an aligned field origin.
    pub(crate) fn solid_page(&mut self, origin: [i32; 3]) -> [u64; 8] {
        const _: () = assert!(LAST == 3);
        debug_assert!(origin.iter().all(|v| v & 7 == 0));
        let d: [i64; 8] = std::array::from_fn(|i| {
            let p = std::array::from_fn(|a| origin[a] + (((i >> a) & 1) as i32 * 8));
            self.partial(p, LAST)
        });
        if d.iter().all(|&v| v <= 0) { return [0; 8]; }
        if d.iter().all(|&v| v > 0) { return [u64::MAX; 8]; }

        // All coarser octaves and the trend are affine on these same
        // tetrahedra. At x=0 the vertex chain is 000 -> i -> 110.
        // As x passes min(y,z), then max(y,z), its edge in the chain
        // moves left. Accumulate eight times the density, without rounding.
        std::array::from_fn(|z| {
            let z = z as i64;
            let mut bits = 0;
            for y in 0..8i64 {
                let (i, lo, hi) = if y >= z { (2, z, y) } else { (4, y, z) };
                let mut v = 8 * d[0] + hi * (d[i] - d[0]) + lo * (d[6] - d[i]);
                let mut x = 0;
                for (end, slope) in [(lo, d[7] - d[6]), (hi, d[i + 1] - d[i]), (8, d[1] - d[0])] {
                    while x < end {
                        bits |= u64::from(v > 0) << (x + 8 * y);
                        v += slope;
                        x += 1;
                    }
                }
            }
            bits
        })
    }

    pub fn partial(&mut self, p: [i32; 3], k: u32) -> i64 {
        let coarse = if self.recipe.highlands && k > 8 {
            interpolate(p, 8, |q| sculpt(q, |n| self.control(n)).0)
        } else if self.recipe.highlands {
            interpolate(p, 8, |q| {
                let slot = ((q[0] & 15) + 16 * (q[1] & 15) + 256 * (q[2] & 15)) as usize;
                if self.quarters[slot].0 != q {
                    let d = sculpt(q, |n| self.control(n));
                    self.quarters[slot] = (q, self.recipe.quarter_knot(q, d, |n| self.control(n)));
                }
                self.quarters[slot].1
            })
        } else {
            interpolate(p, 10, |q| self.control(q))
        };
        self.recipe.finish(p, k, coarse)
    }
}
pub fn density(p: [i32; 3], seed: u32) -> i64 {
    Recipe {
        seed,
        oblique: false,
        wild: false,
        highlands: false,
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
            wild: false,
            highlands: false,
        }
        .partial(p, k);
        lo = lo.min(v);
        hi = hi.max(v);
    }
    [lo - bound(k) as i64, hi + bound(k) as i64]
}

#[test]
fn packed_knots_are_lossless_for_all_recipes() {
    for (oblique, wild, highlands) in [
        (false, false, false),
        (true, false, false),
        (true, true, false),
        (true, true, true),
    ] {
        let recipe = Recipe {
            seed: 325,
            oblique,
            wild,
            highlands,
        };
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

#[test]
fn detached_controls_do_not_use_fringe_as_a_bridge() {
    for count in [2, 23, 24] {
        let island = |[x, y, z]: [i32; 3]| {
            if y != 0 || z != 0 {
                return -100;
            }
            if x < 0 {
                return 900;
            }
            if x == 0 {
                return 7;
            }
            if x <= count {
                50
            } else {
                -100
            }
        };
        assert_eq!(supported([0, 0, 0], island), 7);
        for x in 1..=count {
            assert_eq!(
                supported([x, 0, 0], island),
                if count < 24 { -40 } else { 50 }
            );
        }
    }
}

#[test]
fn quarter_edges_obey_signed_control_bounds() {
    for seed in 0..8 {
        let v = |p| (hash(p, seed) & 16383) as i32 - 8192;
        for axis in 0..3 {
            let step = |mut q: [i32; 3]| {
                q[axis] += 1;
                q
            };
            let mut min = i32::MAX;
            let mut max = i32::MIN;
            for mask in 0..8 {
                let q = std::array::from_fn(|i| if i == axis { -1 } else { ((mask >> i) & 1) - 1 });
                let d = v(step(q)) - v(q);
                min = min.min(d);
                max = max.max(d);
            }
            for j in 0..125 {
                let p = [j % 5 - 4, (j / 5) % 5 - 4, j / 25 - 4];
                if p[axis] == 0 {
                    continue;
                }
                let slope = quarter(step(p), v) - quarter(p, v);
                assert!((min..=max).contains(&slope));
            }
        }
    }
}

#[test]
fn unsupported_shelves_are_clear_on_seed_19() {
    let mut field = Sampler::new(Recipe {
        seed: 19,
        oblique: true,
        wild: true,
        highlands: true,
    });
    // The finest 0.5 m simplex lattice refines every preceding octave.
    // Its vertices bound the field at every native cell between them.
    for (lo, hi) in [
        ([-820, 61, 140], [-793, 68, 151]),
        ([-791, 62, 148], [-782, 66, 158]),
        ([-789, 63, 143], [-784, 66, 148]),
    ] {
        let knots = |i: usize| (lo[i] * 16..=hi[i] * 16).step_by(1 << LAST);
        for y in knots(1) {
            for z in knots(2) {
                for x in knots(0) {
                    assert!(field.partial([x, y, z], LAST) <= 0, "rock at {x},{y},{z}");
                }
            }
        }
    }
}

#[test]
fn curve_is_face_local_bounded_and_affine_exact() {
    for x in -8..=8 {
        for y in -4..=4 {
            for z in -4..=4 {
                let q = [x, y, z];
                let flat = |[x, y, z]: [i32; 3]| 117 * x + 33 * y - 197 * z;
                assert_eq!(sculpt(q, flat).0, flat(q));
                let value = |p| (hash(p, 29) & 8191) as i32 - 4096;
                let (result, cap, cliff) = sculpt(q, value);
                assert!((0..=64).contains(&cliff));
                let field = Recipe {
                    seed: 29,
                    oblique: true,
                    wild: true,
                    highlands: true,
                };
                let old = field.raw_quarter(q, (result, cap, 0)) - TREND * y;
                let carved = field.raw_quarter(q, (result, cap, cliff)) - TREND * y;
                let anchored = field.quarter_knot(q, (result, cap, cliff), value) - TREND * y;
                assert!(anchored <= carved);
                if !(-13..=14).contains(&carved) {
                    assert_eq!(anchored, carved);
                }
                assert!(carved <= old);
                assert_eq!(carved.clamp(-15, 15), old.clamp(-15, 15));
                assert!((result - quarter(q, value)).abs() <= CURVE);
                let mut lo = i32::MAX;
                let mut hi = i32::MIN;
                for mask in 0..8 {
                    let p = std::array::from_fn(|axis| (q[axis] + 3 * ((mask >> axis) & 1)) >> 2);
                    let v = 4 * (value(p) - TREND * p[1]);
                    lo = lo.min(v);
                    hi = hi.max(v);
                }
                assert!((lo..=hi).contains(&(result - TREND * y)));
                if hi <= 0 {
                    let positive_tail = bound(8) - ((1 << 8) - (1 << LAST));
                    assert!((cap - TREND * y) * 256 + positive_tail < 0);
                }
                if hi >= 108 {
                    assert!(cap >= result + 93);
                }
            }
        }
    }
}

#[cfg(test)]
#[path = "beam_coverage.rs"]
mod beam_coverage;
