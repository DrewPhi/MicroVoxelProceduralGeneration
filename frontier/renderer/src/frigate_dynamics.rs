//! Reduced-order frigate loads in SI units. The origin is the design
//! waterline amidships. The horizontal frame follows yaw, the hull also
//! rolls and pitches. No commanded velocity or course correction forces.
//! Dimensions: https://ussconstitutionmuseum.org/uss-constitution-facts/
//! Mass, inertias, coefficients and failure loads are gameplay estimates.
use super::*;
use crate::physics::{Load, GRAVITY, WATER};
use std::f32::consts::{FRAC_PI_2, PI};

const MASS: f32 = 2_200_000.;
const PLAN: [[f32; 5]; 6] = [
    [0.; 5],
    [0.08, 0.08, 0.03, 0.18, 0.18],
    [0.22, 0.22, 0.18, 0.40, 0.40],
    [0.55, 0.55, 0.40, 0.65, 0.65],
    [0.82, 0.82, 0.75, 0.90, 0.90],
    [1.; 5],
];
const NAMES: [&str; 6] = ["all", "fore", "main", "mizzen", "jibs", "spanker"];
// Canvas m² and pressure center y,z. A reefed rig loses its high sails first.
const CANVAS: [(f32, f32, f32); 5] = [
    (810., 24., 15.),
    (990., 26., -1.),
    (460., 26., -16.),
    (300., 21., 32.),
    (235., 15., -24.),
];

#[derive(Default)]
struct Held {
    left: bool,
    right: bool,
    square_left: bool,
    square_right: bool,
    sheet_left: bool,
    sheet_right: bool,
    pump: bool,
}

#[derive(Clone, Copy)]
struct Order {
    heading: f32,
    direction: f32,
    tack: bool,
}
impl Order {
    fn remaining(self, yaw: f32) -> f32 {
        // Preserve the chosen crossing even when it takes over 180 degrees.
        let d = signed(self.heading - yaw);
        if d * self.direction < -1.57 {
            d + 2. * PI * self.direction
        } else {
            d
        }
    }
}

pub(super) struct Ship {
    pub pos: DVec3,
    pub rotation: Quat,
    pub velocity: Vec3,
    pub spin: Vec3,
    pub rig: Rig,
    pub rudder: f32,
    pub anchor: f32,
    pub flood: f32,
    pub breach: f32,
    pub ports: bool,
    pub wake_impulse: Vec3,
    pub pressure: [f32; 5],
    dropping: bool,
    hook: DVec3,
    group: usize,
    setting: [u8; 5],
    auto: bool,
    held: Held,
    // Turn the wheel towards a heading. The rudder still needs way.
    course: Option<Order>,
    turn_time: f32,
}

fn approach(x: f32, goal: f32, step: f32) -> f32 {
    x + (goal - x).clamp(-step, step)
}
fn signed(angle: f32) -> f32 {
    (angle + PI).rem_euclid(2. * PI) - PI
}

impl Ship {
    pub fn new(center: DVec3, yaw: f32) -> Self {
        Self {
            pos: center,
            rotation: Quat::from_rotation_y(yaw),
            velocity: Vec3::ZERO,
            spin: Vec3::ZERO,
            rig: Rig {
                area: PLAN[3],
                trim: [0., 0., 0., FRAC_PI_2, FRAC_PI_2],
                load: [0.; 5],
                time: 0.,
                wind: Vec3::ZERO,
                damage: [0.; 5],
            },
            rudder: 0.,
            anchor: 0.,
            flood: 0.,
            breach: 0.,
            ports: false,
            wake_impulse: Vec3::ZERO,
            pressure: [0.; 5],
            dropping: false,
            hook: center,
            group: 0,
            setting: [3; 5],
            auto: true,
            held: Held::default(),
            course: None,
            turn_time: 0.,
        }
    }

    pub fn yaw(&self) -> f32 {
        let bow = self.rotation * Vec3::Z;
        bow.x.atan2(bow.z)
    }

    pub fn full_canvas(&mut self) {
        self.setting = [5; 5];
        self.rig.area = PLAN[5];
    }
    pub fn status(&self) -> String {
        format!("Constitution | {}", self.instruments().join(" | "))
    }
    pub fn instruments(&self) -> [String; 5] {
        let level = if self.group > 0 {
            self.setting[self.group - 1].to_string()
        } else if self.setting.iter().all(|&n| n == self.setting[0]) {
            self.setting[0].to_string()
        } else {
            "mixed".to_owned()
        };
        [
            format!(
                "{:.1} kn    {:03.0}°",
                self.velocity.with_y(0.).length() * 1.94384,
                (-self.yaw().to_degrees()).rem_euclid(360.)
            ),
            format!(
                "{} {}   {}",
                NAMES[self.group],
                level,
                if self.auto { "auto" } else { "manual" }
            ),
            format!(
                "Helm {:+.0}°{}{}",
                -self.rudder.to_degrees(),
                if self.course.is_some() { "  TURN" } else { "" },
                if self.anchor > 0. { "  ANCHOR" } else { "" }
            ),
            format!("Apparent wind {:.1} m/s", self.rig.wind.length()),
            format!(
                "Bilge {:.1} t{}{}",
                self.flood * 0.001,
                if self.ports { "   PORTS" } else { "" },
                if self.breach > 0. || self.rig.damage.iter().any(|&d| d > 0.) {
                    "   DAMAGE"
                } else {
                    ""
                }
            ),
        ]
    }

    pub fn release_controls(&mut self) {
        self.held = Held::default();
    }

    pub fn key(&mut self, k: KeyCode, down: bool, repeat: bool) {
        use KeyCode::*;
        if repeat {
            return;
        }
        match k {
            KeyA | KeyD => {
                if down {
                    self.course = None;
                }
                if k == KeyA {
                    self.held.left = down;
                } else {
                    self.held.right = down;
                }
            }
            KeyQ | KeyE | KeyZ | KeyX => {
                if down {
                    self.auto = false;
                }
                match k {
                    KeyQ => self.held.square_left = down,
                    KeyE => self.held.square_right = down,
                    KeyZ => self.held.sheet_left = down,
                    _ => self.held.sheet_right = down,
                }
            }
            KeyB => self.held.pump = down,
            _ if !down => (),
            KeyW | KeyS | KeyR => {
                for (i, s) in self.setting.iter_mut().enumerate() {
                    if self.group == 0 || self.group == i + 1 {
                        *s = if k == KeyW {
                            (*s + 1).min(5)
                        } else {
                            s.saturating_sub(1)
                        };
                    }
                }
            }
            Space => {
                self.rudder = 0.;
                self.course = None;
            }
            KeyH => {
                self.dropping = !self.dropping;
                if self.dropping {
                    self.hook = self.pos + self.bow().as_dvec3();
                }
            }
            KeyP => self.ports = !self.ports,
            KeyF => self.auto = !self.auto,
            KeyT | KeyY => {
                // Reflect the upwind / downwind crossing about the wind.
                // The manoeuvre can stall in irons. A second press cancels.
                if self.course.is_some() {
                    self.course = None;
                    return;
                }
                let flow = self.rotation * self.rig.wind + self.velocity;
                if flow.with_y(0.).length() < 0.5 {
                    return;
                }
                let axis = flow.x.atan2(flow.z) + if k == KeyT { PI } else { 0. };
                let delta = signed(axis - self.yaw());
                let exit = if k == KeyT { 1.14 } else { 0.81 };
                self.course = Some(Order {
                    heading: axis + delta.signum() * exit,
                    direction: delta.signum(),
                    tack: k == KeyT,
                });
                self.turn_time = 270.;
                self.auto = true;
            }
            Digit1 => self.group = 0,
            Digit2 => self.group = 1,
            Digit3 => self.group = 2,
            Digit4 => self.group = 3,
            Digit5 => self.group = 4,
            Digit6 => self.group = 5,
            _ => (),
        }
    }

    fn bow(&self) -> Vec3 {
        self.rotation * Vec3::new(0., 3., 24.)
    }

    fn sail_load(&mut self, dt: f32, wind: impl Fn(DVec3) -> Vec3, load: &mut Load) {
        let backing = self
            .course
            .filter(|o| o.tack && (0.63..2.05).contains(&o.remaining(self.yaw()).abs()));
        let rig = &mut self.rig;
        rig.time += dt;
        rig.wind = self.rotation.conjugate() * (wind(self.pos + DVec3::Y * 15.) - self.velocity);
        let square = (self.held.square_left as i8 - self.held.square_right as i8) as f32;
        let sheet = (self.held.sheet_left as i8 - self.held.sheet_right as i8) as f32;
        for (i, (area, y, z)) in CANVAS.into_iter().enumerate() {
            let fraction = PLAN[self.setting[i] as usize][i];
            let exposed = approach(rig.area[i], fraction, dt * 0.095);
            rig.area[i] = exposed;
            let arm = self.rotation * Vec3::new(0., y * (0.72 + 0.28 * exposed), z);
            let relative = wind(self.pos + arm.as_dvec3()) - self.velocity - self.spin.cross(arm);
            let local = self.rotation.conjugate() * relative;
            let angle = local.x.atan2(local.z);
            let trim = &mut rig.trim[i];
            let selected = self.group == 0 || self.group == i + 1;
            let (lo, hi, order) = if i < 3 {
                // Keep yards steady if the bow points dead into the wind.
                let target = if let Some(o) = backing {
                    // Back the fore topsails and brace after yards the
                    // other way, turning the ship through the eye of the wind.
                    if i == 0 {
                        -o.direction * 1.06
                    } else {
                        o.direction * 1.06
                    }
                } else if local.x.abs() < 0.25 && local.z < 0. {
                    *trim
                } else {
                    0.55 * angle
                };
                (
                    -1.08,
                    1.08,
                    if self.auto {
                        target
                    } else {
                        *trim + square * f32::from(selected as u8)
                    },
                )
            } else {
                let target = if let Some(o) = backing {
                    FRAC_PI_2 + o.direction * if i == 3 { 0.8 } else { -0.8 }
                } else {
                    FRAC_PI_2 - local.x.signum() * (0.48 * (PI - angle.abs())).min(1.15)
                };
                (
                    0.22,
                    PI - 0.22,
                    if self.auto {
                        target
                    } else {
                        *trim + sheet * f32::from(selected as u8)
                    },
                )
            };
            *trim = approach(
                *trim,
                order.clamp(lo, hi),
                dt * if i < 3 { 0.34 } else { 0.6 },
            );
            let n = self.rotation * Vec3::new(trim.sin(), 0., trim.cos());
            let vn = n.dot(relative);
            // Membrane pressure including a small lift term at shallow incidence.
            let pressure = 0.5 * 1.225 * vn * (0.92 * vn.abs() + 0.42 * relative.length());
            self.pressure[i] = pressure;
            rig.load[i] = approach(rig.load[i], (pressure / 42.).tanh(), dt * 3.);
            let intensity = pressure.abs() * exposed;
            // Loads are measured per original square metre of rig. Overload
            // tears away canvas, unloading the remaining structure.
            if intensity * (1. - rig.damage[i]) > 260. {
                rig.damage[i] = (1. - 215. / intensity).clamp(0., 1.);
            }
            load.apply(n * (pressure * area * exposed * (1. - rig.damage[i])), arm);
        }
    }

    fn hydro(&mut self, dt: f32, water: impl Fn(DVec3) -> f32, load: &mut Load) {
        // Quadrature across 27 waterplane patches. Each patch carries its
        // share of the design displacement plus the local immersion change.
        // Independent waves at the ports and ends produce roll and pitch.
        let widths = [0.42, 0.75, 0.91, 0.99, 1., 0.99, 0.91, 0.75, 0.42];
        let panel = 13.3 * 53.34 / 27.;
        let base = MASS / (WATER * panel * 3. * widths.iter().sum::<f32>());
        let mut ingress = 0.;
        let mut immersed = 0.;
        for (k, width) in widths.into_iter().enumerate() {
            let z = (k as f32 - 4.) * 53.34 / 9.;
            for x in [-4.25, 0., 4.25] {
                let arm = self.rotation * Vec3::new(x * width, 0., z);
                let p = self.pos + arm.as_dvec3();
                let d = water(p) - p.y as f32;
                let depth = (base + d).clamp(0., base + 5.5);
                let rise = (self.velocity + self.spin.cross(arm)).y;
                let support = WATER * panel * width * depth * (GRAVITY - 0.26 * rise).max(0.);
                load.apply(Vec3::Y * support, arm);
                immersed += depth * panel * width * WATER;
                // Pressure head at side openings extrapolated from the probes.
                if x != 0. {
                    let sill = if self.ports { 2.6 } else { 5.5 };
                    let head = d - 0.55 * arm.y - sill;
                    if head > 0. {
                        ingress += 0.6 * head.min(1.) * (2. * GRAVITY * head).sqrt();
                    }
                }
            }
        }
        ingress += self.breach * (2. * GRAVITY * 5.).sqrt() * 0.6;
        self.flood = (self.flood + dt * (WATER * ingress - if self.held.pump { 80. } else { 0. }))
            .clamp(0., MASS * 1.7);

        let before_water_drag = load.force;
        let wet = (immersed / MASS).min(1.);
        let level = Quat::from_rotation_y(self.yaw());
        let local = level.conjugate() * self.velocity;
        let speed = local.z;
        // Hull resistance and wave-making drag near hull speed.
        let resistance = (2400. + 43. * speed * speed + 1450. * (speed.abs() - 6.).max(0.).powi(2))
            * speed.abs()
            * speed;
        load.apply(level * Vec3::new(0., 0., -wet * resistance), Vec3::ZERO);
        // Cross-flow acting along the immersed keel, including yaw damping.
        for z in [-16., -6., 4., 14., 24.] {
            let arm = level * Vec3::new(0., -2.8, z);
            let drift = (level.conjugate() * (self.velocity + self.spin.cross(arm))).x;
            let side = -(32000. * drift.abs() + 12500. * speed.abs()) * drift;
            load.apply(level * Vec3::X * (wet * side), arm);
        }
        // Articulated blade. Side force reverses when making sternway.
        let arm = level * Vec3::new(0., -3., -25.);
        let blade = level * Vec3::new(self.rudder.cos(), 0., self.rudder.sin());
        let normal_speed = (self.velocity + self.spin.cross(arm)).dot(blade);
        load.apply(
            blade * (-wet * 18000. * normal_speed * (speed.abs() + normal_speed.abs())),
            arm,
        );

        self.wake_impulse += (before_water_drag - load.force).with_y(0.) * dt;
        self.anchor = approach(self.anchor, if self.dropping { 1. } else { 0. }, dt * 0.12);
        if self.anchor > 0. {
            let arm = self.bow();
            let offset = ((self.pos - self.hook).as_vec3() + arm).with_y(0.);
            let axis = offset.normalize_or_zero();
            let radial = (self.velocity + self.spin.cross(arm)).dot(axis);
            let tension = ((offset.length() - 3.) * 150000. + radial * 300000.).clamp(0., 800000.);
            load.apply(-axis * (tension * self.anchor), arm);
        }
    }

    pub fn step(&mut self, dt: f32, water: impl Fn(DVec3) -> f32, wind: impl Fn(DVec3) -> Vec3) {
        self.wake_impulse = Vec3::ZERO;
        if !(dt > 0. && dt.is_finite()) {
            return;
        }
        let steps = (dt * 60.).ceil().max(1.) as u32;
        let dt = dt / steps as f32;
        for _ in 0..steps {
            if let Some(course) = self.course {
                let delta = course.remaining(self.yaw());
                self.turn_time -= dt;
                let done = self.turn_time <= 0. || (delta.abs() < 0.08 && self.spin.y.abs() < 0.02);
                let goal = if done {
                    0.
                } else {
                    (1.4 * delta - 4. * self.spin.y).clamp(-0.56, 0.56)
                };
                self.rudder = approach(self.rudder, goal, dt * 0.46);
                if done && self.rudder == 0. {
                    self.course = None;
                }
            } else {
                let turn = (self.held.left as i8 - self.held.right as i8) as f32;
                self.rudder = (self.rudder + dt * turn * 0.46).clamp(-0.56, 0.56);
            }
            let mut load = Load::default();
            self.sail_load(dt, &wind, &mut load);
            self.hydro(dt, &water, &mut load);
            let mass = MASS + self.flood;
            load.force.y -= mass * GRAVITY;
            self.velocity += load.force * (dt / mass);
            self.pos += (self.velocity * dt).as_dvec3();
            // Principal radii of gyration include high spars and ballast.
            let q = self.rotation;
            let omega = q.conjugate() * self.spin;
            let inertia = Vec3::new(218., 196., 30.) * mass;
            let drag = Vec3::new(0.32, 0.055, 0.27);
            let tau = q.conjugate() * load.moment - omega.cross(omega * inertia);
            self.spin = q * (omega + dt * (tau / inertia - omega * drag));
            self.rotation = (Quat::from_scaled_axis(self.spin * dt) * q).normalize();
        }
    }

    pub fn ground(&mut self, seabed_y: f32, dt: f32) {
        let keel = seabed_y + 7.3125;
        if self.pos.y < keel as f64 {
            let strike = self.velocity.length_squared();
            if strike > 9. {
                self.breach = self.breach.max(((strike - 9.) * 0.003).min(0.75));
            }
            self.pos.y = keel as f64;
            self.velocity.y = self.velocity.y.max(0.);
            self.velocity *= (-2. * dt).exp();
            self.spin *= (-dt).exp();
        }
    }

    // Store actuator positions separately from crew orders so a half-set
    // topsail continues setting on reload. Never latch physical keypresses.
    pub fn save(&self) -> Vec<u8> {
        let mut out = b"FVSAIL01".to_vec();
        for value in self.pos.to_array().into_iter().chain(self.hook.to_array()) {
            out.extend(value.to_le_bytes());
        }
        for value in self
            .rotation
            .to_array()
            .into_iter()
            .chain(self.velocity.to_array())
            .chain(self.spin.to_array())
            .chain(self.rig.area)
            .chain(self.rig.trim)
            .chain(self.rig.load)
            .chain(self.rig.damage)
            .chain(self.rig.wind.to_array())
            .chain([
                self.rig.time,
                self.rudder,
                self.anchor,
                self.flood,
                self.breach,
                self.turn_time,
                self.course.map_or(0., |o| o.heading),
            ])
        {
            out.extend(value.to_le_bytes());
        }
        out.extend(self.setting);
        out.extend([
            self.group as u8,
            self.ports as u8,
            self.dropping as u8,
            self.auto as u8,
            self.course
                .map_or(0, |o| 1 + (o.direction < 0.) as u8 + 2 * o.tack as u8),
        ]);
        out.extend(check(&out).to_le_bytes());
        out
    }

    pub fn load(data: &[u8]) -> Option<Self> {
        let (body, tag) = data.split_at_checked(data.len().checked_sub(4)?)?;
        if check(body) != u32::from_le_bytes(tag.try_into().ok()?) {
            return None;
        }
        let mut input = body.strip_prefix(b"FVSAIL01")?;
        let mut p = [0.; 6];
        for n in &mut p {
            *n = f64::from_le_bytes({
                let (chunk, rest) = input.split_first_chunk::<8>()?;
                input = rest;
                *chunk
            });
            if !n.is_finite() || n.abs() > 1e10 {
                return None;
            }
        }
        let mut v = [0.; 40];
        for n in &mut v {
            *n = f32::from_le_bytes({
                let (chunk, rest) = input.split_first_chunk::<4>()?;
                input = rest;
                *chunk
            });
            if !n.is_finite() {
                return None;
            }
        }
        let mut s = Self::new(DVec3::from_slice(&p), 0.);
        s.hook = DVec3::from_slice(&p[3..]);
        s.rotation = Quat::from_slice(&v);
        s.velocity = Vec3::from_slice(&v[4..]);
        s.spin = Vec3::from_slice(&v[7..]);
        s.rig.area.copy_from_slice(&v[10..15]);
        s.rig.trim.copy_from_slice(&v[15..20]);
        s.rig.load.copy_from_slice(&v[20..25]);
        s.rig.damage.copy_from_slice(&v[25..30]);
        s.rig.wind = Vec3::from_slice(&v[30..]);
        s.rig.time = v[33];
        s.rudder = v[34];
        s.anchor = v[35];
        s.flood = v[36];
        s.breach = v[37];
        s.turn_time = v[38];
        s.setting = {
            let (chunk, rest) = input.split_first_chunk::<5>()?;
            input = rest;
            *chunk
        };
        if input.len() != 5
            || input[0] > 5
            || input[1..4].iter().any(|&b| b > 1)
            || input[4] > 4
            || s.setting.iter().any(|&n| n > 5)
            || !s.rotation.is_normalized()
            || s.velocity.length() > 500.
            || s.spin.length() > 20.
            || s.rig
                .area
                .iter()
                .chain(s.rig.damage.iter())
                .any(|n| !(0.0..=1.).contains(n))
            || s.rig.trim.iter().any(|n| n.abs() > PI)
            || s.rig.load.iter().any(|n| n.abs() > 1.)
            || s.rig.time < 0.
            || s.rudder.abs() > 0.56
            || !(0.0..=1.).contains(&s.anchor)
            || !(0.0..=MASS * 1.7).contains(&s.flood)
            || !(0.0..=0.75).contains(&s.breach)
        {
            return None;
        }
        s.group = input[0] as usize;
        s.ports = input[1] != 0;
        s.dropping = input[2] != 0;
        s.auto = input[3] != 0;
        s.course = (input[4] != 0).then_some(Order {
            heading: v[39],
            direction: if input[4] % 2 == 1 { 1. } else { -1. },
            tack: input[4] > 2,
        });
        Some(s)
    }
}

fn check(data: &[u8]) -> u32 {
    data.iter().fold(0x811c9dc5, |n, &b| {
        (n ^ u32::from(b)).wrapping_mul(16777619)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    fn advance(s: &mut Ship, n: usize, flow: Vec3) {
        for _ in 0..n {
            s.step(1. / 60., |_| 0., |_| flow);
        }
    }
    #[test]
    fn rest_and_broad_reach() {
        let mut s = Ship::new(DVec3::ZERO, 0.);
        advance(&mut s, 600, Vec3::ZERO);
        assert!(s.velocity.length() < 0.001);
        let wind = Vec3::new(11., 0., 5.);
        advance(&mut s, 1800, wind);
        eprintln!("30 seconds: {} position {:?}", s.status(), s.pos);
        assert!(s.pos.z > 10. && s.velocity.z > 0.5);
        assert!((s.rotation * Vec3::Y).y > 0.8);
        assert!(s.flood == 0.);
        s.key(KeyCode::KeyD, true, false);
        advance(&mut s, 720, wind);
        assert!(s.rudder < -0.5 && s.spin.y < 0.);
    }
    #[test]
    fn helm_orders_cross_opposite_sides_of_the_wind() {
        let wind = Vec3::new(15., 0., 6.75);
        let mut s = Ship::new(DVec3::ZERO, 0.);
        advance(&mut s, 4800, wind);
        let mut g = Ship::load(&s.save()).unwrap();
        s.key(KeyCode::KeyT, true, false);
        g.key(KeyCode::KeyY, true, false);
        s = Ship::load(&s.save()).unwrap();
        advance(&mut s, 10800, wind);
        advance(&mut g, 10800, wind);
        let axis = wind.x.atan2(wind.z);
        assert!(s.yaw() < axis - PI && g.yaw() > axis);
    }
    #[test]
    fn selective_reef_flood_damage_and_restore() {
        let mut s = Ship::new(DVec3::ZERO, 0.);
        s.key(KeyCode::Digit2, true, false);
        s.key(KeyCode::KeyR, true, false);
        s.velocity = Vec3::Z * 5.;
        s.ground(-5., 1. / 60.);
        let wind = Vec3::new(6., 0., 5.);
        advance(&mut s, 45, wind);
        assert!(s.rig.area[0] < s.rig.area[1] && s.flood > 0.);
        let mut bytes = s.save();
        let mut t = Ship::load(&bytes).unwrap();
        advance(&mut s, 180, wind);
        advance(&mut t, 180, wind);
        assert_eq!(s.save(), t.save());
        bytes[64] ^= 1;
        assert!(Ship::load(&bytes).is_none());
        assert!(Ship::load(&bytes[..10]).is_none());
    }
}
