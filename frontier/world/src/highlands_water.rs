//! A surveyed spring for Highlands. The bed and static water are ordinary
//! native terrain edits. The free fall between them belongs to the live solver.
use crate::{highlands, Cell, Material, World};
mod cascade;
mod watershed;
pub use watershed::{generate_watershed, waterfall_watershed, wet_watershed, Watershed};

const MAX_EDITS: usize = 50_000;
const HEAD: i64 = 55;
const POOL: i64 = 17;

#[derive(Clone, Debug)]
pub struct Spring {
    pub edits: Vec<(Cell, Material)>,
    /// Top wet cells along the centreline. Flow is along positive Z.
    pub source: Cell,
    /// Last supported water cell at the centre of the sill.
    pub lip: Cell,
    /// Top cell of the basin below the free fall.
    pub pool: Cell,
}

fn survey(world: &World, [x, z]: [i64; 2]) -> Option<(i64, Spring)> {
    if let Some(runway) = world.fbm_terrain()?.dirt_runway() {
        let ([x0, z0], [x1, z1]) = runway.native_bounds();
        if x + 23 >= x0 && x - 23 < x1 && z + POOL + 22 >= z0 && z - HEAD - 12 < z1 {
            return None;
        }
    }
    let seed = world.seed();
    let top = |dx, dz| highlands::column(seed, x + dx, z + dz).ground_top;
    let h = top(0, 0);
    // Keep the basin and its lining clear of the analytical sea.
    if h < 78 {
        return None;
    }
    let up = top(0, -HEAD);
    let near = top(0, POOL);
    let far = top(0, 2 * POOL);
    if !(h - 8..=h + 52).contains(&up) || !(h - 66..=h + 8).contains(&far) {
        return None;
    }
    let lip = Cell { x, y: h - 4, z };
    let pool = Cell {
        x,
        y: (far - 5).clamp(lip.y - 56, lip.y - 26),
        z: z + POOL,
    };
    let source = Cell {
        x,
        y: (up - 6).clamp(lip.y + 2, lip.y + 36),
        z: z - HEAD,
    };
    // Prefer an existing ledge with a level cross-section. Reject a second
    // cliff through the basin or a high ridge across the upstream bed.
    let mut score =
        (lip.y - pool.y - 38).abs() + (near - pool.y - 6).abs() + (far - pool.y - 4).abs();
    for (dz, stage) in [(-28, (source.y + lip.y) / 2), (0, lip.y), (POOL, pool.y)] {
        let a = top(-10, dz);
        let b = top(10, dz);
        if (a - stage).abs().max((b - stage).abs()) > 58 {
            return None;
        }
        score += (a - b).abs() + (a.min(b) - stage - 4).abs() / 2;
    }
    Some((
        score,
        Spring {
            edits: Vec::new(),
            source,
            lip,
            pool,
        },
    ))
}

// Earth surveys the unplanted volume. A flower in a prospective
// channel must not spend the rock budget, divert a river or relocate a
// waterfall. Record the spans of open air and clear only the actual
// native plant cells once the final channel and banks have been chosen.
// Classic Highlands keeps its original inline tests for checkpoint replay.
#[derive(Clone, Debug, Default)]
struct Clearance(Vec<(Cell, i64)>);

impl Clearance {
    fn cut_plant(&mut self, world: &World, p: Cell) -> bool {
        let Some(flora) = &world.highlands_flora else { return false };
        if !crate::volume_fbm::earth::enabled() {
            return flora.voxel(p).is_some();
        }
        if let Some((start, end)) = self.0.last_mut() {
            if start.x == p.x && start.z == p.z && *end + 1 == p.y {
                *end = p.y;
                return false;
            }
        }
        self.0.push((p, p.y));
        false
    }

    fn apply(&mut self, world: &World, spring: &mut Spring) {
        let Some(flora) = &world.highlands_flora else { return };
        for (start, end) in std::mem::take(&mut self.0) {
            for y in start.y..=end {
                let p = Cell { y, ..start };
                if flora.voxel(p).is_some() {
                    spring.edits.push((p, Material::Air));
                }
            }
        }
    }
}

impl Spring {
    fn carve(mut self, world: &World) -> Option<(Self, Clearance)> {
        let mut clearance = Clearance::default();
        let seed = world.seed();
        let phase = if seed & 1 == 0 { 1 } else { -1 };
        for dz in -HEAD - 12..=POOL + 22 {
            for dx in -23..=23_i64 {
                // A meandering headwater, a narrower sill, and a rounded
                // plunge basin. Keep the centre of the jet path clear.
                let (stage, depth, margin, ceiling) = if dz <= 0 {
                    let d = (-dz).min(HEAD);
                    let stage = self.lip.y + (self.source.y - self.lip.y) * d / HEAD;
                    let bend =
                        phase * ((13 - (d - 15).abs()).max(0) - (12 - (d - 40).abs()).max(0)) / 3;
                    let radius = 7 + d / 16;
                    let r2 = (dx - bend).pow(2) + (dz + HEAD).min(0).pow(2);
                    let margin = radius * radius - r2;
                    if margin < -5 * radius {
                        continue;
                    }
                    (
                        stage,
                        3 + 3 * margin.max(0) / (radius * radius),
                        margin,
                        stage + 42,
                    )
                } else {
                    let offset = (dz - POOL).abs();
                    let bend = phase * (12 - offset).max(0) / 5;
                    let margin = (18 * 18 - (dx - bend).pow(2) - offset.pow(2))
                        .max((7 - dx.abs()).min(33 - dz));
                    if margin < -3 && (dx - bend).pow(2) + offset.pow(2) > 21 * 21 {
                        continue;
                    }
                    (
                        self.pool.y,
                        3 + 8 * margin.max(0) / (18 * 18),
                        margin,
                        self.lip.y + 12,
                    )
                };
                let cell = |y| Cell {
                    x: self.lip.x + dx,
                    y,
                    z: self.lip.z + dz,
                };
                let wet = margin >= 0;
                let floor = if wet { stage - depth } else { stage + 1 };
                // A missing bank may be filled only down to real bedrock.
                // Abandon sites spanning a void rather than hanging a dam.
                let mut y = floor;
                while highlands::material(seed, cell(y)) != Material::Stone {
                    if floor - y >= 20 {
                        return None;
                    }
                    self.edits.push((cell(y), Material::Stone));
                    y -= 1;
                }
                if wet {
                    for y in floor + 1..=stage {
                        self.edits.push((cell(y), Material::Water));
                    }
                    for y in stage + 1..=ceiling {
                        let p = cell(y);
                        if highlands::material(seed, p) != Material::Air
                            || clearance.cut_plant(world, p)
                        {
                            self.edits.push((p, Material::Air));
                        }
                    }
                    if highlands::material(seed, cell(ceiling + 1)) == Material::Stone {
                        return None;
                    }
                }
                if self.edits.len() > MAX_EDITS {
                    return None;
                }
            }
        }
        Some((self, clearance))
    }
}

/// Search a bounded set of sites near a native XZ coordinate. Survey the
/// original field so reloading an edited spring keeps exactly the same lip.
/// Apply the edits once on creation, then replay player changes over them.
pub fn generate(world: &World, center: [i64; 2]) -> Option<Spring> {
    let (mut spring, mut clearance) = search(world, center, 65536)?;
    clearance.apply(world, &mut spring);
    Some(spring)
}

fn search(world: &World, center: [i64; 2], last: i64) -> Option<(Spring, Clearance)> {
    if !world.is_highlands() || center.iter().any(|v| v.unsigned_abs() > 8_000_000) {
        return None;
    }
    let mut candidates = Vec::new();
    for distance in [0, 96, 256, 512, 1024, 2048, 4096, 8192, 16384, 32768, 65536] {
        if distance > last {
            break;
        }
        for (x, z) in [
            (0, 1),
            (1, 0),
            (0, -1),
            (-1, 0),
            (1, 1),
            (-1, 1),
            (1, -1),
            (-1, -1),
        ] {
            let at = [center[0] + x * distance, center[1] + z * distance];
            if let Some(candidate) = survey(world, at) {
                candidates.push(candidate);
            }
            if distance == 0 {
                break;
            }
        }
        if candidates.len() >= 8 || distance == last {
            candidates.sort_by_key(|c| c.0);
            for (_, spring) in candidates.drain(..) {
                if let Some(site) = spring.carve(world) {
                    return Some(site);
                }
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn surveyed_spring_has_a_connected_channel_and_open_drop() {
        let mut world = World::highlands(44);
        let center = [53204, -94475];
        let spring = generate(&world, center).expect("a meadow spring");
        let Spring {
            lip,
            source,
            pool,
            edits,
        } = spring;
        assert!(edits.len() <= MAX_EDITS);
        assert!(source.y > lip.y && lip.y - pool.y >= 26 && pool.y > 0);
        let count = edits.len();
        world.replay_terrain_edits(edits);
        assert_eq!(world.terrain_edits().len(), count);
        for dz in 0..=HEAD {
            let stage = lip.y + (source.y - lip.y) * dz / HEAD;
            let c = Cell {
                x: lip.x,
                y: stage,
                z: lip.z - dz,
            };
            assert!(world.contains_water(c));
            assert!(world.contains_water(Cell { y: c.y - 1, ..c }));
            assert_eq!(world.material(Cell { y: c.y + 1, ..c }), Material::Air);
        }
        for dx in -7..=7 {
            assert!(world.contains_water(Cell {
                x: lip.x + dx,
                ..lip
            }));
            for dz in 1..=33 {
                let start = Cell {
                    x: lip.x + dx,
                    y: pool.y,
                    z: lip.z + dz,
                };
                assert!(world.contains_water(start));
                for y in pool.y + 1..=lip.y + 1 {
                    assert_eq!(world.material(Cell { y, ..start }), Material::Air);
                }
                assert!((1..=11).any(|d| world.material(Cell {
                    y: start.y - d,
                    ..start
                }) == Material::Stone));
            }
        }
    }
}
