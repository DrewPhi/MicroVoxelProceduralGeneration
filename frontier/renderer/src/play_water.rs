//! Local interaction on top of the generated water table. All solid and wet
//! occupancy still belongs to World, including the results of the fluid steps.
use frontier_world::{
    fluid::{FluidConfig, FluidRegion, FluidWorld, FLUID_CAPACITY},
    voxel_size, Cell, Material, World,
};
use glam::{DVec3, Vec3Swizzles};
use std::{
    collections::{BTreeSet, HashMap},
    sync::mpsc::{self, Receiver, SyncSender},
};

pub(crate) const WAVE_SIDE: usize = 64;
const WAVE_PITCH: f64 = 0.125;
const WAVE_TICK: f32 = 1. / 60.;
const FLOW_TICK: f32 = 0.1;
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
    if let Some(base) = column.terrain_column() {
        if wet >= base.ground_top
            && wet < base.visible_top
            && base.visible_top > wet + 2
            && column.material(base.visible_top - 1) == Material::Water
            && column.material(base.visible_top) != Material::Water
            && column.material(wet + 1) == Material::Water
        {
            return Some(base.visible_top as f64 * meters);
        }
    }
    let count = (8. / meters).ceil().min(256.) as i64;
    let end = (wet + 1..=wet + count).find(|&y| column.material(y) != Material::Water)?;
    Some(end as f64 * meters)
}

pub(crate) struct Waves {
    origin: [i64; 2],
    stage: f64,
    elevation: Vec<f32>,
    velocity: Vec<f32>,
    depth: Vec<f32>,
    age: f32,
    clock: f32,
    revision: u64,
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
            age: 10.,
            clock: 0.,
            revision: u64::MAX,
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
    pub fn values(&self) -> &[f32] {
        &self.elevation
    }

    pub fn contact(&mut self, world: &World, point: DVec3, stage: f64, strength: f32, radius: f64) {
        let p = [point.x, point.z].map(|m| (m / WAVE_PITCH).floor() as i64);
        let local = [p[0] - self.origin[0], p[1] - self.origin[1]];
        let fresh = !self.active() || (stage - self.stage).abs() > 0.5;
        if fresh
            || local
                .into_iter()
                .any(|v| !(12..WAVE_SIDE as i64 - 12).contains(&v))
        {
            let start = p.map(|v| v - WAVE_SIDE as i64 / 2);
            if fresh {
                self.elevation.fill(0.);
                self.velocity.fill(0.);
            } else {
                let shift = [start[0] - self.origin[0], start[1] - self.origin[1]];
                for field in [&mut self.elevation, &mut self.velocity] {
                    let old = field.clone();
                    for (i, value) in field.iter_mut().enumerate() {
                        let x = (i % WAVE_SIDE) as i64 + shift[0];
                        let z = (i / WAVE_SIDE) as i64 + shift[1];
                        *value = wave_index(x, z).map_or(0., |j| old[j]);
                    }
                }
            }
            self.origin = start;
            self.stage = stage;
            self.refresh(world);
        } else if self.revision != world.revision() {
            self.refresh(world);
        }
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

    fn refresh(&mut self, world: &World) {
        let y = (self.stage / voxel_size()).ceil() as i64 - 1;
        let edge = voxel_size();
        for i in 0..self.depth.len() {
            let [x, z] = [i % WAVE_SIDE, i / WAVE_SIDE];
            let [x, z] = [self.origin[0] + x as i64, self.origin[1] + z as i64]
                .map(|v| ((v as f64 + 0.5) * WAVE_PITCH / edge).floor() as i64);
            let col = world.column(x, z);
            // Allow connected river cells one or two native steps away from
            // the emitter's stage, without crossing a dry bank.
            let wet = (y - 2..=y + 2).any(|cell| col.material(cell) == Material::Water);
            self.depth[i] = if wet {
                let ground = col.ground_height_m();
                (self.stage - ground).clamp(0.06, 0.80) as f32
            } else {
                0.
            };
            if !wet {
                self.elevation[i] = 0.;
                self.velocity[i] = 0.;
            }
        }
        self.revision = world.revision();
    }

    pub fn advance(&mut self, dt: f32) {
        if !self.active() {
            return;
        }
        self.age += dt;
        self.clock = (self.clock + dt).min(4. * WAVE_TICK);
        while self.clock >= WAVE_TICK {
            self.clock -= WAVE_TICK;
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

fn wave_index(x: i64, z: i64) -> Option<usize> {
    let limit = 0..WAVE_SIDE as i64;
    (limit.contains(&x) && limit.contains(&z)).then(|| z as usize * WAVE_SIDE + x as usize)
}

struct FlowRequest {
    world: World,
    edits: Vec<Cell>,
    eye: DVec3,
}
struct FlowResult {
    changed: Vec<(Cell, bool)>,
    awake: bool,
    transfers: usize,
}

#[derive(Default)]
pub(crate) struct Interactions {
    pub waves: Waves,
    wet: f64,
    foot_clock: f32,
    observed: Option<World>,
    waiting_edits: BTreeSet<Cell>,
    worker: Option<(SyncSender<FlowRequest>, Receiver<FlowResult>)>,
    busy: bool,
    awake: bool,
    clock: f32,
    pub flow_transfers: usize,
}

impl Interactions {
    pub fn player(
        &mut self,
        world: &World,
        before: DVec3,
        after: DVec3,
        wet: f64,
        stage: Option<f64>,
        dt: f32,
    ) {
        let movement = after - before;
        self.foot_clock = (self.foot_clock - dt).max(0.);
        if let Some(stage) = stage.filter(|&y| (y - after.y).abs() < 2.0) {
            let entering = self.wet < 0.06 && wet > 0.08;
            let moving = movement.xz().length() > f64::from(dt) * 0.14
                || movement.y.abs() > f64::from(dt) * 0.24;
            if entering || (wet > 0.04 && moving && self.foot_clock == 0.) {
                let speed = (movement.length() / f64::from(dt.max(0.001))) as f32;
                let impulse = (0.20 + 0.17 * speed + if entering { 0.25 } else { 0. }).min(1.8);
                self.waves
                    .contact(world, after, stage, impulse, 0.16 + 0.11 * wet);
                self.foot_clock = 0.19;
            }
        }
        self.wet = wet;
    }

    pub fn impacts(
        &mut self,
        world: &World,
        eye: DVec3,
        impacts: impl Iterator<Item = (DVec3, DVec3, f32)>,
    ) {
        for (previous, current, mass) in impacts
            .filter(|(previous, current, _)| {
                previous.y > current.y && eye.distance_squared(*current) <= 144.
            })
            .take(24)
        {
            if let Some(stage) = surface(world, current, current.y) {
                if previous.y >= stage && current.y < stage {
                    let delta = (previous.y - current.y) as f32;
                    let strength = (0.12 + mass.sqrt() * delta * 6.).clamp(0.1, 2.1);
                    self.waves.contact(
                        world,
                        current,
                        stage,
                        strength,
                        0.12 + 0.08 * f64::from(mass.sqrt().min(3.)),
                    );
                }
            }
        }
    }

    pub fn flow(&mut self, world: &mut World, eye: DVec3, dt: f32) {
        if let Some(prev) = &self.observed {
            if prev.revision() != world.revision() {
                self.waiting_edits
                    .extend(world.changed_override_cells(prev).into_iter().filter(|&c| {
                        DVec3::from_array(c.center_m()).distance_squared(eye) < 144.
                            && (self.worker.is_some()
                                || NEIGHBORS
                                    .into_iter()
                                    .any(|d| world.material(offset(c, d)) == Material::Water))
                    }));
            }
        }
        if let Some(value) = self.worker.as_ref().and_then(|(_, rx)| rx.try_recv().ok()) {
            world.set_fluid_occupancy(value.changed);
            self.busy = false;
            self.awake = value.awake;
            self.flow_transfers += value.transfers;
        }
        if self
            .observed
            .as_ref()
            .is_none_or(|prev| prev.revision() != world.revision())
        {
            self.observed = Some(world.clone());
        }
        if !self.awake && self.waiting_edits.is_empty() {
            return;
        }
        self.clock = (self.clock + dt).min(FLOW_TICK);
        if self.busy || self.clock < FLOW_TICK {
            return;
        }
        self.clock = 0.;
        let (tx, _) = self.worker.get_or_insert_with(flow_worker);
        let edits = std::mem::take(&mut self.waiting_edits)
            .into_iter()
            .collect();
        self.busy = tx
            .try_send(FlowRequest {
                world: world.clone(),
                edits,
                eye,
            })
            .is_ok();
    }
}

fn region_at(c: Cell) -> FluidRegion {
    let min = Cell {
        x: c.x.div_euclid(TILE) * TILE,
        y: c.y.div_euclid(TILE) * TILE,
        z: c.z.div_euclid(TILE) * TILE,
    };
    FluidRegion::new(min, offset(min, [TILE; 3]))
}

fn flow_worker() -> (SyncSender<FlowRequest>, Receiver<FlowResult>) {
    let (request, rx) = mpsc::sync_channel::<FlowRequest>(1);
    let (result, complete) = mpsc::sync_channel(1);
    std::thread::spawn(move || {
        let mut fluid = FluidWorld::new(FluidConfig {
            max_loaded_cells: FLOW_TILES * TILE.pow(3) as usize,
            ..FluidConfig::default()
        });
        let mut activation = BTreeSet::new();
        while let Ok(FlowRequest { world, edits, eye }) = rx.recv() {
            let loaded: Vec<_> = fluid.loaded_regions().collect();
            for region in loaded {
                if DVec3::from_array(region.min.center_m()).distance_squared(eye) > 144. {
                    fluid.unload_region(region);
                }
            }
            for c in edits {
                let neighbors = NEIGHBORS.map(|d| offset(c, d));
                let touching = fluid.is_loaded(c)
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
            if let Some(region) = activation.pop_first() {
                if fluid.loaded_regions().count() < FLOW_TILES {
                    let mut columns = HashMap::new();
                    let _ = fluid.load_region(region, |c| {
                        let col = columns
                            .entry((c.x, c.z))
                            .or_insert_with(|| world.column(c.x, c.z));
                        if col.material(c.y) == Material::Water {
                            FLUID_CAPACITY
                        } else {
                            0
                        }
                    });
                }
            }
            let mut columns = HashMap::new();
            let step = fluid.step(|c| {
                columns
                    .entry((c.x, c.z))
                    .or_insert_with(|| world.column(c.x, c.z))
                    .canonical_material_without_fluid(c.y)
                    .is_blocking()
            });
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
            let answer = FlowResult {
                changed,
                awake: fluid.diagnostics().awake_cells > 0 || !activation.is_empty(),
                transfers: step.transfers,
            };
            if result.send(answer).is_err() {
                break;
            }
        }
    });
    (request, complete)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::walking::{WalkingCamera, EYE_HEIGHT};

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
                walker.water_input(Some(stage), dive);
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
            std::iter::once((entry + DVec3::Y * 0.2, entry, 0.8)),
        );
        water.waves.advance(WAVE_TICK);
        assert_eq!(water.waves.contacts(), 1);
        assert!(water.waves.values().iter().any(|h| h.abs() > 0.001));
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
