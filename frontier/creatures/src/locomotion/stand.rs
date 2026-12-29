//! Carry solved positions, velocities and joint frames into the walking solver.
use super::*;
use crate::articulation::{Handle, Scene};

// Upper bound on the rate of recovery of the preferred pole and twist.
// This is independent of the angular speed induced by hip and foot motion.
const TURN: f64 = 12. * TICK;

pub(super) fn turn(from: Q, to: Q) -> Q {
    let angle = from.angle_between(to);
    if angle <= TURN {
        to
    } else {
        from.slerp(to, TURN / angle)
    }
}

impl Foot {
    pub(super) fn leg_poses(&self, leg: &Limb, body: Pose, yaw: Q) -> [Pose; 3] {
        let hip = body.point(leg.socket);
        let mut knee = leg.knee(hip, self.at, body.orientation);
        if let Some(y) = self.knee_floor {
            knee = recovery::clear_knee(hip, self.at, knee, y);
        }
        self.frames(body, hip, knee, yaw)
    }

    fn frames(&self, body: Pose, hip: V, knee: V, yaw: Q) -> [Pose; 3] {
        let bone = |a, b| {
            let d: V = body.orientation.inverse() * (b - a);
            Pose {
                at: a,
                orientation: body.orientation
                    * Q::from_rotation_arc(-V::Y, d.try_normalize().unwrap_or(-V::Y)),
            }
        };
        [
            bone(hip, knee),
            bone(knee, self.at),
            Pose {
                at: self.at,
                orientation: yaw,
            },
        ]
    }

    // The inverse kinematics solution is a circle. Rotate the carried
    // bend toward the preferred one on that circle, keeping both segment
    // lengths. Transport the twist on each bone to its new direction.
    pub(super) fn align_leg(&mut self, leg: &Limb, body: Pose, yaw: Q) {
        let old = **self.inherited.as_ref().unwrap();
        let desired = self.leg_poses(leg, body, yaw);
        let hip = desired[0].at;
        let axis = (self.at - hip).try_normalize().unwrap_or(-V::Y);
        let bend = desired[1].at - hip;
        let pole = bend.reject_from_normalized(axis);
        let last = (old[1].at - old[0].at).reject_from_normalized(axis);
        let angle = axis.dot(pole.cross(last)).atan2(pole.dot(last));
        let mut knee =
            hip + (bend - pole) + Q::from_axis_angle(axis, angle - angle.clamp(-TURN, TURN)) * pole;
        if let Some(y) = self.knee_floor {
            knee = recovery::clear_knee(hip, self.at, knee, y);
        }
        let mut next = self.frames(body, hip, knee, yaw);
        for i in 0..3 {
            let mut prior = old[i].orientation;
            if i < 2 {
                let axis = next[i].orientation * -V::Y;
                prior = (Q::from_rotation_arc(prior * -V::Y, axis) * prior).normalize();
            }
            next[i].orientation = turn(prior, next[i].orientation);
        }
        if next.iter().zip(desired).all(|(x, y)| {
            x.at.distance_squared(y.at) < 1e-14
                && x.orientation.dot(y.orientation).abs() > 1. - 1e-12
        }) {
            self.inherited = None;
        } else {
            **self.inherited.as_mut().unwrap() = next;
        }
    }
}

impl Animal {
    // After a deep crouch an upright walker can still be rising, with
    // both feet ahead of it. Let the gait controller replant under the
    // hips before acting on a held walk command. No timer or anchoring.
    pub(super) fn settle_stance(&mut self, drive: &mut Drive) {
        let r = self.rig.clearance;
        let center = (self.feet[0].at + self.feet[1].at) * 0.5;
        if self.feet.iter().all(|f| f.supporting() && f.load > 0.)
            && flat(center - self.body.at).length() < 0.10 * r
            && self.velocity.length_squared() < 0.005 * G * r
            && self.spin.length_squared() < 0.05 * G / r
        {
            self.settling = false;
        } else {
            drive.velocity = V::ZERO;
        }
    }

    pub(crate) fn inherit_fall(&mut self, scene: &Scene, h: Handle, budget: f64) {
        self.body = scene.pose(h.part(0));
        if self.rig.is_crawler() {
            self.velocity = scene.velocity(h.part(0));
            self.spin = scene.spin(h.part(0));
            for (k, link) in self.links.iter_mut().enumerate() {
                let i = h.part(k + 1);
                link.pose = scene.pose(i);
                link.velocity = scene.velocity(i);
            }
            return;
        }
        self.velocity = scene.point_velocity(h.part(0), self.body.at);
        self.spin = scene.spin(h.part(0));
        self.double_support = 0.;
        self.last_group = None;
        // Even a vertical torso can be folded into a deep crouch.
        self.righting = Some(recovery::Righting::default());
        self.settling = self.feet.len() == 2;
        let mut k = 1;
        for f in &mut self.feet {
            let limb = [k, k + 1, k + 2].map(|j| scene.pose(h.part(j)));
            let foot = h.part(k + 2);
            f.at = limb[2].at;
            f.inherited = Some(Box::new(limb));
            f.velocity = scene.point_velocity(foot, f.at);
            f.swing = None;
            f.replanting = false;
            f.ankle_moment = V::ZERO;
            f.force = V::ZERO;
            f.knee_floor = None;
            f.grip = 0.;
            f.load = scene.load(foot).y.max(0.);
            // Re-check occupancy and friction before requesting support.
            f.grounded = f.load > 0.;
            k += 3;
        }
        for link in &mut self.links {
            let i = h.part(k);
            link.pose = scene.pose(i);
            link.velocity = scene.point_velocity(i, link.pose.at);
            link.inherited = true;
            k += 1;
        }
        let (p, l) = scene.momentum(h, self.body.at);
        self.reconcile_fall(p, l, budget);
    }

    // The proximal inertia and foot masses differ from the freely moving
    // segments. Project the measured velocity field onto the reduced system
    // in its mass metric. Reserve translation first, then rigid spin, then
    // spend the remaining energy on relative motion. Energies are doubled.
    fn reconcile_fall(&mut self, p: V, l: V, budget: f64) {
        let mass = self.mass();
        let inertia = self.world_inertia();
        let mut linear = self.velocity * self.mass;
        let mut angular = inertia * self.spin;
        let mut center = V::ZERO;
        for f in &self.feet {
            let r = f.at - self.body.at;
            center += r * f.mass;
            let p = f.velocity * f.mass;
            linear += p;
            angular += r.cross(p);
        }
        center /= mass;
        let arm = |at: V| at - self.body.at - center;
        let mut total = inertia + parallel_axis(center) * self.mass;
        for f in &self.feet {
            total += parallel_axis(arm(f.at)) * f.mass;
        }
        let inverse = total.inverse();
        let prior_spin = inverse * (angular - center.cross(linear));
        let rigid = |at| linear / mass + prior_spin.cross(arm(at));
        self.velocity -= rigid(self.body.at);
        self.spin -= prior_spin;
        let mut relative =
            self.mass * self.velocity.length_squared() + self.spin.dot(inertia * self.spin);
        for f in &mut self.feet {
            f.velocity -= rigid(f.at);
            relative += f.mass * f.velocity.length_squared();
        }

        let mut spin = inverse * (l - center.cross(p));
        let cost = spin.dot(total * spin);
        if cost > budget {
            spin *= (budget / cost).sqrt();
        }
        let left = (budget - cost).max(0.);
        let scale = if relative > left {
            (left / relative).sqrt()
        } else {
            1.
        };
        let rigid = |at| p / mass + spin.cross(arm(at));
        self.velocity = rigid(self.body.at) + scale * self.velocity;
        self.spin = spin + scale * self.spin;
        for f in &mut self.feet {
            f.velocity = rigid(f.at) + scale * f.velocity;
        }
    }
}
