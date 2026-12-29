//! A wider, gravity-fed overfall for the unsaved Earth waterfall tour.
//! The survey uses unedited stone transitions. All bed, bank, water and
//! clearance changes are ordinary native edits like the smaller springs.
use super::{highlands, Cell, Clearance, Material, Spring, World};

// Native 6.25 cm cells. The 8-cell deep centre launches at sqrt(g * depth).
// Even with 15% surge the largest throw is 1 + floor(1.15 * sqrt(2 * 8 * 152)).
const HEAD: i64 = 80;
const POOL: i64 = 44;
const MAX_DROP: i64 = 152;
const THROW: i64 = 58;
pub(super) const EDIT_LIMIT: usize = 390_000;

pub(super) struct Ledge {
    spring: Spring,
    radius: i64,
}

// Centre offset and remaining squared radius of the same bowl used for
// carving. At its widest the pool reaches beyond the ballistic corridor.
fn pool_slice(side: i64, dz: i64) -> (i64, i64) {
    let offset = (dz - POOL).abs();
    (side * (32 - offset).max(0) / 6, 32 * 32 - offset * offset)
}

// A shallow shoulder and a deeper run follow the final bend. Each spans
// nine lanes and fades out over 1.5 m upstream. Round only after combining
// both with the bed profile. The free surface and centre depth stay fixed.
fn approach_depth(seed: u64, x: i64, upstream: i64, radius: i64, margin: i64) -> i64 {
    const HALF_WIDTH: i64 = 5;
    const LENGTH: i64 = 24;
    const SCALE: i64 = HALF_WIDTH * LENGTH;
    let shoal = 6 + ((seed >> 8) & 3) as i64;
    let scour = 10 + ((seed >> 16) & 3) as i64;
    let ridge = |offset: i64| (HALF_WIDTH - offset.abs()).max(0);
    let relief = 2 * (ridge(x + scour) - ridge(x - shoal)) * (LENGTH - upstream).max(0);
    let area = radius * radius;
    let bed = 5 * margin.max(0) * SCALE + relief * area;
    3 + (bed / (SCALE * area)).clamp(0, 5)
}

fn survey(seed: u64, [x, z]: [i64; 2]) -> Option<(i64, Ledge)> {
    let top = |dx, dz| highlands::column(seed, x + dx, z + dz).ground_top;
    let h = top(0, 0);
    // Sea level is zero. The flow table stores signed 16-bit native heights.
    if !(140..=31_000).contains(&h) {
        return None;
    }
    let down = top(0, 72);
    if !(34..=160).contains(&(h - down)) {
        return None;
    }
    let up = top(0, -HEAD);
    if !(h - 12..=h + 76).contains(&up) {
        return None;
    }
    let radius = (16 + (h - down) / 18).min(23);
    let profile = |dz| [-radius, 0, radius].map(|dx| top(dx, dz));
    let sill = profile(0);
    let foot = profile(64);
    let lip = Cell { x, y: (*sill.iter().min()? - 3).max(h - 15), z };
    let source = Cell {
        y: (up - 7).clamp(lip.y + 2, lip.y + 56),
        z: z - HEAD,
        ..lip
    };
    let pool = Cell {
        y: (down.min(*foot.iter().min()?) - 8).clamp(lip.y - MAX_DROP, lip.y - 64),
        z: z + POOL,
        ..lip
    };
    if pool.y <= 32 || !(-10..=32).contains(&(down - pool.y)) {
        return None;
    }
    // Prefer a ledge already dropping steeply, with enough support across
    // the whole approach and a low open bank beyond the landing zone.
    let mut cost = (lip.y - pool.y - 120).abs() + 2 * (down - pool.y - 6).abs();
    for (cross, stage) in [
        (profile(-HEAD), source.y),
        (profile(-HEAD / 2), (source.y + lip.y) / 2),
        (sill, lip.y),
        (foot, pool.y),
    ] {
        for level in cross {
            if !(-12..=48).contains(&(level - stage)) {
                return None;
            }
            cost += (level - stage - 5).abs();
        }
    }
    cost += (top(0, 32) - pool.y).abs();
    cost += (top(0, 160) - pool.y + 20).clamp(0, 100);
    Some((cost, Ledge {
        spring: Spring { source, lip, pool, edits: Vec::new() },
        radius,
    }))
}

pub(super) fn sites(world: &World, land: [i64; 2]) -> Vec<Ledge> {
    let seed = world.seed();
    let mut starts = crate::volume_fbm::earth::spring_candidates(seed as u32);
    starts.truncate(32);
    // Also examine the seed's first land. Dry or highly oceanic worlds can
    // have very few rain-qualified controls near a suitable steep bank.
    let wet = starts.len();
    starts.push(land);
    let mut candidates = Vec::new();
    for (i, [x, z]) in starts.into_iter().enumerate() {
        let reach = if i == wet { 6 } else { 3 };
        for a in -reach..=reach {
            for b in -reach..=reach {
                let at = [x + a * 448, z + b * 448];
                if let Some((cost, site)) = survey(seed, at) {
                    let penalty = if i == wet { 160 } else { i as i64 };
                    candidates.push((cost + penalty, site));
                }
            }
        }
    }
    candidates.sort_by_key(|p| p.0);
    candidates.truncate(12);
    // A good centreline can still cut two tall, straight walls into the
    // slope. Prefer open banks at the actual outer edge of the wet footprint.
    // Score only the finalists, at most 72 additional native columns.
    let side = if seed & 1 == 0 { 1 } else { -1 };
    for (cost, site) in &mut candidates {
        let lip = site.spring.lip;
        let pool = site.spring.pool;
        let drop = lip.y - pool.y;
        for dz in [16, 32, 48] {
            let (bend, area) = pool_slice(side, dz);
            for sign in [-1, 1] {
                let dx = sign * (site.radius.max(area.isqrt() + sign * bend) + 1);
                let bank = highlands::column(seed, lip.x + dx, lip.z + dz).ground_top;
                *cost += 24 * (bank - pool.y - 12).clamp(0, drop) / drop;
            }
        }
    }
    candidates.sort_by_key(|p| p.0);
    candidates.into_iter().map(|(_, site)| site).collect()
}

impl Ledge {
    pub(super) fn carve(self, world: &World) -> Option<(Spring, Clearance)> {
        let mut spring = self.spring;
        let lip = spring.lip;
        let r = self.radius;
        let seed = world.seed();
        let side = if seed & 1 == 0 { 1 } else { -1 };
        let runway = world.fbm_terrain()?.dirt_runway();
        let mut clearance = Clearance::default();
        let mut edges = Vec::new();
        for dz in -HEAD - 12..=80 {
            for dx in -38..=38_i64 {
                let (stage, depth, margin, ceiling) = if dz <= 0 {
                    let d = (-dz).min(HEAD);
                    let stage = lip.y + (spring.source.y - lip.y) * d / HEAD;
                    let bend = side * ((20 - (d - 20).abs()).max(0) - (20 - (d - 60).abs()).max(0)) / 4;
                    let radius = r + d / 22;
                    let margin = radius * radius - (dx - bend).pow(2) - (dz + HEAD).min(0).pow(2) * 6;
                    if margin < -5 * radius {
                        continue;
                    }
                    let depth = approach_depth(seed, side * (dx - bend), d, radius, margin);
                    (stage, depth, margin, stage + 60)
                } else {
                    // An asymmetric plunge pool grows around the impact,
                    // with guaranteed submerged bed beneath every trajectory.
                    let (bend, area) = pool_slice(side, dz);
                    let bowl = area - (dx - bend).pow(2);
                    let jet = (r - dx.abs()).min(THROW - dz);
                    if bowl < -5 * 32 && jet < -2 {
                        continue;
                    }
                    (spring.pool.y, 6 + 12 * bowl.max(0) / (32 * 32), bowl.max(jet), lip.y + 32)
                };
                let at = |y| Cell { x: lip.x + dx, y, z: lip.z + dz };
                if runway.is_some_and(|strip| strip.contains_column(lip.x + dx, lip.z + dz)) {
                    return None;
                }
                let wet = margin >= 0;
                let floor = if wet { stage - depth } else { stage + 1 };
                // Read a native column's exact stone/air runs once. A high
                // surface alone cannot certify support over a cave.
                edges.clear();
                highlands::extend_edges(seed, lip.x + dx, lip.z + dz, &mut edges);
                let stone = |y: i64| edges.partition_point(|&e| e <= i128::from(y)) % 2 == 0;
                let mut y = floor;
                while !stone(y) {
                    if floor - y >= 22 {
                        return None;
                    }
                    spring.edits.push((at(y), Material::Stone));
                    y -= 1;
                }
                if wet {
                    if stone(ceiling + 1) {
                        return None;
                    }
                    for y in floor + 1..=stage {
                        spring.edits.push((at(y), Material::Water));
                    }
                    for y in stage + 1..=ceiling {
                        if stone(y) || clearance.cut_plant(world, at(y)) {
                            spring.edits.push((at(y), Material::Air));
                        }
                    }
                }
                if spring.edits.len() > EDIT_LIMIT {
                    return None;
                }
            }
        }
        Some((spring, clearance))
    }
}
