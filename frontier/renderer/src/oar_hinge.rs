//! Optional single-axis oarlocks. Blade dip is prescribed by the rower.
//! Sweep speed responds to water load, oar inertia and limited muscle work.
use super::*;
use crate::physics::{
    contact::Site,
    hinge::{self, Motor},
    Mass,
};
use glam::DMat3;
#[cfg(test)]
use glam::DQuat;

const MAX_ANGLE: f64 = 0.82;
const MAX_TORQUE: f64 = 95.;
const MAX_POWER: f64 = 150.;

pub(super) fn enabled() -> bool {
    physics::enabled() && crate::woodland_volume::render_option("FRONTIER_OAR_HINGES", false)
}

fn blade_mass(side: i32) -> Mass {
    let edge = f64::from(E);
    oar(side)
        .into_iter()
        .map(|v| {
            let c = v.cell;
            let p = DVec3::new(c.x as f64, c.y as f64, c.z as f64) * edge;
            Mass::block(f64::from(physics::PLANK_DENSITY), p, DVec3::splat(edge))
        })
        .reduce(Mass::join)
        .unwrap()
}

pub(super) struct Oar {
    center: DVec3,
    blade: Vec<Vec3>,
    inverse: DMat3,
    inverse_mass: f64,
    pub(super) angle: f64,
    speed: f64,
    work: f64,
    braking: f64,
}

pub(super) fn pair() -> [Oar; 2] {
    [-1, 1].map(|side| {
        let blade = blade_mass(side);
        Oar {
            center: blade.center,
            blade: oar(side)
                .into_iter()
                .filter(|v| v.cell.x.abs() >= 17)
                .map(|v| Vec3::new(v.cell.x as f32, v.cell.y as f32, v.cell.z as f32) * E)
                .collect(),
            inverse: blade.inertia.inverse(),
            inverse_mass: blade.kg.recip(),
            angle: 0.,
            speed: 0.,
            work: 0.,
            braking: 0.,
        }
    })
}

impl Oar {
    // Native blade cells lie one cell deep along the blade normal.
    // Sum only the wet projected face area and apply its impulse at
    // the centroid, so the lever changes throughout recovery and entry.
    pub(super) fn immersed(&self, mut fraction: impl FnMut(Vec3) -> f32) -> (Vec3, f32) {
        let mut area = 0.;
        let mut first = Vec3::ZERO;
        for &p in &self.blade {
            let a = E * E * fraction(p).clamp(0., 1.);
            area += a;
            first += p * a;
        }
        (if area > 0. { first / area } else { Vec3::ZERO }, area)
    }

    pub(super) fn state(&self) -> [f64; 4] {
        [self.angle, self.speed, self.work, self.braking]
    }

    pub(super) fn restore(&mut self, state: [f64; 4]) -> bool {
        let [angle, speed, work, braking] = state;
        if !state.iter().all(|v| v.is_finite())
            || angle.abs() > MAX_ANGLE
            || speed.abs() > 200.
            || !(0. ..=1e18).contains(&work)
            || !(0. ..=1e18).contains(&braking)
        {
            return false;
        }
        self.angle = angle;
        self.speed = speed;
        self.work = work;
        self.braking = braking;
        true
    }

    // Solve in the common hull frame. Subtract the shared pin velocity
    // and hull rotation from both bodies before applying the blade load.
    // The joint reaction drives the hull. The wake receives only the
    // opposite water impulse, never a second copy of the motor reaction.
    pub(super) fn step(
        &mut self,
        hull: &Hull,
        pin: Vec3,
        r: Quat,
        tip: Vec3,
        flow: Vec3,
        area: f32,
        desired: f32,
        loads: &mut physics::Load,
    ) -> Vec3 {
        let dt = f64::from(DT);
        let rot = DMat3::from_quat(r.as_dquat().normalize());
        let arm = -(rot * self.center);
        let lever = rot * tip.as_dvec3();
        let normal = rot * DVec3::Z;
        let axis = DVec3::Y;
        let inertia = rot * self.inverse * rot.transpose();
        let blade = Site {
            arm: lever + arm,
            velocity: flow.as_dvec3() + axis.cross(lever) * self.speed,
            inverse_mass: self.inverse_mass,
            inverse_inertia: inertia,
        };
        let vn = blade.velocity.dot(normal);
        let drag = 0.5 * f64::from(RHO) * 1.15 * f64::from(area) * vn * vn.abs();
        let cap = (vn.abs() / normal.dot(blade.response(normal))).min(200. * dt);
        let j = normal * (-drag * dt).clamp(-cap, cap);
        let dw = inertia * blade.arm.cross(j);
        let spin = axis * self.speed + dw;
        let a = Site {
            arm,
            velocity: j * self.inverse_mass + dw.cross(arm),
            ..blade
        };
        let b = Site {
            arm: pin.as_dvec3(),
            velocity: DVec3::ZERO,
            inverse_mass: f64::from(hull.mass).recip(),
            inverse_inertia: hull.rigid.inverse,
        };
        let motor = Motor {
            speed: ((f64::from(desired) - self.angle) * 14.).clamp(-2.5, 2.5),
            impulse_limit: MAX_TORQUE * dt,
            work_limit: MAX_POWER * dt,
        };
        let Some(mut reaction) = hinge::solve(a, b, spin, axis, motor) else {
            return Vec3::ZERO;
        };
        if (self.angle + dt * reaction.speed).abs() > MAX_ANGLE {
            // A mechanical stop must transfer its braking impulse through
            // the pin. Discard the uncommitted drive solve and stop passively.
            let stop = Motor {
                speed: 0.,
                impulse_limit: 1e6,
                work_limit: 0.,
            };
            let Some(stopped) = hinge::solve(a, b, spin, axis, stop) else {
                return Vec3::ZERO;
            };
            reaction = stopped;
        }
        self.speed = reaction.speed;
        self.angle = (self.angle + dt * self.speed).clamp(-MAX_ANGLE, MAX_ANGLE);
        self.work += reaction.motor_work.max(0.);
        self.braking += (-reaction.motor_work).max(0.);
        loads.apply(-reaction.impulse.as_vec3() / DT, pin);
        loads.moment -= reaction.couple.as_vec3() / DT;
        j.as_vec3()
    }
}

#[test]
fn loaded_oar_hinge_ten_minutes() {
    let edge = f64::from(E);
    let dt = f64::from(DT);
    let torque_limit = 32.;
    let power_limit = 45.;
    let (mut boat, _) = Boat::configured(false, true);
    let blade = blade_mass(1);
    let axis = DVec3::Y;
    let pivot = boat.blade(1).0.as_dvec3();
    let mut actual_pin = pivot;
    let mut speed = 0f64;
    let mut angle = 0.;
    let mut work = 0.;
    let mut peak = 0f64;
    let mut drift = 0f64;
    let mut braking = 0.;
    let mut drag_loss = 0.;
    let mut previous_energy = 0.;
    let dip = DQuat::from_rotation_z(-0.2);
    let inertia = blade.inertia + physics::parallel_axis(blade.center) * blade.kg;
    let axis_local = dip.conjugate() * axis;
    let about_pin = axis_local.dot(inertia * axis_local);
    for _ in 0..72000 {
        boat.phase = (boat.phase + DT * TAU * 0.59) % TAU;
        boat.stroke[1] = 1.;
        let target = boat.blade(1).1.as_dquat() * DVec3::Z;
        let desired = target.x.atan2(target.z);
        let orientation = DQuat::from_rotation_y(angle) * dip;
        let rotation = DMat3::from_quat(orientation);
        let inverse = rotation * blade.inertia.inverse() * rotation.transpose();
        let arm = -(rotation * blade.center);
        let tip = rotation * DVec3::X * (21. * edge);
        let normal = rotation * DVec3::Z;
        let lever = axis.cross(tip).dot(normal);
        let vn = lever * speed;
        let force = -0.5 * f64::from(RHO) * 1.15 * 0.08 * vn * vn.abs();
        // Limit drag to stopping the oar during this tick. Apply it at
        // the blade tip, then let the oarlock carry its actual reaction.
        let j = normal
            * (force * dt).clamp(
                -about_pin * speed.abs() / lever.abs(),
                about_pin * speed.abs() / lever.abs(),
            );
        let dw = inverse * ((tip + arm).cross(j));
        let spin = axis * speed + dw;
        let pin = Site {
            arm,
            velocity: j / blade.kg + dw.cross(arm),
            inverse_mass: 1. / blade.kg,
            inverse_inertia: inverse,
        };
        let r = hinge::solve(
            pin,
            Site::FIXED,
            spin,
            axis,
            Motor {
                speed: ((desired - angle) * 14.).clamp(-2.5, 2.5),
                impulse_limit: torque_limit * dt,
                work_limit: power_limit * dt,
            },
        )
        .unwrap();
        let angular = inverse * (arm.cross(r.impulse) + r.couple);
        let residual = pin.velocity + r.impulse / blade.kg + angular.cross(arm);
        actual_pin += residual * dt;
        drift = drift.max(actual_pin.distance(pivot));
        assert!((spin + angular - axis * r.speed).length() < 1e-9);
        assert!(r.motor_work <= power_limit * dt + 1e-10);
        assert!(r.motor_impulse.abs() <= torque_limit * dt + 1e-10);
        let unloaded = speed + axis.dot(tip.cross(j)) / about_pin;
        let dragged = 0.5 * about_pin * unloaded.powi(2);
        drag_loss += previous_energy - dragged;
        let energy = 0.5 * about_pin * r.speed.powi(2);
        assert!((energy - dragged - r.motor_work).abs() < 1e-8);
        previous_energy = energy;
        work += r.motor_work.max(0.);
        braking += (-r.motor_work).max(0.);
        speed = r.speed;
        angle += dt * speed;
        peak = peak.max(angle.abs());
    }
    assert!(drift < 1e-8);
    assert!(peak > 0.2 && peak < 0.8);
    assert!(work > 0. && drag_loss > 0.);
    assert!((work - braking - drag_loss - previous_energy).abs() < 1e-6);
    eprintln!("oar hinge drift={drift:e} m peak={peak:.3} rad input={work:.3} J braking={braking:.3} J drag={drag_loss:.3} J");
}

#[test]
fn live_sweeps_drive_both_directions_and_limit_input() {
    if !physics::enabled() {
        return;
    }
    let run = |hinges: bool, command: f32| {
        let mut boat = Boat::configured(false, true).0;
        if hinges {
            boat.oars = Some(pair());
        }
        let mut wake = 0.;
        let field = Field::default();
        for _ in 0..240 {
            boat.advance(&field, Vec3::ZERO, 1. / 30., [command; 2]);
            assert!(boat.center.is_finite() && boat.rot.is_normalized());
            wake += boat.wake[1].1.length() + boat.wake[2].1.length();
            if let Some(oars) = &boat.oars {
                for o in oars {
                    assert!(o.angle.abs() <= MAX_ANGLE);
                    assert!(o.work <= MAX_POWER * (f64::from(boat.elapsed) + 0.0001));
                }
            }
        }
        let distance = (boat.center - START)
            .as_vec3()
            .dot(boat.start_rot * Vec3::Z);
        eprintln!(
            "hinges={hinges} command={command} {} wake={wake}",
            boat.summary()
        );
        if hinges {
            assert!(wake > 0.);
            assert!(boat.oars.as_ref().unwrap().iter().all(|o| o.work > 0.));
        }
        distance
    };
    for command in [1., -1.] {
        let legacy = run(false, command);
        let live = run(true, command);
        assert!(
            legacy * command > 0.5 && live * command > 0.5,
            "{command}: legacy {legacy}, hinged {live}"
        );
    }
}

#[test]
fn live_sweeps_resume_mid_stroke_and_reject_invalid_motion() {
    if !physics::enabled() {
        return;
    }
    let mut boat = Boat::configured(false, true).0;
    boat.oars = Some(pair());
    let mut sea = crate::ocean::Ocean::default();
    let step = |b: &mut Boat, sea: &mut crate::ocean::Ocean| {
        sea.advance(START, 7, 1. / 30., |_| glam::Vec2::new(-1., 2.));
        b.advance(&sea.field, Vec3::ZERO, 1. / 30., [1., -0.4]);
    };
    for _ in 0..37 {
        step(&mut boat, &mut sea);
    }
    let saved = boat.encode(&sea).unwrap();
    assert!(saved.starts_with(b"FVHULL06"));
    assert!(Boat::decode_mode(&saved, false).is_err());
    let (mut other, _, mut ocean) = Boat::decode_mode(&saved, true).unwrap();
    assert_eq!(other.encode(&ocean).unwrap(), saved);
    for _ in 0..60 {
        step(&mut boat, &mut sea);
        step(&mut other, &mut ocean);
        assert_eq!(boat.poses(), other.poses());
        assert_eq!(boat.wake, other.wake);
    }
    assert_eq!(boat.encode(&sea).unwrap(), other.encode(&ocean).unwrap());
    for (start, value) in [(8, f64::NAN), (16, 1e12), (24, -1.), (40, 2.)] {
        let mut bad = saved[..saved.len() - 8].to_vec();
        bad[start..start + 8].copy_from_slice(&value.to_le_bytes());
        bad.extend(crate::spillway::checkpoint::fingerprint(&bad).to_le_bytes());
        assert!(Boat::decode_mode(&bad, true).is_err());
    }
}

#[test]
fn blade_centroid_follows_native_immersion() {
    let [_, right] = pair();
    let (p, a) = right.immersed(|_| 1.);
    let (tip, b) = right.immersed(|q| if q.x > 22. * E { 1. } else { 0. });
    assert_eq!(a, 22. * E * E);
    assert_eq!(b, 4. * E * E);
    assert!(tip.x > p.x && tip.y == 0.);
    assert_eq!(right.immersed(|_| 0.), (Vec3::ZERO, 0.));
}
