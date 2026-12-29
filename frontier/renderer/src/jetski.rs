//! Single-rider planing hull. Forward is local +Z. The intake and the five
//! support points follow the live native ocean, including local disturbances.
use super::*;
const START: DVec3 = DVec3::new(0., 0., -5500.);
const MASS: f32 = 405.;
#[derive(Default, Clone, Copy)]
struct Drive {
    gas: bool,
    brake: bool,
    turn: f32,
    boost: bool,
    slide: bool,
    lean: f32,
}

struct Ride {
    pos: DVec3,
    v: Vec3,
    yaw: f32,
    rate: f32,
    pitch: f32,
    roll: f32,
    throttle: f32,
    boost: f32,
    boosting: bool,
    air: f32,
    best_air: f32,
    speed_peak: f32,
    distance: f64,
    jumps: u32,
    steer: f32,
}
impl Default for Ride {
    fn default() -> Self {
        Self {
            pos: START,
            v: Vec3::ZERO,
            yaw: 0.,
            rate: 0.,
            pitch: 0.,
            roll: 0.,
            throttle: 0.,
            boost: 1.,
            boosting: false,
            air: 0.,
            best_air: 0.,
            speed_peak: 0.,
            distance: 0.,
            jumps: 0,
            steer: 0.,
        }
    }
}
impl Ride {
    fn rotation(&self) -> Quat {
        Quat::from_rotation_y(self.yaw)
            * Quat::from_rotation_x(-self.pitch)
            * Quat::from_rotation_z(self.roll)
    }
    fn speed(&self) -> f32 {
        self.v.with_y(0.).length()
    }
    // Return the equal and opposite jet, drag and impact impulses.
    fn step(&mut self, dt: f32, input: Drive, wave: impl Fn(DVec3) -> f32, wind: Vec3) -> Vec3 {
        let response = |hz: f32| 1. - (-dt * hz).exp();
        let q = Quat::from_rotation_y(self.yaw);
        let bow = q * Vec3::Z;
        let side = q * Vec3::X;
        let speed = self.v.dot(bow);
        let slip = self.v.dot(side);
        let water = |offset: Vec3| wave(self.pos + offset.as_dvec3());
        let fore = water(bow * 1.12);
        let stern = water(-bow * 1.12);
        let left = water(side * 0.51);
        let right = water(-side * 0.51);
        let center = water(Vec3::ZERO);
        let stage = (fore + stern + left + right + center * 2.) / 6.;
        let rise = (fore - stern) / 2.24;
        let slope = (left - right) / 1.02;
        let plane = (speed.abs() / 12.).min(1.);
        let depth = stage + 0.125 * plane - self.pos.y as f32;
        let contact = depth > -0.18;
        let intake = contact && self.pos.y as f32 - self.pitch.sin() * 1.12 < stern + 0.28;
        let grip = if contact {
            (1. + depth * 4.).clamp(0., 1.)
        } else {
            0.
        };
        let goal = if input.brake {
            -1.
        } else {
            f32::from(input.gas)
        };
        self.throttle += (goal - self.throttle) * response(9.);
        self.steer += (input.turn - self.steer) * response(10.);
        self.boosting = input.boost && input.gas && !input.brake && intake && self.boost > 0.;
        self.boost = if self.boosting {
            (self.boost - dt / 4.).max(0.)
        } else if !input.boost {
            (self.boost + dt / 8.).min(1.)
        } else {
            self.boost
        };
        // Vector the jet with the bars. Reverse bucket brakes before backing.
        let thrust = if !intake {
            0.
        } else if self.throttle < 0. {
            self.throttle * if speed > 0. { 11. } else { 3.5 }
        } else {
            self.throttle * (if self.boosting { 15. } else { 10. }) / (1. + 0.016 * speed.max(0.))
        };
        let drag = (if speed < 0. { 0.16 } else { 0.0086 }) * speed * speed.abs()
            + speed * (0.035 + if input.slide { 0.75 } else { 0. });
        let bite = if input.slide { 0.95 } else { 5.6 };
        let steer_power = (speed.abs() * 0.085 + thrust.abs() * 0.055).min(1.);
        let target_rate = self.steer * steer_power * if input.slide { 2.45 } else { 1.43 }
            / (1. + 0.023 * speed.abs())
            * if speed < -0.6 { -1. } else { 1. };
        self.rate += (target_rate - self.rate) * response(7. * grip + 0.35);
        self.yaw += self.rate * dt;
        let bank = (-self.rate * speed * 0.023).clamp(-0.57, 0.57);
        self.roll +=
            ((slope.atan() + bank).clamp(-0.85, 0.85) - self.roll) * response(1. + 7. * grip);
        let trim =
            (rise.atan() + plane * 0.09 + input.lean * 0.16 + thrust * 0.005).clamp(-0.67, 0.67);
        self.pitch += (trim - self.pitch) * response(1.3 + 9. * grip);
        // Unilateral damped support. An uphill encounter adds lift.
        // Once clear of the surface gravity carries the craft over the crest.
        let climb = (rise * speed + slope * slip).clamp(-5., 6.);
        let lift = if contact {
            (9.81 + 115. * depth + 10. * (climb - self.v.y) + input.lean * plane * 5.)
                .clamp(0., 95.)
        } else {
            0.
        };
        if contact {
            if self.air > 0.15 {
                self.jumps += 1;
            }
            self.air = 0.;
        } else {
            self.air += dt;
            self.best_air = self.best_air.max(self.air);
        }
        let drive =
            bow * (thrust - grip * drag) - side * (slip * bite * grip + thrust * self.steer * 0.18);
        let air = (wind - self.v).with_y(0.);
        let accel = drive + Vec3::Y * (lift - 9.81) + air * air.length() * 0.00065;
        self.v += accel * dt;
        self.pos += self.v.as_dvec3() * f64::from(dt);
        self.distance += f64::from(self.speed() * dt);
        self.speed_peak = self.speed_peak.max(self.speed());
        -(drive + Vec3::Y * (lift - 9.81).max(0.)) * MASS * dt
    }
}

pub(crate) struct Jet {
    ride: Ride,
    keys: HashSet<KeyCode>,
    elapsed: f32,
    scripted: bool,
    cockpit: bool,
    hidden: bool,
    help: bool,
    orbit: f32,
    elevation: f32,
    range: f32,
    follow: f32,
    camera_timer: f32,
    reset: bool,
    restart: DVec3,
    grounded: bool,
    moving: Model,
    pose_key: Option<(i8, bool)>,
}
impl Jet {
    pub(super) fn launch_at_sea(&mut self, point: DVec3) {
        self.ride.pos = point;
        self.restart = point;
    }

    pub fn new() -> Self {
        Self {
            ride: Ride::default(),
            keys: HashSet::new(),
            elapsed: 0.,
            scripted: std::env::var("FRONTIER_JET_DEMO").as_deref() == Ok("1"),
            cockpit: false,
            hidden: false,
            help: false,
            orbit: 0.,
            elevation: 0.,
            range: 5.6,
            follow: 0.,
            camera_timer: 0.,
            reset: false,
            restart: START,
            grounded: false,
            moving: Model::default(),
            pose_key: None,
        }
    }
    pub fn key(&mut self, k: KeyCode, down: bool, repeat: bool) {
        if repeat {
            return;
        }
        if !down {
            self.keys.remove(&k);
            return;
        }
        self.keys.insert(k);
        match k {
            KeyCode::KeyC => {
                self.cockpit = !self.cockpit;
                self.orbit = 0.;
                self.elevation = 0.;
            }
            KeyCode::KeyI => self.hidden = !self.hidden,
            KeyCode::F1 => {
                self.hidden = false;
                self.help = !self.help;
            }
            KeyCode::Home => {
                self.orbit = 0.;
                self.elevation = 0.;
                self.range = 5.6;
            }
            KeyCode::KeyR => self.reset = true,
            _ => (),
        }
    }
    pub fn release(&mut self) {
        self.keys.clear();
    }
    pub fn look(&mut self, d: (f64, f64)) {
        self.orbit = (self.orbit - d.0 as f32 * 0.003).clamp(-3.14, 3.14);
        self.elevation = (self.elevation - d.1 as f32 * 0.0025)
            .clamp(-0.9, if self.cockpit { 0.75 } else { 0.25 });
        self.camera_timer = 1.1;
    }
    pub fn zoom(&mut self, amount: f32) {
        self.range = (self.range * (-0.105 * amount).exp()).clamp(3.3, 13.);
    }
    pub fn pose(&self) -> (DVec3, Quat) {
        (self.ride.pos, self.ride.rotation())
    }
    fn drive(&self) -> Drive {
        use KeyCode::*;
        let k = |key| self.keys.contains(&key);
        if self.scripted {
            let t = self.elapsed;
            return Drive {
                gas: t < 21.,
                brake: t >= 21.,
                boost: (1.5..5.5).contains(&t),
                turn: if (4.5..6.).contains(&t) {
                    -1.
                } else if (8.5..10.5).contains(&t) {
                    1.
                } else {
                    0.
                },
                slide: (9.8..10.5).contains(&t),
                lean: 0.,
            };
        }
        Drive {
            gas: k(KeyW) || k(ArrowUp),
            brake: k(KeyS) || k(ArrowDown),
            turn: f32::from(k(KeyA) || k(ArrowLeft)) - f32::from(k(KeyD) || k(ArrowRight)),
            boost: k(ShiftLeft) || k(ShiftRight),
            slide: k(Space),
            lean: f32::from(k(KeyE)) - f32::from(k(KeyQ)),
        }
    }
    pub fn advance(
        &mut self,
        world: &World,
        surface: &mut crate::voxel_waves::Surface,
        camera: &mut Camera,
        dt: f32,
        wind: impl Fn(DVec3) -> Vec3,
    ) {
        if self.reset {
            self.ride = Ride {
                pos: self.restart,
                yaw: self.ride.yaw + std::f32::consts::PI,
                ..Ride::default()
            };
            self.ride.pos.y = surface.stage(self.restart, Some(0.)).unwrap_or_default();
            self.follow = self.ride.yaw;
            self.reset = false;
            self.grounded = false;
        }
        if self.scripted {
            self.cockpit = (12.0..16.0).contains(&self.elapsed);
        }
        let input = self.drive();
        let r = &mut self.ride;
        let breeze = wind(r.pos + DVec3::Y);
        let steps = (dt * 90.).ceil().max(1.) as usize;
        let h = dt / steps as f32;
        let mut impulse = Vec3::ZERO;
        for _ in 0..steps {
            let old = r.pos;
            impulse += r.step(
                h,
                input,
                |p| surface.stage(p, Some(0.)).unwrap_or_default() as f32,
                breeze,
            );
            // Probe the leading end every substep so a fast craft cannot
            // teleport up a beach. Reverse remains available after contact.
            let probe = r.pos + r.v.with_y(0.).normalize_or_zero().as_dvec3() * 1.45;
            // Only the 24 cm draft and two-metre restart threshold
            // matter here. Avoid a full column survey every substep.
            let bottom = if world.is_highlands() && probe.y.abs() <= 2. {
                let c = frontier_world::Cell::from_meters(probe.to_array());
                (c.y.saturating_sub(5).min(-33)..=c.y).rev()
                    .find(|&y| world.blocking_material(frontier_world::Cell { y, ..c }).is_blocking())
                    .map_or(-1000., |y| (y + 1) as f32 / 16.)
            } else {
                bed(world, probe)
            };
            if bottom > r.pos.y as f32 - 0.24 {
                r.pos = old;
                r.v.x = 0.;
                r.v.z = 0.;
                self.grounded = true;
            } else if r.speed() > 0.6 {
                self.grounded = false;
            }
            if bottom < -2. && !self.grounded && r.pos.distance(self.restart) > 15. {
                self.restart = r.pos;
            }
        }
        self.elapsed += dt;
        self.camera_timer -= dt;
        if self.camera_timer <= 0. && r.speed() > 2. {
            self.orbit *= (-3. * dt).exp();
            self.elevation *= (-3. * dt).exp();
        }
        self.follow += (r.yaw - self.follow) * (1. - (-7. * dt).exp());
        let aft = r.pos - (r.rotation() * Vec3::Z * 1.47).as_dvec3();
        surface.track(world, aft, 0.);
        if impulse.length_squared() > 1e-6 {
            surface.push(world, aft, 0., impulse, 0.34);
        }
        self.camera(camera);
        if !self.cockpit {
            let focus = rider_focus(&self.ride);
            let delta = camera.position - focus;
            if let Some(hit) = frontier_world::raycast_solid(
                world,
                focus.to_array(),
                delta.normalize().to_array(),
                delta.length(),
            ) {
                camera.position = focus + delta.normalize() * (hit.distance - 0.15).max(0.2);
            }
            let sea = surface.stage(camera.position, Some(0.)).unwrap_or_default();
            camera.position.y = camera.position.y.max(sea + 0.32);
        }
    }
    pub fn camera(&self, c: &mut Camera) {
        let r = &self.ride;
        c.fov_y = (if self.cockpit { 76. } else { 64. }) + r.speed().min(40.) * 0.31;
        c.roll = r.roll * if self.cockpit { 0.55 } else { 0.12 };
        if self.cockpit {
            c.yaw = r.yaw + self.orbit;
            c.pitch = -0.15 + self.elevation + r.pitch * 0.48;
            c.position = r.pos + (r.rotation() * Vec3::new(0., 1.49, 0.01)).as_dvec3();
        } else {
            c.yaw = self.follow + self.orbit;
            c.pitch = -0.27 + self.elevation;
            c.position = rider_focus(r) - c.direction().as_dvec3() * f64::from(self.range);
        }
    }
    pub fn status(&self) -> String {
        format!(
            "Jet ski | {:.0} km/h | {:.0} m | best air {:.2} s | C camera  R recover",
            self.ride.speed() * 3.6,
            self.ride.distance,
            self.ride.best_air
        )
    }
    pub fn report(&self) -> String {
        let r = &self.ride;
        format!(
            r#"{{"seconds":{},"distance_m":{},"peak_kmh":{},"jumps":{},"best_air_s":{},"position_m":{:?},"grounded":{}}}"#,
            self.elapsed,
            r.distance,
            r.speed_peak * 3.6,
            r.jumps,
            r.best_air,
            r.pos.to_array(),
            self.grounded
        )
    }
    pub fn dash(&self) -> Dash {
        Dash {
            hidden: self.hidden,
            help: self.help,
            speed: self.ride.speed() * 3.6,
            boost: self.ride.boost,
            best: self.ride.best_air,
            air: self.ride.air,
            grounded: self.grounded,
            boosting: self.ride.boosting,
            distance: self.ride.distance,
            reverse: self.ride.throttle < -0.15,
        }
    }
}
fn rider_focus(r: &Ride) -> DVec3 {
    r.pos + DVec3::Y * 0.8 + (Quat::from_rotation_y(r.yaw) * Vec3::Z).as_dvec3() * 0.65
}

const NAVY: u32 = 0x101b31;
const RUBBER: u32 = 0x202630;
const BLUE: u32 = 0x00739e;
const CYAN: u32 = 0x00d7e4;
const LIME: u32 = 0xe1fa32;
const WHITE: u32 = 0xf6f7ee;
const METAL: u32 = 0x879eab;
const ORANGE: u32 = 0xff5023;
const VISOR: u32 = 0x16365b;

pub(super) fn hull(m: &mut Model) {
    // Native cross sections: hard chines, recessed foot wells, raised bow.
    for z in -27..=28 {
        let f = ((z as f32 + 5.) / 34.).max(0.);
        let end = (((-z) as f32 - 21.) / 8.).max(0.);
        let half = (10.7 * (1. - f.powf(2.7)).sqrt() - 2.5 * end).round() as i32;
        for x in -half..=half {
            let w = x.abs();
            let bottom = -5 + w / 3 + (7. * f.powi(3)) as i32;
            let top = 2 + (5. * f * f) as i32;
            for y in bottom..=top {
                let color = if y == top {
                    if w >= half - 1 {
                        CYAN
                    } else if z < 7 {
                        if z % 3 == 0 {
                            0x434851
                        } else {
                            RUBBER
                        }
                    } else {
                        BLUE
                    }
                } else if y == top - 1 {
                    NAVY
                } else if y <= bottom + 1 {
                    RUBBER
                } else if z > 6 - w {
                    CYAN
                } else {
                    BLUE
                };
                m.cell(x, y, z, color);
            }
            if w == half && z < 12 {
                m.cell(x, top + 1, z, LIME);
            }
            if z >= 2 && w < half - 1 {
                let hood = top + ((1. - f) * (12 - w) as f32 * 0.86).round() as i32;
                for y in top..=hood {
                    let color = if w < 2 {
                        NAVY
                    } else if w == 2 || z == 18 {
                        LIME
                    } else if w > 6 {
                        BLUE
                    } else {
                        CYAN
                    };
                    m.cell(x, y, z, color);
                }
            }
            if (-21..6).contains(&z) && w <= if z < -9 { 5 } else { 4 } {
                let h = if z < -10 {
                    10
                } else if z < -7 {
                    9
                } else {
                    8
                };
                for y in 3..=h {
                    m.cell(
                        x,
                        y,
                        z,
                        if y == h && w < 4 {
                            RUBBER
                        } else if y >= h - 1 {
                            NAVY
                        } else if y == h - 2 {
                            LIME
                        } else {
                            BLUE
                        },
                    );
                }
            }
        }
    }
    for side in [-1., 1.] {
        let p = |x: f32, y, z| Vec3::new(x * side, y, z);
        m.line(p(0.29, 0.53, -1.27), p(0.35, 0.34, -1.43), 0.045, METAL);
        m.line(p(0.31, 0.64, 0.56), p(0.47, 0.69, 0.49), 0.05, NAVY);
        m.block(p(0.38, 0.65, 0.43), p(0.54, 0.75, 0.52), BLUE);
        m.block(p(0.39, 0.66, 0.41), p(0.53, 0.74, 0.42), METAL);
        m.line(p(0.2, 0.49, 1.24), p(0.42, 0.51, 1.03), 0.036, WHITE);
        m.block(p(0.37, 0.08, -1.71), p(0.53, 0.14, -1.68), ORANGE);
    }
    m.line(
        Vec3::new(-0.35, 0.34, -1.43),
        Vec3::new(0.35, 0.34, -1.43),
        0.04,
        METAL,
    );
    m.block(
        Vec3::new(-0.2, 0.54, 0.39),
        Vec3::new(0.2, 0.75, 0.64),
        NAVY,
    );
    m.block(
        Vec3::new(-0.12, 0.68, 0.37),
        Vec3::new(0.12, 0.74, 0.39),
        CYAN,
    );
    m.line(
        Vec3::new(0., 0., -1.58),
        Vec3::new(0., 0., -1.79),
        0.14,
        METAL,
    );
    m.line(
        Vec3::new(0., 0., -1.76),
        Vec3::new(0., 0., -1.82),
        0.095,
        NAVY,
    );
}

impl Jet {
    fn lean(&self) -> i8 {
        (self.ride.steer * 6.).round() as i8
    }
    pub(in crate::frigate) fn refresh(&mut self) -> Option<&Model> {
        let key = (self.lean(), self.cockpit);
        if self.pose_key == Some(key) {
            return None;
        }
        self.pose_key = Some(key);
        let mut model = std::mem::take(&mut self.moving);
        self.rider(&mut model);
        self.moving = model;
        Some(&self.moving)
    }
    pub(super) fn rider(&self, m: &mut Model) {
        m.reset();
        let steer = self.lean() as f32 / 6.;
        let pivot = Vec3::new(0., 0.87, 0.32);
        let cross = Vec3::new(0.39, 0., -steer * 0.13);
        m.line(pivot, pivot - Vec3::Y * 0.19, 0.06, RUBBER);
        m.line(pivot - cross, pivot + cross, 0.038, METAL);
        let hip = Vec3::new(0., 0.70, -0.45);
        let shoulder = Vec3::new(steer * 0.16, 1.15, -0.18);
        if !self.cockpit {
            for i in 0..=9 {
                let p = hip.lerp(shoulder, i as f32 / 9.);
                let w = 0.17 + i as f32 * 0.006;
                let c = if i == 5 || i == 8 {
                    LIME
                } else if i == 4 || i == 1 {
                    NAVY
                } else {
                    ORANGE
                };
                m.block(
                    p - Vec3::new(w, 0.038, 0.14),
                    p + Vec3::new(w, 0.04, 0.14),
                    c,
                );
            }
            let head = shoulder + Vec3::new(0.03 * steer, 0.245, 0.1);
            m.ball(head - Vec3::Y * 0.12, 0.16, RUBBER);
            m.ball(head, 0.203, WHITE);
            m.line(head - Vec3::Z * 0.17, head + Vec3::Y * 0.16, 0.074, CYAN);
            m.block(
                head + Vec3::new(-0.17, -0.07, 0.07),
                head + Vec3::new(0.17, 0.06, 0.21),
                VISOR,
            );
            m.line(
                head + Vec3::new(-0.165, 0.04, 0.2),
                head + Vec3::new(0.165, 0.04, 0.2),
                0.028,
                LIME,
            );
        }
        for side in [-1., 1.] {
            let knee = Vec3::new(side * 0.35, 0.55, -0.029);
            let boot = Vec3::new(side * 0.38, 0.245, -0.4);
            m.line(hip + Vec3::X * side * 0.14, knee, 0.115, NAVY);
            m.line(knee, boot, 0.093, RUBBER);
            m.line(boot, boot + Vec3::Z * 0.2, 0.09, NAVY);
            let elbow = Vec3::new(side * 0.39 + 0.09 * steer, 0.92, -0.098);
            let grip = pivot + cross * side * 0.85;
            m.line(
                pivot + cross * side * 0.68,
                pivot + cross * side,
                0.054,
                NAVY,
            );
            m.line(shoulder + Vec3::X * side * 0.223, elbow, 0.09, NAVY);
            m.line(elbow, grip, 0.072, BLUE);
            m.ball(grip, 0.089, RUBBER);
            m.ball(grip - Vec3::Z * 0.094, 0.061, LIME);
        }
    }
}
pub(crate) struct Dash {
    pub hidden: bool,
    help: bool,
    speed: f32,
    boost: f32,
    best: f32,
    air: f32,
    grounded: bool,
    boosting: bool,
    distance: f64,
    reverse: bool,
}
impl Dash {
    pub fn draw(&self, ctx: &egui::Context) {
        use egui::{vec2, Align2, Color32, FontId};
        if self.hidden {
            return;
        }
        let p = ctx.layer_painter(egui::LayerId::new(
            egui::Order::Foreground,
            egui::Id::new("waterjet"),
        ));
        let base = ctx.screen_rect().left_bottom() + vec2(16., -16.);
        let panel = Color32::from_rgba_unmultiplied(5, 17, 34, 229);
        let lime = Color32::from_rgb(219, 253, 67);
        let cyan = Color32::from_rgb(58, 236, 248);
        let white = Color32::WHITE;
        let rect = |x, y, w, h, color| {
            p.rect_filled(
                egui::Rect::from_min_size(base + vec2(x, y), vec2(w, h)),
                6.,
                color,
            );
        };
        let text = |x, y, size, color, s: &str| {
            p.text(
                base + vec2(x, y),
                Align2::LEFT_CENTER,
                s,
                FontId::proportional(size),
                color,
            );
        };
        rect(0., -112., 306., 112., panel);
        text(14., -81., 35., white, &format!("{:03.0}", self.speed));
        text(81., -77., 12., cyan, "KM/H");
        let mode = if self.grounded {
            "R   RECOVER"
        } else if self.air > 0.09 {
            "AIRBORNE"
        } else if self.boosting {
            "BOOST"
        } else if self.reverse {
            "BRAKE / REV"
        } else {
            "WATERJET"
        };
        text(150., -91., 14., lime, mode);
        text(
            150.,
            -70.,
            13.,
            white,
            &format!(
                "{:.0} m    Air {:.2} s",
                self.distance,
                self.air.max(self.best)
            ),
        );
        rect(14., -51., 277., 6., Color32::from_gray(52));
        rect(
            14.,
            -51.,
            277. * self.boost,
            6.,
            if self.boosting { lime } else { cyan },
        );
        text(
            14.,
            -24.,
            13.,
            white,
            "Shift  Boost     C  Camera     F1  Help     I  Hide",
        );
        if self.help {
            rect(0., -268., 306., 148., panel);
            for (i, s) in [
                "W   Accelerate       S   Brake / reverse",
                "A / D   Steer            Space   Slide",
                "Shift   Boost          Release to recharge",
                "Q / E   Bow down / up     R   Recover",
                "Mouse   Look         Wheel   Zoom",
                "Home   Center      C   Switch camera",
            ]
            .iter()
            .enumerate()
            {
                text(14., -249. + 22. * i as f32, 13., white, s);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn compact_trace_covers_every_pose() {
        let mut m = Model::default();
        let mut j = Jet::new();
        m.reset();
        hull(&mut m);
        let check = |model: &Model| {
            assert_eq!(model.clipped, 0);
            for (i, page) in model.words[..crate::frigate::ROOT].iter().enumerate() {
                if *page != 0 {
                    assert!((11..=12).contains(&(i % 24)));
                    assert!((7..=8).contains(&(i / 24 % 40)));
                    assert!((31..=32).contains(&(i / 960)));
                }
            }
        };
        check(&m);
        for cockpit in [false, true] {
            j.cockpit = cockpit;
            for lean in -6..=6 {
                j.ride.steer = lean as f32 / 6.;
                j.rider(&mut m);
                check(&m);
            }
        }
    }

    #[test]
    fn plane_carve_brake_and_coast() {
        let mut r = Ride::default();
        let mut drive = Drive {
            gas: true,
            ..Default::default()
        };
        let run = |r: &mut Ride, d: Drive, n| {
            for _ in 0..n {
                r.step(1. / 90., d, |_| 0., Vec3::ZERO);
            }
        };
        run(&mut r, drive, 900);
        assert!(r.speed() > 24. && r.pos.z - START.z > 150. && r.air == 0.);
        drive.turn = -1.;
        run(&mut r, drive, 90);
        assert!(r.yaw < -0.4 && r.v.x < 0.);
        run(
            &mut r,
            Drive {
                brake: true,
                ..Default::default()
            },
            450,
        );
        assert!(r.v.dot(Quat::from_rotation_y(r.yaw) * Vec3::Z) < -1.);
        let mut boosted = Ride::default();
        run(
            &mut boosted,
            Drive {
                gas: true,
                boost: true,
                ..Default::default()
            },
            360,
        );
        assert!(boosted.speed() > 25. && boosted.boost < 0.01);
    }
    #[test]
    fn clear_of_water_no_thruster_and_lands() {
        let mut r = Ride {
            pos: START + DVec3::Y * 2.,
            ..Ride::default()
        };
        for _ in 0..160 {
            r.step(
                1. / 90.,
                Drive {
                    gas: true,
                    ..Default::default()
                },
                |_| 0.,
                Vec3::ZERO,
            );
            if r.air > 0. {
                assert_eq!(r.v.z, 0.)
            }
        }
        assert!(r.best_air > 0.5 && r.jumps == 1 && r.v.z > 0.);
    }
}
