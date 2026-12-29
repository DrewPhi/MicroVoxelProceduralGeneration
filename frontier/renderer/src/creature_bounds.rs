//! Conservative broad phase for the dry walker. A clear native box
//! skips per-body-voxel contact probes. Any possible blocker (including
//! player construction) defers to the ordinary exact collision provider.
//! This wrapper must see the same world as the underlying ground. Never
//! wrap a synthetic blocker such as a transient player hull.
use frontier_creatures::Terrain;
use frontier_world::{
    highlands::generated_blocking_page, voxel_grid, Cell, EditCursor, Material, VoxelGrid, World,
};
use glam::{DVec3, I64Vec3};
use std::cell::RefCell;

#[derive(Clone, Copy)]
struct Page {
    at: Cell,
    // Word z, bit x + 8*y in an aligned native page.
    bits: [u64; 8],
}

const UNUSED: Page = Page {
    at: Cell { x: -1, y: 0, z: 0 },
    bits: [u64::MAX; 8],
};

#[derive(Default)]
pub(super) struct Cache {
    source: Option<EditCursor>,
    // Bounded two-way cache. Avoid pinning a world snapshot or its edits.
    sets: Vec<([Page; 2], usize)>,
}

impl Cache {
    pub(super) fn begin<'a, G: Terrain>(
        &'a mut self,
        world: &'a World,
        ground: &'a G,
    ) -> impl Terrain + 'a {
        if self
            .source
            .as_ref()
            .is_none_or(|s| !world.matches_edit_source(s))
        {
            self.sets.clear();
            self.source = Some(world.edit_cursor());
        }
        Checked {
            ground,
            world,
            cache: RefCell::new(self),
        }
    }

    fn page(&mut self, world: &World, index: I64Vec3) -> &[u64; 8] {
        if self.sets.is_empty() {
            self.sets.resize(512, ([UNUSED; 2], 0));
        }
        let [x, y, z] = index.to_array().map(|v| v as u64);
        let key = x.wrapping_mul(0x9e37_79b9_7f4a_7c15)
            ^ y.wrapping_mul(0xc2b2_ae3d_27d4_eb4f)
            ^ z.wrapping_mul(0x1656_67b1_9e37_79f9);
        let (pair, evict) = &mut self.sets[(key >> 55) as usize];
        let [x, y, z] = (index << 3u32).to_array();
        let at = Cell { x, y, z };
        let way = if pair[0].at == at {
            0
        } else if pair[1].at == at {
            1
        } else {
            // Unsupported providers must never certify empty space.
            let bits = generated_blocking_page(world, at).unwrap_or([u64::MAX; 8]);
            pair[*evict] = Page { at, bits };
            *evict
        };
        *evict = 1 - way;
        &pair[way].bits
    }

    fn may_block(&mut self, world: &World, min: Cell, max: Cell) -> bool {
        // The masks only cover immutable source matter. A cut may leave
        // false positives. Always consult the live addition index.
        if world.may_have_blocking_overrides(min, max) {
            return true;
        }
        let lo = I64Vec3::new(min.x, min.y, min.z);
        let hi = I64Vec3::new(max.x, max.y, max.z);
        let first = lo >> 3u32;
        let last = (hi - I64Vec3::ONE) >> 3u32;
        // Bound work on arbitrary imported rigs.
        let n = last - first + I64Vec3::ONE;
        if n.x.saturating_mul(n.y).saturating_mul(n.z) > 128 {
            return true;
        }
        for x in first.x..=last.x {
            for y in first.y..=last.y {
                for z in first.z..=last.z {
                    let index = I64Vec3::new(x, y, z);
                    let bits = self.page(world, index);
                    let origin = index << 3u32;
                    let l = (lo - origin).max(I64Vec3::ZERO);
                    let h = (hi - origin).min(I64Vec3::splat(8));
                    let columns = ((1u64 << h.x) - (1u64 << l.x)) * 0x0101_0101_0101_0101;
                    let mask = columns & (u64::MAX << (8 * l.y)) & (u64::MAX >> (64 - 8 * h.y));
                    if bits[l.z as usize..h.z as usize]
                        .iter()
                        .any(|word| word & mask != 0)
                    {
                        return true;
                    }
                }
            }
        }
        false
    }
}

struct Checked<'a, G> {
    ground: &'a G,
    world: &'a World,
    cache: RefCell<&'a mut Cache>,
}

impl<G: Terrain> Terrain for Checked<'_, G> {
    #[inline]
    fn grid(&self) -> VoxelGrid {
        self.ground.grid()
    }
    #[inline]
    fn material(&self, cell: Cell) -> Material {
        self.ground.material(cell)
    }
    fn forage(&self, cell: Cell) -> Material {
        self.ground.forage(cell)
    }
    fn floor(&self, p: DVec3, up: f64, down: f64) -> Option<f64> {
        self.ground.floor(p, up, down)
    }

    fn may_block(&self, lo: DVec3, hi: DVec3) -> bool {
        #[cfg(test)]
        if super::cost::REFERENCE.get() {
            return true;
        }
        if !self.world.is_highlands() || self.grid() != voxel_grid() || !lo.cmple(hi).all() {
            return true;
        }
        // Input bounds are closed. Include both cells at every plane,
        // including the lower face, with room for lattice division error.
        let pad =
            (lo.abs().max(hi.abs()) + DVec3::splat(self.grid().size_m())) * (16. * f64::EPSILON);
        let (Some(min), Some(last)) = (
            self.grid().checked_cell((lo - pad).to_array()),
            self.grid().checked_cell((hi + pad).to_array()),
        ) else {
            return true;
        };
        // Constrain arithmetic to the address domain of the source masks.
        if [min.x, min.y, min.z, last.x, last.y, last.z]
            .iter()
            .any(|v| v.unsigned_abs() > 1 << 26)
        {
            return true;
        }
        let max = Cell {
            x: last.x + 1,
            y: last.y + 1,
            z: last.z + 1,
        };
        self.cache.borrow_mut().may_block(self.world, min, max)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(c: Cell) -> DVec3 {
        DVec3::from_array(c.center_m())
    }

    #[test]
    fn free_fall_skips_scalar_queries_and_preserves_every_motor() {
        use frontier_creatures::{checkpoint::Motion, deer, Animal, Drive};
        struct Count<'a>(&'a World, std::cell::Cell<usize>);
        impl Terrain for Count<'_> {
            fn grid(&self) -> VoxelGrid {
                voxel_grid()
            }
            fn material(&self, c: Cell) -> Material {
                self.1.set(self.1.get() + 1);
                self.0.blocking_material(c)
            }
        }
        let world = World::highlands(68);
        let mut cache = Cache::default();
        let ground = Count(&world, 0.into());
        let checked = cache.begin(&world, &ground);
        let simulate = |terrain: &dyn Fn(&mut Animal)| {
            let mut a = Animal::new(deer(68), DVec3::Y * 20_000.).unwrap();
            for _ in 0..8 {
                terrain(&mut a);
            }
            let mut bytes = vec![];
            a.write_motion(&mut bytes);
            (bytes, ground.1.replace(0))
        };
        let (reference, before) = simulate(&|a| a.step(&ground, Drive::default()));
        let (result, after) = simulate(&|a| a.step(&checked, Drive::default()));
        assert_eq!(result, reference);
        assert!(after * 2 < before, "material probes {before} -> {after}");
    }

    #[test]
    fn catches_construction_touching_closed_faces_and_refreshes_sources() {
        let mut world = World::highlands(68);
        let mut cache = Cache::default();
        let cell = Cell {
            x: -9,
            y: 300_000,
            z: -1,
        };
        let p = at(cell);
        let r = voxel_grid().size_m() * 0.5;
        assert!(!cache.begin(&world, &world).may_block(p, p));
        world.set(cell, Material::Stone);
        {
            let checked = cache.begin(&world, &world);
            for direction in DVec3::AXES {
                for face in [p + direction * r, p - direction * r] {
                    assert!(checked.may_block(face, face));
                }
            }
            assert!(checked.may_block(p, p));
            assert!(checked.may_block(p, DVec3::NAN));
        }
        // Unknown worlds return to the scalar path.
        let other = World::empty(68);
        assert!(cache.begin(&other, &other).may_block(p, p));
        assert!(cache.sets.is_empty());
    }

    #[test]
    fn page_masks_never_reject_a_native_blocker_across_negative_seams() {
        let mut cache = Cache::default();
        let mut clear = 0;
        let mut solid = 0;
        for seed in [38, 68] {
            let world = crate::highlands::world(seed);
            let checked = cache.begin(&world, &world);
            let top = frontier_world::highlands::column(seed, -8, -16).ground_top;
            for x in -11..=-5 {
                for z in -19..=-13 {
                    for y in top - 4..=top + 8 {
                        let c = Cell { x, y, z };
                        let p = at(c);
                        if world.blocking_material(c).is_blocking() {
                            solid += 1;
                            assert!(checked.may_block(p, p), "missed {c:?}");
                            assert!(checked.may_block(p - DVec3::splat(0.52), p));
                            assert!(checked.may_block(p, p + DVec3::splat(0.52)));
                        } else if !checked.may_block(p, p) {
                            clear += 1;
                        }
                    }
                }
            }
        }
        assert!(clear > 0 && solid > 0);
    }
}
