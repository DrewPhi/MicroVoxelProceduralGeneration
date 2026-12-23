//! Grounded transmissions, positive-displacement pumps and guided floats.
//! SI units. Fluid in a vessel is hydrostatic between transfers.
use crate::{
    contact::{Exchange, Site},
    liquid::Compartment,
    GRAVITY,
};
use glam::DVec3;

/// Impulse projection onto omega_b = ratio * omega_a. Equivalent inertia
/// about the driver is Ia + ratio² Ib. Slip energy is dissipated.
pub fn geared_speed(a: (f64, f64), b: (f64, f64), ratio: f64) -> f64 {
    let ((ia, wa), (ib, wb)) = (a, b);
    (ia * wa + ratio * ib * wb) / (ia + ratio * ratio * ib)
}

#[derive(Clone, Copy, Debug)]
pub struct Guide {
    pub height: f64,
    pub area: f64,
    pub mass: f64,
    pub bottom: f64,
    pub velocity: f64,
    pub idle: u8,
}

#[derive(Clone, Copy, Debug)]
pub struct Vessel {
    pub area: f64,
    pub height: f64,
    pub datum: f64,
    pub liquid: Compartment,
    pub guide: Option<Guide>,
}

impl Vessel {
    /// Reserve freeboard for a fully submerged guide even when it starts dry.
    pub fn capacity(self) -> f64 {
        self.area * self.height - self.guide.map_or(0., |g| g.area * g.height)
    }
    /// Invert the continuous piecewise-linear relation between water volume
    /// and head, including the volume excluded by the slider.
    pub fn depth(self) -> f64 {
        let v = self.liquid.water();
        let excluded = self.guide.map_or(0., |g| {
            let submerged = ((v - self.area * g.bottom) / (self.area - g.area)).clamp(0., g.height);
            submerged * g.area
        });
        (v + excluded) / self.area
    }
    pub fn step(&mut self, dt: f64, density: f64) {
        let depth = self.depth();
        let Some(g) = &mut self.guide else { return };
        if g.idle == 60 {
            return;
        }
        let wet = (depth - g.bottom).clamp(0., g.height);
        let accel = f64::from(GRAVITY) * (density * g.area * wet / g.mass - 1.);
        // At fixed volume, the unconstrained submerged height is affine
        // in guide position. The implicit velocity is the affine solution
        // clipped between the fully dry and fully wet solutions. This also
        // handles a fast crossing of either surface within a single tick.
        let drag = if wet > 0. {
            density * g.area * (0.4 + 0.55 * g.velocity.abs())
        } else {
            0.
        };
        let displaced = (self.liquid.water() - self.area * g.bottom) / (self.area - g.area);
        let gravity = f64::from(GRAVITY);
        let dry = g.velocity - dt * gravity;
        let k = dt * gravity * density * g.area / g.mass;
        let damping = 1. + dt * drag / g.mass;
        let restoring = dt * k * self.area / (self.area - g.area);
        g.velocity = ((dry + k * displaced) / (damping + restoring))
            .clamp(dry / damping, (dry + k * g.height) / damping);
        let top = self.height - g.height;
        g.bottom = (g.bottom + dt * g.velocity).clamp(0., top);
        let supported = (g.bottom <= 0. && accel <= 0.) || (g.bottom >= top && accel >= 0.);
        if g.bottom <= 0. || g.bottom >= top {
            let axis = if g.bottom <= 0. { DVec3::Y } else { -DVec3::Y };
            let site = Site {
                inverse_mass: g.mass.recip(),
                velocity: DVec3::Y * g.velocity,
                ..Site::FIXED
            };
            let hit = Exchange::stop(site, Site::FIXED, axis, 0.);
            g.velocity += hit.impulse.y / g.mass;
        }
        if g.velocity.abs() < 1e-4 && (supported || accel.abs() < 1e-3) {
            g.idle += 1;
            if g.idle == 60 {
                g.velocity = 0.;
            }
        } else {
            g.idle = 0;
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Pump {
    /// Positive shaft rotation transfers this many cubic metres per radian.
    pub displacement: f64,
    pub density: f64,
}

impl Pump {
    /// Check valve. Charge shaft energy for the final head difference
    /// (an upper bound on integrated lifting work), including displacement.
    /// Return residual angular velocity and actual transfer.
    pub fn drive(
        self,
        from: &mut Vessel,
        to: &mut Vessel,
        inertia: f64,
        speed: f64,
        dt: f64,
    ) -> (f64, f64) {
        let requested = (speed * dt * self.displacement)
            .max(0.)
            .min(from.liquid.water())
            .min(to.capacity() - to.liquid.water());
        if requested <= 0. {
            return (speed, 0.);
        }
        let energy = 0.5 * inertia * speed * speed;
        let cost = |v: f64| {
            let (mut a, mut b) = (*from, *to);
            a.liquid.exchange(-v);
            b.liquid.exchange(v);
            ((b.datum + b.depth()) - (a.datum + a.depth())).max(0.)
                * self.density
                * f64::from(GRAVITY)
                * v
        };
        let mut amount = requested;
        // The residual speed also has to sweep the transferred volume.
        // This prevents pumping with a stationary shaft under overload.
        let required = |v: f64| cost(v) + 0.5 * inertia * (v / (dt * self.displacement)).powi(2);
        if required(amount) > energy {
            let (mut lo, mut hi) = (0., amount);
            for _ in 0..40 {
                let mid = (lo + hi) * 0.5;
                if required(mid) > energy {
                    hi = mid;
                } else {
                    lo = mid;
                }
            }
            amount = lo;
        }
        let work = cost(amount);
        let transferred = -from.liquid.exchange(-amount);
        to.liquid.exchange(transferred);
        if transferred > 0. {
            for tank in [from, to] {
                if let Some(g) = &mut tank.guide {
                    g.idle = 0;
                }
            }
        }
        let remaining = if work == 0. {
            speed
        } else {
            (2. * (energy - work).max(0.) / inertia).sqrt().min(speed)
        };
        (remaining, transferred)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn geared_pair_loses_slip_energy_and_pump_cannot_lift_more_than_paid_for() {
        let w = geared_speed((2., 4.), (1., 0.), -2.);
        assert!((w - 8. / 6.).abs() < 1e-10);
        let mut supply = Vessel {
            area: 1.,
            height: 1.,
            datum: 0.,
            liquid: Compartment::new(1., 1.).unwrap(),
            guide: None,
        };
        let mut tank = Vessel {
            datum: 2.,
            liquid: Compartment::new(1., 0.).unwrap(),
            ..supply
        };
        let (end, transfer) = Pump {
            density: 1000.,
            displacement: 1.,
        }
        .drive(&mut supply, &mut tank, 6., w, 0.1);
        assert!(
            transfer > 0.
                && transfer * 1000. * f64::from(GRAVITY) + 3. * end * end <= 3. * w * w + 1e-10
        );
        assert!(transfer <= end * 0.1 + 1e-11);
        assert!((supply.liquid.water() + tank.liquid.water() - 1.).abs() < 1e-12);
    }

    #[test]
    fn floating_equilibrium_sleeps_then_wakes_on_transfer() {
        let mut tank = Vessel {
            area: 1.,
            height: 2.,
            datum: 0.,
            liquid: Compartment::new(1.75, 1.).unwrap(),
            guide: Some(Guide {
                area: 0.5,
                height: 0.5,
                mass: 150.,
                bottom: 0.,
                velocity: 0.,
                idle: 0,
            }),
        };
        for _ in 0..1500 {
            tank.step(1. / 60., 1000.);
        }
        let g = tank.guide.unwrap();
        assert_eq!(g.idle, 60);
        assert!((g.bottom - 0.85).abs() < 0.001);
        let mut sink = Vessel {
            guide: None,
            liquid: Compartment::new(2., 0.).unwrap(),
            ..tank
        };
        Pump {
            density: 1000.,
            displacement: 1.,
        }
        .drive(&mut tank, &mut sink, 1., 1., 0.1);
        assert_eq!(tank.guide.unwrap().idle, 0);
        tank.step(1. / 60., 1000.);
        assert!(tank.guide.unwrap().velocity < 0.);
    }
}
