//! Diagnostic-only 30 Hz game input. Never deserialize OS key codes or
//! dispatch filesystem, editor or menu shortcuts from a recording.
use super::*;
use crate::spillway::checkpoint::fingerprint;
use std::{
    fs::File,
    io::{BufRead, BufReader, Read, Seek, SeekFrom, Write},
};

const MAGIC: &[u8; 8] = b"FVINPUT2";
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
    ]
};
const FIELDS: [&str; 6] = [
    "camera/seat",
    "vessel",
    "terrain",
    "mining and debris",
    "aircraft",
    "water counts",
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
    expected: [u64; 6],
    pub done: bool,
}
impl Trace {
    pub fn open(locked: bool) -> Result<Option<Self>> {
        let mut length = 0;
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
                if &magic != MAGIC {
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
            expected: [0; 6],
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
    pub fn motion(&mut self, d: (f64, f64)) {
        if self.recording() && self.data.len() < LIMIT {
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
            let mut header = [0; 3];
            reader.read_exact(&mut header)?;
            if header[0] > 1 {
                return Err("invalid grab state".into());
            }
            self.data
                .resize(u16::from_le_bytes([header[1], header[2]]) as usize, 0);
            reader.read_exact(&mut self.data)?;
            for hash in &mut self.expected {
                let mut word = [0; 8];
                reader.read_exact(&mut word)?;
                *hash = u64::from_le_bytes(word);
            }
            return Ok(Some((header[0] != 0, std::mem::take(&mut self.data))));
        }
        let Mode::Record(writer) = &mut self.mode else {
            unreachable!()
        };
        writer.write_all(&[grabbed as u8])?;
        writer.write_all(&u16::try_from(self.data.len())?.to_le_bytes())?;
        writer.write_all(&self.data)?;
        Ok(Some((grabbed, std::mem::take(&mut self.data))))
    }
    fn finish(&mut self, hashes: [u64; 6]) -> Result<()> {
        match &mut self.mode {
            Mode::Record(writer) => {
                for h in hashes {
                    writer.write_all(&h.to_le_bytes())?
                }
            }
            Mode::Play(_) => {
                for (i, h) in hashes.iter().enumerate() {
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
                    } else if t.recording() && self.grabbed && !event.repeat && t.data.len() < LIMIT
                    {
                        if let Some(i) = KEYS.iter().position(|k| *k == key) {
                            t.data.push(
                                8 + 2 * i as u8 + (event.state == ElementState::Pressed) as u8,
                            )
                        }
                    }
                }
            }
            WindowEvent::Focused(false) => {
                if t.recording() {
                    t.data.clear();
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
                    } else if t.data.len() < LIMIT {
                        match button {
                            MouseButton::Left => t.data.push(2 + down as u8),
                            MouseButton::Middle => t.data.push(4 + down as u8),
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
                8.. => {
                    let key = *KEYS
                        .get(((op - 8) / 2) as usize)
                        .ok_or("invalid recorded key")?;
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
        self.control_trace.as_mut().unwrap().finish([
            fingerprint(&pose),
            fingerprint(&vessel),
            aircraft::checkpoint::terrain_key(&self.world),
            mining::session::trace_state(mining)?,
            fingerprint(&aircraft),
            fingerprint(&counts),
        ])
    }
}
