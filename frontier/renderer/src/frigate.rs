//! A sailing trial. Ship coordinates are in metres about the mean waterline.
//! Solid and moving parts share an exact native grid but separate upload lifetimes.
use super::{Camera, KeyCode, World};
use glam::{DVec3, Quat, Vec3};
use std::collections::HashSet;
use std::sync::mpsc::{self, Receiver, SyncSender};

#[path = "frigate_gpu.rs"]
mod display;
#[path = "frigate_dynamics.rs"]
mod dynamics;
#[path = "frigate_hull.rs"]
mod hull;
#[path = "frigate_rig.rs"]
mod rig;
pub(super) use display::Display;
#[path="watercraft.rs"]
mod watercraft;
pub(crate) use watercraft::{Overlay, Trial};
use dynamics::Ship;

#[derive(Clone, Copy, Default)]
struct Rig {
    area: [f32; 5],
    trim: [f32; 5],
    load: [f32; 5],
    time: f32,
    wind: Vec3,
    damage: [f32; 5],
}

// 32-cell pages contain 8^3 pointers to 4^3 RGB leaf blocks. Zero is empty.
// Keep integer addresses identical to the shader, including for negative points.
const ROOT: usize = 24 * 40 * 64;
#[derive(Default)]
struct Model {
    words: Vec<u32>,
    count: usize,
    clipped: usize,
}
impl Model {
    fn reset(&mut self) {
        self.words.clear();
        self.words.resize(ROOT, 0);
        self.count = 0;
        self.clipped = 0;
    }
    #[inline]
    fn allocate(&mut self, i: usize, n: usize) -> usize {
        let p = self.words[i] as usize;
        if p != 0 {
            return p;
        }
        let p = self.words.len();
        self.words[i] = p as u32;
        self.words.resize(p + n, 0);
        p
    }
    #[inline]
    fn cell(&mut self, x: i32, y: i32, z: i32, color: u32) {
        let [x, y, z] = [(x + 384) as usize, (y + 256) as usize, (z + 1024) as usize];
        if x >= 768 || y >= 1280 || z >= 2048 {
            self.clipped += 1;
            return;
        }
        let root = (x >> 5) + 24 * ((y >> 5) + 40 * (z >> 5));
        let page = self.allocate(root, 512);
        let b = page + ((x >> 2) & 7) + 8 * ((y >> 2) & 7) + 64 * ((z >> 2) & 7);
        let brick = self.allocate(b, 64);
        let addr = brick + (x & 3) + 4 * (y & 3) + 16 * (z & 3);
        self.count += usize::from(self.words[addr] == 0);
        self.words[addr] = color | 0xff000000;
    }
    fn put(&mut self, p: Vec3, color: u32) {
        let [x, y, z] = (p * 16.).floor().as_ivec3().to_array();
        self.cell(x, y, z, color);
    }
    fn block(&mut self, a: Vec3, b: Vec3, color: u32) {
        let l = (a.min(b) * 16.).floor().as_ivec3();
        let h = (a.max(b) * 16.).ceil().as_ivec3().max(l + glam::IVec3::ONE);
        for z in l.z..h.z {
            for y in l.y..h.y {
                for x in l.x..h.x {
                    self.cell(x, y, z, color);
                }
            }
        }
    }
    fn ball(&mut self, p: Vec3, r: f32, color: u32) {
        if r <= 0.03125 {
            self.put(p, color);
            return;
        }
        let c = p * 16. - Vec3::splat(0.5);
        let d = (r * 16.).max(0.88);
        let l = (c - d).ceil().as_ivec3();
        let h = (c + d).floor().as_ivec3();
        for z in l.z..=h.z {
            for y in l.y..=h.y {
                let q = d * d - (y as f32 - c.y).powi(2) - (z as f32 - c.z).powi(2);
                if q >= 0. {
                    let w = q.sqrt();
                    for x in (c.x - w).ceil() as i32..=(c.x + w).floor() as i32 {
                        self.cell(x, y, z, color);
                    }
                }
            }
        }
    }
    fn line(&mut self, a: Vec3, b: Vec3, r: f32, color: u32) {
        let n = (a.distance(b) * 24.).ceil().max(1.) as i32;
        for i in 0..=n {
            self.ball(a.lerp(b, i as f32 / n as f32), r, color);
        }
    }
    fn moving(&mut self, rig: &Rig, rudder: f32, anchor: f32, ports: bool) {
        self.reset();
        rig::moving(self, rig);
        hull::moving(self, rudder, anchor, ports);
    }
}

struct Sailmaker {
    send: SyncSender<(Model, Rig, f32, f32, bool)>,
    done: Receiver<Model>,
    spare: Option<Model>,
    next: f32,
}
impl Sailmaker {
    fn new() -> Self {
        let (send, jobs) = mpsc::sync_channel::<(Model, Rig, f32, f32, bool)>(1);
        let (results, done) = mpsc::sync_channel(1);
        std::thread::Builder::new()
            .name("frigate-canvas".into())
            .spawn(move || {
                for (mut v, rig, rudder, anchor, ports) in jobs {
                    v.moving(&rig, rudder, anchor, ports);
                    if results.send(v).is_err() {
                        break;
                    }
                }
            })
            .expect("start sail worker");
        Self {
            send,
            done,
            spare: Some(Model::default()),
            next: 0.1,
        }
    }
}

pub(super) struct Voyage {
    ship: Ship,
    distance: f64,
    peak_heel: f32,
    peak_pitch: f32,
    peak_knots: f32,
    peak_wind: f32,
    message: Option<(&'static str, f32)>,
    maker: Sailmaker,
    camera_mode: u8,
    exterior: u8,
    looking: bool,
    horizon_lock: bool,
    zoom: f32,
    helm: bool,
    foot: Vec3,
    jump: f32,
    impulse: Vec3,
    vertical: f32,
    keys: HashSet<KeyCode>,
    bearing: f32,
    pitch: f32,
    seabed: f32,
    survey: f32,
    wake: f32,
    clock: f32,
    hidden: bool,
    help: bool,
    scripted: bool,
}

const HELM: Vec3 = Vec3::new(-0.73, 5.5, -13.48);
impl Voyage {
    fn legacy_launch(world: &World) -> DVec3 {
        let mut pos = DVec3::new(0., 0., -5500.);
        // Pick a deep-water launch with a clear turning circle.
        'sites: for j in 0..80 {
            pos.z = -5500. - j as f64 * 80.;
            for x in -2..=2 {
                for z in -2..=2 {
                    if bed(world, pos + DVec3::new(x as f64 * 27., 0., z as f64 * 27.)) > -12. {
                        continue 'sites;
                    }
                }
            }
            break;
        }
        pos
    }

    pub fn new(world: &World, launch: Option<DVec3>) -> Self {
        let pos = launch.unwrap_or_else(|| Self::legacy_launch(world));
        let camera_mode = match std::env::var("FRONTIER_SAIL_VIEW").as_deref() {
            Ok("helm") => 1,
            Ok("chase") => 2,
            Ok("bow") => 3,
            Ok("side") => 4,
            Ok("stern") => 5,
            _ => 0,
        };
        let mut v = Self {
            ship: Ship::new(pos, -0.95),
            distance: 0.,
            peak_heel: 0.,
            peak_pitch: 0.,
            peak_knots: 0.,
            peak_wind: 0.,
            message: None,
            maker: Sailmaker::new(),
            camera_mode,
            exterior: if camera_mode == 1 { 2 } else { camera_mode },
            looking: true,
            horizon_lock: false,
            zoom: 1.,
            helm: true,
            foot: HELM,
            jump: 0.,
            impulse: Vec3::ZERO,
            vertical: 0.,
            keys: HashSet::new(),
            bearing: 0.,
            pitch: 0.,
            seabed: -50.,
            survey: 0.,
            wake: 0.,
            clock: 0.,
            help: false,
            hidden: false,
            scripted: std::env::var_os("FRONTIER_SAIL_DEMO").is_some(),
        };
        if std::env::var("FRONTIER_SAIL_FULL").as_deref() == Ok("1") {
            v.ship.full_canvas();
        }
        v.view(camera_mode);
        eprintln!("USS Constitution | launch {:?} | depth {:.1} m | C camera, V helm/walk, W/S canvas, A/D wheel, Space center, F5/F9 ship save",pos,-bed(world,pos));
        v
    }
    fn view(&mut self, mode: u8) {
        if mode != 1 {
            self.exterior = mode;
        }
        self.camera_mode = mode;
        self.zoom = 1.;
        (self.bearing, self.pitch) = match mode {
            1 => (0., -0.12),
            2 => (0.27, -0.16),
            3 => (2.32, -0.12),
            4 => (1.571, -0.08),
            5 => (0.12, -0.07),
            _ => (1.02, -0.19),
        };
    }
    pub fn look(&mut self, delta: (f64, f64)) {
        if self.helm && !self.looking {
            return;
        }
        self.bearing -= delta.0 as f32 * 0.002;
        self.pitch = (self.pitch - delta.1 as f32 * 0.002)
            .clamp(-1.5, if self.camera_mode == 1 { 1.52 } else { 0.1 });
    }
    pub fn zoom(&mut self, scroll: f32) {
        if self.helm && self.camera_mode != 1 {
            self.zoom = (self.zoom * (-scroll * 0.11).exp()).clamp(0.45, 2.6);
        }
    }
    pub fn release(&mut self) {
        self.ship.release_controls();
        self.keys.clear();
    }
    fn checkpoint(&mut self, save: bool) -> std::io::Result<()> {
        let path = std::env::var_os("FRONTIER_SAIL_SAVE")
            .map(std::path::PathBuf::from)
            .unwrap_or_else(|| "output/play64/constitution.bin".into());
        if save {
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent)?;
            }
            let temp = path.with_extension(format!("{}.tmp", std::process::id()));
            std::fs::write(&temp, self.ship.save())?;
            std::fs::rename(temp, &path)?;
        } else {
            self.ship =
                Ship::load(&std::fs::read(&path)?).ok_or(std::io::ErrorKind::InvalidData)?;
            self.release();
            self.helm = true;
            self.foot = HELM;
            self.jump = 0.;
            self.vertical = 0.;
            self.wake = 0.;
            self.impulse = Vec3::ZERO;
            self.survey = 0.;
            self.maker = Sailmaker::new();
            self.maker.next = 0.;
        }
        eprintln!(
            "{} {}",
            if save { "Saved" } else { "Resumed" },
            path.display()
        );
        Ok(())
    }
    pub fn key(&mut self, key: KeyCode, down: bool, repeat: bool) {
        use KeyCode::*;
        if repeat {
            return;
        }
        if down {
            self.keys.insert(key);
        } else {
            self.keys.remove(&key);
        }
        match key {
            KeyI if down => self.hidden = !self.hidden,
            F1 if down => {
                self.hidden = false;
                self.help = !self.help;
            }
            KeyC if down && self.helm => self.view(if self.camera_mode == 1 {
                self.exterior
            } else {
                1
            }),
            Tab if down && self.helm => self.view(match self.exterior {
                0 => 2,
                2 => 3,
                3 => 4,
                4 => 5,
                _ => 0,
            }),
            KeyL if down && self.helm => {
                self.looking = !self.looking;
                if !self.looking {
                    self.view(self.camera_mode);
                }
            }
            KeyJ if down => self.horizon_lock = !self.horizon_lock,
            Home if down => self.view(self.camera_mode),
            Equal | NumpadAdd if down => self.zoom(1.),
            Minus | NumpadSubtract if down => self.zoom(-1.),
            KeyV | KeyE if down && !self.helm && self.foot.distance(HELM) < 1.65 => {
                self.release();
                self.helm = true;
                self.foot = HELM;
                self.jump = 0.;
                self.vertical = 0.;
                self.view(1);
            }
            KeyE if down && !self.helm => {
                if let Some((_, action)) = self.station() {
                    self.ship.key(action, true, false);
                    if matches!(action, Digit2 | Digit3 | Digit4) {
                        self.ship.key(KeyR, true, false);
                        self.ship.key(Digit1, true, false);
                    }
                }
            }
            KeyV if down && self.helm => {
                self.release();
                self.helm = false;
                self.view(1);
            }
            F5 | F9 if down => {
                let info = match self.checkpoint(key == F5) {
                    Ok(()) if key == F5 => "Ship saved",
                    Ok(()) => "Ship restored",
                    Err(e) => {
                        eprintln!("Ship checkpoint failed: {e}");
                        "Save unavailable"
                    }
                };
                self.message = Some((info, self.clock + 3.));
            }
            Space if down && !self.helm && self.vertical == 0. => self.vertical = 3.6,
            _ if self.helm => self.ship.key(key, down, repeat),
            _ => {}
        }
        if down {
            eprintln!("{}", self.status())
        }
    }
    pub fn report(&self) -> String {
        let s = &self.ship;
        format!(
            r#"{{"elapsed_s":{},"distance_m":{},"peak_knots":{},"peak_heel_deg":{},"peak_pitch_deg":{},"peak_apparent_mps":{},"position_m":{:?},"velocity_mps":{:?},"wind_local_mps":{:?},"exposed_fraction":{:?},"trim_rad":{:?},"pressure_pa":{:?},"damage_fraction":{:?},"flood_kg":{},"breach_m2":{},"anchor":{},"helm":{},"foot_local_m":{:?}}}"#,
            self.clock,
            self.distance,
            self.peak_knots,
            self.peak_heel,
            self.peak_pitch,
            self.peak_wind,
            s.pos.to_array(),
            s.velocity.to_array(),
            s.rig.wind.to_array(),
            s.rig.area,
            s.rig.trim,
            s.pressure,
            s.rig.damage,
            s.flood,
            s.breach,
            s.anchor,
            self.helm,
            self.foot.to_array()
        )
    }

    fn station(&self) -> Option<(&'static str, KeyCode)> {
        use KeyCode::*;
        let p = self.foot;
        if self.helm {
            return None;
        }
        if p.distance(HELM) < 1.65 {
            return Some(("Take the wheel", KeyV));
        }
        if (p.y - 3.1).abs() < 0.15 && p.x.abs() > 2.2 && p.z.abs() < 22. {
            return Some(("Toggle gunports", KeyP));
        }
        if p.y < 5.4 {
            return None;
        }
        if p.distance(Vec3::new(0., 5.5, -4.)) < 2. {
            return Some(("Work capstan", KeyH));
        }
        for (z, name, key) in [
            (15., "Reef foremast", Digit2),
            (-1., "Reef mainmast", Digit3),
            (-16., "Reef mizzen", Digit4),
        ] {
            if p.distance(Vec3::new(0., 5.5, z)) < 2. {
                return Some((name, key));
            }
        }
        None
    }

    pub fn status(&self) -> String {
        format!(
            "{} | {}",
            self.ship.status(),
            if self.helm {
                "V leave helm"
            } else if self.foot.distance(HELM) < 1.65 {
                "V take helm"
            } else {
                "On deck"
            }
        )
    }
    fn walk(&mut self, dt: f32) {
        use KeyCode::*;
        let down = |k| f32::from(self.keys.contains(&k));
        let speed = if self.keys.contains(&ShiftLeft) {
            4.8
        } else {
            2.7
        };
        let move_dir = Quat::from_rotation_y(self.bearing)
            * Vec3::new(down(KeyA) - down(KeyD), 0., down(KeyW) - down(KeyS)).normalize_or_zero();

        let drift = if self.keys.contains(&KeyG) {
            Vec3::ZERO
        } else {
            deck_slip(self.ship.rotation)
        };
        let delta = (move_dir * speed + drift) * dt;
        for step in [delta.with_z(0.), delta.with_x(0.)] {
            let p = self.foot + step;
            let surface = hull::floor(p.x, p.z, self.foot.y);
            if (surface - self.foot.y).abs() < 0.48 && !hull::blocked(p.x, p.z, self.foot.y) {
                self.foot = p.with_y(surface);
            }
        }
    }
    pub fn camera(&self, camera: &mut Camera, jump: f32) {
        let mut pitch = self.pitch;
        let mut yaw = self.ship.yaw() + self.bearing;
        camera.roll = 0.;
        if self.camera_mode == 1 {
            let pose = self.ship.rotation
                * Quat::from_rotation_y(self.bearing)
                * Quat::from_rotation_x(-pitch);
            let dir = pose * Vec3::Z;
            yaw = dir.x.atan2(dir.z);
            pitch = dir.y.clamp(-1., 1.).asin();
            let right = Vec3::new(-yaw.cos(), 0., yaw.sin());
            camera.roll = -(pose * Vec3::Y)
                .dot(right)
                .atan2((pose * Vec3::Y).dot(right.cross(dir)));
            if self.horizon_lock {
                yaw = self.ship.yaw() + self.bearing;
                pitch = self.pitch;
                camera.roll = 0.;
            }
            camera.position = self.ship.pos
                + (self.ship.rotation
                    * (self.foot + Vec3::Y * (if self.helm { 1.76 } else { 1.62 + jump })))
                .as_dvec3();
        } else {
            let (height, range): (f64, f64) = match self.camera_mode {
                2 => (11., 68.),
                5 => (6., 48.),
                _ => (25., 93.),
            };
            // Keep the orbit outside the jib boom, spanker and truck.
            // The minimum depends on which end faces the camera.
            let minimum = if self.bearing.cos() < -0.45 {
                62.
            } else if pitch < -0.55 {
                56.
            } else {
                40.
            };
            let range = (range * f64::from(self.zoom)).max(minimum);
            pitch = pitch.min(((height - 3.) / range).asin() as f32);
            let dir = Vec3::new(
                yaw.sin() * pitch.cos(),
                pitch.sin(),
                yaw.cos() * pitch.cos(),
            );
            camera.position = self.ship.pos + DVec3::Y * height - dir.as_dvec3() * range;
        }
        camera.yaw = yaw;
        camera.pitch = pitch;
    }
    pub fn advance(
        &mut self,
        world: &World,
        water: &mut crate::voxel_waves::Surface,
        camera: &mut Camera,
        dt: f32,
        wind: impl Fn(DVec3) -> Vec3,
    ) {
        if self.scripted {
            use KeyCode::*;
            for (t, k, down) in [
                (1., KeyW, true),
                (3., KeyD, true),
                (5., KeyD, false),
                (7., Space, true),
                (8., KeyR, true),
                (10., KeyC, true),
                (13., Tab, true),
                (16., KeyS, true),
                (19., KeyV, true),
                (19.1, KeyG, true),
                (19.5, KeyD, true),
                (20., KeyD, false),
                (21., KeyW, true),
                (22.2, KeyW, false),
                (23., KeyS, true),
                (24.2, KeyS, false),
                (24.6, KeyA, true),
                (25.1, KeyA, false),
                (25.3, KeyG, false),
                (25.5, KeyV, true),
                (26., KeyC, true),
                (27., Tab, true),
            ] {
                if self.clock < t && self.clock + dt >= t {
                    self.key(k, down, false);
                }
            }
        }
        self.clock += dt;
        let previous = self.ship.pos;
        self.ship.step(
            dt,
            |p| water.stage(p, Some(0.)).unwrap_or_default() as f32,
            wind,
        );
        self.survey -= dt;
        if self.survey <= 0. {
            self.seabed = -1000.;
            for z in [-22., -12., 0., 12., 22.] {
                for x in [-3., 0., 3.] {
                    let p = self.ship.pos + (self.ship.rotation * Vec3::new(x, 0., z)).as_dvec3();
                    self.seabed = self.seabed.max(bed(world, p));
                }
            }
            self.survey = 0.125;
        }
        self.ship.ground(self.seabed, dt);
        self.distance += (self.ship.pos - previous).with_y(0.).length();
        let up = self.ship.rotation.conjugate() * Vec3::Y;
        self.peak_heel = self.peak_heel.max(up.x.atan2(up.y).to_degrees().abs());
        self.peak_pitch = self
            .peak_pitch
            .max(up.z.clamp(-1., 1.).asin().to_degrees().abs());
        self.peak_knots = self
            .peak_knots
            .max(self.ship.velocity.with_y(0.).length() * 1.94384);
        self.peak_wind = self.peak_wind.max(self.ship.rig.wind.length());
        if !self.helm {
            let steps = (dt * 60.).ceil().max(1.) as i32;
            for _ in 0..steps {
                let h = dt / steps as f32;
                self.walk(h);
                self.vertical -= 9.81 * h;
                self.jump = (self.jump + self.vertical * h).max(0.);
                if self.jump == 0. {
                    self.vertical = 0.;
                }
                if self.foot.y < 5. && self.jump > 0.25 {
                    self.jump = 0.25;
                    self.vertical = self.vertical.min(0.);
                }
            }
        }
        self.camera(camera, self.jump);
        if self.camera_mode != 1 {
            // As with aircraft chase view, retract the eye at a solid bank.
            let dir = camera.direction().as_dvec3();
            let distance = (self.ship.pos - camera.position).with_y(0.).length()
                / f64::from(camera.pitch.cos()).max(0.01);
            let pivot = camera.position + dir * distance;
            if let Some(hit) =
                frontier_world::raycast_solid(world, pivot.to_array(), (-dir).to_array(), distance)
            {
                camera.position = pivot - dir * (hit.distance - 0.25).max(0.);
            }
        }
        self.wake += dt;
        self.impulse += self.ship.wake_impulse;
        if self.wake >= 0.05 {
            let stern = self.ship.pos + (self.ship.rotation * Vec3::new(0., 0., -21.)).as_dvec3();
            water.track(world, stern, 0.);
            for side in [-1., 1.] {
                let point = stern + (self.ship.rotation * Vec3::X * side * 3.).as_dvec3();
                water.push(world, point, 0., self.impulse * 0.5, 0.75);
            }
            self.wake = 0.;
            self.impulse = Vec3::ZERO;
        }
    }
}
fn bed(world: &World, p: DVec3) -> f32 {
    let c = frontier_world::Cell::from_meters(p.to_array());
    if world.is_highlands() {
        return frontier_world::highlands::bed_below(world, c, -16_000)
            .map_or(-1000., |top| top as f32 / 16.);
    }
    world
        .column(c.x, c.z)
        .terrain_column()
        .map_or(-1000., |b| b.ground_top as f32 / 16.)
}

pub(crate) struct Instruments {
    pub hidden: bool,
    pub status: [String; 5],
    pub helm: bool,
    pub wind: Vec3,
    pub trim: [f32; 5],
    pub area: [f32; 5],
    pub depth: f32,
    pub help: bool,
    hint: Option<String>,
}
impl Voyage {
    pub fn instruments(&self) -> Instruments {
        Instruments {
            hidden: self.hidden,
            status: self.ship.instruments(),
            helm: self.helm,
            wind: self.ship.rig.wind,
            trim: self.ship.rig.trim,
            area: self.ship.rig.area,
            depth: -self.seabed,
            help: self.help,
            hint: self
                .message
                .filter(|(_, until)| *until > self.clock)
                .map(|(text, _)| text.to_string())
                .or_else(|| self.station().map(|(text, _)| format!("E   {text}"))),
        }
    }
}
impl Instruments {
    pub fn draw(&self, ctx: &egui::Context) {
        use egui::{vec2, Align2, Color32, FontId, Stroke};
        if self.hidden {
            return;
        }
        let screen = ctx.screen_rect();
        let p = ctx.layer_painter(egui::LayerId::new(
            egui::Order::Foreground,
            egui::Id::new("sail instruments"),
        ));
        let ink = Color32::from_rgb(245, 237, 208);
        let gold = Color32::from_rgb(238, 183, 94);
        let blue = Color32::from_rgb(106, 216, 220);
        let panel = Color32::from_rgba_unmultiplied(7, 21, 32, 225);
        let bottom = screen.left_bottom() + vec2(16., -16.);
        let label = |x: f32, y: f32, s: &str, c: Color32| {
            p.text(
                bottom + vec2(x, y),
                Align2::LEFT_CENTER,
                s,
                FontId::proportional(13.),
                c,
            );
        };
        let lines = &self.status;
        let wide = screen.width() > 535.;
        let w = if wide { 480. } else { 282. };
        p.rect_filled(
            egui::Rect::from_min_size(bottom - vec2(0., 106.), vec2(w, 106.)),
            8.,
            panel,
        );
        let center = bottom + vec2(51., -53.);
        p.circle_stroke(center, 38., Stroke::new(1_f32, Color32::from_gray(117)));
        let d = vec2(-self.wind.x, -self.wind.z).normalized();
        if self.wind.length() > 0.05 {
            p.arrow(center - d * 42., d * 15., Stroke::new(2.5_f32, blue));
        }
        p.line_segment(
            [center + vec2(0., 22.), center - vec2(0., 24.)],
            Stroke::new(2_f32, ink),
        );
        for i in 0..3 {
            let (s, c) = self.trim[i].sin_cos();
            let arm = vec2(c, -s) * (4. + 13. * self.area[i]);
            let y = center + vec2(0., (i as f32 - 1.) * 15.);
            p.line_segment([y - arm, y + arm], Stroke::new(3_f32, gold));
        }
        label(
            104.,
            -85.,
            if self.helm {
                "USS CONSTITUTION"
            } else {
                "ON DECK"
            },
            gold,
        );
        label(104., -63., &lines[0], ink);
        label(104., -41., &lines[1], ink);
        label(104., -19., &lines[2], ink);
        if wide {
            label(262., -85., &lines[3], blue);
            label(262., -63., &format!("Depth {:.1} m", self.depth), ink);
            label(262., -41., &lines[4], ink);
            let tip = if self.helm {
                "F1 help    C view    Tab orbit    I hide"
            } else {
                "F1 controls    G brace    I hide"
            };
            label(262., -19., self.hint.as_deref().unwrap_or(tip), gold);
        }
        if self.help {
            let tips = if self.helm {
                [
                    "AT THE WHEEL",
                    "C   Helm / exterior    Tab   Cycle exterior views",
                    "Mouse   Orbit    Wheel   Zoom    Home   Center",
                    "L   Mouse lock    J   Level horizon",
                    "A / D   Port / starboard     Space   Center",
                    "W / S   Set / reduce sail      R   Reef",
                    "1 All    2 Fore    3 Main    4 Mizzen    5 Jibs    6 Spanker",
                    "Q / E   Brace yards     Z / X   Trim sheets     F   Auto",
                    "T   Tack     Y   Gybe     Repeat to cancel",
                    "H   Anchor    P   Gunports    Hold B   Pump",
                    "V   Walk    F5 / F9   Save / load ship",
                ]
            } else {
                [
                    "ON DECK",
                    "Mouse   Look     Home   Face forward",
                    "E   Use capstan, reef at mast or open ports",
                    "J   Level horizon",
                    "W A S D   Walk     Shift   Run",
                    "Space   Jump      G   Brace against heel",
                    "Return to the wheel and press V or E.",
                    "To reach the gun deck, face aft and take",
                    "the stair on the ship's starboard side.",
                    "The next flight is across the gun deck.",
                    "F5 / F9   Save / load ship",
                ]
            };
            p.rect_filled(
                egui::Rect::from_min_size(bottom - vec2(0., 376.), vec2(354., 262.)),
                8.,
                panel,
            );
            for (i, s) in tips.iter().enumerate() {
                label(
                    14.,
                    -356. + 22. * i as f32,
                    s,
                    if i == 0 { gold } else { ink },
                );
            }
        }
    }
}

// Resolve gravity into deck tangent and inward normal components.
// Down points along negative local Y on a level deck.
fn deck_slip(rotation: Quat) -> Vec3 {
    let down = rotation.conjugate() * -Vec3::Y;
    let tangent = down.with_y(0.);
    let normal = (-down.y).max(0.);
    tangent.normalize_or_zero() * (tangent.length() - 0.14 * normal).max(0.) * 4.
}

#[test]
fn level_and_small_roll_hold_footing_but_steep_decks_slide_downhill() {
    for roll in [-5_f32, 0., 5.] {
        assert_eq!(
            deck_slip(Quat::from_rotation_z(roll.to_radians())),
            Vec3::ZERO
        );
    }
    let slip = deck_slip(Quat::from_rotation_z(20_f32.to_radians()));
    assert!(slip.x < 0. && slip.y == 0. && slip.z == 0.);
}

#[test]
fn highlands_bed_ignores_a_roof_and_tracks_a_removed_bank() {
    use frontier_world::{Cell, Material};
    let mut world = World::highlands(8);
    let p = DVec3::new(0., 0., -5500.);
    let c = Cell::from_meters(p.to_array());
    let original = bed(&world, p);
    assert!(original < -1.);
    world.set(Cell { y: 90, ..c }, Material::Stone);
    assert_eq!(bed(&world, p), original);
    world.set(Cell { y: -2, ..c }, Material::Wood);
    assert_eq!(bed(&world, p), -0.0625);
    world.set(Cell { y: -2, ..c }, Material::Air);
    assert_eq!(bed(&world, p), original);
}
