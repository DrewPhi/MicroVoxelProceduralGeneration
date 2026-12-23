//! Experimental volumetric source. Integer coordinates address voxel centres.
//! Each octave interpolates independent 3D values over the six tetrahedra
//! selected by the ordering of the three local coordinates.
pub const FIRST: u32 = 14; // 1024 metres
pub const LAST: u32 = 3; // 0.5 metres
pub const TREND: i32 = 192;
pub fn amplitude(k: u32) -> i32 {
    128 >> ((FIRST - k) / 3)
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
pub fn octave(p: [i32; 3], k: u32, seed: u32) -> i32 {
    let n = 1 << k;
    let mut q = p.map(|v| v >> k);
    let a = amplitude(k);
    let value = |q| (hash(q, seed ^ k.wrapping_mul(0x27d4eb2d)) as i32 & (2 * a - 1)) - a;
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
pub fn density(p: [i32; 3], seed: u32) -> i64 {
    -i64::from(p[1]) * i64::from(TREND)
        + (LAST..=FIRST)
            .map(|k| i64::from(octave(p, k, seed)))
            .sum::<i64>()
}
pub fn bound(k: u32) -> i32 {
    (LAST..k).map(|j| amplitude(j) << j).sum()
}

/// On a dyadically aligned cube of side 2^k, all coarser tetrahedra
/// subdivide conformingly. Extrema of their sum occur at its corners.
/// The unresolved tail is bounded by the absolute octave amplitudes.
pub fn bounds(origin: [i32; 3], k: u32, seed: u32) -> [i64; 2] {
    assert!((LAST..=FIRST).contains(&k) && origin.iter().all(|v| v & ((1 << k) - 1) == 0));
    let mut lo = i64::MAX;
    let mut hi = i64::MIN;
    for i in 0..8 {
        let p = std::array::from_fn(|axis| origin[axis] + (((i >> axis) & 1) << k));
        let v = -i64::from(p[1]) * i64::from(TREND)
            + (k..=FIRST)
                .map(|j| i64::from(octave(p, j, seed)))
                .sum::<i64>();
        lo = lo.min(v);
        hi = hi.max(v);
    }
    [lo - bound(k) as i64, hi + bound(k) as i64]
}
