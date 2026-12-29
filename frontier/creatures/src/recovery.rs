//! Contact-driven recovery for fallen legged rigs.
use super::*;

#[derive(Default)]
pub(super) struct Righting {
    // Zero means the animal is still tumbling too fast to plant its feet.
    axis: V,
    spread: V,
    turning: bool,
}
crate::checkpoint::fields!(Righting, axis, spread, turning);

// Two fixed-length segments intersect on a circle around the hip-ankle
// axis. Project the preferred bend pole onto the feasible arc above the
// local floor. This rotates the knee around that axis without lengthening
// either bone or changing the solved foot positions.
pub(super) fn clear_knee(hip: V, foot: V, knee: V, y: f64) -> V {
    if knee.y >= y {
        return knee;
    }
    let Some(axis) = (foot - hip).try_normalize() else {
        return knee;
    };
    let center = hip + axis * axis.dot(knee - hip);
    let radius = knee.distance(center);
    let Some(high) = V::Y.reject_from_normalized(axis).try_normalize() else {
        return knee;
    };
    if radius < 1e-8 {
        return knee;
    }
    let u = ((y - center.y) / (radius * high.y)).clamp(-1., 1.);
    let tangent = axis.cross(high);
    let v = (1. - u * u)
        .max(0.)
        .sqrt()
        .copysign(tangent.dot(knee - center));
    center + (high * u + tangent * v) * radius
}

impl Animal {
    /// Rotate the rest offsets about the given body origin. Initial speeds
    /// are zero. The articulated feet still orient their soles to gravity.
    pub fn with_pose(rig: Rig, pose: Pose) -> Result<Self, &'static str> {
        if !pose.orientation.is_normalized() || !pose.at.is_finite() {
            return Err("invalid pose");
        }
        let mut a = Self::new(rig, V::ZERO)?;
        a.body = pose;
        for f in &mut a.feet {
            f.at = pose.point(f.at);
        }
        for link in &mut a.links {
            link.pose.at = pose.point(link.pose.at);
            link.pose.orientation = pose.orientation;
        }
        Ok(a)
    }

    /// Spawn over a horizontal support plane. Fit the lowest rotated
    /// cell corner above that plane with a quarter cell of free fall.
    pub fn fallen(rig: Rig, ground: V, orientation: Q) -> Result<Self, &'static str> {
        if !ground.is_finite() {
            return Err("invalid support");
        }
        let mut a = Self::with_pose(
            rig,
            Pose {
                at: V::ZERO,
                orientation,
            },
        )?;
        let pitch = a.rig.pitch;
        let mut low = f64::INFINITY;
        for (part, pose) in a.rig.parts().zip(a.poses()) {
            let up = pose.orientation.inverse() * V::Y;
            let extent = up.abs().element_sum() * pitch * 0.5;
            for b in &part.cells {
                low = low.min(pose.point(b.center).y - extent);
            }
        }
        let delta = ground + V::Y * (0.25 * pitch - low);
        a.body.at = delta;
        for f in &mut a.feet {
            f.at += delta;
        }
        for link in &mut a.links {
            link.pose.at += delta;
        }
        Ok(a)
    }

    /// True from loss of balance until the rig can resume ordinary gait.
    pub fn recovering(&self) -> bool {
        self.righting.is_some() || self.settling
    }

    pub(super) fn recover(
        &mut self,
        terrain: &impl Terrain,
        drive: &mut Drive,
        inertia: Matrix,
    ) -> bool {
        let up = self.body.orientation * V::Y;
        if !drive.enabled || (self.righting.is_none() && up.y > 0.6) {
            if self.righting.is_some() {
                for f in &mut self.feet {
                    f.knee_floor = None;
                    f.replanting = false;
                }
            }
            self.righting = None;
            return false;
        }
        let state = self.righting.get_or_insert_with(Righting::default);
        let biped = self.feet.len() == 2;
        // Let contacts dissipate the impact first. Applying full leg thrust
        // as a tumbling body swings through vertical can launch it again.
        if state.axis == V::ZERO && self.spin.length() > if biped { 1.45 } else { 4.5 } {
            for f in &mut self.feet {
                f.swing = None;
                f.force = V::ZERO;
            }
            return true;
        }
        // A shove can leave the body facing backwards. First get support
        // beneath the hips, then walk the feet around to the desired yaw.
        let q = self.body.orientation;
        let twist = flat(q * V::X);
        let yaw = Q::from_rotation_y(drive.heading);
        let projected = (yaw.inverse() * twist).normalize_or_zero();
        let residual = projected.z.atan2(projected.x);
        if state.turning && up.y > 0.6 {
            if residual.abs() < 0.2 {
                self.righting = None;
            } else {
                drive.heading += residual.clamp(-0.18, 0.18) - residual;
                drive.velocity = V::ZERO;
            }
            return false;
        }
        state.turning = false;
        let yaw = if !biped && residual.abs() > 0.18 {
            yaw * Q::from_rotation_y(residual.clamp(-0.18, 0.18) - residual)
        } else {
            yaw
        };
        let right = (yaw * q.inverse()).to_scaled_axis();
        let axis = flat(right);
        if state.axis == V::ZERO {
            let axis = if axis.length() > 0.1 {
                axis.normalize()
            } else {
                yaw * V::X
            };
            let lateral = V::Y.cross(axis);
            *state = Righting {
                axis,
                spread: lateral * lateral.dot(yaw * V::Z).signum(),
                turning: false,
            };
        }
        // At 180 degrees either direction is valid. Keep the chosen side
        // until clear of the quaternion sign ambiguity.
        if (up.y > -0.90 || axis.dot(state.axis) > 0.) && axis.length() > 0.1 {
            state.axis = axis.normalize();
        }
        let r = self.rig.clearance;
        let half = 0.5 * self.rig.pitch;
        let blend = up.y.clamp(0., 1.);
        let error = (state.axis * up.y.clamp(-1., 1.).acos()).lerp(right, blend);

        let omega = if biped {
            (error * 4.2).clamp_length_max(2.65)
        } else {
            (error * 8.).clamp_length_max(4.5)
        };
        // Inverse Euler equation. This is a request to the bounded support
        // solver, never a direct change to orientation or angular velocity.
        let moment =
            (inertia * (omega - self.spin) * 24. + self.spin.cross(inertia * self.spin)) / r;
        let moment = if biped {
            moment.clamp_length_max(self.mass * G * 0.36)
        } else {
            moment
        };
        // Two contacts have a narrow support region. Spread them along
        // the required lever arm, leading the moving hip on touchdown.
        let shift = if biped {
            (V::Y.cross(state.axis) * (0.20 * r * (1. - blend)) + flat(self.velocity) * 0.26)
                .clamp_length_max(0.44 * r)
        } else {
            V::ZERO
        };
        let mut floor = 0.;
        let mut n = 0.;
        for (l, f) in self.rig.limbs.iter().zip(&mut self.feet) {
            f.swing = None;
            f.force = V::ZERO;
            f.replanting = false;
            let root = f.frame(self.body, &self.links).point(l.socket);
            let reach = l.max_length();
            let stance = l.rest.z.abs();
            let target = if biped {
                state.spread * stance.max(0.30 * reach).copysign(l.rest.z)
            } else {
                flat(yaw * l.rest)
            };
            let mut goal = flat(self.body.at) + target + shift;
            goal.y = root.y;
            let ground = terrain
                .floor(goal, half, reach + 2. * half)
                .unwrap_or(root.y - reach);
            goal.y = ground + half - 0.12 * half;
            let radius = (l.min_length().powi(2) - (goal.y - root.y).powi(2))
                .max(0.)
                .sqrt();
            let side = flat(goal - root);
            if biped && side.length() < radius {
                goal += side
                    .try_normalize()
                    .unwrap_or_else(|| target.normalize_or_zero())
                    * (radius - side.length());
            }
            goal = root + (goal - root).clamp_length_max(0.995 * reach);
            let offset = flat(f.at - goal).length();
            if f.grounded && offset < reach * if biped { 0.4 } else { 0.25 } {
                n += 1.;
                floor += f.at.y - half;
                continue;
            }
            if offset > reach * if biped { 0.22 } else { 0.18 } {
                goal.y += 0.21 * reach;
            }
            let speed = ((goal - f.at) * 20.).clamp_length_max(3.8);
            f.force =
                (((f.velocity - speed) * 88. - V::Y * G) * f.mass).clamp_length_max(l.force_limit);
            // A planted but misplaced foot is actively unloaded.
            f.replanting = true;
        }
        if n > 0. {
            let height = self.body.at.y - floor / n;
            if up.y > 0.96 && height > r * 0.81 && self.spin.length() < 2. {
                if !biped && residual.abs() > 0.18 {
                    state.turning = true;
                    drive.heading += residual.clamp(-0.18, 0.18) - residual;
                    drive.velocity = V::ZERO;
                } else {
                    self.righting = None;
                }
                self.double_support = 0.;
                for f in &mut self.feet {
                    f.replanting = false;
                    f.knee_floor = None;
                }
                return false;
            }
            let goal = r * (0.60 + 0.40 * blend);
            let dy = ((goal - height) * 6.).clamp(-1., 1.2);
            let lift = (G + (dy - self.velocity.y) * 20.).clamp(0., 1.7 * G);
            let force = (V::Y * lift - flat(self.velocity) * 8.) * self.mass;

            if biped {
                let mut demand = force;
                let mut torque = moment * r;
                for f in &self.feet {
                    demand -= f.force;
                    torque -= (f.at - self.body.at).cross(f.force);
                }
                self.balance_biped(terrain, demand, torque, height);
            } else {
                // Weight moment errors three times as strongly during
                // recovery. A single misplaced paw must not get the full
                // lift request if it would tip the trunk the wrong way.
                self.distribute(force, moment * 3., n, r / 3.);
            }
        }
        true
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use std::f64::consts::{FRAC_PI_2, PI};

    struct Floor {
        ledge: bool,
    }
    impl Terrain for Floor {
        fn grid(&self) -> VoxelGrid {
            VoxelGrid::DEFAULT
        }
        fn material(&self, c: Cell) -> Material {
            if c.y < 0 || self.ledge && c.y == 0 && c.x >= 0 {
                Material::Sand
            } else {
                Material::Air
            }
        }
    }

    #[derive(Clone, Copy, Debug, PartialEq)]
    enum Fall {
        Left,
        Right,
        Back,
        Shove,
        Ledge,
    }

    #[test]
    fn seeded_rigs_recover_from_both_sides_back_impacts_and_a_ledge() {
        let mut failed = vec![];
        for make in [meerkat::rig, fox, deer, spider, humanoid::rig] {
            for seed in [68, 0, 179, 1, 90, u32::MAX] {
                for fall in [
                    Fall::Left,
                    Fall::Right,
                    Fall::Back,
                    Fall::Shove,
                    Fall::Ledge,
                ] {
                    let rig = make(seed);
                    let floor = Floor {
                        ledge: fall == Fall::Ledge,
                    };
                    let ground = if floor.ledge {
                        V::Y * floor.grid().size_m()
                    } else {
                        V::ZERO
                    };
                    let clearance = rig.clearance;
                    let mut a = match fall {
                        Fall::Shove => Animal::new(rig, V::Y * clearance),
                        Fall::Left => Animal::fallen(rig, ground, Q::from_rotation_x(FRAC_PI_2)),
                        Fall::Right => Animal::fallen(rig, ground, Q::from_rotation_x(-FRAC_PI_2)),
                        Fall::Back if rig.limbs.len() == 2 => {
                            Animal::fallen(rig, ground, Q::from_rotation_z(FRAC_PI_2))
                        }
                        Fall::Back => Animal::fallen(rig, ground, Q::from_rotation_x(PI)),
                        Fall::Ledge => {
                            Animal::fallen(rig, ground, Q::from_rotation_x(91_f64.to_radians()))
                        }
                    }
                    .unwrap();
                    // On flat ground give the controller 2.67s after 0.5s
                    // passive. Allow more time for a tumbling shove or
                    // interrupted footing at the edge of a native cell.
                    let ticks = if matches!(fall, Fall::Shove | Fall::Ledge) {
                        1800
                    } else {
                        760
                    };
                    let mut tipped = false;
                    for i in 0..ticks {
                        if fall == Fall::Shove && i == 144 {
                            a.push(a.body.at + V::Y * clearance * 0.63, V::Z * a.mass() * 1.7);
                        }
                        let enabled = if fall == Fall::Shove {
                            !(144..344).contains(&i)
                        } else {
                            i >= 120
                        };
                        a.step(
                            &floor,
                            Drive {
                                enabled,
                                ..Drive::default()
                            },
                        );
                        tipped |= (a.body.orientation * V::Y).y < 0.6;
                        assert!(enabled || !a.recovering());
                    }
                    let up = (a.body.orientation * V::Y).y;
                    let h = a.body.at.y / clearance;
                    let speed = a.velocity.length();
                    let min_up = if floor.ledge { 0.92 } else { 0.98 };
                    if !(tipped
                        && up > min_up
                        && h > 0.88
                        && speed < 0.32
                        && !a.recovering()
                        && a.feet.iter().any(|f| f.grounded))
                    {
                        failed.push(format!(
                            "{} seed {seed} {fall:?} tipped={tipped} up={up:.3} \
                             height={h:.3} speed={speed:.3} recovering={}",
                            a.rig.trunk.name,
                            a.recovering()
                        ));
                    }
                }
            }
        }
        assert!(failed.is_empty(), "{}", failed.join("\n"));
    }

    #[test]
    fn a_held_walk_command_resumes_after_righting_at_an_oblique_heading() {
        let floor = Floor { ledge: false };
        let heading = 1.24;
        let yaw = Q::from_rotation_y(heading);
        let forward = yaw * V::X;
        let drive = Drive {
            velocity: forward * 0.30,
            heading,
            gaze: forward,
            enabled: true,
        };
        for make in [meerkat::rig, fox, deer, spider, humanoid::rig] {
            let mut a =
                Animal::fallen(make(68), V::ZERO, yaw * Q::from_rotation_x(FRAC_PI_2)).unwrap();
            for i in 0..760 {
                a.step(
                    &floor,
                    Drive {
                        enabled: i >= 120,
                        ..drive
                    },
                );
            }
            let start = a.body.at;
            for _ in 0..480 {
                a.step(&floor, drive);
            }
            assert!(
                !a.recovering()
                    && (a.body.orientation * V::Y).y > 0.95
                    && (a.body.at - start).dot(forward) > 0.25,
                "{} did not resume walking at {heading} radians",
                a.rig.trunk.name
            );
        }
    }

    #[test]
    fn righting_without_support_preserves_total_momentum_except_for_gravity() {
        for rig in [meerkat::rig(12), humanoid::rig(26)] {
            let mut a = Animal::fallen(rig, 10. * V::Y, Q::from_rotation_x(FRAC_PI_2)).unwrap();
            let floor = Floor { ledge: false };
            for i in 1..=120 {
                a.step(&floor, Drive::default());
                assert!(!a.feet.iter().any(|f| f.grounded));
                let p = a.velocity * a.mass + a.feet.iter().map(|f| f.velocity * f.mass).sum::<V>();
                let ballistic = -V::Y * (G * a.mass() * TICK * i as f64);
                assert!(p.distance(ballistic) < 1e-9, "{p} != {ballistic}");
            }
        }
    }

    #[test]
    fn passive_knee_clears_the_floor_during_a_knockdown() {
        let floor = Floor { ledge: false };
        let rig = spider(68);
        let h = rig.clearance;
        let mut a = Animal::new(rig, V::Y * h).unwrap();
        for _ in 0..144 {
            a.step(&floor, Drive::default());
        }
        a.push(a.body.at + V::Y * h * 0.63, V::Z * a.mass() * 1.7);
        let mut corrections = 0;
        for _ in 0..200 {
            a.step(
                &floor,
                Drive {
                    enabled: false,
                    ..Drive::default()
                },
            );
            let poses = a.poses();
            for (i, (leg, f)) in a.rig.limbs.iter().zip(&a.feet).enumerate() {
                let root = a.body.point(leg.socket);
                let knee = leg.knee(root, f.at, a.body.orientation);
                let solved = poses[2 + 3 * i].at;
                if knee.y < 0. {
                    corrections += 1;
                    assert!(solved.y >= -1e-7, "{knee} -> {solved}");
                    assert!((root.distance(solved) - root.distance(knee)).abs() < 1e-8);
                    assert!((f.at.distance(solved) - f.at.distance(knee)).abs() < 1e-8);
                }
            }
        }
        assert!(corrections > 0);
    }

    #[test]
    fn knee_correction_preserves_bone_lengths() {
        let hip = V::new(0., 0.08, 0.);
        let foot = V::new(0.2, 0.02, 0.);
        let knee = V::new(0.10, -0.1, 0.05);
        let corrected = clear_knee(hip, foot, knee, 0.02);
        assert!((corrected.y - 0.02).abs() < 1e-9);
        for joint in [hip, foot] {
            assert!((joint.distance(corrected) - joint.distance(knee)).abs() < 1e-9);
        }
    }
}
