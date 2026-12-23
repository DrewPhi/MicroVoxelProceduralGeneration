//! Data-only projects. Authored IDs refer to the original placed geometry.
//! Dynamic pieces are handed back to the host's normal rigid body solver.
use frontier_world::{
    construction::{Blueprint, History, QuarterTurn},
    dam::Dam,
    tree_felling::DetachedVoxelBody,
    BeamAxis, BeamLoad, Cell, Material, World,
};
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::{BTreeMap, VecDeque};
use std::io::Read;
use std::sync::Arc;

#[path = "project_blast.rs"]
mod blast;
#[path = "project_checkpoint.rs"]
mod checkpoint;
#[path = "project_machines.rs"]
mod machines;
#[path = "project_queries.rs"]
mod queries;
pub use queries::Query;
#[path = "project_release.rs"]
mod release;
pub use release::{BodyVoxels, ReleasedBody};

type Result<T> = std::result::Result<T, String>;
const MAX_PROJECT: usize = 1024 * 1024;
const MAX_CELLS: usize = 262144;

#[derive(Clone, Copy, Default, Deserialize, PartialEq)]
#[serde(rename_all = "snake_case")]
enum Generator {
    #[default]
    Eroded,
    Highlands,
    Empty,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Project {
    #[serde(skip)]
    source: Vec<u8>,
    version: u32,
    pub seed: u64,
    #[serde(default)]
    generator: Generator,
    // Native X,Z. An explicit native Y anchors underground scenes. Without
    // it the datum is the first cell above the generated top envelope.
    site: [i64; 2],
    site_y: Option<i64>,
    #[serde(default)]
    anchors: Vec<[i64; 3]>,
    eye: [f64; 3],
    target: [f64; 3],
    #[serde(default)]
    parts: Vec<Part>,
    #[serde(default)]
    terrain: Vec<Formation>,
    #[serde(default)]
    actions: VecDeque<Action>,
    #[serde(default)]
    channel: Option<[i64; 3]>,
    mechanisms: Option<machines::Spec>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Part {
    id: String,
    at: [i64; 3],
    size: [u32; 3],
    material: String,
    field: Option<Field>,
    #[serde(default)]
    foundation: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Formation {
    at: [i64; 3],
    size: [u32; 3],
    material: String,
    field: Field,
}

#[path = "project_field.rs"]
mod field;
use field::{Field, Solid};
use frontier_world::{volume::Volume, volume_summary::CellBounds};

#[derive(Clone, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
enum Action {
    Remove {
        tick: u32,
        id: String,
    },
    Load {
        tick: u32,
        at: [i64; 3],
        axis: String,
        newtons: f64,
    },
    Blast {
        tick: u32,
        at: [i64; 3],
        radius: u32,
        impulse_ns: f64,
    },
    Breach {
        tick: u32,
    },
}
impl Action {
    fn tick(&self) -> u32 {
        match self {
            Self::Remove { tick, .. } | Self::Load { tick, .. } | Self::Breach { tick } | Self::Blast { tick, .. } => *tick,
        }
    }
}

pub(crate) fn offset(o: Cell, a: [i64; 3]) -> Result<Cell> {
    if a.iter().any(|v| v.unsigned_abs() > 16384) {
        return Err("local cell outside project range".into());
    }
    Ok(Cell {
        x: o.x + a[0],
        y: o.y + a[1],
        z: o.z + a[2],
    })
}

impl Project {
    pub fn is_highlands(&self) -> bool {
        self.generator == Generator::Highlands
    }

    pub fn is_empty_source(&self) -> bool {
        self.generator == Generator::Empty
    }

    pub fn uses_volume_renderer(&self) -> bool {
        self.is_empty_source() || self.is_highlands()
    }

    pub fn read(reader: impl Read) -> Result<Self> {
        let mut b = Vec::new();
        reader
            .take(MAX_PROJECT as u64 + 1)
            .read_to_end(&mut b)
            .map_err(|e| e.to_string())?;
        if b.len() > MAX_PROJECT {
            return Err("project exceeds 1 MiB".into());
        }
        let mut scene: Self = serde_json::from_slice(&b).map_err(|e| e.to_string())?;
        scene.source = b;
        if scene.anchors.len() > 4096 || !scene.anchors.is_empty() && !scene.is_empty_source() {
            return Err("anchors require an empty generator and at most 4096 sites".into());
        }
        if scene.uses_volume_renderer() {
            // Native page addresses must fit the same signed coordinate
            // domain as the renderer, including all project-local offsets.
            if scene.seed > u64::from(u32::MAX)
                || scene.site.iter().any(|v| v.unsigned_abs() > 8_000_000)
                || scene.site_y.is_some_and(|v| v.unsigned_abs() > 8_000_000)
            {
                return Err("Native volumes require a 32-bit seed and site within 500 km".into());
            }
        } else if scene.site_y.is_some() {
            return Err("site_y requires the highlands or empty generator".into());
        }
        if scene.version != 1
            || scene.parts.len() > 1024
            || scene.actions.len() > 4096
            || scene.site.iter().any(|v| v.unsigned_abs() > 100_000_000)
            || scene
                .eye
                .iter()
                .chain(&scene.target)
                .any(|v| !v.is_finite() || v.abs() > 6000.)
            || scene.eye == scene.target
        {
            return Err("unsupported project version, extent or camera".into());
        }
        let mut ids = std::collections::BTreeSet::new();
        for part in &scene.parts {
            if part.field.as_ref().is_some_and(|f| !f.valid()) {
                return Err(format!("invalid solid field for {}", part.id));
            }
            if part.id.is_empty()
                || part.id.len() > 64
                || !part
                    .id
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"_-".contains(&b))
                || !ids.insert(part.id.as_str())
            {
                return Err(format!("invalid or duplicate part ID {}", part.id));
            }
        }
        let mut last = 0;
        let mut intact = scene.channel.is_some();
        for action in &scene.actions {
            if action.tick() < last {
                return Err("actions must be ordered by tick".into());
            }
            last = action.tick();
            match action {
                Action::Load {
                    at, axis, newtons, ..
                } => {
                    offset(Cell::default(), *at)?;
                    if !matches!(axis.as_str(), "x" | "z") || !(0.0..=1e10).contains(newtons) {
                        return Err("invalid beam axis or force".into());
                    }
                }
                Action::Blast { at, radius, impulse_ns, .. } => {
                    offset(Cell::default(), *at)?;
                    blast::validate(*radius, *impulse_ns)?;
                }
                Action::Remove { id, .. } if !ids.remove(id.as_str()) => {
                    return Err(format!("unknown or removed part {id}"))
                }
                Action::Breach { .. } if !std::mem::take(&mut intact) => {
                    return Err("breach requires an intact channel".into())
                }
                _ => {}
            }
        }
        Ok(scene)
    }

    /// Validate and stage in an isolated world branch. No partial placements.
    pub fn mount(self, world: &mut World) -> Result<Session> {
        if world.seed() != self.seed {
            return Err("project seed mismatch".into());
        }
        if world.is_highlands() != self.is_highlands() || world.is_empty_source() != self.is_empty_source() {
            return Err("project terrain generator mismatch".into());
        }
        let [x, z] = self.site;
        let y = match self.site_y {
            Some(y) => y,
            None if self.is_empty_source() => 0,
            None => world
                .column(x, z)
                .terrain_column()
                .ok_or("project requires generated terrain")?
                .visible_top,
        };
        let origin = Cell { x, y, z };
        let mut next = world.clone();
        let mut parts = BTreeMap::new();
        if !self.anchors.is_empty() {
            let sites = self.anchors.iter().map(|&a| offset(origin, a)).collect::<Result<Vec<_>>>()?;
            next = next.with_anchors(sites)?;
        }
        let mut budget = MAX_CELLS;
        // Terrain layers compose in manifest order, before authored parts.
        // Air carves. The ordinary world edit journal owns the final samples.
        for layer in self.terrain {
            let base = offset(origin, layer.at)?;
            if !layer.field.valid() || layer.size.iter().any(|&n| n == 0 || n > 2048) {
                return Err("invalid terrain field".into());
            }
            let [x, y, z] = layer.size.map(i64::from);
            budget = budget
                .checked_sub((x * y * z) as usize)
                .ok_or("terrain exceeds project budget")?;
            let material = Material::ALL
                .into_iter()
                .find(|m| {
                    format!("{m:?}").eq_ignore_ascii_case(&layer.material)
                        && (matches!(*m, Material::Air | Material::Water) || m.is_blocking())
                })
                .ok_or("invalid terrain material")?;
            let solid = Solid {
                field: Some(&layer.field),
                size: layer.size,
                material: Material::Stone,
            };
            let mut updates = Vec::new();
            solid.boxes(
                CellBounds {
                    min: Cell::default(),
                    max: Cell { x, y, z },
                },
                &mut |b, m| {
                    if m == Material::Air {
                        return;
                    }
                    for x in b.min.x..b.max.x {
                        for z in b.min.z..b.max.z {
                            for y in b.min.y..b.max.y {
                                updates.push((
                                    Cell {
                                        x: base.x + x,
                                        y: base.y + y,
                                        z: base.z + z,
                                    },
                                    material,
                                ));
                            }
                        }
                    }
                },
            );
            next.set_batch(updates);
        }
        let mut placed = 0;
        let mut all = Vec::new();
        let mut grass = Vec::new();
        for part in self.parts {
            let base = offset(origin, part.at)?;
            let [sx, sy, sz] = part.size.map(i64::from);
            if part.size.iter().any(|&n| n == 0 || n > 2048) || sx * sy * sz > budget as i64 {
                return Err(format!("invalid dimensions or cell budget for {}", part.id));
            }
            // Charge even empty samples so sparse fields cannot evade the limit.
            budget -= (sx * sy * sz) as usize;
            let mat = Material::ALL
                .into_iter()
                .find(|m| format!("{m:?}").eq_ignore_ascii_case(&part.material) && m.is_blocking())
                .ok_or("expected a solid material")?;
            let mut cells = Vec::new();
            let shape = Solid {
                field: part.field.as_ref(),
                size: part.size,
                material: mat,
            };
            let mut runs = Vec::new();
            for x in base.x..base.x + sx {
                for z in base.z..base.z + sz {
                    runs.clear();
                    shape.intervals(x - base.x, z - base.z, 0..sy, &mut |r, m| {
                        if m != Material::Air {
                            runs.push(base.y + r.start..base.y + r.end);
                        }
                    });
                    if runs.is_empty() {
                        continue;
                    }
                    let solid = |y: i64| y < base.y || runs.iter().any(|r| r.contains(&y));
                    let mut low = base.y;
                    if part.foundation && solid(base.y) {
                        while !next.material(Cell { x, y: low - 1, z }).is_blocking() {
                            if base.y - low >= 512 {
                                return Err(format!("{} has no footing", part.id));
                            }
                            budget = budget
                                .checked_sub(1)
                                .ok_or("project exceeds native cell budget")?;
                            low -= 1;
                        }
                    }
                    // Footings displace generated ground cover. Never erase a
                    // tree, player edit or a liquid to make the blueprint fit.
                    if part.foundation && !next.is_highlands() && !next.is_empty_source() {
                        let column = next.column(x, z);
                        let surface = column.terrain_column().ok_or("missing column")?.ground_top;
                        for y in low.max(surface)
                            ..(base.y + sy)
                                .min(surface + frontier_world::module_flora::GRASS_HEIGHT)
                        {
                            if solid(y)
                                && column.material_without_fluid(y) == Material::Air
                                && matches!(
                                    column.terrain_and_ground_cover(y),
                                    Material::Leaf | Material::Flower
                                )
                                && matches!(
                                    next.material(Cell { x, y, z }),
                                    Material::Leaf | Material::Flower
                                )
                            {
                                grass.push((Cell { x, y, z }, Material::Air));
                            }
                        }
                    }
                    for y in (low..base.y).chain(runs.iter().cloned().flatten()) {
                        cells.push((Cell { x, y, z }, mat));
                    }
                }
            }
            placed += cells.len();
            all.extend_from_slice(&cells);
            parts.insert(
                part.id,
                Arc::new(Blueprint::new(cells).map_err(|e| e.to_string())?),
            );
        }
        if !all.is_empty() {
            let union = Blueprint::new(all).map_err(|e| e.to_string())?;
            next.set_batch(grass);
            let preview = union
                .preview_place(&next, Cell::default(), QuarterTurn::Zero)
                .map_err(|e| e.to_string())?;
            History::default()
                .apply(&mut next, preview)
                .map_err(|e| e.to_string())?;
        }
        let channel = if let Some(at) = self.channel {
            let pos = offset(origin, at)?;
            let [sx, sy, sz] = frontier_world::dam::DIMENSIONS.map(|n| n as i64);
            for x in pos.x..pos.x + sx {
                for z in pos.z..pos.z + sz {
                    for y in pos.y..pos.y + sy {
                        if next.material(Cell { x, y, z }) != Material::Air {
                            return Err("channel needs an empty reserved volume".into());
                        }
                    }
                }
            }
            let dam = Dam::new(pos)?;
            dam.publish(&mut next);
            Some(dam)
        } else {
            None
        };
        let mechanisms = self.mechanisms
            .map(|spec| spec.mount(origin, &mut next, channel.as_ref(), &mut budget))
            .transpose()?;
        *world = next;
        let pose = |v: [f64; 3]| std::array::from_fn(|i| origin.center_m()[i] + v[i]);
        Ok(Session {
            source: self.source,
            origin,
            eye: pose(self.eye),
            target: pose(self.target),
            parts,
            actions: self.actions,
            channel,
            mechanisms,
            tick: 0,
            placed,
        })
    }
}

#[derive(Clone)]
pub struct Session {
    source: Vec<u8>,
    pub origin: Cell,
    pub eye: [f64; 3],
    pub target: [f64; 3],
    pub placed: usize,
    parts: BTreeMap<String, Arc<Blueprint>>,
    actions: VecDeque<Action>,
    channel: Option<Dam>,
    mechanisms: Option<machines::Machines>,
    tick: u32,
}

pub struct Update {
    pub events: Vec<Value>,
    pub bodies: Vec<ReleasedBody>,
    /// Optional prefix of body-aligned world application points (m) and
    /// momentum transfers (N·s). A missing entry carries zero impulse.
    pub impulses: Vec<([f64; 3], [f64; 3])>,
}
impl Session {
    /// Mutable native regions controlled by installed machinery.
    pub fn reserved_mechanism(&self, cell: Cell) -> bool {
        self.mechanisms.as_ref().is_some_and(|m| m.reserved(cell))
    }

    /// One finite-volume clock at a time. A local water worker must
    /// not move authored reservoir cells out from under a running pump.
    pub fn owns_water(&self) -> bool {
        self.has_channel() || self.mechanisms.as_ref().is_some_and(machines::Machines::owns_water)
    }

    pub fn has_channel(&self) -> bool {
        self.channel.is_some()
    }

    /// Even a currently dry outlet must remain open for future flow.
    pub fn reserved_water_endpoint(&self, cell: Cell) -> bool {
        self.channel.as_ref().is_some_and(|dam| {
            let water = dam.simulation();
            water.is_source(cell) || water.is_outlet(cell)
        })
    }

    /// Number of completed schedule and channel ticks.
    pub fn completed_ticks(&self) -> u32 {
        self.tick
    }

    /// Structural edits can synchronously search a large connected component.
    /// Hosts with a display may prepare one such tick on a snapshot.
    pub fn structural_tick_due(&self) -> bool {
        self.actions
            .iter()
            .take_while(|a| a.tick() == self.tick)
            .any(|a| matches!(a, Action::Remove { .. } | Action::Load { .. } | Action::Blast { .. }))
    }

    /// Query batches are bounded separately from project content, so a tool
    /// can request a small subset of a dense scene at a tick boundary.
    pub fn inspect(&self, world: &World, input: impl Read) -> Result<Value> {
        let mut bytes = Vec::new();
        input
            .take(65537)
            .read_to_end(&mut bytes)
            .map_err(|e| e.to_string())?;
        if bytes.len() > 65536 {
            return Err("query file exceeds 64 KiB".into());
        }
        let batch: Vec<Query> = serde_json::from_slice(&bytes).map_err(|e| e.to_string())?;
        if batch.len() > 64 {
            return Err("query batch exceeds 64 operations".into());
        }
        batch
            .into_iter()
            .map(|query| self.query(world, query))
            .collect::<Result<Vec<_>>>()
            .map(Value::Array)
    }
    /// A bounded sample of rigid motion, supplied by the simulation host.
    /// IDs are scoped to a run. Use part IDs to address authored geometry.
    pub fn motion_sample(poses: impl Iterator<Item = (u64, [f64; 3], [f32; 4], bool)>) -> Value {
        Value::Array(
            poses
                .take(64)
                .map(|(id, center_m, xyzw, resting)| {
                    json!({
                        "run_id":id,"center_m":center_m,"rotation_xyzw":xyzw,"resting":resting
                    })
                })
                .collect(),
        )
    }
    pub fn describe(&self) -> Value {
        let c = self.origin;
        let channel=self.channel.as_ref().map(|dam|{
            let b=dam.balance();
            json!({"stored":b.stored,"supplied":b.supplied,"escaped":b.escaped,"downstream":b.downstream,"conserved":b.conserved()})
        });
        let mut info = json!({"tick":self.tick,"origin":[c.x,c.y,c.z],"placed":self.placed,"remaining_actions":self.actions.len(),"channel":channel,
            "authored_parts":self.parts.keys().collect::<Vec<_>>()});
        if let Some(m) = &self.mechanisms {
            info["mechanisms"] = m.describe();
        }
        info
    }
    /// Advance one 60 Hz project tick. A changed world can invalidate an authored
    /// action. Report that conflict instead of destroying replacement material.
    pub fn step(&mut self, world: &mut World) -> Result<Update> {
        let mut bodies = Vec::new();
        let mut events = Vec::new();
        let mut impulses = Vec::new();
        let tick = self.tick;
        while self.actions.front().is_some_and(|a| a.tick() == tick) {
            match self.actions.pop_front().unwrap() {
                Action::Remove { id, .. } => {
                    let part = self.parts.get(&id).ok_or("part absent")?;
                    match part.preview_remove(world, Cell::default(), QuarterTurn::Zero) {
                        Ok(edit) => {
                            let cut: Vec<_> = edit.changes().iter().map(|c| c.cell).collect();
                            History::default()
                                .apply(world, edit)
                                .map_err(|e| e.to_string())?;
                            let (rocks, freed) = world.excavate_loaded(&cut);
                            events.push(json!({"tick":tick,"removed":id,"cells":cut.len(),"released":freed.len()+rocks.len()}));
                            bodies.extend(freed.into_iter().map(ReleasedBody::from));
                            bodies.extend(rocks.into_iter().map(ReleasedBody::from));
                            self.parts.remove(&id);
                        }
                        Err(e) => {
                            events.push(json!({"tick":tick,"conflict":id,"error":e.to_string()}))
                        }
                    }
                }
                Action::Load {
                    at, axis, newtons, ..
                } => {
                    let cell = offset(self.origin, at)?;
                    let axis = if axis == "x" {
                        BeamAxis::X
                    } else {
                        BeamAxis::Z
                    };
                    let loads = [BeamLoad { cell, newtons }];
                    if let Some(s) = world.inspect_beam(cell, axis, &loads) {
                        let mut count = 0;
                        if let Some((_, rocks, plants)) = world.fracture_beam(cell, axis, &loads) {
                            count = rocks.len() + plants.len();
                            bodies.extend(rocks.into_iter().map(ReleasedBody::from));
                            bodies.extend(plants.into_iter().map(ReleasedBody::from));
                        }
                        events.push(json!({"tick":tick,"newtons":newtons,"mode":format!("{:?}",s.mode),"utilization":s.utilization,"failed":s.utilization>1.,"released":count,"section":[s.cell.x,s.cell.y,s.cell.z],"moment_nm":s.moment_nm,"shear_n":s.shear_n}));
                    } else {
                        events.push(
                            json!({"tick":tick,"error":"no supported rectangular beam","at":at}),
                        )
                    }
                }
                Action::Blast { at, radius, impulse_ns, .. } => {
                    match self.blast(world, at, radius, impulse_ns) {
                        Ok(update) => {
                            impulses.resize(bodies.len(), ([0.; 3], [0.; 3]));
                            impulses.extend(update.impulses);
                            events.extend(update.events);
                            bodies.extend(update.bodies);
                        }
                        Err(e) => events.push(json!({"tick":tick,"conflict":"blast","error":e})),
                    }
                }
                Action::Breach { .. } => {
                    let dam = self.channel.as_ref().ok_or("missing channel")?;
                    events.push(match dam.breach_published(world) {
                        Ok(removed) => json!({"tick":tick,"breach_cells":removed}),
                        Err(e) => json!({"tick":tick,"conflict":"breach","error":e}),
                    });
                }
            }
        }
        if let Some(dam) = self.channel.as_mut() {
            if !dam.step_published(world)?.conserved() {
                return Err("channel lost volume".into());
            }
        }
        if let Some(m) = &mut self.mechanisms {
            if m.step(world)? {
                events.push(json!({"tick":tick,"mechanisms":"stopped after external edit"}));
            }
        }
        self.tick = self.tick.checked_add(1).ok_or("tick counter overflow")?;
        Ok(Update { events, bodies, impulses })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use frontier_world::{FbmParams, FbmRecipe, FbmTerrain};

    fn fresh(seed: u64) -> World {
        let source = FbmTerrain::new(
            seed,
            FbmParams {
                recipe: FbmRecipe::Eroded,
                ..Default::default()
            },
        )
        .unwrap();
        World::from_fbm_terrain(source.with_native_detail().with_physical_waterfalls())
            .with_vegetation()
            .with_module_flora(true)
    }

    #[test]
    fn highlands_project_uses_native_anchor_and_queries_live_gate() {
        let read = || Project::read(include_bytes!("../../examples/highlands.json").as_slice()).unwrap();
        let project = read();
        assert!(project.is_highlands());
        let mut world = World::highlands(project.seed);
        let mut session = project.mount(&mut world).unwrap();
        assert_eq!(session.origin, Cell { x: 53204, y: 3186, z: -94419 });
        let inspect = |session: &Session, world: &World| {
            session.inspect(world, include_bytes!("../../examples/highlands-queries.json").as_slice()).unwrap()
        };
        let before = inspect(&session, &world);
        assert_eq!(before[1]["result"]["material"], "wood");
        assert_eq!(before[3]["result"]["materials"]["wood"], 512);
        assert!(before[4]["result"]["kg"].as_f64().unwrap() > 0.);
        for _ in 0..181 { session.step(&mut world).unwrap(); }
        let after = inspect(&session, &world);
        assert_eq!(after[1]["result"]["material"], "air");
        assert_eq!(after[3]["result"]["materials"]["air"], 512);
        assert!(after[4]["result"].is_null());
        assert!(read().mount(&mut fresh(world.seed())).is_err());
    }

    #[test]
    fn field_tunnel_leaves_no_central_footing() {
        let manifest = json!({
            "version":1, "seed":6401777571733596131u64, "site":[5360,7024],
            "eye":[9,7,11], "target":[0,5,0],
            "parts":[{"id":"arch","at":[-1,32,0],"size":[3,1,1],"material":"stone",
                "foundation":true, "field":{
                    "union":[{"center":[0,0,0],"radii":[1,1,1]}],
                    "subtract":[{"center":[0,0,0],"radii":[0.01,1,1]}]
                }}]
        });
        let project = Project::read(manifest.to_string().as_bytes()).unwrap();
        let mut world = fresh(project.seed);
        let session = project.mount(&mut world).unwrap();
        for y in [31, 32] {
            for x in [-1, 0, 1] {
                let c = offset(session.origin, [x, y, 0]).unwrap();
                let expected = if x == 0 {
                    Material::Air
                } else {
                    Material::Stone
                };
                assert_eq!(world.material(c), expected);
            }
        }
    }

    #[test]
    fn same_payload_breaks_only_after_support_loss() {
        let manifest = include_str!("../../examples/bridge.json");
        let project = Project::read(manifest.as_bytes()).unwrap();
        let mut world = fresh(project.seed);
        let mut scene = project.mount(&mut world).unwrap();
        let mut log = vec![];
        for _ in 0..181 {
            let update = scene.step(&mut world).unwrap();
            log.extend(update.events);
        }
        assert_eq!(log.len(), 3);
        assert_eq!(log[0]["failed"], false, "{log:?}");
        assert_eq!(log[1]["removed"], "pier", "{log:?}");
        assert_eq!(log[2]["failed"], true, "{log:?}");
        assert!(log[2]["released"].as_u64().unwrap() > 0);
    }
    #[test]
    fn gate_replacement_before_breach_keeps_the_entire_gate_intact() {
        let project = Project::read(include_bytes!("../../examples/dam.json").as_slice()).unwrap();
        let mut world = fresh(project.seed);
        let mut scene = project.mount(&mut world).unwrap();
        for _ in 0..120 {
            scene.step(&mut world).unwrap();
        }
        let channel = scene.channel.as_ref().unwrap().simulation().origin();
        let first = offset(channel, [8, 4, 3]).unwrap();
        let last = offset(channel, [8, 11, 6]).unwrap();
        world.set(last, Material::Wood);
        let update = scene.step(&mut world).unwrap();
        assert_eq!(update.events[0]["conflict"], "breach");
        assert_eq!(world.material(first), Material::Stone);
        assert_eq!(world.material(last), Material::Wood);
        assert_eq!(scene.describe()["remaining_actions"], 0);
    }

    #[test]
    fn failure_during_mount_does_not_publish_staged_edits() {
        let manifest =
            include_str!("../../examples/dam.json").replace("[-12,16,-5]", "[-12,14,-5]");
        let project = Project::read(manifest.as_bytes()).unwrap();
        let mut world = fresh(project.seed);
        let rev = world.revision();
        assert!(project
            .mount(&mut world)
            .err()
            .unwrap()
            .contains("channel needs"));
        assert_eq!(world.revision(), rev);
        assert_eq!(world.terrain_edits().len(), 0);
        let project = Project::read(include_bytes!("../../examples/dam.json").as_slice()).unwrap();
        let mut scene = project.mount(&mut world).unwrap();
        let mut observed = false;
        for _ in 0..180 {
            scene.step(&mut world).unwrap();
            let b = scene.channel.as_ref().unwrap().balance();
            assert!(b.conserved());
            observed |= b.downstream > 0;
        }
        assert!(observed);
    }
}
