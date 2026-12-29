//! Five bilateral velocity constraints at a shared world-space anchor.
//! The caller integrates the remaining rotation around the common axis
//! and reconstructs the relative pose from the two local anchors.
use crate::contact::{EngineSolver, Site, Solver};
use glam::{DMat3, DVec3};

#[derive(Default, Clone, Copy, Debug)]
pub struct Motor {
    /// Desired relative angular speed along the hinge in rad/s.
    pub speed: f64,
    /// Maximum absolute motor torque times step duration, in N m s.
    pub impulse_limit: f64,
    /// Maximum positive work during this step, in joules.
    pub work_limit: f64,
}

#[derive(Clone, Copy, Debug)]
pub struct Reaction {
    /// Impulse applied to A at the anchor and negated on B.
    pub impulse: DVec3,
    /// Additional angular impulse on A, negated on B. Includes motor.
    pub couple: DVec3,
    pub motor_impulse: f64,
    /// Signed work. Negative work is braking, not available as motor input.
    pub motor_work: f64,
    pub passive_loss: f64,
    pub speed: f64,
}

fn matrix(apply: impl Fn(DVec3) -> DVec3) -> DMat3 {
    DMat3::from_cols(apply(DVec3::X), apply(DVec3::Y), apply(DVec3::Z))
}

/// Solve at coincident anchors with aligned axes. Pass world angular
/// velocity of A minus B. Return None for a degenerate or immovable pair.
/// Point velocities belong to the anchors, not the mass centres.
#[inline]
pub fn solve(
    a: Site,
    b: Site,
    relative_spin: DVec3,
    axis: DVec3,
    motor: Motor,
) -> Option<Reaction> {
    <EngineSolver as Solver>::hinge(a, b, relative_spin, axis, motor)
}

pub(crate) fn solve_pin(
    a: Site,
    b: Site,
    relative_spin: DVec3,
    axis: DVec3,
    motor: Motor,
) -> Option<Reaction> {
    let n = axis.try_normalize()?;
    if !motor.speed.is_finite()
        || !motor.impulse_limit.is_finite()
        || !motor.work_limit.is_finite()
        || motor.impulse_limit < 0.
        || motor.work_limit < 0.
    {
        return None;
    }
    let pin = matrix(|j| a.response(j) + b.response(j));
    if !(pin.determinant() > 0.) {
        return None;
    }
    let inv = pin.inverse();
    // Eliminate linear slip exactly. A pure couple also moves an offset
    // anchor, so every angular correction has a matching pin impulse.
    let cross =
        matrix(|k| (a.inverse_inertia * k).cross(a.arm) + (b.inverse_inertia * k).cross(b.arm));
    let mobility = a.inverse_inertia + b.inverse_inertia - cross.transpose() * inv * cross;
    let velocity = a.velocity - b.velocity;
    let pin_only = inv * -velocity;
    let spin = relative_spin + cross.transpose() * pin_only;
    let u = n.any_orthonormal_vector();
    let v = n.cross(u);
    let uu = u.dot(mobility * u);
    let vv = v.dot(mobility * v);
    let uv = u.dot(mobility * v);
    let det = uu * vv - uv * uv;
    if !(uu > 0. && det > 0.) {
        return None;
    }
    let lock = |w: DVec3| {
        let (x, y) = (w.dot(u), w.dot(v));
        (u * (uv * y - vv * x) + v * (uv * x - uu * y)) / det
    };
    let passive = lock(spin);
    let passive_pin = pin_only - inv * (cross * passive);
    let loss = -0.5 * (velocity.dot(passive_pin) + relative_spin.dot(passive));
    let before = n.dot(spin + mobility * passive);
    // Unit motor impulse with perpendicular reaction added to preserve
    // both angular locks. Only the axial component does actuator work.
    let drive = n + lock(mobility * n);
    let rate = n.dot(mobility * drive);
    if !(rate > 0.) {
        return None;
    }
    let mut j = ((motor.speed - before) / rate).clamp(-motor.impulse_limit, motor.impulse_limit);
    let work = |j: f64| j * (before + 0.5 * rate * j);
    if work(j) > motor.work_limit {
        // Positive root of work(sign*j) = budget. Rationalize for an
        // accelerating motor, avoiding cancellation at high angular speed.
        let along = before * j.signum();
        let root = (along * along + 2. * rate * motor.work_limit).sqrt();
        j = j.signum()
            * if along > 0. {
                2. * motor.work_limit / (root + along)
            } else {
                (root - along) / rate
            };
    }
    let couple = passive + drive * j;
    let out = Reaction {
        impulse: pin_only - inv * (cross * couple),
        couple,
        motor_impulse: j,
        motor_work: work(j),
        passive_loss: loss.max(0.),
        speed: before + rate * j,
    };
    (out.impulse.is_finite()
        && out.couple.is_finite()
        && out.speed.is_finite()
        && out.motor_work.is_finite()
        && loss.is_finite())
    .then_some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn delta(site: Site, j: DVec3, k: DVec3) -> (DVec3, DVec3) {
        let w = site.inverse_inertia * (site.arm.cross(j) + k);
        (site.inverse_mass * j + w.cross(site.arm), w)
    }

    #[test]
    fn off_center_pair_closes_pin_and_balances_work() {
        let a = Site {
            arm: DVec3::new(0.5, 0.3, -0.9),
            velocity: DVec3::new(-3., 1., 2.),
            inverse_mass: 0.2,
            inverse_inertia: DMat3::from_diagonal(DVec3::new(2., 4., 1.)),
        };
        let b = Site {
            arm: DVec3::new(-1., 0.5, 0.1),
            velocity: DVec3::new(4., 0.25, -1.),
            inverse_mass: 0.1,
            inverse_inertia: DMat3::from_diagonal(DVec3::new(1., 0.6, 3.)),
        };
        let spin = DVec3::new(1., -4., 0.5);
        let axis = DVec3::new(1., 3., -2.).normalize();
        for speed in [-30., 0., 30.] {
            for work_limit in [0., 0.05, 10.] {
                let r = solve(
                    a,
                    b,
                    spin,
                    axis,
                    Motor {
                        speed,
                        impulse_limit: 3.,
                        work_limit,
                    },
                )
                .unwrap();
                let j = r.impulse;
                let k = r.couple;
                let (dv, dw) = delta(a, j, k);
                let (du, ds) = delta(b, -j, -k);
                assert!((a.velocity + dv - b.velocity - du).length() < 1e-10);
                assert!((spin + dw - ds - axis * r.speed).length() < 1e-10);
                let energy = j.dot(a.velocity - b.velocity + 0.5 * (dv - du))
                    + k.dot(spin + 0.5 * (dw - ds));
                assert!((energy + r.passive_loss - r.motor_work).abs() < 1e-10);
                assert!(r.motor_work <= work_limit + 1e-10 && r.motor_impulse.abs() <= 3. + 1e-10);
                assert!((k.dot(axis) - r.motor_impulse).abs() < 1e-10);
            }
        }
    }

    #[test]
    fn anchored_door_free_axis_and_motor_limits() {
        let pin = Site {
            arm: DVec3::X,
            inverse_mass: 1.,
            inverse_inertia: DMat3::IDENTITY,
            ..Site::FIXED
        };
        let solve_pin =
            |w: f64, m: Motor| solve(pin, Site::FIXED, DVec3::Y * w, DVec3::Y, m).unwrap();
        let free = solve_pin(3., Motor::default());
        assert_eq!(free.speed, 3.);
        assert_eq!(free.impulse, DVec3::ZERO);
        let start = solve_pin(
            0.,
            Motor {
                speed: 8.,
                impulse_limit: 20.,
                work_limit: 1.,
            },
        );
        // I_pin = 2 kg m².
        assert!((start.speed - 1.).abs() < 1e-12);
        let brake = solve_pin(
            3.,
            Motor {
                speed: 0.,
                impulse_limit: 2.,
                work_limit: 0.,
            },
        );
        assert_eq!(brake.speed, 2.);
        assert_eq!(brake.motor_work, -5.);
        assert!(solve(
            Site::FIXED,
            Site::FIXED,
            DVec3::ZERO,
            DVec3::Z,
            Motor::default()
        )
        .is_none());
        assert!(solve(pin, Site::FIXED, DVec3::ZERO, DVec3::ZERO, Motor::default()).is_none());
    }
}
