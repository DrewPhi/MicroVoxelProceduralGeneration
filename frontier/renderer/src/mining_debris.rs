//! Loose pieces keep stable indices in the rendering array. Only moving pieces
//! participate in integration and water sweeps, including their last step.
use super::*;

#[derive(Default)]
pub(super) struct Debris {
    indexed: usize,
    pub(super) active: Vec<usize>,
    pub(super) stepped: Vec<usize>,
    asleep: HashMap<Cell, Vec<usize>>,
    blocks: HashMap<[i64; 3], HashSet<Cell>>,
    radius: f64,
    revision: Option<u64>,
    cursor: Option<frontier_world::EditCursor>,
}

fn block(c: Cell) -> [i64; 3] {
    [c.x >> 3, c.y >> 3, c.z >> 3]
}

impl Debris {
    fn wake(&mut self, pieces: &mut [Loose], cell: Cell) {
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
        // The supporting contact can be one full bounding diagonal from
        // the center. Include the extent of the support voxel as well.
        let reach = (2. * self.radius / voxel_size()).ceil() as i64 + 4;
        let mut candidates = Vec::new();
        let mut visited = HashSet::new();
        for &c in cuts {
            let min = block(Cell {
                x: c.x - reach,
                y: c.y - reach,
                z: c.z - reach,
            });
            let max = block(Cell {
                x: c.x + reach,
                y: c.y + reach,
                z: c.z + reach,
            });
            for x in min[0]..=max[0] {
                for y in min[1]..=max[1] {
                    for z in min[2]..=max[2] {
                        let key = [x, y, z];
                        if visited.insert(key) {
                            if let Some(bucket) = self.blocks.get(&key) {
                                candidates.extend(bucket.iter().copied());
                            }
                        }
                    }
                }
            }
        }
        for c in candidates {
            if self
                .asleep
                .get(&c)
                .is_some_and(|ids| ids.iter().any(|&i| nearby(&pieces[i], cuts)))
            {
                self.wake(pieces, c);
            }
        }
        for &i in &self.active {
            if nearby(&pieces[i], cuts) {
                pieces[i].quiet = 0.;
            }
        }
    }

    pub(super) fn advance(
        &mut self,
        pieces: &mut [Loose],
        world: &World,
        dt: f32,
        clearance: &mut destruction::Clearance,
        cells: &mut destruction::CollisionCells,
    ) {
        if self.revision != Some(world.revision()) {
            cells.invalidate();
            self.revision = Some(world.revision());
            if !self.asleep.is_empty() {
                let changed = self.cursor.as_ref().and_then(|c| world.edit_candidates(c));
                let candidates = changed.unwrap_or_else(|| self.asleep.keys().copied().collect());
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
        self.active.extend(self.indexed..pieces.len());
        self.indexed = pieces.len();
        std::mem::swap(&mut self.active, &mut self.stepped);
        self.active.clear();
        let count = (dt * 120.).ceil().max(1.) as u32;
        for &id in &self.stepped {
            let chip = &mut pieces[id];
            chip.previous = chip.body.pose;
            for _ in 0..count {
                chip.tick(world, dt / count as f32, clearance, cells);
            }
            if let Some(c) = chip.support_cell.filter(|_| chip.quiet >= 0.4) {
                self.radius = self.radius.max(f64::from(chip.body.shape.size.length()));
                self.blocks.entry(block(c)).or_default().insert(c);
                self.asleep.entry(c).or_default().push(id);
            } else {
                self.active.push(id);
            }
        }
    }
}

fn nearby(chip: &Loose, cuts: &[Cell]) -> bool {
    let radius = f64::from(chip.body.shape.size.length() + 2. * chip.edge);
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
