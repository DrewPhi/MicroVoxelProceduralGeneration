//! A local shallow-water surface with integer, volume-conserving cell transfers.
//! Flux is continuous. Splashes accumulate whole-cell transfers per face.
//! Wind-driven flow rounds integrated column changes within each wet basin.
use frontier_world::{voxel_size, Cell, Material, World};
use glam::{DVec3, Vec2, Vec3};
use std::{
    sync::mpsc::{self, Receiver, TryRecvError},
    time::Instant,
};


/// Static part of the native water query for a given wave excursion
/// limit and world column. Local wakes and wave phase remain dynamic.
#[derive(Clone, Copy)]
pub(crate) struct SeaColumn {
    bed: i64,
    support: i32,
}

impl SeaColumn {
    pub(crate) fn resolve(world: &World, limit: i32, cell: Cell) -> Option<Self> {
        // A roof says nothing about a sea cave below it. Highlands uses
        // the actual three-dimensional contact cell in Surface::occupancy.
        if world.is_highlands() { return None; }
        let column = world.column(cell.x, cell.z);
        let base = column.terrain_column()?;
        let bed = base.ground_top;
        let coast = crate::ocean::coastal();
        if base.visible_top != bed.max(0) || bed >= i64::from(limit)
            || (bed >= 0 && !coast) || (bed < 0 && column.material(-1) != Material::Water) {
            return None;
        }
        if (world.terrain_edits().len() != 0 || world.fluid_edits().len() != 0)
            && !world.edit_boundaries_in_columns([cell.x,cell.z],[cell.x+1,cell.z+1]).is_empty() {
            return None;
        }
        let mut support = 0;
        if coast && bed >= -3 * i64::from(limit) {
            support = frontier_world::native_lattice::ocean_support(world.fbm_terrain()?, [cell.x,cell.z]);
            if support <= 0 && bed >= 0 { return None; }
        }
        Some(Self { bed, support })
    }

    #[inline]
    pub(crate) fn level(self, field: &crate::ocean::Field, cell: Cell, local: i32) -> (i64,i64) {
        let top = if self.support > 0 {
            i64::from(field.coast_head(cell.x,cell.z,self.bed as i32,self.support,local))
        } else {
            i64::from(local + field.delta(cell.x,cell.z,-self.bed)).max(self.bed + 1)
        };
        (self.bed, top)
    }
}

pub(crate) fn sea_level(world:&World,field:&crate::ocean::Field,cell:Cell,local:i32)->Option<(i64,i64)> {
    Some(SeaColumn::resolve(world, field.limit(), cell)?.level(field, cell, local))
}

pub(crate) const SIDE: usize = 128;
#[path="wave_regions.rs"]
mod regions;
#[path = "wave_impulses.rs"]
mod impulses;
use impulses::{Projection, Rejection};
#[path = "wake_checkpoint.rs"]
mod checkpoint;
#[path = "highlands_water.rs"]
mod highlands;
const COUNT: usize = SIDE * SIDE;
// Four packed native regions fit the existing 64 KiB uniform limit.
pub(crate) const REGIONS: usize = 4;
pub(crate) const MAX_LIFT: i32 = 8;
const STEP: f32 = 1. / 120.;
const LIFE: f32 = 5.;
pub(crate) const ACTIVE_DEPTH_M: f32 = 0.42;
const IMPULSE_DEPTH_M: f32 = 0.085;
// A hull and both oars can submit several impulses per 120 Hz step.
// Keep a quarter second of eight simultaneous emitters during survey
// construction. Allocate on demand and keep overload eviction O(1).
const MAX_IMPULSES: usize = 8 * 120 / 4;

pub(crate) fn enabled() -> bool {
    static ENABLED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ENABLED.get_or_init(|| std::env::var_os("FRONTIER_WATER_PHYSICAL").is_none_or(|v| v != "0"))
}

#[derive(Clone, Copy)]
struct Impulse {
    point: DVec3,
    stage: f64,
    momentum: Vec3,
    strength: f32,
    radius: f64,
}

#[derive(Clone, Copy, Default)]
struct Column {
    head: i32,
    depth: u8,
    room: u8,
}

#[derive(Clone, Copy, Default)]
struct Edge {
    speed: f32,
    credit: f32,
    section: f32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Bounds {
    pub origin: [i64; 2],
    pub min: [i32; 3],
    pub max: [i32; 3],
    pub rise: i32,
    pub fall: i32,
}

#[derive(Clone)]
struct Patch {
    stage: f64,
    origin: [i64; 2],
    columns: Vec<Column>,
    occupied: Vec<i8>,
    height: Vec<f32>,
    step_height: Vec<f32>,
    edges: Vec<[Edge; 2]>,
    depth: Vec<f32>,
    current: [f32; 2],
    // Wind is sampled from the world weather grid. Pressure forcing uses
    // metres of equivalent water head, never direct changes to occupancy.
    target_wind: Vec2,
    wind: Vec2,
    phase: Vec2,
    pressure: Vec<f32>,
    basins: Vec<Vec<usize>>,
    candidates: Vec<(f32, usize)>,
    crest_cells: Vec<usize>,
    uniform_sea: bool,
    weather_driven: bool,
    age: f32,
    through: u64,
}

#[derive(Default)]
pub(crate) struct Surface {
    pub(crate) stream: crate::highlands_play::Stream,
    // Derived from the live hull each step, never persisted as solver data.
    pub(crate) dry_hull:Option<crate::rowboat::DryHull>,
    pub(crate) shore: Option<crate::shore::Shore>,
    pub(crate) ocean: crate::ocean::Ocean,
    patch: Option<Patch>,
    satellites: Vec<Surface>,
    pending: Option<Receiver<(World, Patch)>>,
    impulses: std::collections::VecDeque<Impulse>,
    totals: impulses::Totals,
    last_wind: f32,
    waterfall_hold: f32,
    clock: f32,
    timeline: crate::physics::Clock,
    generation: u64,
    bounds: Option<Bounds>,
    positions: Vec<i8>,
    source: Option<World>,
    pub transfers: u64,
    pub contacts: u64,
    pub cpu_ms: f64,
}

impl Surface {
    // Queries on the detached-body worker see just the last published waves.
    // The owner keeps the patch builder, pending impulses and live water clock.
    pub(crate) fn collision_snapshot(&self) -> Self {
        debug_assert!(self.shore.is_none() && self.dry_hull.is_none());
        let mut snapshot = Self {
            stream: self.stream.clone(),
            patch: self.patch.clone(),
            bounds: self.bounds,
            positions: self.positions.clone(),
            source: self.source.clone(),
            satellites: self.satellites.iter().map(Self::collision_snapshot).collect(),
            ..Default::default()
        };
        snapshot.ocean.field = self.ocean.field;
        snapshot
    }

    pub fn fits(&self, point: DVec3) -> bool {
        self.patch_at(Cell::from_meters(point.to_array()))
            .is_some_and(|p| p.fits(point, point.y, 0))
    }

    pub(crate) fn fits_waterfall_contact(&self, point: DVec3) -> bool {
        self.patch_at(Cell::from_meters(point.to_array()))
            .is_some_and(|p| p.fits(point, point.y, 7))
    }

    pub fn frame(&self) -> Option<(u64, Bounds, &[i8])> {
        Some((self.generation, self.bounds?, &self.positions))
    }

    // Preserve exact [-8,8] integer occupancy in the low five bits.
    // Three signed spare bits carry the solver residue for lighting.
    pub(crate) fn pack_surface(&self, out: &mut [u8]) {
        let patch = self.patch.as_ref().expect("published water patch");
        let units = 1. / voxel_size() as f32;
        // A pressure ripple can precede the first whole-cell transfer,
        // and persist after the last crest subsides.
        let published = self.bounds.is_some();
        for (i, (byte, &height)) in out.iter_mut().zip(&patch.height).enumerate() {
            let cells = if published { self.positions[i] } else { 0 };
            let residual = ((height * units - f32::from(cells)) * 8.).round().clamp(-4., 3.) as i8;
            *byte = (cells as u8 & 31) | ((residual as u8) << 5);
        }
    }

    // Reconstruct the horizontal flow between staggered faces. Edge
    // velocities are perturbations. The solver adds river advection
    // separately, so callers must supply the background flow only once.
    pub(crate) fn wake_current(&self, point: DVec3, stage: f64) -> Vec3 {
        let c = Cell::from_meters(point.to_array());
        let Some(p) = self.patch_at(c) else { return Vec3::ZERO };
        let Some(i) = p.index([c.x, c.z]) else { return Vec3::ZERO };
        let col = p.columns[i];
        let dx = voxel_size();
        let base = f64::from(col.head) * dx;
        if p.age >= LIFE || col.depth == 0 || (stage - base).abs() > 0.5 * dx {
            return Vec3::ZERO;
        }
        // The shallow-water solver only represents its coupled top layer.
        // Suppress unrelated lower aquifers, including under solid shelves.
        let top = base + f64::from(p.occupied[i]) * dx;
        let immersion = ((top - point.y).max(0.) as f32 / p.depth[i].max(1e-6)).min(1.);
        let sample = |axis: usize, stride: usize, inside: bool, fraction: f32| {
            let speed = |e: Edge| if e.section > 0. { e.speed.clamp(-3., 3.) } else { 0. };
            let low = if inside { speed(p.edges[i-stride][axis]) } else { 0. };
            let high = speed(p.edges[i][axis]);
            low + (high - low) * fraction
        };
        let x = sample(0, 1, i % SIDE != 0, (point.x / dx - c.x as f64) as f32);
        let z = sample(1, SIDE, i >= SIDE, (point.z / dx - c.z as f64) as f32);
        Vec3::new(x, 0., z) * (1. - immersion)
    }

    // The game shader consumes these published integer positions in
    // regions() order. Never expose a worker's next, unpublished patch.
    fn highlands_head(&self, cell: Cell) -> i64 {
        let lift = self.regions().find_map(|region| {
            if region.patch.as_ref()?.stage != 0. { return None; }
            let (_, bounds, cells) = region.frame()?;
            let x = cell.x.wrapping_sub(bounds.origin[0]) as usize;
            let z = cell.z.wrapping_sub(bounds.origin[1]) as usize;
            (x < SIDE && z < SIDE).then(|| cells[z * SIDE + x])
        }).unwrap_or(0);
        i64::from(self.ocean.field.displacement(cell.x, cell.z)) + i64::from(lift)
    }

    pub fn stage(&self, point: DVec3, base: Option<f64>) -> Option<f64> {
        let cell = Cell::from_meters(point.to_array());
        if let Some(world) = self.source.as_ref().filter(|w| w.is_highlands()) {
            if let Some((head, moved)) = self.channel_heads(cell) {
                if base == Some(head as f64 * voxel_size()) {
                    return Some(moved as f64 * voxel_size());
                }
            }
            if base.is_some_and(|h| h != 0.) { return base; }
            let top = self.highlands_head(cell);
            let surface = Cell { y: top - 1, ..cell };
            return self.is_water(world, surface).then_some(top as f64 * voxel_size());
        }
        if let Some((bed, top)) = self.shore.as_ref().and_then(|s| s.column(cell)) {
            return (top > bed).then_some(top as f64 * voxel_size());
        }
        if base == Some(0.) || (base.is_none() && point.y >= 0. && point.y <=
            crate::walking::EYE_HEIGHT + 0.3 + f64::from(self.ocean.field.limit()+MAX_LIFT)*voxel_size()) {
            if let Some((bed, top)) = self.sea_column(cell) {
                return (top > bed).then_some(top as f64 * voxel_size());
            }
        }
        let base = base?;
        Some(
            self.patch_at(cell)
                .and_then(|patch| {
                    let i = patch.index([cell.x, cell.z])?;
                    let head = f64::from(patch.columns[i].head) * voxel_size();
                    ((base - head).abs() < 0.5 * voxel_size())
                        .then(|| base + f64::from(patch.occupied[i]) * voxel_size())
                })
                .unwrap_or(base),
        )
    }

    fn sea_column(&self, cell: Cell) -> Option<(i64,i64)> {
        let field = &self.ocean.field;
        if field.limit() == 0 { return None; }
        let world = self.source.as_ref()?;
        let local = self.patch_at(cell).and_then(|p| {
            let i = p.index([cell.x,cell.z])?;
            Some(i32::from(p.occupied[i]))
        }).unwrap_or(0);
        sea_level(world,field,cell,local)
    }

    pub fn occupancy(&self, cell: Cell) -> Option<bool> {
        if !self.stream.cells.is_empty() && self.stream.cells.binary_search(&cell).is_ok() {
            return Some(true);
        }
        if let Some(world) = self.source.as_ref().filter(|w| w.is_highlands()) {
            // Supplied streams are themselves native edits. Restrict
            // movement to the surveyed, exposed water layer above its bed.
            if world.highlands_watershed.is_some() {
                if let Some((head, moved)) = self.channel_heads(cell) {
                    if (head.min(moved)..head.max(moved)).contains(&cell.y) {
                        return Some(cell.y < moved);
                    }
                }
            }
            // The game shader clips the raw analytical sea against rock
            // and explicit edits. Never infer an open column from a roof.
            let field = &self.ocean.field;
            if cell.y.unsigned_abs() > (field.limit() + MAX_LIFT) as u64 || world.has_cell_override(cell) {
                return None;
            }
            let top = self.highlands_head(cell);
            if !(top.min(0)..top.max(0)).contains(&cell.y) { return None; }
            return match world.material_without_fluid(cell) {
                Material::Water | Material::Air => Some(cell.y < top),
                _ => None,
            };
        }
        if let Some((bed, top)) = self.shore.as_ref().and_then(|s| s.column(cell)) {
            return (cell.y >= bed).then_some(cell.y < top);
        }
        if cell.y.unsigned_abs() <= (self.ocean.field.limit()+MAX_LIFT) as u64 {
            if let Some((bed,top)) = self.sea_column(cell) {
                let rest = bed.max(0);
                return (top.min(rest)..top.max(rest)).contains(&cell.y).then_some(cell.y < top);
            }
        }
        let patch = self.patch_at(cell)?;
        let i = patch.index([cell.x, cell.z])?;
        let before = i64::from(patch.columns[i].head);
        let after = before + i64::from(patch.occupied[i]);
        (before.min(after)..before.max(after))
            .contains(&cell.y)
            .then_some(cell.y < after)
    }

    pub fn is_water(&self, world: &World, cell: Cell) -> bool {
        self.occupancy(cell)
            .unwrap_or_else(|| world.contains_water(cell))
    }

    pub fn touches(&self, low: Cell, high: Cell) -> bool {
        if self.stream.intersects(low, high) { return true; }
        if self.shore.is_some() || self.satellites.iter().any(|s|s.touches(low,high)) { return true; }
        let extent = i64::from(self.ocean.field.limit());
        if extent > 0 && low.y <= extent && high.y >= -extent { return true; }
        self.bounds.is_some_and(|b| {
            low.x < b.origin[0] + i64::from(b.max[0])
                && high.x >= b.origin[0] + i64::from(b.min[0])
                && low.z < b.origin[1] + i64::from(b.max[2])
                && high.z >= b.origin[1] + i64::from(b.min[2])
                && low.y <= i64::from(b.max[1]) + extent
                && high.y >= i64::from(b.min[1]) - extent
        })
    }

    pub fn contact(&mut self, world: &World, point: DVec3, stage: f64, strength: f32, radius: f64) {
        let event = Impulse {
            momentum: Vec3::ZERO,
            point,
            stage,
            strength,
            radius,
        };
        self.deposit(world, event);
    }

    pub(crate) fn track(&mut self, world: &World, center: DVec3, stage: f64) {
        self.observe(world);
        if self.pending.is_none()
            && !self
                .patch
                .as_ref()
                .is_some_and(|p| p.fits(center, stage, 40))
        {
            self.request(world, center, stage);
        }
    }

    // Impulse delivered to surface water in N s. The vertical component
    // drives radial outflow. Horizontal momentum travels along wet faces.
    pub(crate) fn push(
        &mut self,
        world: &World,
        point: DVec3,
        stage: f64,
        momentum: Vec3,
        radius: f64,
    ) {
        self.totals.request(momentum);
        if momentum.length_squared() < 1e-7 {
            self.totals.reject(momentum, Rejection::Tiny);
            return;
        }
        self.deposit(
            world,
            Impulse {
                point,
                stage,
                momentum,
                strength: 0.,
                radius,
            },
        );
    }

    fn deposit(&mut self, world: &World, mut event: Impulse) {
        self.observe(world);
        if world.is_highlands() {
            let Some(stage) = self.coupled_stage(world, event.point, event.stage) else {
                self.totals.reject(event.momentum, Rejection::OutsideSurvey);
                return;
            };
            event.stage = stage;
        }
        self.contacts += 1;
        if !self.second_deposit(world,event) {self.deposit_here(world,event);}
    }

    fn deposit_here(&mut self,world:&World,event:Impulse) {
        if !world.fbm_terrain().is_some_and(|terrain| terrain.native_lattice_enabled()) {
            self.totals.reject(event.momentum, Rejection::Terrain);
            return;
        }
        let Impulse { point, stage, .. } = event;
        if let Some(patch) = self.patch.as_mut().filter(|p| p.fits(point, stage, 7)) {
            self.totals.apply(patch, event);
            return;
        }
        if self.impulses.len() == MAX_IMPULSES {
            let dropped = self.impulses.pop_front().unwrap();
            self.totals.reject(dropped.momentum, Rejection::QueueFull);
        }
        self.impulses.push_back(event);
        if self.pending.is_none() {
            self.request(world, point, stage);
        }
    }

    pub(crate) fn waterfall_contact(
        &mut self,
        world: &World,
        point: DVec3,
        strength: f32,
        radius: f64,
    ) {
        self.contact(world, point, point.y, strength, radius);
        self.waterfall_hold = 0.7;
    }

    // Wind/river disturbances enter the same pressure state as a footstep.
    // The short probe cadence bounds dry-terrain work and prefetches a patch
    // before the walker reaches the surface.
    pub fn ambient(
        &mut self,
        world: &World,
        eye: DVec3,
        facing: DVec3,
        wind: [f32; 2],
        weather: bool,
        dt: f32,
    ) {
        self.waterfall_hold = (self.waterfall_hold - dt).max(0.);
        if world.is_highlands() {
            self.plunge(world, dt);
            return;
        }
        if self.waterfall_hold > 0. {
            return;
        }
        self.last_wind += dt;
        if self.last_wind < 0.42 || self.pending.is_some() {
            return;
        }
        self.last_wind = 0.;
        let Some(terrain) = world.fbm_terrain().filter(|t| t.native_lattice_enabled()) else {
            return;
        };
        if let Some(p) = self.patch.as_mut() {
            p.target_wind = Vec2::ZERO;
        }
        let horizontal = DVec3::new(facing.x, 0., facing.z).normalize_or_zero();
        let mut event = None;
        for d in [0., 1.35, 2.5, 4.0] {
            let mut point = eye + horizontal * d;
            let cell = Cell::from_meters(point.to_array());
            let column = world.column(cell.x, cell.z);
            let Some(base) = column
                .terrain_column()
                .filter(|c| c.visible_top > c.ground_top)
            else {
                continue;
            };
            let stage = base.visible_top as f64 * voxel_size();
            if (point.y - stage).abs() > 3.6
                || column.material(base.visible_top - 1) != Material::Water
            {
                continue;
            }
            // The world field already supplies wind at sea level. Reserve
            // the local layer there for impulses from bodies and the player.
            if stage == 0. && self.ocean.field.limit() > 0 { return; }
            point.y = stage;
            if weather {
                if let Some(p) = self.patch.as_mut().filter(|p| p.fits(point, stage, 7)) {
                    p.target_wind = Vec2::from_array(wind).clamp_length_max(36.);
                    if p.target_wind.length_squared() > 1. {
                        p.age = 0.;
                    }
                }
            }
            let flow = terrain.surface_flow([cell.x, cell.z], stage).velocity_mps;
            let drive = 0.025 * wind[0].hypot(wind[1]) + 0.085 * flow[0].hypot(flow[1]) as f32;
            if drive > 0.04 {
                // Offset successive centers in the wind/current direction.
                // Variation is seeded by the solver's own generation instead
                // of an animated texture attached to the water.
                let n = (self.generation % 27) as f64;
                let combined = DVec3::new(
                    f64::from(wind[0]) * 0.4 + flow[0],
                    0.,
                    f64::from(wind[1]) * 0.4 + flow[1],
                )
                .normalize_or_zero();
                let side = DVec3::Y.cross(combined);
                point += side * ((n * 2.39).sin() * 0.53) + combined * ((n * 1.15).cos() * 0.32);
                event = Some(Impulse {
                    momentum: Vec3::ZERO,
                    point,
                    stage,
                    strength: drive.min(0.65),
                    radius: 0.21,
                });
            } else if self.patch.is_none() {
                self.request(world, point, stage);
            }
            break;
        }
        if let Some(p) = event {
            self.contact(world, p.point, p.stage, p.strength, p.radius);
        }
    }

    fn request(&mut self, world: &World, point: DVec3, stage: f64) {
        if !world
            .fbm_terrain()
            .is_some_and(|t| t.native_lattice_enabled())
        {
            return;
        }
        let (tx, rx) = mpsc::sync_channel(1);
        let snapshot = world.clone();
        if std::thread::Builder::new()
            .name("native water columns".into())
            .spawn(move || {
                let patch = Patch::build(&snapshot, point, stage);
                let _ = tx.send((snapshot, patch));
            })
            .is_ok()
        {
            self.pending = Some(rx);
        } else {
            self.totals.worker_failures += 1;
        }
    }

    pub fn observe(&mut self, world: &World) {
        self.observe_regions(world, false);
    }

    // A recorded physics comparison must not get a different reaction
    // depending on which frame the background column builder finishes.
    pub(crate) fn finish_replay_patch(&mut self, world: &World) {
        if self.pending.is_some() || !self.satellites.is_empty() {
            self.observe_regions(world, true);
        }
    }

    fn observe_inner(&mut self, world: &World, wait: bool) {
        if self
            .source
            .as_ref()
            .is_some_and(|old| !old.shares_terrain_source_lineage(world))
        {
            self.reset_survey();
        }
        if let (Some(old), Some(patch)) = (&self.source, &self.patch) {
            if old.revision() != world.revision() {
                let min = patch.origin;
                let max = min.map(|v| v + SIDE as i64);
                let changed = world
                    .edit_boundaries_in_columns(min, max)
                    .into_iter()
                    .chain(old.edit_boundaries_in_columns(min, max))
                    .any(|c| {
                        old.material(c) != world.material(c)
                            || (world.is_highlands() && old.cell_overrides(c) != world.cell_overrides(c))
                    });
                if changed {
                    self.patch = None;
                    self.bounds = None;
                    self.generation = self.generation.wrapping_add(1);
                }
            }
        }
        if self
            .source
            .as_ref()
            .is_none_or(|old| old.revision() != world.revision())
        {
            self.source = Some(world.clone());
        }
        let Some(rx) = &self.pending else {
            return;
        };
        let ready = if wait {
            rx.recv().map_err(|_| TryRecvError::Disconnected)
        } else {
            rx.try_recv()
        };
        match ready {
            Ok((snapshot, mut patch)) => {
                self.pending = None;
                let latest = self.impulses.back().copied();
                let keep = latest.is_none_or(|p| {
                    let c = Cell::from_meters(p.point.to_array());
                    patch.index([c.x, c.z]).is_some()
                });
                if keep
                    && snapshot.shares_terrain_source_lineage(world)
                    && snapshot.revision() == world.revision()
                {
                    if let Some(old) = &self.patch {
                        patch.inherit(old);
                    }
                    for event in self.impulses.drain(..) {
                        if patch.fits(event.point, event.stage, 0) {
                            self.totals.apply(&mut patch, event);
                        } else {
                            self.totals.reject(event.momentum, Rejection::OutsideSurvey);
                        }
                    }
                    self.bounds = patch.bounds();
                    self.positions.clone_from(&patch.occupied);
                    self.patch = Some(patch);
                    self.generation = self.generation.wrapping_add(1);
                } else if let Some(event) = latest {
                    self.request(world, event.point, event.stage);
                }
            }
            Err(TryRecvError::Disconnected) => {
                self.pending = None;
                self.totals.worker_failures += 1;
            }
            Err(TryRecvError::Empty) => (),
        }
    }

    pub fn advance(&mut self, dt: f32) {
        self.advance_secondary(dt);
        let start = Instant::now();
        let Some(p) = self.patch.as_mut() else {
            return;
        };
        if p.age >= LIFE {
            return;
        }
        // The viewer can admit 100 ms after a hitch. Eight wake ticks
        // previously truncated this to 66.7 ms while aging the full 100 ms.
        let jobs = if crate::physics::enabled() {
            self.timeline.advance(dt, crate::physics::VEHICLE)
        } else {
            self.clock = (self.clock + dt).min(8. * STEP);
            let mut jobs = 0;
            while self.clock >= STEP {
                self.clock -= STEP;
                jobs += 1;
            }
            jobs
        };
        p.age += if crate::physics::enabled() { jobs as f32 * STEP } else { dt };
        if p.age >= LIFE {
            self.timeline = Default::default();
            // The damped disturbance rejoins the resting column reservoir.
            // Added and removed volume counts agree before this publication.
            debug_assert_eq!(p.occupied.iter().map(|&v| i32::from(v)).sum::<i32>(), 0);
            p.occupied.fill(0);
            p.height.fill(0.);
            for edge in p.edges.iter_mut().flatten() {
                edge.speed = 0.;
                edge.credit = 0.;
            }
            self.bounds = None;
            self.positions.clear();
            self.generation = self.generation.wrapping_add(1);
            return;
        }
        let before = p.through;
        for job in 0..jobs {
            // Only the last tick is observed by the renderer and buoyancy.
            // Wind-driven flux ignores rounding, so intermediate integer
            // surfaces would be discarded without being sampled.
            p.step(job + 1 == jobs);
        }
        self.transfers += p.through - before;
        if p.through != before && self.positions != p.occupied {
            self.bounds = p.bounds();
            if self.bounds.is_some() {
                self.positions.resize(COUNT, 0);
                self.positions.copy_from_slice(&p.occupied);
            } else {
                self.positions.clear();
            }
            self.generation = self.generation.wrapping_add(1);
        }
        self.cpu_ms += start.elapsed().as_secs_f64() * 1000.;
    }
}

impl Patch {
    fn build(world: &World, point: DVec3, stage: f64) -> Self {
        let c = Cell::from_meters([point.x, stage, point.z]);
        let origin = [c.x - SIDE as i64 / 2, c.z - SIDE as i64 / 2];
        if world.is_highlands() && stage != 0. {
            return Self::channel(world, origin, stage);
        }
        let max = origin.map(|p| p + SIDE as i64);
        const WET_CELLS: i64 = 10;
        // A clear slab in unedited Earth contains only water below
        // sea level and air above. Prove the entire sampled volume,
        // falling back to the exact scan for any uncertainty or edit.
        if world.is_highlands() && frontier_world::highlands::open_sea_launch(
            world,
            frontier_world::volume_summary::CellBounds {
                min: Cell { x: origin[0], y: -WET_CELLS, z: origin[1] },
                max: Cell { x: max[0], y: i64::from(MAX_LIFT), z: max[1] },
            },
        ) {
            let column = Column { head: 0, depth: WET_CELLS as u8, room: MAX_LIFT as u8 };
            let depth = (WET_CELLS as f32 * voxel_size() as f32).min(ACTIVE_DEPTH_M);
            return Self::new(origin, vec![column; COUNT], vec![depth; COUNT], [0.; 2]);
        }
        let mut columns = vec![Column::default(); COUNT];
        // No dynamic surface layer can overlap an explicitly owned cell.
        // On Earth, edits below the free surface or above its headroom
        // need not disable the entire column.
        let edited: std::collections::HashSet<_> = world
            .edit_boundaries_in_columns(origin, max)
            .into_iter()
            .map(|c| (c.x, c.z))
            .collect();
        let metres = voxel_size() as f32;
        let mut depth = vec![0.; COUNT];
        for z in 0..SIDE {
            for x in 0..SIDE {
                let i = z * SIDE + x;
                let (x, z) = (origin[0] + x as i64, origin[1] + z as i64);
                let pinned = edited.contains(&(x, z));
                if pinned && !world.is_highlands() {
                    continue;
                }
                if world.is_highlands() {
                    // Only sample the coupled slab at sea level. A full
                    // vertical profile can end on a roof hundreds of metres
                    // above this wave, and misses the water below it. Stop
                    // at the first edit in either direction even if it is
                    // explicitly Water or Air. A seal at the head prevents
                    // surface flow. Never let a trough drain a fixed cell.
                    let count = (1..=WET_CELLS)
                        .take_while(|&dy| {
                            let c = Cell { x, y: -dy, z };
                            (!pinned || !world.has_cell_override(c)) && world.contains_water(c)
                        })
                        .count() as u8;
                    if count == 0 { continue; }
                    let room = (0..i64::from(MAX_LIFT))
                        .take_while(|&y| {
                            let c = Cell { x, y, z };
                            (!pinned || !world.has_cell_override(c)) && world.material(c) == Material::Air
                        })
                        .count() as u8;
                    if room == 0 { continue; }
                    columns[i] = Column { head: 0, depth: count, room };
                    depth[i] = (f32::from(count) * metres).min(ACTIVE_DEPTH_M);
                    continue;
                }
                let col = world.column(x, z);
                let Some(c) = col
                    .terrain_column()
                    .filter(|h| h.visible_top > h.ground_top)
                else {
                    continue;
                };
                let top = c.visible_top;
                if (top as f64 * voxel_size() - stage).abs() > 1.0
                    || col.material(top - 1) != Material::Water
                {
                    continue;
                }
                let room = (0..MAX_LIFT as i64)
                    .take_while(|dy| col.material(top + dy) == Material::Air)
                    .count() as u8;
                let count = (1..=10)
                    .take_while(|dy| col.material(top - dy) == Material::Water)
                    .count() as u8;
                columns[i] = Column {
                    head: top as i32,
                    depth: count,
                    room,
                };
                depth[i] = (f32::from(count) * metres).min(ACTIVE_DEPTH_M);
            }
        }
        let flow = world.fbm_terrain().filter(|t| !t.is_highlands()).map_or([0.; 2], |terrain| {
            terrain.surface_flow([c.x, c.z], stage).velocity_mps
        });
        let absolute = (flow[0].abs() + flow[1].abs()).max(2.5);
        let current = flow.map(|v| (v * 2.5 / absolute) as f32);
        Self { stage, ..Self::new(origin, columns, depth, current) }
    }

    fn new(origin: [i64; 2], columns: Vec<Column>, depth: Vec<f32>, current: [f32; 2]) -> Self {
        let mut patch = Self {
            stage: 0.,
            origin,
            columns,
            occupied: vec![0; COUNT],
            height: vec![0.; COUNT],
            step_height: vec![0.; COUNT],
            edges: vec![[Edge::default(); 2]; COUNT],
            depth,
            current,
            target_wind: Vec2::ZERO,
            wind: Vec2::ZERO,
            phase: Vec2::ZERO,
            pressure: vec![0.; COUNT],
            basins: Vec::new(),
            candidates: Vec::new(),
            crest_cells: Vec::new(),
            uniform_sea: false,
            weather_driven: false,
            age: LIFE,
            through: 0,
        };
        patch.build_edges();
        patch
    }

    fn build_edges(&mut self) {
        self.uniform_sea = self.current == [0.; 2]
            && self
                .columns
                .iter()
                .zip(&self.depth)
                .all(|(c, &d)| c.head == 0 && d == ACTIVE_DEPTH_M);
        for z in 0..SIDE {
            for x in 0..SIDE {
                let i = z * SIDE + x;
                let mut edges = [Edge::default(); 2];
                for (axis, j) in [(0, i + 1), (1, i + SIDE)] {
                    if (axis == 0 && x + 1 == SIDE) || (axis == 1 && z + 1 == SIDE) {
                        continue;
                    }
                    if (self.columns[i].head - self.columns[j].head).abs() <= 1 {
                        edges[axis].section = self.depth[i].min(self.depth[j]);
                    }
                }
                self.edges[i] = edges;
            }
        }
    }

    // A wind train can drive many adjacent faces across the one-cell
    // threshold at different times. Rounding each face independently leaves
    // alternating spikes in otherwise smooth water. Integrate flux first,
    // then assign whole-cell displacements within each connected basin.
    fn build_basins(&mut self) {
        self.basins.clear();
        if self.uniform_sea {
            // Every interior face has the same positive section. This is
            // exactly the one sorted basin a flood fill would produce.
            self.basins.push((0..COUNT).collect());
            return;
        }
        let mut seen = vec![false; COUNT];
        for seed in 0..COUNT {
            if seen[seed] || self.depth[seed] == 0. {
                continue;
            }
            seen[seed] = true;
            let mut basin = vec![seed];
            let mut next = 0;
            while next < basin.len() {
                let i = basin[next];
                next += 1;
                for (axis, stride) in [1, SIDE].into_iter().enumerate() {
                    for j in [i.wrapping_sub(stride), i + stride] {
                        if j < COUNT && !seen[j] && self.edges[i.min(j)][axis].section > 0. {
                            seen[j] = true;
                            basin.push(j);
                        }
                    }
                }
            }
            // Flood fill visits diagonals. Publish in memory order on every
            // subsequent tick. Rounding ties already use the cell index.
            basin.sort_unstable();
            self.basins.push(basin);
        }
    }

    fn publish_crests(&mut self, edge: f32) {
        if !self.weather_driven {
            self.build_basins();
            self.weather_driven = true;
        }
        for basin in &self.basins {
            self.crest_cells.clear();
            // A sub-half-cell height rounds to zero. Keep integrating
            // its full pressure and velocity, and clear any prior lift.
            let threshold = edge * 0.5;
            if basin.len() == COUNT {
                // Dense basins are sorted in memory order. Reject whole
                // groups with no lift without gathering through the index
                // array. Test strictly below threshold to preserve ties.
                let limit = glam::Vec4::splat(threshold);
                for (k, (h, old)) in self.height.chunks_exact(4)
                    .zip(self.occupied.chunks_exact(4)).enumerate()
                {
                    if old == [0; 4] && glam::Vec4::from_slice(h).abs().cmplt(limit).all() {
                        continue;
                    }
                    for lane in 0..4 {
                        if !(h[lane].abs() < threshold && old[lane] == 0) {
                            self.crest_cells.push(4 * k + lane);
                        }
                    }
                }
            } else {
                for &i in basin {
                    if !(self.height[i].abs() < threshold && self.occupied[i] == 0) {
                        self.crest_cells.push(i);
                    }
                }
            }
            let mut net = 0i32;
            for &i in &self.crest_cells {
                let col = self.columns[i];
                let floor = -(col.depth.saturating_sub(1).min(MAX_LIFT as u8) as i8);
                let cells = ((self.height[i] / edge).round() as i8).clamp(floor, col.room as i8);
                self.step_height[i] = f32::from(cells);
                net += i32::from(cells);
            }
            // Return surplus units to the closest rounding boundaries.
            // Only move toward zero so a dry bed or low roof stays valid.
            let sign = net.signum() as f32;
            let mut left = net.unsigned_abs() as usize;
            while left > 0 {
                self.candidates.clear();
                for &i in &self.crest_cells {
                    let n = self.step_height[i];
                    if n * sign > 0. {
                        self.candidates
                            .push(((self.height[i] - n * edge) * sign, i));
                    }
                }
                let take = left.min(self.candidates.len());
                if take < self.candidates.len() {
                    self.candidates.select_nth_unstable_by(take, |a, b| {
                        a.0.total_cmp(&b.0).then(a.1.cmp(&b.1))
                    });
                }
                for &(_, i) in &self.candidates[..take] {
                    self.step_height[i] -= sign;
                }
                left -= take;
            }
            for &i in &self.crest_cells {
                let n = self.step_height[i] as i8;
                self.through += (n - self.occupied[i]).max(0) as u64;
                self.occupied[i] = n;
            }
        }
    }

    fn index(&self, cell: [i64; 2]) -> Option<usize> {
        let x = cell[0] - self.origin[0];
        let z = cell[1] - self.origin[1];
        ((0..SIDE as i64).contains(&x) && (0..SIDE as i64).contains(&z))
            .then(|| (z as usize) * SIDE + x as usize)
    }

    fn fits(&self, point: DVec3, stage: f64, margin: i64) -> bool {
        let c = Cell::from_meters(point.to_array());
        if [c.x - self.origin[0], c.z - self.origin[1]]
            .into_iter()
            .any(|v| v < margin || v >= SIDE as i64 - margin)
        {
            return false;
        }
        self.index([c.x, c.z]).is_some_and(|i| {
            let col = self.columns[i];
            // A collision can come from the current crest or trough, even
            // when the displaced face is outside the static layer tolerance.
            let base = f64::from(col.head) * voxel_size();
            let moved = base + f64::from(self.occupied[i]) * voxel_size();
            col.depth > 0
                && ((base - stage).abs() < 0.30 || (moved - stage).abs() < 0.5 * voxel_size())
        })
    }

    // Keep moving waves in world coordinates when the active area shifts.
    // Reproject continuous heights, then balance integer cells per basin.
    fn inherit(&mut self, old: &Self) {
        if old.age >= LIFE {
            return;
        }
        let mut shared = false;
        for i in 0..COUNT {
            let x = self.origin[0] + (i % SIDE) as i64;
            let z = self.origin[1] + (i / SIDE) as i64;
            let Some(j) = old.index([x, z]) else { continue };
            if self.depth[i] == 0.
                || old.depth[j] == 0.
                || self.columns[i].head != old.columns[j].head
            {
                continue;
            }
            shared = true;
            self.height[i] = old.height[j];
            for axis in 0..2 {
                let e = &mut self.edges[i][axis];
                if e.section > 0. {
                    e.speed = old.edges[j][axis].speed;
                    if crate::physics::enabled(){e.credit=old.edges[j][axis].credit;}
                }
            }
        }
        if shared {
            self.age = old.age;
            self.wind = old.wind;
            self.phase = old.phase;
            self.target_wind = old.target_wind;
            self.publish_crests(voxel_size() as f32);
        }
    }

    fn push(&mut self, input: Impulse) -> Projection {
        let mut projection = Projection::default();
        if !self.weather_driven {
            self.build_basins();
            self.weather_driven = true;
        }
        let dx = voxel_size();
        let radius = input.radius.clamp(2. * dx, 0.55);
        // Kernel (1-r²)^2 supported to two radii, integral 4πr²/3.
        // Couple to the upper layer, with a shallower limit at banks.
        let area = (4. * std::f64::consts::PI / 3. * radius * radius) as f32;
        let v = input.momentum / (1000. * area);
        let scale = (dx / (2. * radius)) as f32;
        let cx = (input.point.x / dx - self.origin[0] as f64 - 0.5) as f32;
        let cz = (input.point.z / dx - self.origin[1] as f64 - 0.5) as f32;
        let range = |c: f32| {
            ((c - 1. / scale - 1.).max(0.) as usize)
                ..=((c + 1. / scale).ceil() as usize).min(SIDE - 1)
        };
        for z in range(cz) {
            for x in range(cx) {
                let i = z * SIDE + x;
                let u = (x as f32 - cx) * scale;
                let w = (z as f32 - cz) * scale;
                for (e, a, b, along) in [(0, u + 0.5 * scale, w, v.x), (1, w + 0.5 * scale, u, v.z)]
                {
                    let face = &mut self.edges[i][e];
                    let weight = 1. - a * a - b * b;
                    if weight > 0. && face.section > 0. {
                        let before = face.speed;
                        let layer = face.section.min(IMPULSE_DEPTH_M);
                        let radial = 2. * a * v.y;
                        face.speed += (along - radial) * weight * weight / layer;
                        // Count the actual stored speed change, including f32
                        // rounding and bank clipping. The radial term is a
                        // component of that kick, not a second deposit.
                        let axis = e * 2;
                        let delta = f64::from(face.speed) - f64::from(before);
                        projection.changed |= delta != 0.;
                        projection.deposited[axis] += delta * f64::from(layer);
                        let r = -f64::from(radial * weight * weight);
                        projection.radial[axis] += r;
                        projection.radial_abs += r.abs();
                    }
                }
            }
        }
        self.age = 0.;
        let mass_per_depth = 1000. * dx * dx;
        projection.deposited *= mass_per_depth;
        projection.radial *= mass_per_depth;
        projection.radial_abs *= mass_per_depth;
        projection
    }

    fn kick(&mut self, input: Impulse) {
        debug_assert_eq!(input.momentum, Vec3::ZERO);
        let edge = voxel_size();
        let c = Cell::from_meters(input.point.to_array());
        let r = (input.radius / edge).max(1.);
        let reach = (r * 2.7).ceil() as i64;
        let phase = [input.point.x / edge - 0.5, input.point.z / edge - 0.5];
        for z in c.z - reach..=c.z + reach {
            for x in c.x - reach..=c.x + reach {
                let Some(i) = self.index([x, z]) else {
                    continue;
                };
                if self.depth[i] == 0. {
                    continue;
                }
                let dx = (x as f64 - phase[0]) / r;
                let dz = (z as f64 - phase[1]) / r;
                for (axis, (u, v)) in [(dx + 0.5 / r, dz), (dz + 0.5 / r, dx)]
                    .into_iter()
                    .enumerate()
                {
                    // Pressure from the body pushes water out of its footprint.
                    let radial = (u * u + v * v) as f32;
                    self.edges[i][axis].speed +=
                        (1.35 * input.strength) * (u as f32) * (-radial).exp();
                }
            }
        }
        self.age = 0.;
    }

    // A pair of travelling pressure disturbances drives the existing
    // depth-limited edge solver. With no open faces there is no movement.
    // Evaluate sin(k.x x + k.z z - wt) with two short separable tables.
    fn wind_pressure(&mut self) {
        if self.wind == Vec2::ZERO && self.target_wind == Vec2::ZERO {
            return;
        }
        self.wind += (self.target_wind - self.wind) * (STEP / 1.25);
        self.pressure.fill(0.);
        let speed2 = self.wind.length_squared();
        if speed2 < 0.01 {
            if self.target_wind == Vec2::ZERO {
                self.wind = Vec2::ZERO;
            }
            return;
        }
        // Air dynamic pressure / (water density * gravity). Limit the
        // forcing in extreme gusts for this eight metre surface domain.
        // Approximate wind fetch outside the small patch. Saturate
        // pressure as waves steepen instead of growing without bound.
        let fetch_gain = 1. + 3.5 / (1. + speed2 / 80.);
        let head = (fetch_gain * 0.5 * 1.225 * speed2 / (1000. * 9.81)).min(0.057);
        let d = self.wind.normalize();
        let side = Vec2::new(-d.y, d.x);
        for (band, dir, wavelength, gain) in
            [(0, d, 3.6, 1.0), (1, d * 0.8 + side * 0.6, 1.65, 0.4)]
        {
            let k = std::f32::consts::TAU / wavelength;
            let pitch = dir * (k * voxel_size() as f32);
            // Gravity-wave dispersion for the solver's effective depth.
            let omega = (9.81 * k * (ACTIVE_DEPTH_M * k).tanh()).sqrt();
            self.phase[band] = (self.phase[band] + STEP * omega) % std::f32::consts::TAU;
            let axis: [(f32, f32); SIDE] =
                std::array::from_fn(|x| (pitch.x * (x as f32 - SIDE as f32 * 0.5)).sin_cos());
            for (z, row) in self.pressure.chunks_exact_mut(SIDE).enumerate() {
                let (a, b) =
                    (pitch.y * (z as f32 - SIDE as f32 * 0.5) - self.phase[band]).sin_cos();
                for (p, &(s, c)) in row.iter_mut().zip(&axis) {
                    *p += head * gain * (s * b + c * a);
                }
            }
        }
    }

    // Flat deep water has identical sections, no banks and no current.
    // Each face reads only its own cell and the next cell in x or z.
    // After updating those faces, the old height is dead. Store the new
    // height immediately and carry just one row of incoming velocities.
    fn sea_step(&mut self, friction: f32, dt_dx: f32) {
        let accel = 9.81 * dt_dx;
        let decay: [f32; 15] = std::array::from_fn(|distance| {
            let sponge = (1. - distance as f32 / 14.).max(0.);
            friction - 0.28 * sponge * sponge
        });
        let mut back = [0.; SIDE];
        for (z, faces) in self.edges.chunks_exact_mut(SIDE).enumerate() {
            let row = z * SIDE;
            let (current, next) = self.height[row..].split_at_mut(SIDE);
            let border = z.min(SIDE - 1 - z).min(14);
            let mut left = 0.;
            for (x, e) in faces.iter_mut().enumerate() {
                let damping = decay[border.min(x.min(SIDE - 1 - x))];
                let h = current[x];
                let right = if x + 1 < SIDE {
                    ((e[0].speed - accel * (current[x + 1] - h)) * damping).clamp(-3., 3.)
                } else {
                    0.
                };
                let forward = if next.is_empty() {
                    0.
                } else {
                    ((e[1].speed - accel * (next[x] - h)) * damping).clamp(-3., 3.)
                };
                e[0].speed = right;
                e[1].speed = forward;
                let change = (left - right + back[x] - forward) * (ACTIVE_DEPTH_M * dt_dx);
                current[x] = (h + change) * 0.996;
                back[x] = forward;
                left = right;
            }
        }
    }

    fn step(&mut self, publish: bool) {
        self.wind_pressure();
        let waves = self.weather_driven || self.wind != Vec2::ZERO;
        let feedback = if waves { 0. } else { 0.13 };
        let edge = voxel_size() as f32;
        let dt_dx = STEP / edge;
        let time = (self.age / LIFE).clamp(0., 1.);
        let friction = 0.996 - 0.032 * time * time;
        if waves && self.uniform_sea && self.wind == Vec2::ZERO && self.target_wind == Vec2::ZERO {
            self.sea_step(friction, dt_dx);
            if publish {
                self.publish_crests(edge);
            }
            return;
        }
        self.step_height.fill(0.);
        for (i, row) in self.edges.iter_mut().enumerate() {
            for (axis, e) in row.iter_mut().enumerate() {
                if e.section == 0. {
                    continue;
                }
                let j = if axis == 0 { i + 1 } else { i + SIDE };
                let lhs = self.height[i]
                    + self.pressure[i]
                    + feedback * edge * f32::from(self.occupied[i]);
                let rhs = self.height[j]
                    + self.pressure[j]
                    + feedback * edge * f32::from(self.occupied[j]);
                e.speed = ((e.speed - (rhs - lhs) * 9.81 * dt_dx) * friction).clamp(-3.0, 3.0);
                let current = self.current[axis];
                let advection = current
                    * if current >= 0. {
                        self.height[i]
                    } else {
                        self.height[j]
                    };
                let transfer = (e.speed * e.section + advection) * dt_dx;
                self.step_height[i] -= transfer;
                self.step_height[j] += transfer;
                if waves {
                    continue;
                }
                e.credit = (e.credit + transfer / edge).clamp(-2.0, 2.0);
                let s: i8 = if e.credit >= 1. {
                    1
                } else if e.credit <= -1. {
                    -1
                } else {
                    continue;
                };
                let (out, into) = if s > 0 { (i, j) } else { (j, i) };
                let donor = self.columns[out]
                    .depth
                    .saturating_sub(1)
                    .min(MAX_LIFT as u8) as i8;
                if self.occupied[out] <= -donor
                    || self.occupied[into] >= self.columns[into].room as i8
                {
                    e.credit = 0.98 * f32::from(s);
                    continue;
                }
                self.occupied[out] -= 1;
                self.occupied[into] += 1;
                e.credit -= f32::from(s);
                self.through += 1;
            }
        }
        for (height, change) in self.height.iter_mut().zip(&self.step_height) {
            *height = (*height + change) * 0.996;
        }
        if waves && publish {
            self.publish_crests(edge);
        }
    }

    fn bounds(&self) -> Option<Bounds> {
        let mut lo = [i32::MAX; 3];
        let mut hi = [i32::MIN; 3];
        let mut rise = 0;
        let mut fall = 0;
        for (i, &delta) in self.occupied.iter().enumerate() {
            if delta == 0 {
                continue;
            }
            let x = (i % SIDE) as i32;
            let z = (i / SIDE) as i32;
            let head = self.columns[i].head;
            rise = rise.max(i32::from(delta));
            fall = fall.max(-i32::from(delta));
            lo[0] = lo[0].min(x);
            lo[1] = lo[1].min(head + 0.min(i32::from(delta)));
            lo[2] = lo[2].min(z);
            hi[0] = hi[0].max(x + 1);
            hi[1] = hi[1].max(head + 0.max(i32::from(delta)));
            hi[2] = hi[2].max(z + 1);
        }
        (lo[0] < hi[0]).then_some(Bounds {
            origin: self.origin,
            min: lo,
            max: hi,
            rise,
            fall,
        })
    }
}

// Physical reference object for the pond launcher and the solver test.
// A single plank of native wood cells. No imposed pose or scripted forces.
pub(crate) fn raft(pivot: Cell) -> frontier_world::tree_felling::DetachedVoxelBody {
    use frontier_world::{tree_felling::DetachedVoxelBody, vegetation::PlantVoxel};
    DetachedVoxelBody {
        pivot,
        module: None,
        voxels: (-9..9)
            .flat_map(|x| {
                (-4..4).map(move |z| PlantVoxel {
                    cell: Cell {
                        x: pivot.x + x,
                        z: pivot.z + z,
                        ..pivot
                    },
                    material: Material::Wood,
                    color: Material::Wood.color(),
                })
            })
            .collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    pub(super) fn flat() -> Patch {
        Patch::new(
            [0, 0],
            vec![
                Column {
                    head: 0,
                    depth: 9,
                    room: 3
                };
                COUNT
            ],
            vec![0.4; COUNT],
            [0.; 2],
        )
    }

    #[test]
    #[ignore = "Earth-only native watercraft survey"]
    fn earth_ocean_launch_matches_exact_wake_scan_and_respects_edits() {
        let mut world = crate::highlands::world(1139517886);
        let launch = crate::ocean_launch::survey(&world).unwrap();
        let c = Cell::from_meters(launch.to_array());
        let fast = Patch::build(&world, launch, 0.);
        assert!(fast.uniform_sea);
        // A remote edit revokes the proof while leaving the local
        // domain untouched. Compare against the independent cell walk.
        world.set(Cell { x: c.x + SIDE as i64, ..c }, Material::Stone);
        let exact = Patch::build(&world, launch, 0.);
        assert_eq!(fast.origin, exact.origin);
        assert_eq!(fast.depth, exact.depth);
        assert_eq!(fast.current, exact.current);
        for (a, b) in fast.columns.iter().zip(&exact.columns) {
            assert_eq!((a.head, a.depth, a.room), (b.head, b.depth, b.room));
        }
        // Same-looking player-owned cells remain pinned. Preserve the
        // connected, unowned layer in between for nearby wake impulses.
        let mut capped = world.clone();
        capped.replay_terrain_edits([
            (Cell { y: -4, ..c }, Material::Water),
            (Cell { y: 3, ..c }, Material::Air),
        ]);
        let mut patch = Patch::build(&capped, launch, 0.);
        let i = patch.index([c.x, c.z]).unwrap();
        assert_eq!((patch.columns[i].depth, patch.columns[i].room), (3, 3));
        let dx = voxel_size() as f32;
        for cells in [3_i8, -2] {
            patch.height[i] = 20. * dx * f32::from(cells);
            patch.height[i - 1] = -dx * f32::from(cells);
            patch.publish_crests(dx);
            assert_eq!((patch.occupied[i], patch.occupied[i - 1]), (cells, -cells));
        }
        world.set(c, Material::Stone);
        let blocked = Patch::build(&world, launch, 0.);
        assert_eq!(blocked.depth[blocked.index([c.x, c.z]).unwrap()], 0.);
    }

    #[test]
    fn highlands_contacts_use_published_wake_and_preserve_edits() {
        let mut world = World::highlands(93);
        // Take a clear ocean cell near the shore launcher.
        let c = (-64..=64)
            .map(|n| Cell { x: (-1149 + n) * 16, y: 0, z: 548 * 16 })
            .find(|&c| world.material(c) == Material::Air
                && world.contains_water(Cell { y: -1, ..c }))
            .expect("shore must include ocean water");
        let mut p = flat();
        p.origin = [c.x - 7, c.z - 5];
        p.occupied[5 * SIDE + 7] = 1;
        let mut sea = Surface {
            bounds: p.bounds(),
            positions: p.occupied.clone(),
            patch: Some(p),
            source: Some(world.clone()),
            ..Default::default()
        };
        assert!(sea.is_water(&world, c));
        assert!(sea.collision_snapshot().is_water(&world, c));
        assert!(!sea.is_water(&world, Cell { y: 1, ..c }));
        world.set(c, Material::Stone);
        sea.source = Some(world.clone());
        assert!(!sea.is_water(&world, c));
    }

    #[test]
    fn directed_wake_reconstructs_incident_current_and_respects_boundaries() {
        let mut patch = flat();
        let point = DVec3::new(3., 0., 3.);
        patch.push(Impulse {
            point,
            stage: 0.,
            strength: 0.,
            radius: 0.22,
            momentum: Vec3::new(10., 0., -5.),
        });
        let mut sea = Surface { patch: Some(patch), ..Default::default() };
        let v = sea.wake_current(point, 0.);
        assert!(v.x > 0. && v.z < 0. && v.y == 0.);
        assert_eq!(sea.wake_current(point, 1.), Vec3::ZERO);
        assert_eq!(sea.wake_current(point - DVec3::Y, 0.), Vec3::ZERO);
        assert_eq!(sea.wake_current(DVec3::ZERO, 0.), Vec3::ZERO);
        let mut pair = Surface { patch: Some(flat()), ..Default::default() };
        let mut moved = sea.patch.take().unwrap();
        moved.origin[0] += SIDE as i64;
        sea.patch = Some(moved);
        pair.satellites.push(sea);
        assert_eq!(pair.wake_current(point + DVec3::X * (SIDE as f64 * voxel_size()), 0.), v);
    }

    #[test]
    fn lighting_residue_keeps_all_native_water_heights() {
        let mut p = flat();
        for i in 0..COUNT {
            let n = (i % 17) as i8 - 8;
            let fraction = (i / 17 % 8) as i8 - 4;
            p.occupied[i] = n;
            p.height[i] = (n as f32 + fraction as f32 / 8.) * voxel_size() as f32;
        }
        let water = Surface {
            positions: p.occupied.clone(),
            patch: Some(p),
            ..Default::default()
        };
        let mut bytes = vec![0; COUNT];
        water.pack_surface(&mut bytes);
        for (i, byte) in bytes.into_iter().enumerate() {
            assert_eq!(((byte << 3) as i8) >> 3, water.positions[i]);
            assert_eq!((byte as i8) >> 5, (i / 17 % 8) as i8 - 4);
        }
    }

    #[test]
    fn passive_swimmer_does_not_reinject_advection() {
        if !crate::physics::enabled() { return; }
        use frontier_world::{FbmParams, FbmRecipe, FbmTerrain};
        let world = World::from_fbm_terrain(FbmTerrain::new(7, FbmParams {
            recipe: FbmRecipe::Eroded, ..Default::default()
        }).unwrap().with_native_detail());
        let p = DVec3::new(0., 0., -5500.);
        let dt = 1. / 30.;
        let mut water = crate::play_water::Interactions::default();
        water.player(&world, p, p, 1., None, dt);
        water.motion.patch = Some(Patch::build(&world, p, 0.));
        water.motion.push(&world, p, 0., Vec3::X * 32., 0.3);
        let flow = crate::medium::character(&world, Some(&water), p).current;
        assert!(flow[0] > 0.14);
        let n = water.motion.contacts;
        let q = p + DVec3::new(flow[0], 0., flow[1]) * f64::from(dt);
        water.player(&world, p, q, 1., Some(0.), dt);
        assert_eq!(water.motion.contacts, n);
        water.player(&world, p, p, 1., Some(0.), dt);
        assert_eq!(water.motion.contacts, n + 1);
        assert!(water.motion.wake_current(p, 0.).x < flow[0] as f32);
    }

    #[test]
    fn walking_and_horizontal_body_motion_drive_the_same_sea_solver() {
        use crate::destruction::Pose;
        use crate::play_water::{Interactions, WaterSweep};
        use frontier_world::{FbmParams, FbmRecipe, FbmTerrain};
        let terrain = FbmTerrain::new(
            7,
            FbmParams {
                recipe: FbmRecipe::Eroded,
                ..Default::default()
            },
        )
        .unwrap()
        .with_native_detail();
        let world = World::from_fbm_terrain(terrain);
        let start = DVec3::new(0., 0., -5500.);
        let dt = 1. / 30.;
        for player in [true, false] {
            let mut water = Interactions::default();
            let patch = Patch::build(&world, start, 0.);
            assert!(patch.fits(start, 0., 10));
            water.motion.patch = Some(patch);
            let mut p = start - DVec3::Y * 0.09;
            for _ in 0..12 {
                let q = p + DVec3::X * 0.06;
                if player {
                    water.player(&world, p + DVec3::Y, q + DVec3::Y, 0.4, Some(0.), dt);
                } else {
                    let pose = |center| Pose {
                        center,
                        orientation: glam::Quat::IDENTITY,
                    };
                    water.impacts(
                        &world,
                        q + DVec3::Y,
                        std::iter::once(WaterSweep {
                            reaction: glam::Vec3::ZERO,
                            contact: None,
                            before: pose(p),
                            after: pose(q),
                            seconds: dt,
                            step: 0,
                            mass: 45.,
                            radius: 0.25,
                            probes: &[Vec3::ZERO],
                        }),
                    );
                }
                water.motion.advance(dt);
                p = q;
            }
            assert!(
                water.motion.contacts >= 10 && water.motion.transfers > 0,
                "player={player} contacts={} transfers={}",
                water.motion.contacts,
                water.motion.transfers
            );
            let (_, _, cells) = water.motion.frame().unwrap();
            assert_eq!(cells.iter().map(|&v| i32::from(v)).sum::<i32>(), 0);
        }
    }

    #[test]
    fn horizontal_impulse_moves_water_and_survives_a_patch_shift() {
        let mut p = flat();
        p.push(Impulse {
            point: DVec3::new(4., 0., 4.),
            stage: 0.,
            radius: 0.14,
            strength: 0.,
            momentum: Vec3::X * 10.,
        });
        for k in 0..10 {
            p.step(k == 9);
        }
        let moment = p
            .occupied
            .iter()
            .enumerate()
            .map(|(i, &v)| (i % SIDE) as i32 * i32::from(v))
            .sum::<i32>();
        assert!(moment > 0);
        assert_eq!(p.occupied.iter().map(|&v| i32::from(v)).sum::<i32>(), 0);
        let mut next = flat();
        next.origin = [15, 0];
        next.inherit(&p);
        for z in 0..SIDE {
            let start = z * SIDE;
            assert_eq!(
                &p.occupied[start + 15..start + SIDE],
                &next.occupied[start..start + SIDE - 15]
            );
        }
    }

    #[test]
    fn moving_splash_can_reach_above_the_ocean_envelope() {
        let mut water = Surface::default();
        water.ocean.advance(DVec3::ZERO, 7, 1., |_| Vec2::new(12., 4.));
        let y = i64::from(water.ocean.field.limit()) + 2;
        let probe = Cell { x: 1, y, z: 1 };
        assert!(!water.touches(probe, probe));
        water.bounds = Some(Bounds {
            origin: [0, 0], min: [0, 0, 0], max: [2, 4, 2], rise: 4, fall: 0,
        });
        assert!(water.touches(probe, probe));
        let outside = Cell { x: 3, ..probe };
        assert!(!water.touches(outside, outside));
    }

    #[test]
    fn native_wave_transfers_whole_cells_and_respects_disconnected_water() {
        let mut patch = flat();
        let center = SIDE / 2;
        let edge = voxel_size();
        for z in 0..SIDE {
            let wall = z * SIDE + center + 15;
            patch.depth[wall] = 0.;
            patch.columns[wall] = Column::default();
        }
        patch.build_edges();
        let p = DVec3::new(
            (center as f64 + 0.5) * edge,
            0.,
            (center as f64 + 0.5) * edge,
        );
        patch.kick(Impulse {
            momentum: Vec3::ZERO,
            point: p,
            stage: 0.,
            strength: 0.85,
            radius: 0.22,
        });
        let mut range = 0;
        let mut peak = 0;
        for _ in 0..150 {
            patch.age += STEP;
            patch.step(true);
            let sum: i32 = patch.occupied.iter().map(|&v| i32::from(v)).sum();
            assert_eq!(sum, 0, "the patch may only transfer existing whole cells");
            assert!(patch.occupied.iter().all(|&v| (-3..=3).contains(&v)));
            assert!(patch
                .occupied
                .chunks_exact(SIDE)
                .all(|r| r[center + 15..].iter().all(|&h| h == 0)));
            for (index, &offset) in patch.occupied.iter().enumerate() {
                if offset != 0 {
                    range = range.max(
                        (index % SIDE)
                            .abs_diff(center)
                            .max((index / SIDE).abs_diff(center)),
                    );
                }
            }
            peak = peak.max(patch.occupied.iter().filter(|&&x| x != 0).count());
        }
        eprintln!(
            "native wave: {} transfers, {peak} peak occupied columns, spread {range} cells",
            patch.through
        );
        assert!(patch.through > 50 && range >= 7);
    }

    #[test]
    fn native_patch_uses_the_actual_generated_pond_column() {
        use frontier_world::{FbmParams, FbmRecipe, FbmTerrain};
        let t = FbmTerrain::new(
            83,
            FbmParams {
                recipe: FbmRecipe::Eroded,
                ..Default::default()
            },
        )
        .unwrap()
        .with_native_detail();
        let world = World::from_fbm_terrain(t);
        let [x, z] = [-11004., -28155.93];
        let c = Cell::from_meters([x, 0., z]);
        let top = world.column(c.x, c.z).terrain_column().unwrap().visible_top;
        let p = DVec3::new(x, top as f64 * voxel_size(), z);
        let mut water = Surface {
            patch: Some(Patch::build(&world, p, p.y)),
            ..Default::default()
        };
        water.patch.as_mut().unwrap().kick(Impulse {
            momentum: Vec3::ZERO,
            point: p,
            stage: p.y,
            strength: 0.85,
            radius: 0.22,
        });
        let mut found = [false; 2];
        let s = Instant::now();
        for _ in 0..75 {
            water.advance(1. / 60.);
            let p = water.patch.as_ref().unwrap();
            for (idx, &v) in p.occupied.iter().enumerate() {
                if v == 0 {
                    continue;
                }
                let x = p.origin[0] + (idx % SIDE) as i64;
                let z = p.origin[1] + (idx / SIDE) as i64;
                let head = i64::from(p.columns[idx].head);
                let c = Cell {
                    x,
                    z,
                    y: if v > 0 { head } else { head - 1 },
                };
                assert_eq!(world.contains_water(c), v < 0);
                assert_eq!(water.is_water(&world, c), v > 0);
                found[usize::from(v > 0)] = true;
            }
        }
        eprintln!(
            "pond native wave: {} transfers, {:.1} ms CPU / 75 rendered steps, wall {:.1} ms",
            water.transfers,
            water.cpu_ms,
            s.elapsed().as_secs_f64() * 1000.
        );
        assert_eq!(found, [true, true]);
    }

    #[test]
    fn contact_with_the_moved_waterline_keeps_the_patch() {
        let mut p = flat();
        let i = SIDE * 64 + 64;
        p.columns[i].room = MAX_LIFT as u8;
        p.occupied[i] = MAX_LIFT as i8;
        p.occupied[i + 1] = -(MAX_LIFT as i8);
        for (x, offset) in [(64, MAX_LIFT), (65, -MAX_LIFT)] {
            let pos = DVec3::new(x as f64, offset as f64, 64.) * voxel_size();
            assert!(p.fits(pos, pos.y, 7));
            assert!(p.fits(pos, 0., 7));
            assert!(!p.fits(pos, -pos.y, 7));
        }
    }

    #[test]
    fn fused_sea_tick_matches_snapshot_at_every_face() {
        let mut p = flat();
        let dt_dx = STEP / voxel_size() as f32;
        let friction = 0.973;
        for i in 0..COUNT {
            p.height[i] = (i % 47) as f32 * 0.007 - 0.18;
            p.edges[i][0].speed = (i % 31) as f32 * 0.23 - 3.5;
            p.edges[i][1].speed = (i % 19) as f32 * 0.41 - 3.8;
        }
        let old = p.height.clone();
        let speeds = p.edges.clone();
        p.sea_step(friction, dt_dx);
        for i in 0..COUNT {
            let (x, z) = (i % SIDE, i / SIDE);
            let distance = x.min(SIDE - 1 - x).min(z).min(SIDE - 1 - z);
            let sponge = (1. - distance as f32 / 14.).max(0.);
            let decay = friction - 0.28 * sponge * sponge;
            for (axis, coord, stride) in [(0, x, 1), (1, z, SIDE)] {
                let expected = if coord + 1 == SIDE {
                    0.
                } else {
                    let gradient = (9.81 * dt_dx) * (old[i + stride] - old[i]);
                    ((speeds[i][axis].speed - gradient) * decay).clamp(-3., 3.)
                };
                assert_eq!(p.edges[i][axis].speed.to_bits(), expected.to_bits());
            }
            let left = if x == 0 { 0. } else { p.edges[i - 1][0].speed };
            let back = if z == 0 { 0. } else { p.edges[i - SIDE][1].speed };
            let flux = left - p.edges[i][0].speed + back - p.edges[i][1].speed;
            let expected = (old[i] + flux * (0.42 * dt_dx)) * 0.996;
            assert_eq!(p.height[i].to_bits(), expected.to_bits());
        }
    }

    #[test]
    fn batching_wind_steps_preserves_every_published_cell() {
        let mut reference = flat();
        let mut batched = flat();
        for patch in [&mut reference, &mut batched] {
            patch.age = 0.;
            patch.target_wind = Vec2::new(25., 7.);
        }
        for group in 0..60 {
            if group == 40 {
                reference.target_wind = Vec2::ZERO;
                batched.target_wind = Vec2::ZERO;
            }
            for tick in 0..4 {
                reference.step(true);
                batched.step(tick == 3);
            }
            assert_eq!(reference.occupied, batched.occupied);
            assert_eq!(reference.height, batched.height);
        }
        assert!(batched.through > 0);
    }

    #[test]
    fn storm_never_moves_water_across_a_wall_or_into_a_ceiling() {
        let mut p = flat();
        let wall = SIDE / 2;
        for z in 0..SIDE {
            let i = z * SIDE + wall;
            p.depth[i] = 0.;
            p.columns[i] = Column::default();
            p.columns[i - 1].room = 0;
        }
        p.build_edges();
        p.target_wind = Vec2::new(25., 7.);
        p.age = 0.;
        for _ in 0..400 {
            p.step(true);
            let mut pools = [0i32; 2];
            for row in p.occupied.chunks_exact(SIDE) {
                assert_eq!(row[wall], 0);
                assert!(row[wall - 1] <= 0);
                pools[0] += row[..wall].iter().map(|&n| i32::from(n)).sum::<i32>();
                pools[1] += row[wall+1..].iter().map(|&n| i32::from(n)).sum::<i32>();
            }
            assert_eq!(pools, [0, 0]);
        }
        assert!(p.through > 0);
    }

    #[test]
    fn storm_crests_transfer_native_water_and_rock_a_floating_raft() {
        use crate::falling_body::{contacts::SettledBodies, FallingBody};

        let mut world = World::new(7);
        let cell = |x, y: i64, z| Cell { x, y: 900 + y, z };
        world.set_fluid_occupancy((40..88).flat_map(|x| {
            (40..88).flat_map(move |z| (-10..0).map(move |y| (cell(x, y, z), true)))
        }));
        let run = |speed| {
            let mut patch = flat();
            patch.columns.fill(Column {
                head: 900,
                depth: 9,
                room: MAX_LIFT as u8,
            });
            patch.age = 0.;
            patch.target_wind = Vec2::X * speed;
            let mut surf = Surface {
                patch: Some(patch),
                ..Default::default()
            };
            let mut raft = [FallingBody::new(
                raft(cell(64, -1, 64)),
                glam::Vec3::ZERO,
                7,
            )];
            let mut contacts = SettledBodies::default();
            let mut lo = f64::INFINITY;
            let mut hi = f64::NEG_INFINITY;
            let mut angle = 0.0f32;
            let mut roughness = 0i64;
            for tick in 0..240 {
                surf.advance(1. / 60.);
                let p = surf.patch.as_ref().unwrap();
                let sum: i32 = p.occupied.iter().map(|&v| i32::from(v)).sum();
                assert_eq!(sum, 0);
                assert!(p.occupied.iter().all(|&v| v.abs() <= MAX_LIFT as i8));
                assert!(p.height.iter().all(|h| h.is_finite()));
                contacts.advance_with_surface(&mut raft, &world, 1. / 60., None, Some(&surf));
                if tick > 120 {
                    let (c, r) = raft[0].world_pose();
                    lo = lo.min(c.y);
                    hi = hi.max(c.y);
                    angle = angle.max((r * glam::Vec3::Y).y.clamp(-1., 1.).acos());
                    roughness += p.occupied.iter().map(|&v| i64::from(v).pow(2)).sum::<i64>();
                }
            }
            eprintln!("wind={speed} m/s, cells^2={roughness}, heave={} m, tilt={} degrees, seconds of solver work={}",hi-lo,angle.to_degrees(),surf.cpu_ms/1000.);
            (roughness, hi - lo, angle)
        };
        let calm = run(0.);
        let breeze = run(8.);
        let storm = run(27.);
        assert_eq!(calm.0, 0);
        assert!(storm.0 > breeze.0 && breeze.0 > calm.0);
        assert!(storm.1 > calm.1 + 0.01 && storm.2 > calm.2 + 0.015);
    }
}
