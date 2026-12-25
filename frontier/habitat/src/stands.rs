//! One proposal per 8 m square. The square constrains the *root* only.
//! A crown can grow through any boundary. Reserve exactly the envelope
//! certified when building the atlas, plus one cell between disks.
//! The same position is used at every elevation, including on the shore.
use super::{IVec3, Recipe};
use std::sync::OnceLock;

const SIDE: i32 = 128;
const AREA: i32 = SIDE * SIDE;
const CHOICES: i32 = 4;
pub(super) const RADIUS: i32 = 59;
pub(super) const COMPACT: i32 = 40;
const NEIGHBOURS: [(i32, i32); 4] = [(1, 0), (0, 1), (-1, 1), (1, 1)];

fn index(x: i32, z: i32) -> usize {
    ((x & (SIDE - 1)) + SIDE * (z & (SIDE - 1))) as usize
}

// Every 16th row and column is shared by all variants. A 2x2 group
// crossing a seam therefore has exactly the same four roots when read
// together or independently. Use the variant of its lower left key.
fn shared(i: usize) -> bool {
    i & 15 == 0 || (i / SIDE as usize) & 15 == 0
}

// Naively pushing random points apart piles them up in the middle of
// the square, producing an even stronger line at 8 m. Re-rank both
// marginal coordinates between passes to retain a uniform phase.
fn layout(radii: &[i32]) -> Vec<IVec3> {
    let r = frontier_world::highlands::recipe(0x9e37_79b9);
    let mut roots = (0..AREA).map(|i| {
        let h = r.site_hash([i % SIDE, 0, i / SIDE], 743);
        IVec3::new((h & 127) as i32, 0, ((h >> 16) & 127) as i32)
    }).collect::<Vec<_>>();
    let mut order = (0..roots.len()).collect::<Vec<_>>();
    // Extra clearance absorbs integer rounding as adjacent pairs move.
    for pass in 0..160 {
        if pass % 4 == 0 && pass < 64 {
            for axis in [0, 2] {
                order.sort_by_key(|&i| roots[i][axis]);
                for (rank, &i) in order.iter().enumerate() {
                    roots[i][axis] = (rank * 128 / order.len()) as i32;
                }
            }
        }
        let mut settled = true;
        for pos in 0..AREA {
            // Odd step visits every site, with a different start each pass.
            let i = (pos * 773 + pass * 331) & (AREA - 1);
            let a = i as usize;
            for (dx, dz) in NEIGHBOURS {
                let b = index(i % SIDE + dx, i / SIDE + dz);
                let target = radii[a] + radii[b] + 3;
                let d = roots[b] - roots[a] + IVec3::new(dx, 0, dz) * 128;
                let d2 = d.length_squared();
                if d2 >= target * target { continue; }
                settled &= d2 >= (target - 1).pow(2);
                let len = d2.isqrt();
                let step = (d.abs() * (target - len) + IVec3::splat(len)) / (2 * len);
                let push = d.signum() * step;
                roots[a] = (roots[a] - push).clamp(IVec3::ZERO, IVec3::splat(127));
                roots[b] = (roots[b] + push).clamp(IVec3::ZERO, IVec3::splat(127));
            }
        }
        if pass >= 64 && settled { break; }
    }
    roots
}

// Vary the interiors without disturbing the common boundary roots.
// Accept a proposed move only when the entire disk stays disjoint.
fn vary(mut roots: Vec<IVec3>, radii: &[i32], variant: i32) -> Vec<IVec3> {
    let r = frontier_world::highlands::recipe(0xb529_7a4d);
    // Keep a count of phase changes per four-cell interval. Without
    // this constraint a random walk favours the interior of each bin.
    let mut change = [[0i32; 32]; 2];
    let bins = |v: IVec3| [(v.x >> 2) as usize, (v.z >> 2) as usize];
    for pass in 0..24 {
        for pos in 0..AREA {
            let i = (pos * 773 + pass * 331) & (AREA - 1);
            let a = i as usize;
            if shared(a) { continue; }
            let (x, z) = (i % SIDE, i / SIDE);
            let h = r.site_hash([i, variant, pass], 752);
            let q = IVec3::new((h & 127) as i32, 0, ((h >> 16) & 127) as i32);
            let target = if pass % 4 == 0 { q } else {
                let mask = (1 << (pass % 4 + 2)) - 1;
                let mid = (mask + 1) / 2;
                roots[a] + (q & IVec3::splat(mask)) - IVec3::new(
                    mid - ((h >> 7) & 1) as i32, 0, mid - ((h >> 23) & 1) as i32
                )
            };
            if !(0..128).contains(&target.x) || !(0..128).contains(&target.z) { continue; }
            let (old, new) = (bins(roots[a]), bins(target));
            if (0..2).any(|j| old[j] != new[j] &&
                (change[j][old[j]] <= -4 || change[j][new[j]] >= 4)) { continue; }
            let fits = (0..9).filter(|&n| n != 4).all(|n| {
                let (dx, dz) = (n % 3 - 1, n / 3 - 1);
                let b = index(x + dx, z + dz);
                let d = roots[b] - target + IVec3::new(dx, 0, dz) * 128;
                d.length_squared() >= (radii[a] + radii[b] + 1).pow(2)
            });
            if fits {
                for j in 0..2 {
                    change[j][old[j]] -= 1;
                    change[j][new[j]] += 1;
                }
                roots[a] = target;
            }
        }
    }
    roots
}

// Each entry holds the four 7-bit X offsets in one word, Z in another.
// The high bit of each X byte restricts growth at a crowded site.
// Pack complete neighbourhoods so tracing takes two contiguous reads.
fn records() -> &'static [[u32; 2]] {
    static TABLE: OnceLock<Vec<[u32; 2]>> = OnceLock::new();
    TABLE.get_or_init(|| {
        let mut table = Vec::with_capacity((CHOICES * AREA) as usize);
        // A uniform hard minimum for mature crowns leaves too little
        // freedom for the root layout. Some sites have room for only
        // the smaller growth forms, independent of climate or elevation.
        let r = frontier_world::highlands::recipe(0x852e_3ae9);
        let radii = (0..AREA).map(|i| {
            let h = r.site_hash([i % SIDE, 0, i / SIDE], 778);
            if h & 3 == 0 { COMPACT } else { RADIUS }
        }).collect::<Vec<_>>();
        let base = layout(&radii);
        for variant in 0..CHOICES {
            let points = if variant == 0 { base.clone() } else { vary(base.clone(), &radii, variant) };
            for i in 0..AREA {
                let x = i % SIDE;
                let z = i / SIDE;
                let p = points[i as usize];
                for (dx, dz) in NEIGHBOURS {
                    let b = index(x + dx, z + dz);
                    let d = points[b] - p + IVec3::new(dx, 0, dz) * 128;
                    let width = radii[i as usize] + radii[b] + 1;
                    assert!(d.length_squared() >= width.pow(2), "layout {variant}, site {i}");
                }
                let mut entry = [0; 2];
                for k in 0..4 {
                    let j = index(x + (k & 1), z + (k >> 1));
                    let q = points[j];
                    let compact = u32::from(radii[j] == COMPACT);
                    entry[0] |= (q.x as u32 | (compact << 7)) << (8 * k);
                    entry[1] |= (q.z as u32) << (8 * k);
                }
                table.push(entry);
            }
        }
        table
    })
}

pub(super) fn append(atlas: &mut Vec<u32>) {
    atlas.extend_from_slice(records().as_flattened());
}

fn neighbourhood(r: Recipe, x: i32, z: i32) -> [u32; 2] {
    let a = x + (r.seed & 127) as i32;
    let b = z + ((r.seed >> 8) & 127) as i32;
    let which = r.site_hash([a >> 4, 0, b >> 4], 751) & 3;
    records()[index(a, b) + which as usize * AREA as usize]
}

#[cfg(test)]
pub(super) fn root(r: Recipe, key: IVec3) -> IVec3 {
    proposal(r, key).0
}

pub(super) fn proposal(r: Recipe, key: IVec3) -> (IVec3, i32) {
    let [x, z] = neighbourhood(r, key.x, key.z);
    let p = IVec3::new(key.x * 128 + (x & 127) as i32, key.y * 256, key.z * 128 + (z & 127) as i32);
    (p, if x & 128 == 0 { RADIUS } else { COMPACT })
}

// All roots outside these four are at least 65 cells away on one
// horizontal axis. Inside a model's support its power distance d²-r²
// is nonpositive, and the other three must be positive. Empty-space
// ties use storage order.
pub(super) fn first(p: IVec3) -> IVec3 {
    IVec3::new((p.x >> 7) - i32::from(p.x & 64 == 0), p.y >> 8,
               (p.z >> 7) - i32::from(p.z & 64 == 0))
}

pub(super) fn owner(r: Recipe, p: IVec3) -> IVec3 {
    let a = first(p);
    let [x, z] = neighbourhood(r, a.x, a.z);
    let u = (p.x & 127) + 128 * i32::from(p.x & 64 == 0);
    let v = (p.z & 127) + 128 * i32::from(p.z & 64 == 0);
    let mut key = a;
    let mut best = i32::MAX;
    for k in 0..4 {
        let dx = ((x >> (8 * k)) & 127) as i32 + 128 * (k & 1) - u;
        let dz = ((z >> (8 * k)) & 127) as i32 + 128 * (k >> 1) - v;
        let radius = if x & (128 << (8*k)) == 0 { RADIUS } else { COMPACT };
        let d2 = dx * dx + dz * dz - radius * radius;
        if d2 < best {
            key = a + IVec3::new(k & 1, 0, k >> 1);
            best = d2;
        }
    }
    key
}

#[test]
fn packed_stand_neighbourhoods_agree_across_all_patch_edges() {
    for seed in [0, 19, u32::MAX, 0x9e37_79b9] {
        let r = frontier_world::highlands::recipe(seed.into());
        for x in -128..128 {
            for z in -128..128 {
                let a = IVec3::new(x, -5, z);
                let words = neighbourhood(r, x, z);
                let p = root(r, a);
                assert_eq!(owner(r, p), a);
                for k in 0..4 {
                    let b = a + IVec3::new(k & 1, 0, k >> 1);
                    let (q, radius) = proposal(r, b);
                    assert_eq!((q.x & 127, q.z & 127),
                               ((words[0] >> (8*k) & 127) as i32, (words[1] >> (8*k) & 255) as i32));
                    assert_eq!(radius == COMPACT, (words[0] >> (8*k)) & 128 != 0);
                }
            }
        }
    }
}
