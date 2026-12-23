//! Fixed-axle voxel mechanisms, driven by air loads and a bounded hinge motor.
//! The caller owns mounting, rendering and the surrounding atmosphere.

use frontier_physics::{air, contact::Site, hinge};
use frontier_world::{construction::Blueprint, mechanics, raycast_cells, voxel_size, Cell};
use glam::{DMat3, DQuat, DVec3};
use std::{collections::HashSet, f64::consts::TAU};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RotorError {
    InvalidGeometry,
    InvalidState,
    InvalidStep,
    InvalidControl,
    InvalidAirSample,
    IntegrationFailed,
}

impl std::fmt::Display for RotorError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::InvalidGeometry => "invalid rotor dimensions, pivot or axis",
            Self::InvalidState => "invalid rotor angle or speed",
            Self::InvalidStep => "invalid rotor timestep",
            Self::InvalidControl => "invalid rotor control",
            Self::InvalidAirSample => "invalid rotor air sample",
            Self::IntegrationFailed => "rotor integration exceeded its numeric range",
        })
    }
}

impl std::error::Error for RotorError {}

#[derive(Clone, Copy, Debug, Default)]
pub struct RotorControl {
    /// Desired motor speed in rad/s.
    pub motor_speed: f64,
    /// Maximum magnitude of motor torque in N m.
    pub motor_torque: f64,
    /// Maximum positive motor power in W.
    pub motor_power: f64,
    /// Passive brake limit in N m. The brake takes precedence over the motor.
    pub brake_torque: f64,
}

/// Limited hinge, symmetric about a rest angle (radians). Stiffness is
/// N m/rad and damping is N m s/rad. Stops are inelastic.
#[derive(Clone, Copy, Debug)]
pub struct Travel {
    pub rest: f64,
    pub half_angle: f64,
    pub stiffness: f64,
    pub damping: f64,
}

#[derive(Clone, Copy, Debug)]
pub struct RotorStep {
    pub angle: f64,
    pub speed: f64,
    /// Average external air and gravitational torque over the integration step.
    pub wind_torque: f64,
    pub gravity_torque: f64,
    pub motor_torque: f64,
    pub brake_torque: f64,
    pub motor_work: f64,
    pub brake_loss: f64,
    pub stop_loss: f64,
    pub spring_energy: f64,
    /// Physical damping, backward Euler dissipation and any spring energy
    /// removed by clipping the proposed angle to its travel limits.
    pub passive_loss: f64,
}

#[derive(Clone, Copy, Debug)]
struct Face {
    point: DVec3,
    inward: DVec3,
    lever: f64,
}

#[derive(Clone, Debug)]
pub struct Rotor {
    pivot: DVec3,
    axis: DVec3,
    mass: f64,
    inertia: f64,
    center_of_mass: DVec3,
    cell_size: f64,
    cells: HashSet<Cell>,
    bounds: [DVec3; 2],
    faces: Vec<Face>,
    loads: Vec<(f64, f64, f64)>,
    angle: f64,
    speed: f64,
}

impl Rotor {
    /// The axis passes through the pivot in native cell units. Integer pivots
    /// are at cell centers. Wind samples and poses use meters relative to the pivot.
    pub fn new(blueprint: &Blueprint, pivot_cells: DVec3, axis: DVec3) -> Result<Self, RotorError> {
        Self::with_air_normals(blueprint, pivot_cells, axis, |_, inward| inward)
    }

    /// Supply effective pressure directions for a pitched or cupped vane.
    /// Voxel surfaces continue to own mass, sheltering and lever positions.
    /// The callback receives the face center relative to the axle in metres
    /// and its native inward normal. The new direction must point inward.
    pub fn with_air_normals(
        blueprint: &Blueprint,
        pivot_cells: DVec3,
        axis: DVec3,
        normal: impl Fn(DVec3, DVec3) -> DVec3,
    ) -> Result<Self, RotorError> {
        let axis = axis.try_normalize().ok_or(RotorError::InvalidGeometry)?;
        let edge = voxel_size();
        let pivot = (pivot_cells + DVec3::splat(0.5)) * edge;
        if !pivot.is_finite() || !axis.is_finite() {
            return Err(RotorError::InvalidGeometry);
        }
        let cells: HashSet<_> = blueprint.voxels().iter().map(|&(cell, _)| cell).collect();
        let mut faces = Vec::new();
        let mut bounds = [DVec3::splat(f64::INFINITY), DVec3::splat(f64::NEG_INFINITY)];
        let mut mass = 0.;
        let mut inertia = 0.;
        let mut first_moment = DVec3::ZERO;
        for &(cell, material) in blueprint.voxels() {
            let center = DVec3::from_array(cell.center_m());
            let half = DVec3::splat(edge * 0.5);
            let arm = center - pivot;
            // Keep the sweep bounded and each voxel distinctly addressable.
            if !arm.is_finite() || arm.abs().max_element() > edge * 4096. {
                return Err(RotorError::InvalidGeometry);
            }
            bounds[0] = bounds[0].min(center - half);
            bounds[1] = bounds[1].max(center + half);
            let cell_mass = mechanics::density(material) * edge.powi(3);
            mass += cell_mass;
            inertia += cell_mass * (axis.cross(arm).length_squared() + edge * edge / 6.);
            first_moment += cell_mass * arm;
            for dimension in 0..3 {
                for side in [-1_i64, 1] {
                    let mut neighbor = [cell.x, cell.y, cell.z];
                    neighbor[dimension] += side;
                    let [x, y, z] = neighbor;
                    if cells.contains(&Cell { x, y, z }) {
                        continue;
                    }
                    let inward = DVec3::AXES[dimension] * -(side as f64);
                    let point = arm - inward * edge * 0.5;
                    let direction = normal(point, inward)
                        .try_normalize()
                        .ok_or(RotorError::InvalidGeometry)?;
                    if !(direction.dot(inward) > 0.) {
                        return Err(RotorError::InvalidGeometry);
                    }
                    let inward = direction;
                    let lever = axis.dot(point.cross(inward));
                    if lever != 0. {
                        faces.push(Face {
                            point,
                            inward,
                            lever,
                        });
                    }
                }
            }
        }
        if !(mass.is_finite() && mass > 0. && inertia.is_finite() && inertia > 0.) {
            return Err(RotorError::InvalidGeometry);
        }
        Ok(Self {
            pivot,
            axis,
            mass,
            inertia,
            center_of_mass: first_moment / mass,
            cell_size: edge,
            cells,
            bounds,
            faces,
            loads: Vec::new(),
            angle: 0.,
            speed: 0.,
        })
    }

    pub fn mass(&self) -> f64 {
        self.mass
    }
    pub fn inertia(&self) -> f64 {
        self.inertia
    }
    pub fn angle(&self) -> f64 {
        self.angle
    }
    pub fn speed(&self) -> f64 {
        self.speed
    }
    pub fn rotation(&self) -> DQuat {
        DQuat::from_axis_angle(self.axis, self.angle)
    }

    pub fn restore(&mut self, angle: f64, speed: f64) -> Result<(), RotorError> {
        if !angle.is_finite() || !speed.is_finite() {
            return Err(RotorError::InvalidState);
        }
        self.angle = angle.rem_euclid(TAU);
        self.speed = speed;
        Ok(())
    }

    /// Take one fixed simulation step. The air callback receives the face
    /// center relative to the axle, in rotated world-oriented meters.
    pub fn step(
        &mut self,
        dt: f64,
        control: RotorControl,
        wind: impl FnMut(DVec3) -> Option<air::Sample>,
    ) -> Result<RotorStep, RotorError> {
        self.step_hinge(dt, control, None, wind)
    }

    /// Drive a shaft against an immovable obstacle supplied by the host.
    /// Query the swept pose at most a quarter cell apart at the outermost
    /// corner. On contact the installation holds the original pose and
    /// dissipates the incoming kinetic energy. No work can be banked by
    /// repeatedly driving into the obstacle.
    pub fn step_obstructed(
        &mut self,
        dt: f64,
        control: RotorControl,
        travel: Option<Travel>,
        wind: impl FnMut(DVec3) -> Option<air::Sample>,
        mut blocked: impl FnMut(DQuat) -> bool,
    ) -> Result<RotorStep, RotorError> {
        let (start, speed) = (self.angle, self.speed);
        let mut step = self.step_hinge(dt, control, travel, wind)?;
        let arc = if let Some(t) = travel {
            let offset =
                |a: f64| (a - t.rest.rem_euclid(TAU) + TAU / 2.).rem_euclid(TAU) - TAU / 2.;
            offset(step.angle) - offset(start)
        } else {
            step.speed * dt
        };
        let radius = (self.bounds[0] - self.pivot)
            .abs()
            .max((self.bounds[1] - self.pivot).abs())
            .length();
        let samples = (arc.abs() * radius * 4. / self.cell_size).ceil() as usize;
        if samples > 4096 || !arc.is_finite() {
            self.restore(start, speed)?;
            return Err(RotorError::InvalidStep);
        }
        for i in 1..=samples {
            let pose = if i == samples {
                self.rotation()
            } else {
                DQuat::from_axis_angle(self.axis, start + arc * (i as f64 / samples as f64))
            };
            if blocked(pose) {
                self.restore(start, 0.)?;
                step.speed = 0.;
                step.angle = start;
                step.stop_loss = 0.5 * self.inertia * speed * speed;
                step.motor_work = 0.;
                step.brake_loss = 0.;
                step.passive_loss = 0.;
                if let Some(t) = travel {
                    let x = (start - t.rest.rem_euclid(TAU) + TAU / 2.).rem_euclid(TAU) - TAU / 2.;
                    step.spring_energy = 0.5 * t.stiffness * x * x;
                }
                break;
            }
        }
        Ok(step)
    }

    /// Resolve gravity, drag and the drive before applying the passive
    /// hinge. An invalid installation leaves the prior pose unchanged.
    pub fn step_hinge(
        &mut self,
        dt: f64,
        control: RotorControl,
        travel: Option<Travel>,
        mut wind: impl FnMut(DVec3) -> Option<air::Sample>,
    ) -> Result<RotorStep, RotorError> {
        if !(dt.is_finite() && dt > 0.) {
            return Err(RotorError::InvalidStep);
        }
        if !control.motor_speed.is_finite()
            || [
                control.motor_torque,
                control.motor_power,
                control.brake_torque,
            ]
            .into_iter()
            .any(|v| !v.is_finite() || v < 0.)
        {
            return Err(RotorError::InvalidControl);
        }
        let rot = self.rotation();
        let gravity = DVec3::NEG_Y * f64::from(frontier_physics::GRAVITY) * self.mass;
        let gravity_torque = self.axis.dot((rot * self.center_of_mass).cross(gravity));
        let free = self.speed + dt * gravity_torque / self.inertia;
        self.loads.clear();
        for face in &self.faces {
            let Some(sample) = wind(rot * face.point) else {
                continue;
            };
            if !sample.density.is_finite() || sample.density < 0. || !sample.wind.is_finite() {
                return Err(RotorError::InvalidAirSample);
            }
            if sample.density == 0. {
                continue;
            }
            let flow = rot.conjugate() * sample.wind.as_dvec3();
            let relative = flow - self.speed * self.axis.cross(face.point);
            // An outward offset starts the ray in the exposed neighboring
            // voxel. Sheltered interior faces of a cup receive no direct wind.
            if relative.dot(face.inward) > 0. && self.sheltered(face, -relative) {
                continue;
            }
            let pressure = 0.5 * 0.77 * f64::from(sample.density) * self.cell_size.powi(2);
            self.loads
                .push((flow.dot(face.inward), face.lever, pressure));
        }
        // At the sampled pose, each face's torque decreases with speed. Solve
        // the monotone implicit equation without applying face impulses in an
        // arbitrary order or overshooting their zero-relative-speed equilibrium.
        let torque = |speed: f64| {
            self.loads
                .iter()
                .map(|&(flow, lever, pressure)| {
                    pressure * lever * (flow - speed * lever).max(0.).powi(2)
                })
                .sum::<f64>()
        };
        let initial_torque = torque(free);
        let trial = free + dt * initial_torque / self.inertia;
        if !trial.is_finite() {
            return Err(RotorError::IntegrationFailed);
        }
        let (mut lo, mut hi) = (free.min(trial), free.max(trial));
        for _ in 0..28 {
            let mid = 0.5 * lo + 0.5 * hi;
            if mid > free + dt * torque(mid) / self.inertia {
                hi = mid;
            } else {
                lo = mid;
            }
        }
        let driven = 0.5 * lo + 0.5 * hi;
        let wind_torque = (driven - free) * self.inertia / dt;

        let spring = if let Some(t) = travel {
            if !t.rest.is_finite()
                || !(0.0..TAU / 2.).contains(&t.half_angle)
                || [t.stiffness, t.damping]
                    .iter()
                    .any(|v| !v.is_finite() || *v < 0.)
            {
                return Err(RotorError::InvalidControl);
            }
            let rest = t.rest.rem_euclid(TAU);
            let x = (self.angle - rest + TAU / 2.).rem_euclid(TAU) - TAU / 2.;
            if x.abs() > t.half_angle + 1e-10 {
                return Err(RotorError::InvalidState);
            }
            Some((t, rest, x))
        } else {
            None
        };
        // With a grounded axle, the free degree of freedom has the moment
        // of inertia about that axle. Share the engine hinge motor work limit.
        let braking = control.brake_torque > 0.;
        let motor = if braking {
            hinge::Motor {
                speed: 0.,
                impulse_limit: control.brake_torque * dt,
                work_limit: 0.,
            }
        } else {
            hinge::Motor {
                speed: control.motor_speed,
                impulse_limit: control.motor_torque * dt,
                work_limit: control.motor_power * dt,
            }
        };
        let axle = Site {
            inverse_mass: 1. / self.mass,
            inverse_inertia: DMat3::IDENTITY * self.inertia.recip(),
            ..Site::FIXED
        };
        // Brake the spring-loaded momentum. A static brake must oppose
        // the preload even when the axle starts at rest. A powered motor
        // still acts before the spring under its own work budget.
        let preload = if braking {
            spring.map_or(0., |(t, _, x)| dt * t.stiffness * x)
        } else {
            0.
        };
        let drive = driven - preload / self.inertia;
        let result = hinge::solve(axle, Site::FIXED, self.axis * drive, self.axis, motor)
            .ok_or(RotorError::IntegrationFailed)?;
        let mut brake_loss = if braking {
            -result.motor_work.min(0.)
        } else {
            0.
        };
        let mut speed = result.speed;
        let mut angle = self.angle + speed * dt;
        let (mut stop_loss, mut spring_energy, mut passive_loss) = (0., 0., 0.);
        if let Some((t, rest, x)) = spring {
            // Backward Euler for a torsion spring, including the damping
            // force at the end speed. A stiff return cannot inject energy.
            let den = self.inertia + dt * (t.damping + dt * t.stiffness);
            if !den.is_finite() {
                return Err(RotorError::IntegrationFailed);
            }
            let incoming = if braking { driven } else { speed };
            let initial = self.inertia * incoming * incoming + t.stiffness * x * x;
            if preload != 0. {
                // The spring offset is already in the hinge input.
                // Snap a statically supported load to exact rest.
                speed = if (self.inertia * driven - preload).abs() <= motor.impulse_limit {
                    0.
                } else {
                    self.inertia * speed / den
                };
            } else {
                speed = (self.inertia * speed - dt * t.stiffness * x) / den;
            }
            let proposed = x + dt * speed;
            let y = proposed.clamp(-t.half_angle, t.half_angle);
            angle = rest + y;
            spring_energy = 0.5 * t.stiffness * y * y;
            if preload != 0. {
                // The virtual preload speed is not usable work. Charge
                // friction only for actual slip up to a mechanical stop.
                let slip = if y == proposed { speed } else { (y - x) / dt };
                brake_loss = (-result.motor_impulse * slip).max(0.);
            }
            passive_loss =
                (0.5 * (initial - self.inertia * speed * speed) - spring_energy - brake_loss)
                    .max(0.);
            if proposed.abs() >= t.half_angle && proposed * speed >= 0. {
                stop_loss = 0.5 * self.inertia * speed * speed;
                speed = 0.;
            }
            if !initial.is_finite() || !proposed.is_finite() || !spring_energy.is_finite() {
                return Err(RotorError::IntegrationFailed);
            }
        }
        if !angle.is_finite() {
            return Err(RotorError::IntegrationFailed);
        }
        self.restore(angle, speed)?;
        let torque = result.motor_impulse / dt;
        Ok(RotorStep {
            angle: self.angle,
            speed: self.speed,
            stop_loss,
            spring_energy,
            passive_loss,
            wind_torque,
            gravity_torque,
            motor_torque: if braking { 0. } else { torque },
            brake_torque: if braking { torque } else { 0. },
            motor_work: if braking { 0. } else { result.motor_work },
            brake_loss,
        })
    }

    fn sheltered(&self, face: &Face, upstream: DVec3) -> bool {
        let Some(d) = upstream.try_normalize() else {
            return false;
        };
        let origin = self.pivot + face.point - face.inward * self.cell_size * 0.001;
        let mut distance = f64::INFINITY;
        for axis in 0..3 {
            let speed = d[axis];
            if speed != 0. {
                let edge = self.bounds[usize::from(speed > 0.)][axis];
                distance = distance.min((edge - origin[axis]) / speed);
            }
        }
        distance > 0.
            && raycast_cells(origin.to_array(), d.to_array(), distance, |cell| {
                self.cells
                    .contains(&cell)
                    .then_some(frontier_world::Material::Wood)
            })
            .is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use frontier_world::Material;
    use glam::Vec3;

    #[test]
    fn a_voxel_paddle_rotor_spins_under_a_measured_crosswind() {
        // Equal paddles with different widths keep the mass center on the axle
        // but produce different exposed areas in crosswind.
        let mut cells = Vec::new();
        for x in -12..=12 {
            cells.push((Cell { x, y: 0, z: 0 }, Material::Wood));
        }
        for x in 9..=12 {
            for z in [-2, -1, 1, 2] {
                cells.push((Cell { x, y: 0, z }, Material::Wood));
            }
        }
        for x in -12..=-9 {
            for y in [-2, -1, 1, 2] {
                cells.push((Cell { x, y, z: 0 }, Material::Wood));
            }
        }
        let geometry = Blueprint::new(cells).unwrap();
        let mut rotor = Rotor::new(&geometry, DVec3::ZERO, DVec3::Z).unwrap();
        let still = rotor
            .step(1. / 120., RotorControl::default(), |_| None)
            .unwrap();
        assert!(still.speed.abs() < 1e-12);
        let gust = |_| {
            Some(air::Sample {
                density: 1.225,
                wind: Vec3::Y * 12.,
            })
        };
        let first = rotor
            .step(1. / 120., RotorControl::default(), gust)
            .unwrap();
        assert!(first.wind_torque > 0. && first.speed > 0.);
        for _ in 0..40 {
            rotor
                .step(1. / 120., RotorControl::default(), gust)
                .unwrap();
        }
        assert!(rotor.angle() > 0.025 && rotor.angle() < TAU / 2.);
    }

    #[test]
    fn obstructed_hinge_sweeps_between_endpoints_and_does_not_bank_motion() {
        let geometry = Blueprint::new(vec![(Cell::default(), Material::Stone)]).unwrap();
        let mut rotor = Rotor::new(&geometry, DVec3::X * 8., DVec3::Y).unwrap();
        rotor.restore(0., 10.).unwrap();
        let dt = 1. / 60.;
        let control = RotorControl {
            motor_speed: 10.,
            motor_torque: 1.,
            motor_power: 2.,
            brake_torque: 0.,
        };
        let hit = rotor
            .step_obstructed(
                dt,
                control,
                None,
                |_| None,
                |pose| (0.04..0.12).contains(&pose.to_scaled_axis().y),
            )
            .unwrap();
        assert!((hit.stop_loss - 50. * rotor.inertia()).abs() < 1e-10);
        assert_eq!((rotor.angle(), rotor.speed()), (0., 0.));
        for _ in 0..8 {
            let stall = rotor
                .step_obstructed(dt, control, None, |_| None, |_| true)
                .unwrap();
            assert_eq!(
                (stall.motor_work, stall.speed, stall.stop_loss),
                (0., 0., 0.)
            );
        }
        assert!(
            rotor
                .step_obstructed(dt, control, None, |_| None, |_| false)
                .unwrap()
                .speed
                > 0.
        );
    }

    #[test]
    fn motor_and_brake_obey_axle_work_limits() {
        let geometry = Blueprint::new(vec![(Cell::default(), Material::Stone)]).unwrap();
        let mut rotor = Rotor::new(&geometry, DVec3::ZERO, DVec3::Z).unwrap();
        let dt = 1. / 120.;
        let motor = RotorControl {
            motor_speed: 20.,
            motor_torque: 2.,
            motor_power: 0.2,
            brake_torque: 0.,
        };
        let step = rotor.step(dt, motor, |_| None).unwrap();
        assert!(step.speed > 0. && step.motor_torque <= 2. + 1e-12);
        assert!(step.motor_work <= 0.2 * dt + 1e-12);
        let brake = RotorControl {
            brake_torque: 10.,
            ..motor
        };
        let stopped = rotor.step(dt, brake, |_| None).unwrap();
        assert!(stopped.speed.abs() < 1e-10 && stopped.brake_loss > 0.);
        assert_eq!(stopped.motor_torque, 0.);
    }

    #[test]
    fn loaded_spring_holds_until_the_brake_limit_is_exceeded() {
        let geometry = Blueprint::new(vec![(Cell::default(), Material::Stone)]).unwrap();
        let mut rotor = Rotor::new(&geometry, DVec3::ZERO, DVec3::Y).unwrap();
        rotor.restore(0.5, 0.).unwrap();
        let travel = Travel {
            rest: 0.,
            half_angle: 1.,
            stiffness: 16.,
            damping: 3.,
        };
        let brake = |brake_torque| RotorControl {
            brake_torque,
            ..Default::default()
        };
        let dt = 1. / 120.;
        let held = rotor
            .step_hinge(dt, brake(110.), Some(travel), |_| None)
            .unwrap();
        assert_eq!((held.angle, held.speed), (0.5, 0.));
        assert!((held.brake_torque - 8.).abs() < 1e-10);
        assert_eq!(held.brake_loss, 0.);
        let slip = rotor
            .step_hinge(dt, brake(4.), Some(travel), |_| None)
            .unwrap();
        assert!(slip.speed < 0. && slip.brake_loss > 0.);
        assert!((slip.brake_torque - 4.).abs() < 1e-10);
        let final_energy = slip.spring_energy + 0.5 * rotor.inertia() * slip.speed.powi(2);
        assert!(
            (final_energy + slip.brake_loss + slip.passive_loss - held.spring_energy).abs() < 1e-10
        );
    }

    #[test]
    fn travel_stops_wrap_and_spring_returns_without_creating_energy() {
        let shape = Blueprint::new(vec![(Cell::default(), Material::Stone)]).unwrap();
        let mut rotor = Rotor::new(&shape, DVec3::ZERO, DVec3::Y).unwrap();
        let i = rotor.inertia();
        let t = Travel {
            rest: 0.,
            half_angle: 0.4,
            stiffness: 100. * i,
            damping: 15. * i,
        };
        rotor.restore(-0.39, -8.).unwrap();
        let mut e = 0.5 * (i * 64. + t.stiffness * 0.39f64.powi(2));
        for n in 0..180 {
            let r = rotor
                .step_hinge(1. / 60., Default::default(), Some(t), |_| None)
                .unwrap();
            if n == 0 {
                assert!(r.stop_loss > 0. && r.speed == 0.);
            }
            let next = r.spring_energy + 0.5 * i * r.speed * r.speed;
            assert!((next + r.passive_loss + r.stop_loss - e).abs() < 1e-10);
            e = next;
        }
        assert!(e < 1e-10);
    }

    #[test]
    fn invalid_input_preserves_rotor_pose() {
        let geometry = Blueprint::new(vec![(Cell::default(), Material::Stone)]).unwrap();
        assert!(matches!(
            Rotor::new(&geometry, DVec3::ZERO, DVec3::ZERO),
            Err(RotorError::InvalidGeometry)
        ));
        let mut rotor = Rotor::new(&geometry, DVec3::ZERO, DVec3::Z).unwrap();
        rotor.restore(1.4, -2.).unwrap();
        let control = RotorControl {
            motor_speed: f64::NAN,
            ..Default::default()
        };
        assert!(matches!(
            rotor.step(1., control, |_| None),
            Err(RotorError::InvalidControl)
        ));
        assert_eq!((rotor.angle(), rotor.speed()), (1.4, -2.));
    }
}
