//! Diagnostic-only 30 Hz game input. Never deserialize OS key codes or
//! dispatch filesystem, editor or menu shortcuts from a recording.
use super::*;
use crate::spillway::checkpoint::fingerprint;
use std::{
    fs::File,
    io::{BufRead, BufReader, Read, Seek, SeekFrom, Write},
};

const MAGIC: &[u8; 8] = b"FVINPUT3";
const LEGACY: &[u8; 8] = b"FVINPUT2";
const OLD_FIELDS: usize = 6;
const RESET: u8 = 6;
const LIMIT: usize = 65535;
const KEYS: &[KeyCode] = {
    use KeyCode::*;
    &[
        KeyA,
        KeyB,
        KeyC,
        KeyD,
        KeyE,
        KeyF,
        KeyG,
        KeyH,
        KeyI,
        KeyJ,
        KeyK,
        KeyL,
        KeyM,
        KeyN,
        KeyO,
        KeyP,
        KeyQ,
        KeyR,
        KeyS,
        KeyU,
        KeyV,
        KeyW,
        KeyX,
        KeyY,
        KeyZ,
        Digit1,
        Digit2,
        Digit3,
        Digit4,
        Digit5,
        Digit6,
        Digit7,
        Digit8,
        Space,
        ShiftLeft,
        ShiftRight,
        ControlLeft,
        ControlRight,
        BracketLeft,
        BracketRight,
        F7,
        F8,
        F10,
        ArrowUp,
        ArrowDown,
        ArrowLeft,
        ArrowRight,
        PageUp,
        PageDown,
        // Append only. Tape keys are stable indices, not OS scan codes.
        F6,
        F1,
        F2,
        F3,
    ]
};
// These are instantaneous build actions. Keep KEYS and therefore the
// recorded held-key fingerprint byte-for-byte compatible with FVINPUT3.
const BUILD_KEYS: &[KeyCode] = &[
    KeyCode::Digit0,
    KeyCode::Backspace,
    KeyCode::Minus,
    KeyCode::Equal,
    KeyCode::Digit9,
    KeyCode::Comma,
    KeyCode::Period,
];

fn tape_keys() -> impl Iterator<Item = KeyCode> {
    KEYS.iter().chain(BUILD_KEYS).copied()
}

const FIELDS: [&str; 11] = [
    "camera/seat",
    "vessel",
    "terrain",
    "mining and debris",
    "aircraft",
    "water counts",
    "held controls and clock",
    "walking position and velocity",
    "weather epoch and wind",
    "native wake heights",
    "falling water cells",
];
enum Mode {
    Record(File),
    Play(BufReader<File>),
    Mixed(Mixed),
}
pub(super) struct Trace {
    mode: Mode,
    base: Instant,
    tick: u64,
    length: u64,
    data: Vec<u8>,
    expected: [u64; FIELDS.len()],
    legacy: bool,
    pub done: bool,
}
impl Trace {
    pub fn open(locked: bool) -> Result<Option<Self>> {
        let mut length = 0;
        let mut legacy = false;
        let mode = match (
            std::env::var_os("FRONTIER_TRACE_RECORD"),
            std::env::var_os("FRONTIER_TRACE_PLAY"),
            std::env::var_os("FRONTIER_MIXED_CYCLES"),
        ) {
            (None, None, None) => return Ok(None),
            _ if locked || !shared_world::enabled() => {
                return Err("input traces require interactive shared play".into())
            }
            (None, None, Some(count)) => {
                let count = count
                    .to_str()
                    .ok_or("invalid mixed cycle count")?
                    .parse::<u32>()?;
                let save = std::env::var_os("FRONTIER_WORLD_SAVE").ok_or("missing mixed save")?;
                if count == 0 || std::path::Path::new(&save).try_exists()? {
                    return Err(
                        "mixed replay requires a positive cycle count and a fresh slot".into(),
                    );
                }
                let continuous = std::env::var("FRONTIER_MIXED_CONTINUOUS").as_deref() == Ok("1");
                if continuous && count != 1 {
                    return Err("continuous route requires one fresh lap".into());
                }
                length = if continuous { 1800 } else { u64::from(count) * MIXED_PERIOD };
                Mode::Mixed(Mixed { continuous, ..Default::default() })
            }
            (Some(path), None, None) => {
                let mut f = File::create_new(path)?;
                f.write_all(MAGIC)?;
                f.write_all(&[0; 8])?;
                Mode::Record(f)
            }
            (None, Some(path), None) => {
                let mut f = BufReader::new(File::open(path)?);
                let mut magic = [0; 8];
                f.read_exact(&mut magic)?;
                legacy = &magic == LEGACY;
                if !legacy && &magic != MAGIC {
                    return Err("unsupported input trace".into());
                }
                let mut bytes = [0; 8];
                f.read_exact(&mut bytes)?;
                length = u64::from_le_bytes(bytes);
                if length == 0 {
                    return Err("incomplete input trace".into());
                }
                Mode::Play(f)
            }
            _ => return Err("choose recording, playback or mixed replay".into()),
        };
        Ok(Some(Self {
            mode,
            base: Instant::now(),
            tick: 0,
            length,
            data: vec![],
            expected: [0; FIELDS.len()],
            legacy,
            done: false,
        }))
    }
    pub(super) fn close(&mut self) -> Result<()> {
        match &mut self.mode {
            Mode::Record(f) if self.tick > 0 => {
                f.seek(SeekFrom::Start(MAGIC.len() as u64))?;
                f.write_all(&self.tick.to_le_bytes())?;
                f.sync_all()?;
            }
            Mode::Record(_) => return Err("no input ticks to save".into()),
            Mode::Play(_) | Mode::Mixed(_) if !self.done => {
                return Err("playback interrupted".into())
            }
            Mode::Play(_) | Mode::Mixed(_) => (),
        }
        Ok(())
    }
    fn recording(&self) -> bool {
        matches!(self.mode, Mode::Record(_))
    }
    fn push(&mut self, op: u8) {
        // Keep a single extra byte on overflow. Never drop events silently.
        if self.data.len() <= LIMIT {
            self.data.push(op);
        }
    }
    pub fn motion(&mut self, d: (f64, f64)) {
        if self.recording() && self.data.len() <= LIMIT {
            self.data.push(1);
            self.data.extend(d.0.to_le_bytes());
            self.data.extend(d.1.to_le_bytes());
        }
    }
    fn begin(&mut self, grabbed: bool) -> Result<Option<(bool, Vec<u8>)>> {
        if let Mode::Mixed(scenario) = &mut self.mode {
            return Ok(Some((true, scenario.input(self.tick))));
        }
        if let Mode::Play(reader) = &mut self.mode {
            if self.tick == self.length {
                if !reader.fill_buf()?.is_empty() {
                    return Err("trailing input trace bytes".into());
                }
                self.done = true;
                eprintln!("Verified {} shared input ticks", self.tick);
                return Ok(None);
            }
            let fields = if self.legacy {
                OLD_FIELDS
            } else {
                FIELDS.len()
            };
            let grabbed = read_record(
                reader,
                self.tick,
                self.legacy,
                &mut self.data,
                &mut self.expected[..fields],
            )?;
            return Ok(Some((grabbed, std::mem::take(&mut self.data))));
        }
        let Mode::Record(writer) = &mut self.mode else {
            unreachable!()
        };
        if self.data.len() > LIMIT {
            return Err(format!("trace tick {} input exceeds {LIMIT} bytes", self.tick).into());
        }
        writer.write_all(&[grabbed as u8])?;
        writer.write_all(&u16::try_from(self.data.len())?.to_le_bytes())?;
        writer.write_all(&self.data)?;
        writer.write_all(&input_hash(self.tick, grabbed as u8, &self.data).to_le_bytes())?;
        Ok(Some((grabbed, std::mem::take(&mut self.data))))
    }
    fn finish(&mut self, hashes: [u64; FIELDS.len()]) -> Result<()> {
        match &mut self.mode {
            Mode::Record(writer) => {
                for h in hashes {
                    writer.write_all(&h.to_le_bytes())?
                }
            }
            Mode::Mixed(_) => unreachable!("mixed replay uses activity checks"),
            Mode::Play(_) => {
                let fields = if self.legacy {
                    OLD_FIELDS
                } else {
                    FIELDS.len()
                };
                for (i, h) in hashes[..fields].iter().enumerate() {
                    if *h != self.expected[i] {
                        return Err(format!(
                            "trace tick {} {} mismatch: expected {:016x}, got {h:016x}",
                            self.tick, FIELDS[i], self.expected[i]
                        )
                        .into());
                    }
                }
            }
        }
        self.tick += 1;
        Ok(())
    }
}
fn read_record(
    reader: &mut impl Read,
    tick: u64,
    legacy: bool,
    data: &mut Vec<u8>,
    expected: &mut [u64],
) -> Result<bool> {
    let mut header = [0; 3];
    reader.read_exact(&mut header)?;
    if header[0] > 1 {
        return Err("invalid grab state".into());
    }
    data.resize(u16::from_le_bytes([header[1], header[2]]) as usize, 0);
    reader.read_exact(data)?;

    if !legacy {
        let mut bytes = [0; 8];
        reader.read_exact(&mut bytes)?;
        if input_hash(tick, header[0], data) != u64::from_le_bytes(bytes) {
            return Err(format!("trace tick {} damaged input record", tick).into());
        }
    }
    for hash in expected {
        let mut word = [0; 8];
        reader.read_exact(&mut word)?;
        *hash = u64::from_le_bytes(word);
    }
    Ok(header[0] != 0)
}

// Diagnose changed, misplaced or damaged event packets before dispatch.
fn input_hash(tick: u64, grabbed: u8, input: &[u8]) -> u64 {
    let mut header = [0; 17];
    header[..8].copy_from_slice(&tick.to_le_bytes());
    header[8] = grabbed;
    header[9..].copy_from_slice(&fingerprint(input).to_le_bytes());
    fingerprint(&header)
}

impl Viewer {
    pub(super) fn input_now(&self) -> Instant {
        self.control_trace.as_ref().map_or_else(Instant::now, |t| {
            t.base + std::time::Duration::from_secs_f64(t.tick as f64 / 30.)
        })
    }
    pub(super) fn trace_event(&mut self, event: &WindowEvent, el: &ActiveEventLoop) -> bool {
        let t = self.control_trace.as_mut().unwrap();
        match event {
            WindowEvent::KeyboardInput { event, .. } => {
                if let PhysicalKey::Code(key) = event.physical_key {
                    if key == KeyCode::Escape && event.state == ElementState::Pressed {
                        el.exit();
                    } else if t.recording() && self.grabbed
                        && (!event.repeat || matches!(key, KeyCode::Minus | KeyCode::Equal))
                    {
                        if let Some(i) = tape_keys().position(|k| k == key) {
                            t.push(8 + 2 * i as u8 + (event.state == ElementState::Pressed) as u8)
                        }
                    }
                }
            }
            WindowEvent::Focused(false) => {
                if t.recording() {
                    // Regaining capture before the next frame would hide
                    // the cancellation if only the final flag were stored.
                    t.data.clear();
                    t.push(RESET);
                    self.keys.clear();
                    self.grab(false);
                }
            }
            WindowEvent::MouseInput { button, state, .. } => {
                if t.recording() {
                    let down = *state == ElementState::Pressed;
                    if !self.grabbed {
                        if down {
                            self.grab(true)
                        }
                    } else {
                        match button {
                            MouseButton::Left => t.push(2 + down as u8),
                            MouseButton::Middle => t.push(4 + down as u8),
                            _ => (),
                        }
                    }
                }
            }
            WindowEvent::MouseWheel { .. } | WindowEvent::CursorMoved { .. } => (),
            _ => return false,
        }
        true
    }
    pub(super) fn begin_trace_tick(&mut self) -> Result<bool> {
        let Some((grabbed, bytes)) = self.control_trace.as_mut().unwrap().begin(self.grabbed)?
        else {
            return Ok(false);
        };
        if self.grabbed && !grabbed {
            self.keys.clear();
            self.grab(false)
        }
        self.grabbed = grabbed;
        if self.measure_scene && !bytes.is_empty() { self.input_wait.dispatch(); }
        let mut input = &bytes[..];
        while let Some((&op, rest)) = input.split_first() {
            input = rest;
            let down = op & 1 != 0;
            match op {
                1 => {
                    let mut read = || -> Result<f64> {
                        let mut word = [0; 8];
                        input.read_exact(&mut word)?;
                        let v = f64::from_le_bytes(word);
                        if !v.is_finite() || v.abs() > 1e7 {
                            return Err("invalid look delta".into());
                        }
                        Ok(v)
                    };
                    self.look_by((read()?, read()?));
                }
                2..=5 => {
                    if self.can_mine() || op == 4 {
                        let now = self.input_now();
                        if let Some(m) = self.game.mining.as_mut().filter(|m| m.accepts_input) {
                            match op {
                                2 => {
                                    let reach = shared_world::Reach::near(
                                        self.game.camera.position, self.game.rowing.as_ref(), self.game.parked_aircraft.as_ref(),
                                    );
                                    m.release_near(&mut self.game.world, self.game.camera, now, &reach);
                                }
                                3 => m.press(now),
                                _ => m.repeat(down),
                            }
                        }
                    }
                }
                RESET if !self.control_trace.as_ref().unwrap().legacy => {
                    self.keys.clear();
                    self.throw_started = None;
                    self.game.player_edit.cancel();
                    if let Some(m) = &mut self.game.mining {
                        m.cancel();
                    }
                    if let Some(plane) = &mut self.game.aircraft {
                        plane.set_cockpit_control(None);
                        plane.set_looking(false);
                    }
                }
                8.. => {
                    let key = tape_keys()
                        .nth(((op - 8) / 2) as usize)
                        .ok_or("invalid recorded key")?;
                    if (key == KeyCode::F6 || BUILD_KEYS.contains(&key))
                        && self.control_trace.as_ref().unwrap().legacy
                    {
                        return Err("invalid legacy input key".into());
                    }
                    self.play_key(
                        key,
                        if down {
                            ElementState::Pressed
                        } else {
                            ElementState::Released
                        },
                        false,
                    );
                }
                _ => return Err("unknown trace event".into()),
            }
        }
        Ok(true)
    }
    pub(super) fn finish_trace_tick(&mut self) -> Result<()> {
        let water = self.game.play_water.as_mut().ok_or("missing trace water")?;
        water.finish_local(&mut self.game.world)?;
        water.motion.finish_replay_patch(&self.game.world);
        let trace = self.control_trace.as_mut().unwrap();
        if let Mode::Mixed(scenario) = &mut trace.mode {
            // Keep the same publication boundaries without serializing a
            // whole game state per presentation in a throughput run.
            let (boat, _) = self.game.rowing.as_ref().ok_or("missing mixed boat")?;
            let mining = self.game.mining.as_ref().ok_or("missing mixed tool")?;
            scenario.check(
                trace.tick,
                &self.game.world,
                self.game.parked_aircraft.as_ref(),
                boat,
                mining,
                self.game.aircraft.as_ref(),
                self.game.camera,
                self.game.walking.wet_fraction(),
                self.visual_settings.walking,
            )?;
            trace.tick += 1;
            trace.done = trace.tick == trace.length;
            return Ok(());
        }
        let mut counts = vec![];
        for n in water.voxels.spillway_counts() {
            counts.extend(n.to_le_bytes())
        }
        let mut pose = vec![
            self.game.aircraft.is_some() as u8,
            self.visual_settings.walking as u8,
        ];
        for x in self.game.camera.position.to_array() {
            pose.extend(x.to_le_bytes())
        }
        for a in [self.game.camera.yaw, self.game.camera.pitch, self.game.camera.roll] {
            pose.extend(a.to_le_bytes())
        }
        let vessel = self
            .game.rowing
            .as_ref()
            .ok_or("missing trace boat")?
            .0
            .world_record()?;
        let mining = self.game.mining.as_ref().ok_or("missing trace tool")?;
        use crate::aircraft::checkpoint::Field;
        let mut aircraft = Vec::new();
        if let Some(p) = &self.game.aircraft {
            p.write_field(&mut aircraft);
        } else if let Some((p, c)) = &self.game.parked_aircraft {
            p.write_field(&mut aircraft);
            c.write_field(&mut aircraft);
        }
        self.game.destruction.write_scene(&self.game.world, &mut aircraft)?;
        let mut controls = Vec::new();
        let mut feet = Vec::new();
        let mut weather = Vec::new();
        let mut wakes = Vec::new();
        let mut falls = Vec::new();
        if !self.control_trace.as_ref().unwrap().legacy {
            let (tick, pending) = self.game.scene_time.parts();
            controls.extend(tick.to_le_bytes());
            controls.extend(pending.to_le_bytes());
            controls.extend([self.grabbed as u8, self.throw_started.is_some() as u8]);
            controls.extend(KEYS.iter().map(|key| self.keys.contains(key) as u8));
            for v in self
                .game.walking
                .velocity()
                .into_iter()
                .chain([self.game.walking.wet_fraction(), self.game.walking.crouch_offset()])
                .chain(self.game.walking.physical_eye().into_iter().flatten())
            {
                feet.extend(v.to_le_bytes());
            }
            let clock = &self.game.weather_clock;
            weather.extend(clock.seconds.to_le_bytes());
            weather.extend(clock.solar_day().to_le_bytes());
            if let Some(atmosphere) = &self.game.world_weather {
                let f = atmosphere.frame();
                weather.extend(f.previous.time.to_le_bytes());
                weather.extend(f.current.time.to_le_bytes());
                let wind = f.interpolate_wind(self.game.camera.position, f.fraction(clock.seconds));
                for v in wind.to_array() {
                    weather.extend(v.to_le_bytes());
                }
            }
            // Avoid volatile buffer-generation IDs and render timings.
            // Include the spatial arrangement even for equal water counts.
            for region in water.motion.regions() {
                if let Some((_, bounds, cells)) = region.frame() {
                    for n in bounds.origin {
                        wakes.extend(n.to_le_bytes());
                    }
                    wakes.extend(cells.iter().map(|&x| x as u8));
                }
            }
            for cell in water.voxels.cells() {
                for n in [cell.x, cell.y, cell.z] {
                    falls.extend(n.to_le_bytes());
                }
            }
        }
        self.control_trace.as_mut().unwrap().finish([
            fingerprint(&pose),
            fingerprint(&vessel),
            aircraft::checkpoint::terrain_key(&self.game.world),
            mining::session::trace_state(mining)?,
            fingerprint(&aircraft),
            fingerprint(&counts),
            fingerprint(&controls),
            fingerprint(&feet),
            fingerprint(&weather),
            fingerprint(&wakes),
            fingerprint(&falls),
        ])
    }
}

// Script the same input decoder as a tape. The shared world and all edits
// persist. F8/F10 are sandbox travel, R resets only the vessel between laps.
const MIXED_PERIOD: u64 = 600;

#[derive(Default)]
struct Mixed {
    continuous: bool,
    flight: Option<(Camera, DVec3)>,
    collected_kg: f64,
    thrown_kg: f64,
    last_elapsed: f32,
    last_eye: Option<DVec3>,
    flight_m: f64,
    started: Option<Instant>,
    wet: f64,
    litres: f64,
    after_bail: f64,
    start_impacts: u64,
    start_mined: usize,
    walk_start: DVec3,
    walked: f64,
    reposition: bool,
}

impl Mixed {
    // Keep the short route's input timings on either side of the two
    // flights. The new route uses normal F free-camera mode between the
    // river and runway. Only the controls change, never any actor pose.
    fn stage(&self, tick: u64) -> u64 {
        if !self.continuous {
            return tick % MIXED_PERIOD;
        }
        match tick {
            0..=242 => tick,
            793..=1080 => tick - 550,
            1775..=1798 => tick - 1240,
            1799 => 599,
            _ => tick + 1800,
        }
    }

    fn aim(bytes: &mut Vec<u8>, camera: Camera, yaw: f64, pitch: f64) {
        bytes.push(1);
        bytes.extend(((f64::from(camera.yaw) - yaw) / 0.002).to_le_bytes());
        bytes.extend(((f64::from(camera.pitch) - pitch) / 0.002).to_le_bytes());
    }

    fn input(&mut self, tick: u64) -> Vec<u8> {
        use KeyCode::*;
        let mut bytes = Vec::new();
        let key = |code, down| {
            8 + 2 * KEYS.iter().position(|&k| k == code).unwrap() as u8 + u8::from(down)
        };
        let tap = |code| [key(code, true), key(code, false)];
        // Work outside-in so the next approach never crosses a prior cut.
        // Nine radii and ten angles give 90 distinct targets in 30 minutes.
        let lap = if self.continuous { 0 } else { tick / MIXED_PERIOD };
        if self.continuous {
            match tick {
                243..=792 | 1181..=1730 => {
                    let (eye, destination) = self.flight.expect("flight target set before departure");
                    let frame = if tick < 793 { tick - 243 } else { tick - 1181 };
                    if frame == 0 {
                        bytes.extend(tap(KeyF));
                    }
                    // Release controls on arrival too. Keep hands off the
                    // switches for the final second to settle on foot.
                    for control in [KeyW, Space, ControlLeft, ShiftLeft] {
                        bytes.push(key(control, false));
                    }
                    if frame == 520 {
                        bytes.extend(tap(KeyF));
                    } else if frame < 520 {
                        let d = destination - eye.position;
                        let range = d.x.hypot(d.z);
                        let mut yaw = d.x.atan2(d.z);
                        // Climb above the ridge before crossing the valley.
                        if frame < 60 && eye.position.y < 235. {
                            bytes.push(key(Space, true));
                            bytes.push(key(ShiftLeft, true));
                        } else if range > 0.60 {
                            bytes.push(key(KeyW, true));
                            if range > 3. {
                                bytes.push(key(ShiftLeft, true));
                            } else if range < 35. / 30. {
                                // Two equal steps land on the endpoint.
                                yaw += (range * 15. / 35.).acos();
                            }
                        } else if d.y < -1.17 {
                            bytes.push(key(ControlLeft, true));
                            if d.y < -3. {
                                bytes.push(key(ShiftLeft, true));
                            }
                        }
                        Self::aim(&mut bytes, eye, yaw, -0.3);
                    }
                    return bytes;
                }
                793 => return bytes,
                1081 => {
                    bytes.push(key(ControlLeft, true));
                    bytes.push(key(BracketLeft, true));
                }
                1090..=1160 if tick % 10 == 0 => {
                    let (eye, _) = self.flight.unwrap();
                    Self::aim(&mut bytes, eye, f64::from(eye.yaw) + 0.45, -1.4);
                }
                1161 => {
                    bytes.push(key(BracketLeft, false));
                    bytes.push(key(ControlLeft, false));
                }
                1731 if self.collected_kg > 0. => {
                    let (eye, target) = self.flight.unwrap();
                    let d = eye.position - target;
                    Self::aim(&mut bytes, eye, d.x.atan2(d.z), 0.18);
                    bytes.push(key(KeyY, true));
                }
                1756 if self.collected_kg > 0. => bytes.push(key(KeyY, false)),
                1780 => bytes.extend(tap(KeyM)),
                _ => (),
            }
        }
        let stop = 313 + 6 * (8 - (lap / 10) % 9);
        match self.stage(tick) {
            0 => {
                *self = Self { continuous: self.continuous, ..Default::default() };
                self.started = Some(Instant::now());
                bytes.extend(tap(KeyM));
            }
            18 => {
                bytes.extend(tap(KeyL));
                bytes.push(key(KeyW, true));
            }
            60 => bytes.extend(tap(KeyJ)),
            82 => bytes.push(key(KeyW, false)),
            92 => bytes.extend(tap(KeyH)),
            137 => {
                bytes.extend(tap(KeyH));
                bytes.push(key(KeyB, true));
            }
            175 => {
                bytes.push(key(KeyB, false));
                bytes.extend(tap(KeyK));
            }
            191 | 535 => bytes.extend(tap(KeyV)),
            206 => bytes.push(key(KeyS, true)),
            225 => bytes.push(key(KeyS, false)),
            243 => bytes.extend(tap(F8)),
            248 => {
                bytes.extend(tap(F7));
                bytes.push(key(Space, true));
            }
            254 | 263 => bytes.extend(tap(KeyC)),
            270 => {
                bytes.push(key(Space, false));
                bytes.extend(tap(F7));
            }
            280 => {
                // Turn away from the door and spread successive cuts over
                // different bearings, away from the plane and boarding lane.
                // Ahead of the wing, never directly across the nacelle.
                let lane = ((lap * 7 + 3) % 10) as f64;
                let yaw = 2.25 + lane * 0.069;
                bytes.push(1);
                bytes.extend((yaw / 0.002).to_le_bytes());
                bytes.extend(0_f64.to_le_bytes());
                bytes.push(key(KeyW, true));
            }
            t if t == stop => bytes.push(key(KeyW, false)),
            377 => {
                bytes.push(1);
                bytes.extend(0_f64.to_le_bytes());
                bytes.extend(525_f64.to_le_bytes());
            }
            380 => bytes.push(5), // Hold middle button for charged swings.
            // A chip underfoot can put the ground just out of reach.
            // Back up onto the approach and aim more steeply for the
            // second half of the swings. Never inject a hit or reset debris.
            440 if self.reposition => bytes.push(key(KeyS, true)),
            448 if self.reposition => {
                bytes.push(key(KeyS, false));
                bytes.push(1);
                bytes.extend(155_f64.to_le_bytes());
                bytes.extend(125_f64.to_le_bytes());
            }
            500 => bytes.push(4),
            531 => bytes.extend(tap(F10)),
            569 => bytes.extend(tap(KeyR)),
            _ => (),
        }
        bytes
    }

    fn check(
        &mut self,
        tick: u64,
        world: &frontier_world::World,
        parked: Option<&(aircraft::Aircraft, Camera)>,
        boat: &rowboat::Boat,
        mining: &mining::Mining,
        plane: Option<&aircraft::Aircraft>,
        camera: Camera,
        wet: f64,
        walking: bool,
    ) -> Result<()> {
        let t = self.stage(tick);
        let cycle = if self.continuous { 1 } else { tick / MIXED_PERIOD + 1 };
        let require = |ok: bool, activity: &str| -> Result<()> {
            if !ok {
                return Err(format!(
                    "mixed cycle {cycle} tick {t} failed {activity}, eye {:?}, {}",
                    camera.position,
                    boat.summary()
                )
                .into());
            }
            Ok(())
        };
        require(
            camera.position.is_finite()
                && boat.position().is_finite()
                && wet.is_finite()
                && boat.carried_water().is_finite(),
            "finite motion",
        )?;
        if self.continuous {
            require(boat.elapsed.is_finite() && boat.elapsed >= self.last_elapsed, "vessel clock reset")?;
            self.last_elapsed = boat.elapsed;
            if matches!(tick, 243..=762 | 1181..=1700) {
                let step = self.last_eye.unwrap().distance(camera.position);
                require(step <= 2.68 && !walking && !boat.aboard() && plane.is_none(), "continuous free flight")?;
                self.flight_m += step;
            }
            self.last_eye = Some(camera.position);
            if tick == 242 {
                let (a, pose) = parked.ok_or("missing parked DA62")?;
                let (_, door) = a.doorway(world, *pose).ok_or("blocked DA62 door")?;
                self.flight = Some((camera, door.position));
            } else if (1180..=1730).contains(&tick) {
                self.flight = Some((camera, boat.exit_eye(-1.)));
            } else if let Some((eye, _)) = &mut self.flight {
                *eye = camera;
            }
            match tick {
                1180 => self.collected_kg = mining.carried_kg(),
                1730 => {
                    require(walking && !boat.aboard() && self.flight_m > 1300., "return to river")?;
                    self.flight = Some((camera, boat.position()));
                }
                1756 => self.thrown_kg = self.collected_kg - mining.carried_kg(),
                1799 => {
                    require(boat.elapsed >= 59.9 && self.after_bail < self.litres, "uninterrupted vessel")?;
                    eprintln!(
                        r#"Mixed continuous {{"boat_s":{},"flight_m":{},"collected_kg":{},"thrown_kg":{}}}"#,
                        boat.elapsed, self.flight_m, self.collected_kg, self.thrown_kg
                    );
                }
                _ => (),
            }
        }
        if (92..137).contains(&t) {
            self.litres = self.litres.max(1000. * boat.carried_water());
        }
        if (191..243).contains(&t) {
            self.wet = self.wet.max(wet);
        }
        match t {
            0 => {
                self.start_impacts = mining.impacts;
                self.start_mined = mining.mined;
                require(boat.aboard() && boat.moored, "moor")?;
            }
            40 => require(boat.layout.cargo == 1, "starboard cargo")?,
            91 => {
                require(boat.layout.cargo == -1, "port cargo")?;
                eprintln!("Mixed stroke {cycle} {}", boat.summary());
            }
            136 => require(boat.layout.breach && self.litres > 0., "flood")?,
            174 => {
                self.after_bail = 1000. * boat.carried_water();
                require(!boat.layout.breach && boat.bail, "repair and bail")?;
            }
            192 => require(!boat.aboard() && walking, "disembark")?,
            242 => require(self.wet > 0., "water entry")?,
            251 => require(plane.is_some(), "board aircraft")?,
            258 => require(
                plane.is_some_and(|a| a.exterior_pose().is_some()),
                "chase view",
            )?,
            279 => {
                require(plane.is_none() && walking, "leave aircraft")?;
                self.walk_start = camera.position;
            }
            377 => {
                self.walked = (camera.position - self.walk_start).with_y(0.).length();
                require(self.walked > 0., "runway walk")?;
            }
            439 => self.reposition = mining.impacts == self.start_impacts,
            530 => require(mining.impacts > self.start_impacts, "pick impact")?,
            536 => require(boat.aboard() && !walking, "reboard")?,
            599 => {
                require(
                    boat.aboard() && !boat.moored && !boat.layout.breach,
                    "aboard repaired unmoored vessel",
                )?;
                eprintln!(
                    r#"Mixed cycle {{"cycle":{cycle},"wall_s":{},"flood_l":{},"after_bail_l":{},"wet_fraction":{},"walk_m":{},"impacts":{},"mined":{},"reposition":{},"loose_bodies":{}}}"#,
                    self.started.unwrap().elapsed().as_secs_f64(),
                    self.litres,
                    self.after_bail,
                    self.wet,
                    self.walked,
                    mining.impacts - self.start_impacts,
                    mining.mined - self.start_mined,
                    self.reposition,
                    mining.detached.len()
                );
            }
            _ => (),
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn highlands_camera_build_actions_preserve_recorded_key_indices() {
        assert!(tape_keys().count() <= (256 - 8) / 2);
        assert_eq!(tape_keys().take(KEYS.len()).collect::<Vec<_>>(), KEYS);
        for (index, key) in tape_keys().enumerate() {
            assert_eq!(tape_keys().position(|k| k == key), Some(index));
            assert!(!matches!(key, KeyCode::Insert | KeyCode::Home | KeyCode::End));
        }
    }

    #[test]
    fn trace_packets_preserve_legacy_layout_and_check_inputs_before_dispatch() {
        for legacy in [true, false] {
            let fields = if legacy { OLD_FIELDS } else { FIELDS.len() };
            let mut packet = vec![1, 2, 0, 9, 8];
            if !legacy {
                packet.extend(input_hash(42, 1, &packet[3..]).to_le_bytes());
            }
            for n in 0..fields {
                packet.extend((n as u64).to_le_bytes());
            }
            let mut expected = vec![0; fields];
            let mut events = vec![];
            let mut stream = &packet[..];
            assert!(read_record(&mut stream, 42, legacy, &mut events, &mut expected).unwrap());
            assert!(stream.is_empty());
            assert_eq!(events, [9, 8]);
            assert_eq!(expected[fields - 1], (fields - 1) as u64);
            if !legacy {
                packet[3] ^= 1;
                assert!(
                    read_record(&mut &packet[..], 42, false, &mut events, &mut expected).is_err()
                );
            }
            packet.pop();
            assert!(read_record(&mut &packet[..], 42, legacy, &mut events, &mut expected).is_err());
        }
    }
}
