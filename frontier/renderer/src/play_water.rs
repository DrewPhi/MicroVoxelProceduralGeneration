//! Local interaction on top of the generated water table. All solid and wet
//! occupancy still belongs to World, including the results of the fluid steps.
use frontier_world::{
    fluid::{FluidConfig, FluidRegion, FluidWorld, FLUID_CAPACITY},
    terrain::SurfaceFlow, voxel_size, Cell, Material, World,
};
use glam::{DVec3, Vec3Swizzles};
use std::{
    collections::{BTreeSet, HashMap},
    sync::{Arc, mpsc::{self, Receiver, SyncSender}},
};

#[path = "water_impacts.rs"]
mod impact;
pub(crate) use impact::{near_eye, WaterSweep};

pub(crate) const WAVE_SIDE: usize = 64;
const WAVE_PITCH: f64 = 0.125;
const WAVE_TICK: f32 = 1. / 60.;
const FLOW_TICK: f32 = 0.1;
const FLOW_PERIOD: u64 = crate::physics::HZ / 10;
const TILE: i64 = 16;
const FLOW_TILES: usize = 8;
const NEIGHBORS: [[i64; 3]; 6] = [
    [1, 0, 0],
    [-1, 0, 0],
    [0, 1, 0],
    [0, -1, 0],
    [0, 0, 1],
    [0, 0, -1],
];

fn offset(c: Cell, d: [i64; 3]) -> Cell {
    Cell {
        x: c.x + d[0],
        y: c.y + d[1],
        z: c.z + d[2],
    }
}

/// Find the surface of the layer intersecting the body or object. The common
/// column case needs only a handful of probes even at the bottom of a lake.
pub(crate) fn surface(world: &World, position: DVec3, bottom: f64) -> Option<f64> {
    let meters = voxel_size();
    let start = Cell::from_meters([position.x, bottom + 0.002, position.z]);
    let column = world.column(start.x, start.z);
    let near = start.y - 1..=start.y + (0.30 / meters).ceil() as i64;
    let wet = near
        .into_iter()
        .find(|&y| column.material(y) == Material::Water)?;
    column.water_top(wet).map(|end| end as f64 * meters)
}

pub fn surface_flow(world: &World, point: DVec3, stage: Option<f64>) -> SurfaceFlow {
    if world.is_highlands() {
        if let Some([head, lip, _]) = world.highlands_spring {
            let c = Cell::from_meters(point.to_array());
            if let Some(basin) = &world.highlands_watershed {
                return stage.map_or_else(SurfaceFlow::default, |h| basin.surface_flow(c, h));
            }
            if (head.z-11..=lip.z).contains(&c.z) && (c.x-lip.x).abs()<=16
                && (lip.y-6..=head.y+32).contains(&c.y) && stage.is_some_and(|s| s>0.) {
                let grade = (head.y-lip.y) as f64 / (lip.z-head.z) as f64;
                return SurfaceFlow { downhill_grade: [0.,grade], velocity_mps:[0.,1.4] };
            }
        }
        return SurfaceFlow::default();
    }
    let Some((terrain, stage)) = world.fbm_terrain().zip(stage) else {
        return SurfaceFlow::default();
    };
    let cell = Cell::from_meters(point.to_array());
    terrain.surface_flow([cell.x, cell.z], stage)
}

pub(crate) struct Waves {
    origin: [i64; 2],
    stage: f64,
    elevation: Vec<f32>,
    velocity: Vec<f32>,
    depth: Vec<f32>,
    scroll_buffer: Vec<f32>,
    current: [f64;2],
    grade: [f64;2],
    age: f32,
    clock: f32,
    depth_source: Option<World>,
    frame: u64,
    contacts: u64,
}

impl Default for Waves {
    fn default() -> Self {
        let cells = WAVE_SIDE * WAVE_SIDE;
        Self {
            origin: [0; 2],
            stage: 0.,
            elevation: vec![0.; cells],
            velocity: vec![0.; cells],
            depth: vec![0.; cells],
            scroll_buffer: vec![0.; cells],
            current: [0.;2],
            grade: [0.;2],
            age: 10.,
            clock: 0.,
            depth_source: None,
            frame: 0,
            contacts: 0,
        }
    }
}

impl Waves {
    pub fn active(&self) -> bool {
        self.age < 4.
    }
    pub fn frame(&self) -> u64 {
        self.frame
    }
    pub fn contacts(&self) -> u64 {
        self.contacts
    }
    pub fn meters(&self) -> [f64; 2] {
        self.origin.map(|c| c as f64 * WAVE_PITCH)
    }
    pub fn stage(&self) -> f64 {
        self.stage
    }
    pub fn grade(&self) -> [f64; 2] {
        self.grade
    }
    fn stage_at(&self, point: [f64; 2]) -> f64 {
        let origin = self.meters();
        self.stage - (point[0] - origin[0]) * self.grade[0] - (point[1] - origin[1]) * self.grade[1]
    }
    pub fn values(&self) -> &[f32] {
        &self.elevation
    }

    pub fn contact(&mut self, world: &World, point: DVec3, stage: f64, strength: f32, radius: f64) {
        let flow = surface_flow(world, point, Some(stage));
        self.current = flow.velocity_mps;
        let p = [point.x, point.z].map(|m| (m / WAVE_PITCH).floor() as i64);
        let local = [p[0] - self.origin[0], p[1] - self.origin[1]];
        let stage_error = (stage - self.stage_at([point.x, point.z])).abs();
        let fresh = !self.active() || stage_error > 0.5;
        // The half-patch span converts a slope error into a surface-height
        // error. Refit on bends while preserving the existing disturbance.
        let refit = fresh || stage_error > WAVE_PITCH
            || (0..2).any(|i| (flow.downhill_grade[i] - self.grade[i]).abs()
                * WAVE_PITCH * WAVE_SIDE as f64 * 0.5 > WAVE_PITCH);

        if refit
            || local
                .into_iter()
                .any(|v| !(12..WAVE_SIDE as i64 - 12).contains(&v))
        {
            let start = p.map(|v| v - WAVE_SIDE as i64 / 2);
            let reuse_depth = !refit && self.invalidate_depth_edits(world);
            if fresh {
                self.elevation.fill(0.);
                self.velocity.fill(0.);
            } else {
                let shift = [start[0] - self.origin[0], start[1] - self.origin[1]];
                scroll_wave_field(&mut self.elevation, &mut self.scroll_buffer, shift, 0.);
                scroll_wave_field(&mut self.velocity, &mut self.scroll_buffer, shift, 0.);
                if reuse_depth {
                    scroll_wave_field(&mut self.depth, &mut self.scroll_buffer, shift, -1.);
                }
            }
            let new_origin = start.map(|v| v as f64 * WAVE_PITCH);
            self.stage = if refit {
                self.grade = flow.downhill_grade;
                stage + (point.x - new_origin[0]) * self.grade[0] + (point.z - new_origin[1]) * self.grade[1]
            } else {
                self.stage_at(new_origin)
            };
            self.origin = start;
            self.refresh(world, reuse_depth);
        } else {
            self.apply_edits(world);
        }
        self.deposit(point, strength, radius);
    }

    fn fits(&self, point: DVec3) -> bool {
        let [x, z] = [point.x, point.z].map(|v| (v / WAVE_PITCH).floor() as i64);
        wave_index(x - self.origin[0], z - self.origin[1]).is_some()
            && (point.y - self.stage_at([point.x, point.z])).abs() < WAVE_PITCH
    }

    fn deposit(&mut self, point: DVec3, strength: f32, radius: f64) {
        let p = [point.x, point.z].map(|m| (m / WAVE_PITCH).floor() as i64);
        let radius = (radius / WAVE_PITCH).max(1.);
        let extent = (radius * 2.).ceil() as i64;
        for z in -extent..=extent {
            for x in -extent..=extent {
                if let Some(i) = wave_index(p[0] - self.origin[0] + x, p[1] - self.origin[1] + z) {
                    if self.depth[i] > 0. {
                        let q = ((x * x + z * z) as f64 / (radius * radius)) as f32;
                        // Depress the footprint and lift its rim. The impulse
                        // has approximately zero mean over open water.
                        self.velocity[i] += strength * (q - 1.) * (-q).exp();
                    }
                }
            }
        }
        self.age = 0.;
        self.contacts += 1;
    }

    // The depth field follows the same cell centers when its window scrolls.
    // Query only overrides in this 8 m footprint, including reverted cells
    // from the preceding snapshot. A large excavation elsewhere costs no
    // canonical column samples here.
    fn invalidate_depth_edits(&mut self, world: &World) -> bool {
        let Some(previous) = self.depth_source.as_ref() else { return false };
        if !world.shares_terrain_source_lineage(previous) { return false; }
        if previous.revision() == world.revision() { return true; }
        let edge = voxel_size();
        let min = self.meters().map(|v| (v / edge).floor() as i64);
        let max = self.meters().map(|v| ((v + WAVE_SIDE as f64 * WAVE_PITCH) / edge).ceil() as i64);
        let mut columns = BTreeSet::new();
        for cell in previous.edit_boundaries_in_columns(min,max).into_iter().chain(world.edit_boundaries_in_columns(min,max)) {
            columns.insert((cell.x,cell.z));
        }
        for (x,z) in columns {
            let range = |c:i64, start:i64| {
                let index = |coord:i64| ((coord as f64 * edge / WAVE_PITCH - 0.5).ceil() as i64 - start)
                    .clamp(0,WAVE_SIDE as i64) as usize;
                index(c)..index(c+1)
            };
            for row in range(z,self.origin[1]) {
                let r=range(x,self.origin[0]);
                self.depth[row*WAVE_SIDE+r.start..row*WAVE_SIDE+r.end].fill(-1.);
            }
        }
        true
    }

    pub fn apply_edits(&mut self, world: &World) {
        if self.active() && self.depth_source.as_ref().is_some_and(|w| w.revision()!=world.revision()
            || !w.shares_terrain_source_lineage(world)) {
            let reused=self.invalidate_depth_edits(world);
            self.refresh(world,reused);
        }
    }

    fn refresh(&mut self, world: &World, reuse_depth: bool) {
        let edge = voxel_size();
        for i in 0..self.depth.len() {
            if reuse_depth && self.depth[i] >= 0. { continue; }
            let [x, z] = [i % WAVE_SIDE, i / WAVE_SIDE];
            let point = [self.origin[0] + x as i64, self.origin[1] + z as i64]
                .map(|v| (v as f64 + 0.5) * WAVE_PITCH);
            let stage = self.stage_at(point);
            let y = (stage / edge).ceil() as i64 - 1;
            let [x, z] = point.map(|v| (v / edge).floor() as i64);
            let col = world.column(x, z);
            // Allow connected river cells one or two native steps away from
            // the emitter's stage, without crossing a dry bank.
            let wet = [0, -1, 1, -2, 2].into_iter().map(|d| y+d)
                .find(|&cell| col.material(cell) == Material::Water);
            self.depth[i] = wet.map_or(0., |top| {
                // An excavated shelf or an air gap beneath a waterfall can
                // separate wet layers in the same column.
                let limit=(0.80/edge).ceil() as i64 + 2;
                let bottom=(1..=limit).map(|d| top-d)
                    .find(|&cell| col.material(cell)!=Material::Water);
                bottom.map_or(0.80,|cell| (stage-(cell+1) as f64*edge).clamp(0.06,0.80)) as f32
            });
            if wet.is_none() {
                self.elevation[i] = 0.;
                self.velocity[i] = 0.;
            }
        }
        self.depth_source = Some(world.clone());
    }

    pub fn advance(&mut self, dt: f32) {
        if !self.active() {
            return;
        }
        self.age += dt;
        if !self.active() { self.depth_source = None; }
        self.clock = (self.clock + dt).min(4. * WAVE_TICK);
        while self.clock >= WAVE_TICK {
            self.clock -= WAVE_TICK;
            if self.current != [0.;2] {
                advect(&mut self.elevation, &self.depth, &mut self.scroll_buffer, self.current);
                advect(&mut self.velocity, &self.depth, &mut self.scroll_buffer, self.current);
            }
            for z in 1..WAVE_SIDE - 1 {
                for x in 1..WAVE_SIDE - 1 {
                    let i = z * WAVE_SIDE + x;
                    let d = self.depth[i];
                    if d == 0. {
                        continue;
                    }
                    let h = self.elevation[i];
                    let mut divergence = 0.;
                    for j in [i - 1, i + 1, i - WAVE_SIDE, i + WAVE_SIDE] {
                        divergence += d.min(self.depth[j]) * (self.elevation[j] - h);
                    }
                    let rim = x.min(z).min(WAVE_SIDE - 1 - x).min(WAVE_SIDE - 1 - z);
                    let damping = if rim < 6 {
                        0.88 + rim as f32 * 0.015
                    } else {
                        0.986
                    };
                    self.velocity[i] = (self.velocity[i]
                        + WAVE_TICK * 9.81 / (WAVE_PITCH as f32).powi(2) * divergence)
                        * damping;
                }
            }
            for (height, speed) in self.elevation.iter_mut().zip(&self.velocity) {
                *height = (*height + speed * WAVE_TICK) * 0.997;
            }
            self.frame = self.frame.wrapping_add(1);
        }
    }
}

// Upwind transport of a contact disturbance on the wet local stencil.
// At 5 m/s and 60 Hz the sum of the two Courant numbers stays below one.
fn advect(field: &mut Vec<f32>, depth: &[f32], scratch: &mut Vec<f32>, flow: [f64;2]) {
    std::mem::swap(field,scratch);
    field.fill(0.);
    let [cx,cz] = flow.map(|v| (v*f64::from(WAVE_TICK)/WAVE_PITCH) as f32);
    let n = WAVE_SIDE;
    for z in 1..n-1 {
        for x in 1..n-1 {
            let i=z*n+x;
            if depth[i] <= 0. { continue; }
            let ix=if cx>0. {i-1} else {i+1};
            let iz=if cz>0. {i-n} else {i+n};
            let v=scratch[i];
            let dx=if depth[ix]>0. {scratch[ix]-v} else {0.};
            let dz=if depth[iz]>0. {scratch[iz]-v} else {0.};
            field[i]=v+cx.abs()*dx+cz.abs()*dz;
        }
    }
}

// Retain the exact world-aligned wave and depth samples in the overlap.
fn scroll_wave_field(field: &mut Vec<f32>, scratch: &mut Vec<f32>, shift: [i64; 2], outside: f32) {
    std::mem::swap(field, scratch);
    field.fill(outside);
    let n = WAVE_SIDE as i64;
    let x0 = (-shift[0]).clamp(0,n);
    let x1 = (n-shift[0]).clamp(0,n);
    if x1 <= x0 { return; }
    for z in (-shift[1]).clamp(0,n)..(n-shift[1]).clamp(0,n) {
        let target = (z*n+x0) as usize;
        let source = ((z+shift[1])*n+x0+shift[0]) as usize;
        let len = (x1-x0) as usize;
        field[target..target+len].copy_from_slice(&scratch[source..source+len]);
    }
}

fn wave_index(x: i64, z: i64) -> Option<usize> {
    let limit = 0..WAVE_SIDE as i64;
    (limit.contains(&x) && limit.contains(&z)).then(|| z as usize * WAVE_SIDE + x as usize)
}

#[derive(Clone)]
struct LocalFlow {
    fluid: FluidWorld,
    activation: BTreeSet<FluidRegion>,
    // Derived from the queue and persistent cell budget. Recheck only
    // when new edits can add a candidate, or on checkpoint restore.
    history_blocked: bool,
}

impl Default for LocalFlow {
    fn default() -> Self {
        Self {
            fluid: FluidWorld::new(FluidConfig {
                max_loaded_cells: FLOW_TILES * TILE.pow(3) as usize,
                ..FluidConfig::default()
            }),
            activation: BTreeSet::new(),
            history_blocked: false,
        }
    }
}

#[path="local_flow_save.rs"]
mod local_flow_save;
#[path = "surface_save.rs"]
mod surface_save;

// The viewer retains a read-only pre-step image until commit. If the
// worker disappears, the original mass, activation and edit history still
// belong to this transaction, including edits undone during the step.
#[derive(Clone)]
struct FlowRequest {
    state: Box<LocalFlow>,
    deferred: Vec<Cell>,
    world: World,
    previous: World,
    eye: DVec3,
}

type FlowWorker = (SyncSender<Arc<FlowRequest>>, Receiver<FlowResult>);

struct FlowResult {
    state: Box<LocalFlow>,
    changed: Vec<(Cell, bool)>,
    awake: bool,
    transfers: usize,
}

#[derive(Default)]
pub(crate) struct Interactions {
    caves: crate::highlands_play::CaveSurvey,
    pub waves: Waves,
    pub motion: crate::voxel_waves::Surface,
    pub voxels: crate::water_voxels::WaterVoxels,
    pub falls: Option<crate::water_voxels::FallWorker>,
    pub rubble: crate::mining::session::RubbleBed,
    impact:impact::Detector,
    wet: f64,
    foot_clock: f32,
    left_step: bool,
    observed: Option<World>,
    local: Option<Box<LocalFlow>>,
    deferred: Vec<Cell>,
    worker: Option<FlowWorker>,
    flight: Option<Arc<FlowRequest>>,
    awake: bool,
    clock: f32,
    timeline: crate::physics::Clock,
    pub flow_transfers: usize,
}

impl Interactions {
    /// Only surveyed channel water may be displaced by a creative placement.
    /// A pending worker holds a private pre-edit snapshot. The terrain change
    /// below rejects its stale answer, so stage displacement on the rollback
    /// state as well as on the normal idle path.
    pub(crate) fn place_channel_stone(&mut self, world: &mut World, c: Cell) -> crate::Result<()> {
        if !in_channel(world, c) || !world.contains_water(c) {
            return Err("The surveyed water cell is no longer wet".into());
        }
        let observed = self.observed.get_or_insert_with(|| world.clone());
        if !world.shares_terrain_source_lineage(observed) {
            return Err("The water survey belongs to another world".into());
        }
        let local = if let Some(job) = &mut self.flight {
            &mut Arc::make_mut(job).state
        } else {
            self.local.get_or_insert_with(Default::default)
        };
        local.fluid.displace_supplied(c)?;
        local.activation.insert(region_at(c));
        self.deferred.push(c);
        self.awake = true;
        world.set(c, Material::Stone);
        // A former wet override hidden by the new stone must not reappear
        // on mining and double count the displaced mass.
        world.set_fluid_occupancy([(c, false)]);
        Ok(())
    }

    pub fn player(
        &mut self,
        world: &World,
        before: DVec3,
        after: DVec3,
        wet: f64,
        stage: Option<f64>,
        dt: f32,
    ) {
        let mut movement = after - before;
        let coupled = crate::physics::enabled() && physical_surface(world);
        if coupled && wet > 0.04 && dt > 0. && stage.is_some() {
            // The walker receives advection from these same faces. A fully
            // immersed passive rider must not feed that speed back as thrust.
            let [u, v] = crate::medium::character(world, Some(self), before).current;
            movement -= DVec3::new(u, 0., v) * f64::from(dt);
        }
        self.foot_clock = (self.foot_clock - dt).max(0.);
        if let Some(stage) = stage.filter(|&y| (y - after.y).abs() < 2.0) {
            let entering = self.wet < 0.06 && wet > 0.08;
            let moving = movement.xz().length() > f64::from(dt) * 0.14
                || movement.y.abs() > f64::from(dt) * 0.24;
            if moving && wet > 0.04 && physical_surface(world) && dt > 0. {
                let v = movement.as_vec3() / dt;
                let area = 0.32 * (wet as f32 * 1.7).min(0.48);
                let momentum = v.clamp_length_max(5.) * (500. * area * v.length().min(5.) * dt);
                let base = if world.is_highlands() {
                    // The connected run at the feet can be under a roof.
                    stage
                } else {
                    let c = Cell::from_meters(after.to_array());
                    world.column(c.x, c.z).terrain_column()
                        .map_or(stage, |c| c.visible_top as f64 * voxel_size())
                };
                self.motion.push(world, after, base, momentum, 0.19);
            }
            let walking = !coupled || (wet < 0.80 &&
                (after - before).xz().length() > f64::from(dt) * 0.14);
            if entering || (walking && wet > 0.04 && moving && self.foot_clock == 0.) {
                let speed = (movement.length() / f64::from(dt.max(0.001))) as f32;
                let impulse = (0.20 + 0.17 * speed + if entering { 0.25 } else { 0. }).min(1.8);
                let travel = movement.xz().normalize_or_zero();
                let side = if self.left_step { -1. } else { 1. };
                let foot = if entering || wet > 0.80 { after } else {
                    after + DVec3::new(travel.y,0.,-travel.x) * (0.14 * side)
                };
                let radius=0.16+0.11*wet;
                if physical_surface(world) {
                    self.motion.contact(world, foot, stage, impulse, radius);
                } else {
                    self.waves.contact(world, foot, stage, impulse, radius);
                }
                self.left_step = !self.left_step;
                self.foot_clock = (0.52 / speed.max(1.)).clamp(0.15,0.44);
            }
        }
        self.wet = wet;
    }

    pub fn impacts<'a>(&mut self, world: &World, eye: DVec3, sweeps: impl Iterator<Item=WaterSweep<'a>>) {
        let motion = physical_surface(world).then_some(&mut self.motion);
        self.impact.impacts(&mut self.waves, motion, world, eye, sweeps);
    }

    fn rollback_flow(&mut self, world: &World) {
        let Some(job) = self.flight.take() else { return; };
        if !world.shares_terrain_source_lineage(&job.world) {
            *self = Self { observed: Some(world.clone()), ..Default::default() };
            return;
        }
        let job = Arc::unwrap_or_clone(job);
        self.local = Some(job.state);
        self.deferred.extend(job.deferred);
        self.deferred.extend(job.world.changed_terrain_overrides(&job.previous));
        self.deferred.sort_unstable();
        self.deferred.dedup();
        self.observed = Some(job.world);
        self.awake = true;
        self.timeline.debt = self.timeline.debt.max(FLOW_PERIOD);
        self.clock = FLOW_TICK;
    }

    fn abandon_worker(&mut self, world: &World) {
        self.worker = None;
        self.rollback_flow(world);
    }

    fn publish_flow(&mut self, world: &mut World, result: FlowResult) {
        let Some(job) = self.flight.as_ref() else { return; };
        if !world.shares_source_lineage(&job.world) || !world.shares_terrain_edits(&job.world) {
            self.rollback_flow(world);
            return;
        }
        self.flight = None;
        if crate::physics::enabled() {
            // Commit only on publication. A pending, stale or refused job
            // retains its entire admission in the shared time base.
            let committed = self.timeline.take(FLOW_PERIOD);
            debug_assert_eq!(committed, 1);
            if !result.awake {
                // No solver work remains. Never charge elapsed idle time
                // to a future excavation in a newly activated tile.
                self.timeline = Default::default();
            }
        }
        self.local = Some(result.state);
        world.set_fluid_occupancy(result.changed);
        self.awake = result.awake;
        self.flow_transfers += result.transfers;
    }

    pub fn flow(&mut self, world: &mut World, eye: DVec3, dt: f32) {
        if world.is_highlands() { self.caves.observe(world, eye); }
        let previous = self.observed.get_or_insert_with(|| world.clone());
        if !world.shares_terrain_source_lineage(previous) {
            // A result from a different world cannot publish into this one.
            *self = Self { observed: Some(world.clone()), ..Default::default() };
            return;
        }
        if self.flight.is_some() {
            match self.worker.as_ref().map(|(_, rx)| rx.try_recv()) {
                Some(Ok(value)) => self.publish_flow(world, value),
                Some(Err(mpsc::TryRecvError::Empty)) => {}
                None | Some(Err(mpsc::TryRecvError::Disconnected)) => self.abandon_worker(world),
            }
        }
        let previous = self.observed.as_ref().unwrap();
        // Crash excavations can be thousands of cells. Both the exact edit
        // diff and neighboring wet/solid queries belong on the fluid worker.
        let timed = crate::physics::enabled();
        // Older saves could sleep with eight nearby tiles and a queued
        // breach. Only a refused history allocation needs to wait for edits.
        let pending = !self.awake && self.local.as_ref().is_some_and(|tile| {
            !tile.activation.is_empty() && (!tile.history_blocked || tile.fluid.loaded_regions()
                .any(|r| DVec3::from_array(r.min.center_m()).distance_squared(eye) > 144.))
        });
        if !self.awake && !pending && !(timed && self.flight.is_some()) && self.deferred.is_empty()
            && world.shares_terrain_edits(previous)
        {
            return;
        }
        if timed {
            self.timeline.accrue(dt);
            if self.flight.is_some() || self.timeline.debt < FLOW_PERIOD {
                return;
            }
        } else {
            self.clock = (self.clock + dt).min(FLOW_TICK);
            if self.flight.is_some() || self.clock < FLOW_TICK {
                return;
            }
            self.clock = 0.;
        }
        if self.worker.is_none() {
            self.worker = flow_worker();
        }
        let Some((tx, _)) = &self.worker else {
            self.clock = FLOW_TICK;
            return;
        };
        let job = Arc::new(FlowRequest {
            previous: previous.clone(), world: world.clone(), eye,
            state: self.local.take().unwrap_or_default(),
            deferred: std::mem::take(&mut self.deferred),
        });
        self.flight = Some(job.clone());
        if tx.try_send(job).is_ok() {
            self.observed = Some(world.clone());
        } else {
            self.abandon_worker(world);
        }
    }
}

pub(crate) fn physical_surface(world: &World) -> bool {
    crate::voxel_waves::enabled() && world.fbm_terrain().is_some_and(|t|t.native_lattice_enabled())
}

pub(crate) fn in_channel(world: &World, c: Cell) -> bool {
    world.highlands_watershed.as_ref()
        .and_then(|w| w.water_span(c.x, c.z))
        .is_some_and(|[bottom, top]| (bottom..=top).contains(&c.y))
}

// The supplied jet already transports water across the +Z faces of its
// surveyed sill. Duplicating that transfer in a newly activated tile puts
// water in the first airborne cell and immediately obstructs the jet.
// A new breach through the floor or either bank remains a local flow path.
fn open_flow_face(world: &World, a: Cell, b: Cell) -> bool {
    let Some([_, lip, _]) = world.highlands_spring else { return true };
    if a.z == b.z || a.z.min(b.z) != lip.z {
        return true;
    }
    !in_channel(world, if a.z == lip.z { a } else { b })
}

fn region_at(c: Cell) -> FluidRegion {
    let min = Cell {
        x: c.x.div_euclid(TILE) * TILE,
        y: c.y.div_euclid(TILE) * TILE,
        z: c.z.div_euclid(TILE) * TILE,
    };
    FluidRegion::new(min, offset(min, [TILE; 3]))
}

// Compile-time selection for excavations and breaches, independent of surface waves.
type EarthBreachSolver = frontier_world::fluid::IntegerFlow;

fn flow_worker() -> Option<FlowWorker> {
    flow_worker_with::<EarthBreachSolver>()
}

fn flow_worker_with<S: frontier_world::fluid::BulkSolver>() -> Option<FlowWorker> {
    let (request, rx) = mpsc::sync_channel::<Arc<FlowRequest>>(1);
    let (result, complete) = mpsc::sync_channel(1);
    std::thread::Builder::new().name("frontier-local-flow".into()).spawn(move || {
        while let Ok(job) = rx.recv() {
            let FlowRequest { world, previous, eye, mut state, mut deferred } = (*job).clone();
            drop(job);
            deferred.extend(world.changed_terrain_overrides(&previous));
            deferred.sort_unstable();
            deferred.dedup();
            let LocalFlow { fluid, activation, history_blocked } = &mut *state;
            if !deferred.is_empty() {
                *history_blocked = false;
            }
            let loaded: Vec<_> = fluid.loaded_regions().collect();
            for region in loaded {
                if DVec3::from_array(region.min.center_m()).distance_squared(eye) > 144. {
                    fluid.unload_region(region);
                }
            }
            for c in deferred {
                if DVec3::from_array(c.center_m()).distance_squared(eye) >= 144. { continue; }
                let neighbors = NEIGHBORS.map(|d| offset(c, d));
                let touching = fluid.is_loaded(c) || fluid.has_displaced(c)
                    || neighbors
                        .iter()
                        .any(|&p| fluid.is_loaded(p) || world.material(p) == Material::Water);
                if touching {
                    fluid.notify_edit(c, world.material_without_fluid(c).is_blocking());
                    activation.insert(region_at(c));
                    for n in neighbors {
                        if world.material(n) == Material::Water || n.y < c.y {
                            activation.insert(region_at(n));
                        }
                    }
                }
            }
            activation.retain(|r| {
                !fluid.is_loaded(r.min)
                    && DVec3::from_array(r.min.center_m()).distance_squared(eye) <= 144.
            });
            // A history refusal must not block later dormant tiles. If all
            // eligible residents are busy, tick through their last sleep step.
            let mut pending = false;
            if !activation.is_empty() && !*history_blocked {
                let full = fluid.loaded_regions().count() >= FLOW_TILES;
                let sleepers: Vec<_> = fluid.loaded_regions()
                    .filter(|&r| full && fluid.region_asleep(r)).collect();
                // Check history even while every tile is busy. A checkpoint
                // rebuilds this decision from the persisted queue and cells.
                if let Some(region) = activation.iter().copied().find(|&r| fluid.fits_history(r)) {
                    // Never seal the supplying face to make room for a cut.
                    // At most six of eight aligned residents can share a face.
                    let distance = |r: &FluidRegion| {
                        r.min.x.abs_diff(region.min.x) + r.min.y.abs_diff(region.min.y)
                            + r.min.z.abs_diff(region.min.z)
                    };
                    let victim = sleepers.into_iter().filter(|r| distance(r) > TILE as u64)
                        .max_by_key(distance);
                    if full && victim.is_none() {
                        pending = true;
                    } else {
                        if let Some(old) = victim {
                            fluid.unload_region(old);
                        }
                        let mut columns = HashMap::new();
                        if fluid.load_region(region, |c| {
                            let col = columns
                                .entry((c.x, c.z))
                                .or_insert_with(|| world.column(c.x, c.z));
                            if col.material(c.y) == Material::Water {
                                FLUID_CAPACITY
                            } else {
                                0
                            }
                        }).is_ok() {
                            activation.remove(&region);
                            pending = !activation.is_empty();
                        }
                    }
                } else {
                    *history_blocked = true;
                }
            }
            let mut columns = HashMap::new();
            let step = fluid.step_with_solver::<S>(|c| {
                columns
                    .entry((c.x, c.z))
                    .or_insert_with(|| world.column(c.x, c.z))
                    .canonical_material_without_fluid(c.y)
                    .is_blocking()
            }, |a, b| open_flow_face(&world, a, b));
            let changed = step
                .changed
                .into_iter()
                .filter_map(|c| {
                    let wet = fluid.mass(c)? > 0;
                    let col = columns
                        .entry((c.x, c.z))
                        .or_insert_with(|| world.column(c.x, c.z));
                    ((col.material(c.y) == Material::Water) != wet).then_some((c, wet))
                })
                .collect();
            debug_assert!(fluid.diagnostics().conserved());
            let answer = FlowResult {
                changed,
                awake: fluid.diagnostics().awake_cells > 0 || pending,
                transfers: step.transfers,
                state,
            };
            if result.send(answer).is_err() {
                break;
            }
        }
    }).ok()?;
    Some((request, complete))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::walking::{WalkingCamera, EYE_HEIGHT};

    #[test]
    fn highlands_spring_breach_wakes_with_seven_or_eight_nearby_sleeping_tiles() {
        let c = Cell { x: 8, y: 8, z: 8 };
        let above = offset(c, [0, 1, 0]);
        let eye = DVec3::from_array(c.center_m());
        for loaded in [FLOW_TILES - 1, FLOW_TILES] {
            let mut world = World::empty(7);
            world.set(c, Material::Stone);
            world.set(above, Material::Water);
            world.set(offset(c, [0, -1, 0]), Material::Stone);
            for d in NEIGHBORS.into_iter().filter(|d| d[1] == 0) {
                world.set(offset(c, d), Material::Stone);
                world.set(offset(above, d), Material::Stone);
            }
            let mut local = LocalFlow::default();
            for i in 1..=loaded {
                let r = region_at(offset(c, [i as i64 * TILE, 0, 0]));
                local.fluid.load_region(r, |_| 0).unwrap();
            }
            for _ in 0..local.fluid.config().sleep_ticks {
                local.fluid.step(|_| false);
            }
            assert_eq!(local.fluid.diagnostics().awake_cells, 0);
            let mut water = Interactions {
                observed: Some(world.clone()),
                local: Some(Box::new(local)),
                ..Default::default()
            };
            assert_eq!(world.excavate_batch([c, above]), [c]);
            for _ in 0..16 {
                water.flow(&mut world, eye, FLOW_TICK);
                water.finish_local(&mut world).unwrap();
            }
            assert!(world.contains_water(c) && !world.contains_water(above));
            let local = water.local.as_ref().unwrap();
            let d = local.fluid.diagnostics();
            assert!(d.conserved() && d.resident_mass == u64::from(FLUID_CAPACITY));
            assert_eq!((d.dormant_mass, d.displaced_mass), (0, 0));
            assert_eq!(local.fluid.loaded_regions().count(), FLOW_TILES);
            assert!(local.activation.is_empty() && !water.awake);
        }
    }

    #[test]
    fn highlands_spring_full_history_still_admits_a_dormant_tile() {
        let mut world = World::empty(7);
        let c = Cell { x: 8, y: 0, z: 8 };
        let fresh = region_at(offset(c, [-TILE, 0, 0]));
        let saved = region_at(c);
        let mut local = LocalFlow::default();
        let fluid = &mut local.fluid;
        fluid.load_region(saved, |p| if p == c { 1 } else { 0 }).unwrap();
        fluid.unload_region(saved);
        for i in 1..=FLOW_TILES {
            let r = region_at(offset(c, [i as i64 * TILE, 0, 0]));
            fluid.load_region(r, |_| 0).unwrap();
        }
        fluid.set_config(FluidConfig {
            max_stored_cells: fluid.diagnostics().stored_cells,
            ..fluid.config()
        }).unwrap();
        local.activation.extend([fresh, saved]);
        let mut water = Interactions {
            observed: Some(world.clone()),
            local: Some(Box::new(local)),
            awake: true,
            ..Default::default()
        };
        let eye = DVec3::from_array(c.center_m());
        for _ in 0..16 {
            water.flow(&mut world, eye, FLOW_TICK);
            water.finish_local(&mut world).unwrap();
        }
        let local = water.local.as_ref().unwrap();
        assert!(local.fluid.is_loaded(c));
        assert_eq!(local.fluid.mass(c), Some(1));
        assert!(local.fluid.diagnostics().conserved());
        assert_eq!(local.fluid.loaded_regions().count(), FLOW_TILES);
        assert_eq!(local.activation, BTreeSet::from([fresh]));
        assert!(!water.awake);
        water.flow(&mut world, eye, FLOW_TICK);
        assert!(water.flight.is_none());
    }

    #[test]
    fn highlands_spring_breach_waits_for_a_slot_without_evicting_its_donor() {
        let c = Cell { x: TILE - 1, y: 8, z: 8 };
        let donor = offset(c, [1, 0, 0]);
        let eye = DVec3::from_array(c.center_m());
        let mut world = World::empty(7);
        world.set(donor, Material::Water);
        for p in [c, donor] {
            for d in [[0, -1, 0], [0, 0, -1], [0, 0, 1]] {
                world.set(offset(p, d), Material::Stone);
            }
        }
        world.set(offset(c, [-1, 0, 0]), Material::Stone);
        world.set(offset(donor, [1, 0, 0]), Material::Stone);
        let mut local = LocalFlow::default();
        for i in 0..FLOW_TILES {
            let r = region_at(offset(donor, [i as i64 * TILE, 0, 0]));
            local.fluid.load_region(r, |p| if p == donor { FLUID_CAPACITY } else { 0 }).unwrap();
        }
        for _ in 0..local.fluid.config().sleep_ticks {
            local.fluid.step(|p| world.material(p).is_blocking());
        }
        // An old checkpoint may have a valid pending breach with awake=false.
        local.activation.insert(region_at(c));
        let mut water = Interactions {
            observed: Some(world.clone()),
            local: Some(Box::new(local)),
            ..Default::default()
        };
        let mut bytes = Vec::new();
        water.write_local(&world, &mut bytes).unwrap();
        let mut resumed = Interactions::default();
        resumed.read_local(&world, &mut bytes.as_slice()).unwrap();
        let fluid = &mut resumed.local.as_mut().unwrap().fluid;
        for i in 1..FLOW_TILES {
            fluid.wake(offset(donor, [i as i64 * TILE + 8, 0, 0]));
        }
        assert!(fluid.region_asleep(region_at(donor)));
        resumed.flow(&mut world, eye, FLOW_TICK);
        resumed.finish_local(&mut world).unwrap();
        let fluid = &resumed.local.as_ref().unwrap().fluid;
        assert!(fluid.is_loaded(donor) && !fluid.is_loaded(c) && resumed.awake);
        for _ in 0..16 {
            resumed.flow(&mut world, eye, FLOW_TICK);
            resumed.finish_local(&mut world).unwrap();
        }
        let fluid = &resumed.local.as_ref().unwrap().fluid;
        assert!(fluid.is_loaded(donor) && world.contains_water(c));
        assert_eq!(fluid.mass(c).unwrap() + fluid.mass(donor).unwrap(), FLUID_CAPACITY);
        assert!(fluid.diagnostics().conserved());
    }

    #[test]
    fn highlands_spring_tile_preserves_the_jet_and_still_flows_through_dug_rock() {
        let mut world = World::highlands(44);
        let mut basin = frontier_world::highlands_water::generate_watershed(
            &world, [53204, -94475],
        ).unwrap();
        let lip = basin.spring.lip;
        let [bottom, _] = basin.water_span(lip.x, lip.z).unwrap();
        world.highlands_spring = Some([basin.spring.source, lip, basin.spring.pool]);
        world.replay_terrain_edits(std::mem::take(&mut basin.spring.edits));
        world.highlands_watershed = Some(Arc::new(basin));
        let load = |c: Cell| {
            let mut fluid = FluidWorld::new(FluidConfig::default());
            let region = FluidRegion::new(c, offset(c, [1, 1, 2]));
            fluid.load_region(region, |p| if p == c { FLUID_CAPACITY } else { 0 }).unwrap();
            fluid
        };
        let step = |fluid: &mut FluidWorld, world: &World| {
            fluid.step_with_faces(
                |c| world.material(c).is_blocking(),
                |a, b| open_flow_face(world, a, b),
            );
            assert!(fluid.diagnostics().conserved());
        };
        let next = offset(lip, [0, 0, 1]);
        let mut fluid = load(lip);
        let mut unguarded = fluid.clone();
        unguarded.step(|_| false);
        assert!(unguarded.mass(next).unwrap() > 0);
        assert!(!open_flow_face(&world, next, lip));
        step(&mut fluid, &world);
        assert_eq!(fluid.mass(lip), Some(FLUID_CAPACITY));
        assert_eq!(fluid.mass(next), Some(0));

        world.set(lip, Material::Stone);
        fluid.displace_supplied(lip).unwrap();
        step(&mut fluid, &world);
        assert_eq!(fluid.mass(next), Some(0));
        assert_eq!(fluid.diagnostics().displaced_mass, u64::from(FLUID_CAPACITY));
        world.set(lip, Material::Air);
        fluid.notify_edit(lip, false);
        step(&mut fluid, &world);
        assert_eq!(fluid.mass(lip), Some(FLUID_CAPACITY));
        assert_eq!(fluid.diagnostics().displaced_mass, 0);

        let cut = Cell { y: bottom - 1, ..lip };
        assert_eq!(world.material(cut), Material::Stone);
        world.set(cut, Material::Air);
        let mut leak = load(cut);
        step(&mut leak, &world);
        assert!(leak.mass(offset(cut, [0, 0, 1])).unwrap() > 0);
    }

    #[test]
    fn highlands_spring_placement_displaces_once_and_rewets_after_a_checkpoint() {
        let mut world = World::highlands(44);
        let mut basin = frontier_world::highlands_water::generate_watershed(
            &world, [53204, -94475],
        ).unwrap();
        let lip = basin.spring.lip;
        let [bottom, _] = basin.water_span(lip.x, lip.z).unwrap();
        let cell = Cell { y: bottom, ..lip };
        let bed = Cell { y: bottom - 1, ..lip };
        world.highlands_spring = Some([basin.spring.source, lip, basin.spring.pool]);
        world.replay_terrain_edits(std::mem::take(&mut basin.spring.edits));
        world.highlands_watershed = Some(Arc::new(basin));
        // Also exercise a previously live wet override, which must not be
        // counted twice when the player subsequently mines the stone.
        world.set(cell, Material::Air);
        world.set_fluid_occupancy([(cell, true)]);
        let eye = Cell { y: lip.y + 16, ..lip }.center_m();
        let pick = |w: &World, excluded| {
            crate::edit_target_in(w, eye, [0., -1., 0.], true, false, |p| Some(p) != excluded)
                .map(|p| p.0)
        };
        assert_eq!(pick(&world, Some(bed)), None);
        assert_eq!(pick(&world, Some(cell)), None);
        assert_eq!(pick(&world, None), Some(cell));
        let mut water = Interactions::default();
        let stale = Arc::new(FlowRequest {
            state: Default::default(), deferred: vec![], eye: DVec3::from_array(eye),
            world: world.clone(), previous: world.clone(),
        });
        water.flight = Some(stale.clone());
        water.place_channel_stone(&mut world, cell).unwrap();
        assert_eq!(world.material(cell), Material::Stone);
        assert_eq!(pick(&world, None), Some(Cell { y: bottom + 1, ..lip }));
        assert!(water.place_channel_stone(&mut world, cell).is_err());
        assert_eq!(stale.state.fluid.mass(cell), None);
        water.publish_flow(&mut world, FlowResult {
            state: stale.state.clone(), changed: vec![], awake: false, transfers: 0,
        });
        let ledger = water.local.as_ref().unwrap().fluid.diagnostics();
        assert!(ledger.conserved());
        assert_eq!(ledger.displaced_mass, u64::from(FLUID_CAPACITY));
        let mut bytes = Vec::new();
        water.write_local(&world, &mut bytes).unwrap();
        let mut resumed = Interactions::default();
        resumed.read_local(&world, &mut bytes.as_slice()).unwrap();
        world.set(cell, Material::Air);
        assert!(!world.contains_water(cell));
        for _ in 0..FLOW_TILES {
            resumed.flow(&mut world, DVec3::from_array(eye), FLOW_TICK);
            resumed.finish_local(&mut world).unwrap();
            if world.contains_water(cell) { break; }
        }
        assert!(world.contains_water(cell));
        let ledger = resumed.local.as_ref().unwrap().fluid.diagnostics();
        assert!(ledger.conserved());
        assert_eq!(ledger.displaced_mass, 0);
    }

    #[test]
    fn walking_player_floats_dives_and_can_surface() {
        let mut walker = WalkingCamera::default();
        let mut eye = [0., 2., 0.];
        let stage = 2.25;
        let sample = |c: Cell| {
            if c.y < 0 {
                Material::Stone
            } else {
                Material::Air
            }
        };
        let mut swim = |frames, dive, rise| {
            for _ in 0..frames {
                walker.water_input(Some(stage), dive, [0.;2]);
                eye = walker.advance_presented_sampled(eye, [0.; 2], rise, 1. / 60., false, sample);
            }
            eye[1]
        };
        assert!((stage..stage + 0.25).contains(&swim(180, false, false)));
        let below = swim(100, true, false);
        assert!(below < stage - 0.30 && below >= EYE_HEIGHT);
        assert!(swim(150, false, true) > stage + 0.20);
    }

    #[test]
    fn current_carries_a_swimmer_until_a_solid_bank() {
        let mut walker = WalkingCamera::default();
        let mut eye = [0., 2.3, 0.];
        let bank = (2. / voxel_size()).round() as i64;
        for _ in 0..240 {
            walker.water_input(Some(2.25), false, [2., 0.]);
            eye = walker.advance_presented_sampled(eye, [0.; 2], false, 1. / 60., false, |c| {
                if c.x >= bank || c.y < 0 { Material::Stone } else { Material::Air }
            });
        }
        assert!((1.0..2.0).contains(&eye[0]), "eye {eye:?}");
        assert_eq!(eye[2], 0.);
    }

    #[test]
    fn advection_transports_a_wake_downstream_and_respects_dry_banks() {
        let n = WAVE_SIDE;
        let center = (n/2)*n + n/2;
        let mut field = vec![0.; n*n];
        let mut scratch = field.clone();
        let mut depth = vec![1.; n*n];
        for z in 0..n { depth[z*n + n/2+4] = 0.; }
        field[center] = 1.;
        advect(&mut field, &depth, &mut scratch, [1.5, 0.]);
        let expected = 1.5 * WAVE_TICK / WAVE_PITCH as f32;
        assert!((field[center+1] - expected).abs() < 1e-6);
        assert!((field.iter().sum::<f32>() - 1.).abs() < 1e-6);
        for _ in 0..40 { advect(&mut field, &depth, &mut scratch, [1.5, 0.]); }
        assert!(field[center+3] > 0.);
        assert!(field.chunks_exact(n).all(|row| row[n/2+4..].iter().all(|&h| h == 0.)));
    }

    #[test]
    fn scrolling_preserves_exact_overlap_and_marks_new_depths() {
        let n = WAVE_SIDE as i64;
        let initial = (0..n*n).map(|i| i as f32).collect::<Vec<_>>();
        for shift in [[0,0], [4,-7], [-9,3], [-n,n], [n*2,1]] {
            let mut field = initial.clone();
            let mut scratch = vec![99.; field.len()];
            scroll_wave_field(&mut field, &mut scratch, shift, -1.);
            for z in 0..n {
                for x in 0..n {
                    let expected = wave_index(x+shift[0], z+shift[1])
                        .map_or(-1., |i| initial[i]);
                    assert_eq!(field[(z*n+x) as usize], expected);
                }
            }
        }
    }

    #[test]
    fn waves_spread_from_contact_and_do_not_cross_a_dry_barrier() {
        let mut waves = Waves::default();
        waves.age = 0.;
        let center = WAVE_SIDE * WAVE_SIDE / 2 + WAVE_SIDE / 2;
        for (i, depth) in waves.depth.iter_mut().enumerate() {
            if i % WAVE_SIDE != WAVE_SIDE / 2 + 10 {
                *depth = 0.70;
            }
        }
        waves.velocity[center] = -1.;
        for _ in 0..40 {
            waves.advance(WAVE_TICK);
        }
        assert!(waves.elevation[center + 5].abs() > 0.00001);
        assert_eq!(waves.elevation[center + 13], 0.);
        assert!(waves
            .elevation
            .iter()
            .all(|h| h.is_finite() && h.abs() < 0.15));
    }

    #[test]
    fn a_dropped_body_delivers_a_surface_impulse() {
        let mut world = World::new(83);
        world.set_batch(
            (-8..=8).flat_map(|x| (-8..=8).map(move |z| (Cell { x, y: 640, z }, Material::Water))),
        );
        let mut water = Interactions::default();
        let entry = DVec3::new(0.03125, 40.03, 0.03125);
        water.impacts(
            &world,
            entry,
            std::iter::once(WaterSweep {
                reaction: glam::Vec3::ZERO,
                contact: None,
                before: crate::destruction::Pose {center: entry + DVec3::Y * 0.2, orientation: glam::Quat::IDENTITY},
                after: crate::destruction::Pose {center: entry, orientation: glam::Quat::IDENTITY},
                mass: 0.8, radius: 0., seconds: 1. / 60., step: 0, probes: &[glam::Vec3::ZERO],
            }),
        );
        water.waves.advance(WAVE_TICK);
        assert_eq!(water.waves.contacts(), 1);
        assert!(water.waves.values().iter().any(|h| h.abs() > 0.001));
    }

    #[test]
    fn wave_bathymetry_tracks_a_removed_underwater_shelf_and_a_drained_patch() {
        use frontier_world::{FbmParams, FbmRecipe, FbmTerrain};
        let terrain = FbmTerrain::new(83, FbmParams { recipe: FbmRecipe::Eroded, ..Default::default() })
            .unwrap().with_native_detail();
        let mut world=World::from_fbm_terrain(terrain);
        let p=DVec3::new(-11004.,101.15,-28155.93);
        let stage=surface(&world,p,p.y).unwrap();
        let mut waves=Waves::default();
        waves.contact(&world,p,stage,0.4,0.16);
        let idx=(WAVE_SIDE/2)*(WAVE_SIDE+1);
        let [x,z]=waves.origin.map(|c| (((c+WAVE_SIDE as i64/2) as f64+0.5)*WAVE_PITCH/voxel_size()).floor() as i64);
        let top=(stage/voxel_size()).round() as i64;
        let shelf=Cell{x,y:top-3,z};
        let original=waves.depth[idx];
        assert!(original>0.1875);
        world.set(shelf,Material::Stone);
        waves.apply_edits(&world);
        assert_eq!(waves.depth[idx],0.125);
        world.set(shelf,Material::Water);
        waves.apply_edits(&world);
        assert_eq!(waves.depth[idx],original);
        let previous=waves.depth.clone();
        let dry: Vec<_>=(top-6..top+2).map(|y|(Cell{x,y,z},false)).collect();
        world.set_fluid_occupancy(dry);
        waves.apply_edits(&world);
        assert_eq!(waves.depth[idx],0.);
        let changed=waves.depth.clone();
        waves.refresh(&world,false);
        assert_eq!(waves.depth,changed);
        assert_eq!(previous.iter().zip(&changed).filter(|(a,b)|a!=b).count(),1);
    }

    #[test]
    fn submerged_rock_and_dry_edits_separate_water_layers() {
        use frontier_world::{FbmParams, FbmRecipe, FbmTerrain};
        let terrain = FbmTerrain::new(83, FbmParams { recipe: FbmRecipe::Eroded, ..Default::default() })
            .unwrap().with_native_detail();
        let mut world = World::from_fbm_terrain(terrain);
        let origin = Cell::from_meters([-11004., 101.15, -28155.93]);
        let base = world.column(origin.x, origin.z).terrain_column().unwrap();
        assert!(base.visible_top > base.ground_top + 6);
        let bottom = base.ground_top;
        let divide = Cell { y: bottom + 3, ..origin };
        for solid in [Material::Wood, Material::Air] {
            world.set(divide, solid);
            let col=world.column(origin.x,origin.z);
            assert_eq!(col.water_top(bottom), Some(divide.y));
            assert_eq!(col.water_top(divide.y+1), Some(base.visible_top));
            assert_eq!(col.water_top(divide.y), None);
        }
        world.set(divide, Material::Water);
        world.set_fluid_occupancy([(divide, false)]);
        assert_eq!(world.column(origin.x,origin.z).water_top(bottom), Some(divide.y));
        world.set_fluid_occupancy([(divide, true)]);
        assert_eq!(world.column(origin.x,origin.z).water_top(bottom), Some(base.visible_top));
    }

    #[test]
    fn a_generated_pond_fills_a_cut_through_its_bank() {
        use frontier_world::{FbmParams, FbmRecipe, FbmTerrain};
        let source = FbmTerrain::new(
            83,
            FbmParams {
                recipe: FbmRecipe::Eroded,
                ..Default::default()
            },
        )
        .unwrap()
        .with_native_detail();
        let mut world = World::from_fbm_terrain(source);
        let bank = Cell::from_meters([-10993., 101.50, -28155.93]);
        let cut = (-24..=24)
            .flat_map(|x| (-12..=12).map(move |z| offset(bank, [x, 0, z])))
            .find(|&cell| {
                world.material(offset(cell, [-1, 0, 0])) == Material::Water
                    && (0..4).all(|x| world.material(offset(cell, [x, 0, 0])).is_blocking())
            })
            .expect("seed 83 should have a dry bank next to liquid");
        let eye = DVec3::from_array(cut.center_m()) + DVec3::Y * 1.7;
        let target = offset(cut, [3, 0, 0]);
        let mut water = Interactions::default();
        water.flow(&mut world, eye, FLOW_TICK);
        world.set_batch((0..4).map(|x| (offset(cut, [x, 0, 0]), Material::Air)));
        for _ in 0..240 {
            water.flow(&mut world, eye, FLOW_TICK);
            if world.material(target) == Material::Water {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert_eq!(world.material(target), Material::Water);
        assert_eq!(
            world.column(target.x, target.z).terrain_and_fluid(target.y),
            Material::Water
        );
    }

    #[test]
    fn an_opened_barrier_admits_water_in_canonical_cells() {
        let mut world = World::new(83);
        let root = Cell { x: 0, y: 640, z: 8 };
        let updates = (-3i64..=3).flat_map(|x| {
            (-1..4).flat_map(move |y| {
                (-2i64..=2).filter_map(move |z| {
                    let stone = y == -1 || x.abs() == 3 || z.abs() == 2 || x == 0;
                    let material = if stone {
                        Material::Stone
                    } else if x < 0 {
                        Material::Water
                    } else {
                        return None;
                    };
                    Some((offset(root, [x, y, z]), material))
                })
            })
        });
        world.set_batch(updates);
        let mut water = Interactions::default();
        let eye = DVec3::from_array(offset(root, [1, 4, 0]).center_m());
        water.flow(&mut world, eye, FLOW_TICK);
        world.set(root, Material::Air);
        let target = offset(root, [1, 0, 0]);
        for _ in 0..200 {
            water.flow(&mut world, eye, FLOW_TICK);
            if world.material(target) == Material::Water {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert!(water.flow_transfers > 0);
        assert_eq!(world.material(target), Material::Water);
        assert_eq!(world.material(offset(root, [3, 0, 0])), Material::Stone);
    }
}
