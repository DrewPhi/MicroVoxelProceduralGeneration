//! Bounded positive wrist work during the open part of a full native swing.

use super::*;
use std::sync::OnceLock;

const TORQUE_NM: f32 = 54.;
const POWER_W: f32 = 350.;
const MAX_SPIN: f32 = 36.;
const MIN_FORWARD_SPIN: f32 = 2.;
const END_ANGLE: f32 = 0.85;

pub(super) fn enabled() -> bool {
    static ACTIVE: OnceLock<bool> = OnceLock::new();
    crate::physics::enabled()
        && *ACTIVE.get_or_init(|| std::env::var_os("FRONTIER_PICK_DRIVE").is_some_and(|v| v == "1"))
}

pub(super) fn drive(spin: Vec3, axis: Vec3, inertia: Mat3, angle: f32, dt: f32) -> (Vec3, f32) {
    let speed = spin.dot(axis);
    if speed <= MIN_FORWARD_SPIN || angle >= END_ANGLE || dt <= 0. {
        return (spin, 0.);
    }
    let response = inertia.inverse() * axis;
    let mobility = response.dot(axis);
    if !(mobility.is_finite() && mobility > 0.) {
        return (spin, 0.);
    }
    // Work for angular impulse J is w*J + 0.5*mobility*J². Bound it by
    // both available power and actuator torque through the remaining arc.
    let arc = (END_ANGLE - angle).min(MAX_SPIN * dt);
    let allowance = (POWER_W * dt).min(TORQUE_NM * arc);
    let root = (speed * speed + 2. * mobility * allowance).sqrt();
    let impulse = (2. * allowance / (root + speed)).min(TORQUE_NM * dt);
    let next = spin + response * impulse;
    if !next.is_finite() || next.length_squared() > MAX_SPIN * MAX_SPIN {
        return (spin, 0.);
    }
    (next, impulse * (speed + 0.5 * mobility * impulse))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn follow_through_motor_preserves_stalls_and_caps_supplied_work() {
        let inertia = Mat3::from_diagonal(Vec3::new(0.7, 1.0, 1.6));
        let dt = 1. / 240.;
        for speed in [-2., 0., 1.] {
            let spin = Vec3::X * speed;
            assert_eq!(drive(spin, Vec3::X, inertia, 0.1, dt), (spin, 0.));
        }
        let spin = Vec3::X * 14. + Vec3::Y;
        let (next, work) = drive(spin, Vec3::X, inertia, 0.25, dt);
        let energy = |v: Vec3| 0.5 * v.dot(inertia * v);
        assert!(next.x > spin.x && work > 0. && work <= POWER_W * dt + 1e-5);
        assert!((energy(next) - energy(spin) - work).abs() < 2e-5);
        assert_eq!(drive(spin, Vec3::X, inertia, END_ANGLE, dt), (spin, 0.));
    }
}
