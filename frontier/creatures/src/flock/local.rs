//! Small exact material cache for one creature's contact and immersion
//! probes. The underlying terrain must remain immutable while borrowed.
//! Construct afresh for each body step, then discard before publishing edits,
//! movement of transient obstacles or new liquid occupancy.
use crate::{Cell, Material, Terrain, VoxelGrid, V};
use std::cell::Cell as Slot;

/// A 16³-cell working set. Queries outside the box go straight to the
/// source. This changes query cost only, including for non-default grids.
pub struct LocalTerrain<'a, T> {
    source: &'a T,
    low: Cell,
    slots: [Slot<Option<Material>>; 4096],
}

impl<'a, T: Terrain> LocalTerrain<'a, T> {
    pub fn new(source: &'a T, at: V) -> Self {
        let p = source
            .grid()
            .checked_cell(at.to_array())
            .unwrap_or_default();
        let low = |v: i64| v.saturating_sub(8).min(i64::MAX - 15);
        Self {
            source,
            low: Cell {
                x: low(p.x),
                y: low(p.y),
                z: low(p.z),
            },
            slots: [const { Slot::new(None) }; 4096],
        }
    }
}

impl<T: Terrain> Terrain for LocalTerrain<'_, T> {
    fn grid(&self) -> VoxelGrid {
        self.source.grid()
    }
    #[inline]
    fn material(&self, c: Cell) -> Material {
        let x = c.x.wrapping_sub(self.low.x) as u64;
        let y = c.y.wrapping_sub(self.low.y) as u64;
        let z = c.z.wrapping_sub(self.low.z) as u64;
        if (x | y | z) >= 16 {
            return self.source.material(c);
        }
        let slot = &self.slots[((x << 8) | (y << 4) | z) as usize];
        if let Some(m) = slot.get() {
            return m;
        }
        let m = self.source.material(c);
        slot.set(Some(m));
        m
    }
    // Hosts may override these queries with additional information. Cache
    // only the material calls, never alter their specialized semantics.
    fn floor(&self, p: V, up: f64, down: f64) -> Option<f64> {
        self.source.floor(p, up, down)
    }
    fn may_block(&self, lo: V, hi: V) -> bool {
        self.source.may_block(lo, hi)
    }
    fn forage(&self, cell: Cell) -> Material {
        self.source.forage(cell)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{checkpoint::Motion, swim, Drive};

    #[test]
    fn negative_cells_and_remote_queries_never_alias() {
        struct Checker;
        impl Terrain for Checker {
            fn grid(&self) -> VoxelGrid {
                VoxelGrid::new(0.055).unwrap()
            }
            fn material(&self, c: Cell) -> Material {
                if (c.x.div_euclid(16) ^ c.y ^ c.z) & 1 == 0 {
                    Material::Water
                } else {
                    Material::Stone
                }
            }
        }
        let area = LocalTerrain::new(&Checker, V::splat(-0.01));
        for x in [-1, 15, -17, -1, i64::MAX, i64::MIN, -1] {
            let c = Cell { x, y: -4, z: 2 };
            assert_eq!(area.material(c), Checker.material(c));
        }
    }

    #[test]
    fn local_probes_preserve_motion_across_a_water_edit() {
        struct Pool(bool);
        impl Terrain for Pool {
            fn grid(&self) -> VoxelGrid {
                VoxelGrid::DEFAULT
            }
            fn material(&self, c: Cell) -> Material {
                if !self.0 && c.y >= 0 {
                    Material::Air
                } else {
                    swim::Pond.material(c)
                }
            }
        }
        let make = || swim::Swimmer::new(swim::rig(42), V::new(-0.45, 0.55, -0.87)).unwrap();
        let (mut uncached, mut cached) = (make(), make());
        let drive = Drive {
            velocity: V::X * 0.69,
            ..Drive::default()
        };
        for tick in 0..180 {
            let water = Pool(tick < 54);
            uncached.step(&water, drive);
            let local = LocalTerrain::new(&water, cached.center());
            cached.step(&local, drive);
        }
        let snapshot = |fish: &swim::Swimmer| {
            let mut out = Vec::new();
            fish.write_motion(&mut out);
            out
        };
        assert_eq!(cached.wet(), 0.);
        assert_eq!(snapshot(&uncached), snapshot(&cached));
    }
}
