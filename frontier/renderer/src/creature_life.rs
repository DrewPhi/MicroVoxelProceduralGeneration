//! One family per land territory. Commit at most one real construction
//! stroke per visit, even when the background clock advances by seconds.
//! A family owns only its social state. The terrain journal owns the den.
use super::*;
use frontier_creatures::{
    blueprint::Den,
    checkpoint::{take, Motion},
    dig::Excavator,
    population::ecology::{Activity, Role},
    territory::{Habitat, Key},
};
use glam::DQuat;

#[path = "creature_life_surface.rs"]
mod bed;

pub(super) fn surface(w: &World, foot: DVec3, soil: Material) -> Material {
    bed::classify(w, foot, soil)
}

const SECOND: u64 = 240;
const STROKE: u64 = SECOND / 6;
const BROOD: usize = 2;
const MAX_STROKES: u64 = 96;
const TAG: &[u8; 8] = b"FVFAM001";

#[derive(Default)]
pub(super) struct Family {
    age: u64,
    deferred: u64,
    next: u64,
    site: Option<Site>,
    cuts: u64,
    placed: u64,
    // Founder slot IDs. Each successful delivery appends one child to
    // the group. Never recycle the slot of a dead parent or sibling.
    lineage: Vec<[u8; 2]>,
    pending: Option<[u8; 2]>,
    due: u64,
}

struct Site {
    builder: u8,
    anchor: Cell,
    axis: u8,
    // Compact footprint in the builder's local cardinal coordinates.
    mask: u64,
    // Timeout for an unreachable site. Parts already built stay put.
    timeout: u64,
    building: bool,
}

fn cell(p: DVec3) -> Option<Cell> {
    voxel_grid().checked_cell(p.to_array())
}

fn traits(s: &Scene, i: usize) -> (Den, bool) {
    match s.actors[i].species {
        Species::Custom => s.profile.map_or((Den::None, false), |v| (v.den, v.breed)),
        Species::Meerkat => (Den::Burrow, true),
        Species::Spider => (Den::Nest, true),
        Species::Deer | Species::Fox => (Den::None, true),
        _ => (Den::None, false),
    }
}

impl Family {
    pub(super) fn defer_time(&mut self, ticks: u64) {
        self.deferred = self.deferred.saturating_add(ticks).min(u64::MAX / 2);
    }
    pub(super) fn delivery_due(&self, elapsed: u64) -> bool {
        self.pending.is_some()
            && self
                .age
                .saturating_add(self.deferred)
                .saturating_add(elapsed)
                >= self.due
    }
    pub(super) fn building(&self) -> bool {
        self.site.as_ref().is_some_and(|site| site.building)
    }
    pub(super) fn births(&self) -> usize {
        self.lineage.len()
    }
    pub(super) fn stats(&self) -> (usize, u64, u64) {
        (self.births(), self.cuts, self.placed)
    }

    pub(super) fn write(&self, out: &mut Vec<u8>) {
        if self.age == 0 && self.deferred == 0 {
            return;
        }
        out.extend(TAG);
        self.age.write_motion(out);
        self.deferred.write_motion(out);
        self.next.write_motion(out);
        self.cuts.write_motion(out);
        self.placed.write_motion(out);
        self.site.is_some().write_motion(out);
        if let Some(p) = &self.site {
            p.builder.write_motion(out);
            [p.anchor.x as u64, p.anchor.y as u64, p.anchor.z as u64].write_motion(out);
            p.axis.write_motion(out);
            p.mask.write_motion(out);
            p.timeout.write_motion(out);
            p.building.write_motion(out);
        }
        self.lineage.write_motion(out);
        self.pending.write_motion(out);
        self.due.write_motion(out);
    }

    pub(super) fn read(s: &Scene, src: &mut &[u8]) -> crate::Result<Self> {
        if src.is_empty() {
            return Ok(Self::default());
        }
        *src = src.strip_prefix(TAG).ok_or("unknown family record")?;
        let mut f = Self {
            age: take(src)?,
            deferred: take(src)?,
            next: take(src)?,
            cuts: take(src)?,
            placed: take(src)?,
            ..Default::default()
        };
        if !s.wild.enabled
            || s.actors.is_empty()
            || (f.age == 0 && f.deferred == 0)
            || f.deferred > u64::MAX / 2
            || f.age > u64::MAX / 2
            || f.next > f.age + 30 * SECOND
            || f.cuts > MAX_STROKES
            || f.placed > MAX_STROKES
            || s.actors
                .iter()
                .enumerate()
                .any(|(i, a)| a.owner != Owner::Walker(i as u64 + 1))
        {
            return Err("invalid family clock or membership".into());
        }
        if take(src)? {
            let builder = take(src)?;
            let [x, y, z] = take::<[u64; 3]>(src)?;
            let anchor = Cell {
                x: x as i64,
                y: y as i64,
                z: z as i64,
            };
            let site = Site {
                builder,
                anchor,
                axis: take(src)?,
                mask: take(src)?,
                timeout: take(src)?,
                building: take(src)?,
            };
            if builder == 0
                || usize::from(builder) > s.actors.len()
                || site.axis > 3
                || [x as i64, y as i64, z as i64]
                    .into_iter()
                    .any(|k| k.unsigned_abs() > i64::MAX as u64 - 8)
                || cell(center(anchor)) != Some(anchor)
                || site.timeout > f.age + 30 * SECOND
            {
                return Err("invalid den address".into());
            }
            let den = traits(s, usize::from(builder) - 1).0;
            let count = if den == Den::Nest { f.placed } else { f.cuts };
            if den == Den::None
                || site.mask >> capacity(den) != 0
                || u64::from(site.mask.count_ones()) > count
            {
                return Err("invalid den shape".into());
            }
            f.site = Some(site);
        }
        let n = take::<usize>(src)?;
        if n > BROOD || n >= s.actors.len() {
            return Err("invalid brood size".into());
        }
        let founders = s.actors.len() - n;
        let valid = |ids: [u8; 2]| {
            let [a, b] = ids.map(usize::from);
            a > 0
                && b > a
                && b <= founders
                && traits(s, a - 1).1
                && same_species(&s.actors[a - 1], &s.actors[b - 1])
        };
        for index in founders..s.actors.len() {
            let parents: [u8; 2] = take(src)?;
            if !valid(parents)
                || !same_species(&s.actors[usize::from(parents[0]) - 1], &s.actors[index])
            {
                return Err("invalid family lineage".into());
            }
            f.lineage.push(parents);
        }
        f.pending = take(src)?;
        f.due = take(src)?;
        if f.pending.is_some_and(|pair| !valid(pair) || n >= BROOD)
            || f.due > f.age + 180 * SECOND
            || f.site
                .as_ref()
                .is_some_and(|site| usize::from(site.builder) > founders)
        {
            return Err("invalid family state".into());
        }
        Ok(f)
    }
}

fn same_species(a: &Actor, b: &Actor) -> bool {
    a.species == b.species && a.definition == b.definition
}

/// Only the two changes of a transfer can be committed together. A rejected
/// parked group checkpoint drops this value without touching the world.
pub(super) enum Work {
    Idle,
    Excavate(Cell, Material),
    Transfer {
        source: Cell,
        dest: Cell,
        material: Material,
    },
}

impl Work {
    pub(super) fn commit(self, world: &mut World) -> Vec<Cell> {
        match self {
            Work::Excavate(c, m) if natural(world, c, m) => world.excavate_batch([c]),
            Work::Transfer {
                source,
                dest,
                material,
            } if natural(world, source, material) && nest_space(world, dest) => {
                world.set_batch([(source, Material::Air), (dest, material)]);
                vec![source, dest]
            }
            _ => vec![],
        }
    }
}

fn natural(w: &World, c: Cell, m: Material) -> bool {
    !w.has_cell_override(c) && w.material(c) == m
}
fn nest_space(w: &World, dest: Cell) -> bool {
    let under = offset(dest, -IVec3::Y);
    natural(w, dest, Material::Air)
        && !w.has_cell_override(under)
        && w.material(under).is_blocking()
}

fn ready(s: &Scene, w: &World, id: u8) -> bool {
    let a = &s.actors[usize::from(id) - 1];
    let id = u64::from(id);
    if a.damage.active()
        || a.damage.counts() != (0, 0)
        || a.caught
        || s.pack.swimming(id)
        || matches!(
            s.pack.behavior(id),
            Some(Behavior::Controlled | Behavior::Flee)
        )
        || matches!(
            s.pack.activity(id),
            Some(Activity::Flee | Activity::Chase | Activity::Stalk) | None
        )
    {
        return false;
    }
    let body = s.animal(id);
    if body.recovering() || (body.body().orientation * DVec3::Y).y <= 0.75 {
        return false;
    }
    if !body.feet().is_empty() {
        return body.feet().iter().any(|f| f.grounded && f.load > 0.);
    }
    // A crawling body has no foot load sensors. Require a settled
    // vertical velocity and a dry support within contact tolerance of
    // an actual trunk voxel. An airborne or swimming spine cannot breed.
    let pitch = body.rig().pitch;
    body.velocity().y.abs() < 0.2
        && body.rig().trunk.cells.iter().any(|v| {
            let p = body.body().point(v.center);
            w.floor(p, 0., pitch * 0.7).is_some_and(|y| {
                (p.y - y - pitch * 0.5).abs() <= 0.2 * pitch
                    && cell(p).is_some_and(|c| !w.contains_water(c))
            })
        })
}

fn capacity(den: Den) -> u32 {
    if den == Den::Nest {
        8
    } else {
        45
    }
}
fn face(axis: u8) -> IVec3 {
    [IVec3::X, IVec3::Z, -IVec3::X, -IVec3::Z][axis as usize]
}

impl Site {
    fn new(id: u8, a: &Animal, age: u64) -> Option<Self> {
        let forward = a.body().orientation * DVec3::X;
        let axis = (0..4u8).max_by(|&i, &j| {
            forward
                .dot(face(i).as_dvec3())
                .total_cmp(&forward.dot(face(j).as_dvec3()))
        })?;
        let lead = a
            .feet()
            .iter()
            .filter(|f| f.grounded && f.load > 0.)
            .max_by(|a, b| a.at.dot(forward).total_cmp(&b.at.dot(forward)))?;
        let anchor = offset(
            cell(lead.at + DVec3::Y * voxel_size() * 0.15)?,
            face(axis) * 2,
        );
        Some(Self {
            builder: id,
            anchor,
            axis,
            mask: 0,
            timeout: age + 18 * SECOND,
            building: false,
        })
    }
    fn point(&self, n: u32, den: Den) -> Cell {
        let u = face(self.axis);
        let v = face((self.axis + 1) % 4);
        if den == Den::Nest {
            let (x, z) = [
                (-1, 0),
                (0, 1),
                (1, 0),
                (0, -1),
                (-1, 1),
                (1, 1),
                (1, -1),
                (-1, -1),
            ][n as usize];
            offset(self.anchor, u * x + v * z)
        } else {
            // Clear an exposed bank before deepening the shallow floor.
            let x = (n % 5) as i32 - 1;
            let z = [0, 1, -1][(n / 5 % 3) as usize];
            let y = [0, -1, -2][(n / 15) as usize];
            offset(self.anchor, u * x + v * z + IVec3::Y * y)
        }
    }
    fn complete(&self, den: Den) -> bool {
        self.mask.count_ones() >= if den == Den::Nest { 6 } else { 12 }
    }
    fn inspect(&mut self, w: &World, den: Den) {
        let mut pending = self.mask;
        while pending != 0 {
            let n = pending.trailing_zeros();
            pending &= pending - 1;
            let c = self.point(n, den);
            let ok = if den == Den::Nest {
                matches!(w.material(c), Material::Leaf | Material::Flower)
                    && w.material(offset(c, -IVec3::Y)).is_blocking()
            } else {
                w.material(c) == Material::Air
            };
            if !ok {
                self.mask &= !(1 << n);
            }
        }
    }
}

// A plant can be gathered through the rest of its own nonblocking
// foliage, but a cliff, a constructed wall or a trunk obstructs the path.
fn clear(w: &World, from: DVec3, to: DVec3) -> bool {
    let ray = to - from;
    frontier_world::raycast_solid(w, from.to_array(), ray.to_array(), ray.length()).is_none()
}

fn foliage(w: &World, at: DVec3, excluded: &[Cell]) -> Option<(Cell, Material)> {
    let base = cell(at)?;
    // Centre first. Bound the search by the reach of a single paw.
    for y in [0, 1, 2] {
        for x in [0, 1, -1] {
            for z in [0, 1, -1] {
                let c = offset(base, IVec3::new(x, y, z));
                if excluded.contains(&c) || w.has_cell_override(c) {
                    continue;
                }
                let m = w.material(c);
                if matches!(m, Material::Leaf | Material::Flower) && clear(w, at, center(c)) {
                    return Some((c, m));
                }
            }
        }
    }
    None
}

impl Site {
    fn gather(&self, w: &World, a: &Animal, excluded: &[Cell]) -> Option<(u32, Work)> {
        // Both ends must be within reach of the same working paw. The
        // material doesn't exist twice even if a checkpoint is refused.
        let pitch = voxel_size();
        for paw in a.feet().iter().filter(|f| f.strength() > 0.) {
            let at = paw.at + DVec3::Y * pitch * 0.25;
            let target = (0..capacity(Den::Nest)).find_map(|i| {
                if self.mask & (1 << i) != 0 {
                    return None;
                }
                let dest = self.point(i, Den::Nest);
                (center(dest).distance(at) <= pitch * 5.
                    && !excluded.contains(&dest)
                    && nest_space(w, dest)
                    && clear(w, at, center(dest)))
                .then_some((i, dest))
            });
            if let Some((i, dest)) = target {
                if let Some((source, material)) = foliage(w, at, excluded) {
                    return Some((
                        i,
                        Work::Transfer {
                            source,
                            dest,
                            material,
                        },
                    ));
                }
            }
        }
        None
    }

    fn dig(&self, w: &World, a: &Animal, excluded: &[Cell]) -> Option<(u32, Work)> {
        let pitch = voxel_size();
        // One native clod per admitted stroke. The slower family clock
        // limits digging speed. Never bank work across changes of target.
        let mut dune = None;
        let tool = || Excavator::new(pitch * 5.5, 3. * pitch.powi(3) / TICK).ok();
        for n in 0..capacity(Den::Burrow) {
            if self.mask & (1 << n) != 0 {
                continue;
            }
            let c = self.point(n, Den::Burrow);
            if excluded.contains(&c)
                || w.has_cell_override(c)
                || a.feet()
                    .iter()
                    .any(|f| f.grounded && cell(f.at).is_some_and(|p| p.x == c.x && p.z == c.z))
            {
                continue;
            }
            let m = w.material(c);
            if !m.is_blocking() {
                continue;
            }
            // The procedural Earth source encodes its surface soil as
            // Stone. Restrict this exception to the top of the original
            // column. Excavator also rejects runways and authored terrain.
            let mut shovel = if m == Material::Stone {
                if !*dune.get_or_insert_with(|| {
                    a.feet().iter().any(|f| {
                        f.grounded
                            && surface(w, f.at - DVec3::Y * (pitch * 0.5), Material::Stone)
                                == Material::Sand
                    })
                }) {
                    continue;
                }
                tool()?.on_earth_dune(6)
            } else {
                tool()?
            };
            // The paw is only half a cell above ground. A ray to the
            // centre hits an intervening clod on a flat surface. Aim
            // just inside the upper face and still require a first hit.
            let aim = center(c) + DVec3::Y * (pitch * 0.48);
            for i in 0..a.feet().len() {
                if let Ok((target, m)) = shovel.stroke(w, a, i, aim) {
                    return Some((n, Work::Excavate(target, m)));
                }
            }
        }
        None
    }

    fn release(&mut self, s: &mut Scene) {
        if self.building {
            let _ = s.pack.set_goal(u64::from(self.builder), None);
            self.building = false;
        }
    }
}

fn child(
    s: &Scene,
    w: &World,
    seed: u64,
    first: u8,
    blocked: &dyn Fn(DVec3, f64) -> bool,
) -> Option<(Rig, Animal)> {
    let parent = &s.actors[usize::from(first) - 1];
    let individual = individual_seed(seed, s.actors.len() as u64 + 1);
    let rig = if let Some(text) = &parent.definition {
        blueprint::model(blueprint::Controller::Walk, text, individual).ok()?
    } else {
        blueprint::build(parent.species, individual).ok()?.0
    };
    let pose = s.animal(u64::from(first)).body();
    let reach = pair::Bounds::new(&rig).reach;
    let mut room = habitat::Clearance::default();
    // Search two small rings. Terrain, body overlap and visibility must
    // all agree at the instant of delivery, including in a parked scene.
    for n in 0..16 {
        let r = (reach + parent.bounds.reach + 0.12).max(0.7) + f64::from(n / 8) * 0.8;
        let theta = f64::from(individual) / f64::from(u32::MAX) * std::f64::consts::TAU
            + f64::from(n) * std::f64::consts::FRAC_PI_4;
        let p = pose.at + DVec3::new(theta.cos(), 0., theta.sin()) * r;
        let orientation = DQuat::from_rotation_y(-theta);
        let Some(a) = habitat::stance(w, &rig, p, orientation) else {
            continue;
        };
        let at = a.body().at;
        if (at.y - pose.at.y).abs() > 0.75
            || blocked(at, reach)
            || s.actors.iter().any(|other| {
                if let Some((lo, hi)) = other.damage.span() {
                    at.distance(at.clamp(lo, hi)) <= reach
                } else {
                    at.distance(s.marker_at(other)) <= reach + other.bounds.reach
                }
            })
            || !clear(w, pose.at, at)
        {
            continue;
        }
        if room.admit(w, &rig, &a.poses(), false).is_some() {
            return Some((rig, a));
        }
    }
    None
}

impl Family {
    fn supplied(&self, s: &Scene, w: &World, id: u8, excluded: &[Cell]) -> bool {
        let a = usize::from(id) - 1;
        let (den, breed) = traits(s, a);
        if !breed {
            return false;
        }
        let animal = s.animal(u64::from(id));
        if den != Den::None
            && !self.site.as_ref().is_some_and(|site| {
                site.complete(den)
                    && same_species(&s.actors[usize::from(site.builder) - 1], &s.actors[a])
                    && animal.body().at.distance(center(site.anchor)) <= 8.
            })
        {
            return false;
        }
        // A new grazer/hunter requires another actual feeding event.
        // Small foragers depend on the prepared den or immediate cover.
        match s.actors[a].role {
            Some(Role::Grazer) => s.wild.bites > self.births() as u64,
            Some(Role::Hunter) => s.wild.catches > self.births() as u64,
            Some(Role::Prey) if animal.feet().is_empty() => {
                foliage(w, animal.muzzle().unwrap_or(animal.body().at), excluded).is_some()
            }
            Some(Role::Prey) => {
                den != Den::None
                    || animal.feet().iter().any(|f| {
                        cell(f.at).is_some_and(|c| {
                            !excluded.contains(&c)
                                && !w.has_cell_override(c)
                                && matches!(w.material(c), Material::Leaf | Material::Flower)
                        })
                    })
            }
            None => false,
        }
    }

    fn pair_ready(&self, s: &Scene, w: &World, [a, b]: [u8; 2], excluded: &[Cell]) -> bool {
        if !same_species(&s.actors[usize::from(a) - 1], &s.actors[usize::from(b) - 1])
            || !ready(s, w, a)
            || !ready(s, w, b)
        {
            return false;
        }
        let [p, q] = [a, b].map(|id| s.animal(u64::from(id)).body().at);
        // IDs order the saved pair. Either parent can be the one with
        // access to cover, provided both are healthy and together.
        p.distance(q) <= 5.
            && (self.supplied(s, w, a, excluded) || self.supplied(s, w, b, excluded))
            && clear(w, p, q)
    }

    fn breed(
        &mut self,
        s: &mut Scene,
        w: &World,
        seed: u64,
        excluded: &[Cell],
        blocked: &dyn Fn(DVec3, f64) -> bool,
    ) {
        if self.births() >= BROOD
            || s.actors.len() >= MAX_WALKERS
            || self.age < self.due.max(20 * SECOND)
        {
            return;
        }
        let founders = (s.actors.len() - self.births()) as u8;
        let Some(parents) = self.pending else {
            for a in 1..founders {
                for b in a + 1..=founders {
                    if self.pair_ready(s, w, [a, b], excluded) {
                        self.pending = Some([a, b]);
                        let phase = individual_seed(seed ^ 0x6e657374, self.births() as u64);
                        self.due = self.age + SECOND * (45 + u64::from(phase % 16));
                        return;
                    }
                }
            }
            return;
        };
        if parents.iter().any(|&id| {
            let a = &s.actors[usize::from(id) - 1];
            a.caught || a.damage.active() || a.damage.counts() != (0, 0)
        }) {
            self.pending = None;
            return;
        }
        if !self.pair_ready(s, w, parents, excluded) {
            return;
        }
        let Some((rig, a)) = child(s, w, seed, parents[0], blocked) else {
            return;
        };
        let parent = &s.actors[usize::from(parents[0]) - 1];
        let species = parent.species;
        let definition = parent.definition.clone();
        let id = s.actors.len() as u64 + 1;
        let home = a.body().at;
        if s.pack.insert(id, a).is_err() {
            return;
        }
        s.bind(Owner::Walker(id), species, &rig, home, seed, s.presentation);
        let newborn = s.actors.last_mut().unwrap();
        newborn.definition = definition;
        wildlife::assign_actor(&mut s.pack, id, newborn, home);
        if s.presentation == Presentation::Visible {
            s.publish();
        }
        self.lineage.push(parents);
        self.pending = None;
        self.due = self.age + 60 * SECOND;
    }

    fn step(
        &mut self,
        s: &mut Scene,
        w: &World,
        seed: u64,
        excluded: &[Cell],
        blocked: &dyn Fn(DVec3, f64) -> bool,
    ) -> Work {
        self.next = self.age + SECOND;
        if s.orders.selected()
            || s.burrow.is_some()
            || s.disturbance.is_some_and(|(_, t)| t > s.ticks())
        {
            if let Some(site) = &mut self.site {
                site.release(s);
            }
            return Work::Idle;
        }
        if self.site.is_none() {
            let founders = s.actors.len() - self.births();
            let first = individual_seed(seed, self.age / SECOND) as usize % founders;
            self.site = (0..founders).find_map(|i| {
                let slot = (first + i) % founders;
                let id = slot as u8 + 1;
                match traits(s, slot).0 {
                    Den::None => return None,
                    Den::Nest if self.placed >= MAX_STROKES => return None,
                    Den::Burrow if self.cuts >= MAX_STROKES => return None,
                    _ => (),
                }
                if !ready(s, w, id) {
                    return None;
                }
                Site::new(id, s.animal(u64::from(id)), self.age)
            });
        }
        if let Some(site) = &mut self.site {
            let den = traits(s, usize::from(site.builder) - 1).0;
            site.inspect(w, den);
            if site.complete(den) {
                site.release(s);
            } else if self.age >= site.timeout
                || !ready(s, w, site.builder)
                || self.cuts >= MAX_STROKES
                || self.placed >= MAX_STROKES
            {
                site.release(s);
                self.site = None;
            } else {
                let id = u64::from(site.builder);
                let animal = s.animal(id);
                let at = animal.body().at;
                let result = match den {
                    Den::Burrow => site.dig(w, animal, excluded),
                    Den::Nest => site.gather(w, animal, excluded),
                    Den::None => None,
                };
                if let Some((n, work)) = result {
                    self.next = self.age + STROKE;
                    site.mask |= 1 << n;
                    match den {
                        Den::Nest => self.placed += 1,
                        _ => self.cuts += 1,
                    }
                    if !site.building {
                        site.building = s.pack.set_goal(id, Some(at)).is_ok();
                    }
                    if site.complete(den) {
                        site.release(s);
                    }
                    return work;
                }
                site.release(s);
                self.site = None;
            }
        }
        self.breed(s, w, seed, excluded, blocked);
        Work::Idle
    }
}

#[cfg(test)]
pub(super) fn advance(
    s: &mut Scene,
    key: Key,
    world: &World,
    elapsed: u64,
    excluded: &[Cell],
) -> Work {
    advance_avoiding(s, key, world, elapsed, excluded, &|_, _| false)
}

pub(super) fn advance_avoiding(
    s: &mut Scene,
    key: Key,
    world: &World,
    elapsed: u64,
    excluded: &[Cell],
    blocked: &dyn Fn(DVec3, f64) -> bool,
) -> Work {
    if elapsed == 0 || key.habitat != Habitat::Herd || !s.wild.enabled || s.actors.is_empty() {
        return Work::Idle;
    }
    let elapsed = elapsed.saturating_add(std::mem::take(&mut s.life.deferred));
    let seed = key.anchor(world.seed()).seed;
    if s.life.age == 0 {
        s.life.next = (4 + seed % 4) * SECOND;
    }
    s.life.age = s.life.age.saturating_add(elapsed).min(u64::MAX / 2);
    if s.life.age < s.life.next {
        return Work::Idle;
    }
    let mut f = std::mem::take(&mut s.life);
    // Schedule from the latest elapsed deadline, preserving fractional
    // frame overrun instead of adding it to every interval. A dormant
    // family may skip deadlines but still performs at most one stroke.
    let age = f.age;
    let interval = if f.building() { STROKE } else { SECOND };
    f.age -= (age - f.next) % interval;
    let work = f.step(s, world, seed, excluded, blocked);
    // If an overdue slow survey started a faster job, skip any stroke
    // deadlines that already elapsed before this visit.
    if f.next <= age {
        f.next = age + STROKE - (age - f.next) % STROKE;
    }
    f.age = age;
    s.life = f;
    work
}
#[cfg(test)]
#[path = "creature_life_tests.rs"]
mod tests;
