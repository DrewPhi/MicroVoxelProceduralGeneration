//! Explicit collection of intact hand-sized fragments. Storage uses the
//! same occupied cells and colors as a loose body, never a synthetic item.
use super::*;
use crate::shared_world::Reach;

const REACH: f64 = 1.85;
const VOLUME: f64 = 0.012;
#[derive(Default)]
pub(super) struct Bag {
    pub pieces: Vec<Loose>,
    pub cooldown: f32,
}

impl Bag {
    pub fn volume(&self) -> f64 {
        self.pieces
            .iter()
            .map(|p| p.voxels.len() as f64 * f64::from(p.edge).powi(3))
            .sum()
    }
    pub fn valid(&self) -> bool {
        self.volume() <= VOLUME
            && self.pieces.len() <= 4096
            && self.pieces.iter().all(|p| {
                (p.edge == EDGE || p.edge == voxel_size() as f32)
                    && p.voxels.len() <= 4096
                    && p.body.shape.size.max_element() <= 0.65
                    && p.voxels
                        .iter()
                        .map(|v| v.cell)
                        .collect::<HashSet<_>>()
                        .len()
                        == p.voxels.len()
            })
    }
}

impl Mining {
    pub(crate) fn carried_kg(&self) -> f64 {
        self.bag.pieces.iter().map(|p| f64::from(p.body.shape.mass)).sum()
    }
    #[cfg(test)]
    pub(crate) fn salvage(
        &mut self,
        world: &World,
        camera: Camera,
        gather: bool,
        release: bool,
        dt: f32,
    ) {
        self.move_piece(world, camera, gather, release, dt, None, Reach::default());
    }

    /// Charge is normalized grip effort. A failed release never consumes an
    /// inventory item or creates a body behind an obstruction.
    pub(crate) fn throw_collected(
        &mut self,
        world: &World,
        camera: Camera,
        charge: f32,
        reach: Reach,
    ) -> bool {
        if !charge.is_finite() || self.bag.pieces.is_empty() || self.bag.cooldown > 0. {
            return false;
        }
        let count = self.bag.pieces.len();
        self.move_piece(
            world,
            camera,
            false,
            true,
            0.,
            Some(charge.clamp(0., 1.)),
            reach,
        );
        self.bag.pieces.len() < count
    }

    pub(crate) fn move_piece(
        &mut self,
        world: &World,
        camera: Camera,
        gather: bool,
        release: bool,
        dt: f32,
        charge: Option<f32>,
        reach: Reach,
    ) {
        if !crate::physics::enabled() || !dt.is_finite() || (charge.is_none() && dt <= 0.) {
            return;
        }
        self.bag.cooldown = (self.bag.cooldown - dt.min(0.1)).max(0.);
        if self.bag.cooldown > 0. || gather == release || self.stroke.is_some() {
            return;
        }
        self.bag.cooldown = 0.18;
        let eye = camera.position;
        let dir = camera.direction().as_dvec3();
        let mut candidates = Vec::new();
        self.debris.near_walk(
            eye,
            DVec3::splat(REACH + 0.5),
            self.fractures.len(),
            &mut candidates,
        );
        let mut occupied = HashMap::new();
        for &id in &candidates {
            let piece = &self.fractures[id];
            if piece.body.pose.center.distance(eye)
                > REACH + f64::from(piece.body.shape.size.length())
            {
                continue;
            }
            for v in &piece.voxels {
                let local = v.cell.as_vec3() * piece.edge - piece.local_center;
                let cell = Cell::from_meters(
                    (piece.body.pose.center + (piece.body.pose.orientation * local).as_dvec3())
                        .to_array(),
                );
                occupied.entry(cell).or_insert(id);
            }
        }
        // Reuse one conservative query for every corner of a carried
        // fragment instead of tracing against all distant sleepers.
        let near = self
            .contacts
            .near(&self.detached, eye, REACH as f32 + 0.001);
        let visible = |point: DVec3, ignore: Option<usize>| {
            let d = point - eye;
            let distance = d.length();
            if distance > REACH || distance < 0.01 {
                return false;
            }
            let direction = d.as_vec3().normalize();
            if reach.blocked(eye, direction, distance)
                || near
                    .iter()
                    .any(|&i| self.detached[i].ray(eye, direction, distance).is_some())
            {
                return false;
            }
            frontier_world::raycast_cells(eye.to_array(), d.to_array(), distance, |c| {
                if occupied.get(&c).is_some_and(|&owner| Some(owner) != ignore) {
                    return Some(Material::Stone);
                }
                let m = world.blocking_material(c);
                m.is_blocking().then_some(m)
            })
            .is_none()
        };
        if gather {
            let room = VOLUME - self.bag.volume();
            let mut choices = Vec::new();
            for id in candidates {
                let p = &self.fractures[id];
                if p.voxels.len() as f64 * f64::from(p.edge).powi(3) > room
                    || p.voxels.len() > 4096
                    || self.bag.pieces.len() >= 4096
                    || p.body.shape.size.max_element() > 0.65
                    || p.body.velocity.length_squared() > 2.25
                {
                    continue;
                }
                let d = p.body.pose.center - eye;
                let along = d.dot(dir);
                let miss = d - along * dir;
                if along <= 0. || d.length() > REACH || miss.length_squared() > 0.4 * 0.4 {
                    continue;
                }
                choices.push((miss.length_squared() + 0.025 * d.length_squared(), id));
            }
            choices.sort_unstable_by(|a, b| a.0.total_cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
            for (_, id) in choices.into_iter().take(24) {
                let chip = &self.fractures[id];
                if !chip.voxels.iter().any(|v| {
                    let local = v.cell.as_vec3() * chip.edge - chip.local_center;
                    visible(
                        chip.body.pose.center + (chip.body.pose.orientation * local).as_dvec3(),
                        Some(id),
                    )
                }) {
                    continue;
                }
                let p = self.debris.extract(&mut self.fractures, id);
                self.bag.pieces.push(p);
                break;
            }
        } else if let Some(chip) = self.bag.pieces.last() {
            // Drop under gravity. Require clearance along the release ray
            // and keep every voxel outside the player hull.
            let launch = charge.map(|effort| launch_motion(chip, camera.direction(), effort));
            for range in [0.9, 0.7, 1.1, 1.4] {
                let destination = eye + dir * range;
                let orientation = launch.map_or(chip.body.pose.orientation, |(q, _, _)| q);
                if !visible(destination, None)
                    || !chip.body.shape.probes.iter().all(|&local| {
                        let pt = destination + (orientation * local).as_dvec3();
                        let d = (pt - eye).abs();
                        d.x.max(d.z) > 0.225 + f64::from(chip.edge) && visible(pt, None)
                    })
                {
                    continue;
                }
                let mut chip = self.bag.pieces.pop().unwrap();
                chip.body.pose.center = destination;
                chip.body.pose.orientation = orientation;
                chip.previous = chip.body.pose;
                chip.body.velocity = launch.map_or(Vec3::ZERO, |(_, v, _)| v);
                chip.body.angular = launch.map_or(Vec3::ZERO, |(_, _, w)| w);
                if launch.is_some() && chip.materials.is_some() && chip.edge == voxel_size() as f32
                {
                    let body = launch_body(&chip, world.seed());
                    self.ledger.thrown_cells += chip.voxels.len() as u64;
                    self.detached.push(body);
                    self.contacts.edited();
                    break;
                }
                chip.body.clock = 0.;
                chip.body.sleep = 0.;
                chip.quiet = 0.;
                chip.support_cell = None;
                chip.exchange = Default::default();
                self.fractures.push(chip);
                break;
            }
        }
    }
}

// Align the thinnest native axis with a slightly upturned skipping
// orientation. The pressure solver alone determines any rebound.
fn launch_motion(chip: &Loose, aim: Vec3, effort: f32) -> (Quat, Vec3, Vec3) {
    let size = chip.body.shape.size;
    let thin = if size.y <= size.x.min(size.z) {
        Vec3::Y
    } else if size.x <= size.z {
        Vec3::X
    } else {
        Vec3::Z
    };
    let forward = aim.with_y(0.).normalize_or_zero();
    let up = (Vec3::Y - forward * 0.38).normalize();
    let orientation = Quat::from_rotation_arc(thin, up);
    let mass = chip.body.shape.mass;
    let tensor = chip.body.shape.inverse_inertia.inverse();
    let inertia = thin.dot(tensor * thin);
    // External hand work is shared between translation and axial spin.
    // Limit both linear and angular speeds for very light pieces.
    let energy = 5. + 135. * effort * effort;
    let speed = (2. * energy * 0.92 / mass).sqrt().min(6. + 20. * effort);
    let spin = (2. * energy * 0.08 / inertia)
        .sqrt()
        .min(30. + 160. * effort);
    (orientation, aim * speed, up * spin)
}

fn launch_body(chip: &Loose, seed: u64) -> crate::falling_body::FallingBody {
    use frontier_world::{tree_felling::DetachedVoxelBody, vegetation::PlantVoxel};
    let media = chip.materials.as_ref().unwrap();
    let pivot = Cell::default();
    // Reconstruct the original linear pigment from the stored sRGB byte.
    let linear = |byte: u8| {
        let x = f32::from(byte) / 255.;
        if x <= 0.04045 {
            x / 12.92
        } else {
            ((x + 0.055) / 1.055).powf(2.4)
        }
    };
    let voxels = chip
        .voxels
        .iter()
        .zip(media.iter())
        .map(|(v, &material)| PlantVoxel {
            cell: offset(pivot, v.cell),
            color: v.color.0.map(linear),
            material,
        })
        .collect();
    let mut body = crate::falling_body::FallingBody::new(
        DetachedVoxelBody {
            pivot,
            voxels,
            module: None,
        },
        Vec3::ZERO,
        seed,
    );
    body.launch(
        chip.body.pose.center,
        chip.body.pose.orientation,
        chip.body.velocity,
        chip.body.angular,
    );
    body
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chip(c: Cell) -> Loose {
        Loose::new(
            vec![Voxel {
                cell: IVec3::ZERO,
                color: Rgb::GRAY,
                pinned: false,
            }],
            center(c),
            Quat::IDENTITY,
            Vec3::ZERO,
            Vec3::ZERO,
            voxel_size() as f32,
        )
    }

    #[test]
    fn salvage_requires_reach_visibility_and_preserves_shape_across_save() {
        if !crate::physics::enabled() {
            return;
        }
        let c = Cell {
            x: 0,
            y: 1200,
            z: 0,
        };
        let wall = offset(c, IVec3::NEG_Z * 11);
        let mut w = World::new(17);
        let mut m = Mining::new(true);
        let mut camera = Camera {
            position: center(c) - DVec3::Z * 3.,
            yaw: 0.,
            pitch: 0.,
            ..Camera::fixture()
        };
        m.fractures.push(chip(c));
        m.salvage(&w, camera, true, false, 0.05);
        assert!(m.bag.pieces.is_empty());
        camera.position = center(c) - DVec3::Z;
        w.set(wall, Material::Stone);
        m.bag.cooldown = 0.;
        m.salvage(&w, camera, true, false, 0.05);
        assert!(m.bag.pieces.is_empty());
        w.set(wall, Material::Air);
        m.bag.cooldown = 0.;
        m.salvage(&w, camera, true, false, 0.05);
        assert!(m.fractures.is_empty());
        let bytes =
            session::encode(&w, &m, &mut crate::play_water::Interactions::default()).unwrap();
        let (mut w, mut m, _) = session::load(World::new(17), true, vec![], Some(&bytes)).unwrap();
        assert_eq!(m.bag.pieces.len(), 1);
        assert!(m.fractures.is_empty());
        m.prepare_foot_contact(center(c) + DVec3::Y, [0., 1.], 0.05, 0.);
        assert_eq!(m.walking_material(c), None);
        assert_eq!(m.foot.impulses, 0);
        w.set(wall, Material::Stone);
        m.salvage(&w, camera, false, true, 0.05);
        assert!(m.fractures.is_empty());
        w.set(wall, Material::Air);
        m.bag.cooldown = 0.;
        m.salvage(&w, camera, false, true, 0.05);
        assert!(m.bag.pieces.is_empty());
        assert_eq!(m.fractures.len(), 1);
        assert_eq!(m.fractures[0].voxels[0].color, Rgb::GRAY);
        assert_eq!(m.fractures[0].voxels[0].cell, IVec3::ZERO);
        m.advance(&mut w, camera, false, 0.05);
        assert!(m.fractures[0].body.velocity.y < 0.);
    }

    #[test]
    fn charged_throw_cannot_cross_wall_or_duplicate_material_and_resumes_in_flight() {
        if !crate::physics::enabled() {
            return;
        }
        let cell = Cell {
            x: 0,
            y: 1200,
            z: 0,
        };
        let mut w = World::new(17);
        let mut m = Mining::new(false);
        let camera = Camera {
            position: center(cell),
            yaw: 0.,
            pitch: 0.,
            ..Camera::fixture()
        };
        let stone = Loose::from_cells(
            [IVec3::ZERO, IVec3::X]
                .map(|cell| Voxel {
                    cell,
                    color: Rgb::GRAY,
                    pinned: false,
                })
                .to_vec(),
            Some(vec![Material::Stone; 2].into_boxed_slice()),
            center(cell),
            Quat::IDENTITY,
            Vec3::ZERO,
            Vec3::ZERO,
            voxel_size() as f32,
        );
        let mass = stone.body.shape.mass;
        let (_, slow, _) = launch_motion(&stone, camera.direction(), 0.);
        let (_, fast, spin) = launch_motion(&stone, camera.direction(), 1.);
        assert!(fast.length() > slow.length());
        assert!(spin.length() > 1.);
        let energy = 0.5
            * (mass * fast.length_squared()
                + stone.body.shape.inverse_inertia.inverse().y_axis.y * spin.length_squared());
        assert!(energy <= 140.01);
        m.bag.pieces.push(stone);
        let wall = offset(cell, IVec3::Z * 6);
        w.set(wall, Material::Stone);
        assert!(!m.throw_collected(&w, camera, 1., Reach::default()));
        assert!(m.detached.is_empty() && m.bag.pieces.len() == 1);
        w.set(wall, Material::Air);
        m.bag.cooldown = 0.;
        assert!(m.throw_collected(&w, camera, 1., Reach::default()));
        assert!(!m.throw_collected(&w, camera, 1., Reach::default()));
        assert!(m.fractures.is_empty() && m.bag.pieces.is_empty());
        assert_eq!(m.ledger.thrown_cells, 2);
        assert_eq!(m.detached.len(), 1);
        let body = &m.detached[0];
        assert_eq!(body.native_cells(), 2);
        let at = body.world_pose().0;
        assert_eq!(body.world_velocity(at), fast);
        assert!((body.pick_response(at, Vec3::X).x.recip() - mass).abs() < 1e-5);
        let point = at + DVec3::X;
        assert!((body.world_velocity(point) - fast - spin.cross(Vec3::X)).length() < 1e-4);
        let bytes =
            session::encode(&w, &m, &mut crate::play_water::Interactions::default()).unwrap();
        let (_, restored, _) = session::load(World::new(17), false, vec![], Some(&bytes)).unwrap();
        assert!(restored.bag.pieces.is_empty());
        assert_eq!(restored.detached.len(), 1);
        assert_eq!(
            restored.detached[0].world_velocity(point),
            body.world_velocity(point)
        );
    }

    #[test]
    fn weighted_chip_keeps_material_and_mass_moments_through_storage_and_release() {
        if !crate::physics::enabled() {
            return;
        }
        let c = Cell {
            x: 0,
            y: 1200,
            z: 0,
        };
        let w = World::new(17);
        let mut m = Mining::new(false);
        let camera = Camera {
            position: center(c) - DVec3::Z,
            yaw: 0.,
            pitch: 0.,
            ..Camera::fixture()
        };
        let materials = vec![Material::Wood, Material::Stone];
        let piece = Loose::from_cells(
            [IVec3::ZERO, IVec3::X]
                .map(|cell| Voxel {
                    cell,
                    color: Rgb::GRAY,
                    pinned: false,
                })
                .to_vec(),
            Some(materials.clone().into_boxed_slice()),
            center(c),
            Quat::IDENTITY,
            Vec3::ZERO,
            Vec3::ZERO,
            voxel_size() as f32,
        );
        let mass = piece.body.shape.mass;
        let local_center = piece.local_center;
        let inertia = piece.body.shape.inverse_inertia;
        m.fractures.push(piece);
        m.prepare_foot_contact(center(c) + DVec3::Y, [0., 0.], 0.05, 0.);
        assert_eq!(m.walking_material(c), Some(Material::Wood));
        assert_eq!(
            m.walking_material(offset(c, IVec3::X)),
            Some(Material::Stone)
        );
        m.salvage(&w, camera, true, false, 0.05);
        assert_eq!(m.bag.pieces.len(), 1);
        let bytes =
            session::encode(&w, &m, &mut crate::play_water::Interactions::default()).unwrap();
        let (w, mut m, _) = session::load(World::new(17), false, vec![], Some(&bytes)).unwrap();
        m.salvage(&w, camera, false, true, 0.05);
        assert!(m.bag.pieces.is_empty());
        let p = &m.fractures[0];
        assert_eq!(p.materials.as_deref(), Some(materials.as_slice()));
        assert_eq!(p.body.shape.mass, mass);
        assert_eq!(p.body.shape.inverse_inertia, inertia);
        assert_eq!(p.local_center, local_center);
    }

    #[test]
    fn wet_chip_response_depends_on_density_and_off_axis_center_of_mass() {
        if !crate::physics::enabled() {
            return;
        }
        let c = Cell {
            x: -11,
            y: 900,
            z: 0,
        };
        let mut w = World::new(7);
        w.set_fluid_occupancy(
            (0..=1).flat_map(|x| (0..=1).map(move |y| (offset(c, IVec3::new(x, y, 0)), true))),
        );
        let dt = crate::physics::seconds(crate::physics::VEHICLE);
        for pair in [
            [Material::Wood; 2],
            [Material::Stone; 2],
            [Material::Wood, Material::Stone],
        ] {
            let mut p = Loose::from_cells(
                [IVec3::ZERO, IVec3::X]
                    .map(|cell| Voxel {
                        cell,
                        color: Rgb::GRAY,
                        pinned: false,
                    })
                    .to_vec(),
                Some(pair.to_vec().into_boxed_slice()),
                center(c),
                Quat::IDENTITY,
                Vec3::X,
                Vec3::ZERO,
                voxel_size() as f32,
            );
            p.body.liquid_step(&w, None, dt, &mut p.exchange);
            let grav = crate::physics::GRAVITY * dt;
            assert_eq!(p.body.velocity.y > grav, pair == [Material::Wood; 2]);
            let reaction = p.body.shape.mass * (p.body.velocity.x - 1.);
            assert!(reaction < 0. && (reaction + p.exchange.impulse.x).abs() < 1e-6);
            if pair[0] != pair[1] {
                assert!(p.body.angular.z < 0.);
            } else {
                assert!(p.body.angular.z.abs() < 1e-5);
            }
        }
    }

    #[test]
    fn salvage_repairs_sleeping_indices_without_waking_neighbors() {
        if !crate::physics::enabled() {
            return;
        }
        let mut w = World::new(17);
        let c = Cell {
            x: 0,
            y: 1200,
            z: 0,
        };
        let floor = offset(c, IVec3::NEG_Y);
        w.set(floor, Material::Stone);
        let mut m = Mining::new(true);
        for _ in 0..3 {
            let mut piece = chip(c);
            piece.support_cell = Some(floor);
            piece.quiet = 0.5;
            m.fractures.push(piece);
        }
        m.advance(&mut w, Camera::fixture(), false, 1. / 60.);
        assert!(m.debris.active.is_empty());
        m.bag.pieces.push(m.debris.extract(&mut m.fractures, 0));
        assert!(m.debris.active.is_empty());
        m.debris.wake(&mut m.fractures, floor);
        m.debris.active.sort_unstable();
        assert_eq!(m.debris.active, [0, 1]);
        m.advance(&mut w, Camera::fixture(), false, 1. / 60.);
        assert_eq!(m.fractures.len(), 2);
        assert_eq!(m.bag.pieces.len(), 1);
    }

    #[test]
    fn salvage_rejects_overfilled_storage() {
        let c = Cell {
            x: 0,
            y: 1200,
            z: 0,
        };
        let mut bag = Bag::default();
        for _ in 0..(VOLUME / voxel_size().powi(3)).floor() as usize {
            bag.pieces.push(chip(c));
        }
        assert!(bag.valid());
        bag.pieces.push(chip(c));
        assert!(!bag.valid());
    }
}
