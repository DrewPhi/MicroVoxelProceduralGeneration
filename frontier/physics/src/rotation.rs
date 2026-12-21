//! Body-frame inertia in kg m² or per unit mass, with matching inverse.
use glam::{DMat3, DQuat, DVec3, Mat3, Quat, Vec3};

#[derive(Clone, Copy)]
pub struct Rotation {
    pub tensor: DMat3,
    pub inverse: DMat3,
}
impl Rotation {
    pub fn new(tensor: DMat3) -> Self {
        Self {
            tensor,
            inverse: tensor.inverse(),
        }
    }

    /// Local angular velocity in and out. Apply a midpoint moment in two
    /// half impulses around the conservative drift. The moment must use
    /// the same mass normalization as the tensor.
    pub fn driven(self, orientation: Quat, omega: Vec3, moment: Vec3, dt: f32) -> (Quat, Vec3) {
        let kick = (self.inverse * moment.as_dvec3() * (0.5 * f64::from(dt))).as_vec3();
        let (q, w) = self.free_step(orientation, orientation * (omega + kick), f64::from(dt));
        (q, q.conjugate() * w + kick)
    }

    // In the rotating body frame, dL/dt = L × I^-1 L. The implicit midpoint
    // preserves both quadratic invariants, |L|² and L·I^-1 L. Its matching
    // Cayley rotation keeps the world momentum fixed, even for a slender rod.
    pub fn free_step(self, rotation: Quat, angular: Vec3, dt: f64) -> (Quat, Vec3) {
        let mut orientation = rotation.as_dquat().normalize();
        let local = orientation.conjugate() * angular.as_dvec3();
        let mut momentum = self.tensor * local;
        let count = ((local.length() * dt / 0.35).ceil() as usize).clamp(1, 64);
        let half = dt / (2. * count as f64);
        for _ in 0..count {
            let mut midpoint = momentum;
            let tolerance = (1. + momentum.length_squared()) * 1e-26;
            for _ in 0..8 {
                let spin = self.inverse * midpoint;
                let residual = midpoint - momentum - midpoint.cross(spin) * half;
                if residual.length_squared() <= tolerance {
                    break;
                }
                let jacobian = DMat3::IDENTITY
                    + (cross_matrix(spin) - cross_matrix(midpoint) * self.inverse) * half;
                midpoint -= jacobian.inverse() * residual;
            }
            let turn = (self.inverse * midpoint) * half;
            let step = DQuat::from_xyzw(turn.x, turn.y, turn.z, 1.).normalize();
            orientation = (orientation * step).normalize();
            momentum = 2. * midpoint - momentum;
        }
        (
            orientation.as_quat().normalize(),
            (orientation * (self.inverse * momentum)).as_vec3(),
        )
    }
}

fn cross_matrix(v: DVec3) -> DMat3 {
    DMat3::from_cols(
        DVec3::new(0., v.z, -v.y),
        DVec3::new(-v.z, 0., v.x),
        DVec3::new(v.y, -v.x, 0.),
    )
}

/// Parallel axis shift for authored f32 airframe components.
pub fn point_inertia(r: Vec3) -> Mat3 {
    Mat3::from_diagonal(Vec3::splat(r.length_squared()))
        - Mat3::from_cols(r * r.x, r * r.y, r * r.z)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn drift_preserves_momentum_and_energy() {
        let rotation = Rotation::new(DMat3::from_diagonal(DVec3::new(1., 3., 3.5)));
        let q = Quat::from_rotation_z(0.7);
        let w = Vec3::new(1., 2., -3.);
        let (a, b) = rotation.free_step(q, w, 1. / 30.);
        let momentum =
            |q: Quat, w: Vec3| q * (rotation.tensor * (q.conjugate() * w).as_dvec3()).as_vec3();
        let l = momentum(q, w);
        let after = momentum(a, b);
        assert!(l.abs_diff_eq(after, 0.00001));
        assert!((l.dot(w) - after.dot(b)).abs() < 0.0001);
    }

    #[test]
    fn constant_torque_matches_analytic_sphere() {
        let r = Rotation::new(DMat3::IDENTITY * 2.);
        let (mut q, mut w) = (Quat::IDENTITY, Vec3::ZERO);
        for _ in 0..120 {
            (q, w) = r.driven(q, w, Vec3::Y * 4., 1. / 120.);
        }
        assert!((w.y - 2.).abs() < 0.0001);
        assert!((q * Vec3::X).abs_diff_eq(Quat::from_rotation_y(1.) * Vec3::X, 0.0001));
    }
}
