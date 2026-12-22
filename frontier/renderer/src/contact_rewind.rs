//! Recover an admissible asymmetric rigid spin at a swept contact. A pose
//! interpolated for geometry need not lie on the constant-energy trajectory.
//! Holding body spin fixed at that pose rotates the world angular momentum.
use crate::physics::Rotation;
use glam::{DQuat, DVec3, Quat, Vec3};

/// Return orientation and world angular velocity at the contact fraction.
/// Use the terminal angular momentum after the step's external impulses.
/// A single midpoint drift has a Cayley turn of dt * omega_mid / 2.
/// Recover its duration from the two poses, since sweeps may be shortened
/// by a previous contact or span multiple substeps. For a forced path the
/// projection is approximate. The orientation correction keeps the drift's
/// body-frame momentum aligned with the original world momentum.
pub(crate) fn rewind(
    mass: Rotation,
    start: Quat,
    end: Quat,
    omega: Vec3,
    fraction: f32,
) -> (Quat, Vec3) {
    if fraction >= 1. || start == end {
        return (end, omega);
    }
    let geometric = start.slerp(end, fraction).normalize();
    if omega == Vec3::ZERO {
        return (geometric, omega);
    }
    let a = start.as_dquat().normalize();
    let b = end.as_dquat().normalize();
    let local = b.conjugate() * omega.as_dvec3();
    let angular = mass.tensor * local;
    let world = b * angular;
    let midpoint = mass.inverse * ((angular + a.conjugate() * world) * 0.5);
    let delta = a.conjugate() * b;
    let speed = local.length();
    let duration = if delta.w.abs() > 1e-6 && midpoint.length_squared() > 1e-24 {
        let cayley = DVec3::new(delta.x, delta.y, delta.z) * (2. / delta.w);
        cayley.dot(midpoint) / midpoint.length_squared()
    } else {
        0.
    };
    // Do not extrapolate an almost stationary or kinematic rotation into
    // many fictitious revolutions. Reverse velocity for a positive time so
    // the midpoint solver keeps its usual angular substep bound.
    let remaining = duration.clamp(0., std::f64::consts::PI / speed) * f64::from(1. - fraction);
    let mut spin = local;
    if remaining > 0. {
        let (q, reverse) = mass.free_step(end, -omega, remaining);
        let trial = q.as_dquat().normalize().conjugate() * -reverse.as_dvec3();
        let candidate = mass.tensor * trial;
        let energy = angular.dot(local);
        // Thin pieces can magnify f32 roundoff during the frame conversion.
        // Reject a bad reverse solve instead of accumulating numerical work.
        if (trial.dot(candidate) - energy).abs() <= 2e-6 * energy
            && (candidate.length() - angular.length()).abs() <= 2e-6 * angular.length()
        {
            spin = trial;
        }
    }
    let geometric = geometric.as_dquat().normalize();
    let from = (geometric * (mass.tensor * spin)).normalize_or_zero();
    let to = world.normalize_or_zero();
    let cross = from.cross(to);
    let arc = DQuat::from_xyzw(cross.x, cross.y, cross.z, 1. + from.dot(to));
    if arc.length_squared() < 1e-18 {
        return (end, omega);
    }
    let corrected = (arc.normalize() * geometric).as_quat().normalize();
    (
        corrected,
        (corrected.as_dquat().normalize() * spin).as_vec3(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use glam::DMat3;

    #[test]
    fn asymmetric_glancing_rewind_keeps_world_momentum_and_energy() {
        let frame = DMat3::from_quat(DQuat::from_rotation_x(0.51));
        let body = Rotation::new(
            frame * DMat3::from_diagonal(DVec3::new(0.18, 1.9, 2.03)) * frame.transpose(),
        );
        let q = Quat::from_rotation_y(-0.7);
        let w = Vec3::new(4., -8., 11.);
        let (end, rate) = body.free_step(q, w, 1. / 90.);
        let momentum = |q: Quat, w: Vec3| {
            let r = q.as_dquat().normalize();
            r * (body.tensor * (r.conjugate() * w.as_dvec3()))
        };
        let target = momentum(end, rate);
        let kinetic = target.dot(rate.as_dvec3());
        for t in [0., 0.1, 0.38, 0.8, 1.] {
            let (at, spin) = rewind(body, q, end, rate, t);
            let actual = momentum(at, spin);
            assert!((target - actual).length() < 3e-6 * target.length());
            assert!((actual.dot(spin.as_dvec3()) - kinetic).abs() < 3e-6 * kinetic);
            let expected = body.free_step(end, -rate, f64::from(1. - t) / 90.);
            // Contact orientation is the nearest admissible pose to the
            // geometric sweep. Compare the drift in body axes, where
            // the remaining twist about world momentum cancels.
            let residual = at.conjugate() * spin + expected.0.conjugate() * expected.1;
            assert!(residual.length() < 0.0001);
            assert!(at.dot(expected.0).abs() > 0.99999);
        }
    }
}
