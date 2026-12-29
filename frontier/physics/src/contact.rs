//! Contact at one world-space point. Arm is measured from each mass centre.
//! Inverse inertia is in world axes, kg^-1 m^-2. A stationary boundary can
//! move at a prescribed velocity but contributes zero inverse mass.
#[path = "constraint_graph.rs"]
pub mod graph;

use crate::hinge::{self, Motor, Reaction};
use glam::{DMat3, DVec3};

#[derive(Clone, Copy, Debug)]
pub struct Site {
    pub arm: DVec3,
    pub velocity: DVec3,
    pub inverse_mass: f64,
    pub inverse_inertia: DMat3,
}

impl Site {
    pub const FIXED: Self = Self {
        arm: DVec3::ZERO,
        velocity: DVec3::ZERO,
        inverse_mass: 0.,
        inverse_inertia: DMat3::ZERO,
    };

    pub fn response(self, impulse: DVec3) -> DVec3 {
        impulse * self.inverse_mass
            + (self.inverse_inertia * self.arm.cross(impulse)).cross(self.arm)
    }
}

#[derive(Default, Clone, Copy, Debug)]
pub struct Exchange {
    /// Apply to A. Apply the opposite impulse to B.
    pub impulse: DVec3,
    /// Irreversible loss in joules. May be spent on fracture once.
    pub loss: f64,
    pub normal_loss: f64,
}

/// Compile-time selection for direct contacts, joints and constraint islands.
pub type EngineSolver = SequentialImpulse;

/// One projection at a shared world-space anchor. The graph owns the sweep
/// order, equal and opposite application, and cumulative motor budgets.
pub trait Solver {
    /// Return the impulse on A and irreversible loss. A closing pair has
    /// negative relative velocity along the normal. A separating or
    /// immovable pair must return zero.
    fn impact(a: Site, b: Site, normal: DVec3, restitution: f64, friction: f64) -> Exchange;

    /// Off-axis drag can close a previously stopped contact again. Remove
    /// that inward component once, increasing the normal impulse and keeping
    /// the tangential impulse inside its original friction bound.
    fn stop(a: Site, b: Site, normal: DVec3, friction: f64) -> Exchange {
        let mut hit = Self::impact(a, b, normal, 0., friction);
        if hit.impulse == DVec3::ZERO {
            return hit;
        }
        let n = normal.normalize_or_zero();
        let response = |j| a.response(j) + b.response(j);
        let inward = -n.dot(a.velocity - b.velocity + response(hit.impulse));
        if inward > 0. {
            let correction = inward / n.dot(response(n));
            hit.impulse += n * correction;
            let work = 0.5 * inward * correction;
            hit.normal_loss += work;
            hit.loss += work;
        }
        hit
    }

    /// Impulse on A along a joint axis, limited by the motor budget.
    fn axis(a: Site, b: Site, axis: DVec3, target: f64, budget: f64) -> DVec3 {
        let n = axis.normalize_or_zero();
        let k = n.dot(a.response(n) + b.response(n));
        if k <= 0. || budget <= 0. {
            return DVec3::ZERO;
        }
        n * ((target - n.dot(a.velocity - b.velocity)) / k).clamp(-budget, budget)
    }

    fn hinge(a: Site, b: Site, spin: DVec3, axis: DVec3, motor: Motor) -> Option<Reaction> {
        hinge::solve_pin(a, b, spin, axis, motor)
    }
}

pub struct SequentialImpulse;

impl Solver for SequentialImpulse {
    /// Sequential normal and tangential impulses. The tangential part is
    /// limited both by the Coulomb cone and by the speed at the contact
    /// after the normal impulse, so it cannot add kinetic energy.
    fn impact(a: Site, b: Site, normal: DVec3, restitution: f64, friction: f64) -> Exchange {
        let n = normal.normalize_or_zero();
        let relative = a.velocity - b.velocity;
        let closing = -n.dot(relative);
        if closing <= 0. {
            return Exchange::default();
        }
        let response = |j| a.response(j) + b.response(j);
        let k = n.dot(response(n));
        if k <= 0. {
            return Exchange::default();
        }
        let e = restitution.clamp(0., 1.);
        let j = closing * (1. + e) / k;
        let mut impulse = n * j;
        let normal_loss = 0.5 * closing * j * (1. - e);
        let after = relative + response(impulse);
        let t = (after - n * n.dot(after)).normalize_or_zero();
        let d = t.dot(response(t));
        let mut loss = normal_loss;
        if d > 0. && friction > 0. {
            let speed = after.dot(t).max(0.);
            let drag = (speed / d).min(j * friction);
            impulse -= drag * t;
            loss += drag * (speed - 0.5 * d * drag);
        }
        Exchange {
            impulse,
            loss,
            normal_loss,
        }
    }
}

impl Exchange {
    #[inline]
    pub fn stop(a: Site, b: Site, normal: DVec3, friction: f64) -> Self {
        <EngineSolver as Solver>::stop(a, b, normal, friction)
    }

    #[inline]
    pub fn solve(a: Site, b: Site, normal: DVec3, restitution: f64, friction: f64) -> Self {
        <EngineSolver as Solver>::impact(a, b, normal, restitution, friction)
    }
}

/// Constrain relative velocity along one axis of a joint at a shared
/// anchor. A motor can supply work up to its impulse budget. Setting zero
/// target speed makes the constraint passive. Return impulse on A.
#[inline]
pub fn constrain(a: Site, b: Site, axis: DVec3, target: f64, budget: f64) -> DVec3 {
    <EngineSolver as Solver>::axis(a, b, axis, target, budget)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn eccentric_collision_conserves_pair_momentum_and_accounts_for_loss() {
        let anchor = DVec3::new(-17., 0.4, 10.);
        for i in 1..=300 {
            let body = |k: f64| Site {
                arm: DVec3::new(k.cos(), k.sin(), k * 0.003),
                velocity: DVec3::new(k.sin(), k * 0.2, k.cos()),
                inverse_mass: 1. / (k.abs() + 0.5),
                inverse_inertia: DMat3::from_diagonal(DVec3::new(0.3, 1.1, 0.65)),
            };
            let a = body(-(i as f64));
            let b = body(i as f64);
            let hit = Exchange::solve(a, b, DVec3::Y, 0.4, 0.6);
            let j = hit.impulse;
            assert!(j.y > 0. && (j - DVec3::Y * j.y).length() <= 0.6 * j.y + 1e-10);
            let moment = |s: Site, j| (anchor - s.arm).cross(j) + s.arm.cross(j);
            assert!((moment(a, j) + moment(b, -j)).length() < 1e-9);
            let work = |s: Site, j: DVec3| j.dot(s.velocity + 0.5 * s.response(j));
            assert!((work(a, j) + work(b, -j) + hit.loss).abs() < 1e-8);
            assert!(hit.loss >= hit.normal_loss && hit.normal_loss >= 0.);
        }
    }

    #[test]
    fn separating_contacts_and_fixed_pairs_do_no_work() {
        let a = Site {
            velocity: DVec3::Y,
            inverse_mass: 1.,
            ..Site::FIXED
        };
        assert_eq!(
            Exchange::solve(a, Site::FIXED, DVec3::Y, 1., 1.).impulse,
            DVec3::ZERO
        );
        assert_eq!(
            Exchange::solve(Site::FIXED, Site::FIXED, DVec3::Y, 0., 0.).loss,
            0.
        );
        let b = Exchange::solve(a, Site::FIXED, -DVec3::Y, 1., 0.);
        assert_eq!(b.loss, 0.);
        assert_eq!(b.impulse, -2. * DVec3::Y);
    }

    #[test]
    fn anchored_door_leaves_rotation_about_pin_free() {
        let arm = DVec3::X;
        let spin = DVec3::Y;
        let v = -spin.cross(arm);
        let pin = Site {
            arm,
            velocity: v + spin.cross(arm),
            inverse_mass: 1.,
            inverse_inertia: DMat3::IDENTITY,
        };
        for axis in [DVec3::X, DVec3::Y, DVec3::Z] {
            assert_eq!(constrain(pin, Site::FIXED, axis, 0., 1.), DVec3::ZERO);
        }
        let slip = Site {
            velocity: DVec3::Z * 4.,
            ..pin
        };
        let j = constrain(slip, Site::FIXED, DVec3::Z, 0., 5.);
        assert_eq!(slip.velocity + slip.response(j), DVec3::ZERO);
        assert_eq!(constrain(slip, Site::FIXED, DVec3::Z, 0., 1.), -DVec3::Z);
    }
}
