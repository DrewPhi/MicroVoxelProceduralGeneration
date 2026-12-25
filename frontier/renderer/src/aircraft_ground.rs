//! Occupied aircraft pages bound the generated-world side of a sweep.
//! The cache contains only immutable source geometry. A cut can suppress
//! a narrow-phase hit, and placed cells are always swept separately.
use super::*;
use crate::destruction::Contact;
use frontier_world::{highlands::{generated_blocking_page, generated_tile_clear}, voxel_grid, Cell, World};
use glam::I64Vec3;

#[derive(Default)]
pub(crate) struct TerrainPages {
    source: Option<Box<World>>,
    clear: Vec<(Cell, bool)>,
    slots: Vec<(Cell, [u64; 8])>,
    #[cfg(test)]
    pub(crate) misses: usize,
}

impl TerrainPages {
    pub(super) fn prepare(&mut self, world: &World) {
        if self.source.as_ref().is_none_or(|s| !world.shares_source_lineage(s)) {
            self.slots.clear();
            self.clear.clear();
            self.source = Some(Box::new(world.clone()));
        }
    }

    fn index(p: I64Vec3) -> usize {
        let [x, y, z] = p.to_array().map(|v| v as u64);
        let key = x.wrapping_mul(0x9e37_79b9_7f4a_7c15)
            ^ y.wrapping_mul(0xc2b2_ae3d_27d4_eb4f)
            ^ z.wrapping_mul(0x1656_67b1_9e37_79f9);
        (key >> 54) as usize
    }

    fn tile_clear(&mut self, world: &World, tile: I64Vec3) -> bool {
        if self.clear.is_empty() {
            self.clear.resize(1024, (Cell { x: -1, y: 0, z: 0 }, false));
        }
        let slot = &mut self.clear[Self::index(tile)];
        let [x, y, z] = (tile << 5u32).to_array();
        let c = Cell { x, y, z };
        if slot.0 != c { *slot = (c, generated_tile_clear(world, c)); }
        slot.1
    }

    fn section_clear(&mut self, world: &World, min: Cell, max: Cell) -> bool {
        let a = I64Vec3::new(min.x, min.y, min.z) >> 5u32;
        let b = I64Vec3::new(max.x - 1, max.y - 1, max.z - 1) >> 5u32;
        let n = b - a + I64Vec3::ONE;
        // Long diagonal sweeps are cheaper to clip page by page.
        if n.x.saturating_mul(n.y).saturating_mul(n.z) > 512 { return false; }
        for x in a.x..=b.x {
            for z in a.z..=b.z {
                for y in a.y..=b.y {
                    if !self.tile_clear(world, I64Vec3::new(x, y, z)) { return false; }
                }
            }
        }
        true
    }

    fn page(&mut self, world: &World, a: I64Vec3) -> [u64; 8] {
        if self.tile_clear(world, a >> 5u32) { return [0; 8]; }
        let origin = Cell { x: a.x, y: a.y, z: a.z };
        if self.slots.is_empty() {
            // The invalid tag cannot alias an aligned page.
            self.slots.resize(1024, (Cell { x: -1, y: 0, z: 0 }, [0; 8]));
        }
        let slot = &mut self.slots[Self::index(a >> 3u32)];
        if slot.0 != origin {
            #[cfg(test)]
            { self.misses += 1; }
            // Unknown providers enable every scalar test. Even a set
            // bit needs canonical confirmation in the narrow phase.
            *slot = (origin, generated_blocking_page(world, origin).unwrap_or([u64::MAX; 8]));
        }
        slot.1
    }

    pub(super) fn visit(
        &mut self, world: &World, hull: &Hull, s: &Section, segment: Segment, turn: f32,
        min: Cell, max: Cell, best: &mut Option<Contact>,
        mut visit: impl FnMut(Cell, &Page, &mut Option<Contact>),
    ) {
        if let Some(strip) = world.fbm_terrain().and_then(|t| t.dirt_runway()) {
            let ([x0, z0], [x1, z1]) = strip.native_bounds();
            if min.y >= strip.top_cells() && min.x >= x0 && max.x <= x1 && min.z >= z0 && max.z <= z1 {
                return;
            }
        }
        if self.section_clear(world, min, max) { return; }
        let Segment { c0, c1, qm, f, g, .. } = segment;
        let mid = Mat3::from_quat(qm);
        let grid = voxel_grid();
        let step = grid.size_m() * 8.;
        let index = |c: Cell| I64Vec3::new(c.x, c.y, c.z);
        for page in pages(hull.kind, s.part) {
            if page.members & hull.attached == 0 { continue; }
            let until = best.as_ref().map_or(1., |c| ((c.fraction - f) / (g - f)).clamp(0., 1.));
            if until == 0. { break; }
            let (center, half) = page.posed_box(s, hull.flex_limit());
            let center = (mid * center).as_dvec3();
            let half = (mid.abs() * half + turn).as_dvec3();
            let (a, b) = (c0 + center, c0.lerp(c1, until) + center);
            let lo = index(grid.checked_cell((a.min(b) - half).to_array()).unwrap_or(min)).max(index(min));
            let hi = index(grid.checked_cell((a.max(b) + half + grid.size_m()).to_array()).unwrap_or(max)).min(index(max));
            if lo.cmpge(hi).any() { continue; }
            let first = lo >> 3u32;
            let last = (hi - I64Vec3::ONE) >> 3u32;
            let origin = (first.as_dvec3() + 0.5) * step;
            let limits = Bounds { first: IVec3::ZERO, last: (last - first).as_ivec3() };
            // Work in relative page coordinates to retain native precision.
            // Clip the diagonal sweep using the same dominant-axis iterator
            // as the inverse search on the model and the ocean query.
            edits::candidates(limits, ((a - origin) / step).as_vec3(), ((b - origin) / step).as_vec3(),
                (half / step).as_vec3() + 0.501, |offset| {
                let base = (first + offset.as_i64vec3()) << 3u32;
                let mask = self.page(world, base);
                if mask == [0; 8] { return; }
                let l = (lo - base).max(I64Vec3::ZERO);
                let h = (hi - base).min(I64Vec3::splat(8));
                let columns = ((1u64 << h.x) - (1u64 << l.x)) * 0x0101_0101_0101_0101;
                let clip = columns & (u64::MAX << (8 * l.y)) & (u64::MAX >> (64 - 8 * h.y));
                for z in l.z..h.z {
                    let mut bits = mask[z as usize] & clip;
                    while bits != 0 {
                        let i = i64::from(bits.trailing_zeros());
                        bits &= bits - 1;
                        let cell = Cell { x: base.x + (i & 7), y: base.y + (i >> 3), z: base.z + z };
                        visit(cell, page, best);
                    }
                }
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::falling_body::sweep::BoxSweep;
    use frontier_world::{highlands, vegetation::PlantVoxel, DirtRunway, Material};

    fn tread() -> Vec3 {
        let cells = &damage::asset_for(ModelKind::Da62).cells[damage::GEAR_FIRST];
        let cell = cells.iter().min_by_key(|(_, c, _)| c.y).unwrap().1;
        (cell.as_vec3() + 0.5) * damage::EDGE
    }

    fn gear(world: &World, pages: &mut TerrainPages, from: Pose, to: Pose) -> Option<Contact> {
        let body = Assembly {
            kind: ModelKind::Da62, attached: 1 << damage::GEAR_FIRST,
            joints: &[Mat4::IDENTITY; Part::COUNT], flex: [0.; 2], center: Vec3::ZERO,
        };
        body.solid_contact(world, from, to, false, Some(pages), |_, _| false)
    }

    // Exhaustive moving model cells vs static native cells, independent
    // of both page indexes, swept bounds and inverse candidate iteration.
    fn reference(world: &World, a: Pose, b: Pose) -> Option<f64> {
        assert_eq!(a.orientation, b.orientation);
        let edge = frontier_world::voxel_size();
        let planes = BoxSweep::new(a.orientation, Vec3::splat(damage::EDGE), edge as f32, 0.);
        let mut best = None::<f64>;
        for &(_, c, _) in &damage::asset_for(ModelKind::Da62).cells[damage::GEAR_FIRST] {
            let arm = a.orientation * ((c.as_vec3() + 0.5) * damage::EDGE);
            let lo = Cell::from_meters((a.center.min(b.center) + arm.as_dvec3() - edge).to_array());
            let hi = Cell::from_meters((a.center.max(b.center) + arm.as_dvec3() + edge).to_array());
            for x in lo.x..=hi.x {
                for y in lo.y..=hi.y {
                    for z in lo.z..=hi.z {
                        let target = Cell { x, y, z };
                        let p = DVec3::from_array(target.center_m());
                        let u = (a.center - p).as_vec3() + arm;
                        let v = (b.center - p).as_vec3() + arm;
                        if let Some((t, _)) = planes.approaching(u, v) {
                            if world.blocking_hit(target).is_some() {
                                best = Some(best.map_or(f64::from(t), |old| old.min(f64::from(t))));
                            }
                        }
                    }
                }
            }
        }
        best
    }

    #[test]
    fn highlands_clearance_swept_ground_matches_exhaustive_gear_cells() {
        let mut pages = TerrainPages::default();
        for (seed, x, z) in [(93, -18160, 8736), (554, 25600, 32768), (u64::MAX, -9, -8)] {
            let world = World::highlands(seed);
            let y = highlands::column(seed, x, z).ground_top - 1;
            let p = DVec3::from_array(Cell { x, y, z }.center_m());
            for yaw in [-0.71, 0., 0.48] {
                let orientation = Quat::from_rotation_y(yaw).normalize();
                let center = p - (orientation * tread()).as_dvec3();
                let b = Pose { center, orientation };
                let a = Pose { center: center + DVec3::new(-0.087, 0.31, 0.127), ..b };
                let expected = reference(&world, a, b).unwrap();
                let got = gear(&world, &mut pages, a, b).unwrap();
                assert!((expected - got.fraction).abs() < 1e-5, "{seed}: {expected} vs {}", got.fraction);
            }
        }
    }

    #[test]
    fn highlands_clearance_swept_grade_cut_unknown_flora_and_source_changes() {
        #[derive(Debug)]
        struct Stem(Cell);
        impl highlands::HighlandsFlora for Stem {
            fn voxel(&self, cell: Cell) -> Option<PlantVoxel> {
                (self.0 == cell).then_some(PlantVoxel {
                    cell, material: Material::Wood, color: Material::Wood.color(),
                })
            }
        }
        let bare = World::highlands(44);
        let target = Cell { x: -1007, y: 80000, z: -1025 };
        let center = DVec3::from_array(target.center_m()) - tread().as_dvec3();
        let pose = |y| Pose { center: center + DVec3::Y * y, orientation: Quat::IDENTITY };
        let mut pages = TerrainPages::default();
        assert!(gear(&bare, &mut pages, pose(0.25), pose(0.03125)).is_none());
        assert_eq!(pages.misses, 0);
        let mut sweep = |w: &World| gear(w, &mut pages, pose(0.25), pose(0.03125));
        let mut planted = bare.clone().with_highlands_flora(std::sync::Arc::new(Stem(target)));
        let hit = sweep(&planted).unwrap().hit;
        assert_eq!((hit.cell, hit.material), (target, Material::Wood));
        planted.set(target, Material::Air);
        assert!(sweep(&planted).is_none());
        planted.set(target, Material::Ice);
        assert_eq!(sweep(&planted).unwrap().hit.material, Material::Ice);
        assert!(sweep(&bare).is_none());

        let strip = DirtRunway::new([target.x, target.z], target.y + 1, true);
        let mut runway = World::from_fbm_terrain(bare.fbm_terrain().unwrap().clone().with_dirt_runway(strip));
        let hit = sweep(&runway).unwrap();
        assert_eq!((hit.hit.cell.y, hit.normal), (target.y, Vec3::Y));
        runway.replay_terrain_edits((-20..=20).flat_map(|dx| (-20..=20).map(move |dz| {
            (Cell { x: target.x + dx, z: target.z + dz, ..target }, Material::Air)
        })));
        assert!(sweep(&runway).is_none());
        runway.set(target, Material::Stone);
        assert_eq!(sweep(&runway).unwrap().hit.cell, target);
    }
}
