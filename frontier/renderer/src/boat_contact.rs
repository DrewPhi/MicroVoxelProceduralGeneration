//! Couple detached objects and the vessel at the actual solid hull cells.
//! Water displacement samples inside an open hold are not collision geometry.
use super::*;
use crate::{
    destruction::Pose,
    falling_body::FallingBody,
    physics::contact::{Exchange, Site},
};
use glam::DMat3;

impl Boat {
    /// Return touched indices for the owner's sleeping contact index.
    pub(crate) fn contact_bodies(
        &mut self,
        bodies: &mut [FallingBody],
        candidates: &[usize],
    ) -> Vec<usize> {
        let mut touched = Vec::new();
        if candidates.is_empty() || !physics::enabled() {
            return touched;
        }
        // A custom shell bounds sample centres. Include its corner extent
        // when an outer hull cell is rotated toward a detached object.
        let radius = self.shell.as_ref().map_or(2.1, |s| s.radius + E);
        let mut candidates: Vec<_> = candidates
            .iter()
            .copied()
            .filter_map(|i| {
                let b = bodies.get(i)?;
                let reach = f64::from(radius + b.contact_radius());
                (self.center.distance_squared(b.world_pose().0) <= reach * reach).then_some(i)
            })
            .collect();
        candidates.sort_unstable_by_key(|&i| bodies[i].id);
        candidates.dedup();
        if candidates.is_empty() {
            return touched;
        }
        let shift = self.hull.dry.center.as_vec3() - self.hull.com;
        let rotation = DMat3::from_quat(self.rot.as_dquat());
        let inverse = rotation * self.hull.rigid.inverse * rotation.transpose();
        let pose = Pose {
            center: self.center,
            orientation: self.rot,
        };
        for i in candidates {
            let body = &mut bodies[i];
            let points = self
                .hull
                .samples
                .iter()
                .filter(|s| s.solid)
                .map(|s| s.arm + shift);
            let Some((point, normal)) = body.lattice_overlap(pose, E, points) else {
                continue;
            };
            let arm = point - self.center;
            let boat = Site {
                arm,
                velocity: self.vel.as_dvec3() + (rotation * self.omega.as_dvec3()).cross(arm),
                inverse_mass: 1. / f64::from(self.hull.mass),
                inverse_inertia: inverse,
            };
            let other = body.contact_site(point);
            let j = Exchange::stop(boat, other, normal, 0.48).impulse;
            if j.length_squared() < 1e-18 {
                continue;
            }
            self.vel += (j * boat.inverse_mass).as_vec3();
            self.omega += (rotation.transpose() * (inverse * arm.cross(j))).as_vec3();
            body.contact_reaction(other, -j);
            touched.push(i);
        }
        touched
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stone(boat: &Boat, offset: Vec3, velocity: Vec3) -> FallingBody {
        let pivot = Cell { x: 0, y: 0, z: 0 };
        let voxel = PlantVoxel {
            cell: pivot,
            material: Material::Stone,
            color: Material::Stone.color(),
        };
        let mut b = FallingBody::new(
            DetachedVoxelBody {
                pivot,
                module: None,
                voxels: vec![voxel],
            },
            Vec3::ZERO,
            7,
        );
        let position = boat.center + (boat.rot * (offset - boat.hull.com)).as_dvec3();
        b.launch(position, boat.rot, boat.rot * velocity, Vec3::ZERO);
        b
    }

    #[test]
    fn glancing_keel_contact_conserves_momentum_and_uses_global_indices() {
        if !physics::enabled() {
            return;
        }
        for slide in [0., 3.] {
            let mut boat = Boat::configured(false, true).0;
            boat.rot = Quat::from_rotation_z(0.38) * Quat::from_rotation_y(-0.7);
            let mut bodies = [
                stone(&boat, Vec3::new(0., -1., 0.), Vec3::Y),
                stone(
                    &boat,
                    Vec3::new(0., -0.95 * E, 0.),
                    Vec3::new(slide, 6., 0.),
                ),
            ];
            let p = bodies[1].world_pose().0;
            let mass = bodies[1].contact_site(p).inverse_mass.recip();
            let momentum = |b: &Boat, s: &FallingBody| {
                b.vel.as_dvec3() * f64::from(b.hull.mass) + s.world_velocity(p).as_dvec3() * mass
            };
            let before = momentum(&boat, &bodies[1]);
            assert_eq!(boat.contact_bodies(&mut bodies, &[1, 0, 1]), vec![1]);
            assert!((momentum(&boat, &bodies[1]) - before).length() < 1e-5);
            assert!(boat.vel.dot(boat.rot * Vec3::Y) > 0.);
            if slide > 0. {
                assert!(boat.vel.dot(boat.rot * Vec3::X) > 0.);
            }
        }
    }
    #[test]
    fn empty_hold_and_open_breach_do_not_collide() {
        if !physics::enabled() {
            return;
        }
        let mut boat = Boat::configured(false, true).0;
        let mut stone_in_hold = [stone(&boat, Vec3::new(0., 2. * E, -8. * E), -Vec3::Y)];
        assert!(boat.contact_bodies(&mut stone_in_hold, &[0]).is_empty());
        let mut outside = [stone(&boat, Vec3::new(0., -1.02 * E, 0.), Vec3::Y)];
        assert!(boat.contact_bodies(&mut outside, &[0]).is_empty());
        let mut at_port = [stone(&boat, Vec3::new(0., -0.9 * E, -8. * E), Vec3::Y)];
        boat.hull = hull(
            Layout {
                cargo: 0,
                breach: true,
            },
            true,
        )
        .0;
        assert!(boat.contact_bodies(&mut at_port, &[0]).is_empty());
        boat.hull = hull(Layout::default(), true).0;
        assert_eq!(boat.contact_bodies(&mut at_port, &[0]), vec![0]);
    }
}
