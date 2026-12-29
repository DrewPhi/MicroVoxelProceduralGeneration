//! A native face changes owners when an excavated or unsupported component
//! leaves terrain. Existing bond damage must follow the component exactly once.
use super::*;
use crate::falling_body::FallingBody;

impl Mining {
    pub(crate) fn terrain_changed(&mut self, world: &World, cells: Vec<Cell>, impulse: Vec3) {
        self.invalidate_terrain(&cells);
        self.support.request(world, cells, impulse);
    }

    pub(super) fn invalidate_terrain(&mut self, cells: &[Cell]) {
        self.invalidate_cut(cells, None);
    }

    pub(super) fn invalidate_cut(&mut self, cells: &[Cell], mask: Option<&frontier_world::CutMask>) {
        self.debris.wake_near(&mut self.fractures, cells, mask);
        if let Some(index) = mask.filter(|_| self.broken_faces.len() < cells.len()) {
            // A large cut often intersects a single old crack or none at all.
            self.broken_faces.retain(|[a, b], _| !index.contains(*a) && !index.contains(*b));
        } else if !self.broken_faces.is_empty() {
            for &c in cells {
                for axis in [IVec3::X, IVec3::Y, IVec3::Z] {
                    self.broken_faces.remove(&[c, offset(c, axis)]);
                    self.broken_faces.remove(&[offset(c, -axis), c]);
                }
            }
        }
        self.aim_signature = None;
    }

    pub(crate) fn receive_ejecta(&mut self, incoming: &mut Vec<FallingBody>) {
        let start = self.detached.len();
        self.detached.append(incoming);
        self.transfer_faces(start);
    }

    pub(super) fn transfer_faces(&mut self, start: usize) {
        if self.hangar.is_some() { self.hangar_transfer(start); }
        if self.broken_faces.is_empty() || self.detached.len() == start {
            return;
        }
        // Index stored damage, never expand sparse rock spans to look for it.
        // Include a neighboring column on each side for crossing faces.
        let mut faces = self.broken_faces.keys().copied().collect::<Vec<_>>();
        faces.sort_unstable_by_key(|[a, _]| a.x);
        for body in &mut self.detached[start..] {
            let (base, min, max) = body.terrain_columns();
            let lo = faces.partition_point(|[a, _]| a.x < min - 1);
            let hi = faces.partition_point(|[a, _]| a.x <= max + 1);
            let mut damaged = false;
            for &ends in &faces[lo..hi] {
                let Some(&expected) = self.broken_faces.get(&ends) else {
                    continue;
                };
                let local = ends.map(|c| Cell {
                    x: c.x - base.x,
                    y: c.y - base.y,
                    z: c.z - base.z,
                });
                let occupied = local.map(|p| body.local_material(p));
                if occupied.iter().all(Option::is_none) {
                    continue;
                }
                let delta = [
                    local[0].x.abs_diff(local[1].x),
                    local[0].y.abs_diff(local[1].y),
                    local[0].z.abs_diff(local[1].z),
                ];
                if delta.into_iter().sum::<u64>() == 1 && occupied == expected.map(Some) {
                    body.inherit_face(local);
                    damaged = true;
                }
                self.broken_faces.remove(&ends);
            }
            if damaged {
                self.body_fractures.enqueue(body.id);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn unsupported_native_beam_keeps_its_old_cut_on_checkpoint_drain() {
        let mut world = World::new(7);
        let mut m = Mining::new(false);
        let cut = Cell {
            x: 19,
            y: 512,
            z: -8,
        };
        let base = offset(cut, IVec3::Y);
        let ground = world.column(cut.x, cut.z).ground_height_cells();
        world.set_batch((ground - 1..=cut.y).map(|y| (Cell { y, ..cut }, Material::Stone)));
        world.set_batch((0..6).map(|x| (offset(base, IVec3::X * x), Material::Stone)));
        let old = [2, 3].map(|x| offset(base, IVec3::X * x));
        m.broken_faces.insert(old, [Material::Stone; 2]);
        world.set(cut, Material::Air);
        m.terrain_changed(&world, vec![cut], Vec3::ZERO);
        m.finish_pending(&mut world).unwrap();
        assert!(m.broken_faces.is_empty());
        assert_eq!(m.detached.len(), 2);
        for part in &m.detached {
            assert_eq!(part.grids.cells.iter().filter(|&&v| v != 0).count(), 3);
        }
        assert!(!m.pending());
    }
}
