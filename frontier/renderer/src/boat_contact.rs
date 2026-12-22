//! Couple detached objects and the vessel at the actual solid hull cells.
//! Water displacement samples inside an open hold are not collision geometry.
use super::*;
use crate::{destruction::Pose, falling_body::FallingBody, physics::contact::Exchange};

use crate::falling_body::sweep;

impl Boat {
    pub(crate) fn contact_pose(&self) -> Pose {
        Pose {
            center: self.center,
            orientation: self.rot,
        }
    }

    #[cfg(test)]
    fn contact_bodies(&mut self, bodies: &mut [FallingBody], candidates: &[usize]) -> Vec<usize> {
        let mut candidates = candidates.to_vec();
        candidates.sort_unstable();
        candidates.dedup();
        let inputs: Vec<_> = candidates
            .into_iter()
            .map(|i| {
                let (center, orientation) = bodies[i].world_pose();
                (
                    i,
                    Pose {
                        center,
                        orientation,
                    },
                )
            })
            .collect();
        self.sweep_contacts(bodies, &inputs, self.contact_pose())
            .into_iter()
            .map(|(i, _)| i)
            .collect()
    }

    fn first_contact(&self, body: &FallingBody, start: Pose, old: Pose) -> Option<sweep::Hit> {
        let radius = self.shell.as_ref().map_or(2.1, |s| s.radius + E);
        let (center, orientation) = body.world_pose();
        let span = f64::from(radius + body.contact_radius());
        if !sweep::reaches(start.center - old.center, self.center - center, span) {
            return None;
        }
        if (start.center - old.center).distance_squared(self.center - center) > 1e-14
            || start.orientation != self.rot
            || old.orientation != orientation
        {
            let shift = self.hull.dry.center.as_vec3() - self.hull.com;
            let points = self
                .hull
                .samples
                .iter()
                .filter(|s| s.solid)
                .map(|s| s.arm + shift);
            if let Some(hit) = sweep::lattice(
                body,
                start,
                self.contact_pose(),
                old,
                radius,
                Vec3::splat(E),
                points,
            ) {
                return Some(hit);
            }
        }
        if self.center.distance_squared(center) > span * span {
            return None;
        }
        let shift = self.hull.dry.center.as_vec3() - self.hull.com;
        let points = self
            .hull
            .samples
            .iter()
            .filter(|s| s.solid)
            .map(|s| s.arm + shift);
        body.lattice_overlap(self.contact_pose(), E, points)
            .map(|(point, normal)| sweep::Hit {
                t: 1.,
                point,
                normal,
            })
    }

    pub(crate) fn sweep_contacts(
        &mut self,
        bodies: &mut [FallingBody],
        candidates: &[(usize, Pose)],
        start: Pose,
    ) -> Vec<(usize, DVec3)> {
        let mut touched = Vec::new();
        if !physics::enabled() {
            return touched;
        }
        let mut events: Vec<_> = candidates
            .iter()
            .filter_map(|&(i, old)| {
                let b = bodies.get(i)?;
                Some((i, old, self.first_contact(b, start, old)?))
            })
            .collect();
        events.sort_unstable_by(|a, b| {
            a.2.t
                .total_cmp(&b.2.t)
                .then_with(|| bodies[a.0].id.cmp(&bodies[b.0].id))
        });
        let mut shortened = false;
        for (i, old, hit) in events {
            let body = &mut bodies[i];
            let hit = if shortened {
                let Some(hit) = self.first_contact(body, start, old) else {
                    continue;
                };
                hit
            } else {
                hit
            };
            let after = self.contact_pose();
            let (center, orientation) = body.world_pose();
            let end = Pose {
                center,
                orientation,
            };
            let saved = if hit.t < 1. {
                let spin = self.omega;
                self.rewind_pose(start, hit.t);
                Some((spin, body.rewind_contact(old, hit.t)))
            } else {
                None
            };
            let boat = self.contact_site(hit.point);
            let other = body.contact_site(hit.point);
            let j = Exchange::stop(boat, other, hit.normal, 0.48).impulse;
            if j.length_squared() < 1e-18 {
                if let Some((spin, old_spin)) = saved {
                    self.center = after.center;
                    self.rot = after.orientation;
                    self.omega = spin;
                    body.restore_contact(end, old_spin);
                }
                continue;
            }
            self.contact_reaction(boat, j);
            body.contact_reaction(other, -j);
            shortened |= hit.t < 1.;
            touched.push((i, center));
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

    #[test]
    fn fast_throw_stops_at_first_plank_and_passes_an_open_port() {
        if !physics::enabled() {
            return;
        }
        for breach in [false, true] {
            let mut boat = Boat::configured(false, true).0;
            boat.hull = hull(Layout { cargo: 0, breach }, true).0;
            boat.rot = Quat::from_rotation_z(0.21);
            let before = boat.contact_pose();
            let mut rock = stone(&boat, Vec3::new(0., 2.5 * E, -8. * E), Vec3::Y * 44.);
            let (end, q) = rock.world_pose();
            let start = Pose {
                center: end - (q * Vec3::Y * 0.9).as_dvec3(),
                orientation: q,
            };
            let result =
                boat.sweep_contacts(std::slice::from_mut(&mut rock), &[(0, start)], before);
            if breach {
                assert!(result.is_empty());
                assert_eq!(rock.world_pose().0, end);
            } else {
                assert_eq!(result.len(), 1);
                let local =
                    q.conjugate() * (rock.world_pose().0 - before.center).as_vec3() + boat.hull.com;
                assert!((local.y + E).abs() < 1e-4, "{local:?}");
                assert!(boat.vel.dot(q * Vec3::Y) > 0.);
            }
        }
    }
    #[test]
    fn moving_rotated_hull_cannot_cross_stationary_cell() {
        if !physics::enabled() {
            return;
        }
        let mut boat = Boat::configured(false, true).0;
        let mut rock = stone(&boat, Vec3::new(0., -0.25, 0.), Vec3::ZERO);
        let (center, orientation) = rock.world_pose();
        let start = boat.contact_pose();
        boat.center -= (boat.rot * Vec3::Y * 0.9).as_dvec3();
        boat.vel = boat.rot * -Vec3::Y * 30.;
        boat.rot *= Quat::from_rotation_x(0.16);
        let hit = boat.sweep_contacts(
            std::slice::from_mut(&mut rock),
            &[(
                0,
                Pose {
                    center,
                    orientation,
                },
            )],
            start,
        );
        assert_eq!(hit.len(), 1);
        assert!(boat.center.distance(start.center) < 0.25);
        assert!(rock.world_velocity(center).dot(start.orientation * Vec3::Y) < 0.);
    }

    #[test]
    fn moving_body_outside_both_endpoint_queries_still_meets_the_hull() {
        if !physics::enabled() {
            return;
        }
        let world = frontier_world::World::new(7);
        let mut scene = crate::falling_body::contacts::SettledBodies::default();
        let mut boat = Boat::configured(false, true).0;
        boat.center = DVec3::new(-20., 4000., 30.);
        boat.rot = Quat::IDENTITY;
        let before = boat.contact_pose();
        let mut bodies = [stone(&boat, -Vec3::Y * 8., Vec3::Y * 160.)];
        let initial = bodies[0].world_pose().0;
        scene.track_actors(true);
        scene.advance(&mut bodies, &world, 0.1);
        assert!(scene.near(&bodies, boat.center, 6.).is_empty());
        let candidates = scene.vessel_candidates(&bodies, boat.center, boat.center);
        assert_eq!(candidates.len(), 1);
        assert_eq!(candidates[0].1.center, initial);
        assert_eq!(
            boat.sweep_contacts(&mut bodies, &candidates, before).len(),
            1
        );
        assert!(boat.vel.y > 0.);
        assert!(
            (bodies[0].world_pose().0.y - boat.center.y + f64::from(boat.hull.com.y + E)).abs()
                < 1e-4
        );
        // Never replay a consumed sweep when the world pauses.
        assert_eq!(
            scene.vessel_candidates(&bodies, boat.center, boat.center)[0]
                .1
                .center,
            bodies[0].world_pose().0
        );
    }

    #[test]
    fn spinning_hull_rewind_transfers_glancing_momentum_without_added_energy() {
        if !physics::enabled() {
            return;
        }
        let mut boat = Boat::configured(false, true).0;
        boat.rot = Quat::from_rotation_y(0.43);
        let before = boat.contact_pose();
        let w = Vec3::new(0.37, -0.61, 1.7);
        let (q, omega) = boat.hull.rigid.free_step(before.orientation, w, 1. / 60.);
        boat.rot = q;
        boat.omega = q.conjugate() * omega;
        let mut rock = stone(&boat, Vec3::new(0.04, 0.12, 0.), Vec3::new(2., 12., 1.));
        let (end, orientation) = rock.world_pose();
        let initial = Pose {
            center: end - rock.world_velocity(end).as_dvec3() / 40.,
            orientation,
        };
        let state = |h: &Boat, b: &FallingBody| {
            let angular = h.hull.rigid.tensor * h.omega.as_dvec3();
            let (center, _) = b.world_pose();
            let site = b.contact_site(center);
            let mass = site.inverse_mass.recip();
            let v = site.velocity;
            let ux = b.world_velocity(center + DVec3::X).as_dvec3() - v;
            let uy = b.world_velocity(center + DVec3::Y).as_dvec3() - v;
            let spin = DVec3::new(uy.z, -ux.z, ux.y);
            let l = site.inverse_inertia.inverse() * spin;
            let total = h.rot.as_dquat() * angular + (center - h.center).cross(v) * mass + l;
            let energy = angular.dot(h.omega.as_dvec3())
                + f64::from(h.hull.mass) * h.vel.as_dvec3().length_squared()
                + v.length_squared() * mass
                + l.dot(spin);
            (total, energy)
        };
        let (momentum, energy) = state(&boat, &rock);
        let touched = boat.sweep_contacts(std::slice::from_mut(&mut rock), &[(0, initial)], before);
        assert_eq!(touched.len(), 1);
        let (after, remaining) = state(&boat, &rock);
        assert!(
            (momentum - after).length() < 5e-6 * momentum.length(),
            "{momentum:?} vs {after:?}"
        );
        assert!(remaining < energy);
    }
}
