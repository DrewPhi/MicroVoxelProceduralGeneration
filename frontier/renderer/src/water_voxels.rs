//! Whole native units moving between the open boundaries of a supplied reach.
//! Positions integrate in metres. Collision and rendered occupancy use the world grid.
use crate::{
    spillway::{Drop, FlowMap, Spillway, WaterRun},
    voxel_waves::Surface,
};
use crate::falling_body::rubble_contact::Rubble;
use frontier_world::{raycast_cells, terrain::WaterfallReach, voxel_size, Cell, Material, World};
use glam::DVec3;
use std::{
    collections::HashSet,
    sync::mpsc::{self, Receiver, TryRecvError},
};

#[path = "parcel_ray.rs"]
mod parcel_ray;
#[path = "water_resume.rs"]
mod resume;
#[path = "reach_jobs.rs"]
mod reach_jobs;

const ACTIVE_RANGE: f64 = 68.;
const RESURVEY_DISTANCE: f64 = 18.;
const LANDING_PERIOD: f32 = 0.10;
const STEP: f64 = 1. / 90.;
const PARCEL_LIFETIME: f64 = 5.;
// Pinning is explicit. Keep ordinary camera discovery at its original budget.
pub(super) const MAX_SOURCES: usize = 16;
pub(super) const LOCAL_SOURCES: usize = 5;
pub(super) const MAX_AIRBORNE: usize = 3072;
const MAX_CACHE_CELLS: usize = 32768;

// The airborne set is bounded by MAX_AIRBORNE. It is queried by
// generated lattice coordinates only, never iterated to decide motion.
// A bucket collision still compares the complete signed Cell.
#[derive(Default)]
struct ParcelHash(u64);

impl std::hash::Hasher for ParcelHash {
    fn finish(&self) -> u64 { self.0 ^ (self.0 >> 32) }
    #[inline]
    fn write_i64(&mut self, v: i64) {
        self.0 = self.0.rotate_left(21).wrapping_add(v as u64)
            .wrapping_mul(0x9e37_79b9_7f4a_7c15);
    }
    fn write(&mut self, bytes: &[u8]) {
        for &v in bytes { self.write_i64(i64::from(v)); }
    }
}

#[derive(Clone, Copy)]
pub(crate) struct Bed<'a> {
    pub world: &'a World,
    pub rubble: Option<&'a Rubble>,
}

impl<'a> From<&'a World> for Bed<'a> {
    fn from(world: &'a World) -> Self {
        Self { world, rubble: None }
    }
}

impl Bed<'_> {
    fn matches(self, prior: &Rubble) -> bool {
        self.rubble.map_or_else(|| prior.is_empty(), |r| r.same(prior))
    }
}

#[derive(Default)]
struct BedCells {
    rubble: Rubble,
    pages:crate::collision_cache::BedPages,
    entries: Vec<Option<(Cell, Material)>>,
}

impl BedCells {
    fn clear(&mut self) {
        self.entries.fill(None);
        self.pages.clear();
    }

    fn material(&mut self, world: &World, cell: Cell) -> Material {
        let load = || self.rubble.material(cell).unwrap_or_else(|| world.material(cell));
        if crate::physics::enabled() {return self.pages.sample_with(cell, load);}
        if self.entries.is_empty() {
            self.entries.resize(MAX_CACHE_CELLS, None);
        }
        // Mix the signed coordinates before selecting a bounded slot.
        // A collision replaces only that slot, so repeated swept contacts
        // never flush the other exact cells from the reach.
        let key = (cell.x as u64).wrapping_mul(0x9e37_79b9_7f4a_7c15)
            ^ (cell.y as u64).wrapping_mul(0xc2b2_ae3d_27d4_eb4f)
            ^ (cell.z as u64).wrapping_mul(0x1656_67b1_9e37_79f9);
        let address = (key ^ (key >> 33) ^ (key >> 17)) as usize & (MAX_CACHE_CELLS - 1);
        let entry = &mut self.entries[address];
        if let Some((tag, material)) = *entry {
            if tag == cell {
                return material;
            }
        }
        let material = load();
        *entry = Some((cell, material));
        material
    }
}

#[derive(Clone, Copy)]
struct Jet {
    origin: DVec3,
    velocity: DVec3,
}

struct Source {
    key: Cell,
    pinned: bool,
    jets: Vec<Jet>,
    phase: f64,
    emitted: usize,
    rate: f64,
    spillway: Option<Spillway>,
}

struct Parcel {
    position: DVec3,
    velocity: DVec3,
    age: f64,
    owner: Option<Cell>,
}

struct FallJob {
    state: WaterVoxels,
    bed: World,
    rubble: Rubble,
    eye: DVec3,
    dt: f32,
    native: bool,
    publish: bool,
}

pub(crate) struct FallWorker {
    send: mpsc::Sender<FallJob>,
    receive: Receiver<WaterVoxels>,
    pending: Option<f32>,
    spare: Vec<u32>,
}

// A landing is the only same-slice dependency between a pinned
// waterfall and the surface solver. Resolve it after waves, before rowing.
pub(crate) enum FallStep<'a> {
    Local(&'a mut WaterVoxels),
    Landing(&'a mut WaterVoxels, &'a FallWorker),
    Independent,
}

impl<'a> FallStep<'a> {
    pub(crate) fn before_boat(self, local: impl FnOnce(&mut WaterVoxels)) -> Option<&'a mut WaterVoxels> {
        match self {
            Self::Local(state) => {
                local(state);
                Some(state)
            }
            Self::Landing(state, worker) => {
                *state = worker.receive.recv().expect("waterfall solver panicked");
                Some(state)
            }
            Self::Independent => None,
        }
    }
}

impl FallWorker {
    fn start() -> Option<Self> {
        if std::thread::available_parallelism().ok()?.get() < 2 {
            return None;
        }
        let (send, jobs) = mpsc::channel::<FallJob>();
        let (done, receive) = mpsc::channel();
        std::thread::Builder::new()
            .name("waterfall".into())
            .spawn(move || {
                for mut job in jobs {
                    job.state
                        .advance_inner(Bed { world: &job.bed, rubble: Some(&job.rubble) }, job.eye, job.dt, None, job.native, job.publish);
                    if done.send(job.state).is_err() {
                        break;
                    }
                }
            })
            .ok()?;
        Some(Self {
            send,
            receive,
            pending: None,
            spare: Vec::new(),
        })
    }
}

#[derive(Default)]
pub(crate) struct WaterVoxels {
    survey: Option<DVec3>,
    pinned: usize,
    fixed: bool,
    ticks: u64,
    pending: Option<Receiver<(DVec3, u64, Vec<Source>)>>,
    world: Option<World>,
    time: f64,
    sources: Vec<Source>,
    airborne: Vec<Parcel>,
    solids: BedCells,
    render_cells: Vec<Cell>,
    runs: Vec<WaterRun>,
    flow_maps: [FlowMap; MAX_SOURCES],
    flow_words: Vec<u32>,
    flow_generation: u64,
    published: Option<(u64, u64, bool)>,
    drops: Vec<Drop>,
    reach_pool: reach_jobs::Pool,
    reaches: Vec<reach_jobs::Scratch>,
    #[cfg(test)]
    serial_reaches: bool,
    landing_clock: f32,
    landing_anchor: Option<DVec3>,
    landing_misses: u8,
    unique: HashSet<Cell, std::hash::BuildHasherDefault<ParcelHash>>,
    #[cfg(test)]
    pub(crate) cost: [f64; 3],
    supplied: u64,
    returned: u64,
}

impl WaterVoxels {
    #[cfg(test)]
    pub(crate) fn upstream_faces(&self) -> Vec<(Cell,i64,[i64;2])> {
        self.sources[0].spillway.as_ref().unwrap().upstream_faces()
    }

    pub(crate) fn bed_bounds(&self) -> Vec<[[i64; 2]; 2]> {
        self.sources.iter().filter_map(|s| Some(s.spillway.as_ref()?.column_bounds())).collect()
    }

    pub(crate) fn cells(&self) -> &[Cell] {
        &self.render_cells
    }

    pub(crate) fn counts(&self) -> [u64; 3] {
        [self.supplied, self.airborne.len() as u64, self.returned]
    }

    pub(crate) fn runs(&self) -> &[WaterRun] {
        &self.runs
    }

    pub(super) fn flow_columns(&self) -> (u64, [FlowMap; MAX_SOURCES], &[u32]) {
        (self.flow_generation, self.flow_maps, &self.flow_words)
    }

    pub(super) fn contains(&self, cell: Cell) -> bool {
        self.sources.iter().filter_map(|s| s.spillway.as_ref()).any(|s| s.contains(cell))
    }

    pub(super) fn foot_flow(&self, point: DVec3, feet: f64) -> Option<(f64,[f64;2])> {
        let foot=Cell::from_meters([point.x,feet+0.5*voxel_size(),point.z]);
        self.sources.iter().filter_map(|source|source.spillway.as_ref()?.foot_flow(foot))
            .max_by_key(|(head,_)|*head)
            .map(|(head,flow)|(head as f64*voxel_size(),flow))
    }

    pub(super) fn surface_at(&self, point: DVec3, feet: f64) -> Option<f64> {
        let foot = Cell::from_meters([point.x, feet + 0.5 * voxel_size(), point.z]);
        self.sources.iter().filter_map(|s| s.spillway.as_ref())
            .filter_map(|s| s.surface_at(foot)).max().map(|h| h as f64 * voxel_size())
    }

    pub(crate) fn spillway_work(&self) -> (usize, usize, u64) {
        let columns = self.sources.iter().filter_map(|s| s.spillway.as_ref())
            .map(|s| s.active_columns()).sum();
        (self.sources.len(), columns, self.ticks)
    }

    pub(crate) fn spillway_counts(&self) -> [u64; 8] {
        let mut values = [0; 8];
        for s in self
            .sources
            .iter()
            .filter_map(|source| source.spillway.as_ref())
        {
            let [supplied, upper, pool, outflow] = s.balance();
            for (all, count) in values.iter_mut().zip([
                supplied,
                upper,
                s.film,
                pool,
                outflow,
                s.received,
                s.backwater,
                s.pool_imported,
            ]) {
                *all += count;
            }
        }
        values
    }

    pub(crate) fn apply_landings(
        &mut self,
        world: &World,
        motion: &mut Surface,
        eye: DVec3,
        dt: f32,
    ) {
        self.landing_clock += dt;
        if self.landing_clock < LANDING_PERIOD {
            return;
        }
        self.landing_clock %= LANDING_PERIOD;
        let mut hits = Vec::new();
        for spillway in self.sources.iter_mut().filter_map(|s| s.spillway.as_mut()) {
            hits.extend(
                std::mem::take(&mut spillway.landings)
                    .into_values()
                    .filter_map(|hit| {
                        let wet = DVec3::from_array(hit.wet.center_m());
                        if (wet.x - eye.x).powi(2) + (wet.z - eye.z).powi(2) >= 28. * 28. {
                            return None;
                        }
                        let col = world.column(hit.wet.x, hit.wet.z);
                        let head = col.terrain_column()?.visible_top;
                        if col.material(head - 1) != Material::Water {
                            return None;
                        }
                        let point = DVec3::from_array(hit.wet.center_m())
                            .with_y(head as f64 * voxel_size());
                        (point.distance_squared(eye) < 28. * 28.).then_some((
                            hit.impulse,
                            hit.units,
                            point,
                        ))
                    }),
            );
        }
        hits.sort_unstable_by(|a, b| b.0.total_cmp(&a.0));
        // Keep one resident exact wave patch. Feed the local impacts that
        // fall inside it, and refocus only when the active outlet moves.
        let Some(&(strongest, _, leading)) = hits.first() else {
            self.landing_misses = self.landing_misses.saturating_add(1);
            return;
        };
        let near = |a: DVec3, b: DVec3| {
            (a.y - b.y).abs() < 0.30 && a.with_y(0.).distance_squared(b.with_y(0.)) < 3.2_f64.powi(2)
        };
        let in_anchor = self.landing_anchor.is_some_and(|anchor| {
            hits.iter().any(|hit| near(anchor, hit.2) && hit.0 >= strongest * 0.12)
        });
        if in_anchor {
            self.landing_misses = 0;
        } else {
            self.landing_misses = self.landing_misses.saturating_add(1);
            if self.landing_anchor.is_none() || self.landing_misses >= 4 {
                self.landing_anchor = Some(leading);
                self.landing_misses = 0;
            } else {
                return;
            }
        }
        let anchor = self.landing_anchor.unwrap();
        hits.retain(|hit| near(anchor, hit.2));
        if !motion.fits_waterfall_contact(anchor) {
            // Keep an asynchronous request aimed at the same surveyed cells
            // while forces fluctuate at different points of the pool.
            let impulse = hits.iter().map(|hit| hit.0).sum::<f64>();
            motion.waterfall_contact(world, anchor, (impulse as f32 * 0.0035).clamp(0.025, 1.10), 0.48);
            return;
        }
        hits.retain(|hit| motion.fits_waterfall_contact(hit.2));
        for (impulse, units, point) in hits.into_iter().take(4) {
            let strength = (impulse as f32 * 0.0035).clamp(0.025, 1.10);
            let radius = (0.18 + 0.025 * (units as f64).sqrt()).min(0.58);
            motion.waterfall_contact(world, point, strength, radius);
        }
    }

    pub(crate) fn advance(&mut self, world: &World, eye: DVec3, dt: f32, surface: &Surface) {
        self.advance_with_columns(world, eye, dt, surface, false);
    }

    pub(crate) fn advance_with_columns<'a>(&mut self, world: impl Into<Bed<'a>>, eye: DVec3, dt: f32, surface: &Surface, native: bool) {
        self.advance_scene(world,eye,dt,surface,native,true);
    }

    pub(crate) fn advance_scene<'a>(&mut self, world: impl Into<Bed<'a>>, eye:DVec3, dt:f32, surface:&Surface, native:bool, publish:bool) {
        self.advance_inner(world.into(), eye, dt, Some(surface), native, publish);
    }

    // A distant pinned reach can overlap presentation. Always join before
    // the next input/physics slice or a save. No transport tick is discarded.
    pub(crate) fn finish_frame(&mut self, worker: &mut Option<FallWorker>) {
        if let Some(w) = worker {
            if let Some(dt) = w.pending.take() {
                w.spare = std::mem::take(&mut self.flow_words);
                *self = w.receive.recv().expect("waterfall solver panicked");
                self.landing_clock += dt;
            }
        }
    }

    // Only the immutable, pinned bed is independent of local wake samples.
    // Keep the active arrays on the same worker between ticks. There is
    // exactly one solver owner, with a separate published image for rendering.
    pub(crate) fn with_surface_step<'a>(
        &mut self,
        worker: &mut Option<FallWorker>,
        bed: impl Into<Bed<'a>>,
        eye: DVec3,
        dt: f32,
        native: bool,
        publish: bool,
        pipeline: bool,
        step: impl FnOnce(FallStep),
    ) -> bool {
        let contact = bed.into();
        let bed = contact.world;
        let independent = crate::physics::enabled()
            && contact.matches(&self.solids.rubble)
            && self.fixed
            && self.pinned == 1
            && (self.time + Self::elapsed(dt) >= STEP
                || (publish && self.published != Some((self.ticks, bed.revision(), native))))
            && self.world.as_ref().is_some_and(|old| {
                old.revision() == bed.revision() && bed.shares_terrain_source_lineage(old)
            })
            && self.spillway_work().1 >= 8192;
        if independent {
            if worker.is_none() {
                *worker = FallWorker::start();
            }
            if let Some(w) = worker {
                let landing_due = self.landing_clock + dt >= LANDING_PERIOD;
                let defer = pipeline
                    && publish
                    && !landing_due
                    && self.published.is_some()
                    && self.time + Self::elapsed(dt) >= STEP
                    && self
                        .sources
                        .iter()
                        .all(|s| s.spillway.as_ref().is_some_and(|r| r.far_from(eye)));
                let mut state = std::mem::take(self);
                if defer {
                    self.render_cells = std::mem::take(&mut state.render_cells);
                    self.runs = std::mem::take(&mut state.runs);
                    self.flow_words =
                        std::mem::replace(&mut state.flow_words, std::mem::take(&mut w.spare));
                    self.flow_maps = state.flow_maps;
                    self.flow_generation = state.flow_generation;
                }
                let job = FallJob {
                    rubble: state.solids.rubble.clone(),
                    state,
                    bed: bed.clone(),
                    eye,
                    dt,
                    native,
                    publish,
                };
                match w.send.send(job) {
                    Ok(()) => {
                        if landing_due {
                            step(FallStep::Landing(self, w));
                            return false;
                        }
                        step(FallStep::Independent);
                        if defer {
                            w.pending = Some(dt);
                            return false;
                        }
                        *self = w.receive.recv().expect("waterfall solver panicked");
                        self.landing_clock += dt;
                        return true;
                    }
                    Err(err) => {
                        let mut state = err.0.state;
                        if defer {
                            state.render_cells = std::mem::take(&mut self.render_cells);
                            state.runs = std::mem::take(&mut self.runs);
                            state.flow_words = std::mem::take(&mut self.flow_words);
                        }
                        *self = state;
                        *worker = None;
                    }
                }
            }
        }
        step(FallStep::Local(self));
        false
    }

    fn elapsed(dt: f32) -> f64 {
        if dt == crate::physics::SceneTime::DT {
            crate::physics::VEHICLE as f64 / crate::physics::HZ as f64
        } else {
            f64::from(dt).clamp(0., 0.10)
        }
    }

    fn advance_inner(&mut self, bed: Bed<'_>, eye: DVec3, dt: f32,
                     surface: Option<&Surface>, native: bool, publish: bool) {
        let world = bed.world;
        static ENABLED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        if !*ENABLED.get_or_init(|| {
            std::env::var_os("FRONTIER_WATER_VOXELS").is_none_or(|value| value != "0")
        }) {
            return;
        }

        if self
            .world
            .as_ref()
            .is_none_or(|old| !world.shares_terrain_source_lineage(old))
        {
            *self = Self {
                world: Some(world.clone()),
                ..Self::default()
            };
        }
        let changed = self
            .world
            .as_ref()
            .is_some_and(|old| old.revision() != world.revision());
        let geometry_changed = !bed.matches(&self.solids.rubble);
        if changed || geometry_changed {
            let old = self.world.as_ref().unwrap();
            if !world.shares_terrain_edits(old) {
                self.survey = None;
            }
            // Journal candidates include fluid overrides and reverts. A
            // redundant survey is harmless because repair compares geometry.
            // On overflow, merge the override maps once for all pinned beds.
            let recent = (self.fixed || crate::physics::enabled())
                .then(|| world.edit_candidates(&old.edit_cursor()))
                .flatten();
            if self.fixed {
                let full;
                let changed = match &recent {
                    Some(cells) => cells,
                    None => {
                        full = world.changed_override_cells(old);
                        &full
                    }
                };
                let rubble = bed.rubble.cloned().unwrap_or_default();
                for source in &mut self.sources {
                    let reach = source.spillway.as_mut().unwrap();
                    if !reach.reconcile(world, old, changed, &rubble) {
                        // Leave the prior state intact and retry on the next slice.
                        return;
                    }
                }
            }
            if geometry_changed {
                self.solids.rubble = bed.rubble.cloned().unwrap_or_default();
                self.published = None;
            }
            // Cached parcel samples include the overlay. A changed dam,
            // journal overflow or new tree mask invalidates the page cache.
            if let Some(cells) = recent.filter(|_| !geometry_changed && crate::physics::enabled()) {
                for cell in cells {
                    self.solids.pages.invalidate(cell);
                }
            } else {
                self.solids.clear();
            }
            self.world = Some(world.clone());
        }
        if !self.fixed {
            self.survey(world, eye);
        }
        if self.sources.is_empty() && self.airborne.is_empty() {
            self.render_cells.clear();
            self.runs.clear();
            self.flow_words.clear();
            self.flow_maps = Default::default();
            return;
        }
        self.time += Self::elapsed(dt);
        // A viewer-local wave patch must never alter pinned parcel paths.
        let surface = if self.pinned == 0 {
            surface.filter(|s| s.regions().next().is_some())
        } else {
            None
        };
        while self.time >= STEP {
            self.time -= STEP;
            self.step(world, eye, surface);
        }
        // All substeps emit landings and update the authoritative fluid.
        // Pack columns and draw lists once at the presentation boundary.
        if !publish { return; }
        // Fixed reaches use their own bed and ignore viewer-local wakes.
        // A 120 Hz presentation can revisit a 90 Hz transport tick. Edits,
        // mode switches and skipped publications must still reach the GPU.
        let stamp = (self.ticks, world.revision(), native);
        if self.fixed && self.pinned > 0 && self.published == Some(stamp) {
            return;
        }
        self.published = Some(stamp);

        self.render_cells.clear();
        self.runs.clear();
        self.flow_words.clear();
        self.flow_maps = Default::default();
        #[cfg(test)]
        let publication=std::time::Instant::now();
        // A restored scene can have identical maps but different water.
        // The renderer may still have the previous scene's generation.
        use std::sync::atomic::{AtomicU64, Ordering};
        static NEXT_UPLOAD: AtomicU64 = AtomicU64::new(1);
        self.flow_generation = NEXT_UPLOAD.fetch_add(1, Ordering::Relaxed);
        let sparse = self.sources.len() > LOCAL_SOURCES;
        if !(native && self.fixed && crate::physics::enabled() && self.publish_pinned(sparse)) {
            let mut slot = 0;
            for s in self.sources.iter().filter_map(|source| source.spillway.as_ref()) {
                if let Some(map) = native.then(|| s.publish_layout(&mut self.flow_words, sparse)).flatten() {
                    self.flow_maps[slot] = map;
                    slot += 1;
                } else {
                    s.runs(&mut self.runs);
                }
            }
        }
        for parcel in &self.airborne {
            let cell = Cell::from_meters(parcel.position.to_array());
            if sample(&mut self.solids, world, cell, surface) == Material::Air {
                self.render_cells.push(cell);
            }
        }
        #[cfg(test)]
        {self.cost[2]+=publication.elapsed().as_secs_f64();}
        debug_assert_eq!(self.supplied, self.returned + self.airborne.len() as u64);
    }

    // A fixed-input replay must accept a completed survey at a fixed
    // simulation boundary. Live frames continue to poll without blocking.
    pub(crate) fn finish_survey<'a>(&mut self, bed: impl Into<Bed<'a>>, eye: DVec3, wait: bool) {
        let world = bed.into().world;
        if let Some(pending) = &self.pending {
            let result = if wait {
                pending.recv().map_err(|_| TryRecvError::Disconnected)
            } else {
                pending.try_recv()
            };
            match result {
                Ok((origin, revision, sources)) => {
                    self.pending = None;
                    if revision == world.revision()
                        && (sources.iter().any(|s| s.pinned)
                            || origin.distance_squared(eye) < 3. * RESURVEY_DISTANCE.powi(2))
                    {
                        let mut previous = std::mem::take(&mut self.sources);
                        // A motion-only survey reuses persistent solvers in
                        // place. An edit rebuilds beds and transfers their water.
                        let retained = if self.survey.is_some() {
                            self.pinned
                        } else {
                            0
                        };
                        self.sources = previous.drain(..retained).collect();
                        let mut sources = sources;
                        sources.retain(|s| !self.sources.iter().any(|old| old.key == s.key));
                        self.sources
                            .extend(sources.into_iter().take(MAX_SOURCES - retained));
                        self.pinned = self.sources.iter().take_while(|s| s.pinned).count();
                        self.survey = Some(origin);
                        for source in &mut self.sources {
                            if let Some(old) = previous.iter().position(|old| old.key == source.key)
                            {
                                let old = previous.swap_remove(old);
                                source.phase = old.phase;
                                source.emitted = old.emitted;
                                if let (Some(spillway), Some(old)) =
                                    (&mut source.spillway, old.spillway)
                                {
                                    spillway.preserve_water(old);
                                }
                            }
                        }
                    }
                }
                Err(TryRecvError::Empty) => return,
                Err(TryRecvError::Disconnected) => self.pending = None,
            }
        }
    }

    fn survey(&mut self, world: &World, eye: DVec3) {
        self.finish_survey(world, eye, false);
        if self.pending.is_some() { return; }
        if self
            .survey
            .is_some_and(|p| p.distance_squared(eye) <= RESURVEY_DISTANCE.powi(2))
        {
            return;
        }
        // The worker may cross into a new drainage region. Generation and
        // native shoreline sampling stay off the frame thread.
        let (tx, rx) = mpsc::sync_channel(1);
        let source = world.clone();
        let refresh = self.survey.is_none();
        if std::thread::Builder::new()
            .name("waterfall sources".into())
            .spawn(move || {
                let anchors = if refresh { water_anchors() } else { Vec::new() };
                let sources = discover_anchored(&source, eye, &anchors);
                let _ = tx.send((eye, source.revision(), sources));
            })
            .is_ok()
        {
            self.pending = Some(rx);
        }
    }

    fn step(&mut self, world: &World, eye: DVec3, surface: Option<&Surface>) {
        self.ticks = self.ticks.saturating_add(1);
        let physical = world
            .fbm_terrain()
            .is_some_and(|terrain| terrain.physical_waterfalls());
        // Every move, emission and retirement below commits occupancy
        // with the parcel. Rebuild only on restore, where no index exists.
        #[cfg(test)]
        let start=std::time::Instant::now();
        if !crate::physics::enabled() || self.unique.len()!=self.airborne.len() {
            self.unique.clear();
            self.unique.extend(self.airborne.iter().map(|p| Cell::from_meters(p.position.to_array())));
        }

        let supply_scale = if physical {
            let demand: f64 = self.sources.iter().map(|source| source.rate).sum();
            // Distribute steady inflow across the active reaches. Filling
            // the pool of slots in a burst would starve the head of the fall
            // until the first cohort of voxels reaches the outlet.
            ((MAX_AIRBORNE - 96) as f64 / (PARCEL_LIFETIME * demand)).min(1.)
        } else {
            1.
        };
        let mut remaining = self.sources.iter().filter(|s| s.spillway.is_some()).count();
        // When fewer slots open than there are falls, rotate the first
        // claimant. The saved tick makes allocation identical after restart.
        // Keep the publication order and the single-reach path unchanged.
        let count = self.sources.len();
        let first = if remaining > 1 { self.ticks as usize % count } else { 0 };
        // Small sets redistribute unused slots after each admission. They
        // become independent only when every reach has zero room. Large
        // sets already reserve their shares before any drops are emitted.
        let full = self.airborne.len() == MAX_AIRBORNE;
        let batched = self.fixed && count > 1 && remaining == count
            && (count > LOCAL_SOURCES || (full && crate::physics::enabled()));
        if batched {
            self.transport_pinned(first);
        }
        let (head, tail) = self.sources.split_at_mut(first);
        for (rank, source) in tail.iter_mut().chain(head).enumerate() {
            if let Some(spillway) = &mut source.spillway {
                let drops = if batched {
                    &self.reaches[(first + rank) % count].drops
                } else {
                    self.drops.clear();
                    spillway.step(
                        STEP as f32,
                        MAX_AIRBORNE.saturating_sub(self.airborne.len()).div_ceil(remaining),
                        &mut self.drops,
                    );
                    &self.drops
                };
                remaining -= 1;
                for drop in drops {
                    for offset in 0..drop.units {
                        let cell = Cell {
                            y: drop.cell.y + i64::from(offset),
                            ..drop.cell
                        };
                        if !self.unique.insert(cell) {
                            spillway.return_upstream();
                            continue;
                        }
                        self.airborne.push(Parcel {
                            position: DVec3::from_array(cell.center_m()),
                            velocity: drop.velocity,
                            age: 0.,
                            owner: Some(source.key),
                        });
                        self.supplied += 1;
                    }
                }
                continue;
            }
            source.phase += STEP * source.rate * supply_scale;
            let count = source.phase.floor() as usize;
            source.phase -= count as f64;
            for _ in 0..count {
                if self.airborne.len() == MAX_AIRBORNE {
                    break;
                }
                let jet = source.jets[source.emitted % source.jets.len()];
                source.emitted = source.emitted.wrapping_add(1);
                let mut position = jet.origin;
                let mut velocity = jet.velocity;
                if physical {
                    let n = (source.emitted as u32).wrapping_mul(0x9e3779b9);
                    let jitter = |shift| f64::from((n >> shift) & 255u32) / 255. - 0.5;
                    position += DVec3::new(jitter(8), 0., jitter(16)) * (0.8 * voxel_size());
                    velocity = velocity * (1. + 0.25 * jitter(0))
                        + DVec3::new(jitter(24), jitter(16), jitter(8)) * 0.75;
                }
                let c = Cell::from_meters(position.to_array());
                let bed = Cell { y: c.y - 1, ..c };
                if jet.origin.distance_squared(eye) > ACTIVE_RANGE.powi(2)
                    || sample(&mut self.solids, world, c, surface) != Material::Air
                    || sample(&mut self.solids, world, bed, surface) != Material::Water
                    || !self.unique.insert(c)
                {
                    continue;
                }
                self.airborne.push(Parcel {
                    position,
                    velocity,
                    age: 0.,
                    owner: None,
                });
                self.supplied += 1;
            }
        }

        #[cfg(test)]
        let film=std::time::Instant::now();
        let acceleration = DVec3::NEG_Y * 9.80665;
        let mut i = 0;
        while i < self.airborne.len() {
            let p = &self.airborne[i];
            let position = p.position;
            let owner = p.owner;
            let from_cell = Cell::from_meters(position.to_array());
            let increment = p.velocity * STEP + acceleration * (0.5 * STEP * STEP);
            // Once outside the active reach, transfer to its downstream boundary.
            let outside = (owner.is_none()
                && position.distance_squared(eye) > (ACTIVE_RANGE + 24.).powi(2))
                || p.age > PARCEL_LIFETIME;
            let hit = if outside {
                None
            } else {
                parcel_ray::cast(
                    from_cell,
                    position,
                    increment,
                    increment.length(),
                    |cell| {
                        let material = sample(&mut self.solids, world, cell, surface);
                        (material != Material::Air).then_some(material)
                    },
                )
            };
            // A clear flight cannot return volume or attach to the bed.
            if let Some(key) = owner.filter(|_| outside || hit.is_some()) {
                if let Some(s) = self
                    .sources
                    .iter_mut()
                    .find(|source| source.key == key)
                    .and_then(|source| source.spillway.as_mut())
                {
                    let landed = hit.is_some_and(|hit| {
                        if hit.material == Material::Water {
                            s.land(1, hit.cell, p.velocity.length());
                            return true;
                        }
                        let height = hit.cell.y + i64::from((hit.normal[1] > 0) as u8);
                        s.attach(Cell {
                            y: height,
                            ..hit.cell
                        })
                    });
                    if landed || outside {
                        if !landed {
                            s.return_upstream();
                        }
                        self.unique.remove(&from_cell);
                        self.airborne.swap_remove(i);
                        self.returned += 1;
                        continue;
                    }
                }
            }
            if let Some(hit) =
                hit.filter(|h| physical && h.material != Material::Water && h.normal != [0; 3])
            {
                // Liquid deflects off exposed rock. Keep its tangential
                // momentum so it can go down stepped beds and leave edges.
                let normal = DVec3::from_array(hit.normal.map(f64::from));
                let parcel = &mut self.airborne[i];
                let velocity = parcel.velocity + acceleration * STEP;
                let into = velocity.dot(normal).min(0.);
                // A free liquid sheet keeps flowing over the rock instead
                // of braking to rest each time gravity presses it downward.
                let friction = if normal.y > 0. { 0.998 } else { 0.91 };
                let tangent = (velocity - normal * into) * friction;
                let contact =
                    position + increment.normalize_or_zero() * hit.distance + normal * 0.002;
                let remaining = STEP * (1. - hit.distance / increment.length()).max(0.);
                let slide = tangent * remaining;
                let slide_dist = slide.length();
                let next = if slide_dist > 0.002 {
                    let collision =
                        raycast_cells(contact.to_array(), slide.to_array(), slide_dist, |cell| {
                            let material = sample(&mut self.solids, world, cell, surface);
                            (material != Material::Air).then_some(material)
                        });
                    if let Some(wet) = collision.filter(|h| h.material == Material::Water) {
                        if let Some(s) = owner
                            .and_then(|key| {
                                self.sources.iter_mut().find(|source| source.key == key)
                            })
                            .and_then(|source| source.spillway.as_mut())
                        {
                            s.land(1, wet.cell, parcel.velocity.length());
                        }
                        self.unique.remove(&from_cell);
                        self.airborne.swap_remove(i);
                        self.returned += 1;
                        continue;
                    }
                    contact
                        + slide
                            * collision.map_or(1., |h| (h.distance - 0.002).max(0.) / slide_dist)
                } else {
                    contact
                };
                let next_cell = Cell::from_meters(next.to_array());
                if next_cell == from_cell || self.unique.insert(next_cell) {
                    if next_cell != from_cell {
                        self.unique.remove(&from_cell);
                    }
                    parcel.position = next;
                }
                parcel.velocity = tangent - normal * (0.13 * into);
                parcel.age += STEP;
                i += 1;
            } else if outside || hit.is_some() {
                if let Some(s) = owner
                    .and_then(|key| self.sources.iter_mut().find(|source| source.key == key))
                    .and_then(|source| source.spillway.as_mut())
                {
                    s.return_upstream();
                }
                self.unique.remove(&from_cell);
                self.airborne.swap_remove(i);
                self.returned += 1;
            } else {
                let next_cell = Cell::from_meters((position + increment).to_array());
                let parcel = &mut self.airborne[i];
                parcel.age += STEP;
                if next_cell == from_cell || self.unique.insert(next_cell) {
                    if next_cell != from_cell {
                        self.unique.remove(&from_cell);
                    }
                    parcel.position += increment;
                    parcel.velocity += acceleration * STEP;
                } else {
                    // A wet cell holds one whole unit. Congestion removes
                    // relative momentum while the occupied neighbour moves.
                    let damping = if physical { 0.92 } else { 0.62 };
                    parcel.velocity = (parcel.velocity + acceleration * STEP) * damping;
                }
                i += 1;
            }
        }
        #[cfg(test)]
        {
            self.cost[0]+=(film-start).as_secs_f64();
            self.cost[1]+=film.elapsed().as_secs_f64();
        }
    }
}

fn sample(
    cache: &mut BedCells,
    world: &World,
    cell: Cell,
    surface: Option<&Surface>,
) -> Material {
    if let Some(wet) = surface.and_then(|water| water.occupancy(cell)) {
        return if wet { Material::Water } else { Material::Air };
    }
    cache.material(world, cell)
}

// Each fixed world position identifies the nearest physical reach. Pinned
// columns and airborne units use the ordinary native rendering path.
fn water_anchors() -> Vec<DVec3> {
    std::env::var("FRONTIER_WATER_ANCHORS")
        .unwrap_or_default()
        .split(';')
        .filter_map(|triple| {
            let values = triple
                .split(',')
                .map(|x| x.trim().parse::<f64>())
                .collect::<Result<Vec<_>, _>>()
                .ok()?;
            let p = DVec3::from_array(values.try_into().ok()?);
            (p.is_finite() && p.abs().max_element() < 1e10).then_some(p)
        })
        .take(MAX_SOURCES)
        .collect()
}

fn anchored_sources(world: &World, anchors: &[DVec3]) -> Vec<Source> {
    let mut sources = Vec::new();
    let mut keys = HashSet::new();
    for &anchor in anchors {
        if let Some(mut s) = discover(world, anchor)
            .into_iter()
            .find(|s| s.spillway.is_some())
        {
            if keys.insert(s.key) {
                s.pinned = true;
                sources.push(s);
            }
        }
    }
    sources
}

fn discover_anchored(world: &World, eye: DVec3, anchors: &[DVec3]) -> Vec<Source> {
    let mut sources = anchored_sources(world, anchors);
    let mut keys: HashSet<_> = sources.iter().map(|s| s.key).collect();
    if sources.len() < MAX_SOURCES {
        let local = discover(world, eye)
            .into_iter()
            .filter(|s| keys.insert(s.key));
        sources.extend(local.take(MAX_SOURCES - sources.len()));
    }
    sources
}

fn discover(world: &World, eye: DVec3) -> Vec<Source> {
    let Some(terrain) = world.fbm_terrain().filter(|t| t.native_lattice_enabled()) else {
        return Vec::new();
    };
    // Ordinary high-altitude flyovers do not need to materialize a local
    // hydraulic volume. The margin includes the full vertical reach of a fall.
    if eye.y - world.ground_height_m(eye.x, eye.z) > 110. {
        return Vec::new();
    }
    let mut reaches: Vec<_> = terrain
        .waterfall_reaches(
            [eye.x - ACTIVE_RANGE, eye.z - ACTIVE_RANGE],
            [eye.x + ACTIVE_RANGE, eye.z + ACTIVE_RANGE],
        )
        .into_iter()
        .filter_map(|reach| {
            let a = DVec3::from_array(reach.upstream);
            let b = DVec3::from_array(reach.downstream);
            let ab = b - a;
            let nearest = a + ab * (ab.dot(eye - a) / ab.length_squared()).clamp(0., 1.);
            let distance = nearest.distance_squared(eye);
            (distance <= ACTIVE_RANGE.powi(2)).then_some((distance, reach))
        })
        .collect();
    reaches.sort_by(|a, b| a.0.total_cmp(&b.0));
    reaches
        .into_iter()
        .filter_map(|(_, reach)| Source::for_reach(world, reach))
        .take(LOCAL_SOURCES)
        .collect()
}

impl Source {
    fn for_reach(world: &World, reach: WaterfallReach) -> Option<Self> {
        let start = DVec3::from_array(reach.upstream);
        let end = DVec3::from_array(reach.downstream);
        let channel = DVec3::new(end.x - start.x, 0., end.z - start.z).normalize_or_zero();
        if channel == DVec3::ZERO {
            return None;
        }
        let side = DVec3::Y.cross(channel);
        if world
            .fbm_terrain()
            .is_some_and(|terrain| terrain.physical_waterfalls())
        {
            if std::env::var_os("FRONTIER_WATERFALL_SPRAY").is_none() {
                if let Some(spillway) = Spillway::new(world, reach) {
                    return Some(Self {
                        key: Cell::from_meters(reach.upstream),
                        pinned: false,
                        jets: Vec::new(),
                        phase: 0.,
                        emitted: 0,
                        rate: 0.,
                        spillway: Some(spillway),
                    });
                }
            }
            return Self::lip_supply(world, reach, start, end, channel, side);
        }
        let mut jets = Vec::new();
        let edge = voxel_size();
        // Use the first exposed water voxel found for each lane. A broad
        // crest feeds several lanes through its steep extent.
        for t in [0.06, 0.22, 0.38, 0.55, 0.72, 0.84] {
            for lane in -5_i32..=5 {
                let lane = f64::from(lane);
                let p = start.lerp(end, t) + side * (lane * reach.half_width * 0.128);
                let c = Cell::from_meters(p.to_array());
                let column = world.column(c.x, c.z);
                let Some(stage) = column
                    .terrain_column()
                    .filter(|v| v.visible_top > v.ground_top)
                    .map(|v| v.visible_top)
                else {
                    continue;
                };
                let top = Cell { y: stage, ..c };
                let bed = Cell { y: stage - 1, ..c };
                if column.material(bed.y) != Material::Water
                    || column.material(top.y) != Material::Air
                {
                    continue;
                }
                let origin = DVec3::from_array(top.center_m());
                let speed = 2.4 + 0.5 * (lane * 4.19 + t * 77.3).sin();
                let lift = 0.70 + 0.72 * (lane * 3.89 + t * 31.).cos().abs();
                jets.push(Jet {
                    origin,
                    velocity: channel * speed
                        + side * (0.38 * (lane + t * 11.).sin())
                        + DVec3::Y * lift,
                });
                debug_assert!((origin.y - stage as f64 * edge).abs() <= edge);
            }
        }
        (!jets.is_empty()).then_some(Self {
            key: Cell::from_meters(reach.upstream),
            rate: (jets.len() as f64 * 4.4).clamp(20., 270.),
            pinned: false,
            jets,
            phase: 0.,
            emitted: 0,
            spillway: None,
        })
    }

    fn lip_supply(
        world: &World,
        reach: WaterfallReach,
        start: DVec3,
        end: DVec3,
        channel: DVec3,
        side: DVec3,
    ) -> Option<Self> {
        let length = (end - start).dot(channel);
        let lanes = (reach.half_width / 0.30).ceil() as i32;
        let lanes = lanes.clamp(5, 48);
        let mut jets = Vec::new();
        for lane in -lanes..=lanes {
            let across = 0.88 * reach.half_width * f64::from(lane) / f64::from(lanes);
            let mut inlet = None;
            for step in 0..=((length + 13.) / 0.25).ceil() as i32 {
                let along = f64::from(step) * 0.25 - 12.;
                let p = start + channel * along + side * across;
                let c = Cell::from_meters(p.to_array());
                let col = world.column(c.x, c.z);
                let water = col
                    .terrain_column()
                    .filter(|v| v.visible_top > v.ground_top);
                if let Some(head) = water.map(|v| v.visible_top) {
                    let top = Cell { y: head, ..c };
                    if head as f64 * voxel_size() >= start.y - 4.5
                        && col.material(head - 1) == Material::Water
                        && col.material(head) == Material::Air
                    {
                        inlet = Some(DVec3::from_array(top.center_m()));
                        continue;
                    }
                }
                if let Some(origin) = inlet.take() {
                    // A column left the upper reservoir. Give the parcel
                    // its inlet velocity; gravity and the bed make the fall.
                    jets.push(Jet {
                        origin,
                        velocity: channel * (4.0 + (across * 2.17).sin() * 0.67)
                            + side * ((across * 3.21).sin() * 0.28)
                            + DVec3::Y * (0.35 + (across * 5.07).cos().abs() * 0.60),
                    });
                    break;
                }
            }
        }
        (!jets.is_empty()).then_some(Self {
            key: Cell::from_meters(reach.upstream),
            rate: (jets.len() as f64 * 23.).clamp(30., 1900.),
            pinned: false,
            jets,
            phase: 0.,
            emitted: 0,
            spillway: None,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn supplied_units_cross_air_and_rejoin_water_without_loss() {
        let mut world = World::new(7);
        let source = Cell {
            x: 12,
            y: 6400,
            z: 4,
        };
        let origin = DVec3::from_array(source.center_m());
        world.set(
            Cell {
                y: source.y - 1,
                ..source
            },
            Material::Water,
        );
        for dx in -8..=8 {
            for dz in -8..=8 {
                world.set(
                    Cell {
                        x: source.x + dx,
                        y: source.y - 4,
                        z: source.z + dz,
                    },
                    Material::Water,
                );
            }
        }
        let launcher = Source {
            key: source,
            pinned: false,
            jets: vec![Jet {
                origin,
                velocity: DVec3::new(0.20, 1.10, 0.),
            }],
            phase: 0.,
            emitted: 0,
            rate: 30.,
            spillway: None,
        };
        let mut water = WaterVoxels {
            sources: vec![launcher],
            ..Default::default()
        };
        for _ in 0..17 {
            water.step(&world, origin, None);
        }
        assert!(water
            .airborne
            .iter()
            .any(|p| p.position.y > origin.y + 0.04));
        let [supplied, airborne, returned] = water.counts();
        assert!(supplied > 0 && airborne > 0);
        assert_eq!(supplied, airborne + returned);
        water.sources.clear();
        for _ in 0..90 {
            water.step(&world, origin, None);
        }
        assert_eq!(water.counts(), [supplied, 0, supplied]);
    }
    #[test]
    fn surveyed_alcove_supplies_airborne_native_water() {
        use frontier_world::{FbmParams, FbmRecipe, FbmTerrain};
        for (seed, eye) in [
            (19, DVec3::new(1851.59375, 149.09375, 3651.34375)),
            (40961, DVec3::new(3942.03125, 64.28125, 8528.65625)),
        ] {
            let terrain = FbmTerrain::new(
                seed,
                FbmParams {
                    recipe: FbmRecipe::Eroded,
                    ..Default::default()
                },
            )
            .unwrap()
            .with_native_detail();
            let world = World::from_fbm_terrain(terrain).with_module_flora(true);
            let sources = discover(&world, eye);
            assert!(
                !sources.is_empty(),
                "the waterfall should supply from its surveyed river"
            );
            let mut state = WaterVoxels {
                sources,
                ..Default::default()
            };
            let mut peak = 0;
            let start = std::time::Instant::now();
            for _ in 0..270 {
                state.step(&world, eye, None);
                peak = peak.max(state.airborne.len());
                assert_eq!(state.unique.len(), state.airborne.len());
            }
            let [supplied, airborne, returned] = state.counts();
            eprintln!("waterfall seed {seed}: {supplied} supplied, {airborne} airborne, {returned} returned, peak {peak}; 270 physics ticks took {:.1} ms",
                start.elapsed().as_secs_f64()*1000.);
            assert!(supplied >= 100 && peak >= 20 && returned > 0);
            assert_eq!(supplied, airborne + returned);
        }
    }

    #[test]
    #[ignore = "five full spillway domains, fixed-step capacity measurement"]
    fn five_pinned_spillways_share_the_native_parcel_pool() {
        use frontier_world::{FbmParams, FbmRecipe, FbmTerrain};
        let terrain = FbmTerrain::new(
            19,
            FbmParams {
                recipe: FbmRecipe::Eroded,
                ..Default::default()
            },
        )
        .unwrap()
        .with_native_detail()
        .with_physical_waterfalls();
        let world = World::from_fbm_terrain(terrain);
        let anchors = [
            [1845.53, 158.65, 3651.22],
            [2123.17, 47.68, 5912.43],
            [4766.64, 106.01, 3698.53],
            [6446.75, 113.07, 671.77],
            [6555.26, 64.95, 5051.53],
            [6179.24, 47.79, 6970.05],
            [-4379.48, 184.21, -5282.89],
        ]
        .map(DVec3::from_array);
        let mut sources = anchored_sources(&world, &anchors);
        sources.truncate(5);
        assert_eq!(sources.len(), 5);
        let mut water = WaterVoxels {
            sources,
            pinned: 5,
            fixed: true,
            ..Default::default()
        };
        let start = std::time::Instant::now();
        let mut peak = 0;
        for _ in 0..360 {
            water.step(&world, DVec3::new(3900., 2500., 3700.), None);
            let [incoming, upper, film, pool, out, _, back, imports] = water.spillway_counts();
            assert_eq!(
                incoming + back + imports,
                upper + film + pool + out + water.airborne.len() as u64
            );
            peak = peak.max(water.airborne.len());
            assert!(peak <= MAX_AIRBORNE);
        }
        let ms = start.elapsed().as_secs_f64() * 1000. / 360.;
        let mut words = Vec::new();
        for s in &water.sources {
            let spill = s.spillway.as_ref().unwrap();
            eprintln!(
                "reach {:?}, {:?}, {} released",
                s.key,
                spill.balance(),
                spill.released
            );
            assert!(spill.film > 0 || spill.released > 0);
            if spill.released == 0 {
                // Some beds carry the entire flow as supported film.
                // Compare with a dedicated parcel budget before diagnosing starvation.
                let mut solo = WaterVoxels {
                    sources: anchored_sources(&world, &[DVec3::from_array(s.key.center_m())]),
                    ..Default::default()
                };
                assert_eq!(solo.sources[0].key, s.key);
                for _ in 0..360 {
                    solo.step(&world, DVec3::ZERO, None);
                }
                let alone = solo.sources[0].spillway.as_ref().unwrap().released;
                eprintln!("solo {:?}, {} airborne releases", s.key, alone);
                assert_eq!(alone, 0, "a supplied drop was starved by the shared budget");
            }
            spill.publish_columns(&mut words).unwrap();
        }
        eprintln!(
            "5 reaches {ms:.3} ms/tick, {peak} peak parcels, {} column bytes",
            words.len() * 4
        );
    }

    #[test]
    fn anchored_water_matches_near_and_six_kilometre_observers() {
        use frontier_world::{FbmParams, FbmRecipe, FbmTerrain};
        let terrain = FbmTerrain::new(
            19,
            FbmParams {
                recipe: FbmRecipe::Eroded,
                ..Default::default()
            },
        )
        .unwrap()
        .with_native_detail()
        .with_physical_waterfalls();
        let world = World::from_fbm_terrain(terrain);
        let lip = DVec3::new(1850.48, 151.05, 3660.75);
        let far = lip + DVec3::Y * 6000.;
        let make = |eye| {
            let sources = discover_anchored(&world, eye, &[lip]);
            assert_eq!(sources.len(), 1);
            assert!(sources[0].pinned);
            WaterVoxels {
                sources,
                pinned: 1,
                ..Default::default()
            }
        };
        let mut fixed = make(lip);
        let mut moving = make(far);
        let mut peak = 0;
        let start = std::time::Instant::now();
        for tick in 0..360 {
            if tick == 240 {
                let bytes = moving.encode(world.seed()).unwrap();
                let mut loaded = make(far);
                assert!(loaded
                    .resume(&bytes[..bytes.len() - 1], world.seed())
                    .is_err());
                loaded.resume(&bytes, world.seed()).unwrap();
                assert_eq!(loaded.encode(world.seed()).unwrap(), bytes);
                eprintln!("fall checkpoint {} bytes", bytes.len());
                moving = loaded;
            }
            fixed.step(&world, lip, None);
            moving.step(
                &world,
                if (120..240).contains(&tick) { lip } else { far },
                None,
            );
            assert_eq!(fixed.spillway_counts(), moving.spillway_counts());
            assert_eq!(fixed.counts(), moving.counts());
            peak = peak.max(moving.airborne.len());
            assert!(fixed
                .airborne
                .iter()
                .zip(&moving.airborne)
                .all(|(a, b)| a.position == b.position && a.velocity == b.velocity));
            let [supplied, upper, film, pool, out, _, back, imported] = fixed.spillway_counts();
            assert_eq!(
                supplied + back + imported,
                upper + film + pool + out + fixed.airborne.len() as u64
            );
        }
        assert!(peak > 0);
        let mut a = Vec::new();
        let mut b = Vec::new();
        fixed.sources[0]
            .spillway
            .as_ref()
            .unwrap()
            .publish_columns(&mut a)
            .unwrap();
        moving.sources[0]
            .spillway
            .as_ref()
            .unwrap()
            .publish_columns(&mut b)
            .unwrap();
        assert!(!a.is_empty() && a == b);
        eprintln!(
            "{} peak parcels, {} column bytes, {:.3} ms/tick including comparisons",
            peak,
            a.len() * 4,
            start.elapsed().as_secs_f64() * 1000. / 720.
        );
    }

    #[test]
    fn pinned_publication_tracks_steps_edits_and_reload() {
        use frontier_world::{FbmParams, FbmRecipe, FbmTerrain};
        let terrain = FbmTerrain::new(19, FbmParams {
            recipe: FbmRecipe::Eroded, ..Default::default()
        }).unwrap().with_native_detail().with_physical_waterfalls();
        let mut world = World::from_fbm_terrain(terrain);
        let anchor = DVec3::new(1845.53, 158.65, 3651.22);
        let mut water = WaterVoxels::fixed_reaches(&world, vec![anchor]).unwrap();
        let waves = Surface::default();
        water.advance_scene(&world, anchor, 0., &waves, true, true);
        let first = water.flow_generation;
        assert_ne!(first, 0);
        let bytes = water.checkpoint(&world).unwrap();
        water.advance_scene(&world, anchor, 0., &waves, true, true);
        assert_eq!(water.flow_generation, first);
        water.advance_scene(&world, anchor, 0.02, &waves, true, false);
        water.advance_scene(&world, anchor, 0., &waves, true, true);
        let second = water.flow_generation;
        assert_ne!(second, first);
        water = WaterVoxels::fixed_reaches(&world, vec![anchor]).unwrap();
        water.resume(&bytes, world.seed()).unwrap();
        water.advance_scene(&world, anchor, 0., &waves, true, true);
        let restored = water.flow_generation;
        assert_ne!(restored, second);
        assert_ne!(restored, first);
        // Cross landing boundaries on both schedules, including slices
        // with no transport tick or no presentation. Compare the CPU
        // continuation as well as what actually reaches the renderer.
        let mut serial = WaterVoxels::fixed_reaches(&world, vec![anchor]).unwrap();
        let mut motion = Surface::default();
        let mut reference = Surface::default();
        let mut worker = None;
        let dt = crate::physics::SceneTime::DT;
        for tick in 0..32 {
            let publish = tick % 4 == 3;
            serial.advance_scene(&world, anchor, dt, &waves, true, publish);
            serial.apply_landings(&world, &mut reference, anchor, dt);
            water.with_surface_step(
                &mut worker,
                &world,
                anchor,
                dt,
                true,
                publish,
                false,
                |fallback| {
                    if let Some(w) = fallback.before_boat(|w| {
                        w.advance_scene(&world, anchor, dt, &motion, true, publish);
                    }) {
                        w.apply_landings(&world, &mut motion, anchor, dt);
                    }
                },
            );
            assert_eq!(water.landing_clock, serial.landing_clock);
            if publish {
                assert_eq!(water.flow_words, serial.flow_words);
                assert_eq!(water.render_cells, serial.render_cells);
            }
        }
        assert!(water.checkpoint(&world).unwrap() == serial.checkpoint(&world).unwrap());
        // While the far reach advances the previous complete publication
        // stays drawable. The save barrier must recover every elapsed tick.
        let distant = anchor + DVec3::X * 500.;
        for _ in 0..6 {
            let dt = 1. / 60.;
            serial.advance_scene(&world, distant, dt, &waves, true, true);
            serial.apply_landings(&world, &mut reference, distant, dt);
            let generation = water.flow_generation;
            water.with_surface_step(
                &mut worker,
                &world,
                distant,
                dt,
                true,
                true,
                true,
                |fallback| {
                    if let Some(w) = fallback.before_boat(|w| {
                        w.advance_scene(&world, distant, dt, &motion, true, true);
                    }) {
                        w.apply_landings(&world, &mut motion, distant, dt);
                    }
                },
            );
            if worker.as_ref().is_some_and(|w| w.pending.is_some()) {
                assert_eq!(water.flow_generation, generation);
            }
            water.finish_frame(&mut worker);
            assert_eq!(water.flow_words, serial.flow_words);
            assert_eq!(water.render_cells, serial.render_cells);
        }
        assert!(water.checkpoint(&world).unwrap() == serial.checkpoint(&world).unwrap());
        let restored = water.flow_generation;
        let edit = Cell { x: 1, y: 10000, z: 0 };
        let revision = world.revision();
        let material = if world.material(edit) == Material::Stone { Material::Air } else { Material::Stone };
        world.set(edit, material);
        assert_ne!(world.revision(), revision);
        water.advance_scene(&world, anchor, 0., &waves, true, true);
        assert_ne!(water.flow_generation, restored);
    }

    #[test]
    fn physical_spillway_keeps_a_stream_in_the_open_drop() {
        use frontier_world::{FbmParams, FbmRecipe, FbmTerrain};
        let terrain = FbmTerrain::new(
            19,
            FbmParams {
                recipe: FbmRecipe::Eroded,
                ..Default::default()
            },
        )
        .unwrap()
        .with_native_detail()
        .with_physical_waterfalls();
        let reach = terrain.waterfall_reaches([1820., 3620.], [1880., 3690.])[0];
        let world = World::from_fbm_terrain(terrain);
        let eye = DVec3::new(1850.48, 151.05, 3660.75);
        let sources = discover(&world, eye);
        assert!(!sources.is_empty());
        let mut state = WaterVoxels {
            sources,
            ..Default::default()
        };
        let mut waves = Surface::default();
        let mut pool_ripple = 0;
        let start = std::time::Instant::now();
        for _ in 0..1350 {
            state.step(&world, eye, None);
            waves.observe(&world);
            waves.advance(STEP as f32);
            state.apply_landings(&world, &mut waves, eye, STEP as f32);
            if let Some((_, _, cells)) = waves
                .frame()
                .filter(|(_, b, _)| f64::from(b.max[1]) * voxel_size() < reach.downstream[1] + 2.)
            {
                pool_ripple = pool_ripple.max(cells.iter().filter(|&&d| d != 0).count());
            }
            let [supplied, upper, film, pool, exported, _, backwater, pool_imported] = state.spillway_counts();
            assert_eq!(
                supplied + backwater + pool_imported,
                upper + film + pool + exported + state.airborne.len() as u64
            );
        }
        let counts = state.spillway_counts();
        let mut runs = Vec::new();
        let mut peaks = 0;
        let head = DVec3::from_array(reach.upstream);
        let downstream = (DVec3::from_array(reach.downstream) - head)
            .with_y(0.)
            .normalize();
        let cross = DVec3::Y.cross(downstream);
        let mut wet_sections = 0;
        for source in state
            .sources
            .iter()
            .filter_map(|source| source.spillway.as_ref())
        {
            source.runs(&mut runs);
            source.check_published_volume();
            source.check_water_joins(reach);
            peaks = peaks.max(source.isolated_crest());
            wet_sections += (0..12)
                .filter(|&section| {
                    [-0.5, 0., 0.5].into_iter().all(|across| {
                        let p = head + downstream * f64::from(section) + cross * across;
                        let cell = Cell::from_meters(p.to_array());
                        let bed = world.column(cell.x, cell.z).ground_height_cells();
                        source.contains(Cell { y: bed, ..cell })
                    })
                })
                .count();
        }
        let extent = runs.iter().fold([i64::MAX, i64::MIN], |[lo, hi], run| {
            [
                lo.min(run.cell.y),
                hi.max(run.cell.y + i64::from(run.height)),
            ]
        });
        eprintln!("dense spillway {counts:?}, {} runs, {} moving 3D voxels, height {extent:?}, {wet_sections}/12 wet center sections, {peaks} cell isolated crest, {pool_ripple} active pool ripple columns, 1350 steps in {:.1} ms",runs.len(),state.airborne.len(),start.elapsed().as_secs_f64()*1000.);
        assert!(
            counts[2] > 1000,
            "the spillway must contain a full moving body"
        );
        assert!(counts[5] > 0, "the lower pool must receive the inflow");
        assert!(
            wet_sections >= 10,
            "the central channel should carry the flow"
        );
        assert!(
            peaks < 8,
            "a single column should not tower over all four neighbors"
        );
        assert!(
            pool_ripple >= 32,
            "the actual pool should show a distributed wave"
        );
        assert!(runs.iter().any(|r| r.face == 2 && r.width > 1));
    }
}

#[cfg(test)]
#[path = "source_capacity.rs"]
mod source_capacity;
