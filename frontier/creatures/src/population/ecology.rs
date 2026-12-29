//! Optional ecological roles for any legged rig. The host chooses the
//! roles, supplies the current native floor and plants, and owns edits
//! and deaths. Decisions run at the normal perception cadence, exclusively
//! from the pre-step neighbourhood. No camera or wall clock is involved.
use super::{
    flat, navigation, visible, Behavior, Drive, Member, Population, Terrain, RANGE, SENSE_PERIOD,
    TICK, V,
};
use crate::{individual_seed, Cell, Material};
use std::collections::VecDeque;
mod browse;

pub(super) const SIGHT: f64 = 8.;
const SOCIAL: f64 = 4.5;
const DT: f64 = TICK * SENSE_PERIOD as f64;
const fn ticks(seconds: f64) -> u64 {
    (seconds / TICK) as u64
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum Role {
    /// Herds and browses. Wary of hunters, too large for them to catch.
    #[default]
    Grazer,
    /// Social small animals vulnerable to hunters.
    Prey,
    /// Tracks small prey. After feeding, rests and then resumes patrol.
    Hunter,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum Activity {
    #[default]
    Roam,
    Herd,
    Graze,
    Flee,
    Stalk,
    Chase,
    Rest,
}

/// Actions to apply to the host world. Drain these before the next step
/// for immediate feedback. At most one outstanding action per initiator.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Event {
    /// A leaf or flower in reach of the muzzle. Recheck before editing.
    Bite { actor: u64, cell: Cell },
    /// A pursuing animal reached a visible target with its muzzle.
    Capture { hunter: u64, prey: u64 },
}
impl Event {
    pub(super) fn actor(self) -> u64 {
        match self {
            Self::Bite { actor, .. } => actor,
            Self::Capture { hunter, .. } => hunter,
        }
    }
    pub(super) fn involves(self, id: u64) -> bool {
        self.actor() == id || matches!(self, Self::Capture { prey, .. } if prey == id)
    }
}

impl Population {
    /// Advance time-based needs without synthesizing bite or kill events.
    /// Discard stale sightings and let the next perception sample recheck.
    pub fn elapse_unobserved(&mut self, elapsed: u64) {
        if elapsed == 0 {
            return;
        }
        self.scene.tick = self.scene.tick.saturating_add(elapsed).min(u64::MAX / 4);
        for m in &mut self.members {
            if let Some(mind) = m.mind.as_mut() {
                mind.hunger = (mind.hunger + elapsed as f64 * TICK / 21.).min(1.);
                if elapsed >= SENSE_PERIOD {
                    mind.foreign = None;
                    mind.leaf = None;
                    mind.quarry = None;
                    if self.scene.tick >= mind.until && self.scene.tick >= m.fleeing_until {
                        mind.activity = Activity::Roam;
                    }
                }
            }
        }
    }

    /// Enable ecological steering for an existing actor. Home is a soft
    /// horizontal range centre, in metres. Manual drives retain priority.
    pub fn set_ecology(&mut self, id: u64, role: Role, home: V) -> Result<(), &'static str> {
        if !home.is_finite() {
            return Err("invalid ecology home");
        }
        let i = self.index(id).map_err(|_| "unknown creature ID")?;
        let seed = individual_seed(self.scene.seed, id);
        let m = &mut self.members[i];
        m.mind = Some(Box::new(Mind {
            role,
            home,
            hunger: 0.53 + 0.46 * (seed as f64 / u32::MAX as f64),
            scan_after: self.scene.tick + u64::from(seed % 15) * SENSE_PERIOD,
            ..Mind::default()
        }));
        self.scene.events.retain(|event| !event.involves(id));
        Ok(())
    }

    /// Last autonomous decision. Check Behavior for a manual override
    /// or local detour imposed by the current terrain.
    pub fn activity(&self, id: u64) -> Option<Activity> {
        Some(self.members[self.index(id).ok()?].mind.as_ref()?.activity)
    }

    pub fn role(&self, id: u64) -> Option<Role> {
        Some(self.members[self.index(id).ok()?].mind.as_ref()?.role)
    }

    /// Report a visible neighbour from another territory. Queue only
    /// the most salient signal until the next perception tick. The host
    /// checks line of sight. IDs never cross population boundaries.
    pub fn notice(&mut self, id: u64, at: V, role: Role) -> bool {
        let Ok(i) = self.index(id) else { return false };
        let m = &mut self.members[i];
        let Some(mind) = &mut m.mind else {
            return false;
        };
        if m.manual.is_some() || !at.is_finite() {
            return false;
        }
        let p = m.animal.body().at;
        let priority = |kind: Role, q: V| {
            let d = p.distance_squared(q);
            let threat = kind == Role::Hunter && mind.role != Role::Hunter;
            let vigilant: f64 = if mind.role == Role::Prey { 2.5 } else { 3.5 };
            let level = if threat && d < vigilant * vigilant {
                3
            } else if mind.role == Role::Hunter && kind == Role::Prey && d < SIGHT * SIGHT {
                2
            } else if d < (3.1 * m.bounds.half.x).powi(2) {
                1
            } else {
                0
            };
            (level, -d)
        };
        let candidate = priority(role, at);
        if candidate.0 == 0
            || mind
                .foreign
                .is_some_and(|(r, q)| priority(r, q) >= candidate)
        {
            return false;
        }
        mind.foreign = Some((role, at));
        true
    }

    /// Split animals of the same role into separate social groups. The
    /// default is group zero. Hunters can see prey regardless of group.
    pub fn set_herd(&mut self, id: u64, group: u64) -> Result<(), &'static str> {
        let i = self.index(id).map_err(|_| "unknown creature ID")?;
        let mind = self.members[i].mind.as_mut().ok_or("no ecological role")?;
        mind.herd = group;
        Ok(())
    }

    /// Latch a brief sound such as a falling tree, even between sensor
    /// ticks. Radius in metres is the host's audible range, independent
    /// of line of sight. Distance controls the duration of flight.
    pub fn startle(&mut self, at: V, radius: f64) -> Result<(), &'static str> {
        if !at.is_finite() || !radius.is_finite() || radius <= 0. {
            return Err("invalid disturbance");
        }
        for m in &mut self.members {
            if m.mind.is_none() || m.manual.is_some() {
                continue;
            }
            let delta = m.animal.body().at - at;
            let intensity = 1. - delta.length() / radius;
            if intensity > 0. {
                let until = self.scene.tick + ticks(0.55 + 1.65 * intensity);
                if until > m.fleeing_until {
                    m.fleeing_until = until;
                    m.escape = flat(delta).try_normalize().unwrap_or(-V::X);
                }
            }
        }
        Ok(())
    }

    pub fn pop_event(&mut self) -> Option<Event> {
        self.scene.events.pop_front()
    }

    /// Transfer the oldest capture on its physics tick, while deferring
    /// vegetation edits until the host releases its terrain snapshot.
    /// All remaining events retain their order.
    pub fn pop_capture(&mut self) -> Option<(u64, u64)> {
        let events = &mut self.scene.events;
        let i = events
            .iter()
            .position(|e| matches!(e, Event::Capture { .. }))?;
        let Event::Capture { hunter, prey } = events.remove(i)? else {
            unreachable!("selected a capture")
        };
        Some((hunter, prey))
    }

    /// Resolve a cross-population pounce at the current physical poses. Only
    /// committed external pursuits are eligible. The host transfers the prey
    /// to its own articulated solver synchronously. Rejecting the handoff
    /// leaves the hunter hungry, without enqueuing a foreign ID or a reward.
    pub fn capture_neighbor(
        &mut self,
        other: &mut Population,
        hunter: u64,
        prey: u64,
        terrain: &impl Terrain,
        transfer: impl FnOnce(&mut Population, u64) -> bool,
    ) -> bool {
        let (Ok(i), Ok(j)) = (self.index(hunter), other.index(prey)) else {
            return false;
        };
        let (a, b) = (&self.members[i], &other.members[j]);
        if !a
            .mind
            .as_ref()
            .is_some_and(|m| m.chasing() && m.quarry.is_none())
            || self.scene.events.iter().any(|e| e.involves(hunter))
            || other.scene.events.iter().any(|e| e.involves(prey))
            || b.manual.is_some()
            || !can_pounce(a, b, self.scene.tick, terrain)
            || !transfer(other, prey)
        {
            return false;
        }
        fed(&mut self.members[i], self.scene.tick);
        true
    }
}

#[derive(Default)]
pub(super) struct Mind {
    pub(super) role: Role,
    pub(super) herd: u64,
    pub(super) home: V,
    pub(super) hunger: f64,
    pub(super) activity: Activity,
    pub(super) until: u64,
    pub(super) scan_after: u64,
    // A stalking or chasing hunter has a local ID only when pursuing a
    // member of this population. A foreign sighting is a position, never
    // an ID that could alias a local animal after restoring a checkpoint.
    pub(super) quarry: Option<u64>,
    pub(super) pitch: f64,
    pub(super) attention: f64,
    pub(super) glance: f64,
    pub(super) leaf: Option<Cell>,
    pub(super) foreign: Option<(Role, V)>,
}
impl Mind {
    pub(super) fn range(&self, other: &Self) -> f64 {
        match (self.role, other.role) {
            (Role::Hunter, Role::Prey) | (Role::Prey, Role::Hunter) => SIGHT,
            (a, b) if a == b && self.herd == other.herd => SOCIAL,
            (Role::Hunter, _) | (_, Role::Hunter) => 3.5,
            _ => RANGE,
        }
    }

    pub(super) fn chasing(&self) -> bool {
        self.activity == Activity::Chase
    }

    pub(super) fn look(&mut self, drive: &mut Drive, turn: f64) {
        let target = match self.activity {
            Activity::Graze if self.leaf.is_none() => 1.24,
            Activity::Stalk => 0.16,
            Activity::Chase => 0.53,
            Activity::Rest => -0.12,
            _ => 0.,
        };
        self.pitch += (target - self.pitch).clamp(-3. * TICK, 2.4 * TICK);
        // Scan independently of foot placement. The head leads a change
        // of course but centres on the muzzle during feeding and pursuit.
        let yaw = match self.activity {
            Activity::Rest => self.attention,
            Activity::Herd | Activity::Roam => 0.53 * self.attention + 0.38 * turn.clamp(-1., 1.),
            _ => 0.,
        };
        self.glance += (yaw - self.glance).clamp(-2.2 * TICK, 2.2 * TICK);
        let (down, forward) = self.pitch.sin_cos();
        drive.gaze = (super::Q::from_rotation_y(self.glance) * drive.gaze) * forward - V::Y * down;
    }

    pub(super) fn aim(&self, terrain: &impl Terrain) -> Option<V> {
        self.leaf
            .filter(|_| self.activity == Activity::Graze)
            .map(|c| browse::center(c, terrain))
    }
}

struct Track {
    id: Option<u64>,
    cost: f64,
    position: V,
    velocity: V,
}

/// Immutable snapshot for a single sensor pass. Alarms carry their
/// original absolute expiry, so one escape cannot echo forever.
#[derive(Default)]
pub(super) struct Observation {
    pub(super) social: V,
    pub(super) count: f64,
    pub(super) avoid: V,
    alarm: (u64, V),
    danger: Option<V>,
    quarry: Option<Track>,
}

impl Observation {
    pub(super) fn observe(&mut self, m: &Member, a: &Mind, other: &Member, b: &Mind, d: f64) {
        let p = m.animal.body().at;
        let q = other.animal.body().at;
        let away =
            flat(p - q)
                .try_normalize()
                .unwrap_or(if m.id < other.id { -V::Z } else { V::Z });
        if a.role == Role::Hunter && b.role == Role::Prey {
            // Retain a selected target until a substantially better one
            // appears. Equal scores choose the lower persistent ID.
            let cost = d * if a.quarry == Some(other.id) { 0.72 } else { 1. };
            if self
                .quarry
                .as_ref()
                .is_none_or(|t| (cost, Some(other.id)) < (t.cost, t.id))
            {
                self.quarry = Some(Track {
                    id: Some(other.id),
                    cost,
                    position: q,
                    velocity: flat(other.animal.velocity()),
                });
            }
            return;
        }
        let spacing = 1.55 * (m.bounds.half.x + other.bounds.half.x);
        self.avoid += away * (1. - d / spacing).max(0.) * 3.4;
        if a.role == b.role && a.herd == b.herd {
            // Local centering and velocity matching. Independent wander
            // drives the group even when every neighbour was stationary.
            self.social += 0.48 * flat(other.animal.velocity()) / other.cruise
                - away * (d - spacing).max(0.) * 0.44;
            self.count += 1.;
            if other.fleeing_until > self.alarm.0 {
                self.alarm = (other.fleeing_until, other.escape);
            }
        } else if b.role == Role::Hunter && a.role != Role::Hunter {
            let detect = if a.role == Role::Prey { 2.5 } else { 3.5 };
            if d < detect && self.danger.is_none_or(|old| d < p.distance(old)) {
                self.danger = Some(q);
            }
        }
    }
}

// A nose can cross an entire voxel between perception ticks. Resolve
// only committed pursuits at physics rate, using the very same rounded
// native cell surfaces as the walker contact model. Recheck live terrain
// at the instant of the catch, including edits since target acquisition.
pub(super) fn capture(
    tick: u64,
    batch: &mut super::Batch,
    terrain: &impl Terrain,
    events: &mut VecDeque<Event>,
) {
    let count = batch.groups.iter().map(|g| g.len()).sum::<usize>();
    for i in 0..count {
        let a = batch.get(i);
        let Some(prey) = a
            .mind
            .as_ref()
            .filter(|m| m.chasing())
            .and_then(|m| m.quarry)
        else {
            continue;
        };
        // The groups are sorted disjoint spans of the same ID space.
        let g = batch
            .groups
            .partition_point(|g| g.last().is_some_and(|m| m.id < prey));
        let Some(group) = batch.groups.get(g) else {
            continue;
        };
        let Ok(j) = group.binary_search_by_key(&prey, |m| m.id) else {
            continue;
        };
        let b = &group[j];
        let hunter = a.id;
        if !events
            .iter()
            .any(|e| e.involves(prey) || e.involves(hunter))
            && can_pounce(a, b, tick, terrain)
        {
            events.push_back(Event::Capture { hunter, prey });
            fed(batch.get_mut(i), tick);
        }
    }
}

fn can_pounce(a: &Member, b: &Member, tick: u64, terrain: &impl Terrain) -> bool {
    if a.manual.is_some()
        || a.goal.is_some()
        || a.animal.recovering()
        || tick < a.fleeing_until
        || a.mind
            .as_ref()
            .is_none_or(|m| m.role != Role::Hunter || m.hunger < 0.5)
        || b.mind.as_ref().is_none_or(|m| m.role != Role::Prey)
    {
        return false;
    }
    let Some(tip) = a.animal.muzzle() else {
        return false;
    };
    let pose = b.animal.body();
    let local = pose.orientation.inverse() * (tip - pose.at);
    let reach = 0.5 * (a.animal.rig().pitch + b.animal.rig().pitch);
    (local - b.bounds.at)
        .abs()
        .cmple(b.bounds.half + V::splat(0.5 * a.animal.rig().pitch))
        .all()
        && b.animal.rig().trunk.cells.iter().any(|v| {
            v.center.distance_squared(local) <= reach * reach
                && visible(terrain, tip, pose.point(v.center))
        })
        && visible(terrain, a.animal.body().at, tip)
        && visible(terrain, tip, pose.at)
}

fn fed(m: &mut Member, tick: u64) {
    let mind = m.mind.as_mut().unwrap();
    mind.hunger = 0.;
    mind.activity = Activity::Rest;
    mind.quarry = None;
    mind.foreign = None;
    mind.until = tick + ticks(2.);
    hold(m);
}

/// Sample a native plant on the same local support layer as the feet.
/// No global heightmap. Bare turf permits browsing but never excavates
/// a load-bearing grass block. Re-probe at the solved muzzle on contact.
fn pasture(m: &Member, terrain: &impl Terrain, bite: bool) -> Option<(Cell, bool)> {
    let body = m.animal.body();
    let rig = m.animal.rig();
    let tip = if bite {
        let mouth = m.animal.muzzle()?;
        // A wall may have been built between the torso and the patch
        // since the original survey.
        if !visible(terrain, body.at, mouth) {
            return None;
        }
        mouth
    } else {
        body.point(V::X * (m.bounds.at.x + 1.25 * m.bounds.half.x))
    };
    let pitch = terrain.grid().size_m();
    // Once the neck is down the forelegs are flexed. Follow the feet
    // instead of subtracting standing clearance from the crouched torso.
    let (feet, n) = m
        .animal
        .feet()
        .iter()
        .filter(|f| f.grounded)
        .fold((0., 0.), |(sum, n), f| {
            (sum + f.at.y - 0.5 * rig.pitch, n + 1.)
        });
    let y = if n > 0. {
        feet / n
    } else {
        body.at.y - rig.clearance
    };
    let floor = terrain.floor(tip.with_y(y), rig.lift, rig.lift)?;
    let base = terrain
        .grid()
        .checked_cell(tip.with_y(floor + 0.5 * pitch).to_array())?;
    let centre =
        |cell: Cell| (V::new(cell.x as f64, cell.y as f64, cell.z as f64) + V::splat(0.5)) * pitch;
    let visible_from = if bite { tip } else { body.at };
    // Seeing accessible turf suffices to lower the head. Only inspect
    // detailed flora on other ground or at the instant of the bite.
    let turf = Cell {
        y: base.y.checked_sub(1)?,
        ..base
    };
    let grass = terrain.material(turf) == Material::Grass;
    if !bite
        && grass
        && terrain.material(base) != Material::Water
        && visible(terrain, body.at, centre(base))
    {
        return Some((base, false));
    }
    let mut open = false;
    // The initial survey uses one column. Only at contact can nearby
    // stems enter the mouth. Visit the highest reachable cell first.
    let columns = [(0, 0), (1, 0), (-1, 0), (0, 1), (0, -1)];
    let reach = 1.65 * rig.pitch + 0.5 * pitch;
    for dy in (0..=4).rev() {
        for &(dx, dz) in &columns[..if bite { columns.len() } else { 1 }] {
            let cell = Cell {
                x: base.x.checked_add(dx)?,
                y: base.y.checked_add(dy)?,
                z: base.z.checked_add(dz)?,
            };
            let point = centre(cell);
            if bite && tip.distance_squared(point) > reach * reach {
                continue;
            }
            let material = terrain.forage(cell);
            if cell == base {
                open = material == Material::Air;
            }
            if matches!(material, Material::Leaf | Material::Flower)
                && visible(terrain, visible_from, point)
            {
                return Some((cell, true));
            }
        }
    }
    (grass && open && visible(terrain, visible_from, centre(base))).then_some((base, false))
}

fn hold(m: &mut Member) {
    m.destination = super::Q::from_rotation_y(m.drive.heading) * V::X;
    m.behavior = Behavior::Forage;
    m.pass_side = None;
    m.pace = 0.;
}

fn eat(
    m: &mut Member,
    events: &mut VecDeque<Event>,
    cell: Cell,
    plant: bool,
    tick: u64,
    noise: f64,
) {
    let mind = m.mind.as_mut().unwrap();
    let taken = plant
        && events
            .iter()
            .any(|e| e.actor() == m.id || matches!(*e, Event::Bite { cell: c, .. } if c == cell));
    if plant && !taken {
        events.push_back(Event::Bite { actor: m.id, cell });
    }
    mind.leaf = None;
    mind.activity = Activity::Rest;
    mind.until = tick + ticks(0.4 + 0.4 * noise);
    if !taken {
        mind.hunger = (mind.hunger - 0.46).max(0.);
        mind.scan_after = tick + ticks(2. + 2. * noise);
    }
}

pub(super) fn steer(
    m: &mut Member,
    terrain: &impl Terrain,
    threat: Option<V>,
    obs: &Observation,
    seed: u64,
    tick: u64,
    events: &mut VecDeque<Event>,
) {
    let p = m.animal.body().at;
    let external = m.mind.as_mut().unwrap().foreign.take();
    let role = m.mind.as_ref().unwrap().role;
    let foreign_threat = external
        .filter(|(other, _)| *other == Role::Hunter && role != Role::Hunter)
        .map(|(_, q)| q);
    let danger = threat
        .filter(|&q| p.distance(q) < RANGE && visible(terrain, p, q))
        .or_else(|| {
            obs.danger
                .into_iter()
                .chain(foreign_threat)
                .min_by(|a, b| p.distance_squared(*a).total_cmp(&p.distance_squared(*b)))
        });
    if let Some(q) = danger {
        m.escape = flat(p - q).try_normalize().unwrap_or(-V::X);
        m.fleeing_until = m.fleeing_until.max(tick + ticks(1.3));
    } else if obs.alarm.0 > m.fleeing_until {
        (m.fleeing_until, m.escape) = obs.alarm;
    }
    let mind = m.mind.as_mut().unwrap();
    mind.hunger = (mind.hunger + DT / 21.).min(1.);
    // Stagger idle scans by stable ID. Local movement biases the glance
    // without assigning a leader or introducing an animation clock.
    let phase = u64::from(individual_seed(seed ^ 0x6c6f6f6b, m.id));
    let scan = individual_seed(seed ^ ((tick + phase) / ticks(1.8)), m.id);
    let side = V::Y.cross(m.animal.body().orientation * V::X);
    mind.attention = 0.95 * (f64::from(scan) / f64::from(u32::MAX) - 0.5)
        + 0.22 * side.dot(obs.social).clamp(-1., 1.);
    if tick < m.fleeing_until {
        mind.activity = Activity::Flee;
        mind.leaf = None;
        mind.quarry = None;
        let direction = (m.escape + 0.26 * obs.avoid)
            .try_normalize()
            .unwrap_or(m.escape);
        navigation::steer(m, terrain, direction, Behavior::Flee, 1.4 * m.cruise);
        return;
    }
    if m.goal.is_some() {
        mind.activity = Activity::Roam;
        mind.leaf = None;
        mind.quarry = None;
        navigation::steer(m, terrain, V::X, Behavior::Seek, m.cruise);
        return;
    }
    let noise = individual_seed(seed ^ (tick / SENSE_PERIOD), m.id) as f64 / u32::MAX as f64;
    let home = flat(mind.home - p);
    let distance = home.length();
    if mind.activity == Activity::Rest && tick < mind.until {
        hold(m);
        return;
    }
    if mind.role == Role::Hunter && mind.hunger >= 0.5 && distance < 12. {
        let foreign = external.and_then(|(kind, position)| {
            (kind == Role::Prey).then(|| Track {
                id: None,
                position,
                velocity: V::ZERO,
                cost: p.distance(position),
            })
        });
        let target = obs
            .quarry
            .as_ref()
            .into_iter()
            .chain(foreign.as_ref())
            .min_by(|a, b| a.cost.total_cmp(&b.cost));
        if let Some(t) = target {
            let delta = flat(t.position - p);
            let chasing = mind.chasing() && mind.quarry == t.id;
            mind.quarry = t.id;
            let sprint = delta.length() < if chasing { 5. } else { 3.2 };
            mind.activity = if sprint {
                Activity::Chase
            } else {
                Activity::Stalk
            };
            let pace = if sprint { 1.72 } else { 0.88 };
            let lead = t.velocity * (delta.length() / (m.cruise * pace)).min(0.55);
            let direction = (delta + lead).try_normalize().unwrap_or(V::X);
            navigation::steer(m, terrain, direction, Behavior::Seek, pace * m.cruise);
            return;
        }
    }
    mind.quarry = None;
    let grazing = mind.activity == Activity::Graze;
    let leaf = mind.leaf.take();
    if mind.role == Role::Grazer
        && distance < 6.
        && (mind.hunger > 0.42 || leaf.is_some())
        && (m.animal.body().orientation * V::Y).y > 0.82
        && !m.animal.recovering()
        && !m.paddle.as_ref().is_some_and(|p| p.swimming())
        && (grazing || tick >= mind.scan_after)
    {
        if let Some(cell) = leaf {
            let until = if grazing {
                mind.until
            } else {
                tick + ticks(1.2)
            };
            if browse::accessible(m, terrain, cell) {
                // Allow time for a stable stance and head extension.
                if grazing && tick + ticks(0.85) > until && browse::touching(m, terrain, cell) {
                    eat(m, events, cell, true, tick, noise);
                    hold(m);
                    return;
                }
                if tick < until {
                    let mind = m.mind.as_mut().unwrap();
                    mind.activity = Activity::Graze;
                    mind.leaf = Some(cell);
                    mind.until = until;
                    hold(m);
                    return;
                }
            }
            // A removed, occluded or unreachable leaf gives no nutrition.
            m.mind.as_mut().unwrap().scan_after = tick + ticks(0.5);
        } else {
            let waiting = grazing && tick < mind.until;
            let scan = tick >= mind.scan_after;
            let food = if waiting {
                None
            } else {
                pasture(m, terrain, grazing)
            };
            // On grass defer the tree survey for one sensor interval
            // while the animal brakes. On bare rock try the canopy now.
            if scan && (waiting || !grazing && food.is_none()) {
                let target = browse::survey(m, terrain, noise);
                let mind = m.mind.as_mut().unwrap();
                mind.scan_after = mind.until;
                if let Some(cell) = target {
                    mind.activity = Activity::Graze;
                    mind.leaf = Some(cell);
                    mind.until = tick + ticks(1.2);
                    hold(m);
                    return;
                }
            }
            if waiting {
                hold(m);
                return;
            }
            let mind = m.mind.as_mut().unwrap();
            mind.scan_after = tick + ticks(0.5);
            if let Some((cell, plant)) = food {
                if !grazing {
                    mind.activity = Activity::Graze;
                    mind.until = tick + ticks(0.85 + 0.5 * noise);
                    mind.scan_after = tick + SENSE_PERIOD;
                } else {
                    eat(m, events, cell, plant, tick, noise);
                }
                hold(m);
                return;
            }
        }
    }

    let mind = m.mind.as_mut().unwrap();
    let epoch = (tick + 13 * (m.id % 83)) / ticks(6.);
    let angle =
        individual_seed(seed ^ epoch, m.id) as f64 / u32::MAX as f64 * std::f64::consts::TAU;
    let wander = V::new(angle.cos(), 0., angle.sin());
    let foreign_avoid = external.map_or(V::ZERO, |(_, q)| {
        let away = flat(p - q);
        away.normalize_or_zero() * (1. - away.length() / (3.1 * m.bounds.half.x)).max(0.) * 3.4
    });
    let return_home = home.normalize_or_zero() * (0.55 * (distance - 3.).max(0.)).min(2.8);
    let direction = (wander * 0.68
        + return_home
        + obs.social / obs.count.max(1.).sqrt()
        + obs.avoid
        + foreign_avoid)
        .try_normalize()
        .unwrap_or(wander);
    let group = obs.count > 0.;
    mind.activity = if group {
        Activity::Herd
    } else {
        Activity::Roam
    };
    let behavior = if group {
        Behavior::Follow
    } else {
        Behavior::Forage
    };
    let pace = if distance > 5. {
        1.
    } else {
        0.69 + noise * 0.11
    };
    navigation::steer(m, terrain, direction, behavior, pace * m.cruise);
}

#[cfg(test)]
mod tests;
