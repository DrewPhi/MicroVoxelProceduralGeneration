//! Loose pieces keep stable indices in the rendering array. Only moving pieces
//! participate in integration and water sweeps, including their last step.
use super::*;

/// Build one terrain sweep per distinct lattice vertex. In a fresh cut a
/// corner may lie exactly on a neighbouring solid's face. Cell traversal
/// treats a ray parallel to that face as inside the positive cell, stopping
/// the chip even when it is being ejected freely. Bias into the first owner
/// by at most 0.02 mm, well below the 2 mm contact skin. Keep the original
/// vertex order for equal-time contacts. These are collision probes only.
pub(super) fn chip_probes(
    voxels: &[Voxel],
    local_center: Vec3,
    edge: f32,
) -> (Vec<Vec3>, Vec3, Vec3) {
    let mut min = Vec3::splat(f32::INFINITY);
    let mut max = Vec3::splat(f32::NEG_INFINITY);
    let mut seen = HashSet::new();
    let mut probes = Vec::with_capacity(8.max(voxels.len() * 2));
    let half = edge * 0.5 - (edge * 0.00032).min(0.00002);
    for v in voxels {
        let p = v.cell.as_vec3() * edge - local_center;
        min = min.min(p);
        max = max.max(p);
        for corner in 0..8 {
            let side = IVec3::new(corner & 1, (corner >> 1) & 1, corner >> 2);
            if voxels.len() == 1 || seen.insert(v.cell.wrapping_add(side)) {
                probes.push(p + (side.as_vec3() * 2. - 1.) * half);
            }
        }
    }
    (probes, min, max)
}

#[derive(Default)]
pub(super) struct Debris {
    indexed: usize,
    pub(super) active: Vec<usize>,
    pub(super) stepped: Vec<usize>,
    asleep: HashMap<Cell, Vec<usize>>,
    blocks: HashMap<[i64; 3], HashSet<Cell>>,
    wake_reach: f64,
    revision: Option<u64>,
    cursor: Option<frontier_world::EditCursor>,
}

fn block(c: Cell) -> [i64; 3] {
    [c.x >> 3, c.y >> 3, c.z >> 3]
}

impl Debris {
    // Query indexed sleepers only in the swept walking neighbourhood.
    // Newly detached and restored fragments may not be indexed yet.
    pub(super) fn near_walk(
        &self,
        origin: DVec3,
        range: DVec3,
        count: usize,
        ids: &mut Vec<usize>,
    ) {
        ids.clear();
        ids.extend_from_slice(&self.active);
        ids.extend(self.indexed..count);
        if !self.blocks.is_empty() {
            let span = range + self.wake_reach;
            let lo = block(Cell::from_meters((origin - span).to_array()));
            let hi = block(Cell::from_meters((origin + span).to_array()));
            let volume = (0..3).fold(1i64, |v, i| v.saturating_mul(hi[i] - lo[i] + 1));
            let mut add = |cells: &HashSet<Cell>| {
                for c in cells {
                    if let Some(group) = self.asleep.get(c) {
                        ids.extend_from_slice(group);
                    }
                }
            };
            if volume > self.blocks.len() as i64 {
                for (key, cells) in &self.blocks {
                    if (0..3).all(|i| (lo[i]..=hi[i]).contains(&key[i])) {
                        add(cells);
                    }
                }
            } else {
                for z in lo[2]..=hi[2] {
                    for y in lo[1]..=hi[1] {
                        for x in lo[0]..=hi[0] {
                            if let Some(cells) = self.blocks.get(&[x, y, z]) {
                                add(cells);
                            }
                        }
                    }
                }
            }
        }
        ids.sort_unstable();
        ids.dedup();
    }

    // A kick or a pick-up affects one fragment. Other pieces may share
    // its support without participating in this contact.
    pub(super) fn wake_one(&mut self, pieces: &mut [Loose], id: usize) {
        let piece = &mut pieces[id];
        piece.quiet = 0.;
        let Some(cell) = piece.support_cell.take() else {
            return;
        };
        let Some(group) = self.asleep.get_mut(&cell) else {
            return;
        };
        let Some(slot) = group.iter().position(|&i| i == id) else {
            return;
        };
        group.swap_remove(slot);
        self.active.push(id);
        if group.is_empty() {
            self.wake(pieces, cell);
        }
    }

    // Salvage is applied before integration. Remove the stored fragment
    // from both the moving and sleeping indexes, repairing the swapped ID.
    pub(super) fn extract(&mut self, pieces: &mut Vec<Loose>, id: usize) -> Loose {
        let last = pieces.len() - 1;
        self.stepped.clear();
        if id < self.indexed {
            self.wake_one(pieces, id);
            self.active.retain(|&i| i != id);
            if last != id {
                if last >= self.indexed {
                    self.active.push(id);
                } else if let Some(i) = self.active.iter_mut().find(|i| **i == last) {
                    *i = id;
                } else {
                    let c = pieces[last].support_cell.expect("sleeping chip support");
                    let group = self.asleep.get_mut(&c).expect("indexed chip support");
                    let i = group
                        .iter_mut()
                        .find(|i| **i == last)
                        .expect("sleeping chip");
                    *i = id;
                }
            }
        }
        self.indexed = self.indexed.min(last);
        pieces.swap_remove(id)
    }

    pub(super) fn wake(&mut self, pieces: &mut [Loose], cell: Cell) {
        if let Some(ids) = self.asleep.remove(&cell) {
            let key = block(cell);
            let supports = self.blocks.get_mut(&key).unwrap();
            supports.remove(&cell);
            if supports.is_empty() {
                self.blocks.remove(&key);
            }
            for id in ids {
                pieces[id].quiet = 0.;
                pieces[id].support_cell = None;
                self.active.push(id);
            }
        }
    }

    pub(super) fn wake_near(&mut self, pieces: &mut [Loose], cuts: &[Cell]) {
        if cuts.is_empty() || (self.asleep.is_empty() && self.active.is_empty()) {
            return;
        }
        // A connected divot can contain dozens of adjacent cuts, a quarry
        // slot thousands. Visit each overlapping support bucket once.
        let mut lo = cuts[0];
        let mut hi = lo;
        for c in cuts {
            lo.x = lo.x.min(c.x);
            lo.y = lo.y.min(c.y);
            lo.z = lo.z.min(c.z);
            hi.x = hi.x.max(c.x);
            hi.y = hi.y.max(c.y);
            hi.z = hi.z.max(c.z);
        }
        let bounds = (center(lo), center(hi));
        let mut candidates = Vec::new();
        // Allow one diagonal from the supporting cell to the chip center
        // plus a diagonal and two chip edges around each cut.
        let reach = (self.wake_reach / voxel_size()).ceil() as i64 + 2;
        let min = block(Cell {
            x: lo.x - reach,
            y: lo.y - reach,
            z: lo.z - reach,
        });
        let max = block(Cell {
            x: hi.x + reach,
            y: hi.y + reach,
            z: hi.z + reach,
        });
        let volume = (0..3).fold(1_i64, |v, n| v.saturating_mul(max[n] - min[n] + 1));
        if volume > self.blocks.len() as i64 {
            for (key, bucket) in &self.blocks {
                if (0..3).all(|n| (min[n]..=max[n]).contains(&key[n])) {
                    candidates.extend(bucket.iter().copied());
                }
            }
        } else {
            for x in min[0]..=max[0] {
                for y in min[1]..=max[1] {
                    for z in min[2]..=max[2] {
                        if let Some(bucket) = self.blocks.get(&[x, y, z]) {
                            candidates.extend(bucket.iter().copied());
                        }
                    }
                }
            }
        }
        // Keep water sweeps deterministic across randomized hash tables.
        candidates.sort_unstable();
        let active_before = self.active.len();
        for c in candidates {
            if self
                .asleep
                .get(&c)
                .is_some_and(|ids| ids.iter().any(|&i| nearby(&pieces[i], cuts, bounds)))
            {
                self.wake(pieces, c);
            }
        }
        for &i in &self.active[..active_before] {
            if nearby(&pieces[i], cuts, bounds) {
                pieces[i].quiet = 0.;
            }
        }
    }

    #[cfg(test)]
    pub(super) fn advance(
        &mut self,
        pieces: &mut [Loose],
        world: &World,
        dt: f32,
        clearance: &mut destruction::Clearance,
        cells: &mut destruction::CollisionCells,
    ) {
        self.advance_with_surface(pieces,world,dt,clearance,cells,None);
    }
    pub(super) fn advance_with_surface(
        &mut self,
        pieces: &mut [Loose],
        world: &World,
        dt: f32,
        clearance: &mut destruction::Clearance,
        cells: &mut destruction::CollisionCells,
        surface: Option<&crate::voxel_waves::Surface>,
    ) {
        // Index restored chips before checking supports. A cut can occur
        // after loading a save but before the first simulation step.
        self.active.extend(self.indexed..pieces.len());
        self.indexed = pieces.len();
        if self.revision != Some(world.revision()) {
            cells.invalidate();
            self.revision = Some(world.revision());
            if !self.asleep.is_empty() {
                let changed = self.cursor.as_ref().and_then(|c| world.edit_candidates(c));
                let mut candidates =
                    changed.unwrap_or_else(|| self.asleep.keys().copied().collect());
                candidates.sort_unstable();
                for c in candidates {
                    if self.asleep.contains_key(&c) && !world.blocking_material(c).is_blocking() {
                        self.wake(pieces, c);
                    }
                }
            }
            self.cursor = Some(world.edit_cursor());
            for &i in &self.active {
                let chip = &mut pieces[i];
                if chip
                    .support_cell
                    .is_some_and(|c| !world.blocking_material(c).is_blocking())
                {
                    chip.quiet = 0.;
                    chip.support_cell = None;
                }
            }
        }
        std::mem::swap(&mut self.active, &mut self.stepped);
        self.active.clear();
        let count = (dt * 120.).ceil().max(1.) as u32;
        for &id in &self.stepped {
            let chip = &mut pieces[id];
            chip.previous = chip.body.pose;
            chip.exchange = Default::default();
            for _ in 0..count {
                chip.tick(world, dt / count as f32, clearance, cells, surface);
            }
            if let Some(c) = chip.support_cell.filter(|_| chip.quiet >= 0.4) {
                self.wake_reach = self
                    .wake_reach
                    .max(2. * f64::from(chip.body.shape.size.length() + chip.edge));
                self.blocks.entry(block(c)).or_default().insert(c);
                self.asleep.entry(c).or_default().push(id);
            } else {
                self.active.push(id);
            }
        }
    }
}

fn nearby(chip: &Loose, cuts: &[Cell], bounds: (DVec3, DVec3)) -> bool {
    let radius = f64::from(chip.body.shape.size.length() + 2. * chip.edge);
    let p = chip.body.pose.center;
    if p.distance_squared(p.clamp(bounds.0, bounds.1)) >= radius * radius {
        return false;
    }
    cuts.iter()
        .any(|&c| center(c).distance_squared(chip.body.pose.center) < radius * radius)
}

/// A fragment's diagonal encloses every voxel corner even for a very
/// asymmetric center of mass. Test the four lateral planes in view space.
/// A positive tolerance covers rounding of the split camera and GPU pose.
pub(super) struct Frustum {
    planes: [Vec3; 4],
}
impl Frustum {
    pub(super) fn new(camera: Camera, aspect: f32) -> Self {
        let clip = camera.matrix(camera.position, aspect);
        let w = clip.row(3).truncate();
        let x = clip.row(0).truncate();
        let y = clip.row(1).truncate();
        Self {
            planes: [w + x, w - x, w + y, w - y].map(Vec3::normalize),
        }
    }
    pub(super) fn intersects(&self, relative: DVec3, size: f32) -> bool {
        let p = relative.as_vec3();
        let bound = size + 0.001 + p.abs().max_element() * 0.00001;
        !self.planes.iter().any(|n| n.dot(p) < -bound)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stone_chip(root: Cell, size: IVec3, velocity: Vec3) -> Loose {
        let mut cells = Vec::new();
        for x in 0..size.x {
            for y in 0..size.y {
                for z in 0..size.z {
                    cells.push(Voxel {
                        cell: IVec3::new(x, y, z),
                        color: Rgb::GRAY,
                        pinned: false,
                    });
                }
            }
        }
        Loose::new(
            cells,
            center(root),
            Quat::IDENTITY,
            velocity,
            Vec3::ZERO,
            voxel_size() as f32,
        )
    }

    #[test]
    fn multi_voxel_chip_slides_out_of_fresh_cut_and_hits_opposite_wall() {
        let mut w = World::new(17);
        let root = Cell {
            x: -300,
            y: 1500,
            z: 300,
        };
        for z in -2..10 {
            for y in -2..3 {
                w.set(offset(root, IVec3::new(3, y, z)), Material::Stone);
            }
        }
        for x in -2..3 {
            for y in -2..3 {
                w.set(offset(root, IVec3::new(x, y, 8)), Material::Stone);
            }
        }
        let mut m = Mining::new(false);
        let p = stone_chip(root, IVec3::new(3, 2, 2), Vec3::Z * 9.);
        assert_eq!(p.body.shape.probes.len(), 4 * 3 * 3);
        assert_eq!(p.voxels.len(), 12);
        assert_eq!(p.body.shape.size, Vec3::new(3., 2., 2.) * p.edge);
        let start = p.body.pose.center;
        m.fractures.push(p);
        for _ in 0..2 {
            m.advance(&mut w, Camera::fixture(), false, 1. / 60.);
        }
        let p = &m.fractures[0];
        assert!(p.body.pose.center.z - start.z > 0.28);
        for _ in 0..4 {
            m.advance(&mut w, Camera::fixture(), false, 1. / 60.);
            assert!(m.fractures[0].body.pose.center.z - start.z < 6.1 * voxel_size());
        }
    }

    #[test]
    fn restored_sleepers_check_support_before_their_first_step() {
        let mut w = World::new(17);
        let c = Cell {
            x: -300,
            y: 1500,
            z: 300,
        };
        w.set(c, Material::Air);
        let mut m = Mining::new(false);
        let mut p = stone_chip(offset(c, IVec3::Y), IVec3::new(2, 1, 1), Vec3::ZERO);
        p.quiet = 0.5;
        p.support_cell = Some(c);
        m.fractures.push(p);
        m.advance(&mut w, Camera::fixture(), false, 1. / 60.);
        assert_eq!(m.debris.active, [0]);
        assert!(m.fractures[0].body.velocity.y < 0.);
    }

    #[test]
    fn falling_chip_sleeps_on_floor_then_falls_again_when_excavated() {
        let mut w = World::new(17);
        let c = Cell {
            x: -300,
            y: 1500,
            z: 300,
        };
        let floor = (-10..=10)
            .flat_map(|x| (-10..=10).map(move |z| offset(c, IVec3::new(x, 0, z))))
            .collect::<Vec<_>>();
        w.set_batch(floor.iter().map(|&cell| (cell, Material::Stone)));
        let mut m = Mining::new(false);
        m.fractures.push(stone_chip(
            offset(c, IVec3::Y * 4),
            IVec3::new(3, 1, 2),
            Vec3::ZERO,
        ));
        let step = |m: &mut Mining, w: &mut World| m.advance(w, Camera::fixture(), false, 1. / 60.);
        for _ in 0..360 {
            step(&mut m, &mut w);
        }
        assert!(m.debris.stepped.is_empty());
        let y = m.fractures[0].body.pose.center.y;
        assert!(y > center(c).y && y < center(c).y + 2. * voxel_size());
        w.set_batch(floor.into_iter().map(|cell| (cell, Material::Air)));
        for _ in 0..15 {
            step(&mut m, &mut w);
        }
        assert!(m.fractures[0].body.pose.center.y < y - voxel_size());
    }

    #[test]
    fn sparse_cuts_wake_only_adjacent_sleeping_pieces() {
        let mut w = World::new(17);
        let mut m = Mining::new(false);
        for i in -16..=16 {
            let c = Cell {
                x: 16 * i,
                y: 1500,
                z: 300,
            };
            w.set(c, Material::Stone);
            let mut p = stone_chip(offset(c, IVec3::Y), IVec3::new(2, 1, 1), Vec3::ZERO);
            p.quiet = 0.5;
            p.support_cell = Some(c);
            m.fractures.push(p);
        }
        m.advance(&mut w, Camera::fixture(), false, 1. / 60.);
        assert!(m.debris.active.is_empty());
        let cuts = [-128, 128].map(|x| Cell { x, y: 1500, z: 300 });
        m.debris.wake_near(&mut m.fractures, &cuts);
        assert_eq!(m.debris.active, [8, 24]);
        assert_eq!(m.debris.asleep.len(), 31);
    }

    #[test]
    fn resting_chips_skip_integration_and_wake_on_evicted_support_changes() {
        let mut w = World::new(17);
        let c = Cell {
            x: -300,
            y: 500,
            z: 300,
        };
        w.set(c, Material::Stone);
        let mut m = Mining::new(false);
        let mut p = Loose::new(
            vec![Voxel {
                cell: IVec3::ZERO,
                color: Rgb([20, 30, 40]),
                pinned: false,
            }],
            center(c) + DVec3::Y * voxel_size(),
            Quat::IDENTITY,
            Vec3::ZERO,
            Vec3::ZERO,
            voxel_size() as f32,
        );
        p.quiet = 0.5;
        p.support_cell = Some(c);
        m.fractures.push(p);
        let advance =
            |m: &mut Mining, w: &mut World| m.advance(w, Camera::fixture(), false, 1. / 60.);
        advance(&mut m, &mut w);
        advance(&mut m, &mut w);
        assert!(m.debris.stepped.is_empty() && m.water_impacts(1. / 60.).next().is_none());
        w.set(Cell { x: 1000, ..c }, Material::Stone);
        advance(&mut m, &mut w);
        assert!(m.debris.stepped.is_empty());
        w.set(c, Material::Air);
        w.set_batch((2000..7000).map(|x| (Cell { x, ..c }, Material::Stone)));
        advance(&mut m, &mut w);
        assert_eq!(m.debris.active, [0]);
        assert!(m.debris.blocks.is_empty());
        assert!(m.fractures[0].body.velocity.y < 0.);
    }

    #[test]
    fn conservative_planes_keep_every_visible_corner() {
        for aspect in [0.55, 1., 16. / 9., 3.] {
            let mut camera = Camera::fixture();
            camera.position = DVec3::new(1367., 2165., -89010.);
            for yaw in [-2.4, 0., 1.8] {
                camera.yaw = yaw;
                camera.pitch = 0.6;
                let view = Frustum::new(camera, aspect);
                let forward = camera.direction();
                let right = forward.cross(camera.view_up()).normalize();
                let up = right.cross(forward);
                let half = (camera.fov_y.to_radians() * 0.5).tan();
                let mut skipped = 0;
                for z in [0.03, 0.1, 2., 64., 6000.] {
                    for x in -12..=12 {
                        for y in -12..=12 {
                            let p = (forward
                                + (right * (x as f32 * aspect) + up * y as f32) * (0.1 * half))
                                * z;
                            if !view.intersects(p.as_dvec3(), 0.2) {
                                skipped += 1;
                                for i in 0..8 {
                                    let corner = Vec3::new(
                                        (i & 1) as f32,
                                        ((i >> 1) & 1) as f32,
                                        ((i >> 2) & 1) as f32,
                                    ) - 0.5;
                                    let c = camera.matrix(camera.position, aspect)
                                        * (p + corner * 0.2).extend(1.);
                                    assert!(c.x.abs() > c.w || c.y.abs() > c.w);
                                }
                            }
                        }
                    }
                }
                assert!(skipped > 100);
            }
        }
    }
}
