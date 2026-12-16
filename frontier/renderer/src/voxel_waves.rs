//! A local shallow-water surface with integer, volume-conserving cell transfers.
//! Pressure and flux use continuous units. Occupancy changes only when enough
//! flow crosses a native face to pay for a whole voxel.
use frontier_world::{voxel_size, Cell, Material, World};
use glam::DVec3;
use std::{
    sync::mpsc::{self, Receiver, TryRecvError},
    time::Instant,
};

pub(crate) const SIDE: usize = 128;
const COUNT: usize = SIDE * SIDE;
pub(crate) const MAX_LIFT: i32 = 3;
const STEP: f32 = 1. / 120.;
const LIFE: f32 = 5.;
const MAX_IMPULSES: usize = 24;

pub(crate) fn enabled() -> bool {
    static ENABLED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ENABLED.get_or_init(|| std::env::var_os("FRONTIER_WATER_PHYSICAL").is_none_or(|v| v != "0"))
}

#[derive(Clone, Copy)]
struct Impulse {
    point: DVec3,
    stage: f64,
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

struct Patch {
    origin: [i64; 2],
    columns: Vec<Column>,
    occupied: Vec<i8>,
    height: Vec<f32>,
    step_height: Vec<f32>,
    edges: Vec<[Edge; 2]>,
    depth: Vec<f32>,
    current: [f32; 2],
    age: f32,
    through: u64,
}

#[derive(Default)]
pub(crate) struct Surface {
    patch: Option<Patch>,
    pending: Option<Receiver<(World, Patch)>>,
    impulses: Vec<Impulse>,
    last_wind: f32,
    waterfall_hold: f32,
    clock: f32,
    generation: u64,
    bounds: Option<Bounds>,
    positions: Vec<i8>,
    source: Option<World>,
    pub transfers: u64,
    pub contacts: u64,
    pub cpu_ms: f64,
}

impl Surface {
    pub fn fits(&self, point: DVec3) -> bool {
        self.patch
            .as_ref()
            .is_some_and(|p| p.fits(point, point.y, 0))
    }

    pub(crate) fn fits_waterfall_contact(&self, point: DVec3) -> bool {
        self.patch.as_ref().is_some_and(|p| p.fits(point, point.y, 7))
    }

    pub fn frame(&self) -> Option<(u64, Bounds, &[i8])> {
        Some((self.generation, self.bounds?, &self.positions))
    }

    pub fn stage(&self, point: DVec3, base: Option<f64>) -> Option<f64> {
        let base = base?;
        let cell = Cell::from_meters(point.to_array());
        Some(
            self.patch
                .as_ref()
                .and_then(|patch| {
                    let i = patch.index([cell.x, cell.z])?;
                    let head = f64::from(patch.columns[i].head) * voxel_size();
                    ((base - head).abs() < 0.5 * voxel_size())
                        .then(|| base + f64::from(patch.occupied[i]) * voxel_size())
                })
                .unwrap_or(base),
        )
    }

    pub fn occupancy(&self, cell: Cell) -> Option<bool> {
        let patch = self.patch.as_ref()?;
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
        self.bounds.is_some_and(|b| {
            low.x < b.origin[0] + i64::from(b.max[0])
                && high.x >= b.origin[0] + i64::from(b.min[0])
                && low.z < b.origin[1] + i64::from(b.max[2])
                && high.z >= b.origin[1] + i64::from(b.min[2])
                && low.y <= i64::from(b.max[1])
                && high.y >= i64::from(b.min[1])
        })
    }

    pub fn contact(&mut self, world: &World, point: DVec3, stage: f64, strength: f32, radius: f64) {
        self.observe(world);
        self.contacts += 1;
        let event = Impulse {
            point,
            stage,
            strength,
            radius,
        };
        if let Some(patch) = self.patch.as_mut().filter(|p| p.fits(point, stage, 7)) {
            patch.kick(event);
            return;
        }
        if self.impulses.len() == MAX_IMPULSES {
            self.impulses.remove(0);
        }
        self.impulses.push(event);
        if self.pending.is_none() {
            self.request(world, point, stage);
        }
    }

    pub(crate) fn waterfall_contact(&mut self, world: &World, point: DVec3, strength: f32, radius: f64) {
        self.contact(world, point, point.y, strength, radius);
        self.waterfall_hold = 0.7;
    }

    // Wind/river disturbances enter the same pressure state as a footstep.
    // The short probe cadence bounds dry-terrain work and prefetches a patch
    // before the walker reaches the surface.
    pub fn ambient(&mut self, world: &World, eye: DVec3, facing: DVec3, wind: [f32; 2], dt: f32) {
        self.waterfall_hold = (self.waterfall_hold - dt).max(0.);
        if self.waterfall_hold > 0. { return; }
        self.last_wind += dt;
        if self.last_wind < 0.42 || self.pending.is_some() {
            return;
        }
        self.last_wind = 0.;
        let Some(terrain) = world.fbm_terrain().filter(|t| t.native_lattice_enabled()) else {
            return;
        };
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
            point.y = stage;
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
        }
    }

    pub fn observe(&mut self, world: &World) {
        if self
            .source
            .as_ref()
            .is_some_and(|old| !old.shares_terrain_source_lineage(world))
        {
            *self = Self::default();
        }
        if let (Some(old), Some(patch)) = (&self.source, &self.patch) {
            if old.revision() != world.revision() {
                let min = patch.origin;
                let max = min.map(|v| v + SIDE as i64);
                let changed = world
                    .edit_boundaries_in_columns(min, max)
                    .into_iter()
                    .chain(old.edit_boundaries_in_columns(min, max))
                    .any(|c| old.material(c) != world.material(c));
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
        match rx.try_recv() {
            Ok((snapshot, mut patch)) => {
                self.pending = None;
                let latest = self.impulses.last().copied();
                let keep = latest.is_none_or(|p| {
                    let c = Cell::from_meters(p.point.to_array());
                    patch.index([c.x, c.z]).is_some()
                });
                if keep
                    && snapshot.shares_terrain_source_lineage(world)
                    && snapshot.revision() == world.revision()
                {
                    for event in self.impulses.drain(..) {
                        if patch.fits(event.point, event.stage, 0) {
                            patch.kick(event);
                        }
                    }
                    self.patch = Some(patch);
                    self.positions.clear();
                    self.bounds = None;
                    self.generation = self.generation.wrapping_add(1);
                } else if let Some(event) = latest {
                    self.request(world, event.point, event.stage);
                }
            }
            Err(TryRecvError::Disconnected) => self.pending = None,
            Err(TryRecvError::Empty) => (),
        }
    }

    pub fn advance(&mut self, dt: f32) {
        let start = Instant::now();
        let Some(p) = self.patch.as_mut() else {
            return;
        };
        if p.age >= LIFE {
            return;
        }
        p.age += dt;
        if p.age >= LIFE {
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
        self.clock = (self.clock + dt).min(4. * STEP);
        let before = p.through;
        while self.clock >= STEP {
            self.clock -= STEP;
            p.step();
        }
        self.transfers += p.through - before;
        if p.through != before && self.positions != p.occupied {
            self.bounds = p.bounds();
            if self.bounds.is_some() {
                self.positions.resize(COUNT, 0);
                self.positions.copy_from_slice(&p.occupied);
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
        let mut columns = vec![Column::default(); COUNT];
        let max = origin.map(|p| p + SIDE as i64);
        // Edited/voxel-cavity columns stay with the solid+fluid edit solver.
        // No dynamic surface layer can overlap an explicitly owned interval.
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
                if edited.contains(&(x, z)) {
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
                depth[i] = (f32::from(count) * metres).min(0.42);
            }
        }
        let flow = world.fbm_terrain().map_or([0.; 2], |terrain| {
            terrain.surface_flow([c.x, c.z], stage).velocity_mps
        });
        let absolute = (flow[0].abs() + flow[1].abs()).max(2.5);
        let current = flow.map(|v| (v * 2.5 / absolute) as f32);
        Self::new(origin, columns, depth, current)
    }

    fn new(origin: [i64; 2], columns: Vec<Column>, depth: Vec<f32>, current: [f32; 2]) -> Self {
        let mut patch = Self {
            origin,
            columns,
            occupied: vec![0; COUNT],
            height: vec![0.; COUNT],
            step_height: vec![0.; COUNT],
            edges: vec![[Edge::default(); 2]; COUNT],
            depth,
            current,
            age: LIFE,
            through: 0,
        };
        patch.build_edges();
        patch
    }

    fn build_edges(&mut self) {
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
            col.depth > 0 && (f64::from(col.head) * voxel_size() - stage).abs() < 0.30
        })
    }

    fn kick(&mut self, input: Impulse) {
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

    fn step(&mut self) {
        let edge = voxel_size() as f32;
        let dt_dx = STEP / edge;
        let time = (self.age / LIFE).clamp(0., 1.);
        let friction = 0.996 - 0.032 * time * time;
        self.step_height.fill(0.);
        for (i, row) in self.edges.iter_mut().enumerate() {
            for (axis, e) in row.iter_mut().enumerate() {
                if e.section == 0. {
                    continue;
                }
                let j = if axis == 0 { i + 1 } else { i + SIDE };
                let lhs = self.height[i] + 0.13 * edge * f32::from(self.occupied[i]);
                let rhs = self.height[j] + 0.13 * edge * f32::from(self.occupied[j]);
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

#[cfg(test)]
mod tests {
    use super::*;

    fn flat() -> Patch {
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
            point: p,
            stage: 0.,
            strength: 0.85,
            radius: 0.22,
        });
        let mut range = 0;
        let mut peak = 0;
        for _ in 0..150 {
            patch.age += STEP;
            patch.step();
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
}
