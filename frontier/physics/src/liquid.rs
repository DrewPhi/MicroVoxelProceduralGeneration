//! Liquid pressure and finite exchange in SI units. No world lookup or
//! device state. Velocity always refers to the incident fluid at the sample.
use crate::Load;
use glam::{Mat3, Vec3};

pub mod wakes;

#[derive(Clone, Copy, Debug)]
pub struct Liquid {
    pub density: f32,
    pub velocity: Vec3,
    pub depth: f32,
}

impl Liquid {
    /// Pressure opposing flow through a moving face. Submerged motion is
    /// handled separately. Near-surface planing depends on the face aspect.
    #[inline]
    pub fn entry(self, normal: Vec3, velocity: Vec3, area: f32, aspect: f32) -> f32 {
        self.moving_face(normal, velocity, Vec3::ZERO, area, aspect)
    }

    /// Rotation contributes to normal entry. Planing depends on translation
    /// through fresh water. Opposing tangential velocities from pure spin
    /// cannot be treated as independent high-speed planing streams.
    #[inline]
    pub fn moving_face(
        self,
        normal: Vec3,
        velocity: Vec3,
        spin_at_face: Vec3,
        area: f32,
        aspect: f32,
    ) -> f32 {
        if !(0.0..0.125).contains(&self.depth) {
            return 0.;
        }
        let relative = velocity - self.velocity;
        let approach = (relative + spin_at_face).dot(normal).max(0.);
        if approach == 0. {
            return 0.;
        }
        let along = (relative.length_squared() - relative.dot(normal).powi(2))
            .max(0.)
            .sqrt();
        let dynamic = 0.4 * approach + 1.15 * along * (-normal.y).max(0.) * aspect;
        self.density * area * (1. - self.depth * 8.) * approach * dynamic
    }

    #[inline]
    pub fn drag(self, velocity: Vec3, area: f32, coefficient: f32) -> Vec3 {
        let v = self.velocity - velocity;
        v * (0.5 * self.density * coefficient * area * v.length())
    }

    #[inline]
    pub fn fraction(self, edge: f32) -> f32 {
        (self.depth / edge + 0.5).clamp(0., 1.)
    }
}

/// Scale the total dissipative impulse at the kinetic energy minimum,
/// including angular work. Apply the same fraction to its reaction.
/// Hydrostatic and propulsion loads stay outside this limiter.
pub fn dissipative_scale(
    load: Load,
    dt: f32,
    mass: f32,
    inverse: Mat3,
    relative: Vec3,
    spin: Vec3,
) -> f32 {
    let dv = load.force * (dt / mass);
    let dw = inverse * load.moment * dt;
    let work = -(relative.dot(load.force) + spin.dot(load.moment));
    let quadratic = dv.dot(load.force) + dw.dot(load.moment);
    (work / quadratic.max(1e-20)).clamp(0., 1.)
}

/// Volume in cubic metres. Positive signed volume enters the compartment.
/// The caller owns the opposite side of this exchange.
#[derive(Clone, Copy, Debug)]
pub struct Compartment {
    capacity: f64,
    water: f64,
}
impl Compartment {
    pub fn new(capacity: f64, water: f64) -> Option<Self> {
        (capacity.is_finite() && capacity > 0. && (0.0..=capacity).contains(&water))
            .then_some(Self { capacity, water })
    }
    pub fn water(self) -> f64 {
        self.water
    }
    pub fn fraction(self) -> f64 {
        self.water / self.capacity
    }
    pub fn exchange(&mut self, amount: f64) -> f64 {
        if !amount.is_finite() {
            return 0.;
        }
        let old = self.water;
        self.water = (old + amount).clamp(0., self.capacity);
        self.water - old
    }
    /// Vented opening. Head is exterior minus interior water depth at the
    /// opening. Below the free surface, outflow is limited by stored volume.
    pub fn opening(&mut self, area: f64, head: f64, dt: f64) -> f64 {
        if dt <= 0. {
            return 0.;
        }
        self.exchange(Self::opening_flux(area, head) * dt)
    }

    pub(crate) fn opening_flux(area: f64, head: f64) -> f64 {
        if !(area > 0. && area.is_finite() && head.is_finite()) {
            return 0.;
        }
        head.signum() * 0.58 * area * (2. * f64::from(crate::GRAVITY) * head.abs()).sqrt()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn pressure_depends_only_on_relative_motion() {
        let mut s = Liquid {
            density: 1000.,
            velocity: Vec3::ZERO,
            depth: 0.03,
        };
        let v = Vec3::new(8., -1., 0.);
        let a = s.entry(-Vec3::Y, v, 0.15, 1.);
        s.velocity = Vec3::new(-4., 0., 2.);
        assert_eq!(s.entry(-Vec3::Y, v + s.velocity, 0.15, 1.), a);
        assert_eq!(s.drag(s.velocity, 0.1, 1.), Vec3::ZERO);
        assert_eq!(s.entry(Vec3::X, s.velocity, 0.2, 1.), 0.);
        assert!(a > 0.);
    }

    #[test]
    fn spinning_in_place_cannot_produce_forward_planing() {
        let s = Liquid {
            density: 1000.,
            velocity: Vec3::ZERO,
            depth: 0.03,
        };
        let spin = Vec3::new(50., -1., 0.);
        assert_eq!(
            s.moving_face(-Vec3::Y, Vec3::ZERO, spin, 0.15, 1.),
            s.entry(-Vec3::Y, -Vec3::Y, 0.15, 1.)
        );
    }

    #[test]
    fn pressure_impulses_cannot_amplify_relative_energy() {
        for speed in [0.1, 1., 20., 100.] {
            for arm in [0., 0.3, 3.] {
                let mass = 2.;
                let v = Vec3::X * speed;
                let w = Vec3::Z * 2.;
                let lever = Vec3::Y * arm;
                let fluid = Liquid {
                    density: 1000.,
                    velocity: Vec3::ZERO,
                    depth: 1.,
                };
                let mut loads = Load::default();
                loads.apply(fluid.drag(v + w.cross(lever), 0.1, 1.), lever);
                let dt = 0.1;
                let applied = dt * dissipative_scale(loads, dt, mass, Mat3::IDENTITY, v, w);
                let energy = |v: Vec3, w: Vec3| mass * v.length_squared() + w.length_squared();
                assert!(
                    energy(
                        v + loads.force * (applied / mass),
                        w + loads.moment * applied
                    ) <= energy(v, w) + 1e-5
                );
            }
        }
    }

    #[test]
    fn two_compartments_breach_patch_and_bail() {
        let mut a = Compartment::new(0.75, 0.).unwrap();
        let b = a;
        let mut outside = 10.;
        for _ in 0..240 {
            outside -= a.opening(0.01, 0.3, 1. / 120.);
        }
        assert!(a.fraction() > 0. && a.fraction() < 1.);
        assert_eq!(b.water(), 0.);
        assert_eq!(a.opening(0., 0.3, 1.), 0.);
        outside -= a.exchange(-1.);
        assert_eq!(a.water(), 0.);
        assert!((outside - 10.).abs() < 1e-10);
    }
}
