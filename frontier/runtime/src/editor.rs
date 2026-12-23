//! Transactional project control for tools and scripted games. The host owns
//! physics resources. The same fixed ticks and checkpoint format serve both
//! offline simulation and interactive command streams.
use crate::{
    project::{offset, Query, ReleasedBody, Session, Update},
    simulation::{HeadlessHost, Result},
};
use frontier_world::{Cell, Material, World};
use serde::Deserialize;
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, VecDeque},
    io::{BufRead, Read, Write},
};

const MAX_MESSAGE: u64 = 1 << 20;
const HISTORY_BYTES: usize = 64 << 20;
const MAX_EDITS: usize = 65_536;

/// The host serializes and restores its solver together with the scene.
/// Restore receives clones of the original mount and must leave the host
/// unchanged if it returns an error. Motion IDs must survive a restore.
pub trait Dynamics: HeadlessHost {
    fn snapshot(&self, session: &Session, world: &World) -> Result<Vec<u8>>;
    fn restore(&mut self, data: &[u8], session: &mut Session, world: &mut World) -> Result<()>;
    fn assign_ids(&mut self) -> Result<()>;
}

/// A half-open box of local cells. Every cell must have the expected
/// material in the pre-transaction static scene.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Edit {
    pub at: [i64; 3],
    pub size: [u32; 3],
    pub expect: String,
    pub material: String,
}

#[derive(Debug, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub enum Command {
    Describe,
    Query {
        query: Query,
    },
    Motion {
        #[serde(default)]
        start: usize,
    },
    AssertCell {
        at: [i64; 3],
        material: String,
    },
    AssertQuery {
        query: Query,
        pointer: String,
        equals: Value,
    },
    Blast {
        at: [i64; 3],
        radius: u32,
        impulse_ns: f64,
        if_version: Option<u64>,
    },
    Transaction {
        edits: Vec<Edit>,
        if_version: Option<u64>,
    },
    Drive {
        shaft: String,
        speed_rad_s: f64,
        torque_nm: f64,
        power_w: f64,
        if_version: Option<u64>,
    },
    Wind {
        wind_m_s: [f32; 3],
        if_version: Option<u64>,
    },
    Step {
        ticks: u32,
    },
    Undo,
    Redo,
}

/// Mount once on a fresh session. The undo cursor never replaces the
/// monotonically increasing version used to reject stale client edits.
pub struct Editor<'a, D> {
    session: &'a mut Session,
    world: &'a mut World,
    host: &'a mut D,
    initial: (Session, World),
    current: Option<Vec<u8>>,
    undo: VecDeque<Vec<u8>>,
    redo: VecDeque<Vec<u8>>,
    version: u64,
}

impl<'a, D: Dynamics> Editor<'a, D> {
    pub fn new(session: &'a mut Session, world: &'a mut World, host: &'a mut D) -> Result<Self> {
        if session.completed_ticks() != 0 {
            return Err("editor requires a fresh project mount".into());
        }
        let initial = (session.clone(), world.clone());
        host.start(session, world)?;
        host.assign_ids()?;
        Ok(Self {
            session,
            world,
            host,
            initial,
            current: None,
            undo: VecDeque::new(),
            redo: VecDeque::new(),
            version: 0,
        })
    }

    /// A coherent read at a command boundary. A graphical host can publish
    /// a snapshot without allowing its render loop to mutate the draft.
    pub fn view(&self) -> (&Session, &World, &D) {
        (self.session, self.world, self.host)
    }

    /// Explicit publication so a rejected script never overwrites a save.
    pub fn finish(self) -> Result<()> {
        self.host.finish(self.session, self.world)
    }

    fn snapshot(&self) -> Result<Vec<u8>> {
        let data = self.host.snapshot(self.session, self.world)?;
        if data.len() > HISTORY_BYTES {
            return Err("command exceeds the 64 MiB editor snapshot budget".into());
        }
        Ok(data)
    }

    fn restore(&mut self, data: &[u8]) -> Result<()> {
        let (mut session, mut world) = self.initial.clone();
        self.host.restore(data, &mut session, &mut world)?;
        *self.session = session;
        *self.world = world;
        Ok(())
    }

    fn trim(&mut self, keep_redo: bool) {
        while self.undo.len() + self.redo.len() > 32
            || self
                .undo
                .iter()
                .chain(&self.redo)
                .map(Vec::len)
                .sum::<usize>()
                > HISTORY_BYTES
        {
            if !self.undo.is_empty() && (keep_redo || self.redo.is_empty()) {
                self.undo.pop_front();
            } else {
                self.redo.pop_front();
            }
        }
    }

    fn travel(&mut self, backward: bool) -> Result<Value> {
        let stack = if backward {
            &mut self.undo
        } else {
            &mut self.redo
        };
        let previous = stack.pop_back().ok_or("no history in that direction")?;
        if let Err(error) = self.restore(&previous) {
            if backward {
                self.undo.push_back(previous);
            } else {
                self.redo.push_back(previous);
            }
            return Err(error);
        }
        let now = self
            .current
            .replace(previous)
            .expect("history requires a current snapshot");
        if backward {
            self.redo.push_back(now);
        } else {
            self.undo.push_back(now);
        }
        self.trim(backward);
        self.version += 1;
        Ok(self.session.describe())
    }

    fn change(&mut self, f: impl FnOnce(&mut Self) -> Result<Value>) -> Result<Value> {
        let before = match self.current.take() {
            Some(bytes) => bytes,
            None => self.snapshot()?,
        };
        // Validate the resulting save, too. An oversized or inconsistent
        // post-step state must never strand the editor outside undo history.
        match f(self).and_then(|value| Ok((value, self.snapshot()?))) {
            Ok((result, after)) => {
                self.current = Some(after);
                self.undo.push_back(before);
                self.redo.clear();
                self.trim(false);
                self.version += 1;
                Ok(result)
            }
            Err(e) => {
                let rolled_back = self.restore(&before);
                self.current = Some(before);
                rolled_back?;
                Err(e)
            }
        }
    }

    fn step(&mut self, ticks: u32) -> Result<Value> {
        let mut sample = Vec::new();
        let mut events = 0usize;
        let mut released = 0usize;
        for _ in 0..ticks {
            let update = self.session.step(self.world)?;
            events += update.events.len();
            released += update.bodies.len();
            if (!update.events.is_empty() || !update.bodies.is_empty()) && sample.len() < 16 {
                sample.push(update.status());
            }
            self.host.apply(self.world, update);
            self.host.dynamics(self.world, 1. / 60.)?;
            self.host.assign_ids()?;
        }
        Ok(json!({"ticks":ticks, "events":events, "released":released, "sample":sample}))
    }

    fn stage(&self, edits: Vec<Edit>) -> Result<BTreeMap<Cell, Material>> {
        if edits.is_empty() || edits.len() > 1024 {
            return Err("expected 1 to 1024 boxes".into());
        }
        let mut writes = BTreeMap::new();
        for edit in edits {
            let expected = material(&edit.expect)?;
            let value = material(&edit.material)?;
            if expected == value
                || expected == Material::Water
                || (value != Material::Air && !value.is_blocking())
            {
                return Err("edits must change a dry cell to air or solid".into());
            }
            let [x, y, z] = edit.size;
            if edit.size.contains(&0)
                || x.checked_mul(y)
                    .and_then(|n| n.checked_mul(z))
                    .is_none_or(|n| n as usize > MAX_EDITS - writes.len())
            {
                return Err("invalid box or transaction exceeds 65536 cells".into());
            }
            let base = offset(self.session.origin, edit.at)?;
            offset(
                self.session.origin,
                std::array::from_fn(|i| edit.at[i] + i64::from(edit.size[i]) - 1),
            )?;
            for dx in 0..x {
                for dy in 0..y {
                    for dz in 0..z {
                        let cell = Cell {
                            x: base.x + i64::from(dx),
                            y: base.y + i64::from(dy),
                            z: base.z + i64::from(dz),
                        };
                        if self.session.reserved_water_endpoint(cell)
                            || self.session.reserved_mechanism(cell)
                        {
                            return Err(format!("reserved simulation cell at {cell:?}").into());
                        }
                        if writes.insert(cell, value).is_some() {
                            return Err(format!("overlapping writes at {cell:?}").into());
                        }
                        let current = self.world.material(cell);
                        if current != expected {
                            return Err(format!(
                                "expected {expected:?} at {cell:?}, found {current:?}"
                            )
                            .into());
                        }
                    }
                }
            }
        }
        Ok(writes)
    }

    fn apply(&mut self, writes: BTreeMap<Cell, Material>) -> Result<Value> {
        let count = writes.len();
        let cut: Vec<_> = writes
            .iter()
            .filter_map(|(&c, &m)| (m == Material::Air).then_some(c))
            .collect();
        self.world.set_batch(writes);
        let (rocks, plants) = self.world.excavate_loaded(&cut);
        let bodies = plants
            .into_iter()
            .map(ReleasedBody::from)
            .chain(rocks.into_iter().map(ReleasedBody::from))
            .collect();
        let update = Update {
            impulses: Vec::new(),
            events: Vec::new(),
            bodies,
        };
        let mut result = self.publish(update)?;
        result["written"] = count.into();
        Ok(result)
    }

    fn publish(&mut self, update: Update) -> Result<Value> {
        let result = update.status();
        self.host.apply(self.world, update);
        self.host.assign_ids()?;
        Ok(result)
    }

    pub fn execute(&mut self, command: Command) -> Result<Value> {
        let expected = match &command {
            Command::Blast { if_version, .. }
            | Command::Transaction { if_version, .. }
            | Command::Drive { if_version, .. }
            | Command::Wind { if_version, .. } => *if_version,
            _ => None,
        };
        if expected.is_some_and(|v| v != self.version) {
            return Err("stale editor version".into());
        }
        let result = match command {
            Command::Describe => {
                let mut state = self.session.describe();
                state["bodies"] = self.host.motion().count().into();
                state["sleeping"] = self.host.motion().filter(|p| p.3).count().into();
                state["rigid_digest"] = format!("{:016x}", self.host.rigid_digest()?).into();
                state["terrain_edits"] = self.world.terrain_edits().len().into();
                state["fluid_edits"] = self.world.fluid_edits().len().into();
                state
            }
            Command::Query { query } => self.session.query(self.world, query)?["result"].take(),
            Command::Motion { start } => Value::Array(self.host.motion().skip(start).take(64)
                .map(|(id,center_m,rotation_xyzw,resting)| json!({
                    "body_id":id,"center_m":center_m,"rotation_xyzw":rotation_xyzw,"resting":resting
                })).collect()),
            Command::AssertCell { at, material: name } => {
                let observed = self.world.material(offset(self.session.origin, at)?);
                if material(&name)? != observed {
                    return Err(format!("expected {name} at {at:?}, found {observed:?}").into());
                }
                json!({"at":at,"material":name})
            }
            Command::AssertQuery { query, pointer, equals } => {
                let result = self.session.query(self.world, query)?;
                let observed = result["result"].pointer(&pointer).ok_or("query pointer not found")?;
                if *observed != equals {
                    return Err(format!("expected {equals} at {pointer}, found {observed}").into());
                }
                json!({"pointer":pointer, "value":observed})
            }
            Command::Blast { at, radius, impulse_ns, .. } => {
                self.change(|s| {
                    let update = s.session.blast(s.world, at, radius, impulse_ns)?;
                    s.publish(update)
                })?
            }
            Command::Drive { shaft, speed_rad_s, torque_nm, power_w, .. } => self.change(|s| {
                s.session.set_drive(&shaft, speed_rad_s, torque_nm, power_w)?;
                Ok(s.session.describe()["mechanisms"].take())
            })?,
            Command::Wind { wind_m_s, .. } => self.change(|s| {
                s.session.set_mechanism_wind(wind_m_s)?;
                Ok(s.session.describe()["mechanisms"].take())
            })?,
            Command::Step { ticks } => {
                if !(1..=216_000).contains(&ticks) || self.session.completed_ticks().checked_add(ticks).is_none() {
                    return Err("step must advance 1 to 216000 ticks within the project clock".into());
                }
                self.change(|s| s.step(ticks))?
            }
            Command::Transaction { edits, .. } => {
                let writes = self.stage(edits)?;
                self.change(|s| s.apply(writes))?
            }
            Command::Undo => self.travel(true)?,
            Command::Redo => self.travel(false)?,
        };
        Ok(
            json!({"ok":true, "version":self.version,"tick":self.session.completed_ticks(),
            "undo":self.undo.len(), "redo":self.redo.len(), "result":result}),
        )
    }

    /// One JSON command and response per nonempty line. Stop on the first
    /// error, including a failed assertion. Clients can use execute directly
    /// to choose another recovery policy.
    pub fn run(&mut self, mut input: impl BufRead, mut output: impl Write) -> Result<()> {
        let mut line = Vec::new();
        let mut number = 0usize;
        loop {
            line.clear();
            if input
                .by_ref()
                .take(MAX_MESSAGE + 1)
                .read_until(b'\n', &mut line)?
                == 0
            {
                break;
            }
            number += 1;
            let result = if line.len() as u64 > MAX_MESSAGE {
                Err("command exceeds 1 MiB".into())
            } else if line.iter().all(u8::is_ascii_whitespace) {
                continue;
            } else {
                serde_json::from_slice(&line)
                    .map_err(Into::into)
                    .and_then(|cmd| self.execute(cmd))
            };
            let response = match result {
                Ok(response) => response,
                Err(e) => {
                    let response = json!({"ok":false,"line":number,"tick":self.session.completed_ticks(),
                        "version":self.version, "error":e.to_string()});
                    writeln!(output, "{response}")?;
                    output.flush()?;
                    return Err(format!("command line {number}: {e}").into());
                }
            };
            writeln!(output, "{response}")?;
            output.flush()?;
        }
        Ok(())
    }
}

fn material(name: &str) -> Result<Material> {
    Material::ALL
        .into_iter()
        .find(|m| format!("{m:?}").eq_ignore_ascii_case(name))
        .ok_or_else(|| format!("unknown material {name}").into())
}
