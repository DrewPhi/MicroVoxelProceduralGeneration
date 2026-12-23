//! Local finite-volume water over the native bed. Deep water outside the
//! reach is an open boundary. Whole-cell transfers have one owning domain.
use frontier_world::{terrain::WaterfallReach, voxel_size, Cell, Material, World};
use glam::DVec3;
use crate::falling_body::rubble_contact::Rubble;
use std::collections::{BTreeMap, VecDeque};
#[path = "spillway_checkpoint.rs"]
pub(super) mod checkpoint;

const G: f32 = 9.80665;
const MAX_DEPTH: u16 = 64;
const OUTSIDE: usize = usize::MAX;
const DIRS: [[i64; 2]; 4] = [[1, 0], [-1, 0], [0, 1], [0, -1]];
pub(super) const FLOW_BLOCK: usize = 8;
pub(super) const MAX_FLOW_WORDS: usize = 3_200_000;

pub(super) fn write_span(words: &mut [u32], [offset, bounds]: [usize; 2], width: usize, x: usize, z: usize, bed: u32, depth: u32) {
    let block_stride = width / FLOW_BLOCK;
    let head = bed + depth;
    words[offset + x + z * width] = (head << 16) | bed;
    let block = bounds + 3 * (x / FLOW_BLOCK + (z / FLOW_BLOCK) * block_stride);
    update_block(words, block, bed, head);
}

#[inline]
fn update_block(words: &mut [u32], block: usize, bed:u32, head:u32) {
    let [envelope, intersection, packed] = <[u32; 3]>::try_from(&words[block..block + 3]).unwrap();
    let coverage = packed & 127;
    let lo = if coverage == 0 { bed } else { bed.min(envelope & 65535) };
    let hi = if coverage == 0 { head } else { head.min(intersection >> 16) };
    words[block] = (head.max(envelope >> 16) << 16) | lo;
    words[block + 1] = (hi << 16) | bed.max(intersection & 65535);
    words[block + 2] = packed + 1;
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct FlowMap {
    pub origin: [i64; 2],
    pub vertical: [i32; 2],
    pub layout: [u32; 4],
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
struct Column {
    bottom: i32,
    // 0 is a wall. A static reservoir has a head and no film storage.
    room: u16,
    head: i32,
    reservoir: bool,
    upstream: bool,
}

#[derive(Clone, Copy, Default)]
struct Face {
    speed: f32,
    credit: f32,
}

#[derive(Clone, Copy)]
struct Inlet {
    index: usize,
    head: i32,
    sill: i32,
    credit: f32,
    dir: usize,
    width: f32,
    from_pool: bool,
}

impl Inlet {
    fn rate(self, head: f32, receiver: i32, edge: f32) -> f32 {
        let depth = (head - self.sill as f32) * edge;
        let driving_head = (head - self.sill.max(receiver) as f32) * edge;
        self.width * (2. / 3.) * depth.max(0.) * (G * driving_head.max(0.)).sqrt() / (edge * edge)
    }

    fn unsupported(self, bottom: i32) -> bool {
        self.sill - bottom > i32::from(MAX_DEPTH) / 6
    }
}

#[derive(Clone, Copy)]
pub(super) struct WaterRun {
    pub cell: Cell,
    pub width: u16,
    pub height: u16,
    pub face: u8,
    pub optics: u8,
}

pub(super) struct Drop {
    pub cell: Cell,
    pub velocity: DVec3,
    pub units: u16,
}

pub(super) struct Landing {
    pub wet: Cell,
    pub units: u64,
    pub impulse: f64,
}

// The face solver visits columns in donor order, often far apart in
// memory. Keep the inventory and connectivity in one eight-byte record.
// Faces stay separate so checkpoints can restore their momentum directly.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
struct Inventory {
    depth: u16,
    // Only the original depth can be sent during a transport step.
    available: u16,
    delta: i16,
    neighbors: u8,
    dirty_mark: bool,
}

pub(super) struct Spillway {
    reach: WaterfallReach,
    bed_world: World,
    rubble: Rubble,
    origin: [i64; 2],
    size: [usize; 2],
    cols: Vec<Column>,
    cells: Vec<Inventory>,
    faces: Vec<[Face; 2]>,
    dirty: Vec<usize>,
    active: Vec<usize>,
    inlets: Vec<Inlet>,
    upper: u64,
    upper_area: f64,
    feed_credit: f64,
    supply_limit: Option<f64>,
    pool: u64,
    pool_stage: Option<i32>,
    pub supplied: u64,
    pub backwater: u64,
    pub pool_imported: u64,
    pub outflow: u64,
    pub film: u64,
    pub released: u64,
    pub received: u64,
    pub landings: BTreeMap<[i64; 2], Landing>,
}

impl Spillway {
    pub fn new(world: &World, reach: WaterfallReach) -> Option<Self> {
        Self::new_on_bed(world, reach, &Rubble::default())
    }

    fn new_on_bed(world: &World, reach: WaterfallReach, rubble: &Rubble) -> Option<Self> {
        let a = DVec3::from_array(reach.upstream);
        let b = DVec3::from_array(reach.downstream);
        let v = DVec3::new(b.x - a.x, 0., b.z - a.z);
        let length = v.length();
        let direction = v / length;
        let side = DVec3::Y.cross(direction);
        let width = reach.half_width + 1.5;
        let metres = voxel_size();
        let extent = [direction.x.abs(), direction.z.abs()];
        let cross = [side.x.abs(), side.z.abs()];
        let start = [a.x.min(b.x), a.z.min(b.z)];
        let end = [a.x.max(b.x), a.z.max(b.z)];
        let pad: [f64; 2] = std::array::from_fn(|i| 16. * extent[i] + width * cross[i]);
        let origin: [i64; 2] =
            std::array::from_fn(|i| ((start[i] - pad[i]) / metres).floor() as i64);
        let size: [usize; 2] = std::array::from_fn(|i| {
            (((end[i] + pad[i]) / metres).ceil() as i64 - origin[i]) as usize
        });
        let count = size[0].checked_mul(size[1])?;
        if count > 750_000 || count == 0 {
            return None;
        }
        let mut cols = vec![Column::default(); count];
        for z in 0..size[1] {
            for x in 0..size[0] {
                let coord = [origin[0] + x as i64, origin[1] + z as i64];
                cols[x + z * size[0]] = Self::survey_column(world, reach, coord, rubble)?;
            }
        }
        let mut neighbors = vec![0u8; count];
        let mut inlets = Vec::new();
        for (i, _) in cols.iter().enumerate().filter(|(_, c)| c.room != 0) {
            neighbors[i] = Self::connections(i, size, &cols, direction, &mut inlets);
        }
        // The adjoining river is a pressure boundary. A prescribed test
        // discharge is optional because stage and a prescribed flux generally
        // cannot both be held fixed at the same subcritical boundary.
        let supply_limit = std::env::var("FRONTIER_SPILLWAY_DISCHARGE")
            .ok()
            .and_then(|v| v.parse::<f64>().ok())
            .filter(|v| v.is_finite() && (0. ..=100.).contains(v))
            .map(|q| q / metres.powi(3));
        let mut flow = Self {
            reach,
            bed_world: world.clone(),
            rubble: rubble.clone(),
            origin,
            size,
            cols,
            cells: neighbors.into_iter().map(|neighbors| Inventory {
                neighbors, ..Inventory::default()
            }).collect(),
            faces: vec![[Face::default(); 2]; count],
            dirty: Vec::new(),
            active: Vec::new(),
            inlets,
            upper: 0,
            upper_area: width * 12.,
            feed_credit: 0.,
            supply_limit,
            pool: 0,
            pool_stage: None,
            supplied: 0,
            backwater: 0,
            pool_imported: 0,
            outflow: 0,
            film: 0,
            released: 0,
            received: 0,
            landings: BTreeMap::new(),
        };
        // Keep the lower reservoir in hydrostatic contact with open cells
        // of the cutout. Otherwise the incoming river spends its first
        // seconds filling a dry trench below the existing pool surface.
        flow.seed_backwater();
        Some(flow)
    }

    #[inline]
    fn survey_column(world: &World, reach: WaterfallReach, coord: [i64; 2], rubble: &Rubble) -> Option<Column> {
        let a = DVec3::from_array(reach.upstream);
        let b = DVec3::from_array(reach.downstream);
        let v = DVec3::new(b.x - a.x, 0., b.z - a.z);
        let length = v.length();
        let direction = v / length;
        let side = DVec3::Y.cross(direction);
        let width = reach.half_width + 1.5;
        let metres = voxel_size();
        let p = DVec3::new(
            (coord[0] as f64 + 0.5) * metres,
            a.y,
            (coord[1] as f64 + 0.5) * metres,
        ) - a;
        let along = p.dot(direction);
        if along < -9. || along > length + 16. || p.dot(side).abs() >= width {
            return Some(Column::default());
        }
        let column = world.column(coord[0], coord[1]);
        let surface = column.terrain_column()?;
        let runs = rubble.column(coord);
        let material = |y| {
            let i = runs.partition_point(|r| r.high < y);
            runs.get(i).filter(|r| r.low <= y).map_or_else(|| column.material(y), |r| r.material)
        };
        let mut bottom = surface.ground_top;
        // Preserve actual air-backed rock and changes made by the player.
        // A cavity makes a tall step, so the face can detach into 3D.
        for _ in 0..128 {
            if material(bottom - 1) != Material::Air {
                break;
            }
            bottom -= 1;
        }
        let fluid = |y| material(y) == Material::Water;
        let wet = surface.visible_top > surface.ground_top && fluid(surface.visible_top - 1);
        if wet {
            return Some(Column {
                bottom: bottom as i32,
                room: 0,
                head: surface.visible_top as i32,
                reservoir: true,
                upstream: (surface.visible_top as f64 * metres > (a.y + b.y) * 0.5)
                    && along < length * 0.5,
            });
        }
        let solid = |y| material(y) != Material::Air;
        for _ in 0..MAX_DEPTH {
            if !solid(bottom) {
                break;
            }
            bottom += 1;
        }
        let room = (0..MAX_DEPTH)
            .take_while(|&h| !solid(bottom + i64::from(h)))
            .count() as u16;
        Some(Column {
            bottom: bottom as i32,
            room,
            head: 0,
            reservoir: false,
            upstream: false,
        })
    }

    #[inline]
    fn connections(
        i: usize,
        size: [usize; 2],
        cols: &[Column],
        direction: DVec3,
        inlets: &mut Vec<Inlet>,
    ) -> u8 {
        let c = cols[i];
        if c.room == 0 {
            return 0;
        }
        let mut mask = 0;
        let coord = [(i % size[0]) as i64, (i / size[0]) as i64];
        for (dir, [dx, dz]) in DIRS.into_iter().enumerate() {
            let [x, z] = [coord[0] + dx, coord[1] + dz];
            if !(0..size[0] as i64).contains(&x) || !(0..size[1] as i64).contains(&z) {
                continue;
            }
            let j = x as usize + z as usize * size[0];
            let other = cols[j];
            let projected = -(dx as f64 * direction.x + dz as f64 * direction.z);
            if other.upstream && other.head > c.bottom && projected > 0. {
                inlets.push(Inlet {
                    index: i,
                    head: other.head,
                    sill: c.bottom.max(other.bottom),
                    credit: 0.,
                    dir: dir ^ 1,
                    width: projected as f32,
                    from_pool: false,
                });
            } else if other.room != 0 || (other.reservoir && !other.upstream) {
                mask |= 1 << dir;
                if other.reservoir && other.head > c.bottom && !other.upstream {
                    let sill = c.bottom.max(other.bottom);
                    // Where water and bed are connected, the pool can
                    // supply a trough through the same face it drains.
                    if sill - c.bottom <= i32::from(MAX_DEPTH) / 6 {
                        inlets.push(Inlet {
                            index: i,
                            head: other.head,
                            sill,
                            credit: 0.,
                            dir: dir ^ 1,
                            width: 1.,
                            from_pool: true,
                        });
                    }
                }
            }
        }
        mask
    }

    pub(super) fn reconcile(&mut self, world: &World, previous: &World, edits: &[Cell], rubble: &Rubble) -> bool {
        if self.repair_bed(world, previous, edits, rubble) {
            return true;
        }
        let Some(next) = Self::new_on_bed(world, self.reach, rubble) else { return false };
        let old = std::mem::replace(self, next);
        self.preserve_water(old);
        true
    }

    // A fixed reach has immutable layout and source geometry. A column's
    // transport mask and inlets depend only on its four immediate neighbors.
    // Stage all fallible queries before publishing any changes.
    fn repair_bed(&mut self, world: &World, previous: &World, edits: &[Cell], rubble: &Rubble) -> bool {
        // A previous multi-reach repair may have stopped partway through.
        // Only share the diff if it starts at this reach's actual snapshot.
        let own_edits;
        let edits = if previous.revision() == self.bed_world.revision()
            && previous.shares_terrain_source_lineage(&self.bed_world)
        {
            edits
        } else {
            own_edits = world.changed_override_cells(&self.bed_world);
            &own_edits
        };
        let mut indices = Vec::new();
        let mut candidates = edits.iter().filter_map(|&cell| self.index(cell));
        if edits.len() <= 4096 {
            indices.extend(candidates);
            indices.sort_unstable();
            indices.dedup();
        } else if let Some(first) = candidates.next() {
            // A tall falling body can alter hundreds of thousands of cells
            // over only a few thousand columns. Mark each column once, then
            // visit in survey order to keep displacement ties deterministic.
            let mut bits = vec![0u64; self.cols.len().div_ceil(64)];
            for i in std::iter::once(first).chain(candidates) {
                bits[i / 64] |= 1u64 << (i % 64);
            }
            for (block, mut word) in bits.into_iter().enumerate() {
                while word != 0 {
                    indices.push(block * 64 + word.trailing_zeros() as usize);
                    word &= word - 1;
                }
            }
        }
        if !self.rubble.same(rubble) {
            // Reopening a removed dam matters as much as closing a new one.
            // Compare columns, never enumerate interior solid voxels.
            self.rubble.changed_columns(rubble, |[x, z]| {
                if let Some(i) = self.index(Cell { x, y: 0, z }) {
                    indices.push(i);
                }
            });
            indices.sort_unstable();
            indices.dedup();
        }
        if indices.is_empty() {
            self.rubble = rubble.clone();
            if world.shares_terrain_source_lineage(&self.bed_world) {
                self.bed_world = world.clone();
            }
            return true;
        }
        // When the updated columns and their four neighbours can span
        // the entire reach, prefer a contiguous resurvey.
        if !world.shares_terrain_source_lineage(&self.bed_world) || !self.dirty.is_empty()
            || indices.len() > (self.cols.len() / 5).max(4096)
        {
            return false;
        }
        let mut changes = Vec::new();
        for i in indices {
            let p = self.cell(i, 0);
            let Some(c) = Self::survey_column(world, self.reach, [p.x, p.z], rubble) else {
                return false;
            };
            if self.cols[i] != c {
                changes.push((i, c));
            }
        }
        self.bed_world = world.clone();
        self.rubble = rubble.clone();
        if changes.is_empty() {
            return true;
        }
        let mut affected = Vec::with_capacity(changes.len() * 5);
        let mut displaced = Vec::new();
        let mut dried = false;
        let mut reservoir_changed = false;
        for (i, c) in changes {
            let old = std::mem::replace(&mut self.cols[i], c);
            reservoir_changed |= old.reservoir || c.reservoir;
            let water = self.cells[i];
            let keep = self.surviving_depth(i, old.bottom, water.depth);
            if keep < water.depth {
                let lost = water.depth - keep;
                self.cells[i].depth = keep;
                self.cells[i].available = keep;
                self.film -= u64::from(lost);
                displaced.push((i, lost, old.bottom, water.depth, water.neighbors));
                dried |= keep == 0;
            }
            self.faces[i] = [Face::default(); 2];
            if i > 0 {
                self.faces[i - 1][0] = Face::default();
            }
            if i >= self.size[0] {
                self.faces[i - self.size[0]][1] = Face::default();
            }
            affected.push(i);
            let p = self.cell(i, 0);
            for [dx, dz] in DIRS {
                if let Some(j) = self.index(Cell {
                    x: p.x + dx,
                    z: p.z + dz,
                    ..p
                }) {
                    affected.push(j);
                }
            }
        }
        if reservoir_changed {
            self.pool_stage = self
                .cols
                .iter()
                .filter(|c| !c.upstream && c.reservoir)
                .map(|c| c.head)
                .min();
        }
        affected.sort_unstable();
        affected.dedup();
        let key = |f: &Inlet| (f.index, f.dir, f.head, f.sill, f.from_pool);
        let mut old_credit = BTreeMap::new();
        self.inlets.retain(|f| {
            if affected.binary_search(&f.index).is_ok() {
                old_credit.insert(key(f), f.credit);
                false
            } else {
                true
            }
        });
        let offset = self.inlets.len();
        let d = DVec3::from_array(self.reach.downstream) - DVec3::from_array(self.reach.upstream);
        let v = DVec3::new(d.x, 0., d.z);
        let direction = v / v.length();
        for i in affected {
            self.cells[i].neighbors =
                Self::connections(i, self.size, &self.cols, direction, &mut self.inlets);
        }
        for f in &mut self.inlets[offset..] {
            if let Some(&credit) = old_credit.get(&key(f)) {
                f.credit = credit;
            }
        }
        // Restore the initial scan order, including direction parity.
        if offset < self.inlets.len() {
            self.inlets.sort_unstable_by_key(|f| (f.index, f.dir ^ 1));
        }
        if dried {
            self.active.retain(|&i| self.cells[i].depth != 0);
        }
        for (i, lost, bottom, depth, neighbors) in displaced {
            self.displace(i, lost, bottom, depth, neighbors);
        }
        true
    }

    fn seed_backwater(&mut self) {
        self.pool_stage = self
            .cols
            .iter()
            .filter(|c| !c.upstream && c.reservoir)
            .map(|c| c.head)
            .min();
        // Advance from all observed pool cells in distance order. Different
        // surveyed heads keep their own local backwater rather than imposing
        // the highest point of the reach on the entire receiving pool.
        let mut frontier: VecDeque<_> = self
            .cols
            .iter()
            .enumerate()
            .filter_map(|(i, c)| (!c.upstream && c.reservoir).then_some((i, c.head)))
            .collect();
        while let Some((i, stage)) = frontier.pop_front() {
            let cell = self.cell(i, 0);
            for [x, z] in DIRS {
                let Some(j) = self.index(Cell {
                    x: cell.x + x,
                    z: cell.z + z,
                    ..cell
                }) else {
                    continue;
                };
                let c = self.cols[j];
                let fill = stage - c.bottom;
                if self.cells[j].depth != 0 || c.reservoir || !(1..=i32::from(c.room)).contains(&fill) {
                    continue;
                }
                self.cells[j].depth = fill as u16;
                self.cells[j].available = fill as u16;
                self.backwater += fill as u64;
                self.active.push(j);
                frontier.push_back((j, stage));
            }
        }
        self.film = self.backwater;
    }

    fn cell(&self, i: usize, y: i32) -> Cell {
        Cell {
            x: self.origin[0] + (i % self.size[0]) as i64,
            y: i64::from(y),
            z: self.origin[1] + (i / self.size[0]) as i64,
        }
    }

    // A neighbor always lies exactly one row or column away. Store the
    // connectivity mask only, including holes inside this rectangular bed.
    #[inline(always)]
    fn neighbor(&self, i: usize, dir: usize) -> usize {
        if self.cells[i].neighbors & (1 << dir) == 0 {
            return OUTSIDE;
        }
        match dir {
            0 => i + 1,
            1 => i - 1,
            2 => i + self.size[0],
            _ => i - self.size[0],
        }
    }

    pub(super) fn far_from(&self, eye: DVec3) -> bool {
        let edge = voxel_size();
        [eye.x, eye.z].into_iter().enumerate().any(|(i, p)| {
            p < self.origin[i] as f64 * edge - 64.
                || p > (self.origin[i] + self.size[i] as i64) as f64 * edge + 64.
        })
    }

    pub(super) fn column_bounds(&self) -> [[i64; 2]; 2] {
        [self.origin, std::array::from_fn(|i| self.origin[i] + self.size[i] as i64)]
    }

    pub fn index(&self, cell: Cell) -> Option<usize> {
        let x = cell.x - self.origin[0];
        let z = cell.z - self.origin[1];
        if x < 0 || z < 0 || x >= self.size[0] as i64 || z >= self.size[1] as i64 {
            return None;
        }
        Some(x as usize + z as usize * self.size[0])
    }

    #[cfg(test)]
    pub(crate) fn upstream_faces(&self) -> Vec<(Cell, i64, [i64; 2])> {
        self.inlets
            .iter()
            .filter(|f| !f.from_pool)
            .map(|f| {
                (
                    self.cell(f.index, self.cols[f.index].bottom),
                    i64::from(f.head),
                    DIRS[f.dir],
                )
            })
            .collect()
    }

    fn change(&mut self, index: usize, amount: i16) {
        if !self.cells[index].dirty_mark {
            self.cells[index].dirty_mark = true;
            self.dirty.push(index);
        }
        self.cells[index].delta += amount;
    }

    pub fn attach(&mut self, cell: Cell) -> bool {
        let Some(i) = self.index(cell) else {
            return false;
        };
        let c = self.cols[i];
        if self.cells[i].depth >= c.room
            || cell.y < i64::from(c.bottom) - 1
            || cell.y > i64::from(c.bottom) + i64::from(self.cells[i].depth) + 1
        {
            return false;
        }
        if self.cells[i].depth == 0 {
            self.active.push(i);
        }
        self.cells[i].depth += 1;
        self.cells[i].available = self.cells[i].depth;
        self.film += 1;
        true
    }

    pub(crate) fn landing_key(wet: Cell) -> [i64; 2] {
        let bin = (0.75 / voxel_size()).round().max(1.) as i64;
        [wet.x.div_euclid(bin), wet.z.div_euclid(bin)]
    }

    pub fn land(&mut self, units: u64, wet: Cell, speed: f64) {
        if self.index(wet).is_some_and(|i| self.cols[i].upstream) {
            self.upper += units;
            return;
        }
        self.pool += units;
        self.received += units;
        let key = Self::landing_key(wet);
        let landing = self.landings.entry(key).or_insert(Landing {
            wet,
            units: 0,
            impulse: 0.,
        });
        // Use an observed wet cell. The average of wet hits can lie on a
        // dry rock or on the opposite side of a cliff.
        landing.units += units;
        landing.impulse += speed * units as f64;
    }

    pub fn return_upstream(&mut self) {
        self.upper += 1;
    }

    fn clear_inventory(&mut self) {
        for cell in &mut self.cells {
            cell.depth = 0;
            cell.available = 0;
            cell.delta = 0;
            cell.dirty_mark = false;
        }
        self.dirty.clear();
    }

    pub fn preserve_water(&mut self, mut old: Self) {
        debug_assert_eq!((self.origin, self.size), (old.origin, old.size));
        self.upper = old.upper;
        self.supply_limit = old.supply_limit;
        self.feed_credit = old.feed_credit;
        self.pool = old.pool;
        self.supplied = old.supplied;
        self.backwater = old.backwater;
        self.pool_imported = old.pool_imported;
        self.outflow = old.outflow;
        self.released = old.released;
        self.received = old.received;
        if self.cols == old.cols {
            self.faces = std::mem::take(&mut old.faces);
            self.inlets = std::mem::take(&mut old.inlets);
        } else {
            // A dam invalidates the touching faces, not momentum throughout
            // the entire river. Preserve both speed and fractional transport
            // when the two end columns and their connectivity still agree.
            for i in 0..self.cols.len() {
                if self.cols[i] != old.cols[i] {
                    continue;
                }
                for axis in 0..2 {
                    let dir = 2 * axis;
                    let j = if axis == 0 { i + 1 } else { i + self.size[0] };
                    if j < self.cols.len()
                        && self.cols[j] == old.cols[j]
                        && self.neighbor(i, dir) == old.neighbor(i, dir)
                        && self.neighbor(j, dir + 1) == old.neighbor(j, dir + 1)
                    {
                        self.faces[i][axis] = old.faces[i][axis];
                    }
                }
            }
            let credits: BTreeMap<_, _> = old
                .inlets
                .iter()
                .map(|f| ((f.index, f.dir, f.head, f.sill, f.from_pool), f.credit))
                .collect();
            for f in &mut self.inlets {
                if let Some(&credit) = credits.get(&(f.index, f.dir, f.head, f.sill, f.from_pool)) {
                    f.credit = credit;
                }
            }
        }
        self.landings = std::mem::take(&mut old.landings);
        self.clear_inventory();
        self.active.clear();
        self.film = 0;
        let mut displaced = Vec::new();
        // Reserve the surviving film first. No displacement may take space
        // already owned by a cell that will be visited later in active order.
        for &i in &old.active {
            let count = self.surviving_depth(i, old.cols[i].bottom, old.cells[i].depth);
            self.cells[i].depth = count;
            self.cells[i].available = count;
            if count != 0 {
                self.active.push(i);
            }
            self.film += u64::from(count);
            if old.cells[i].depth > count {
                displaced.push((i, old.cells[i].depth - count));
            }
        }
        // Contact displaces water through the faces open immediately before
        // impact. Break ties by world column, independent of activation order.
        displaced.sort_unstable();
        for (i, units) in displaced {
            self.displace(
                i,
                units,
                old.cols[i].bottom,
                old.cells[i].depth,
                old.cells[i].neighbors,
            );
        }
    }

    fn surviving_depth(&self, i: usize, bottom: i32, depth: u16) -> u16 {
        let blocked = (self.cols[i].bottom - bottom).max(0);
        depth
            .saturating_sub(blocked.min(i32::from(u16::MAX)) as u16)
            .min(self.cols[i].room)
    }

    fn displace(&mut self, i: usize, units: u16, low: i32, depth: u16, neighbors: u8) {
        let high = low + i32::from(depth);
        let mut outlets = [OUTSIDE; 5];
        outlets[0] = i;
        for dir in 0..4 {
            if neighbors & (1 << dir) != 0 {
                outlets[dir + 1] = match dir {
                    0 => i + 1,
                    1 => i - 1,
                    2 => i + self.size[0],
                    _ => i - self.size[0],
                };
            }
        }
        for n in 0..units {
            let best = outlets
                .iter()
                .copied()
                .filter(|&j| {
                    if j == OUTSIDE || self.cells[j].depth >= self.cols[j].room {
                        return false;
                    }
                    let c = self.cols[j];
                    // The old wetted interval must overlap an open face.
                    // Never push through a roof or teleport onto a tall dam.
                    c.bottom < high && c.bottom + i32::from(c.room) > low
                })
                .min_by_key(|&j| (self.cols[j].bottom + i32::from(self.cells[j].depth), j));
            let Some(j) = best else {
                // Fully enclosed excess remains in the pressure store.
                self.upper += u64::from(units - n);
                break;
            };
            if self.cells[j].depth == 0 {
                self.active.push(j);
            }
            self.cells[j].depth += 1;
            self.cells[j].available = self.cells[j].depth;
            self.film += 1;
        }
    }

    pub(super) fn active_columns(&self) -> usize { self.active.len() }

    pub fn step(&mut self, seconds: f32, drop_room: usize, drops: &mut Vec<Drop>) {
        if crate::physics::enabled() {
            self.transport::<true>(seconds, drop_room, drops);
        } else {
            self.transport::<false>(seconds, drop_room, drops);
        }
    }

    fn transport<const FAST: bool>(&mut self, seconds: f32, drop_room: usize, drops: &mut Vec<Drop>) {
        let edge = voxel_size() as f32;
        let cfl_speed = 0.80 * edge / seconds;
        // A prescribed source is a maximum rate, not an upstream tank.
        // Suppress blocked attempts and only book units on an accepted face.
        let mut budget = self
            .supply_limit
            .map(|limit| {
                let prior_credit = self.feed_credit + f64::from(seconds) * limit;
                let added = prior_credit.floor() as u64;
                self.feed_credit = prior_credit.fract();
                self.upper.saturating_add(added)
            })
            .unwrap_or(u64::MAX);
        // A blocked lip stores real volume upstream, which raises its head.
        let backwater = (self.upper as f64 * f64::from(edge).powi(2) / self.upper_area) as f32;
        let supply_fraction = if self.supply_limit.is_some() {
            let total_capacity = self.inlets.iter().filter(|f| !f.from_pool).map(|f| {
                let receiver = self.cols[f.index].bottom + i32::from(self.cells[f.index].depth);
                f.rate(f.head as f32 + backwater, receiver, edge) * seconds
            }).sum::<f32>();
            (budget as f32 / total_capacity.max(1.)).min(1.)
        } else {
            1.
        };
        let mut slots = drop_room;
        for n in 0..self.inlets.len() {
            let f = self.inlets[n];
            let head = f.head as f32 + if f.from_pool { 0. } else { backwater };
            let h = ((head - f.sill as f32) * edge).max(0.);
            let speed = (G * h).sqrt();
            let column = self.cols[f.index];
            let depth = i32::from(self.cells[f.index].depth) + i32::from(self.cells[f.index].delta);
            let receiver = column.bottom + depth;
            let unsupported = f.unsupported(column.bottom);
            let limit = if unsupported {
                column.room.into()
            } else {
                i32::from(column.room).min(head.floor() as i32 - column.bottom)
            };
            let available = limit - depth;
            let admitted = if f.from_pool { 1. } else { supply_fraction };
            let credit = f.credit + admitted * f.rate(head, receiver, edge) * seconds;
            let capacity = if f.from_pool { u64::MAX } else { budget };
            let units = (credit.floor() as u64)
                .min(capacity)
                .min(available.max(0) as u64);
            self.inlets[n].credit = credit.fract();
            if units == 0 {
                continue;
            }
            // Initialize momentum at the actual open native face. Depth-backed
            // inflow becomes a film, unsupported inflow enters the 3D domain.
            let [dx, dz] = DIRS[f.dir];
            let lower = f.sill.max(f.head - units as i32);
            if unsupported {
                let units = units.min(slots as u64);
                if units == 0 {
                    continue;
                }
                drops.push(Drop {
                    cell: self.cell(f.index, lower),
                    units: units as u16,
                    velocity: DVec3::new(
                        dx as f64 * f64::from(speed),
                        0.,
                        dz as f64 * f64::from(speed),
                    ),
                });
                slots -= units as usize;
                self.released += units;
                budget -= units;
                let recycled = units.min(self.upper);
                self.upper -= recycled;
                self.supplied += units - recycled;
            } else {
                self.change(f.index, units as i16);
                if f.from_pool {
                    self.pool_imported += units;
                } else {
                    budget -= units;
                    let recycled = units.min(self.upper);
                    self.upper -= recycled;
                    self.supplied += units - recycled;
                }
                self.film += units;
            }
        }
        let incremental=crate::physics::enabled();
        if !incremental {
            for &i in &self.active {
                self.cells[i].available = self.cells[i].depth;
            }
        }
        #[cfg(test)]
        debug_assert!(self.active.iter().all(|&i|self.cells[i].depth==self.cells[i].available));
        for n in 0..self.active.len() {
            let i = self.active[n];
            if FAST {
                if self.cells[i].neighbors == 15 {
                    let row = self.size[0];
                    if self.cells[i + 1].depth != 0 && self.cells[i - 1].depth != 0
                        && self.cells[i + row].depth != 0 && self.cells[i - row].depth != 0
                    {
                        self.wet_face(i, i + 1, 0, seconds, cfl_speed, edge, &mut slots, drops);
                        self.wet_face(i, i + row, 1, seconds, cfl_speed, edge, &mut slots, drops);
                        continue;
                    }
                }
                // Keep the old donor order. Specializing by direction removes
                // per-face axis selection, parity and neighbor-offset branches.
                self.face_step::<FAST>(i,0,seconds,cfl_speed,edge,&mut slots,drops);
                self.face_step::<FAST>(i,1,seconds,cfl_speed,edge,&mut slots,drops);
                self.face_step::<FAST>(i,2,seconds,cfl_speed,edge,&mut slots,drops);
                self.face_step::<FAST>(i,3,seconds,cfl_speed,edge,&mut slots,drops);
            } else {
                for dir in 0..4 {
                    self.face_step::<FAST>(i,dir,seconds,cfl_speed,edge,&mut slots,drops);
                }
            }
        }
        // Track drying while committing the dirty inventory. Appending
        // newly wet columns before stable compaction keeps donor order.
        let mut dried = false;
        for i in self.dirty.drain(..) {
            let old = self.cells[i].depth;
            let new = (old as i16 + self.cells[i].delta) as u16;
            dried |= old != 0 && new == 0;
            if old == 0 && new != 0 {
                self.active.push(i);
            }
            self.cells[i].depth = new;
            self.cells[i].available = new;
            self.cells[i].delta = 0;
            self.cells[i].dirty_mark = false;
        }
        if dried || !incremental {
            self.active.retain(|&i| self.cells[i].depth != 0);
        }
        self.outflow += std::mem::take(&mut self.pool);
    }

    // A wet column owns its positive faces even when the flow reverses.
    // Both endpoints here are wet, so only an unsupported drop needs
    // the complete solver. Keep the same donor order and face credit.
    #[inline(always)]
    fn wet_face(
        &mut self,
        i: usize,
        j: usize,
        axis: usize,
        seconds: f32,
        cfl: f32,
        edge: f32,
        slots: &mut usize,
        drops: &mut Vec<Drop>,
    ) {
        let a = self.cells[i];
        let b = self.cells[j];
        let f = self.faces[i][axis];
        let bed = self.cols[i].bottom;
        let target = self.cols[j];
        let step = bed - target.bottom;
        let diff = step + i32::from(a.depth) - i32::from(b.depth);
        if diff == 0 && f.speed == 0. {
            // Both depths are positive. With equal heads the effective
            // depth is positive too, and fractional credit cannot grow.
            if a.available == 0 {
                self.faces[i][axis].credit = 0.;
            }
            return;
        }
        let speed = ((f.speed + G * diff as f32 * seconds) / (1. + seconds * 2.8 * f.speed.abs()))
            .clamp(-cfl, cfl);
        let owner = i;
        let (i, j, a, b, target, step, diff) = if speed < 0. {
            (j, i, b, a, self.cols[i], -step, -diff)
        } else {
            (i, j, a, b, target, step, diff)
        };
        if step - i32::from(b.depth) > i32::from(a.depth).max(20) {
            return self.face_step::<true>(owner, axis * 2, seconds, cfl, edge, slots, drops);
        }
        let face = &mut self.faces[owner][axis];
        face.speed = speed;
        let depth = i32::from(a.depth) + step.min(0);
        if a.available == 0 || depth <= 0 {
            face.credit = 0.;
            return;
        }
        let total = f.credit + depth as f32 * speed.abs() * seconds / edge;
        if total < 1. {
            face.credit = total;
            return;
        }
        let whole = total as u16;
        face.credit = total - f32::from(whole);
        let difference = diff + i32::from(a.delta) - i32::from(b.delta);
        let advection = i32::from(difference == 0 && speed.abs() * seconds > edge * 0.28);
        let spare = i32::from(target.room) - i32::from(b.depth) - i32::from(b.delta);
        let n = whole
            .min(a.available)
            .min(spare.min(((difference + 1) >> 1).max(advection)).max(0) as u16);
        if n != 0 {
            self.change(i, -(n as i16));
            self.change(j, n as i16);
            self.cells[i].available -= n;
        }
    }

    #[inline(always)]
    fn face_step<const FAST: bool>(&mut self,i:usize,dir:usize,seconds:f32,cfl_speed:f32,edge:f32,
                 slots:&mut usize,drops:&mut Vec<Drop>) {
        let j = self.neighbor(i,dir);
        if j == OUTSIDE || (dir & 1 != 0 && self.cells[j].depth != 0) {
            return;
        }
        let (lo, hi) = if dir & 1 == 0 { (i, j) } else { (j, i) };
        let axis = dir / 2;
        let a = self.cols[lo];
        let b = self.cols[hi];
        let ha = if !a.reservoir {
            a.bottom + i32::from(self.cells[lo].depth)
        } else {
            a.head
        };
        let hb = if !b.reservoir {
            b.bottom + i32::from(self.cells[hi].depth)
        } else {
            b.head
        };
        let face = &mut self.faces[lo][axis];
        // A face-local inertial update. Equal heads and zero momenta
        // remain at rest, including across unequal bed heights.
        if ha == hb && face.speed == 0. && face.credit == 0. {
            return;
        }
        let acceleration = G * (ha - hb) as f32;
        face.speed = ((face.speed + acceleration * seconds)
            / (1. + seconds * 2.8 * face.speed.abs()))
        .clamp(-cfl_speed, cfl_speed);
        let speed = face.speed;
        let (from, to, tail_head) = if speed >= 0. {
            (lo, hi, hb)
        } else {
            (hi, lo, ha)
        };
        let sender = self.cols[from];
        let receiver = self.cols[to];
        let head = sender.bottom + i32::from(self.cells[from].depth);
        if self.cells[from].available == 0 || sender.reservoir || head <= receiver.bottom {
            face.credit = 0.;
            return;
        }
        let depth = i32::from(self.cells[from].depth).min(head - receiver.bottom) as f32;
        let total = face.credit + depth * speed.abs() * seconds / edge;
        // Sub-cell transfers accumulate without modifying either column.
        // The Courant limit caps total at 0.8 * MAX_DEPTH + one cell of
        // credit, so the unclipped integer part is exactly representable.
        let units = if FAST {
            if total < 1. {
                face.credit = total;
                return;
            }
            let whole = total as u16;
            face.credit = total - f32::from(whole);
            whole.min(self.cells[from].available)
        } else {
            face.credit = total.fract();
            let units = (total as u16).min(self.cells[from].available);
            if units == 0 {
                return;
            }
            units
        };
        if sender.bottom - tail_head > i32::from(self.cells[from].depth).max(20)
            && !receiver.reservoir
        {
            let units = units.min(*slots as u16);
            if units == 0 {
                return;
            }
            let [dx, dz] = DIRS[axis * 2 + usize::from(speed < 0.)];
            drops.push(Drop {
                cell: self.cell(to, head - i32::from(units)),
                units,
                velocity: DVec3::new(
                    dx as f64 * f64::from(speed.abs()),
                    0.,
                    dz as f64 * f64::from(speed.abs()),
                ),
            });
            *slots -= usize::from(units);
            self.change(from, -(units as i16));
            self.cells[from].available -= units;
            self.released += u64::from(units);
            self.film -= u64::from(units);
        } else if receiver.reservoir {
            if (ha - hb) as f32 * speed <= 0. {
                return;
            }
            let live_head = head + i32::from(self.cells[from].delta);
            let units = units.min((live_head - receiver.head).max(0) as u16);
            if units == 0 {
                return;
            }
            self.change(from, -(units as i16));
            self.cells[from].available -= units;
            self.film -= u64::from(units);
            let impulse = (speed * speed
                + 2. * G * ((sender.bottom - receiver.head) as f32 * edge).max(0.))
            .sqrt();
            self.land(
                u64::from(units),
                self.cell(to, receiver.head - 1),
                f64::from(impulse),
            );
        } else {
            let to_depth = i32::from(self.cells[to].depth) + i32::from(self.cells[to].delta);
            let live_head = head + i32::from(self.cells[from].delta);
            let difference = live_head - receiver.bottom - to_depth;
            // Each transferred cell lowers the donor and raises the
            // receiver. Use the staged levels to keep several incoming
            // faces from overshooting and swapping whole columns.
            // Round odd head differences up to permit native wetting.
            let equalizing = (difference + 1).div_euclid(2);
            let level_advection = difference == 0 && speed.abs() * seconds > edge * 0.28;
            let spare = i32::from(receiver.room) - to_depth;
            let n = units
                .min(spare.min(equalizing.max(i32::from(level_advection))).max(0) as u16);
            if n == 0 {
                return;
            }
            self.change(from, -(n as i16));
            self.change(to, n as i16);
            self.cells[from].available -= n;
        }
    }

    pub fn contains(&self, cell: Cell) -> bool {
        self.index(cell).is_some_and(|i| {
            let bottom = i64::from(self.cols[i].bottom);
            (bottom..bottom + i64::from(self.cells[i].depth)).contains(&cell.y)
        })
    }

    // Face velocities are signed in increasing X/Z, even on the
    // negative face of the queried column. Closed faces carry no flux.
    pub(super) fn foot_flow(&self, foot: Cell) -> Option<(i64, [f64; 2])> {
        let head=self.surface_at(foot)?;
        let i=self.index(foot)?;
        let velocity=std::array::from_fn(|axis| {
            let pos=self.neighbor(i,2*axis);
            let neg=self.neighbor(i,2*axis+1);
            let hi=if pos==OUTSIDE {0.} else {self.faces[i][axis].speed};
            let lo=if neg==OUTSIDE {0.} else {self.faces[neg][axis].speed};
            0.5*(f64::from(lo)+f64::from(hi))
        });
        Some((head,velocity))
    }

    pub fn surface_at(&self, foot: Cell) -> Option<i64> {
        let i = self.index(foot)?;
        let bed = i64::from(self.cols[i].bottom);
        let head = bed + i64::from(self.cells[i].depth);
        (head > bed && (bed..=head).contains(&foot.y)).then_some(head)
    }

    #[cfg(test)]
    pub fn publish_columns(&self, words: &mut Vec<u32>) -> Option<FlowMap> {
        self.publish_layout(words, false)
    }

    // In sparse maps, the coverage word contains a 25-bit absolute
    // offset and a 7-bit count. Each occupied block retains all 64 columns.
    pub(super) fn publish_layout(&self, words: &mut Vec<u32>, sparse: bool) -> Option<FlowMap> {
        if self.active.is_empty() { return None; }
        // The solver bounds both the row stride and the cell count
        // by 750,000. A rounded-up reciprocal therefore overestimates
        // i/stride by less than 1/stride (750000² < 2^40). Truncation
        // recovers the exact integer quotient for both publication passes.
        let stride = self.size[0];
        let reciprocal = (1u64 << 40).div_ceil(stride as u64);
        let coords = |i: usize| {
            let z = (i as u64 * reciprocal >> 40) as usize;
            [i - z * stride, z]
        };
        let mut low = [usize::MAX; 2];
        let mut high = [0; 2];
        let mut vertical = [i32::MAX, i32::MIN];
        for &i in &self.active {
            let cell = coords(i);
            for axis in 0..2 {
                low[axis] = low[axis].min(cell[axis]);
                high[axis] = high[axis].max(cell[axis] + 1);
            }
            let bed = self.cols[i].bottom;
            vertical[0] = vertical[0].min(bed);
            vertical[1] = vertical[1].max(bed + i32::from(self.cells[i].depth));
        }
        if vertical[1] - vertical[0] >= i32::from(u16::MAX) { return None; }
        let origin: [i64; 2] = std::array::from_fn(|axis| {
            (self.origin[axis] + low[axis] as i64).div_euclid(FLOW_BLOCK as i64) * FLOW_BLOCK as i64
        });
        let [width, height] = std::array::from_fn(|axis| {
            ((self.origin[axis] + high[axis] as i64 - origin[axis]) as usize).next_multiple_of(FLOW_BLOCK)
        });
        let offset = words.len();
        let bounds = if sparse {offset} else {offset + width * height};
        let end = bounds + 3 * (width / FLOW_BLOCK) * (height / FLOW_BLOCK);
        if end > MAX_FLOW_WORDS { return None; }
        words.resize(end, 0);
        let crop = [self.origin[0] - origin[0], self.origin[1] - origin[1]];
        for &i in &self.active {
            let [x, z] = coords(i);
            let x = (x as i64 + crop[0]) as usize;
            let z = (z as i64 + crop[1]) as usize;
            let bed = (self.cols[i].bottom - vertical[0]) as u32;
            let depth = u32::from(self.cells[i].depth);
            if sparse {
                let block = bounds + 3 * (x / 8 + z / 8 * (width / 8));
                let mut ptr = (words[block + 2] >> 7) as usize;
                if ptr == 0 {
                    ptr = words.len();
                    if ptr + 64 > MAX_FLOW_WORDS {
                        words.truncate(offset);
                        return None;
                    }
                    words.resize(ptr + 64, 0);
                    words[block + 2] = (ptr as u32) << 7;
                }
                let head = bed + depth;
                words[ptr + x % 8 + 8 * (z % 8)] = (head << 16) | bed;
                update_block(words, block, bed, head);
            } else {
                write_span(words, [offset, bounds], width, x, z, bed, depth);
            }
        }
        Some(FlowMap {
            origin,
            vertical,
            layout: [width as u32, height as u32, if sparse {u32::MAX} else {offset as u32}, bounds as u32],
        })
    }

    pub fn runs(&self, runs: &mut Vec<WaterRun>) {
        let depth_band = |depth: u16| depth.div_ceil(6).min(7) as u8;
        for &i in &self.active {
            let column = self.cols[i];
            let top = column.bottom + i32::from(self.cells[i].depth);
            let aeration =
                self.pool_stage
                    .map_or(7, |stage| ((top - stage).max(0) / 2).min(7)) as u8;
            let depth = depth_band(self.cells[i].depth);
            let optics = (aeration << 3) | depth;
            let end = (i / self.size[0] + 1) * self.size[0];
            let same_top = |j: usize| {
                self.cells[j].depth != 0
                    && self.cols[j].bottom + i32::from(self.cells[j].depth) == top
                    && (aeration == 7 || depth_band(self.cells[j].depth) == depth)
            };
            if i % self.size[0] == 0 || !same_top(i - 1) {
                let mut width = 1;
                while i + width < end && same_top(i + width) {
                    width += 1;
                }
                runs.push(WaterRun {
                    cell: self.cell(i, top - 1),
                    width: width as u16,
                    height: 1,
                    face: 2,
                    optics,
                });
            }
            for (dir, face) in [(0, 1), (1, 4), (2, 3), (3, 6)] {
                let j = self.neighbor(i,dir);
                let visible_bottom = if j == OUTSIDE {
                    column.bottom
                } else {
                    let n = self.cols[j];
                    column.bottom.max(if n.reservoir {
                        n.head
                    } else {
                        n.bottom + i32::from(self.cells[j].depth)
                    })
                };
                if visible_bottom < top {
                    runs.push(WaterRun {
                        cell: self.cell(i, visible_bottom),
                        width: 1,
                        height: (top - visible_bottom) as u16,
                        face,
                        optics,
                    });
                }
            }
        }
    }

    pub fn balance(&self) -> [u64; 4] {
        [self.supplied, self.upper, self.pool, self.outflow]
    }

    #[cfg(test)]
    pub fn isolated_crest(&self) -> i32 {
        self.active
            .iter()
            .filter_map(|&i| {
                let neighbors = [0,1,2,3].map(|d|self.neighbor(i,d));
                if neighbors.contains(&OUTSIDE) {
                    return None;
                }
                let surrounding = neighbors
                    .into_iter()
                    .map(|j| {
                        let c = self.cols[j];
                        if c.reservoir { c.head } else { c.bottom + i32::from(self.cells[j].depth) }
                    })
                    .max()
                    .unwrap();
                Some(self.cols[i].bottom + i32::from(self.cells[i].depth) - surrounding)
            })
            .max()
            .unwrap_or(0)
    }

    #[cfg(test)]
    pub fn check_water_joins(&self, reach: WaterfallReach) {
        let start = DVec3::from_array(reach.upstream);
        let downstream = (DVec3::from_array(reach.downstream) - start)
            .with_y(0.)
            .normalize();
        let cross = DVec3::Y.cross(downstream);
        let in_channel = |i| {
            let position = DVec3::from_array(self.cell(i, 0).center_m());
            cross.dot(position - start).abs() < reach.half_width * 0.55
        };
        let surface = |i: usize| self.cols[i].bottom + i32::from(self.cells[i].depth);
        let mut inlet = Vec::new();
        for face in self.inlets.iter().filter(|face| !face.from_pool && in_channel(face.index)) {
            inlet.push(face.head.abs_diff(surface(face.index)));
        }
        let mut outlet = Vec::new();
        for &i in self.active.iter().filter(|&&i| in_channel(i)) {
            for j in (0..4).map(|d|self.neighbor(i,d)).filter(|&j| j != OUTSIDE) {
                let c = self.cols[j];
                if c.reservoir && !c.upstream {
                    outlet.push(c.head.abs_diff(surface(i)));
                }
            }
        }
        for (gaps, allowed) in [(&mut inlet, 5), (&mut outlet, 2)] {
            assert!(gaps.len() > 100, "the central channel must join each reservoir");
            gaps.sort_unstable();
            assert!(
                gaps[gaps.len() * 95 / 100] <= allowed,
                "a continuous inlet or outlet must be within {allowed} voxels at p95"
            );
        }
    }

    #[cfg(test)]
    pub fn check_published_volume(&self) {
        let mut words = vec![101, 102];
        let map = self.publish_columns(&mut words).expect("wet columns");
        assert_eq!(&words[..2], &[101, 102]);
        let [w, h, offset, blocks] = map.layout.map(|v| v as usize);
        let mut mass = 0;
        for z in 0..h {
            for x in 0..w {
                let world = Cell { x: map.origin[0] + x as i64, y: 0, z: map.origin[1] + z as i64 };
                let depth = self.index(world).map_or(0, |i| self.cells[i].depth);
                let word = words[offset + x + z * w];
                assert_eq!(depth != 0, word != 0);
                if depth == 0 { continue; }
                let bottom = i64::from(map.vertical[0]) + i64::from(word & 65535);
                let top = i64::from(map.vertical[0]) + i64::from(word >> 16);
                assert_eq!(top - bottom, i64::from(depth));
                assert!(!self.contains(Cell { y: bottom - 1, ..world }));
                assert!(self.contains(Cell { y: bottom, ..world }));
                assert!(self.contains(Cell { y: top - 1, ..world }));
                assert!(!self.contains(Cell { y: top, ..world }));
                let roof = blocks + 3 * (x / FLOW_BLOCK + (z / FLOW_BLOCK) * (w / FLOW_BLOCK));
                assert!((words[roof] & 65535) <= (word & 65535));
                assert!(words[roof] >> 16 >= word >> 16);
                if words[roof + 2] == (FLOW_BLOCK * FLOW_BLOCK) as u32 {
                    assert!((words[roof + 1] & 65535) >= (word & 65535));
                    assert!(words[roof + 1] >> 16 <= word >> 16);
                }
                mass += u64::from(depth);
            }
        }
        assert_eq!(mass, self.film);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use frontier_world::{FbmParams, FbmRecipe, FbmTerrain};

    #[test]
    fn foot_flow_uses_both_signed_faces_and_stops_at_a_wall() {
        let terrain=FbmTerrain::new(19,FbmParams{
            recipe:FbmRecipe::Eroded,..Default::default()
        }).unwrap().with_native_detail().with_physical_waterfalls();
        let reach=terrain.waterfall_reaches([1820.,3620.],[1880.,3690.])[0];
        let mut s=Spillway::new(&World::from_fbm_terrain(terrain),reach).unwrap();
        let i=s.size[0]+1;
        s.cols[i]=Column{bottom:4,room:10,..Default::default()};
        s.cells[i].neighbors=15;
        s.cells[i].depth=6;
        s.faces[i][0].speed=2.;
        s.faces[i-1][0].speed=4.;
        s.faces[i][1].speed=-4.;
        s.faces[i-s.size[0]][1].speed=-2.;
        assert_eq!(s.foot_flow(s.cell(i,6)),Some((10,[3.,-3.])));
        s.cells[i].neighbors=1;
        assert_eq!(s.foot_flow(s.cell(i,6)),Some((10,[1.,0.])));
        assert_eq!(s.foot_flow(s.cell(i,3)),None);
        assert_eq!(s.foot_flow(s.cell(i,11)),None);
    }

    #[test]
    fn local_bed_repair_matches_full_resurvey() {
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
        let mut world = World::from_fbm_terrain(terrain);
        let mut local = Spillway::new(&world, reach).unwrap();
        let mut reference = Spillway::new(&world, reach).unwrap();
        let mut drops = Vec::new();
        for _ in 0..4 {
            local.step(1. / 90., 0, &mut drops);
            reference.step(1. / 90., 0, &mut drops);
        }
        let i = local.active[0];
        let f = local.inlets.iter().find(|f| !f.from_pool).unwrap();
        let inlet = local.cell(f.index, local.cols[f.index].bottom);
        let stone = local.cell(i, local.cols[i].bottom);
        // A detached chip above the survey range changes the terrain journal
        // but must leave the hydraulic state byte-for-byte intact.
        let previous = world.clone();
        world.set_batch([(Cell { y: stone.y + 256, ..stone }, Material::Stone)]);
        assert!(local.repair_bed(&world, &previous, &world.changed_override_cells(&previous), &Rubble::default()));
        let (mut before, mut after) = (Vec::new(), Vec::new());
        reference.encode_state(&mut before);
        local.encode_state(&mut after);
        assert!(before == after);
        // Force journal overflow and more than 4096 distinct columns,
        // including repeated heights. Only the low stones affect water.
        let previous = world.clone();
        let overhead = (0..4200).flat_map(|j| {
            let c = local.cell(j, local.cols[i].bottom + 4096);
            [(c, Material::Stone), (Cell { y: c.y + 1, ..c }, Material::Stone)]
        });
        world.set_batch(overhead.chain([
            (stone, Material::Stone),
            (inlet, Material::Stone),
            (
                Cell {
                    y: inlet.y + 1,
                    ..inlet
                },
                Material::Stone,
            ),
        ]));
        let edits = world.changed_override_cells(&previous);
        assert!(edits.len() > 4096);
        assert!(local.repair_bed(&world, &previous, &edits, &Rubble::default()));
        assert!(local.cols[i] != reference.cols[i]);
        let mut full = Spillway::new(&world, reach).unwrap();
        full.preserve_water(reference);
        assert!(local.cells == full.cells);
        for _ in 0..4 {
            local.step(1. / 90., 0, &mut drops);
            full.step(1. / 90., 0, &mut drops);
        }
        let (mut a, mut b) = (Vec::new(), Vec::new());
        local.encode_state(&mut a);
        full.encode_state(&mut b);
        assert!(
            a == b,
            "transport, pressure and checkpoint order must match"
        );

        // A geometric dam must give the same bed and displacement as
        // explicitly placing all its native cells. Remove it without a
        // terrain revision and compare again after a fluid edit.
        use crate::falling_body::rubble_contact::Interval;
        let base = local.cell(local.active[0], local.cols[local.active[0]].bottom);
        let dam = Rubble::union(vec![Interval {
            column: [base.x, base.z], low: base.y, high: base.y + 8, material: Material::Stone,
        }]);
        let mut dense = world.clone();
        dense.set_batch((base.y..=base.y + 8).map(|y| (Cell { y, ..base }, Material::Stone)));
        assert!(local.reconcile(&world, &world, &[], &dam));
        assert!(full.reconcile(&dense, &world, &dense.changed_override_cells(&world), &Rubble::default()));
        assert!(local.cols == full.cols && local.cells == full.cells);
        let old = world.clone();
        world.set_fluid_occupancy([(base, true)]);
        assert!(!world.changed_override_cells(&old).is_empty());
        assert!(local.reconcile(&world, &old, &world.changed_override_cells(&old), &dam));
        assert!(local.reconcile(&world, &world, &[], &Rubble::default()));
        assert!(full.reconcile(&world, &dense, &world.changed_override_cells(&dense), &Rubble::default()));
        a.clear();
        b.clear();
        local.encode_state(&mut a);
        full.encode_state(&mut b);
        assert!(a == b, "removing a dam must expose the current fluid state");
    }

    #[test]
    fn rubble_displaces_film_into_available_faces_before_pressure_storage() {
        let terrain = FbmTerrain::new(19, FbmParams {
            recipe: FbmRecipe::Eroded,
            ..Default::default()
        }).unwrap().with_native_detail().with_physical_waterfalls();
        let reach = terrain.waterfall_reaches([1820., 3620.], [1880., 3690.])[0];
        let world = World::from_fbm_terrain(terrain);
        let make = || Spillway::new(&world, reach).unwrap();
        let mut old = make();
        let mut next = make();
        let i = old.size[0] + 1;
        let left = i - 1;
        let right = i + 1;
        let open = Column { bottom: 100, room: 8, ..Column::default() };
        old.clear_inventory();
        old.active = vec![i, right];
        old.cols[i] = open;
        old.cells[i].neighbors = 15;
        old.cells[i].depth = 7;
        old.cells[right].depth = 3;
        old.film = 10;
        old.upper = 0;
        old.cols[right] = open;
        next.cols[i] = Column::default();
        next.cols[right] = Column {room: 4, ..open};
        next.cols[left] = Column {room: 4, ..open};
        next.cols[i + old.size[0]] = Column {bottom: 107, ..open};
        next.cols[i - old.size[0]] = Column {bottom: 92, ..open};
        next.preserve_water(old);
        assert_eq!((next.film, next.upper), (8, 2));
        assert_eq!((next.cells[left].depth, next.cells[i].depth, next.cells[right].depth), (4, 0, 4));
        assert_eq!(next.active, [right, left]);
        let mut bytes = Vec::new();
        next.encode_state(&mut bytes);
        next.decode_state(&mut bytes.as_slice()).unwrap();
        assert_eq!((next.film, next.upper), (8, 2));
    }

    #[test]
    fn a_voxel_dam_closes_inlet_faces_and_preserves_water() {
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
        let mut world = World::from_fbm_terrain(terrain);
        let mut before = Spillway::new(&world, reach).unwrap();
        let mut drops = Vec::new();
        for _ in 0..180 {
            before.step(1. / 90., 0, &mut drops);
        }
        let count = before.inlets.iter().filter(|f| !f.from_pool).count();
        let mut opening: Vec<_> = before
            .inlets
            .iter()
            .filter(|f| !f.from_pool)
            .map(|f| (before.cell(f.index, f.sill), f.head))
            .collect();
        opening.sort_unstable_by_key(|(cell, _)| cell.x);
        opening.truncate(opening.len() / 2);
        let dam: Vec<_> = opening
            .iter()
            .flat_map(|&(c, head)| {
                (c.y..i64::from(head) + 12).map(move |y| (Cell { y, ..c }, Material::Stone))
            })
            .collect();
        world.set_batch(dam.iter().copied());
        let stored = before.supplied + before.backwater + before.pool_imported - before.outflow;
        let mut after = Spillway::new(&world, reach).unwrap();
        let open = after.inlets.iter().filter(|f| !f.from_pool).count();
        assert!(
            open < count * 3 / 4,
            "open faces {} → {}",
            count,
            open
        );
        after.preserve_water(before);
        assert_eq!(stored, after.upper + after.film + after.pool);
        for _ in 0..180 {
            after.step(1. / 90., 0, &mut drops);
        }
        assert!(dam.iter().all(|(cell, _)| !after.contains(*cell)));
        assert_eq!(
            after.supplied + after.backwater + after.pool_imported,
            after.upper + after.film + after.pool + after.outflow
        );
        eprintln!(
            "dam closed {} of {count} inlet faces; displaced water stayed accounted for",
            count - open
        );
        after.inlets.clear();
        after.supply_limit = Some(4096.);
        let upper = after.upper;
        let supplied = after.supplied;
        for _ in 0..90 {
            after.step(1. / 90., 0, &mut drops);
        }
        assert_eq!(after.supplied, supplied);
        assert_eq!(after.upper, upper);
    }
}

#[cfg(test)]
#[path = "film_replay.rs"]
mod film_replay;
