//! Continue an isolated impact over the unused fraction of the tick. Forces
//! have already been booked. Only integrate free motion once, with no second
//! gravity, water or wind kick. If the shortened path needs another subsystem,
//! retain the solved contact instead of crossing an untested obstruction.
use super::*;
use crate::physics::Rotation;
use glam::DMat3;

fn drift(node: Node, orientation: Quat, seconds: f64) -> Option<(Pose, Vec3)> {
    if seconds * node.spin.length() > 0.35 {
        return None;
    }
    let axes = DMat3::from_quat(orientation.as_dquat().normalize());
    let inverse = axes.transpose() * node.inverse_inertia * axes;
    let inertia = Rotation {
        tensor: inverse.inverse(),
        inverse,
    };
    let (orientation, spin) = inertia.free_step(orientation, node.spin.as_vec3(), seconds);
    let center = node.center + node.velocity * seconds;
    (center.is_finite() && orientation.is_finite() && spin.is_finite()).then_some((
        Pose {
            center,
            orientation,
        },
        spin,
    ))
}

fn clear(world: &World, start: DVec3, end: DVec3, radius: f32) -> bool {
    // Fail closed for large sweeps. Native composition includes edits, water
    // and vegetation regardless of the camera or currently published tiles.
    let r = f64::from(radius);
    let side = ((end - start).abs() + 2. * r) / frontier_world::voxel_size() + 2.;
    if side.x * side.y * side.z > 4096. {
        return false;
    }
    let lo = Cell::from_meters((start.min(end) - r).to_array());
    let hi = Cell::from_meters((start.max(end) + r).to_array());
    for x in lo.x..=hi.x {
        for z in lo.z..=hi.z {
            let column = world.column(x, z);
            for y in lo.y..=hi.y {
                if column.material(y) != Material::Air {
                    return false;
                }
            }
        }
    }
    true
}

fn radius(part: &Fragment) -> f32 {
    part.shape
        .collision_points
        .iter()
        .map(|g| g.radius)
        .fold(part.shape.size.length() * 0.5, f32::max)
}

fn pose(rock: &FallingBody) -> Pose {
    let (center, orientation) = rock.world_pose();
    Pose {
        center,
        orientation,
    }
}

impl Set<'_> {
    pub(super) fn resume_pair(
        &mut self,
        world: &World,
        dt: f32,
        first: Event,
        contacts: &mut SettledBodies,
        loss: &mut f64,
        hull_start: Option<DVec3>,
    ) {
        let [Actor::Part(p), Actor::Rock(r)] = first.actors else {
            return;
        };
        let remaining = f64::from(dt) * (1. - first.hit.t);
        if !(1e-8..=0.05).contains(&remaining) || self.parts.len() + self.rocks.len() > 128 {
            return;
        }
        // Only stationary neighbors can be queried at their current poses
        // without mixing different clocks. Dense islands retain their stop.
        if self
            .parts
            .iter()
            .enumerate()
            .any(|(i, b)| i != p && b.sleep < 1.2)
            || self
                .rocks
                .iter()
                .enumerate()
                .any(|(i, b)| i != r && !b.sleeping())
        {
            return;
        }

        let a = self.parts[p].pose;
        let b = pose(&self.rocks[r]);
        let na = self.parts[p].node();
        let nb = self.rocks[r].node();
        let ra = radius(&self.parts[p]);
        let rb = self.rocks[r].contact_radius();
        let Some((pa, wa)) = drift(na, a.orientation, remaining) else {
            return;
        };
        let Some((pb, wb)) = drift(nb, b.orientation, remaining) else {
            return;
        };
        if let (Some(hull), Some(start)) = (self.hull.as_ref(), hull_start) {
            // The full construction bounds fit a six metre sphere. Include
            // both endpoints, independent of the vessel's fraction of travel.
            let mid = (start + hull.position()) * 0.5;
            let reach = 6. + start.distance(hull.position()) * 0.5;
            if sweep::reaches(a.center - mid, pa.center - mid, reach + f64::from(ra))
                || sweep::reaches(b.center - mid, pb.center - mid, reach + f64::from(rb))
            {
                return;
            }
        }
        if !clear(world, a.center, pa.center, ra) || !clear(world, b.center, pb.center, rb) {
            return;
        }

        self.parts[p].pose = pa;
        self.parts[p].angular = wa;
        self.rocks[r].restore_contact(pb, wb);
        let rollback = |s: &mut Self| {
            s.parts[p].pose = a;
            s.parts[p].angular = na.spin.as_vec3();
            s.rocks[r].restore_contact(b, nb.spin.as_vec3());
        };
        // A spinning pair may meet again. Do not advance through a new
        // overlapping manifold without solving that contact.
        if self.parts[p]
            .pair_contact(&self.rocks[r])
            .is_some_and(|(_, _, d)| d > 1e-5)
        {
            rollback(self);
            return;
        }
        let mut events = Vec::new();
        for (i, part) in self.parts.iter().enumerate() {
            if i == p {
                continue;
            }
            let reach = f64::from(radius(part) + rb);
            if sweep::reaches(
                part.pose.center - b.center,
                part.pose.center - pb.center,
                reach,
            ) {
                if let Some(hit) = part.first_hit(&self.rocks[r], part.pose, b) {
                    events.push(Event {
                        actors: [Actor::Part(i), Actor::Rock(r)],
                        start: [part.pose, b],
                        hit,
                    });
                }
            }
        }
        for (i, rock) in self.rocks.iter().enumerate() {
            if i == r {
                continue;
            }
            let old = pose(rock);
            let reach = f64::from(rock.contact_radius() + ra);
            if sweep::reaches(a.center - old.center, pa.center - old.center, reach) {
                if let Some(hit) = self.parts[p].first_hit(rock, a, old) {
                    events.push(Event {
                        actors: [Actor::Part(p), Actor::Rock(i)],
                        start: [a, old],
                        hit,
                    });
                }
            }
        }
        let t = events.iter().map(|e| e.hit.t).fold(1., f64::min);
        let ca = a.center.lerp(pa.center, t);
        let cb = b.center.lerp(pb.center, t);
        // Same-kind collisions belong to their original solvers. A sphere
        // bound may conservatively defer this drift but never approves a hit.
        if self.parts.iter().enumerate().any(|(i, other)| {
            i != p
                && sweep::reaches(
                    a.center - other.pose.center,
                    ca - other.pose.center,
                    f64::from(ra + radius(other)),
                )
        }) || self.rocks.iter().enumerate().any(|(i, other)| {
            let c = other.world_pose().0;
            i != r && sweep::reaches(b.center - c, cb - c, f64::from(rb + other.contact_radius()))
        }) {
            rollback(self);
            return;
        }
        if events.is_empty() {
            return;
        }
        events.retain(|e| (e.hit.t - t).abs() < 1e-8);
        // At a second hit, advance both original actors to the SAME time,
        // including a first actor no longer directly involved in the hit.
        let Some((pa, wa)) = drift(na, a.orientation, remaining * t) else {
            rollback(self);
            return;
        };
        let Some((pb, wb)) = drift(nb, b.orientation, remaining * t) else {
            rollback(self);
            return;
        };
        self.parts[p].pose = pa;
        self.parts[p].angular = wa;
        self.rocks[r].restore_contact(pb, wb);
        for event in &mut events {
            event.hit.t = 1.;
        }
        // Carry a still-coincident contact into the graph. A new blow at
        // the leading face can then reach the object following behind.
        let qa = pa.orientation * a.orientation.conjugate();
        let qb = pb.orientation * b.orientation.conjugate();
        let left = ca + qa.as_dquat() * (first.hit.point - a.center);
        let right = cb + qb.as_dquat() * (first.hit.point - b.center);
        if left.distance_squared(right) < 1e-10 {
            events.push(Event {
                actors: first.actors,
                start: [a, b],
                hit: sweep::Hit {
                    t: 1.,
                    point: (left + right) * 0.5,
                    normal: qa.as_dquat() * first.hit.normal,
                },
            });
        }
        for (i, center) in self.solve(&mut events, loss, None) {
            contacts.wake_at(i, &self.rocks[i], center);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use frontier_world::{tree_felling::DetachedVoxelBody, vegetation::PlantVoxel, voxel_size};
    #[test]
    fn remainder_reaches_a_second_target_but_never_goes_through_terrain() {
        if !crate::physics::enabled() {
            return;
        }
        let origin = DVec3::new(0., 4000., 0.);
        let edge = voxel_size();
        for (wall, target) in [(false, false), (true, false), (false, true)] {
            let mut world = World::new(17);
            if wall {
                world.set(
                    Cell::from_meters((origin + DVec3::X * (edge * 2.)).to_array()),
                    Material::Stone,
                );
            }
            let voxel = |x, v| {
                Fragment::voxel(
                    Pose {
                        center: origin + DVec3::X * x,
                        orientation: Quat::IDENTITY,
                    },
                    Vec3::X * v,
                    Vec3::ZERO,
                    edge as f32,
                    1.,
                    [1.; 3],
                )
            };
            let mut scene = Scene::interactive();
            scene.bodies.push(voxel(0.25, 30.));
            scene.contact_starts.push(Pose {
                center: origin - DVec3::X * 0.25,
                orientation: Quat::IDENTITY,
            });
            if target {
                let mut second = voxel(edge * 4., 0.);
                second.sleep = 1.2;
                scene.bodies.push(second);
            }
            let c = Cell::default();
            let mut rock = FallingBody::new(
                DetachedVoxelBody {
                    pivot: c,
                    module: None,
                    voxels: vec![PlantVoxel {
                        cell: c,
                        material: Material::Stone,
                        color: Material::Stone.color(),
                    }],
                },
                Vec3::ZERO,
                17,
            );
            rock.launch(origin, Quat::IDENTITY, Vec3::ZERO, Vec3::ZERO);
            let mut contacts = SettledBodies::default();
            let mut boat = Boat::configured(false, true).0;
            let start = boat.contact_pose();
            let mut grid = FallingBody::new(
                DetachedVoxelBody {
                    pivot: c,
                    module: None,
                    voxels: vec![PlantVoxel {
                        cell: c,
                        material: Material::Wood,
                        color: Material::Wood.color(),
                    }],
                },
                Vec3::ZERO,
                17,
            );
            scene.resolve_actors_in(
                std::slice::from_mut(&mut rock),
                &mut contacts,
                Some((&mut boat, start, &mut grid)),
                &world,
                1. / 60.,
            );
            let distance = rock.world_pose().0.x;
            assert!(scene.pair_loss_j > 0.);
            if wall {
                assert_eq!(distance, 0.);
            } else if target {
                assert!((distance - edge * 3.).abs() < 1e-5, "{distance}");
                assert!(scene.bodies[1].velocity.x > 0.);
                assert_eq!(scene.bodies[1].sleep, 0.);
            } else {
                let speed = rock.node().velocity.x;
                let remaining = (0.25 + edge) / 30.;
                assert!((distance - speed * remaining).abs() < 1e-5, "{distance}");
                assert!(distance > 0.18);
            }
            let momentum = scene
                .bodies
                .iter()
                .map(|b| f64::from(b.shape.mass * b.velocity.x))
                .sum::<f64>()
                + rock.node().velocity.x / rock.node().inverse_mass;
            assert!((momentum - 30.).abs() < 1e-4);
        }
    }
}
