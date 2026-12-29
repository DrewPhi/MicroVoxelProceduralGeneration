//! Opt-in coverage experiment (./eval quick optics). Each 8 m beam looks
//! along the Z axis through an aligned 128³ Earth block. A bit is the entire
//! projected square of one native column. This is a silhouette, not a first
//! hit, a shaded color, or a general perspective beam.

use super::{earth, earth_remainder, Sampler, LAST};

const N: usize = u128::BITS as usize;
type Mask = [u128; N];

fn span(begin: usize, end: usize) -> u128 {
    if begin >= end {
        0
    } else {
        (u128::MAX << begin) & (u128::MAX >> (N - end))
    }
}

#[derive(Clone)]
struct Coverage {
    certain: Mask,
    possible: Mask,
}

impl Coverage {
    fn empty() -> Self {
        Self {
            certain: [0; N],
            possible: [0; N],
        }
    }

    // The union across slabs is the OR of their projected masks. Cuts
    // can reveal hidden solids, so replace dirty columns, never XOR them.
    fn repair(&mut self, field: &mut Sampler, origin: [i32; 3], edits: &[Edit]) {
        let mut dirty = [0u128; N];
        for e in edits {
            for row in &mut dirty[e.lo[1]..e.hi[1]] {
                *row |= span(e.lo[0], e.hi[0]);
            }
        }
        for (y, mut row) in dirty.into_iter().enumerate() {
            while row != 0 {
                let x = row.trailing_zeros() as usize;
                row &= row - 1;
                let hit = (0..N).any(|z| {
                    let p = [x, y, z];
                    edits.iter().rev().find(|e| e.contains(p)).map_or_else(
                        || field.highlands_solid(std::array::from_fn(|i| origin[i] + p[i] as i32)),
                        |e| e.fill,
                    )
                });
                let bit = 1u128 << x;
                self.certain[y] &= !bit;
                self.possible[y] &= !bit;
                if hit {
                    self.certain[y] |= bit;
                    self.possible[y] |= bit;
                }
            }
        }
    }
}

#[derive(Clone, Copy)]
struct Edit {
    lo: [usize; 3],
    hi: [usize; 3],
    fill: bool,
}

impl Edit {
    fn contains(&self, p: [usize; 3]) -> bool {
        (0..3).all(|a| (self.lo[a]..self.hi[a]).contains(&p[a]))
    }
}

// Integer density numerator at a projected breakpoint, in units of 1/n.
// Occupancy is strictly positive. Intersect the row with all four <=
// half planes to obtain the complement of the projected solid.
#[derive(Clone, Copy)]
struct Plane {
    dx: i64,
    dy: i64,
    c: i64,
}

fn clear_interval(planes: &[Plane], y: i64, mut lo: i64, mut hi: i64, threshold: i64) -> u128 {
    for &Plane { dx, dy, c } in planes {
        let b = threshold - (c + y * dy);
        if dx > 0 {
            hi = hi.min(b.div_euclid(dx) + 1);
        } else if dx < 0 {
            lo = lo.max(-b.div_euclid(-dx));
        } else if b < 0 {
            return 0;
        }
        if lo >= hi {
            return 0;
        }
    }
    span(lo as usize, hi as usize)
}

// On either triangle let u=max(x,y), v=min(x,y). As z increases the
// simplex changes at z=v and z=u. The exact maximum over integer z in
// [0,n) must occur at z=0, v, u or n-1. The last endpoint matters for
// the half-open voxel block. No half-cell expansion is needed because
// the orthographic pixel footprints exactly tile the native faces.
fn envelope(d: [i64; 8], n: i64, x_major: bool) -> [Plane; 4] {
    let u = if x_major { 1 } else { 2 };
    let plane = |a, b, c| {
        let (dx, dy) = if x_major { (a, b) } else { (b, a) };
        Plane { dx, dy, c }
    };
    let c = n * d[0];
    [
        plane(d[u] - d[0], d[3] - d[u], c),
        plane(d[u] - d[0], d[7] - d[u], c),
        plane(d[u + 4] - d[0], d[7] - d[u + 4], c),
        plane(
            d[u + 4] - d[4],
            d[7] - d[u + 4],
            c + (n - 1) * (d[4] - d[0]),
        ),
    ]
}

#[derive(Default)]
struct Work {
    cubes: usize,
    mixed: usize,
    rows: usize,
}

fn project(field: &mut Sampler, origin: [i32; 3], level: u32, work: &mut Work) -> Coverage {
    // At level 8 use an aligned 8 m subcube of the 16 m field. Dyadic
    // subdivision preserves the coarse simplex planes.
    let n = (1usize << level).min(N);
    let [neg, pos, _] = earth_remainder(level);
    let neg = i64::from(neg);
    let pos = i64::from(pos);
    let mut out = Coverage::empty();
    for y in (0..N).step_by(n) {
        for x in (0..N).step_by(n) {
            let bits = span(x, x + n);
            for z in (0..N).step_by(n) {
                if out.certain[y..y + n].iter().all(|row| row & bits == bits) {
                    break;
                }
                work.cubes += 1;
                let d = std::array::from_fn(|i| {
                    let p = std::array::from_fn(|a| {
                        origin[a] + ([x, y, z][a] + ((i >> a) & 1) * n) as i32
                    });
                    field.partial(p, level)
                });
                if d.iter().all(|&v| v <= -pos) {
                    continue;
                }
                if d.iter().all(|&v| v > neg) {
                    for r in y..y + n {
                        out.certain[r] |= bits;
                        out.possible[r] |= bits;
                    }
                    break;
                }
                work.mixed += 1;
                let side = n as i64;
                let major = envelope(d, side, true);
                let minor = envelope(d, side, false);
                for r in y..y + n {
                    if out.certain[r] & bits == bits {
                        continue;
                    }
                    work.rows += 1;
                    let j = (r - y) as i64;
                    let covered = |threshold| {
                        let clear = clear_interval(&major, j, j, side, threshold)
                            | clear_interval(&minor, j, 0, j, threshold);
                        bits & !(clear << x)
                    };
                    let full = covered(neg * side);
                    out.certain[r] |= full;
                    out.possible[r] |= if level == LAST {
                        full
                    } else {
                        covered(-pos * side)
                    };
                }
            }
        }
    }
    out
}

// Independent native reference. Rasterize all 8³ pages, then apply
// ordered box edits to each slice, including partial pages at boundaries.
fn native(field: &mut Sampler, origin: [i32; 3], edits: &[Edit]) -> Mask {
    let mut out = [0u128; N];
    for z in (0..N).step_by(8) {
        let mut slices = [[0u128; N]; 8];
        for y in (0..N).step_by(8) {
            for x in (0..N).step_by(8) {
                let p = std::array::from_fn(|a| origin[a] + [x, y, z][a] as i32);
                for (layer, page) in slices.iter_mut().zip(field.solid_page(p)) {
                    for b in 0..8 {
                        layer[y + b] |= u128::from((page >> (8 * b)) & 255) << x;
                    }
                }
            }
        }
        for (i, layer) in slices.iter_mut().enumerate() {
            for e in edits {
                if (e.lo[2]..e.hi[2]).contains(&(z + i)) {
                    let bits = span(e.lo[0], e.hi[0]);
                    for row in &mut layer[e.lo[1]..e.hi[1]] {
                        if e.fill {
                            *row |= bits;
                        } else {
                            *row &= !bits;
                        }
                    }
                }
            }
            for (row, cells) in out.iter_mut().zip(layer) {
                *row |= *cells;
            }
        }
    }
    out
}

#[derive(Default)]
struct Stats {
    beams: u32,
    mixed: u32,
    exact: u32,
    tight: u32,
    width: u32,
}

impl Stats {
    fn add(&mut self, area: u32, lo: u32, hi: u32, actual: u32) {
        self.beams += 1;
        if lo == hi {
            self.exact += 1;
        }
        if actual > 0 && actual < area {
            self.mixed += 1;
            self.width += hi - lo;
            if (hi - lo) * 255 <= area {
                self.tight += 1;
            }
        }
    }
}

fn verify(out: &Coverage, native: &Mask) {
    for (y, &exact) in native.iter().enumerate() {
        assert_eq!(out.certain[y] & !exact, 0, "false positive at row {y}");
        assert_eq!(exact & !out.possible[y], 0, "false negative at row {y}");
    }
}

fn sample(field: &mut Sampler, [x, z]: [i32; 2]) -> [i32; 3] {
    // Choose a real sign change. Bisection may land on any one of
    // several surfaces and makes no assumption about monotonic terrain.
    let mut lo = -24 * 1024;
    let mut hi = earth::TOP * 1024;
    while hi - lo > 1 {
        let mid = (lo + hi).div_euclid(2);
        if field.highlands_solid([x, mid, z]) {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    assert!(field.highlands_solid([x, lo, z]) && !field.highlands_solid([x, hi, z]));
    [x, lo, z].map(|v| v & -(N as i32))
}

#[test]
#[ignore = "requires Earth. Run ./eval quick optics"]
fn earth_projected_coverage() {
    assert!(earth::enabled());
    const LEVELS: [u32; 4] = [8, 7, 5, 3];
    const WIDTHS: [usize; 3] = [16, 64, 128];
    let mut costs: [Work; 4] = Default::default();
    let mut stats: [[Stats; 3]; 4] = Default::default();
    let mut blocks = 0;
    for seed in [0, 1, 1718846597, 0x80000000, u32::MAX] {
        let recipe = crate::highlands::recipe(seed.into());
        let mut field = Sampler::new(recipe);
        for i in 0..8 {
            let site = [0, 1].map(|a| (recipe.site_hash([i, 0, a], 702) & 0x1ffff) as i32 - 65536);
            let origin = sample(&mut field, site);
            let exact = native(&mut field, origin, &[]);
            for (j, k) in LEVELS.into_iter().enumerate() {
                let out = project(&mut field, origin, k, &mut costs[j]);
                verify(&out, &exact);
                if k == LAST {
                    assert_eq!(out.certain, exact);
                    assert_eq!(out.possible, exact);
                }
                for (&n, stat) in WIDTHS.iter().zip(&mut stats[j]) {
                    for y in (0..N).step_by(n) {
                        for x in (0..N).step_by(n) {
                            let count = |m: &Mask| {
                                m[y..y + n]
                                    .iter()
                                    .map(|r| (r & span(x, x + n)).count_ones())
                                    .sum()
                            };
                            stat.add(
                                (n * n) as u32,
                                count(&out.certain),
                                count(&out.possible),
                                count(&exact),
                            );
                        }
                    }
                }
            }
            blocks += 1;
        }
    }
    println!("Earth {blocks} blocks of {N}³, Z-axis silhouettes");
    for (i, k) in LEVELS.into_iter().enumerate() {
        let w = &costs[i];
        println!(
            "k={k} cubes={} mixed={} clipped_rows={}",
            w.cubes, w.mixed, w.rows
        );
        for (&n, stat) in WIDTHS.iter().zip(&stats[i]) {
            assert!(stat.mixed > 0);
            let width = stat.width as f64 / (stat.mixed as f64 * (n * n) as f64);
            println!(
                "side={n} exact={}/{} silhouette_width={width:.5} silhouette_tight={}/{}",
                stat.exact, stat.beams, stat.tight, stat.mixed
            );
        }
    }
}

#[test]
#[ignore = "requires Earth. Run ./eval quick optics"]
fn shaft_and_bridge() {
    assert!(earth::enabled());
    let mut field = Sampler::new(crate::highlands::recipe(0));
    let origin = sample(&mut field, [-67, -53]);
    let edits = [
        Edit {
            lo: [47, 55, 0],
            hi: [91, 77, N],
            fill: false,
        },
        Edit {
            lo: [0, 61, 63],
            hi: [N, 62, 64],
            fill: true,
        },
        Edit {
            lo: [56, 60, 39],
            hi: [66, 64, 68],
            fill: false,
        },
        Edit {
            lo: [60, 61, N - 1],
            hi: [61, 62, N],
            fill: true,
        },
        Edit {
            lo: [60, 61, 0],
            hi: [61, 62, 2],
            fill: true,
        },
        Edit {
            lo: [60, 61, 0],
            hi: [61, 62, 2],
            fill: false,
        },
    ];
    for i in 0..=edits.len() {
        let exact = native(&mut field, origin, &edits[..i]);
        for k in [8, 7, 5, 3] {
            let mut out = project(&mut field, origin, k, &mut Work::default());
            out.repair(&mut field, origin, &edits[..i]);
            verify(&out, &exact);
            if k == LAST {
                assert_eq!(out.certain, exact);
                assert_eq!(out.possible, exact);
            }
        }
    }
}

#[path = "perspective_coverage.rs"]
mod perspective;

#[path = "layer_coverage.rs"]
mod layers;
