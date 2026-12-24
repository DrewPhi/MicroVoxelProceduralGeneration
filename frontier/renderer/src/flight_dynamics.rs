//! Six-degree-of-freedom aircraft dynamics. SI units throughout.
//! Local flow uses body +X left, +Y up and +Z forward.
use super::airframe::*;
use crate::aircraft_damage::{self, live, ENGINES};
use crate::aircraft_model::{da62, scout, ModelKind};
use glam::{DVec3, Mat3, Quat, Vec3};
use std::sync::OnceLock;

pub(super) const STEP: f32 = crate::physics::seconds(crate::physics::VEHICLE);
pub(super) use crate::physics::GRAVITY;
pub(super) const EMPTY_MASS: f32 = 754.;
pub(super) use crate::physics::air::{density, SEA_LEVEL_DENSITY};
const SECTIONS_PER_SIDE: usize = 8;
pub(crate) const WING_SECTIONS: usize = 2 * SECTIONS_PER_SIDE;
const SECTIONS: usize = WING_SECTIONS + 8 + 4;
// Inboard left wing, outboard of the nacelle. This panel represents the
// leading-edge lift detector rather than the most deflected wing section.
const DA62_STALL_SENSOR: usize = 3;
const DA62_STALL_ON: f32 = 0.201;
const DA62_STALL_OFF: f32 = 0.181;
const DA62_FLAP_SEPARATION_SHIFT: f32 = 0.30;
const POWER: f32 = 134_000.;
const DISK_AREA: f32 = std::f32::consts::PI * 0.965 * 0.965;

#[derive(Clone, Copy)]
pub(super) struct Loading {
    pub mass: f32,
    pub center: Vec3,
    pub(super) inertia: Mat3,
    pub(super) inverse_inertia: Mat3,
}

impl Default for Loading {
    fn default() -> Self {
        Self::new(77., 77., 0., 90.)
    }
}

impl Loading {
    pub fn new(pilot: f32, passenger: f32, baggage: f32, fuel: f32) -> Self {
        let empty_center = Vec3::new(0., 0.06, 0.68);
        let loads = [
            (pilot, Vec3::new(0.30, 0.03, -0.20)),
            (passenger, Vec3::new(-0.30, 0.03, -0.20)),
            (baggage, Vec3::new(0., -0.05, -1.95)),
            (fuel * 0.5, Vec3::new(2.15, 0.89, 0.43)),
            (fuel * 0.5, Vec3::new(-2.15, 0.89, 0.43)),
        ];
        let mass = EMPTY_MASS + loads.iter().map(|(m, _)| m).sum::<f32>();
        let center = loads
            .iter()
            .fold(empty_center * EMPTY_MASS, |s, &(m, p)| s + p * m)
            / mass;
        let mut inertia = Mat3::from_diagonal(Vec3::new(1720., 2050., 990.));
        for (mass, point) in std::iter::once((EMPTY_MASS, empty_center)).chain(loads) {
            let r = point - center;
            inertia += crate::physics::point_inertia(r) * mass;
        }
        Self {
            mass,
            center,
            inertia,
            inverse_inertia: inertia.inverse(),
        }
    }

    fn diamond() -> Self {
        let mass = 1999.;
        let center = Vec3::new(0., -0.045, 0.27);
        let inertia = Mat3::from_diagonal(Vec3::new(3200., 7200., 5100.));
        Self {
            mass,
            center,
            inertia,
            inverse_inertia: inertia.inverse(),
        }
    }

    fn scout() -> Self {
        let mass = scout::LOAD_MASS;
        let center = Vec3::new(0., -0.13, 0.15);
        let inertia = Mat3::from_diagonal(Vec3::new(2760., 4830., 3030.));
        Self { mass, center, inertia, inverse_inertia: inertia.inverse() }
    }

    pub fn remove(&mut self, kind: ModelKind, removed: u64) {
        use crate::aircraft_damage::point_inertia;
        let asset = aircraft_damage::asset_for(kind);
        let mut moment = self.center * self.mass;
        let mut inertia = self.inertia + point_inertia(self.center) * self.mass;
        for (i, n) in asset
            .structure
            .iter()
            .enumerate()
            .filter(|(i, _)| live(removed, *i))
        {
            self.mass -= n.mass;
            moment -= n.center * n.mass;
            inertia -= asset.inertia[i] + point_inertia(n.center) * n.mass;
        }
        self.center = moment / self.mass;
        inertia -= point_inertia(self.center) * self.mass;
        // Retain a positive tensor if an authored empty-airframe inertia
        // estimate was lighter than the measured detached voxel parts.
        let off_diagonal = Vec3::new(0., inertia.x_axis.y, inertia.x_axis.z).abs()
            + Vec3::new(inertia.y_axis.x, 0., inertia.y_axis.z).abs()
            + Vec3::new(inertia.z_axis.x, inertia.z_axis.y, 0.).abs();
        let diagonal = Vec3::new(inertia.x_axis.x, inertia.y_axis.y, inertia.z_axis.z);
        self.inertia = inertia
            + Mat3::from_diagonal(
                (off_diagonal + Vec3::splat(self.mass * 0.10) - diagonal).max(Vec3::ZERO),
            );
        self.inverse_inertia = self.inertia.inverse();
    }

    pub fn inverse_inertia(&self) -> Mat3 {
        self.inverse_inertia
    }
}

#[derive(Default, Clone, Copy)]
pub(super) struct Deflection {
    pub roll: f32,
    pub pitch: f32,
    pub rudder: f32,
    pub flaps: f32,
    pub throttle: f32,
    pub right_throttle: f32,
    pub gear: f32,
}

pub(super) use crate::physics::Load as Forces;

#[derive(Clone, Copy)]
enum Surface {
    Wing,
    Tail,
    Fin,
}

#[derive(Clone, Copy)]
struct Section {
    surface: Surface,
    center: Vec3,
    span: Vec3,
    normal: Vec3,
    chord: f32,
    area: f32,
    incidence: f32,
    control: f32,
    flap: bool,
}

fn sections(kind: ModelKind) -> &'static [Section; SECTIONS] {
    static SECTIONS_CACHE: OnceLock<[Section; SECTIONS]> = OnceLock::new();
    static DIAMOND_SECTIONS: OnceLock<[Section; SECTIONS]> = OnceLock::new();
    static SCOUT_SECTIONS: OnceLock<[Section; SECTIONS]> = OnceLock::new();
    let twin = kind == ModelKind::Da62;
    let turboprop = kind == ModelKind::Scout;
    let cache = match kind {
        ModelKind::Skyhawk => &SECTIONS_CACHE,
        ModelKind::Da62 => &DIAMOND_SECTIONS,
        ModelKind::Sr71 => unreachable!("delta uses integrated lift"),
        ModelKind::Scout => &SCOUT_SECTIONS,
    };
    cache.get_or_init(|| {
        let mut sections = std::array::from_fn(|i| {
            if i >= WING_SECTIONS + 8 {
                let u = (i as f32 - (WING_SECTIONS + 8) as f32 + 0.5) / 4.;
                let (root, height) = if twin {
                    (da62::FIN_ROOT, da62::FIN_HEIGHT)
                } else if turboprop {
                    (scout::FIN_ROOT, scout::FIN_HEIGHT)
                } else {
                    (FIN_ROOT, FIN_HEIGHT)
                };
                let y = root + height * u;
                let (front, rear) = if twin {
                    let [front, rear, _] = da62::fin(y);
                    (front, rear)
                } else if turboprop {
                    let [front, rear, _] = scout::fin(y);
                    (front, rear)
                } else {
                    fin_section(u)
                };
                let chord = front - rear;
                return Section {
                    surface: Surface::Fin,
                    center: Vec3::new(0., y, front - 0.25 * chord),
                    span: Vec3::Y,
                    normal: -Vec3::X,
                    chord,
                    area: height / 4. * chord,
                    incidence: 0.,
                    control: if twin || turboprop {
                        0.28_f32.sqrt()
                    } else {
                        ((RUDDER_HINGE_Z - rear) / chord).clamp(0., 1.).sqrt()
                    },
                    flap: false,
                };
            }
            let wing = i < WING_SECTIONS;
            let (planform, count, index) = if wing {
                (&WING, SECTIONS_PER_SIDE, i)
            } else {
                (&TAIL, 4, i - WING_SECTIONS)
            };
            let side = if index < count { 1. } else { -1. };
            let u = ((index % count) as f32 + 0.5) / count as f32;
            let (chord, center, height, span_m, rise) = if twin {
                let [lead, chord, y] = da62::surface(!wing, u);
                let span = if wing { da62::SPAN } else { da62::TAIL_SPAN };
                let dy = da62::surface(!wing, (u + 0.025).min(1.))[2]
                    - da62::surface(!wing, (u - 0.025).max(0.))[2];
                (chord, lead - chord * 0.5, y, span, dy / 0.05)
            } else if turboprop {
                let [lead, chord, y] = scout::surface(!wing, u);
                let span = if wing { scout::SPAN } else { scout::TAIL_SPAN };
                let rise = scout::surface(!wing, 1.)[2] - scout::surface(!wing, 0.)[2];
                (chord, lead - chord * 0.5, y, span, rise)
            } else {
                let (chord, center, y) = planform.section(u);
                (chord, center, y, planform.span, planform.rise)
            };
            let rear = center - chord * 0.5;
            let span = Vec3::new(1., side * rise / span_m, 0.).normalize();
            let x = u * span_m;
            let scout_flap = wing && (0.79..4.13).contains(&x);
            Section {
                surface: if wing { Surface::Wing } else { Surface::Tail },
                center: Vec3::new(side * u * span_m, height, center + 0.25 * chord),
                span,
                normal: Vec3::Z.cross(span),
                chord,
                area: chord * span_m / count as f32,
                incidence: if wing { 0.068 - 0.045 * u * u } else { 0.014 },
                control: if twin {
                    if !wing || u * span_m < 4.55 {
                        0.22_f32.sqrt()
                    } else {
                        0.25_f32.sqrt()
                    }
                } else if turboprop {
                    if scout_flap || (wing && (4.35..6.17).contains(&x)) {
                        0.28_f32.sqrt()
                    } else if !wing && (0.16..1.79).contains(&x) {
                        0.31_f32.sqrt()
                    } else {
                        0.
                    }
                } else if (planform.control_root..CONTROL_TIP).contains(&u) {
                    ((planform.hinge - rear) / chord).clamp(0., 1.).sqrt()
                } else {
                    0.
                },
                flap: if turboprop {
                    scout_flap
                } else {
                    wing && u < if twin { 4.55 / da62::SPAN } else { FLAP_SPLIT }
                },
            }
        });
        if twin {
            let area: f32 = sections[..WING_SECTIONS].iter().map(|s| s.area).sum();
            for section in &mut sections[..WING_SECTIONS] {
                section.area *= 17.1 / area;
            }
        }
        sections
    })
}

#[path="jet_dynamics.rs"]
mod jet;
fn wrap(angle: f32) -> f32 {
    (angle + std::f32::consts::PI).rem_euclid(std::f32::consts::TAU) - std::f32::consts::PI
}

fn smooth(lo: f32, hi: f32, x: f32) -> f32 {
    let t = ((x - lo) / (hi - lo)).clamp(0., 1.);
    t * t * (3. - 2. * t)
}

#[derive(Clone, Copy, Default)]
pub(crate) struct SectionFlow {
    pub origin: Vec3,
    pub lift: Vec3,
    pub drag: Vec3,
    pub separation: f32,
    pub moment: Vec3,
}

pub(super) struct Dynamics {
    pub kind: ModelKind,
    pub engine_loads: [Forces; 2],
    pub velocity: Vec3,
    pub angular_velocity: Vec3,
    pub loading: Loading,
    pub(super) separation: [f32; SECTIONS],
    pub wing_separation: [f32; 2],
    pub wing_flex: [f32; 2],
    pub stall_warning: bool,
    pub(super) stall_sensor_aoa: f32,
    pub airspeed: f32,
    pub equivalent_airspeed: f32,
    pub alpha: f32,
    pub relative_air: Vec3,
    pub flow_samples: [SectionFlow; SECTIONS],
    pub propwash: f32,
    pub engine_wash: [f32; 2],
    pub attached: u64,
}

impl Default for Dynamics {
    fn default() -> Self {
        Self {
            kind: ModelKind::Skyhawk,
            engine_loads: [Forces::default(); 2],
            velocity: Vec3::ZERO,
            angular_velocity: Vec3::ZERO,
            loading: Loading::default(),
            separation: [0.; SECTIONS],
            wing_separation: [0.; 2],
            wing_flex: [0.; 2],
            stall_warning: false,
            stall_sensor_aoa: 0.,
            airspeed: 0.,
            equivalent_airspeed: 0.,
            alpha: 0.,
            relative_air: Vec3::ZERO,
            propwash: 0.,
            engine_wash: [0.; 2],
            attached: crate::aircraft_damage::INTACT,
            flow_samples: [SectionFlow::default(); SECTIONS],
        }
    }
}

impl Dynamics {
    pub fn for_kind(kind: ModelKind) -> Self {
        if kind == ModelKind::Skyhawk {
            return Self::default();
        }
        Self {
            kind,
            loading: if kind==ModelKind::Sr71 {jet::loading()} else if kind == ModelKind::Scout { Loading::scout() } else { Loading::diamond() },
            attached: aircraft_damage::intact(kind),
            ..Self::default()
        }
    }

    #[cfg(test)]
    pub fn aerodynamic_loads(
        &mut self,
        origin: DVec3,
        body: Mat3,
        control: Deflection,
        wind: impl Fn(DVec3) -> Vec3,
        dt: f32,
    ) -> Forces {
        self.loads_in_air(origin, body, control, wind, dt, 1., None)
    }

    pub fn loads_in_air(
        &mut self,
        origin: DVec3,
        body: Mat3,
        control: Deflection,
        wind: impl Fn(DVec3) -> Vec3,
        dt: f32,
        density_ratio: f32,
        field: Option<super::Air<'_>>,
    ) -> Forces {
        let at = |p:Vec3| origin+(body*p).as_dvec3();
        let base = density(origin.y) * density_ratio;
        let rho_at = |point:Vec3| field.map_or(base, |frame| {
            let p=at(point);
            density(p.y)*frame.ratio(p)
        });
        let rho = rho_at(self.loading.center);
        let body_from_world = body.transpose();
        let v = body_from_world * self.velocity;
        let cg = self.loading.center;
        let omega = self.angular_velocity;
        let air = v - body_from_world * wind(origin + (body * cg).as_dvec3());
        if self.kind==ModelKind::Sr71 {return jet::loads(self,air,rho,origin.y,control,dt);}
        self.relative_air = -air;
        self.airspeed = air.length();
        self.equivalent_airspeed = self.airspeed * (rho / SEA_LEVEL_DENSITY).sqrt();
        self.alpha = (-air.y).atan2(air.z);

        // Each propeller accelerates its own local stream and applies thrust at its mount.
        use crate::aircraft_damage::{section_node, GEAR_FIRST, NOSE, TAILCONE};
        let twin = self.kind == ModelKind::Da62;
        let axial = air.z.max(0.);
        let turboprop = self.kind == ModelKind::Scout;
        let area = if turboprop { std::f32::consts::PI * scout::PROP_RADIUS.powi(2) } else { DISK_AREA };
        let mut loads = Forces::default();
        let mut slips = [0.; 2];
        self.engine_loads = [Forces::default(); 2];
        for (i, throttle) in [control.throttle, control.right_throttle]
            .into_iter()
            .take(if twin { 2 } else { 1 })
            .enumerate()
        {
            let mount = if twin {
                da62::PROP.with_x(da62::ENGINE * if i == 0 { 1. } else { -1. })
            } else if turboprop {
                scout::PROP
            } else {
                Vec3::new(0., -0.06, PROP_Z)
            };
            let node = if twin { ENGINES + i } else { NOSE };
            let rho = rho_at(mount);
            let disk = 2. * rho * area;
            let local_axial = if twin || field.is_some() {
                (v + omega.cross(mount - cg)
                    - body_from_world * wind(origin + (body * mount).as_dvec3()))
                .z
                .max(0.)
            } else {
                axial
            };
            let lapse = if turboprop {
                (rho / SEA_LEVEL_DENSITY * 1.35).min(1.)
            } else if twin {
                (rho / SEA_LEVEL_DENSITY * 1.56).min(1.)
            } else {
                (rho / SEA_LEVEL_DENSITY).min(1.)
            };
            let rated_power = if turboprop { scout::POWER } else { POWER };
            let power = rated_power * throttle * lapse * f32::from(live(self.attached, node));
            // Constant-speed propellers perform better at cruise advance
            // ratios. The momentum solver accounts for induced loss separately.
            let efficiency = 0.73
                + if twin || turboprop {
                    0.072 * smooth(24., 74., local_axial)
                } else {
                    0.
                };
            let useful = power * efficiency;
            let static_vi = (useful / disk).cbrt();
            let mut slip = static_vi * (static_vi / (static_vi + local_axial).max(1.)).powi(2);
            for _ in 0..4 {
                let flow = local_axial + slip;
                let derivative = (disk * flow * (local_axial + 3. * slip)).max(1.);
                slip -= (disk * slip * flow * flow - useful) / derivative;
            }
            slips[i] = slip;
            let thrust = Vec3::Z * (disk * slip * (local_axial + slip)).max(0.);
            let torque = Vec3::NEG_Z * (power / if turboprop { scout::prop_speed(throttle) } else { 250. });
            self.engine_loads[i] = Forces {
                force: thrust,
                moment: torque,
            };
            loads.apply(thrust, mount - cg);
            loads.moment += torque;
            if (twin || turboprop) && power == 0. && live(self.attached, node) {
                // A stopped installed propeller still creates drag.
                let drag = Vec3::NEG_Z * (0.5 * rho * 0.12 * local_axial.powi(2));
                loads.apply(drag, mount - cg);
                self.engine_loads[i].force += drag;
            }
        }
        self.engine_wash = slips.map(|s| s * 1.25);
        let slip = slips[0];
        self.propwash = 1.25
            * if twin {
                (slips[0] + slips[1]) * 0.5
            } else {
                slip
            };

        // Crossflow on the body and parasite drag from the fuselage and gear.
        for (point, area, group) in [
            (
                Vec3::new(0., -0.12, 1.9),
                Vec3::new(1.04, 0.85, 0.036),
                NOSE,
            ),
            (Vec3::new(0., 0.11, -0.60), Vec3::new(2.7, 2.25, 0.062), 0),
            (
                Vec3::new(0., 0.10, -3.1),
                Vec3::new(1.45, 1.2, 0.027),
                TAILCONE,
            ),
            (
                Vec3::new(0., -0.90, 0.55),
                Vec3::new(0.35, 0.32, 0.067),
                GEAR_FIRST + 2,
            ),
        ] {
            if !live(self.attached, group) {
                continue;
            }
            let r = point - cg;
            let flow =
                v + omega.cross(r) - body_from_world * wind(origin + (body * point).as_dvec3());
            let scale = if twin && group == GEAR_FIRST + 2 {
                1. - control.gear
            } else {
                1.
            };
            loads.apply(-0.5 * rho_at(point) * area * flow.abs() * flow * scale, r);
        }

        self.wing_separation = [0.; 2];
        let stall_was_active = self.stall_warning;
        self.stall_warning = false;
        let mut stall_sensor = None;
        let mut downwash = 0.;
        let wake = smooth(0.25, 0.80, self.alpha.abs());
        for (i, &rest) in sections(self.kind).iter().enumerate() {
            if !live(self.attached, section_node(i)) {
                self.flow_samples[i] = SectionFlow {
                    origin: rest.center,
                    ..Default::default()
                };
                continue;
            }
            let mut section = rest;
            if i < WING_SECTIONS && self.wing_flex != [0.; 2] {
                // Use the same bending profile as the voxel airframe and
                // contact probes. The tilted strip changes local flow and lift.
                let (height, grade) =
                    aircraft_damage::flex_profile(self.kind, rest.center.x, self.wing_flex);
                section.center.y += height;
                section.span = (rest.span + Vec3::Y * (rest.span.x * grade)).normalize();
                section.normal = Vec3::Z.cross(section.span);
            }
            let r = section.center - cg;
            let rho = rho_at(section.center);
            let local_wind = wind(at(section.center));
            let mut flow = v + omega.cross(r) - body_from_world * local_wind;
            if twin && !matches!(section.surface, Surface::Fin) {
                let local = usize::from(section.center.x < 0.);
                let offset = (section.center.x.abs() - da62::ENGINE).abs();
                flow.z += 1.25 * slips[local] * (1. - smooth(0.35, 1.15, offset));
            }
            let (delta, slope, profile_drag, aspect_factor, pressure) = match section.surface {
                Surface::Wing => {
                    let delta = if section.flap {
                        let travel = if twin { da62::FLAP_TRAVEL } else { FLAP_TRAVEL };
                        travel * control.flaps
                    } else {
                        let travel = if twin { da62::AILERON_TRAVEL } else { AILERON_TRAVEL };
                        travel * control.roll * section.center.x.signum()
                    };
                    // The DA62's span and area give AR ~12.4. With span
                    // efficiency ~0.78, 1/(pi*AR*e) is about 0.033.
                    let induced = if twin { 0.033 } else if turboprop { 0.048 } else { 0.060 };
                    (delta, 5.45, 0.013, induced, 1.)
                }
                Surface::Tail => {
                    if !twin {
                        flow.z += 1.25 * slip;
                    }
                    flow.y += axial * downwash * (1. - wake);
                    (
                        -elevator_deflection(control.pitch),
                        4.15,
                        0.014,
                        0.11,
                        1. - 0.60 * wake,
                    )
                }
                Surface::Fin => {
                    if !twin {
                        flow.z += 0.55 * slip;
                        flow.x += 0.075 * slip;
                    }
                    (
                        -RUDDER_TRAVEL * control.rudder,
                        3.75,
                        0.015,
                        0.17,
                        1. - 0.48 * wake,
                    )
                }
            };
            let projected = flow - section.span * flow.dot(section.span);
            let speed_sq = projected.length_squared();
            if speed_sq < 0.01 {
                self.flow_samples[i] = SectionFlow {
                    origin: section.center,
                    ..Default::default()
                };
                continue;
            }
            let dir = projected / speed_sq.sqrt();
            let angle = wrap((-flow.dot(section.normal)).atan2(flow.z) + section.incidence);
            let effectiveness = if matches!(section.surface, Surface::Tail) {
                1.13
            } else {
                0.72
            };
            let camber = delta * section.control * effectiveness;
            let effective = wrap(angle + camber);
            let flap_lift = if (twin || turboprop) && section.flap {
                // Flaps raise lift and the maximum lift coefficient. Only part
                // of that camber increase shifts the separation curve.
                camber * (1. - DA62_FLAP_SEPARATION_SHIFT)
            } else {
                0.
            };
            let abs = (effective - flap_lift).abs();
            if twin && i == DA62_STALL_SENSOR {
                let leading_edge = section.center + Vec3::Z * (0.25 * section.chord);
                let sensor_flow = flow
                    + omega.cross(leading_edge - section.center)
                    + body_from_world
                        * (local_wind - wind(origin + (body * leading_edge).as_dvec3()));
                let sensor_aoa = (-sensor_flow.dot(section.normal)).atan2(sensor_flow.z)
                    + section.incidence
                    + camber * DA62_FLAP_SEPARATION_SHIFT;
                if sensor_flow.z > 0.
                    && sensor_flow.length_squared() * rho_at(leading_edge) / SEA_LEVEL_DENSITY > 64.
                {
                    stall_sensor = Some(sensor_aoa);
                }
            }
            // Fixed leading-edge slats delay separation on the fitted wing panels.
            let slat = if turboprop && matches!(section.surface, Surface::Wing)
                && (1.02..5.98).contains(&section.center.x.abs()) { 0.075 } else { 0. };
            let separation_target = smooth(0.225 + slat, 0.350 + slat, abs);
            let separation = &mut self.separation[i];
            // Relaxation scales with the chord transit time. It gives a
            // continuous stall break and delayed reattachment during recovery.
            let response = dt * speed_sq.sqrt() / (section.chord * 2.5);
            *separation += (separation_target - *separation) * (response / (1. + response));

            let (sin, cos) = effective.sin_cos();
            let attached_lift = slope * effective.clamp(-0.29, 0.29 + flap_lift + slat);
            let separated_lift = 2.04 * sin * cos;
            let lift = attached_lift + *separation * (separated_lift - attached_lift);
            let drag = profile_drag
                + aspect_factor * attached_lift * attached_lift * (1. - *separation)
                + *separation * (0.20 + 1.75 * sin * sin)
                + 0.11 * camber.abs();
            let q_area = 0.5 * rho * speed_sq * section.area * pressure;
            // Center of pressure migrates toward mid-chord as the flow separates.
            let arm = r - Vec3::Z * (0.13 * section.chord * *separation);
            let lift_force = dir.cross(section.span) * (lift * q_area);
            let drag_force = -dir * (drag * q_area);
            loads.apply(lift_force + drag_force, arm);
            let moment = if i < WING_SECTIONS {
                section.span * (q_area * section.chord * 0.020 * (1. - *separation))
            } else {
                Vec3::ZERO
            };
            self.flow_samples[i] = SectionFlow {
                origin: arm + cg,
                lift: lift_force,
                drag: drag_force,
                separation: *separation,
                moment,
            };
            if i < WING_SECTIONS {
                downwash += lift * (0.062 / WING_SECTIONS as f32);
                self.wing_separation[i / SECTIONS_PER_SIDE] +=
                    *separation / SECTIONS_PER_SIDE as f32;
                if !twin {
                    self.stall_warning |= abs > 0.216 + slat && speed_sq > 64.;
                }
                // Small nose-down moment about the aerodynamic center of a
                // cambered wing. It diminishes as the attached flow separates.
                loads.moment += moment;
            }
        }
        if twin {
            if let Some(aoa) = stall_sensor {
                self.stall_sensor_aoa += (aoa - self.stall_sensor_aoa) * dt / (0.075 + dt);
                let threshold = if stall_was_active {
                    DA62_STALL_OFF
                } else {
                    DA62_STALL_ON
                };
                self.stall_warning = self.stall_sensor_aoa >= threshold;
            } else {
                self.stall_sensor_aoa = 0.;
            }
        }
        loads
    }

    pub fn integrate(&mut self, body: Mat3, loads: Forces, dt: f32) -> Mat3 {
        self.velocity += (body * loads.force / self.loading.mass - Vec3::Y * GRAVITY) * dt;
        let omega = self.angular_velocity;
        if crate::physics::enabled() {
            let rigid = crate::physics::Rotation {
                tensor: self.loading.inertia.as_dmat3(),
                inverse: self.loading.inverse_inertia.as_dmat3(),
            };
            let (rotation, next) = rigid.driven(Quat::from_mat3(&body), omega, loads.moment, dt);
            self.angular_velocity = next;
            return Mat3::from_quat(rotation);
        }
        let angular_accel = self.loading.inverse_inertia
            * (loads.moment - omega.cross(self.loading.inertia * omega));
        let next = omega + angular_accel * dt;
        self.angular_velocity = next;
        let rotation = Quat::from_scaled_axis((omega + next) * (0.5 * dt));
        Mat3::from_quat((Quat::from_mat3(&body) * rotation).normalize())
    }
}

impl Dynamics {
    /// Resolve momentum once per split, about the old world mass centre
    /// in its translating frame. Detached pieces carry their actual spin,
    /// including chip recoil and the fragment solver's inertia floors.
    pub(super) fn balance_split(
        &mut self,
        before: Loading,
        frame: Mat3,
        origin: DVec3,
        fragments: &[crate::destruction::Fragment],
    ) {
        let axes = frame.as_dmat3();
        let center = origin + axes * before.center.as_dvec3();
        let mut linear = DVec3::ZERO;
        let mut angular = axes * (before.inertia.as_dmat3() * self.angular_velocity.as_dvec3());
        for part in fragments {
            let q = part.pose.orientation.as_dquat();
            let inertia = part.shape.inverse_inertia.as_dmat3().inverse();
            let impulse = (part.velocity - self.velocity).as_dvec3() * f64::from(part.shape.mass);
            linear -= impulse;
            angular -= (part.pose.center - center).cross(impulse)
                + q * (inertia * (q.conjugate() * part.angular.as_dvec3()));
        }
        let shift = axes * (self.loading.center - before.center).as_dvec3();
        angular -= shift.cross(linear);
        self.velocity += (linear / f64::from(self.loading.mass)).as_vec3();
        self.angular_velocity = (self.loading.inverse_inertia.as_dmat3() *
            (axes.transpose() * angular)).as_vec3();
    }
}
