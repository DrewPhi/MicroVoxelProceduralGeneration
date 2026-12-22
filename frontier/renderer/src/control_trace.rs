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
    ]
};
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
        ) {
            (None, None) => return Ok(None),
            _ if locked || !shared_world::enabled() => {
                return Err("input traces require interactive shared play".into())
            }
            (Some(path), None) => {
                let mut f = File::create_new(path)?;
                f.write_all(MAGIC)?;
                f.write_all(&[0; 8])?;
                Mode::Record(f)
            }
            (None, Some(path)) => {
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
            _ => return Err("choose recording or playback".into()),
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
            Mode::Play(_) if !self.done => return Err("playback interrupted".into()),
            Mode::Play(_) => (),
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
                    } else if t.recording() && self.grabbed && !event.repeat {
                        if let Some(i) = KEYS.iter().position(|k| *k == key) {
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
                        if let Some(m) = self.mining.as_mut().filter(|m| m.accepts_input) {
                            match op {
                                2 => m.release(&mut self.world, self.camera, now),
                                3 => m.press(now),
                                _ => m.repeat(down),
                            }
                        }
                    }
                }
                RESET if !self.control_trace.as_ref().unwrap().legacy => {
                    self.keys.clear();
                    self.throw_started = None;
                    self.player_edit.cancel();
                    if let Some(m) = &mut self.mining {
                        m.cancel();
                    }
                    if let Some(plane) = &mut self.aircraft {
                        plane.set_cockpit_control(None);
                        plane.set_looking(false);
                    }
                }
                8.. => {
                    let key = *KEYS
                        .get(((op - 8) / 2) as usize)
                        .ok_or("invalid recorded key")?;
                    if key == KeyCode::F6 && self.control_trace.as_ref().unwrap().legacy {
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
        let water = self.play_water.as_mut().ok_or("missing trace water")?;
        water.finish_local(&mut self.world)?;
        water.motion.finish_replay_patch(&self.world);
        let mut counts = vec![];
        for n in water.voxels.spillway_counts() {
            counts.extend(n.to_le_bytes())
        }
        let mut pose = vec![
            self.aircraft.is_some() as u8,
            self.visual_settings.walking as u8,
        ];
        for x in self.camera.position.to_array() {
            pose.extend(x.to_le_bytes())
        }
        for a in [self.camera.yaw, self.camera.pitch, self.camera.roll] {
            pose.extend(a.to_le_bytes())
        }
        let vessel = self
            .rowing
            .as_ref()
            .ok_or("missing trace boat")?
            .0
            .world_record()?;
        let mining = self.mining.as_ref().ok_or("missing trace tool")?;
        use crate::aircraft::checkpoint::Field;
        let mut aircraft = Vec::new();
        if let Some(p) = &self.aircraft {
            p.write_field(&mut aircraft);
        } else if let Some((p, c)) = &self.parked_aircraft {
            p.write_field(&mut aircraft);
            c.write_field(&mut aircraft);
        }
        self.destruction.write_scene(&self.world, &mut aircraft)?;
        let mut controls = Vec::new();
        let mut feet = Vec::new();
        let mut weather = Vec::new();
        let mut wakes = Vec::new();
        let mut falls = Vec::new();
        if !self.control_trace.as_ref().unwrap().legacy {
            let (tick, pending) = self.scene_time.parts();
            controls.extend(tick.to_le_bytes());
            controls.extend(pending.to_le_bytes());
            controls.extend([self.grabbed as u8, self.throw_started.is_some() as u8]);
            controls.extend(KEYS.iter().map(|key| self.keys.contains(key) as u8));
            for v in self
                .walking
                .velocity()
                .into_iter()
                .chain([self.walking.wet_fraction(), self.walking.crouch_offset()])
                .chain(self.walking.physical_eye().into_iter().flatten())
            {
                feet.extend(v.to_le_bytes());
            }
            let clock = &self.weather_clock;
            weather.extend(clock.seconds.to_le_bytes());
            weather.extend(clock.solar_day().to_le_bytes());
            if let Some(atmosphere) = &self.world_weather {
                let f = atmosphere.frame();
                weather.extend(f.previous.time.to_le_bytes());
                weather.extend(f.current.time.to_le_bytes());
                let wind = f.interpolate_wind(self.camera.position, f.fraction(clock.seconds));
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
            aircraft::checkpoint::terrain_key(&self.world),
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

#[cfg(test)]
mod tests {
    use super::*;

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
