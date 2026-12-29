//! Deterministic local steering and contact between free creature bases.
//! Actors are sorted by persistent ID. The spatial index is queried by
//! explicit keys, never traversed in hash order. Workers integrate disjoint
//! animals; decisions and impulses use a fixed order at tick boundaries.
use crate::locomotion::Bounds;
use crate::{fox, individual_seed, Animal, Drive, Rig, Sample, Terrain, Q, TICK, V};
use std::{collections::HashMap, sync::mpsc::sync_channel};

const SENSE_PERIOD: u64 = 24;
const RANGE: f64 = 3.1;
const NONE: usize = usize::MAX;

mod checkpoint;
mod collision;
pub mod ecology;
mod navigation;
mod policy;
mod timing;
pub use policy::{EngineHerd, HerdCourse, HerdPolicy, HerdSense, NaturalHerd};
pub use timing::profile_serial;
#[cfg(test)]
mod tests;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Behavior {
    Forage,
    Follow,
    Seek,
    Arrived,
    Flee,
    Avoid,
    Controlled,
}
struct Member {
    id: u64,
    animal: Animal,
    paddle: Option<Box<crate::swim::Paddling>>,
    drive: Drive,
    manual: Option<Drive>,
    goal: Option<V>,
    pass_side: Option<f64>,
    behavior: Behavior,
    destination: V,
    pace: f64,
    cruise: f64,
    fleeing_until: u64,
    escape: V,
    mind: Option<Box<ecology::Mind>>,
    bounds: Bounds,
    water_radius: f64,
}

/// Use metres for positions and velocities. Insert in any order with unique
/// IDs. An ID is independent of the appearance seed and of array position.
pub struct Population {
    members: Vec<Member>,
    scene: Scene,
    workers: usize,
    amphibious: bool,
}
#[derive(Default)]
struct Scene {
    seed: u64,
    tick: u64,
    cell_width: f64,
    grid: Grid,
    pairs: Vec<(usize, usize)>,
    decisions: Vec<ecology::Observation>,
    events: std::collections::VecDeque<ecology::Event>,
    bounds: Vec<Bounds>,
    manifold: collision::Manifold,
    contacts: usize,
    candidates: usize,
}
impl Population {
    pub fn new(world_seed: u64) -> Self {
        Self {
            members: Vec::new(),
            scene: Scene {
                seed: world_seed,
                ..Scene::default()
            },
            workers: 1,
            amphibious: false,
        }
    }
    fn index(&self, id: u64) -> Result<usize, usize> {
        self.members.binary_search_by_key(&id, |m| m.id)
    }
    pub fn insert(&mut self, id: u64, animal: Animal) -> Result<(), &'static str> {
        let Err(slot) = self.index(id) else {
            return Err("duplicate creature ID");
        };
        let bounds = animal.trunk_bounds;
        // Rotation-independent local extent. Recomputed on insertion,
        // including restore, so the checkpoint only stores dynamic state.
        let water_radius = animal
            .rig()
            .parts()
            .flat_map(|part| &part.cells)
            .map(|b| b.center.length_squared())
            .fold(0_f64, f64::max)
            .sqrt()
            + 0.5 * animal.rig().pitch;
        let yaw = animal.body().orientation.to_euler(glam::EulerRot::YXZ).0;
        let gaze = Q::from_rotation_y(yaw) * V::X;
        let cruise = (0.48 * animal.rig().stride / animal.rig().swing_seconds).clamp(0.25, 0.95);
        self.scene.cell_width = self.scene.cell_width.max(bounds.diameter());
        self.members.insert(
            slot,
            Member {
                id,
                animal,
                paddle: None,
                drive: Drive {
                    heading: yaw,
                    gaze,
                    ..Drive::default()
                },
                behavior: Behavior::Forage,
                manual: None,
                goal: None,
                pass_side: None,
                destination: gaze,
                pace: cruise,
                cruise,
                fleeing_until: 0,
                escape: V::ZERO,
                mind: None,
                bounds,
                water_radius,
            },
        );
        Ok(())
    }
    pub fn remove(&mut self, id: u64) -> Option<Animal> {
        let i = self.index(id).ok()?;
        let mut member = self.members.remove(i);
        self.scene.events.retain(|event| !event.involves(id));
        // Reusing a host slot before the next perception tick must not
        // transfer pursuit of the old occupant to its replacement.
        for mind in self.members.iter_mut().filter_map(|m| m.mind.as_mut()) {
            if mind.quarry == Some(id) {
                mind.quarry = None;
                mind.activity = ecology::Activity::Roam;
            }
        }
        member.leave_water();
        let animal = member.animal;
        self.scene.cell_width = self
            .members
            .iter()
            .map(|m| m.bounds.diameter())
            .fold(0., f64::max);
        Some(animal)
    }
    /// Override automatic steering with a developer drive, or None to resume it.
    pub fn set_drive(&mut self, id: u64, drive: Option<Drive>) -> Result<(), &'static str> {
        let index = self.index(id).map_err(|_| "unknown creature ID")?;
        let m = &mut self.members[index];
        if drive.is_some() {
            if let Some(mind) = &mut m.mind {
                mind.foreign = None;
                if mind.leaf.take().is_some() {
                    mind.activity = ecology::Activity::Roam;
                }
            }
        }
        if drive.is_none() && m.manual.is_some() {
            if let Some(mind) = &mut m.mind {
                // A disabled manual drive must not permanently disable
                // autonomous motors or resume an old bite mid-action.
                m.drive.enabled = true;
                mind.quarry = None;
                mind.activity = ecology::Activity::Roam;
            }
        }
        m.manual = drive;
        Ok(())
    }
    /// Ground steering to a horizontal waypoint (x,z metres) on the current floor.
    /// There is no global path search. Use successive goals for long routes.
    /// A seen threat or manual Drive temporarily takes precedence. Clear the
    /// goal with None to resume social roaming. Updated on the next sense tick.
    pub fn set_goal(&mut self, id: u64, goal: Option<V>) -> Result<(), &'static str> {
        let index = self.index(id).map_err(|_| "unknown creature ID")?;
        if goal.is_some_and(|point| !point.is_finite()) {
            return Err("invalid goal");
        }
        self.members[index].goal = goal;
        self.members[index].pass_side = None;
        Ok(())
    }
    pub fn animals(&self) -> impl ExactSizeIterator<Item = (u64, &Animal)> {
        self.members.iter().map(|m| (m.id, &m.animal))
    }
    pub fn animal_mut(&mut self, id: u64) -> Option<&mut Animal> {
        let i = self.index(id).ok()?;
        Some(&mut self.members[i].animal)
    }
    pub fn behavior(&self, id: u64) -> Option<Behavior> {
        Some(self.members[self.index(id).ok()?].behavior)
    }
    pub fn len(&self) -> usize {
        self.members.len()
    }
    pub fn is_empty(&self) -> bool {
        self.members.is_empty()
    }
    /// Pairs with actual trunk contacts in the last tick.
    pub fn contacts(&self) -> usize {
        self.scene.contacts
    }
    /// Resolve a single pair from independently simulated territories.
    /// Call once per pair after both populations have taken their tick.
    pub fn exchange(&mut self, other: &mut Population, id: u64, other_id: u64) -> bool {
        let (Ok(i), Ok(j)) = (self.index(id), other.index(other_id)) else {
            return false;
        };
        let a = &mut self.members[i];
        let b = &mut other.members[j];
        if !a
            .bounds
            .world(a.animal.body())
            .intersects(b.bounds.world(b.animal.body()))
        {
            return false;
        }
        let hits = self.scene.manifold.solve(a, b);
        for hit in hits {
            if hit.impulse != V::ZERO {
                a.animal.push(hit.point, hit.impulse);
                b.animal.push(hit.point, -hit.impulse);
            }
        }
        !hits.is_empty()
    }
    /// Broad phase pairs checked in the last tick.
    pub fn candidates(&self) -> usize {
        self.scene.candidates
    }
    pub fn set_workers(&mut self, workers: usize) {
        self.workers = workers
            .max(1)
            .min(std::thread::available_parallelism().map_or(1, usize::from));
    }
    /// A water-capable tick. Steering, contacts and stable ID ordering are
    /// shared with the normal population step. Give this the current full
    /// terrain, including water occupancy. The callbacks use world SI units.
    pub fn step_amphibious(
        &mut self,
        terrain: &impl Terrain,
        threat: Option<V>,
        current: impl FnMut(u64, V) -> V,
        react: impl FnMut(u64, crate::swim::Reaction),
    ) {
        self.step_near_water(terrain, terrain, threat, |_, _, _| true, current, react);
    }

    /// Use a per-animal water broad phase. `terrain` includes current
    /// fluid occupancy. `ground` may skip liquid, but must agree on solids.
    /// `may_be_wet(id, min, max)` receives a closed world-space box in
    /// metres covering every part and the steering probes. False proves
    /// there is no water. True always falls back to precise water queries.
    /// Use `step_amphibious` if the provider has no conservative index.
    pub fn step_near_water(
        &mut self,
        terrain: &impl Terrain,
        ground: &impl Terrain,
        threat: Option<V>,
        may_be_wet: impl FnMut(u64, V, V) -> bool,
        current: impl FnMut(u64, V) -> V,
        react: impl FnMut(u64, crate::swim::Reaction),
    ) {
        self.step_near_water_with::<EngineHerd>(
            terrain, ground, threat, may_be_wet, current, react,
        );
    }

    /// Apply the same roaming policy on both sides of the water broad phase.
    pub fn step_near_water_with<P: HerdPolicy>(
        &mut self,
        terrain: &impl Terrain,
        ground: &impl Terrain,
        threat: Option<V>,
        mut may_be_wet: impl FnMut(u64, V, V) -> bool,
        mut current: impl FnMut(u64, V) -> V,
        mut react: impl FnMut(u64, crate::swim::Reaction),
    ) {
        self.amphibious = false;
        let pitch = terrain.grid().size_m();
        for m in &mut self.members {
            let (lo, hi) = m.animal.water_bounds(m.water_radius, pitch);
            if (m.animal.rig().limbs.len() >= 2 || m.animal.rig().is_crawler())
                && may_be_wet(m.id, lo, hi)
            {
                if m.paddle.is_none() {
                    m.paddle = crate::swim::Paddling::new(&m.animal).ok().map(Box::new);
                }
                self.amphibious |= m.paddle.is_some();
            } else {
                m.leave_water();
            }
        }
        if !self.amphibious {
            self.step_with::<P>(ground, threat);
            return;
        }
        let mut batch = Batch {
            size: self.len().max(1),
            groups: &mut [&mut self.members[..]],
        };
        self.scene.prepare_with::<P>(&mut batch, terrain, threat);
        for m in &mut *batch.groups[0] {
            if let Some(p) = &mut m.paddle {
                let id = m.id;
                let flow = current(id, m.animal.body().at);
                p.step(&mut m.animal, terrain, m.drive, flow, |r| react(id, r));
                p.reset_dry_stroke();
            } else {
                m.animal.step(ground, m.drive);
            }
        }
        self.scene.contact(&mut batch);
    }

    pub fn swimming(&self, id: u64) -> bool {
        self.index(id).is_ok_and(|i| {
            self.members[i]
                .paddle
                .as_ref()
                .is_some_and(|p| p.swimming())
        })
    }

    fn leave_water(&mut self) {
        if self.amphibious {
            for m in &mut self.members {
                m.leave_water();
            }
            self.amphibious = false;
        }
    }

    pub fn step(&mut self, terrain: &impl Terrain, threat: Option<V>) {
        self.step_with::<EngineHerd>(terrain, threat);
    }

    /// Substitute a roaming policy for this tick. Choices persist until
    /// the next perception sample, exactly like the built-in controller.
    pub fn step_with<P: HerdPolicy>(&mut self, terrain: &impl Terrain, threat: Option<V>) {
        self.leave_water();
        let mut batch = Batch {
            size: self.len().max(1),
            groups: &mut [&mut self.members[..]],
        };
        self.scene.prepare_with::<P>(&mut batch, terrain, threat);
        integrate(batch.groups[0], terrain);
        self.scene.contact(&mut batch);
    }
    /// Integrate many ticks with a common read-only terrain and threat.
    /// Worker threads live for the entire batch, including all control
    /// updates. The caller integrates one group. No worker is spawned for
    /// a one-tick call, small population or a single configured worker.
    pub fn advance(&mut self, terrain: &(impl Terrain + Sync), threat: Option<V>, ticks: usize) {
        self.advance_with::<EngineHerd>(terrain, threat, ticks);
    }

    pub fn advance_with<P: HerdPolicy>(
        &mut self,
        terrain: &(impl Terrain + Sync),
        threat: Option<V>,
        ticks: usize,
    ) {
        if ticks > 0 {
            self.leave_water();
        }
        let count = self.workers.min(self.len().div_ceil(4));
        if count <= 1 || ticks <= 1 {
            for _ in 0..ticks {
                self.step_with::<P>(terrain, threat);
            }
            return;
        }
        let size = self.len().div_ceil(count);
        let mut groups = self.members.chunks_mut(size).collect::<Vec<_>>();
        std::thread::scope(|scope| {
            let mut workers = Vec::new();
            for _ in 1..groups.len() {
                let (send, receive) = sync_channel::<&mut [Member]>(1);
                let (done, join) = sync_channel(1);
                workers.push((send, join));
                scope.spawn(move || {
                    while let Ok(chunk) = receive.recv() {
                        integrate(chunk, terrain);
                        if done.send(chunk).is_err() {
                            break;
                        }
                    }
                });
            }
            for _ in 0..ticks {
                self.scene.prepare_with::<P>(
                    &mut Batch {
                        size,
                        groups: &mut groups,
                    },
                    terrain,
                    threat,
                );
                for (slice, (send, _)) in groups[1..].iter_mut().zip(&workers) {
                    send.send(std::mem::take(slice)).expect("worker stopped");
                }
                integrate(groups[0], terrain);
                for (slice, (_, join)) in groups[1..].iter_mut().zip(&workers) {
                    *slice = join.recv().expect("worker stopped");
                }
                self.scene.contact(&mut Batch {
                    size,
                    groups: &mut groups,
                });
            }
        });
    }
}

impl Member {
    fn leave_water(&mut self) {
        if self.paddle.take().is_some_and(|p| p.swimming()) {
            self.animal.end_paddling();
        }
    }
}
struct Batch<'a, 'b> {
    size: usize,
    groups: &'a mut [&'b mut [Member]],
}
impl Batch<'_, '_> {
    fn get(&self, i: usize) -> &Member {
        &self.groups[i / self.size][i % self.size]
    }
    fn get_mut(&mut self, i: usize) -> &mut Member {
        &mut self.groups[i / self.size][i % self.size]
    }
    fn iter(&self) -> impl Iterator<Item = &Member> {
        self.groups.iter().flat_map(|g| g.iter())
    }
}
fn integrate(group: &mut [Member], terrain: &impl Terrain) {
    for member in group {
        member.animal.step(terrain, member.drive);
    }
}

#[derive(Default)]
struct Grid {
    heads: HashMap<(i64, i64), usize>,
    next: Vec<usize>,
}
impl Grid {
    // Use the perception radius when sensing, and the maximum trunk
    // diameter for contacts. Nine bucket probes, then exact 3D checks.
    fn build(&mut self, batch: &Batch, width: f64, pairs: &mut Vec<(usize, usize)>) {
        self.heads.clear();
        self.next.clear();
        pairs.clear();
        for (i, m) in batch.iter().enumerate() {
            let p = m.animal.body().at / width;
            let x = p.x.floor() as i64;
            let z = p.z.floor() as i64;
            for dx in -1..=1 {
                for dz in -1..=1 {
                    let key = (x.saturating_add(dx), z.saturating_add(dz));
                    let mut j = self.heads.get(&key).copied().unwrap_or(NONE);
                    while j != NONE {
                        pairs.push((j, i));
                        j = self.next[j];
                    }
                }
            }
            self.next.push(self.heads.insert((x, z), i).unwrap_or(NONE));
        }
    }
}

fn flat(p: V) -> V {
    p.with_y(0.)
}
fn visible(terrain: &impl Terrain, a: V, b: V) -> bool {
    clear(terrain, a, b, |c| terrain.material(c).is_blocking())
}
fn clear(terrain: &impl Terrain, a: V, b: V, mut blocked: impl FnMut(crate::Cell) -> bool) -> bool {
    // Use the world's grid traversal to catch even glancing intersections.
    // Scale rest positions if the provider uses a different cell pitch.
    let scale = frontier_world::voxel_size() / terrain.grid().size_m();
    let delta = b - a;
    frontier_world::raycast_cells(
        (a * scale).to_array(),
        delta.to_array(),
        delta.length() * scale,
        |c| blocked(c).then_some(crate::Material::Sand),
    )
    .is_none()
}

impl Scene {
    fn prepare(&mut self, batch: &mut Batch, terrain: &impl Terrain, threat: Option<V>) {
        self.prepare_with::<EngineHerd>(batch, terrain, threat);
    }

    fn prepare_with<P: HerdPolicy>(
        &mut self,
        batch: &mut Batch,
        terrain: &impl Terrain,
        threat: Option<V>,
    ) {
        if self.tick % SENSE_PERIOD == 0 {
            let range = if batch.iter().any(|m| m.mind.is_some()) {
                ecology::SIGHT
            } else {
                RANGE
            };
            self.grid.build(batch, range, &mut self.pairs);
            self.decisions.clear();
            self.decisions
                .extend(batch.iter().map(|_| ecology::Observation::default()));
            for &(i, j) in &self.pairs {
                let a = batch.get(i);
                let b = batch.get(j);
                let p = a.animal.body().at;
                let q = b.animal.body().at;
                let d = p.distance(q);
                if let (Some(ma), Some(mb)) = (&a.mind, &b.mind) {
                    if d < ma.range(mb) && visible(terrain, p, q) {
                        self.decisions[i].observe(a, ma, b, mb, d);
                        self.decisions[j].observe(b, mb, a, ma, d);
                    }
                    continue;
                }
                if d >= RANGE || !visible(terrain, p, q) {
                    continue;
                }
                let delta = flat(p - q);
                let axis = delta.try_normalize().unwrap_or(V::Z);
                let spacing = 1.4 * (a.bounds.half.x + b.bounds.half.x);
                let separation = (1. - d / spacing).max(0.);
                if a.mind.is_some() || b.mind.is_some() {
                    // An unassigned walker can obstruct a herd but must
                    // not become its leader or follow a nearby predator.
                    let repel = axis * (3.1 * separation);
                    for (idx, member, v) in [(i, a, repel), (j, b, -repel)] {
                        if member.mind.is_some() {
                            self.decisions[idx].avoid += v;
                        } else {
                            self.decisions[idx].social += v;
                        }
                    }
                    continue;
                }
                let pull = 0.14 * (d - spacing).max(0.);
                let spring = axis * (3.1 * separation - pull);
                for (idx, f, other) in [(i, spring, b), (j, -spring, a)] {
                    let obs = &mut self.decisions[idx];
                    obs.social += f + 0.32 * flat(other.animal.velocity()).normalize_or_zero();
                    obs.count += 1.;
                }
            }
            for (i, m) in batch
                .groups
                .iter_mut()
                .flat_map(|g| g.iter_mut())
                .enumerate()
            {
                if m.manual.is_some() {
                    continue;
                }
                let obs = &self.decisions[i];
                if m.mind.is_some() {
                    ecology::steer::<P>(
                        m,
                        terrain,
                        threat,
                        obs,
                        self.seed,
                        self.tick,
                        &mut self.events,
                    );
                    continue;
                }
                let p = m.animal.body().at;
                if let Some(danger) =
                    threat.filter(|&q| p.distance(q) < RANGE && visible(terrain, p, q))
                {
                    m.escape = flat(p - danger).try_normalize().unwrap_or(-V::X);
                    m.fleeing_until = self.tick + 192;
                }
                if self.tick < m.fleeing_until {
                    let direction = (m.escape + obs.social * 0.12)
                        .try_normalize()
                        .unwrap_or(m.drive.gaze);
                    navigation::steer(m, terrain, direction, Behavior::Flee, 1.4 * m.cruise);
                } else if m.goal.is_some() {
                    navigation::steer(m, terrain, V::X, Behavior::Seek, m.cruise);
                } else {
                    let noise = individual_seed(self.seed ^ (self.tick / 192), m.id) as f64
                        / u32::MAX as f64;
                    policy::steer::<P>(m, terrain, obs, self.seed, self.tick, noise, V::ZERO);
                }
            }
        }
        let mut pursuing = false;
        for m in batch.groups.iter_mut().flat_map(|g| g.iter_mut()) {
            if let Some(drive) = m.manual {
                m.drive = drive;
                m.behavior = Behavior::Controlled;
                continue;
            }
            let target = if m.mind.is_some() && m.pace == 0. {
                // Idle head scans must not pull a resting stance around.
                m.drive.heading
            } else {
                (-m.destination.z).atan2(m.destination.x)
            };
            let delta = target - m.drive.heading;
            let turn = delta.sin().atan2(delta.cos());
            let mut rate: f64 = if m.behavior == Behavior::Flee
                || m.mind.as_ref().is_some_and(|mind| mind.chasing())
            {
                2.6
            } else {
                1.65
            };
            // A tall animal can lose its support polygon when alternating
            // feet try to follow a fast pivot. Budget the yaw during a
            // swing by the ratio of lateral support to standing height.
            if m.mind.is_some() {
                let rig = m.animal.rig();
                let balance = 0.58 * m.bounds.half.z / (rig.clearance * rig.swing_seconds);
                rate = rate.min(balance);
            }
            m.drive.heading += turn.clamp(-rate * TICK, rate * TICK);
            m.drive.gaze = Q::from_rotation_y(m.drive.heading) * V::X;
            // Brake before a hard turn. A heading change is bounded by
            // the stance, so forward speed initially points at the obstacle.
            let alignment = turn.cos().max(0.);
            let speed = if m.behavior == Behavior::Avoid {
                m.pace * ((alignment - 0.74) / 0.26).max(0.)
            } else {
                m.pace * alignment
            };
            m.drive.velocity = m.drive.velocity.lerp(m.drive.gaze * speed, 7. * TICK);
            if let Some(mind) = &mut m.mind {
                mind.look(&mut m.drive, turn);
                m.animal.browse = mind.aim(terrain);
                pursuing |= mind.chasing();
            }
        }
        if pursuing {
            ecology::capture(self.tick, batch, terrain, &mut self.events);
        }
    }
    fn contact(&mut self, batch: &mut Batch) {
        self.contacts = 0;
        self.candidates = 0;
        self.grid.build(batch, self.cell_width, &mut self.pairs);
        self.bounds.clear();
        self.bounds
            .extend(batch.iter().map(|m| m.bounds.world(m.animal.body())));
        for &(i, j) in &self.pairs {
            self.candidates += 1;
            if !self.bounds[i].intersects(self.bounds[j]) {
                continue;
            }
            let contacts = self.manifold.solve(batch.get(i), batch.get(j));
            self.contacts += usize::from(!contacts.is_empty());
            for hit in contacts {
                if hit.impulse != V::ZERO {
                    batch.get_mut(i).animal.push(hit.point, hit.impulse);
                    batch.get_mut(j).animal.push(hit.point, -hit.impulse);
                }
            }
        }
        self.tick += 1;
    }
}

/// A repeatable fox population for evaluating throughput. Individual body
/// plans and autonomous steering both derive from seed and stable ID.
pub fn herd(seed: u32, n: usize) -> Population {
    let mut scene = Population::new(seed as u64);
    let columns = (n as f64).sqrt().ceil() as usize;
    for id in 0..n {
        let rig = fox(individual_seed(seed as u64, id as u64));
        let at = V::new(
            (id % columns) as f64 * 1.45,
            rig.clearance,
            (id / columns) as f64 * 1.15,
        );
        scene
            .insert(id as u64, Animal::new(rig, at).unwrap())
            .unwrap();
    }
    scene
}

pub fn demo_rigs(seed: u32) -> Vec<Rig> {
    (0..5)
        .map(|i| fox(individual_seed(seed as u64, i)))
        .collect()
}
const WALL_X: std::ops::Range<i64> = 18..24;
const WALL_Y: std::ops::Range<i64> = 0..12;
const WALL_Z: std::ops::Range<i64> = -9..9;
/// Native solid cells in the third study, in the lab viewer's block format.
pub fn wall_blocks() -> Vec<[i64; 5]> {
    let mut cells = Vec::new();
    for x in WALL_X {
        for y in WALL_Y {
            for z in WALL_Z {
                cells.push([
                    x,
                    y,
                    z,
                    match y {
                        11 => 0xb7aca6,
                        4 | 8 => 0x716970,
                        _ => 0x887f83,
                    },
                    240,
                ]);
            }
        }
    }
    cells
}
pub fn demo(seed: u32, case: usize) -> Vec<Sample> {
    use crate::{Cell, Material, VoxelGrid};
    struct Sand(bool);
    impl Terrain for Sand {
        fn grid(&self) -> VoxelGrid {
            VoxelGrid::DEFAULT
        }
        fn may_block(&self, lo: V, hi: V) -> bool {
            let s = self.grid().size_m();
            lo.y <= 0.
                || (self.0
                    && lo.y <= WALL_Y.end as f64 * s
                    && lo.x <= WALL_X.end as f64 * s
                    && hi.x >= WALL_X.start as f64 * s
                    && lo.z <= WALL_Z.end as f64 * s
                    && hi.z >= WALL_Z.start as f64 * s)
        }
        fn material(&self, c: Cell) -> Material {
            if c.y < 0
                || (self.0
                    && WALL_X.contains(&c.x)
                    && WALL_Y.contains(&c.y)
                    && WALL_Z.contains(&c.z))
            {
                Material::Sand
            } else {
                Material::Air
            }
        }
    }
    let mut scene = Population::new(seed as u64);
    let start = if case == 2 {
        [
            (0., 0.),
            (-1.55, -0.94),
            (-1.55, 0.94),
            (-0.28, -1.89),
            (-0.28, 1.89),
        ]
    } else {
        [
            (1.5, 0.),
            (0., -0.72),
            (0., 0.72),
            (-1.45, -1.12),
            (-1.45, 1.12),
        ]
    };
    for (i, (rig, (x, z))) in demo_rigs(seed).into_iter().zip(start).enumerate() {
        let at = V::new(x, rig.clearance, z);
        scene
            .insert(i as u64, Animal::new(rig, at).unwrap())
            .unwrap();
        if case == 2 {
            scene.set_goal(i as u64, Some(V::new(3., 0., z))).unwrap();
        }
    }
    let count = if case == 2 { 240 } else { 150 };
    let mut frames = Vec::with_capacity(count);
    let mut scratch = Vec::new();
    for frame in 0..count {
        let threat = (case == 1 && (35..90).contains(&frame)).then_some(V::new(0.05, 0.35, 0.));
        scene.advance(&Sand(case == 2), threat, 8);
        let mut poses = vec![];
        let mut speed = 0.;
        let mut afraid = false;
        let mut avoiding = false;
        for (id, m) in scene.animals() {
            m.poses_into(&mut scratch);
            poses.extend_from_slice(&scratch);
            speed += m.velocity().length();
            afraid |= scene.behavior(id) == Some(Behavior::Flee);
            avoiding |= scene.behavior(id) == Some(Behavior::Avoid);
        }
        frames.push(Sample {
            poses,
            loads: vec![],
            speed: speed / scene.len() as f64,
            cue: if avoiding {
                "Avoiding wall"
            } else if case == 2 {
                "Heading to goal"
            } else if afraid {
                "Fleeing"
            } else {
                "Foraging"
            },
        });
    }
    frames
}
