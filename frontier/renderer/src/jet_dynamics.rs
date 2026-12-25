//! Reduced-order delta wing with a rate-damped pitch channel. SI, body +Z forward.
use super::{smooth, Deflection, Dynamics, Forces, Loading, GRAVITY, SEA_LEVEL_DENSITY};
use crate::aircraft_model::sr71::{EXHAUST_SPEED, INERTIA_PER_MASS, MASS};
use glam::{Mat3, Vec3};
pub(super) fn loading() -> Loading {
    let inertia = Mat3::from_diagonal(MASS * INERTIA_PER_MASS);
    Loading {
        mass: MASS,
        center: Vec3::ZERO,
        inertia,
        inverse_inertia: inertia.inverse(),
    }
}

pub(super) fn loads(
    d: &mut Dynamics,
    air: Vec3,
    rho: f32,
    alt: f64,
    c: Deflection,
    dt: f32,
) -> Forces {
    let speed = air.length();
    // The shared atmosphere stops at the tropopause. Continue the density
    // profile exponentially for the jet above the terrain flight envelope.
    let ratio = rho / SEA_LEVEL_DENSITY * (-((alt as f32 - 11000.).max(0.)) / 6340.).exp();
    let mach = speed / (340.3 * (1. - 2.25577e-5 * (alt as f32).clamp(0., 11000.)).sqrt());
    d.relative_air = -air;
    d.airspeed = speed;
    d.equivalent_airspeed = speed * ratio.sqrt();
    let alpha = (-air.y).atan2(air.z.max(1.));
    d.alpha = alpha;
    let beta = air.x / speed.max(1.);
    let q = 0.5 * SEA_LEVEL_DENSITY * ratio * speed * speed;
    let area = 167.;
    let separation = smooth(0.27, 0.62, alpha.abs());
    d.stall_warning = alpha.abs() > 0.25 && speed > 40.;
    d.wing_separation = [separation; 2];
    let supersonic = smooth(0.85, 2.2, mach);
    let slope = 3.3 - 1.2 * supersonic;
    let cl = (0.11 + slope * alpha.clamp(-0.31, 0.38)) * (1. - 0.85 * separation);
    let wave = 0.021 * (-((mach - 1.09) / 0.30).powi(2)).exp();
    let cd = 0.018
        + 0.006 * supersonic
        + 0.15 * cl * cl
        + wave
        + 0.35 * separation
        + 0.032 * (1. - c.gear)
        + 0.5 * beta * beta
        + 0.16 * (mach - 3.15).max(0.);
    let lift = Vec3::new(0., air.z, -air.y).normalize_or_zero();
    let mut result = Forces::default();
    result.force = (lift * cl - air.normalize_or_zero() * cd - Vec3::X * beta * 0.55) * q * area;
    for (i, power) in [c.throttle, c.right_throttle].into_iter().enumerate() {
        // A first-order spool drives both the net thrust and the visible
        // plume. Keep exit velocity in the per-engine checkpointed wash.
        let exit = &mut d.engine_wash[i];
        let tau = if power * EXHAUST_SPEED > *exit {
            0.58
        } else {
            0.35
        };
        *exit += (power * EXHAUST_SPEED - *exit) * (1. - (-dt / tau).exp());
        let power = *exit / EXHAUST_SPEED;
        let dry = (power / 0.83).min(1.);
        let burner = smooth(0.83, 1., power);
        let inlet = ratio.powf(0.46) * (1. + 0.15 * mach * mach);
        let thrust = (105000. * dry + 46000. * burner) * inlet;
        let mut engine = Forces::default();
        engine.apply(
            Vec3::Z * thrust,
            Vec3::X * if i == 0 { 4.95 } else { -4.95 },
        );
        d.engine_loads[i] = engine;
        result.force += engine.force;
        result.moment += engine.moment;
    }
    // Neutral stick seeks one g, with limited incidence during the roll.
    // Pitch authority builds with dynamic pressure. At high speed limit
    // commanded normal acceleration rather than snapping to an attitude.
    let omega = d.angular_velocity;
    let authority = smooth(550., 4800., q);
    let load = (1. + 1.55 * c.pitch).clamp(-0.5, 2.55);
    let target = ((load * MASS * GRAVITY / (area * q.max(1.)) - 0.11) / slope)
        .clamp(-0.14, 0.036 + (0.125 + 0.07 * c.gear) * c.pitch.max(0.));
    let accel = Vec3::new(
        9. * (alpha - target) - 5.3 * omega.x,
        2.6 * beta + 0.22 * c.rudder - 2.6 * omega.y,
        2.75 * c.roll - 3.2 * omega.z,
    );
    result.moment += d.loading.inertia * accel * authority;
    result
}
