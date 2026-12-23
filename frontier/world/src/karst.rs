//! Seeded cliff galleries. One analytic air interval per native column.
//! Coordinates and integer rounding match renderer/src/karst.wgsl.
use crate::{
    native_lattice::{band, cached_control, relief_seed},
    FbmTerrain,
};
use std::ops::Range;

fn hash(x: i64, z: i64, seed: u32) -> u32 {
    let mut v = (x as u32).wrapping_mul(0x9e3779b9) ^ (z as u32).wrapping_mul(0x85ebca6b) ^ seed;
    v = (v ^ (v >> 16)).wrapping_mul(0x7feb352d);
    v = (v ^ (v >> 15)).wrapping_mul(0x846ca68b);
    v ^ (v >> 16)
}
fn fold(t: i32) -> i32 {
    ((t & 255) - 128).abs() - 64
}

impl FbmTerrain {
    /// Half-open excavation before player edits. The anchor and its neighbours
    /// fit inside the same globally aligned 128 m square, even at a window edge.
    pub fn gallery(&self, x: i64, z: i64) -> Option<Range<i64>> {
        if !self.karst_enabled() {
            return None;
        }
        let h = hash(x >> 11, z >> 11, relief_seed(self.seed()) ^ 0x4b415253);
        let bits = |n: u32| ((h >> n) & 3) as i32;
        let ax = 896 + 128 * bits(0);
        let az = 896 + 128 * bits(2);
        let dx = (x & 2047) as i32 - ax;
        let dz = (z & 2047) as i32 - az;
        if dx.abs() > 736 || dz.abs() > 736 {
            return None;
        }
        let center = [x - dx as i64, z - dz as i64];
        let top = |dx, dz| cached_control(self, [center[0] + dx, center[1] + dz]).ground_top;
        let datum = top(0, 0);
        if datum < 512 {
            return None;
        }
        let sx = top(384, 0) - top(-384, 0);
        let sz = top(0, 384) - top(0, -384);
        if sx.abs().max(sz.abs()) < 176 {
            return None;
        }
        let (u, v) = if sx.abs() > sz.abs() {
            (dx, dz)
        } else {
            (dz, dx)
        };
        let phase = (h >> 16) as i32;
        let len = 512 + 64 * bits(4);
        let width = 128 + 32 * bits(6);
        let lateral =
            v - ((u * (bits(8) - 2)) >> 3) - fold((u >> 1) + phase) - (fold(u * 2 + phase) >> 2);
        let a = (u * 256) / len;
        let b = (lateral * 256) / width;
        let core = 65536 - a * a - b * b;
        if core <= 0 {
            return None;
        }
        // Two rock bands break up the section. Taper both at the rim to
        // prevent isolated voids at the boundary of a formation.
        let broad = band([x, z], 7, h);
        let joint = band([x, z], 5, h ^ 0x957ad631);
        let axis = datum as i32 - 80 - 16 * bits(10) + (u >> 4) + (broad >> 3);
        let floor = axis - ((core * (44 + bits(12) * 8 + (joint >> 4))) >> 16);
        let roof = axis + ((core * (112 + bits(14) * 24 + (broad >> 2) + (joint >> 3))) >> 16);
        (roof > floor).then_some(floor as i64..roof as i64)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{raycast_solid, Cell, FbmParams, FbmRecipe, Material, World};

    #[test]
    fn karst_world_queries_survive_long_translation_and_edits() {
        let base = FbmTerrain::new(
            19,
            FbmParams {
                recipe: FbmRecipe::Eroded,
                ..Default::default()
            },
        )
        .unwrap()
        .with_native_detail()
        .with_physical_waterfalls();
        let terrain = base.clone().with_karst();
        assert_ne!(terrain.source_version(), base.source_version());
        let mut world = World::from_fbm_terrain(terrain.clone());
        let mut roof_hits = 0;
        for (x, z) in [
            (-7168, 15360),
            (15360, -29696),
            (-1024, 3072),
            (-5120, -52224),
            (13312, 19456),
            (-50176, -41984),
        ] {
            let mut covered = false;
            for s in (-480..=480).step_by(16) {
                for (x, z) in [(x + s, z), (x, z + s)] {
                    let Some(r) = terrain.gallery(x, z) else {
                        continue;
                    };
                    let bed = terrain.column_cells(x, z);
                    if r.end >= bed.ground_top
                        || r.end - r.start < 48
                        || bed.visible_top != bed.ground_top
                    {
                        continue;
                    }
                    let p = Cell {
                        x,
                        y: r.start + 16,
                        z,
                    };
                    assert_eq!(world.material(p), Material::Air);
                    let column = world.column(x, z);
                    for y in [r.start - 1, r.start, r.end - 1, r.end] {
                        assert_eq!(column.material(y), world.material(Cell { y, ..p }));
                        assert_eq!(column.material(y).is_blocking(), !r.contains(&y));
                    }
                    let roof = raycast_solid(&world, p.center_m(), [0., 1., 0.], 32.).unwrap();
                    assert_eq!(roof.cell.y, r.end);
                    world.set(p, Material::Wood);
                    assert_eq!(world.material(p), Material::Wood);
                    world.set(p, Material::Air);
                    assert_eq!(world.material(p), Material::Air);
                    roof_hits += 1;
                    covered = true;
                    break;
                }
                if covered {
                    break;
                }
            }
            assert!(covered, "missing roof at {x} {z}");
        }
        assert_eq!(roof_hits, 6);
    }
}
