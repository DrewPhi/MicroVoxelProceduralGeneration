//! The same square cutter operates on the first reachable solid face in
//! world space or a rotating lattice. Never send it through a nearer owner.
use super::*;
use crate::falling_body::fracture::Carve;
use frontier_world::construction::Blueprint;

fn bounds(hit: RayHit, layers: i32) -> [Cell; 2] {
    let n = IVec3::from_array(hit.normal);
    let tangent = 3 * (IVec3::ONE - n.abs());
    let end = -(layers - 1) * n;
    [
        offset(hit.cell, end.min(IVec3::ZERO) - tangent),
        offset(hit.cell, end.max(IVec3::ZERO) + tangent),
    ]
}

fn within_reach(
    [lo, hi]: [Cell; 2],
    eye: DVec3,
    body: Option<&crate::falling_body::FallingBody>,
) -> bool {
    // For each cell the nearest point is the closest point of its solid
    // cube in local space. That distance is convex on the selected box.
    (0..8).all(|i| {
        let c = Cell {
            x: if i & 1 == 0 { lo.x } else { hi.x },
            y: if i & 2 == 0 { lo.y } else { hi.y },
            z: if i & 4 == 0 { lo.z } else { hi.z },
        };
        let d = if let Some(body) = body {
            let (point, q) = body.face_pose(c);
            q.as_dquat().normalize().inverse() * (eye - point)
        } else {
            eye - center(c)
        };
        (d.abs() - DVec3::splat(voxel_size() * 0.5))
            .max(DVec3::ZERO)
            .length_squared()
            <= crate::EDIT_REACH.powi(2)
    })
}

impl crate::Viewer {
    pub(crate) fn bore(&mut self, layers: i32) -> Result<usize, &'static str> {
        let gpu = self.gpu.as_ref().ok_or("Terrain unavailable")?;
        let game = &mut self.game;
        let mining = game.mining.as_mut().ok_or("Tool unavailable")?;
        let (eye, direction) = crate::camera::pick_ray(&game.world, game.camera);
        let target = mining
            .nearest_solid(&game.world, eye, direction, crate::EDIT_REACH)
            .ok_or("Aim at a solid face")?;
        let reach = crate::shared_world::Reach::near(
            eye,
            game.rowing.as_ref(),
            game.parked_aircraft.as_ref(),
        );
        if reach.blocked(eye, direction, target.hit.distance)
            || construction::obstructed(mining, eye, target.point, &game.destruction.bodies)
        {
            return Err("A nearer object blocks the cut");
        }
        let project = game.project.as_ref();
        mining.bore_at(&mut game.world, eye, target, layers, |c| {
            (if gpu.earth.active() {
                crate::highland_edits::point(c).is_some()
            } else {
                gpu.rolling.as_ref().is_some_and(|r| r.owns_column(c))
            }) && project.is_none_or(|p| !p.session.reserved_water_endpoint(c))
        })
    }
}

impl Mining {
    fn bore_at(
        &mut self,
        world: &mut World,
        eye: DVec3,
        target: Aim,
        layers: i32,
        available: impl Fn(Cell) -> bool,
    ) -> Result<usize, &'static str> {
        if !(1..=128).contains(&layers) {
            return Err("Invalid cutter depth");
        }
        if self.bore.is_some() {
            return Err("Waiting for the previous cut");
        }
        let region = bounds(target.hit, layers);
        let body = match target.body {
            Some(id) => Some(
                self.detached
                    .iter()
                    .find(|b| b.id == id)
                    .ok_or("Aim again")?,
            ),
            None => None,
        };
        if !within_reach(region, eye, body) {
            return Err("Cut exceeds 8 m. Move closer or reduce depth.");
        }
        if let Some(parent) = body {
            let cmd = Carve::start(parent, region)?;
            let count = cmd.count();
            self.bore = Some(cmd);
            self.poll_bore(false);
            return Ok(count);
        }
        let preview = Blueprint::preview_cut(world, region[0], region[1])
            .map_err(|_| "No editable cells in reach")?;
        if preview
            .changes()
            .iter()
            .any(|change| !available(change.cell))
        {
            return Err("Cut crosses a reserved or unloaded cell");
        }
        let count = preview.changes().len();
        self.apply_build(world, preview)
            .map_err(|_| "World changed. Aim again.")?;
        Ok(count)
    }

    pub(super) fn poll_bore(&mut self, wait: bool) {
        if self.bore.as_ref().is_none_or(|job| !wait && !job.ready()) {
            return;
        }
        let job = self.bore.take().unwrap();
        match job.commit(&mut self.detached, &self.body_fractures) {
            Ok(count) => {
                self.worker.invalidate();
                self.contacts.edited();
                self.aim_signature = None;
                self.mined += count;
                self.impacts += 1;
            }
            Err(reason) => self.save_notice = Some((Instant::now(), reason)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::falling_body::FallingBody;
    use frontier_world::{tree_felling::DetachedVoxelBody, vegetation::PlantVoxel};

    #[test]
    fn nearer_rotated_body_shields_wall_and_cut_survives_reload() {
        let mut world = World::empty(7);
        let root = Cell {
            x: 400,
            y: 103,
            z: -304,
        };
        let wall = offset(root, IVec3::Z * 16);
        world.set(wall, Material::Stone);
        let mut mining = Mining::default();
        let voxels = (-18..=18)
            .flat_map(|x| {
                (-5..=5).flat_map(move |y| {
                    (-4..=4).map(move |z| PlantVoxel {
                        cell: Cell { x, y, z },
                        material: Material::Wood,
                        color: [0.8, 0.5, 0.2],
                    })
                })
            })
            .collect();
        let mut body = FallingBody::new(
            DetachedVoxelBody {
                pivot: Cell::default(),
                voxels,
                module: None,
            },
            Vec3::ZERO,
            0,
        );
        body.set_model_pose(center(root), Quat::from_rotation_z(0.7));
        mining.detached.push(body);
        let eye = center(root) - DVec3::Z * 1.5;
        let target = mining
            .nearest_solid(&world, eye, Vec3::Z, crate::EDIT_REACH)
            .unwrap();
        assert!(target.body.is_some());
        let total = mining.detached[0].native_cells();
        assert_eq!(
            mining.bore_at(&mut world, eye, target, 128, |_| true),
            Err("Cut exceeds 8 m. Move closer or reduce depth.")
        );
        let n = mining
            .bore_at(&mut world, eye, target, 9, |_| false)
            .unwrap();
        mining.finish_pending(&mut world).unwrap();
        assert_eq!(n, 7 * 7 * 9);
        assert_eq!(world.material(wall), Material::Stone);
        assert_eq!(mining.detached[0].native_cells(), total - n);
        let save = session::encode(&world, &mining, &mut Default::default()).unwrap();
        let (mut loaded, mut next, _) =
            session::load(World::empty(7), false, vec![], Some(&save)).unwrap();
        let back = next
            .nearest_solid(&loaded, eye, Vec3::Z, crate::EDIT_REACH)
            .unwrap();
        assert_eq!(back.body, None);
        assert_eq!(back.hit.cell, wall);
        assert!(next.bore_at(&mut loaded, eye, back, 1, |_| false).is_err());
        assert_eq!(loaded.material(wall), Material::Stone);
        assert_eq!(
            next.bore_at(&mut loaded, eye, back, 1, |_| true).unwrap(),
            1
        );
        next.finish_pending(&mut loaded).unwrap();
        assert_eq!(loaded.material(wall), Material::Air);
    }
}
