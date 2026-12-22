//! Adapt native rigid shapes to the same contact solve as the hull and tools.
//! The inverse tensor stored by a falling body is per unit mass.
use super::*;
use crate::physics::contact::{Exchange, Site};

#[derive(Clone, Copy)]
pub(super) struct Motion {
    pub(super) velocity: Vec3,
    pub(super) angular: Vec3,
}

impl Motion {
    pub(super) fn of(body: &FallingBody) -> Self {
        Self {
            velocity: body.velocity,
            angular: body.angular,
        }
    }

    /// Rewind the same planned fall in both the pair and island solvers.
    /// A loaded pivot converts gravitational work into *both* translation
    /// and rotation. Remove work from the cancelled part of that arc in
    /// the inertia metric, without changing the ratio of spin to velocity.
    pub(super) fn rewound(body: &FallingBody, start: Pose, center: DVec3, t: f32) -> (Self, Quat) {
        let (rotation, angular) = body.contact_spin(start.orientation, body.rotation, t);
        let mut motion = Self {
            velocity: body.velocity_at_drop(center.y - body.center.y, STEP),
            angular,
        };
        if !body.anchors.is_empty() {
            // A pair's separation skin can raise its contact center even
            // at t=1. Only the cancelled fraction of the planned drop
            // removes gravitational work, exactly as in the island solve.
            let lost = (start.center.y - body.center.y) * f64::from(1. - t.clamp(0., 1.));
            if lost > 0. {
                let w = angular.as_dvec3();
                let twice_energy = motion.velocity.as_dvec3().length_squared()
                    + w.dot(body.inertia.world(rotation) * w);
                if twice_energy > 0. {
                    let cancelled = 2. * f64::from(destruction::GRAVITY) * lost;
                    let scale = (1. - cancelled / twice_energy).max(0.).sqrt() as f32;
                    motion.velocity *= scale;
                    motion.angular *= scale;
                }
            }
        }
        (motion, rotation)
    }

    pub(super) fn node(self, body: &FallingBody, pose: Pose) -> crate::physics::contact::graph::Node {
        let inverse_mass = f64::from(body.mass).recip();
        crate::physics::contact::graph::Node {
            id: body.id,
            center: pose.center,
            velocity: self.velocity.as_dvec3(),
            spin: self.angular.as_dvec3(),
            inverse_mass,
            inverse_inertia: body.inertia.world_inverse(pose.orientation) * inverse_mass,
        }
    }

    pub(super) fn site(self, body: &FallingBody, pose: Pose, point: DVec3) -> Site {
        self.node(body,pose).site(point)
    }

    pub(super) fn receive(self, site: Site, j: DVec3) -> Self {
        Self {
            velocity: (self.velocity.as_dvec3() + j * site.inverse_mass).as_vec3(),
            angular: (self.angular.as_dvec3() + site.inverse_inertia * site.arm.cross(j)).as_vec3(),
        }
    }

    pub(super) fn apply(self, body: &mut FallingBody) {
        body.velocity = self.velocity;
        body.angular = self.angular;
        body.anchors.clear();
        body.resting = false;
        body.contact_axes = None;
    }
}

pub(super) fn exchange(a: Site, b: Site, normal: Vec3) -> Exchange {
    // Same dry coefficient as the multi-point landing manifold.
    Exchange::stop(a, b, normal.as_dvec3(), 0.65)
}

impl FallingBody {
    pub(in crate::falling_body) fn strike_side(
        &mut self,
        hit: Contact,
        target: Option<&SolidBody<'_>>,
        impacts: &mut Vec<impact::CollisionWork>,
    ) {
        let point = hit.point;
        let motion = Motion::of(self);
        let a = motion.site(self, moving::State::from_body(self).pose(), point);
        let other = target.map(|t| {
            let body = t.collider.tree;
            // A wet sweep may encounter the same wall in another substep.
            let velocity = t.recoil.get().unwrap_or_else(|| Motion::of(body));
            (
                t,
                velocity,
                velocity.site(body, moving::State::from_body(body).pose(), point),
            )
        });
        let b = other.map_or(Site::FIXED, |(_, _, site)| site);
        let result = exchange(a, b, hit.normal);
        let j = result.impulse;
        if j == DVec3::ZERO {
            return;
        }
        motion.receive(a, j).apply(self);
        if let Some((t, velocity, _)) = other {
            t.recoil.set(Some(velocity.receive(b, -j)));
        }
        let closing = -(a.velocity - b.velocity).dot(hit.normal.as_dvec3()) as f32;
        let magnitude = j.dot(hit.normal.as_dvec3()) as f32;
        if impact::CollisionWork::active(closing, magnitude) {
            let surface = match target {
                Some(t) => impact::Surface::Body(t.impact_site(hit)),
                None => impact::Surface::Terrain(hit),
            };
            let work = impact::CollisionWork::new(
                impact::BodySite::at(self, self.impact_cell(hit.local), point),
                surface,
                hit.normal * magnitude,
                closing,
                self.radius * 2.,
            );
            // Sliding loss goes to heat. Only normal loss may break bonds.
            impacts.extend(work.limit_work(result.normal_loss as f32));
        }
    }
}

pub(super) fn moving_pair(
    a: &mut FallingBody,
    pa: Pose,
    ca: DVec3,
    b: &mut FallingBody,
    pb: Pose,
    cb: DVec3,
    fraction: f32,
    point: DVec3,
    normal: Vec3,
    cells: [Cell; 2],
) -> Option<impact::CollisionWork> {
    let sample = |body: &FallingBody, start: Pose, center: DVec3| {
        let (motion, orientation) = Motion::rewound(body, start, center, fraction);
        let site = motion.site(
            body,
            Pose {
                center,
                orientation,
            },
            point,
        );
        (motion, site, orientation)
    };
    // Back up along the incoming relative translation. A normal-only
    // separation would change orbital momentum for glancing impacts.
    // Rotation-only approaches stay at the exact contact pose.
    let n = normal.as_dvec3();
    let relative = a.velocity.as_dvec3() - b.velocity.as_dvec3();
    let (ca, cb) = if relative.dot(n) < 0. {
        let ma = f64::from(a.mass);
        let mb = f64::from(b.mass);
        let skin = relative.normalize_or_zero() * (0.0005 / (ma + mb));
        (ca - skin * mb, cb + skin * ma)
    } else {
        (ca, cb)
    };
    let (ma, sa, qa) = sample(a, pa, ca);
    let (mb, sb, qb) = sample(b, pb, cb);
    let result = exchange(sa, sb, normal);
    let j = result.impulse;
    if j == DVec3::ZERO {
        return None;
    }
    a.center = ca;
    b.center = cb;
    a.rotation = qa;
    b.rotation = qb;
    ma.receive(sa, j).apply(a);
    mb.receive(sb, -j).apply(b);
    let closing = -(sa.velocity - sb.velocity).dot(n) as f32;
    let magnitude = j.dot(n) as f32;
    if !impact::CollisionWork::active(closing, magnitude) {
        return None;
    }
    impact::CollisionWork::new(
        impact::BodySite::at(a, cells[0], point),
        impact::Surface::Body(impact::BodySite::at(b, cells[1], point)),
        normal * magnitude,
        closing,
        a.radius.max(b.radius) * 2.,
    )
    .limit_work(result.normal_loss as f32)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn block(pivot: Cell, material: Material) -> FallingBody {
        FallingBody::new(
            DetachedVoxelBody {
                pivot,
                module: None,
                voxels: vec![PlantVoxel {
                    cell: pivot,
                    material,
                    color: material.color(),
                }],
            },
            Vec3::ZERO,
            7,
        )
    }

    #[test]
    fn moving_contact_at_zero_time_cancels_pivot_gravity() {
        let mut body = block(Cell::default(), Material::Stone);
        let local = Vec3::X * (voxel_size() as f32 * 0.49);
        body.anchors.push(Support {
            world: body.center + local.as_dvec3(),
            local,
            cell: Cell::default(),
        });
        let initial = moving::State::from_body(&body).pose();
        let (q, p) = body.predict_for(STEP);
        body.rotation = q;
        body.center = p;
        body.limit_pivot_work(0., initial.center.y);
        assert!(body.kinetic_energy() > 0. && p.y < initial.center.y);
        let (stopped, _) = Motion::rewound(&body, initial, initial.center, 0.);
        assert!(stopped.velocity.length() < 1e-5);
        assert!(stopped.angular.length() < 1e-4);
        let skin = DVec3::Y * 0.00025;
        let (unblocked, _) = Motion::rewound(&body, initial, p + skin, 1.);
        assert_eq!(unblocked.velocity, body.velocity);
        let mid = initial.center.lerp(p, 0.5);
        let (island, _) = Motion::rewound(&body, initial, mid, 0.5);
        let (pair, _) = Motion::rewound(&body, initial, mid + skin, 0.5);
        assert_eq!(pair.velocity, island.velocity);
        assert_eq!(pair.angular, island.angular);
    }

    #[test]
    fn sliding_native_pair_loses_only_the_solver_work() {
        let c = Cell {
            x: -8,
            y: 1100,
            z: 42,
        };
        let mut a = block(c, Material::Stone);
        let mut b = block(Cell { x: c.x + 1, ..c }, Material::Wood);
        a.velocity = Vec3::new(12., 0., 6.);
        b.velocity = -Vec3::X;
        let momentum = |a: &FallingBody, b: &FallingBody| a.velocity * a.mass + b.velocity * b.mass;
        let total = momentum(&a, &b);
        let energy = a.kinetic_energy() + b.kinetic_energy();
        let pa = moving::State::from_body(&a).pose();
        let pb = moving::State::from_body(&b).pose();
        let point = (pa.center + pb.center) * 0.5;
        let angular = |b: &FallingBody| {
            ((b.center - point).cross(b.velocity.as_dvec3())
                + b.inertia.world(b.rotation) * b.angular.as_dvec3())
                * f64::from(b.mass)
        };
        let original = angular(&a) + angular(&b);
        let (va, vb) = (Motion::of(&a), Motion::of(&b));
        moving_pair(
            &mut a,
            pa,
            pa.center,
            &mut b,
            pb,
            pb.center,
            1.,
            point,
            -Vec3::X,
            [Cell { x: 0, y: 0, z: 0 }; 2],
        );
        assert!((momentum(&a, &b) - total).length() < 1e-5);
        assert!((angular(&a) + angular(&b) - original).length() < 1e-7);
        let q = exchange(
            va.site(&a, moving::State::from_body(&a).pose(), point),
            vb.site(&b, moving::State::from_body(&b).pose(), point),
            -Vec3::X,
        );
        assert!(q.loss > q.normal_loss);
        assert!((energy - a.kinetic_energy() - b.kinetic_energy() - q.loss as f32).abs() < 1e-4);
        assert!(a.angular.y.abs() > 0. && b.angular.y.abs() > 0.);
    }

    #[test]
    fn angular_contact_separates_without_drift_or_repeat_impulse() {
        let c = Cell {
            x: 0,
            y: 1200,
            z: 4,
        };
        let mut a = block(c, Material::Stone);
        let mut b = block(Cell { x: 1, ..c }, Material::Wood);
        a.angular = -Vec3::Z * 45.;
        let pa = moving::State::from_body(&a).pose();
        let pb = moving::State::from_body(&b).pose();
        let point = (pa.center + pb.center) * 0.5 + DVec3::Y * 0.02;
        let energy = a.kinetic_energy() + b.kinetic_energy();
        moving_pair(
            &mut a,
            pa,
            pa.center,
            &mut b,
            pb,
            pb.center,
            1.,
            point,
            -Vec3::X,
            [c; 2],
        );
        assert_eq!((a.center, b.center), (pa.center, pb.center));
        assert!(a.velocity.x < 0. && b.velocity.x > 0.);
        assert!(a.kinetic_energy() + b.kinetic_energy() < energy);
        let second = exchange(
            Motion::of(&a).site(&a, pa, point),
            Motion::of(&b).site(&b, pb, point),
            -Vec3::X,
        );
        assert!(second.impulse.length() < 1e-7);
    }

    #[test]
    fn native_side_strike_wakes_supported_body_and_preserves_horizontal_momentum() {
        if !crate::physics::enabled() {
            return;
        }
        let mut world = World::new(7);
        let floor = Cell {
            x: -16,
            y: 1200,
            z: 36,
        };
        world.set(floor, Material::Stone);
        let mut bodies = vec![block(
            Cell {
                y: floor.y + 3,
                ..floor
            },
            Material::Wood,
        )];
        let mut scene = SettledBodies::default();
        for _ in 0..120 {
            scene.advance(&mut bodies, &world, STEP);
        }
        assert!(bodies[0].resting);
        let mut projectile = block(
            Cell {
                x: floor.x - 3,
                y: floor.y + 1,
                ..floor
            },
            Material::Stone,
        );
        projectile.center.y = bodies[0].center.y + 0.008;
        projectile.velocity = Vec3::X * 36.;
        let initial = projectile.mass * projectile.velocity.x;
        bodies.push(projectile);
        scene.advance(&mut bodies, &world, STEP);
        assert!(!bodies[0].resting && bodies[0].velocity.x > 0.);
        let total = bodies.iter().map(|b| b.velocity.x * b.mass).sum::<f32>();
        assert!((total - initial).abs() < 1e-4);
        assert!(scene.near(&bodies, bodies[0].center, 0.1).contains(&0));
        assert!(scene.buckets.values().all(|indices| !indices.contains(&0)));
        let epoch = scene.epoch;
        scene.wake(0, &bodies[0]);
        assert_eq!(scene.epoch, epoch);
        assert_eq!(scene.awake.iter().filter(|t| t.index == 0).count(), 1);
    }
}

impl FallingBody {
    /// Initial pose of a freshly detached piece. Both velocities are world
    /// vectors and the position is the mass centre, not the model pivot.
    pub(crate) fn launch(&mut self, center: DVec3, rotation: Quat, velocity: Vec3, angular: Vec3) {
        self.center = center;
        self.rotation = rotation.normalize();
        Motion { velocity, angular }.apply(self);
    }

    pub(crate) fn contact_radius(&self) -> f32 {
        self.radius
    }

    pub(crate) fn node(&self) -> crate::physics::contact::graph::Node {
        Motion::of(self).node(self, Pose { center: self.center, orientation: self.rotation })
    }

    pub(crate) fn contact_site(&self, point: DVec3) -> Site {
        Motion::of(self).site(self, moving::State::from_body(self).pose(), point)
    }

    pub(crate) fn contact_reaction(&mut self, site: Site, impulse: DVec3) {
        Motion::of(self).receive(site, impulse).apply(self);
    }

    /// Resolve the deepest overlap with a second oriented voxel lattice.
    /// Averages coplanar points at the same depth so a centred face does not
    /// pick an arbitrary corner. Position is measured from the other COM.
    pub(crate) fn lattice_overlap(
        &self,
        pose: Pose,
        edge: f32,
        points: impl Iterator<Item = Vec3>,
    ) -> Option<(DVec3, DVec3)> {
        self.lattice_overlap_depth(pose, Vec3::splat(edge), points)
            .map(|(p, n, _)| (p, n))
    }

    pub(crate) fn lattice_overlap_depth(
        &self,
        pose: Pose,
        edge: Vec3,
        points: impl Iterator<Item = Vec3>,
    ) -> Option<(DVec3, DVec3, f32)> {
        let own = voxel_size() as f32;
        let inverse = self.rotation.conjugate();
        let relative = inverse * pose.orientation;
        let origin = inverse * (pose.center - self.center).as_vec3() + self.center_local;
        let local = [Vec3::X, Vec3::Y, Vec3::Z];
        let other = local.map(|v| relative * v);
        let width = |a: Vec3| {
            (own * a.abs().element_sum()
                + other
                    .iter()
                    .zip(edge.to_array())
                    .map(|(v, e)| e * a.dot(*v).abs())
                    .sum::<f32>())
                * 0.5
        };
        let bound = Vec3::from_array(local.map(width));
        let axes: [(Vec3, f32); 15] = std::array::from_fn(|i| {
            let axis = match i {
                0..=2 => local[i],
                3..=5 => other[i - 3],
                _ => local[(i - 6) / 3].cross(other[(i - 6) % 3]),
            };
            if axis.length_squared() < 1e-10 {
                return (Vec3::ZERO, f32::INFINITY);
            }
            let n = axis.normalize();
            (n, width(n))
        });
        let mut depth = 0.;
        let mut normal = Vec3::ZERO;
        let mut sum = DVec3::ZERO;
        let mut count = 0;
        for arm in points {
            let p = origin + relative * arm;
            if (p - self.center_local).length_squared()
                > (self.radius + edge.length() * 0.5).powi(2)
            {
                continue;
            }
            let low = ((p - bound) / own).ceil().as_ivec3();
            let high = ((p + bound) / own).floor().as_ivec3();
            for x in low.x..=high.x {
                for y in low.y..=high.y {
                    'cell: for z in low.z..=high.z {
                        let cell = Cell {
                            x: i64::from(x),
                            y: i64::from(y),
                            z: i64::from(z),
                        };
                        if self.local_material(cell).is_none() {
                            continue;
                        }
                        let center = IVec3::new(x, y, z).as_vec3() * own;
                        let delta = p - center;
                        let mut overlap = f32::INFINITY;
                        let mut axis = Vec3::ZERO;
                        for &(n, r) in &axes {
                            let gap = delta.dot(n);
                            let d = r - gap.abs();
                            if d <= 1e-6 {
                                continue 'cell;
                            }
                            if d < overlap {
                                overlap = d;
                                axis = n * gap.signum();
                            }
                        }
                        if overlap > depth + 1e-6 {
                            depth = overlap;
                            normal = axis;
                            count = 0;
                            sum = DVec3::ZERO;
                        }
                        if (depth - overlap).abs() <= 1e-6 && axis.dot(normal) > 0.9999 {
                            sum += ((center + p) * 0.5 - self.center_local).as_dvec3();
                            count += 1;
                        }
                    }
                }
            }
        }
        (count > 0).then(|| {
            (
                self.center + self.rotation.as_dquat() * (sum / f64::from(count)),
                (self.rotation * normal).as_dvec3(),
                depth,
            )
        })
    }
}

impl FallingBody {
    pub(crate) fn contact_grid(&self) -> (Vec3, IVec3, IVec3) {
        let [offset, half] = self.local_box;
        let c = self.center_local + offset;
        let e = voxel_size() as f32;
        (
            self.center_local,
            ((c - half) / e).floor().as_ivec3(),
            ((c + half) / e).ceil().as_ivec3(),
        )
    }
    pub(crate) fn rewind_contact(&mut self, initial: Pose, t: f64) -> Vec3 {
        let previous = self.angular;
        (self.rotation, self.angular) =
            self.contact_spin(initial.orientation, self.rotation, t as f32);
        self.center = initial.center.lerp(self.center, t);
        previous
    }
    pub(crate) fn restore_contact(&mut self, pose: Pose, spin: Vec3) {
        self.angular = spin;
        self.center = pose.center;
        self.rotation = pose.orientation;
    }
}
