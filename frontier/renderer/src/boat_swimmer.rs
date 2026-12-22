//! The walker's own sweep runs first. Sweep the following hull motion
//! against the final occupied cells so a stationary swimmer is hit too.
//! Stop at first contact, never project the player through nearby terrain.
use super::*;
use crate::{destruction::Pose, walking::WalkingCamera};

struct Hit {
    fraction: f64,
    normal: DVec3,
    point: DVec3,
}

fn pose(a: Pose, b: Pose, t: f64) -> Pose {
    Pose {
        center: a.center.lerp(b.center, t),
        orientation: a.orientation.slerp(b.orientation, t as f32).normalize(),
    }
}

impl Boat {
    fn sweep_player_cells(&self, start: Pose, lo: DVec3, hi: DVec3) -> Option<Hit> {
        let end = self.contact_pose();
        let center = (hi + lo) * 0.5;
        let half = (hi - lo) * 0.5;
        let radius = f64::from(self.shell.as_ref().map_or(2.1, |s| s.radius + E));
        let travel = end.center - start.center;
        let turn = f64::from(start.orientation.angle_between(end.orientation).abs());
        if (travel.length_squared() < 1e-18 && start.orientation == end.orientation)
            || (start.center - center).length() > radius + half.length() + travel.length()
        {
            return None;
        }
        // For translation, separating axis intervals are exact. Over
        // rotation, bound corner motion from the midpoint orientation
        // and the sagitta of each native cell centre's arc.
        let segments = (turn * (radius * 8. / f64::from(E)).sqrt())
            .ceil()
            .clamp(1., 128.) as usize;
        let angle = turn / segments as f64;
        let edge = f64::from(E);
        let pad = radius * angle * angle / 8. + 0.434 * edge * angle;
        let shift = self.hull.dry.center.as_vec3() - self.hull.com;
        for k in 0..segments {
            let at = |f: f64| pose(start, end, (k as f64 + f) / segments as f64);
            let (a, b) = (at(0.), at(1.));
            let rotation = at(0.5).orientation.as_dquat();
            let unit = [DVec3::X, DVec3::Y, DVec3::Z];
            let axes = unit.map(|v| rotation * v);
            let planes: [(DVec3, f64); 15] = std::array::from_fn(|i| {
                let n = match i {
                    0..=2 => unit[i],
                    3..=5 => axes[i - 3],
                    _ => unit[(i - 6) / 3]
                        .cross(axes[(i - 6) % 3])
                        .normalize_or_zero(),
                };
                let width = half.dot(n.abs())
                    + pad
                    + 0.5 * edge * axes.iter().map(|v| n.dot(*v).abs()).sum::<f64>();
                (n, width)
            });
            let mut best = 2.;
            let mut normal = DVec3::ZERO;
            let mut points = DVec3::ZERO;
            let mut count = 0;
            'cells: for sample in self.hull.samples.iter().filter(|s| s.solid) {
                let arm = sample.arm + shift;
                let p = a.center + (a.orientation * arm).as_dvec3();
                let q = b.center + (b.orientation * arm).as_dvec3();
                let mut enter = f64::NEG_INFINITY;
                let mut leave = 1.0f64;
                let mut direction = DVec3::ZERO;
                for &(n, width) in &planes {
                    if n == DVec3::ZERO {
                        continue;
                    }
                    let d = n.dot(p - center);
                    let speed = n.dot(q - p);
                    if speed.abs() < 1e-12 {
                        if d.abs() >= width {
                            continue 'cells;
                        }
                        continue;
                    }
                    let near = (-width - d) / speed;
                    let far = (width - d) / speed;
                    if near.min(far) > enter {
                        enter = near.min(far);
                        direction = -n * speed.signum();
                    }
                    leave = leave.min(near.max(far));
                    if enter > leave {
                        continue 'cells;
                    }
                }
                // Ignore already interpenetrating cells on a separating
                // path. A tiny overlap due to angular padding is allowed.
                if leave <= 0.
                    || enter > best + 1e-7
                    || enter < -1e-7 && (pad == 0. || -enter * direction.dot(p - q) > pad)
                {
                    continue;
                }
                let t = enter.max(0.);
                if t < best - 1e-7 {
                    best = t;
                    normal = direction;
                    points = DVec3::ZERO;
                    count = 0;
                }
                if normal.dot(direction) > 0.9999 {
                    points += p.lerp(q, t).clamp(lo, hi);
                    count += 1;
                }
            }
            if count > 0 {
                return Some(Hit {
                    fraction: (k as f64 + best) / segments as f64,
                    normal,
                    point: points / f64::from(count),
                });
            }
        }
        None
    }

    pub(crate) fn sweep_swimmer(&mut self, before: Pose, walker: &mut WalkingCamera) {
        if !physics::enabled() || self.aboard() {
            return;
        }
        let Some((lo, hi)) = walker.occupied_bounds() else {
            return;
        };
        let Some(hit) = self.sweep_player_cells(before, lo, hi) else {
            return;
        };
        let after = self.contact_pose();
        let spin = self.omega;
        self.rewind_pose(before, hit.fraction);
        let dv = self.exchange_swimmer(hit.point, hit.normal, DVec3::from_array(walker.velocity()));
        if dv.length_squared() > 1e-18 {
            walker.hull_reaction(dv);
        } else {
            self.center = after.center;
            self.rot = after.orientation;
            self.omega = spin;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn passive() -> (Boat, Vec<DetachedVoxelBody>) {
        let (mut b, pieces) = Boat::configured(false, true);
        b.initialized = true;
        b.rot = Quat::IDENTITY;
        b.disembark(b.exit_eye(1.)).unwrap();
        (b, pieces)
    }

    #[test]
    fn hull_cannot_cross_a_motionless_swimmer() {
        if !physics::enabled() {
            return;
        }
        for height in [0., 2.5] {
            let (mut b, _) = passive();
            let start = b.contact_pose();
            let mut w = WalkingCamera::default();
            let eye = b.center + DVec3::new(1.25, height, 0.3);
            w.leave_seat(eye.to_array(), [0.; 3]);
            b.vel = Vec3::X * 6.;
            b.center += DVec3::X * 2.5;
            let mass = f64::from(b.hull.mass);
            let initial = mass * 6.;
            b.sweep_swimmer(start, &mut w);
            assert_eq!(w.physical_eye(), Some(eye.to_array()));
            let velocity = DVec3::from_array(w.velocity());
            if height > 0. {
                assert_eq!(velocity, DVec3::ZERO);
                assert_eq!(b.vel.x, 6.);
                continue;
            }
            assert!(velocity.x > 0. && b.vel.x < 6. && b.center.x < eye.x);
            let momentum = b.vel.as_dvec3() * mass + velocity * passenger().kg;
            assert!((momentum - DVec3::X * initial).length() < 1e-4);
            let spin = b.omega.as_dvec3();
            let energy = mass * b.vel.as_dvec3().length_squared()
                + spin.dot(b.hull.rigid.tensor * spin)
                + passenger().kg * velocity.length_squared();
            assert!(energy < initial * 6.);
            w.advance_presented_sampled(eye.to_array(), [0.; 2], false, 1. / 120., false, |_| {
                Material::Air
            });
            assert!(w.physical_eye().unwrap()[0] > eye.x);
        }
    }

    #[test]
    fn moving_bench_carries_feet_only_under_load() {
        if !physics::enabled() {
            return;
        }
        for jump in [false, true] {
            let (mut b, pieces) = passive();
            let mut models = crate::mining::Mining::default();
            models.ingest_detached(pieces, Vec3::ZERO, 7);
            let (pivot, rotation) = b.poses()[0];
            let model = &mut models.detached[0];
            model.set_model_pose(pivot, rotation);
            let dx = frontier_world::voxel_size();
            let head = ((pivot.y + 5.5 * f64::from(E)) / dx).ceil() * dx;
            let eye = pivot.with_y(head + crate::walking::EYE_HEIGHT);
            let mut w = WalkingCamera::default();
            w.leave_seat(eye.to_array(), [0.; 3]);
            b.vel = Vec3::X;
            w.advance_with_hull(
                eye.to_array(),
                [0.; 2],
                jump,
                1. / 120.,
                false,
                Some((&mut b, model.model_collider())),
                |_| Material::Air,
            );
            let v = DVec3::from_array(w.velocity());
            if jump {
                assert_eq!(b.vel, Vec3::X);
                assert!(v.y > 0. && v.x == 0.);
            } else {
                assert!(b.vel.x < 1. && v.x > 0.);
                assert!(v.x <= 0.45 * crate::physics::CHARACTER_GRAVITY / 120.);
                let total =
                    f64::from(b.hull.mass) * (f64::from(b.vel.x) - 1.) + passenger().kg * v.x;
                assert!(total.abs() < 1e-4);
            }
        }
    }
}
