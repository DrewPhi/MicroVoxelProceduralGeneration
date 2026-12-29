//! Incremental routing through an editable volume. A node is the air
//! cell above one support face. An XZ column can have many such nodes.
//! This module only issues movement requests. The contact solver still
//! decides whether the character can actually follow a route.
use crate::{Animal, Cell, Drive, Rig, Terrain, TICK, V};
use std::{
    cmp::Reverse,
    collections::{BinaryHeap, HashMap},
};

/// Metres, independent of either the model lattice or terrain pitch.
/// An upright square footprint is a planning approximation. A head, an
/// outstretched arm or the tail can still make contact while turning.
#[derive(Clone, Copy, Debug)]
pub struct Clearance {
    pub half_width: f64,
    pub height: f64,
    pub up: f64,
    pub down: f64,
}
impl Clearance {
    pub fn walking(rig: &Rig) -> Self {
        let mut lateral = rig.limbs.iter().map(|l| l.rest.z.abs()).fold(0., f64::max);
        let mut high = 0f64;
        for c in &rig.trunk.cells {
            lateral = lateral.max(c.center.z.abs());
            high = high.max(c.center.y);
        }
        for chain in &rig.chains {
            let mut at = chain.socket;
            for (part, delta) in &chain.links {
                at += *delta;
                for c in &part.cells {
                    high = high.max(at.y + c.center.y);
                }
            }
        }
        Self {
            half_width: lateral + rig.pitch,
            height: rig.clearance + high + rig.pitch,
            up: 0.98 * rig.lift,
            down: 1.2 * rig.lift,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    Searching,
    Ready,
    NoPath,
    Limit,
}

#[derive(Clone, Copy)]
struct Link {
    cost: u32,
    parent: Cell,
}

/// Keep the search alive across frames. Use a fresh search on a new
/// terrain revision. No loop iterates hash buckets to make decisions.
pub struct Search {
    shore: Option<crate::swim::Shoreline>,
    pitch: f64,
    radius: i64,
    height: i64,
    rise: i64,
    drop: i64,
    start: Cell,
    end: Cell,
    state: State,
    // Order by the total estimate, then proximity, then 3D cell index.
    queue: BinaryHeap<Reverse<(u32, u32, Cell, u32)>>,
    links: HashMap<Cell, Link>,
    columns: HashMap<Cell, Option<i64>>,
    stands: HashMap<Cell, Option<Cell>>,
    expanded: usize,
}
const NODES: usize = 16384;
const COLUMNS: usize = 131072;
fn estimate(p: Cell, q: Cell) -> u32 {
    let dx = p.x.abs_diff(q.x) as u32;
    let dz = p.z.abs_diff(q.z) as u32;
    10 * dx.max(dz) + 4 * dx.min(dz)
}
impl Search {
    /// Both positions describe the floor in world metres. Resolve the layer
    /// within one step of each hint. A stop on a bridge never counts as
    /// arrival in the tunnel under it.
    pub fn new(
        terrain: &impl Terrain,
        body: Clearance,
        start: V,
        end: V,
    ) -> Result<Self, &'static str> {
        Self::begin(terrain, body, start, end, None)
    }
    /// Use the wet occupancy provider to find a mix of walking and
    /// floating support. Pair this search with a paddling controller.
    pub fn crossing(
        terrain: &impl Terrain,
        rig: &Rig,
        start: V,
        end: V,
    ) -> Result<Self, &'static str> {
        Self::begin(
            terrain,
            Clearance::walking(rig),
            start,
            end,
            Some(crate::swim::Shoreline::new(rig, terrain.grid())),
        )
    }
    fn begin(
        terrain: &impl Terrain,
        body: Clearance,
        start: V,
        end: V,
        shore: Option<crate::swim::Shoreline>,
    ) -> Result<Self, &'static str> {
        let grid = terrain.grid();
        let pitch = grid.size_m();
        let metric = [body.half_width, body.height, body.up, body.down];
        if !metric.iter().all(|n| n.is_finite() && *n >= 0.)
            || body.height == 0.
            || body.half_width > 32. * pitch
            || body.height > 256. * pitch
            || body.up.max(body.down) > 64. * pitch
        {
            return Err("unsupported navigation dimensions");
        }
        let point = |p: V| {
            let c = grid
                .checked_cell((p + V::Y * (pitch * 0.5)).to_array())
                .ok_or("invalid route position")?;
            if [c.x, c.y, c.z].iter().any(|x| x.unsigned_abs() > 1 << 46) {
                return Err("route outside precise cell range");
            }
            Ok(c)
        };
        let (start, end) = (point(start)?, point(end)?);
        if start
            .x
            .abs_diff(end.x)
            .max(start.z.abs_diff(end.z))
            .max(start.y.abs_diff(end.y))
            > 4096
        {
            return Err("route exceeds local search range");
        }
        let mut s = Self {
            shore,
            pitch,
            radius: (body.half_width / pitch - 0.5).ceil().max(0.) as i64,
            height: (body.height / pitch).ceil() as i64,
            rise: (body.up / pitch).floor() as i64,
            drop: (body.down / pitch).floor() as i64,
            start,
            end,
            state: State::Searching,
            queue: BinaryHeap::new(),
            links: HashMap::new(),
            columns: HashMap::new(),
            stands: HashMap::new(),
            expanded: 0,
        };
        s.start = s
            .support(terrain, start)
            .ok_or("no support at route start")?;
        s.end = s.support(terrain, end).ok_or("no support at route end")?;
        s.offer(s.start, s.start, 0);
        Ok(s)
    }
    /// Probe near the current layer. Never snap onto the roof of a cave.
    fn support(&mut self, t: &impl Terrain, c: Cell) -> Option<Cell> {
        let y = *self.columns.entry(c).or_insert_with(|| {
            let solid = |y| t.material(Cell { y, ..c }).is_blocking();
            if let Some(bank) = self.shore {
                let y = bank.advance(t, c)?.cell.y;
                return (!(y..y + self.height).any(solid)).then_some(y);
            }
            let mut y = c.y;
            if solid(y) {
                while y - c.y < self.rise && solid(y + 1) {
                    y += 1;
                }
                y += 1;
                if y - c.y > self.rise {
                    return None;
                }
            } else {
                while !solid(y - 1) {
                    y -= 1;
                    if c.y - y > self.drop {
                        return None;
                    }
                }
            }
            if (y + 1..y + self.height).any(solid) {
                return None;
            }
            Some(y)
        });
        Some(Cell { y: y?, ..c })
    }
    fn stance(&mut self, t: &impl Terrain, c: Cell) -> Option<Cell> {
        if let Some(&hit) = self.stands.get(&c) {
            return hit;
        }
        let valid = (|| {
            let p = self.support(t, c)?;
            let mut low = p.y;
            let mut high = p.y;
            for z in p.z - self.radius..=p.z + self.radius {
                for x in p.x - self.radius..=p.x + self.radius {
                    let q = self.support(t, Cell { x, z, ..p })?;
                    low = low.min(q.y);
                    high = high.max(q.y);
                    if high - low > self.rise + self.drop {
                        return None;
                    }
                }
            }
            // On uneven support the highest paw may raise the whole torso.
            // Check the remaining strip even at the lowest side of the body.
            if high > low {
                for z in p.z - self.radius..=p.z + self.radius {
                    for x in p.x - self.radius..=p.x + self.radius {
                        if (low + self.height..high + self.height)
                            .any(|y| t.material(Cell { x, y, z }).is_blocking())
                        {
                            return None;
                        }
                    }
                }
            }
            Some(p)
        })();
        self.stands.insert(c, valid);
        valid
    }
    fn offer(&mut self, c: Cell, parent: Cell, cost: u32) {
        if self.links.get(&c).is_some_and(|l| l.cost <= cost) {
            return;
        }
        self.links.insert(c, Link { parent, cost });
        let h = estimate(c, self.end);
        self.queue.push(Reverse((cost + h, h, c, cost)));
    }
    /// At most `budget` priority queue pops, including stale entries.
    /// A new expansion visits at most eight adjacent voxel columns and
    /// validates their full footprint. Each column is cached by layer.
    pub fn advance(&mut self, t: &impl Terrain, budget: usize) -> State {
        if self.state != State::Searching {
            return self.state;
        }
        if t.grid().size_m() != self.pitch {
            self.state = State::NoPath;
            return self.state;
        }
        for _ in 0..budget {
            let Some(Reverse((_, _, p, cost))) = self.queue.pop() else {
                self.state = State::NoPath;
                break;
            };
            if self.links[&p].cost != cost {
                continue;
            }
            if p == self.end {
                self.state = State::Ready;
                break;
            }
            if self.links.len() >= NODES || self.columns.len() >= COLUMNS {
                self.state = State::Limit;
                break;
            }
            self.expanded += 1;
            for (dx, dz) in [
                (1, 0),
                (-1, 0),
                (0, 1),
                (0, -1),
                (1, 1),
                (-1, 1),
                (-1, -1),
                (1, -1),
            ] {
                let diagonal = dx != 0 && dz != 0;
                let Some(q) = self.stance(
                    t,
                    Cell {
                        x: p.x + dx,
                        z: p.z + dz,
                        ..p
                    },
                ) else {
                    continue;
                };
                if diagonal
                    && [Cell { x: q.x, ..p }, Cell { z: q.z, ..p }]
                        .into_iter()
                        .any(|slot| {
                            self.stance(t, slot)
                                .is_none_or(|s| q.y - s.y > self.rise || s.y - q.y > self.drop)
                        })
                {
                    continue;
                }
                let slope = 3 * p.y.abs_diff(q.y) as u32;
                self.offer(q, p, cost + if diagonal { 14 } else { 10 } + slope);
            }
        }
        self.state
    }
    pub fn expanded(&self) -> usize {
        self.expanded
    }
    /// Cell centres above support, including the start and goal. Adjacent
    /// samples differ by one native cell horizontally. No corner cutting.
    pub fn path(&self) -> Option<Vec<V>> {
        if self.state != State::Ready {
            return None;
        }
        let mut node = self.end;
        let mut path = Vec::new();
        loop {
            path.push(V::new(node.x as f64 + 0.5, node.y as f64, node.z as f64 + 0.5) * self.pitch);
            if node == self.start {
                break;
            }
            node = self.links[&node].parent;
        }
        path.reverse();
        Some(path)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Progress {
    Planning,
    Walking,
    Arrived,
    Blocked,
    Exhausted,
}

// The search calls only grid and material. Capture the volume it read,
// including failed probes, clearance above the body and water below it.
struct Observed<'a, T> {
    terrain: &'a T,
    bounds: std::cell::Cell<Option<[V; 2]>>,
}
fn coordinates(c: Cell) -> V {
    V::new(c.x as f64, c.y as f64, c.z as f64)
}
impl<T: Terrain> Terrain for Observed<'_, T> {
    fn grid(&self) -> frontier_world::VoxelGrid {
        self.terrain.grid()
    }
    fn material(&self, c: Cell) -> frontier_world::Material {
        let p = coordinates(c);
        let [lo, hi] = self.bounds.get().unwrap_or([p; 2]);
        self.bounds.set(Some([lo.min(p), hi.max(p)]));
        self.terrain.material(c)
    }
}

/// Point-to-point control at 240 Hz. Owns no body and writes no transforms.
/// Submit its Drive to a single walker or Population::set_drive. Invalidate
/// when the current world changes, even if the target itself didn't move.
pub struct Journey {
    amphibious: bool,
    probes: Option<[V; 2]>,
    target: V,
    origin: V,
    pops: usize,
    search: Option<Box<Search>>,
    path: Vec<V>,
    cursor: usize,
    phase: Progress,
    drive: Option<Drive>,
    stalled: usize,
    retries: usize,
}
impl Journey {
    pub fn new(target: V) -> Self {
        Self {
            amphibious: false,
            probes: None,
            target,
            origin: V::ZERO,
            pops: 0,
            search: None,
            path: Vec::new(),
            cursor: 0,
            phase: Progress::Planning,
            drive: None,
            stalled: 0,
            retries: 0,
        }
    }
    /// Enable transitions across water. Use a terrain provider that
    /// exposes actual water cells and a walker that knows how to paddle.
    pub fn crossing(target: V) -> Self {
        Self {
            amphibious: true,
            ..Self::new(target)
        }
    }
    fn search_from(&self, t: &impl Terrain, rig: &Rig) -> Result<Search, &'static str> {
        if self.amphibious {
            Search::crossing(t, rig, self.origin, self.target)
        } else {
            Search::new(t, Clearance::walking(rig), self.origin, self.target)
        }
    }
    pub fn status(&self) -> Progress {
        self.phase
    }
    /// Conservative test for changed cells, including searches that failed.
    /// An edit outside the box cannot affect the decisions already made.
    pub fn may_depend_on(&self, cell: Cell) -> bool {
        self.probes.is_some_and(|[lo, hi]| {
            let p = coordinates(cell);
            p.cmpge(lo).all() && p.cmple(hi).all()
        })
    }
    pub fn goal(&self) -> V {
        self.target
    }
    pub fn remaining(&self) -> &[V] {
        &self.path[self.cursor..]
    }
    pub fn invalidate(&mut self) {
        *self = Self {
            amphibious: self.amphibious,
            ..Self::new(self.target)
        };
    }
    fn pause(&mut self, animal: &Animal) -> Drive {
        let d = self.drive.get_or_insert_with(|| {
            let forward = animal.body().orientation * V::X;
            let heading = (-forward.z).atan2(forward.x);
            Drive {
                heading,
                gaze: V::new(heading.cos(), 0., -heading.sin()),
                ..Drive::default()
            }
        });
        d.velocity = V::ZERO;
        *d
    }
    fn plan(&mut self, t: &impl Terrain, a: &Animal, limit: usize) {
        if self.search.is_none() {
            self.origin = a.body().at - V::Y * a.rig().clearance;
            let Ok(s) = self.search_from(t, a.rig()) else {
                self.phase = Progress::Blocked;
                return;
            };
            self.search = Some(Box::new(s));
        }
        let s = self.search.as_mut().unwrap();
        match s.advance(t, limit) {
            State::Searching => {
                self.pops += limit;
                return;
            }
            State::Ready => {
                self.path = s.path().unwrap();
                self.phase = Progress::Walking;
            }
            State::NoPath => self.phase = Progress::Blocked,
            State::Limit => self.phase = Progress::Exhausted,
        }
        self.pops = 0;
        self.search = None;
    }
    /// Call once per physics tick. Budget counts search queue operations,
    /// never seconds. A blocked request rests until invalidation or replacement.
    pub fn tick(&mut self, t: &impl Terrain, a: &Animal, budget: usize) -> Drive {
        if self.phase == Progress::Planning {
            let watch = Observed {
                terrain: t,
                bounds: std::cell::Cell::new(self.probes),
            };
            self.plan(&watch, a, budget);
            self.probes = watch.bounds.get();
        }
        if self.phase != Progress::Walking {
            return self.pause(a);
        }
        let pitch = t.grid().size_m();
        let rig = a.rig();
        let p = a.body().at - V::Y * rig.clearance;
        let end = *self.path.last().unwrap();
        let dist = (p - end).with_y(0.).length();
        if dist < 0.50 * rig.stride + 0.5 * pitch
            && (p.y - end.y).abs() <= rig.lift.max(1.5 * pitch)
        {
            self.phase = Progress::Arrived;
            return self.pause(a);
        }
        // Only advance along the local arc, avoiding shortcuts between
        // adjacent passages or different layers of a stacked walkway.
        let old = self.cursor;
        while self.cursor + 1 < self.path.len() {
            let here = self.path[self.cursor];
            let next = self.path[self.cursor + 1];
            if (next - p).with_y(0.).length_squared() > (here - p).with_y(0.).length_squared()
                || (next.y - p.y).abs() > 2. * rig.lift.max(pitch)
            {
                break;
            }
            self.cursor += 1;
        }
        self.stalled = if old == self.cursor {
            self.stalled + 1
        } else {
            0
        };
        let away = (self.path[self.cursor] - p).length();
        if self.stalled > 720 || away > 2.5 * rig.stride.max(pitch) {
            let retries = self.retries + 1;
            let probes = self.probes;
            self.invalidate();
            self.retries = retries;
            if retries > 2 {
                self.phase = Progress::Blocked;
                // A later edit to the stalled route can still free it.
                self.probes = probes;
            }
            return self.pause(a);
        }
        // Aim up to one stride ahead. Slow down for corners and near the
        // endpoint. A turn in place still uses traction and actual feet.
        let mut look = self.cursor;
        let mut corner = 1.;
        let ahead = (rig.stride / pitch).ceil() as usize;
        for i in self.cursor + 1..self.path.len().min(self.cursor + 1 + ahead) {
            if i > self.cursor + 1 {
                let axis = (self.path[i - 1] - self.path[self.cursor]).with_y(0.);
                let next = (self.path[i] - self.path[i - 1]).with_y(0.);
                if axis.dot(next) <= 0. {
                    corner = 0.5;
                    break;
                }
            }
            look = i;
        }
        let dir = (self.path[look] - p).with_y(0.);
        let mut d = self.drive.unwrap_or_else(|| self.pause(a));
        if dir.length_squared() > 1e-12 {
            let delta = (-dir.z).atan2(dir.x) - d.heading;
            let turn = delta.sin().atan2(delta.cos());
            d.heading += turn.clamp(-1.7 * TICK, 1.7 * TICK);
            d.gaze = V::new(d.heading.cos(), 0., -d.heading.sin());
            let cruise = (0.45 * rig.stride / rig.swing_seconds).clamp(0.20, 1.2);
            // A bridge destination can be directly above the start. Each
            // remaining edge covers at least one pitch horizontally. Allow
            // for travel past the current node before applying that bound.
            let edges = self.path.len() - 1 - self.cursor;
            let remaining = dist.max(edges as f64 * pitch - away);
            let speed = (cruise * corner).min(remaining * 1.8) * turn.cos().max(0.).powi(3);
            d.velocity = d.velocity.lerp(d.gaze * speed, 9. * TICK);
        } else {
            d.velocity = V::ZERO;
        }
        self.drive = Some(d);
        d
    }
    /// Persist the solved route or the number of heap pops if interrupted
    /// during planning. Rebuild the latter once on load using the same
    /// terrain instead of serializing transient query caches.
    pub fn write(&self, out: &mut Vec<u8>) {
        use crate::checkpoint::Motion;
        self.target.write_motion(out);
        self.amphibious.write_motion(out);
        self.origin.write_motion(out);
        self.pops.write_motion(out);
        self.path.write_motion(out);
        self.cursor.write_motion(out);
        (self.phase as u8).write_motion(out);
        self.drive.write_motion(out);
        self.stalled.write_motion(out);
        self.retries.write_motion(out);
        self.probes.write_motion(out);
    }
    pub fn read(t: &impl Terrain, a: &Animal, src: &mut &[u8]) -> crate::checkpoint::Result<Self> {
        use crate::checkpoint::take;
        let mut j = Self::new(take(src)?);
        j.amphibious = take(src)?;
        j.origin = take(src)?;
        j.pops = take(src)?;
        let len: usize = take(src)?;
        if len > NODES + 8 || j.pops > NODES * 8 {
            return Err("oversized route");
        }
        for _ in 0..len {
            j.path.push(take(src)?);
        }
        j.cursor = take(src)?;
        j.phase = match take::<u8>(src)? {
            0 => Progress::Planning,
            1 => Progress::Walking,
            2 => Progress::Arrived,
            3 => Progress::Blocked,
            4 => Progress::Exhausted,
            _ => return Err("unknown route state"),
        };
        j.drive = take(src)?;
        j.stalled = take(src)?;
        j.retries = take(src)?;
        j.probes = take(src)?;
        if j.probes.is_some_and(|[lo, hi]| !lo.cmple(hi).all()) {
            return Err("invalid route bounds");
        }
        if (j.cursor >= len && len != 0)
            || (len == 0 && j.cursor != 0)
            || matches!(j.phase, Progress::Walking | Progress::Arrived) != (len > 0)
            || j.stalled > 720
            || j.retries > 3
            || (j.pops > 0 && j.phase != Progress::Planning)
        {
            return Err("invalid route progress");
        }
        if j.pops != 0 {
            // A final terrain edit can arrive after the last creature tick.
            // Keep the request but discard search progress on a new map.
            if let Ok(mut s) = j.search_from(t, a.rig()) {
                if s.advance(t, j.pops) == State::Searching {
                    j.search = Some(Box::new(s));
                    return Ok(j);
                }
            }
            j.invalidate();
        }
        Ok(j)
    }
}

#[cfg(test)]
mod tests;
