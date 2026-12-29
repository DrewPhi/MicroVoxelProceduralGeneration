//! Earth flower experiments for ./eval. Nothing here changes world generation.
//! All coverages mean visible bloom area, with binary unit radiance. Native
//! shoots use the real density, soil, pigment and climate tests without trees.
//! The other recipes use 16×16 sites per 4 m plot on a flat, fertile bed.
use super::*;
use frontier_world::highlands;
use std::time::Instant;

#[path = "flower_spatial.rs"]
mod spatial;

const SIDE: i32 = 64;
const AREA: usize = (SIDE * SIDE) as usize;
const LEAF: u8 = 1;
const BLOOM: u8 = 2;
const CORE: u8 = 3;
const WALL: u8 = 4;
const HEIGHT: i32 = MAX_SHOOT + 1;

#[derive(Clone, PartialEq, Eq)]
struct Plot(Vec<u8>);

impl Plot {
    fn new() -> Self {
        Self(vec![0; AREA * HEIGHT as usize])
    }

    fn cell(&mut self, x: i32, y: i32, z: i32) -> &mut u8 {
        assert!((0..SIDE).contains(&x) && (0..HEIGHT).contains(&y) && (0..SIDE).contains(&z));
        &mut self.0[x as usize + z as usize * SIDE as usize + y as usize * AREA]
    }

    fn top(&self) -> Vec<u8> {
        (0..AREA)
            .map(|i| {
                self.0[i..]
                    .iter()
                    .step_by(AREA)
                    .rev()
                    .copied()
                    .find(|&m| m != 0)
                    .unwrap_or_default()
            })
            .collect()
    }
}

fn flower(m: u8) -> bool {
    matches!(m, BLOOM | CORE)
}
fn flowers(top: &[u8]) -> usize {
    top.iter().filter(|&&m| flower(m)).count()
}

// B0. Build the native overhead reference for an isolated patch of
// understory. A profile is used only to locate the uppermost visible
// support in the actual 3D field. Vertical alignment preserves coverage.
fn native(seed: u64, x: i32, z: i32) -> Plot {
    let recipe = highlands::recipe(seed);
    let origin = ((IVec3::new(x, 0, z) >> 10u32) - IVec3::splat(112)).with_y(-24);
    let mut climate = Vec::new();
    habitat::climate(origin, &mut climate, recipe.seed);
    let audit = habitat::Audit {
        recipe,
        origin,
        climate: &climate,
        atlas: &[],
    };
    let mut sampler = field::Sampler::new(recipe);
    let mut plot = Plot::new();
    for dz in 0..SIDE {
        for dx in 0..SIDE {
            let (x, z) = (x + dx, z + dz);
            let h = highlands::column(seed, x.into(), z.into()).ground_top as i32;
            for y in 0..MAX_SHOOT {
                let p = IVec3::new(x, h - highlands::DATUM + y, z);
                let cell = Cell {
                    x: x.into(),
                    y: (h + y).into(),
                    z: z.into(),
                };
                if let Some(v) = shoot(&audit, &mut sampler, p, cell, None) {
                    *plot.cell(dx, y, dz) = if v.material == Material::Flower {
                        BLOOM
                    } else {
                        LEAF
                    };
                }
            }
        }
    }
    plot
}

#[test]
#[ignore = "requires FRONTIER_EARTH=1"]
fn earth_shoot_optics_native_area() {
    assert!(field::earth::enabled());
    let mut totals = [0usize; 3];
    for (name, seed, x, z) in [
        ("flowers", 3744885251, 11150, 19104),
        ("heather", 1669405314, -74112, 28412),
        ("scarlet", 1006321518, 78720, -37393),
        ("poppy", 1284063008, 81455, -8679),
    ] {
        let start = Instant::now();
        let top = native(seed, x * 16, z * 16).top();
        let cost = start.elapsed();
        let n = flowers(&top);
        let mut mask = [0u64; SIDE as usize];
        for (i, &m) in top.iter().enumerate() {
            if flower(m) {
                mask[i / 64] |= 1 << (i % 64);
            }
        }
        // Exact 1 m fractions from binary row masks. Compare the central
        // point and the mean for the entire 4 m plot to these fractions.
        let mut center_error = 0usize;
        let mut mean_error = 0usize;
        let mut check = 0;
        for z in (0..64).step_by(16) {
            for x in (0..64).step_by(16) {
                let sum = mask[z..z + 16]
                    .iter()
                    .map(|row| ((row >> x) & 0xffffu64).count_ones() as usize)
                    .sum::<usize>();
                let brute = (z..z + 16)
                    .map(|r| flowers(&top[r * 64 + x..r * 64 + x + 16]))
                    .sum::<usize>();
                assert_eq!(sum, brute);
                check += sum;
                center_error += sum.abs_diff(256 * usize::from(flower(top[(z + 8) * 64 + x + 8])));
                mean_error += (16 * sum).abs_diff(n);
            }
        }
        assert_eq!(check, n);
        totals[0] += n;
        totals[1] += center_error;
        totals[2] += mean_error;
        println!("B0 {name} tops {n}/4096, 1m bloom MAE center {:.4}, plot mean {:.4}, source+profile {cost:?}",
            center_error as f64/4096., mean_error as f64/65536.);
    }
    assert!(totals[0] > 0 && totals[1] > 0);
}

// B1. Each active site gets a 5-cell head, a single spike or an
// asymmetric 4-cell cluster. A center/leaf color can vary independently.
const MASS: [usize; 3] = [5, 1, 4];
#[derive(Clone, Copy)]
struct Families([u16; 3]);

impl Families {
    fn from_key(key: u32) -> Self {
        // Draw unequal counts. These are recipe parameters, not an
        // attempt to match the existing world's conditional distribution.
        Self([
            32 + (key & 63) as u16,
            16 + ((key >> 6) & 31) as u16,
            16 + ((key >> 11) & 63) as u16,
        ])
    }
    fn count(self) -> usize {
        self.0
            .into_iter()
            .zip(MASS)
            .map(|(k, area)| usize::from(k) * area)
            .sum()
    }
    fn class(self, mut rank: u16) -> Option<usize> {
        for (i, n) in self.0.into_iter().enumerate() {
            if rank < n {
                return Some(i);
            }
            rank -= n;
        }
        None
    }
}

// B2. A keyed four-round Feistel permutation over the 256 site indices.
// Check distribution against independent draws before using in a world.
fn rank(key: u32, index: u16) -> u16 {
    let (mut l, mut r) = (index >> 4, index & 15);
    for round in 0..4 {
        let f = highlands::recipe(key.into()).site_hash([round, i32::from(r), 0], 0);
        (l, r) = (r, l ^ (f & 15) as u16);
    }
    (l << 4) | r
}

// Conditional allocation challenger. Inverse CDF for a hypergeometric
// split, using a recurrence instead of factorials. At N<=256 the terms
// fit in f64. Research CPU control only, not an authoritative recipe.
fn split(n: u16, k: u16, left: u16, draw: u32) -> u16 {
    let low = k.saturating_sub(n - left);
    let high = k.min(left);
    let ratio = |i: u16| {
        f64::from(left - i) * f64::from(k - i)
            / (f64::from(i + 1) * f64::from(n - left + i + 1 - k))
    };
    let mut total = 1.;
    let mut w = 1.;
    for i in low..high {
        w *= ratio(i);
        total += w;
    }
    let mut u = (draw as f64 + 0.5) / 4294967296. * total;
    w = 1.;
    for i in low..high {
        if u < w {
            return i;
        }
        u -= w;
        w *= ratio(i);
    }
    high
}

fn recursive_class(key: u32, mut families: Families, index: u16) -> Option<usize> {
    let mut cap = 256;
    let mut node = 1;
    // Alternate x and z to split 16×16 sites into contiguous children.
    for b in [3, 7, 2, 6, 1, 5, 0, 4] {
        let right = index >> b & 1;
        let mut left = cap / 2;
        let mut room = cap;
        for (i, k) in families.0.iter_mut().enumerate() {
            let allocated = split(
                room,
                *k,
                left,
                highlands::recipe(key.into()).site_hash([node, i as i32, 0], 0),
            );
            left -= allocated;
            room -= *k;
            *k = if right == 0 {
                allocated
            } else {
                *k - allocated
            };
        }
        cap /= 2;
        node = node * 2 + i32::from(right);
    }
    families.class(0)
}

#[test]
#[ignore = "requires FRONTIER_EARTH=1"]
fn earth_shoot_optics_counts() {
    assert!(field::earth::enabled());
    let trials = 256;
    let mut point_values = [0.; 3];
    for method in 0..3 {
        // Timed queries intentionally exclude habitat, geometry, and
        // validation. All three use the same plot-level counts.
        let classify = |key: u32, families: Families, j: u16| match method {
            0 => families.class(
                (highlands::recipe(key.into()).site_hash([j.into(), 0, 0], 272) & 255) as u16,
            ),
            1 => families.class(rank(key, j)),
            _ => recursive_class(key, families, j),
        };
        let shapes =
            |key: u32| Families::from_key(highlands::recipe(key.into()).site_hash([1, 0, 4], 272));
        let start = Instant::now();
        for key in 0..trials {
            let families = shapes(key);
            for j in 0..256 {
                std::hint::black_box(classify(key, families, j));
            }
        }
        point_values[method] = start.elapsed().as_secs_f64() * 1e9 / (256 * trials) as f64;
        let mut n = 0;
        let mut pairs = 0;
        let mut edge_pairs = 0;
        let mut expected = 0.;
        for key in 0..trials {
            let families = shapes(key);
            let mut occupied = [false; 256];
            let mut counts = [0; 3];
            let mut seen = [false; 256];
            let mut passes = 0;
            for j in 0..256u16 {
                let site = classify(key, families, j);
                if method == 1 {
                    let r = rank(key, j);
                    assert!(!seen[r as usize]);
                    seen[r as usize] = true;
                    // A threshold varying from 47 to 49 percent in
                    // units of 1/256, with a jitter per rank stratum.
                    let jitter =
                        highlands::recipe(key.into()).site_hash([0, 0, j.into()], 273) % 100;
                    passes +=
                        usize::from(100 * u32::from(r) + jitter < 47 * 256 + 2 * u32::from(j));
                }
                if let Some(class) = site {
                    counts[class] += 1;
                    occupied[j as usize] = true;
                    n += 1;
                }
            }
            if method > 0 {
                assert_eq!(counts, families.0);
            }
            if method == 1 {
                assert!((120..=126).contains(&passes));
            }
            let k = counts.into_iter().sum::<u16>() as f64;
            expected += k * (k - 1.) / (256. * 255.);
            for i in 0..256 {
                for step in [1, 16] {
                    let near = i + step;
                    if near >= 256 || (step == 1 && near % 16 == 0) {
                        continue;
                    }
                    if occupied[i] && occupied[near] {
                        pairs += 1;
                        if (step == 1 && near % 16 == 8) || (step == 16 && near / 16 == 8) {
                            edge_pairs += 1;
                        }
                    }
                }
            }
        }
        println!(
            "B2 {} {n} plants, paired sites observed {:.5}, expected {:.5}, central split {:.5}",
            ["direct", "rank", "conditional"][method],
            pairs as f64 / (480 * trials) as f64,
            expected / trials as f64,
            edge_pairs as f64 / (32 * trials) as f64
        );
    }
    println!("B2 ns per family classification only {point_values:.2?}");
}

// B3. Countable forms with attached lateral leaves and three types
// of head. The 4×4 lattice owns roots only. Relaxing the fit allows
// every phase and a leaning stem, including across plot boundaries.
fn plant(class: usize, h: u32, fitted: bool, mut visit: impl FnMut(i32, i32, i32, u8)) {
    let height = [4, 9, 6][class] + ((h >> 8) & 1) as i32;
    let bend = i32::from(!fitted && h & 16 != 0);
    let axis = |x: i32, z: i32| match h & 3 {
        0 => (x, z),
        1 => (-z, x),
        2 => (-x, -z),
        _ => (z, -x),
    };
    let mut put = |x, y, z, m| {
        let (u, v) = axis(x, z);
        visit(u, y, v, m)
    };
    for y in 0..height {
        let x = if y < height / 2 { 0 } else { bend };
        put(x, y, 0, LEAF);
        if y == height / 2 {
            put(0, y, 0, LEAF);
        }
        if y == 1 {
            put(-1, y, 0, LEAF);
        }
        if y == height - 2 {
            put(x, y, 1, LEAF);
        }
    }
    put(bend, height, 0, CORE);
    match class {
        0 => {
            for (u, v) in [(-1, 0), (1, 0), (0, -1), (0, 1)] {
                put(bend + u, height, v, BLOOM);
            }
        }
        1 => {
            for y in height - 2..height {
                put(bend, y, 0, BLOOM);
            }
        }
        _ => {
            put(bend + 1, height, 0, BLOOM);
            put(bend + 1, height - 1, 0, LEAF);
            put(bend + 1, height - 1, 1, BLOOM);
            put(bend, height, 1, BLOOM);
        }
    }
}

// Locations are addressed in global quarter-meter sites. Use independent
// coordinate phases because signed XOR hashes can reflect through zero.
fn key(seed: u32, px: i32, pz: i32) -> u32 {
    highlands::recipe(seed.into()).site_hash([px + 171, 41, pz - 591], 287)
}

fn ranked_site(seed: u32, x: i32, z: i32) -> Option<(usize, u32)> {
    let k = key(seed, x >> 4, z >> 4);
    let index = ((x & 15) + 16 * (z & 15)) as u16;
    let class = Families::from_key(k).class(rank(k, index))?;
    let h = highlands::recipe(k.into()).site_hash([x & 15, 1, z & 15], 288);
    Some((class, h))
}

// Re-evaluate any rectangular subregion directly, without consulting
// a neighboring plot. Max material priority resolves overlaps for this
// binary appearance fixture. A real entity query also needs owner IDs.
fn stamp(
    plot: &mut Plot,
    seed: u32,
    px: i32,
    pz: i32,
    fitted: bool,
    cut: bool,
    xs: std::ops::Range<i32>,
) {
    stamp_with(plot, px * 16, pz * 16, fitted, cut, xs, |x, z| {
        ranked_site(seed, x, z)
    })
}

fn stamp_with(
    plot: &mut Plot,
    sx: i32,
    sz: i32,
    fitted: bool,
    cut: bool,
    xs: std::ops::Range<i32>,
    site: impl Fn(i32, i32) -> Option<(usize, u32)>,
) {
    let halo = i32::from(!fitted);
    for z in -halo..16 + halo {
        for x in (xs.start >> 2) - halo..=(xs.end - 1 >> 2) + halo {
            let Some((class, h)) = site(sx + x, sz + z) else {
                continue;
            };
            let phase = |h: u32| {
                if fitted {
                    1 + (h & 1) as i32
                } else {
                    (h & 3) as i32
                }
            };
            let rx = x * 4 + phase(h >> 12);
            let rz = z * 4 + phase(h >> 16);
            if cut && (rx - 32).abs() <= 5 && (rz - 32).abs() <= 8 {
                continue;
            }
            plant(class, h, fitted, |u, y, v, m| {
                let (i, j) = (rx + u, rz + v);
                if xs.contains(&i) && (0..SIDE).contains(&j) {
                    let slot = plot.cell(i, y, j);
                    *slot = (*slot).max(m);
                }
            });
        }
    }
}

#[test]
#[ignore = "requires FRONTIER_EARTH=1"]
fn earth_shoot_optics_overlap_and_edits() {
    let mut err = 0;
    let mut peak = 0;
    let mut before = 0;
    let mut after = 0;
    let mut phases = [[0usize; 16]; 2];
    for seed in [0, 44, 3744885251, u32::MAX] {
        for px in -4..4 {
            for pz in -4..4 {
                let sum = Families::from_key(key(seed, px, pz)).count();
                for fitted in [true, false] {
                    let mut plot = Plot::new();
                    stamp(&mut plot, seed, px, pz, fitted, false, 0..SIDE);
                    let top = plot.top();
                    let n = flowers(&top);
                    for (i, &m) in top.iter().enumerate() {
                        if flower(m) {
                            phases[usize::from(!fitted)][(i & 3) + 4 * ((i / 64) & 3)] += 1;
                        }
                    }
                    if fitted {
                        assert_eq!(sum, n);
                        continue;
                    }
                    err += n.abs_diff(sum);
                    peak = peak.max(n.abs_diff(sum));
                    before += sum;
                    after += n;
                    // Reconstruct in reverse order, including a non-site-aligned split.
                    let mut pieces = Plot::new();
                    stamp(&mut pieces, seed, px, pz, false, false, 29..SIDE);
                    stamp(&mut pieces, seed, px, pz, false, false, 0..29);
                    assert!(plot == pieces);
                    // Destroy roots, clear only the affected columns plus
                    // maximum plant reach. Check against a fresh generation.
                    for z in 0..SIDE {
                        for x in 25..40 {
                            for y in 0..HEIGHT {
                                *plot.cell(x, y, z) = 0;
                            }
                        }
                    }
                    stamp(&mut plot, seed, px, pz, false, true, 25..40);
                    let mut full = Plot::new();
                    stamp(&mut full, seed, px, pz, false, true, 0..SIDE);
                    assert!(plot == full);
                }
            }
        }
    }
    for phases in phases {
        println!(
            "B3 phase occupancy %. {:?}",
            phases.map(|n| n as f64 * 100. / 65536.)
        );
    }
    println!("B1+B3 256 plots exact fitted mass {before}, free {after}, abs plot coverage error mean {:.5}, max {:.5}",
        err as f64/(256.*4096.),peak as f64/4096.);
}

// Project along +X from above. Each voxel covers an interval in
// u=x+t*y on the support plane (t=tan(theta)). These are exact interval
// lengths for this rational shear. Higher layers win, then smaller X.
// The adjacent plot supplies *all* foreground for the tested angles.
const UNIT: i32 = 1024;
fn project(
    left: &Plot,
    now: &Plot,
    t: i32,
    mut paint: impl FnMut(i32, i32, i32, u8, bool, i32),
) -> i64 {
    assert!(MAX_SHOOT * t <= SIDE * UNIT);
    let mut mass = 0i64;
    let mut gaps = Vec::new();
    for z in 0..SIDE {
        gaps.clear();
        gaps.push((0, SIDE * UNIT));
        for y in (0..HEIGHT).rev() {
            for x in -SIDE..SIDE {
                let src = if x < 0 { left } else { now };
                let m = src.0[(x.rem_euclid(SIDE) + z * SIDE) as usize + y as usize * AREA];
                if m == 0 {
                    continue;
                }
                let start = x * UNIT + t * y;
                let edge = start + t;
                let end = edge + UNIT;
                for i in (0..gaps.len()).rev() {
                    let (a, b) = gaps[i];
                    let (lo, hi) = (a.max(start), b.min(end));
                    if hi <= lo {
                        continue;
                    }
                    gaps.swap_remove(i);
                    if a < lo {
                        gaps.push((a, lo));
                    }
                    if hi < b {
                        gaps.push((hi, b));
                    }
                    if flower(m) {
                        mass += i64::from(hi - lo);
                    }
                    if lo < edge {
                        paint(z, lo, edge.min(hi), m, true, y);
                    }
                    if edge < hi {
                        paint(z, lo.max(edge), hi, m, false, y);
                    }
                }
            }
        }
        for &(a, b) in &gaps {
            paint(z, a, b, 0, false, -1);
        }
    }
    mass
}

fn generate(seed: u32, px: i32, fitted: bool, cut: bool) -> Plot {
    let mut plot = Plot::new();
    stamp(&mut plot, seed, px, 0, fitted, cut, 0..SIDE);
    plot
}

#[test]
#[ignore = "requires FRONTIER_EARTH=1"]
fn earth_shoot_optics_oblique() {
    let mut mass = [0.; 4];
    let mut error = [0.; 4];
    let mut prediction = [0.; 4];
    let mut local_error = [0.; 4];
    let mut peak = [0.0f64; 4];
    let mut ns = [0.; 4];
    let mut wall = Plot::new();
    let empty = Plot::new();
    // Test analytic occlusion with a wall one cell thick and eight tall.
    for z in 0..SIDE {
        for y in 0..8 {
            *wall.cell(0, y, z) = BLOOM;
        }
    }
    for (j, t) in [0, 591, 1774, 5807].into_iter().enumerate() {
        let w = project(&empty, &wall, t, |_, _, _, _, _, _| {});
        assert_eq!(w, i64::from(SIDE * (UNIT + 8 * t)));
        let table = response(t);
        // Amortize direction lookup. Include both plot keys and counts.
        let start = Instant::now();
        for seed in 0..65536 {
            std::hint::black_box(estimate(
                &table,
                t,
                Families::from_key(key(seed, -1, 0)),
                Families::from_key(key(seed, 0, 0)),
            ));
        }
        ns[j] = start.elapsed().as_secs_f64() * 1e9 / 65536.;
        for seed in 0..32 {
            let left = generate(seed, -1, false, false);
            let plot = generate(seed, 0, false, false);
            let mut area = 0;
            let mut tiles = [0; 16];
            let bloom = project(&left, &plot, t, |z, a, b, m, _, _| {
                area += b - a;
                if flower(m) {
                    let width = 16 * UNIT;
                    for i in a / width..=(b - 1) / width {
                        tiles[(z / 16 * 4 + i) as usize] +=
                            b.min((i + 1) * width) - a.max(i * width);
                    }
                }
            });
            assert_eq!(tiles.iter().sum::<i32>() as i64, bloom);
            assert_eq!(area, AREA as i32 * UNIT);
            let top = flowers(&plot.top()) as i64 * i64::from(UNIT);
            if t == 0 {
                assert_eq!(bloom, top);
            }
            let est = estimate(
                &table,
                t,
                Families::from_key(key(seed, -1, 0)),
                Families::from_key(key(seed, 0, 0)),
            );
            let delta = (est - bloom as f64 / (AREA as f64 * f64::from(UNIT))).abs();
            prediction[j] += delta / 32.;
            for tile in tiles {
                local_error[j] +=
                    (est - f64::from(tile) / f64::from(256 * UNIT)).abs() / (32. * 16.);
            }
            peak[j] = peak[j].max(delta);
            mass[j] += bloom as f64 / (32. * AREA as f64 * f64::from(UNIT));
            error[j] += bloom.abs_diff(top) as f64 / (32. * AREA as f64 * f64::from(UNIT));
        }
    }
    println!("B3 oblique bloom fractions at 0,30,60,80 degrees {mass:.4?}, absolute error using exact overhead {error:.4?}");
    println!("B3 directional count model MAE {prediction:.4?}, max {peak:.4?}, 1m MAE reusing 4m estimate {local_error:.4?}");
    println!("B3 ns per directional plot, warm table {ns:.1?}");
    diagnostic_png();
}

// 3×2 unlit orthographic inspection sheet. Fixed footprint on the
// ground (foreshortening removed). Supersampling is unnecessary here
// because the analytical horizontal spans are composited by area.
fn diagnostic_png() {
    let seed = 44;
    let left = generate(seed, -1, false, false);
    let top = generate(seed, 0, false, false);
    let fitted = generate(seed, 0, true, false);
    let native = native(3744885251, 11150 * 16, 19104 * 16);
    let cut = generate(seed, 0, false, true);
    let mut wall = cut.clone();
    for z in 0..SIDE {
        for y in 0..11 {
            if (27..37).contains(&z) && y < 8 {
                continue;
            }
            *wall.cell(29, y, z) = WALL;
        }
    }
    const SCALE: i32 = 6;
    let length = SIDE * SCALE;
    let width = 3 * length;
    let mut pixels = vec![0; (width * 2 * length * 3) as usize];
    for (index, (plot, t)) in [
        (&native, 0),
        (&fitted, 0),
        (&top, 0),
        (&top, 1774),
        (&cut, 1774),
        (&wall, 1774),
    ]
    .into_iter()
    .enumerate()
    {
        let mut image = vec![[0i32; 3]; (length * SIDE) as usize];
        project(&left, plot, t, |z, start, end, m, side, _| {
            let palette = [
                [46, 75, 38],
                [117, 156, 57],
                [255, 192, 48],
                [241, 92, 30],
                [153, 157, 162],
            ];
            let rgb = palette[m as usize].map(|c| if side { c * 2 / 3 } else { c });
            for x in start * SCALE / UNIT..=(end * SCALE - 1) / UNIT {
                let area = ((x + 1) * UNIT).min(end * SCALE) - (x * UNIT).max(start * SCALE);
                let pixel = &mut image[(z * length + x) as usize];
                for i in 0..3 {
                    pixel[i] += area * rgb[i];
                }
            }
        });
        let u = index as i32 % 3 * length;
        let v = index as i32 / 3 * length;
        for y in 0..length {
            for x in 0..length {
                let i = 3 * ((v + y) * width + u + x) as usize;
                let color = image[(y / SCALE * length + x) as usize];
                pixels[i..i + 3].copy_from_slice(&color.map(|v| (v / UNIT) as u8));
            }
        }
    }
    write_png("coverage.png", width, 2 * length, &pixels);
}

fn write_png(name: &str, width: i32, height: i32, pixels: &[u8]) {
    let folder =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../output/engine/eval/flowers");
    std::fs::create_dir_all(&folder).unwrap();
    let file = std::fs::File::create(folder.join(name)).unwrap();
    let mut image = png::Encoder::new(file, width as u32, height as u32);
    image.set_color(png::ColorType::Rgb);
    image.set_depth(png::BitDepth::Eight);
    image
        .write_header()
        .unwrap()
        .write_image_data(pixels)
        .unwrap();
}

// Experimental analytical predictor for a full plot. Average exact
// *isolated* projected areas by organ height and class over all 16
// equally probable changes of posture. Includes self-occlusion. No
// plot or seed is needed to construct this tiny direction table.
type LayerTable = [[[f64; 2]; 3]; HEIGHT as usize];
fn response(t: i32) -> LayerTable {
    let mut weights = [[[0.; 2]; 3]; HEIGHT as usize];
    let empty = Plot::new();
    for class in 0..3 {
        for i in 0..16 {
            let h = i & 3 | ((i & 4) << 2) | ((i & 8) << 5);
            let mut single = Plot::new();
            plant(class, h, false, |x, y, z, m| {
                let cell = single.cell(x + 32, y, z + 32);
                *cell = (*cell).max(m);
            });
            // Projection can spill into the next plot at grazing angles.
            for (a, b) in [(&empty, &single), (&single, &empty)] {
                project(a, b, t, |_, u, v, m, _, y| {
                    if m != 0 {
                        weights[y as usize][class][usize::from(flower(m))] +=
                            f64::from(v - u) / (16. * f64::from(UNIT) * AREA as f64);
                    }
                });
            }
        }
    }
    weights
}

// Approximate intersections between plants as independent extinction
// within each height. Weight root counts by the fraction of the sheared
// footprint falling in each plot. No native geometry queries at runtime.
// Independence is deliberately challenged by the exact measurements.
fn estimate(table: &LayerTable, t: i32, left: Families, now: Families) -> f64 {
    compose(table, |y| {
        let w = ((y as f64 + 0.5) * f64::from(t) / f64::from(SIDE * UNIT)).min(1.);
        std::array::from_fn(|i| w * f64::from(left.0[i]) + (1. - w) * f64::from(now.0[i]))
    })
}

fn compose(table: &LayerTable, counts: impl Fn(usize) -> [f64; 3]) -> f64 {
    let (mut clear, mut color) = (1., 0.);
    for (y, layer) in table.iter().enumerate().rev() {
        let quantity = counts(y);
        let (mut tau, mut bloom) = (0., 0.);
        for (i, &[stem, head]) in layer.iter().enumerate() {
            let n = quantity[i];
            tau += n * (stem + head);
            bloom += n * head;
        }
        if tau > 0. {
            let pass = (-tau).exp();
            color += clear * (1. - pass) * bloom / tau;
            clear *= pass;
        }
    }
    color
}
