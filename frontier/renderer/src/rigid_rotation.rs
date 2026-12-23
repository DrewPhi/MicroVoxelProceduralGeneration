//! Native mass properties and unconstrained rigid-body rotation. The tensors
//! are per unit mass in the body frame. World impulses use SI units.
use super::*;
use glam::{DMat3, DVec2};

#[path = "contact_rewind.rs"]
mod contact_rewind;
pub(crate) use contact_rewind::rewind;

#[derive(Clone, Copy)]
pub(super) struct Inertia {
    tensor: DMat3,
    inverse: DMat3,
}

use crate::physics::parallel_axis;

impl Inertia {
    /// Each disjoint uniform column is a cuboid. Accumulate its intrinsic
    /// tensor and parallel-axis shift once, even on a stepped fracture face.
    /// Stratify buoyancy samples in canonical span order on build and restore.
    pub(super) fn from_stone(
        spans: &[rock_runs::Span],
        center: Vec3,
        count: usize,
    ) -> (Self, Immersion) {
        let edge = voxel_size();
        let square = edge * edge;
        let mut tensor = DMat3::ZERO;
        let n = count.min(96);
        let mut samples = Vec::with_capacity(n);
        let mut start = 0;
        let mut mass = 0.;
        for &s in spans {
            let len = s.len();
            let height = len as f64;
            let xz = square * (1. + height * height) / 12.;
            let intrinsic = DMat3::from_diagonal(DVec3::new(xz, square / 6., xz));
            let bottom = DVec3::new(s.x as f64, s.low as f64, s.z as f64) * edge
                - center.as_dvec3();
            let arm = bottom + DVec3::Y * (0.5 * (height - 1.) * edge);
            // Ratios retain the legacy unit weight for all-stone checkpoints.
            // Buoyancy below stays stratified by volume, independent of mass.
            let weight = height * (density(s.material) / density(Material::Stone));
            tensor += (intrinsic + parallel_axis(arm)) * weight;
            mass += weight;
            while samples.len() < n {
                let index = (2 * samples.len() + 1) * count / (2 * n);
                if index >= start + len {
                    break;
                }
                samples.push((bottom + DVec3::Y * ((index - start) as f64 * edge)).as_vec3());
            }
            start += len;
        }
        debug_assert_eq!(start, count);
        tensor *= 1. / mass;
        (Self { tensor, inverse: tensor.inverse() }, Immersion {
            pockets: None,
            hydro: Default::default(),
            cache: vec![(Cell::default(), false); n],
            revision: None,
            samples,
            volume: (edge.powi(3) * count as f64) as f32,
        })
    }

    pub(super) fn from_grids(grids: &Grids, center_local: Vec3, count: usize) -> (Self, Immersion) {
        // Stratify by occupied volume, in checkpoint-stable grid order.
        // Every occupied voxel contributes for bodies up to 96 cells.
        let n = count.min(96);
        let mut samples = Vec::with_capacity(n);
        let mut occupied = 0usize;
        let mut tensor = DMat3::ZERO;
        let mut mass = 0.;
        let edge = voxel_size();
        let cube = DMat3::from_diagonal(DVec3::splat(edge * edge / 6.));
        // Check the immutable shared prefix once. Individual boundary
        // bricks may still contain holes and need their own exact test.
        let mut uniform_prefix = 0;
        for grid in &grids.grid {
            let (lo, [sx, sy, sz, offset]) = grid.block();
            // Sum an exactly uniform brick as a rectangular solid. Its
            // principal moments include each voxel's own cube inertia.
            // Immersion still uses the same native indices in the same order.
            let len = (sx * sy * sz) as usize;
            let words = &grids.cells[offset as usize..][..len];
            if len >= 64 && ((offset == 0 && len <= uniform_prefix)
                || words.iter().all(|&w| w == words[0]))
            {
                if offset == 0 {
                    uniform_prefix = uniform_prefix.max(len);
                }
                if words[0] == 0 {
                    continue;
                }
                let dims = DVec3::new(sx as f64, sy as f64, sz as f64);
                let center = (lo.as_dvec3() + (dims - 1.) * 0.5) * edge - center_local.as_dvec3();
                let intrinsic = DMat3::from_diagonal(crate::physics::cuboid(dims * edge));
                let weight = density(Material::ALL[(words[0] >> 24) as usize]) * len as f64;
                tensor += (intrinsic + parallel_axis(center)) * weight;
                mass += weight;
                while samples.len() < n {
                    let i = (2 * samples.len() + 1) * count / (2 * n);
                    if i >= occupied + len {
                        break;
                    }
                    let p = (i - occupied) as u32;
                    let c = lo
                        + IVec3::new(
                            (p % sx) as i32,
                            ((p / sx) % sy) as i32,
                            (p / (sx * sy)) as i32,
                        );
                    samples.push((c.as_dvec3() * edge - center_local.as_dvec3()).as_vec3());
                }
                occupied += len;
                continue;
            }
            for z in 0..sz {
                for y in 0..sy {
                    for x in 0..sx {
                        let word = grids.cells[(offset + x + sx * (y + sy * z)) as usize];
                        if word == 0 {
                            continue;
                        }
                        let weight = density(Material::ALL[(word >> 24) as usize]);
                        let p = (lo + IVec3::new(x as i32, y as i32, z as i32)).as_dvec3() * edge
                            - center_local.as_dvec3();
                        if samples.len() < n
                            && occupied == (2 * samples.len() + 1) * count / (2 * n)
                        {
                            samples.push(p.as_vec3());
                        }
                        occupied += 1;
                        tensor += (cube + parallel_axis(p)) * weight;
                        mass += weight;
                    }
                }
            }
        }
        tensor *= mass.recip();
        debug_assert_eq!(occupied, count);
        (
            Self {
                inverse: tensor.inverse(),
                tensor,
            },
            Immersion {
                pockets: None,
                hydro: Default::default(),
                cache: vec![(Cell { x: 0, y: 0, z: 0 }, false); samples.len()],
                revision: None,
                samples,
                volume: (edge.powi(3) * occupied as f64) as f32,
            },
        )
    }
    pub(super) fn world(self, rotation: Quat) -> DMat3 {
        let r = DMat3::from_quat(rotation.as_dquat());
        r * self.tensor * r.transpose()
    }
    pub(super) fn world_inverse(self, rotation: Quat) -> DMat3 {
        let r = DMat3::from_quat(rotation.as_dquat().normalize());
        r * self.inverse * r.transpose()
    }
    pub(super) fn inverse_world(self, rotation: Quat, value: Vec3) -> Vec3 {
        let q = rotation.as_dquat();
        (q * (self.inverse * (q.conjugate() * value.as_dvec3()))).as_vec3()
    }
    fn free_step(self, rotation: Quat, angular: Vec3, dt: f64) -> (Quat, Vec3) {
        crate::physics::Rotation { tensor: self.tensor, inverse: self.inverse }
            .free_step(rotation, angular, dt)
    }
}

fn pinned_spin(tensor: DMat3, momentum: DVec3, anchors: &[Support]) -> DVec3 {
    if anchors.len() >= 2 {
        let axis = (anchors[1].world - anchors[0].world).normalize_or_zero();
        if axis != DVec3::ZERO {
            return axis * (momentum.dot(axis) / axis.dot(tensor * axis));
        }
    }
    tensor.inverse() * momentum
}

impl FallingBody {
    pub(super) fn contact_spin(&self, start: Quat, end: Quat, fraction: f32) -> (Quat, Vec3) {
        let rotation = crate::physics::Rotation {
            tensor: self.inertia.tensor,
            inverse: self.inertia.inverse,
        };
        rewind(rotation, start, end, self.angular, fraction)
    }

    // A swept impact rewinds the predicted pose. Keeping world-space omega
    // unchanged across this rewind can turn cheap axial spin into end-over-end
    // rotation of a long splinter, multiplying its energy at every contact.
    // Transport the spin in body coordinates to the actual impact pose.
    pub(super) fn spin_at(&self, predicted: Quat, at: Quat) -> Vec3 {
        if predicted == at || self.angular == Vec3::ZERO {
            return self.angular;
        }
        let local = predicted.as_dquat().normalize().conjugate() * self.angular.as_dvec3();
        (at.as_dquat().normalize() * local).as_vec3()
    }

    // Semi-implicit gravity predicts dy = v_end * dt. If a sweep rewinds
    // part of that drop, the discarded time cannot keep accelerating the
    // body. This matters when many splinters repeatedly shorten a trunk's
    // path to almost zero. Retain the static gravity load at resting speed.
    pub(super) fn velocity_at_drop(&self, rewound_height: f64, dt: f32) -> Vec3 {
        let mut v = self.velocity;
        let fall_speed = -v.y;
        if rewound_height > 0. && fall_speed > destruction::GRAVITY * dt && self.anchors.is_empty() {
            let lost = (rewound_height / f64::from(fall_speed)).min(f64::from(dt));
            v.y += destruction::GRAVITY * lost as f32;
        }
        v
    }

    // Project angular momentum in the inertia metric. A Euclidean projection
    // of angular velocity onto an oblique contact normal can add energy.
    pub(super) fn supported_twist(&self, normal: Vec3) -> f32 {
        let n = normal.as_dvec3();
        let axis = self.inertia.world(self.rotation) * n;
        (axis.dot(self.angular.as_dvec3()) / axis.dot(n)) as f32
    }

    #[cfg(test)]
    pub(super) fn predicted_motion(&mut self) -> (Quat, DVec3) {
        self.predict_for(STEP)
    }

    pub(super) fn predict_for(&mut self, step: f32) -> (Quat, DVec3) {
        let gravity = -DVec3::Y * f64::from(destruction::GRAVITY);
        let dt = f64::from(step);
        if self.anchors.is_empty() && self.angular == Vec3::ZERO {
            self.velocity += gravity.as_vec3() * step;
            return (
                self.rotation,
                self.center + (self.velocity * step).as_dvec3(),
            );
        }
        if let Some(pivot) = self.anchors.first() {
            let inertia = self.inertia.world(self.rotation);
            let omega = self.angular.as_dvec3();
            let arm = self.center - pivot.world;
            let pinned = inertia + parallel_axis(arm);
            let gravity_impulse = arm.cross(gravity) * dt;
            let mut momentum = pinned * omega + gravity_impulse;
            if self.anchors.len() == 2 && crate::physics::enabled() {
                let edge = self.anchors[1].world - pivot.world;
                let axis = edge.normalize_or_zero();
                let radial = arm - axis * axis.dot(arm);
                // A body suspended across two contacts rocks in a potential
                // well. Leave unstable toppling edges and free flight alone.
                if radial.y < 0. && axis != DVec3::ZERO {
                    // Model the finite contact patch as a rolling resistance
                    // moment. Weight acts through at most a quarter cell of
                    // offset. Momentum here is per unit mass. Bound the
                    // impulse so friction can stop spin but never reverse it.
                    let limit = 0.25 * voxel_size() * -gravity.y * dt;
                    let axial = momentum.dot(axis);
                    if axial.abs() <= limit {
                        // A turning point alone is insufficient. The static
                        // moment must hold gravity on the following step and
                        // both contacts must be in compression.
                        let share = planar(arm).dot(planar(edge));
                        let span = planar(edge).length_squared();
                        if gravity_impulse.dot(axis).abs() <= limit {
                            // A swing about a sloping edge can move the load
                            // past an endpoint. Stopping the spin here with
                            // both feet pinned would require one to pull.
                            // Restart at the loaded foot before applying this
                            // step's gravity, just as for lift-off below.
                            if share <= 0. || share >= span {
                                let unloaded = if share <= 0. { 1 } else { 0 };
                                self.anchors.remove(unloaded);
                                self.pin();
                                return self.predict_for(step);
                            }
                            if self.velocity.y <= destruction::GRAVITY * step {
                                self.settle_on_supports();
                                return (self.rotation, self.center);
                            }
                        }
                        momentum = DVec3::ZERO;
                    } else {
                        momentum -= axis * limit.copysign(axial);
                    }
                }
            }
            let spin = pinned_spin(pinned, momentum, &self.anchors);
            let rotation =
                (Quat::from_scaled_axis(spin.as_vec3() * step) * self.rotation).normalize();
            let arm = -(rotation * pivot.local).as_dvec3();
            let next_angular = pinned_spin(
                self.inertia.world(rotation) + parallel_axis(arm),
                momentum,
                &self.anchors,
            )
            .as_vec3();
            let next_velocity = next_angular.cross(arm.as_vec3());
            // A landing is unilateral. If staying on the rotating arc
            // requires a downward reaction, the foot has lifted away.
            // Restart from the initial velocity so gravity acts just once.
            let free_y = self.velocity.y - destruction::GRAVITY * step;
            if crate::physics::enabled() && next_velocity.y < free_y - 1e-5 {
                self.anchors.clear();
                return self.predict_for(step);
            }
            self.angular = next_angular;
            self.velocity = next_velocity;
            (rotation, pivot.world + arm)
        } else {
            self.velocity += gravity.as_vec3() * step;
            let (rotation, angular) = self.inertia.free_step(self.rotation, self.angular, dt);
            self.angular = angular;
            (rotation, self.center + (self.velocity * step).as_dvec3())
        }
    }

    pub(super) fn pin(&mut self) {
        let arm = self.center - self.anchors[0].world;
        let tensor = self.inertia.world(self.rotation);
        let momentum = tensor * self.angular.as_dvec3() + arm.cross(self.velocity.as_dvec3());
        self.angular = pinned_spin(tensor + parallel_axis(arm), momentum, &self.anchors).as_vec3();
        self.velocity = self.angular.cross(arm.as_vec3());
    }
}

// A straight sweep suffices until its chord deviates from an occupied
// corner's arc by 1/16 of a native cell.
pub(crate) fn arc_segments(from: Quat, to: Quat, radius: f32) -> usize {
    let cosine = from.dot(to).abs().min(1.);
    let tolerance = voxel_size() as f32 / 16.;
    if (1. - cosine) * radius <= tolerance {
        return 1;
    }
    let max_half = (1. - tolerance / radius).clamp(-1., 1.).acos();
    (cosine.acos() / max_half).ceil().max(1.) as usize
}

pub(super) fn interpolate(before: Pose, after: Pose, fraction: f32) -> Pose {
    if fraction == 0. {
        return before;
    }
    if fraction == 1. {
        return after;
    }
    Pose {
        center: before.center.lerp(after.center, f64::from(fraction)),
        orientation: before.orientation.slerp(after.orientation, fraction),
    }
}

pub(crate) fn sweep_arc(
    before: Pose,
    after: Pose,
    segments: usize,
    probes: impl Iterator<Item = (usize, Vec3)> + Clone,
    mut sample: impl FnMut(Cell) -> Option<Material>,
) -> Option<destruction::Contact> {
    if segments == 1 {
        return destruction::sweep_sampled(before, after, probes, sample);
    }
    let mut previous = before;
    for i in 0..segments {
        let next = interpolate(before, after, (i + 1) as f32 / segments as f32);
        if let Some(mut hit) =
            destruction::sweep_sampled(previous, next, probes.clone(), &mut sample)
        {
            hit.fraction = (i as f64 + hit.fraction) / segments as f64;
            return Some(hit);
        }
        previous = next;
    }
    None
}

fn planar(c: DVec3) -> DVec2 {
    DVec2::new(c.x, c.z)
}

// Choose a real contact triangle carrying the mass center, or the nearest
// exposed edge or vertex about which gravity can tip the body.
pub(super) fn support_manifold(points: &mut Vec<Support>, center: DVec3) -> (Vec<Support>, bool) {
    points.sort_unstable_by(|a, b| {
        a.world
            .x
            .total_cmp(&b.world.x)
            .then(a.world.z.total_cmp(&b.world.z))
    });
    points.dedup_by(|a, b| (planar(a.world - b.world)).length_squared() < 1e-12);
    if points.len() == 1 {
        return (vec![points[0]], false);
    }
    let mut hull: Vec<Support> = Vec::new();
    for direction in 0..2 {
        let start = hull.len();
        for i in 0..points.len() {
            let p = points[if direction == 0 {
                i
            } else {
                points.len() - 1 - i
            }];
            while hull.len() >= start + 2 {
                let a = hull[hull.len() - 2].world;
                let b = hull[hull.len() - 1].world;
                if planar(b - a).perp_dot(planar(p.world - b)) > 1e-12 {
                    break;
                }
                hull.pop();
            }
            hull.push(p);
        }
        hull.pop();
    }
    let threshold = 0.0005;
    let mut nearest = (f64::INFINITY, 0, 0.);
    for i in 0..hull.len() {
        let a = hull[i].world;
        let b = hull[(i + 1) % hull.len()].world;
        let edge = planar(b - a);
        let offset = planar(center - a);
        let t = (offset.dot(edge) / edge.length_squared().max(1e-18)).clamp(0., 1.);
        let dist = (offset - edge * t).length_squared();
        if dist < nearest.0 {
            nearest = (dist, i, t)
        }
    }
    if hull.len() >= 3 {
        for i in 1..hull.len() - 1 {
            let triangle = [hull[0], hull[i], hull[i + 1]];
            if (0..3).all(|j| {
                let a = triangle[j].world;
                let b = triangle[(j + 1) % 3].world;
                let edge = planar(b - a);
                edge.perp_dot(planar(center - a)) >= -threshold * edge.length()
            }) {
                return (triangle.to_vec(), true);
            }
        }
    }
    let (distance, i, t) = nearest;
    let a = hull[i];
    let b = hull[(i + 1) % hull.len()];
    if t < 0.0001 {
        return (vec![a], false);
    }
    if t > 0.9999 {
        return (vec![b], false);
    }
    (vec![a, b], distance <= threshold * threshold)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mixed_rod() -> FallingBody {
        let pivot = Cell {
            x: 0,
            y: 1500,
            z: 0,
        };
        FallingBody::new(
            DetachedVoxelBody {
                pivot,
                module: None,
                voxels: (-16..=16)
                    .flat_map(|x| (0..2).map(move |y| (x, y, if x > 6 { 1 } else { 0 })))
                    .map(|(x, y, z)| {
                        let material = if x > 6 {
                            Material::Stone
                        } else {
                            Material::Wood
                        };
                        PlantVoxel {
                            cell: Cell {
                                x,
                                y: pivot.y + y,
                                z,
                            },
                            material,
                            color: material.color(),
                        }
                    })
                    .collect(),
            },
            Vec3::ZERO,
            7,
        )
    }

    #[test]
    fn suspended_edge_dissipates_rocking_without_sleeping_at_the_turn() {
        if !crate::physics::enabled() {
            return;
        }
        let mut b = mixed_rod();
        b.velocity = Vec3::ZERO;
        b.angular = Vec3::ZERO;
        b.rotation = Quat::IDENTITY;
        let initial = b.center;
        for x in [-0.5, 0.5] {
            let local = Vec3::new(x, 1., 0.10);
            b.anchors.push(Support {
                world: b.center + local.as_dvec3(),
                local,
                cell: Cell { x: 0, y: 0, z: 0 },
            });
        }
        let mut crossed = false;
        for i in 0..(20. / STEP) as usize {
            let energy = b.kinetic_energy();
            let height = b.center.y;
            let (q, c) = b.predicted_motion();
            b.rotation = q;
            b.center = c;
            b.limit_pivot_work(energy, height);
            if i == 0 {
                assert!(!b.resting && b.angular.x.abs() > 0.);
            }
            crossed |= c.z > initial.z + 0.10;
            if b.resting {
                break;
            }
        }
        assert!(crossed && b.resting);
        assert_eq!(b.kinetic_energy(), 0.);
        assert!(b.center.y < initial.y);
        assert!((b.center.z - b.anchors[0].world.z).abs() <= voxel_size() * 0.25);
    }

    #[test]
    fn sloping_edge_releases_tensile_foot_at_rest() {
        if !crate::physics::enabled() {
            return;
        }
        // Projected load lies 25 cm beyond the high support. The axial
        // gravity torque vanishes, but the other endpoint cannot pull down.
        for reverse in [false, true] {
            let mut b = mixed_rod();
            b.velocity = Vec3::ZERO;
            b.angular = Vec3::ZERO;
            b.rotation = Quat::IDENTITY;
            let lower = Vec3::new(-1.25, 0.25, 0.);
            let upper = Vec3::new(-0.25, 1.25, 0.);
            for local in [lower, upper] {
                let world = b.center + local.as_dvec3();
                b.anchors.push(Support {
                    world,
                    local,
                    cell: Cell::from_meters(world.to_array()),
                });
            }
            if reverse {
                b.anchors.reverse();
            }
            let (_, next) = b.predicted_motion();
            assert!(!b.resting);
            assert_eq!(b.anchors.len(), 1);
            assert_eq!(b.anchors[0].local, upper);
            assert!(next.y < b.center.y && b.angular.z < 0.);
        }
    }

    #[test]
    fn ground_cannot_pull_a_fast_rotating_foot_down() {
        if !crate::physics::enabled() {
            return;
        }
        let mut b = mixed_rod();
        b.anchors.push(Support {
            world: b.center - DVec3::Y,
            local: -Vec3::Y,
            cell: Cell { x: 0, y: 0, z: 0 },
        });
        b.angular = Vec3::Z * 6.;
        b.velocity = b.angular.cross(Vec3::Y);
        let start = b.center;
        let (_, end) = b.predicted_motion();
        assert!(b.anchors.is_empty());
        assert_eq!(b.velocity.y, -destruction::GRAVITY * STEP);
        assert_eq!(end, start + (b.velocity * STEP).as_dvec3());
    }

    #[test]
    fn blocked_pivot_cannot_bank_gravity_from_the_discarded_arc() {
        let mut b = mixed_rod();
        let local = Vec3::X;
        b.anchors.push(Support {
            world: b.center + local.as_dvec3(),
            local,
            cell: Cell { x: 0, y: 0, z: 0 },
        });
        b.velocity = Vec3::ZERO;
        b.angular = Vec3::ZERO;
        let height = b.center.y;
        let initial = b.kinetic_energy();
        let (_, predicted) = b.predicted_motion();
        assert!(predicted.y < height && b.kinetic_energy() > initial);
        // Another surface blocks the rotation at the very start of the sweep.
        b.limit_pivot_work(initial, height);
        assert_eq!(b.kinetic_energy(), initial);
    }

    #[test]
    fn rewinding_a_spinning_splinter_and_projecting_onto_a_support_never_adds_energy() {
        let mut b = mixed_rod();
        b.angular = Vec3::X * 70.;
        let initial = b.kinetic_energy();
        let q = Quat::from_rotation_z(0.72);
        b.angular = b.spin_at(b.rotation, q);
        b.rotation = q;
        assert!((b.kinetic_energy() / initial - 1.).abs() < 1e-5);
        let axis = Vec3::Y;
        let before = b.inertia.world(q) * b.angular.as_dvec3();
        b.angular = axis * b.supported_twist(axis);
        let after = b.inertia.world(q) * b.angular.as_dvec3();
        assert!((before.y - after.y).abs() < 1e-5);
        assert!(b.kinetic_energy() <= initial);
    }

    #[test]
    fn swept_spin_reaches_a_voxel_outside_the_chord_of_the_arc() {
        let center = DVec3::splat(voxel_size() / 2.);
        let pose = |r| Pose {
            center,
            orientation: Quat::from_rotation_y(r),
        };
        let (a, b) = (pose(-0.8), pose(0.8));
        let obstacle = Cell::from_meters((center + DVec3::X).to_array());
        let sample = |p| (p == obstacle).then_some(Material::Stone);
        let corners = [(0, Vec3::X)];
        assert!(destruction::sweep_sampled(a, b, corners, sample).is_none());
        let parts = arc_segments(a.orientation, b.orientation, 1.);
        let hit = sweep_arc(a, b, parts, corners.into_iter(), sample).unwrap();
        assert_eq!(hit.hit.cell, obstacle);
        assert!(hit.fraction > 0.46 && hit.fraction < 0.5);
    }

    #[test]
    fn free_mixed_solid_preserves_three_dimensional_angular_momentum() {
        let mut b = mixed_rod();
        b.rotation = Quat::from_euler(glam::EulerRot::YXZ, 0.5, -0.4, 0.31);
        b.angular = b.rotation * Vec3::new(1.8, -0.7, 1.2);
        let momentum = b.inertia.world(b.rotation) * b.angular.as_dvec3();
        let energy = b.angular.as_dvec3().dot(momentum);
        let mut max_energy_error = 0f64;
        for _ in 0..600 {
            let (q, c) = b.predicted_motion();
            b.rotation = q;
            b.center = c;
            let l = b.inertia.world(q) * b.angular.as_dvec3();
            let e = b.angular.as_dvec3().dot(l);
            assert!(
                (l - momentum).length() < 2e-4 * momentum.length(),
                "rotation drift {l:?} {momentum:?}"
            );
            max_energy_error = max_energy_error.max((e / energy - 1.).abs());
        }
        assert!(
            max_energy_error < 0.015,
            "free rotational energy drift {max_energy_error}"
        );
        assert!((b.angular - b.rotation * Vec3::new(1.8, -0.7, 1.2)).length() > 0.1);
    }

    #[test]
    fn rapid_nonprincipal_spin_stays_finite() {
        let g = Cell { x: 0, y: 600, z: 0 };
        for length in [24, 100, 360] {
            let mut b = FallingBody::new(
                DetachedVoxelBody {
                    pivot: g,
                    module: None,
                    voxels: (0..length)
                        .map(|x| PlantVoxel {
                            cell: Cell { x, ..g },
                            material: Material::Stone,
                            color: Material::Stone.color(),
                        })
                        .collect(),
                },
                Vec3::ZERO,
                7,
            );
            b.angular = Vec3::new(11., 6., 3.4);
            let energy = |b: &FallingBody| {
                let w = b.angular.as_dvec3();
                w.dot(b.inertia.world(b.rotation) * w)
            };
            let before = energy(&b);
            let mut error = 0f64;
            for _ in 0..900 {
                let (q, c) = b.predicted_motion();
                b.rotation = q;
                b.center = c;
                assert!(
                    b.angular.is_finite() && b.rotation.is_normalized(),
                    "rod length {length} nonfinite"
                );
                error = error.max((energy(&b) / before - 1.).abs());
            }
            eprintln!("rotating needle {length} cells energy fractional drift {error:.5}");
            assert!(
                error < 0.015,
                "rapid {length}-cell rod energy drift {error}"
            );
        }
    }
    #[test]
    fn only_contacts_carrying_the_mass_center_can_put_a_body_to_sleep() {
        let p = |x, z| Support {
            world: DVec3::new(x, 0., z),
            local: Vec3::new(x as f32, 0., z as f32),
            cell: Cell { x: 0, y: 0, z: 0 },
        };
        let triangle = vec![p(-0.8, -0.3), p(0.8, -0.3), p(-0.9, -1.)];
        let (edge, stable) = support_manifold(&mut triangle.clone(), DVec3::new(0., 1., 0.));
        assert!(!stable);
        assert_eq!(edge.len(), 2);
        let mut body = mixed_rod();
        let axis = (edge[1].world - edge[0].world).normalize();
        body.center = DVec3::new(0., 1., 0.);
        body.anchors = edge
            .into_iter()
            .map(|p| Support {
                local: (p.world - body.center).as_vec3(),
                ..p
            })
            .collect();
        let _ = body.predicted_motion();
        assert!(body.angular.as_dvec3().dot(axis).abs() > 0.01);
        assert!(body.angular.as_dvec3().cross(axis).length() < 1e-5);
        let mut flat = triangle;
        flat.push(p(0.6, 0.8));
        let (support, stable) = support_manifold(&mut flat, DVec3::new(0., 1., 0.));
        assert!(stable);
        assert_eq!(support.len(), 3);
    }
}
