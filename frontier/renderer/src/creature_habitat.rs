//! Resolve a horizontal territory proposal against the actual Earth volume.
//! A failed placement leaves the entire territory vacant. No camera inputs
//! influence the roster, native body coordinates, or identity of a member.
use super::*;
use frontier_creatures::{
    flock::{self, Flock, School},
    territory::{nearby, Anchor, Habitat},
    Pose as Segment,
};
use glam::DQuat;

fn cell(at: DVec3) -> Option<Cell> {
    voxel_grid().checked_cell(at.to_array())
}

// Validate the rounded native contact cells at the actual solved poses. A
// centre-only check can start a tilted foot through the face of a ledge.
// Test a native address only once per rig, including neighbouring segments.
#[derive(Default)]
pub(super) struct Clearance {
    occupied: HashSet<Cell>,
    cells: Vec<Cell>,
}
impl Clearance {
    pub(super) fn admit(
        &mut self,
        world: &World,
        rig: &Rig,
        poses: &[Segment],
        wet: bool,
    ) -> Option<()> {
        self.cells.clear();
        let radius = rig.pitch * 0.5;
        let extent = DVec3::splat(radius);
        let half_cell = DVec3::splat(voxel_size() * 0.5);
        let mut low = DVec3::splat(f64::INFINITY);
        let mut high = -low;
        for (part, pose) in rig.parts().zip(poses) {
            for v in &part.cells {
                let p = pose.point(v.center);
                low = low.min(p);
                high = high.max(p);
                let a = cell(p - extent)?;
                let b = cell(p + extent)?;
                for x in a.x..=b.x {
                    for y in a.y..=b.y {
                        for z in a.z..=b.z {
                            let c = Cell { x, y, z };
                            let delta = (p - DVec3::from_array(c.center_m())).abs() - half_cell;
                            if delta.max(DVec3::ZERO).length_squared() < radius * radius {
                                self.cells.push(c);
                            }
                        }
                    }
                }
            }
        }
        self.cells.sort_unstable();
        self.cells.dedup();
        let dry = !wet && water::dry_box(world, None, low - extent, high + extent);
        if self.cells.iter().any(|&c| {
            if self.occupied.contains(&c) {
                return true;
            }
            if dry {
                return world.blocking_material(c).is_blocking();
            }
            let m = world.material(c);
            m.is_blocking() || (m == Material::Water) != wet
        }) {
            return None;
        }
        self.occupied.extend(&self.cells);
        Some(())
    }
}

fn ground(world: &World, p: DVec3) -> Option<(DVec3, Material)> {
    let c = cell(p)?;
    let hint = world.column(c.x, c.z).ground_height_m();
    let s = voxel_size();
    let foot = p.with_y(world.floor(p.with_y(hint), 3. * s, 4. * s)?);
    let m = world.material(cell(foot - DVec3::Y * (0.5 * s))?);
    if matches!(m, Material::Wood | Material::Ice)
        || world.contains_water(cell(foot + DVec3::Y * (0.5 * s))?)
    {
        return None;
    }
    Some((foot, m))
}

fn habitat_at(world: &World, a: Anchor) -> Option<(Material, bool)> {
    let (foot, soil) = ground(world, a.at)?;
    let soil = life::surface(world, foot, soil);
    // Highlands stone also underlies grasslands. Sample real understorey
    // before assigning the territory. Player constructions supply no food.
    let browse = soil == Material::Grass
        || [(0, 0), (3, 1), (-2, 3), (-3, -2), (2, -3)]
            .into_iter()
            .any(|(x, z)| {
                let q = foot + DVec3::new(x as f64, 0.5, z as f64) * voxel_size();
                cell(q).is_some_and(|c| {
                    matches!(
                        wildlife::forage(world, c),
                        Material::Leaf | Material::Flower
                    )
                })
            });
    Some((soil, browse))
}
fn roster(world: &World, a: Anchor) -> Option<(Species, Species)> {
    use Species::*;
    let (soil, browse) = habitat_at(world, a)?;
    let roll = (a.seed >> 32) % 10;
    Some(match (browse, soil, roll) {
        (true, _, 0..=7) => (Deer, Deer),
        (_, Material::Snow, _) => (Fox, Fox),
        (_, Material::Sand, 0..=2) => (Meerkat, Meerkat),
        (_, Material::Sand, _) => (Fox, Meerkat),
        (_, _, 0..=2) => (Spider, Spider),
        (_, _, 3) => (Fox, Spider),
        _ => (Fox, Meerkat),
    })
}

pub(super) fn stance(world: &World, rig: &Rig, p: DVec3, orientation: DQuat) -> Option<Animal> {
    let (foot, _) = ground(world, p)?;
    let s = rig.pitch;
    let (mut lo, mut hi) = (foot.y, foot.y);
    for leg in &rig.limbs {
        let paw = (foot + orientation * leg.rest).with_y(foot.y);
        let y = world.floor(paw, 4. * s, 4. * s)?;
        if world.contains_water(cell(paw.with_y(y + 0.5 * s))?) {
            return None;
        }
        lo = lo.min(y);
        hi = hi.max(y);
    }
    if hi - lo > (3. * s).min(rig.lift) {
        return None;
    }
    Animal::with_pose(
        rig.clone(),
        Segment {
            at: foot.with_y(hi + rig.clearance + 0.1 * s),
            orientation,
        },
    )
    .ok()
}

fn herd(
    world: &World,
    a: Anchor,
    custom: Option<&species::Definition>,
) -> Option<Vec<(Species, Animal)>> {
    let (first, others) = if custom.is_some() {
        (Species::Custom, Species::Custom)
    } else {
        roster(world, a)?
    };
    let mut room = Clearance::default();
    let mut animals = Vec::with_capacity(a.count);
    for i in 0..a.count {
        let species = if i == 0 { first } else { others };
        let key = individual_seed(a.seed, i as u64 + 1);
        let rig = if let Some(d) = custom {
            d.model.build(key, voxel_size()).ok()?
        } else {
            blueprint::build(species, key).ok()?.0
        };
        let (x, z) = if first != others {
            [(-2., 0.), (1.4, -0.45), (2., 0.85), (2.6, -1.5), (3.4, 0.3)][i]
        } else {
            [
                (0., 0.),
                (-2.1, -0.75),
                (1.9, -1.),
                (0.6, 1.8),
                (-1.6, 1.65),
                (2.7, 1.45),
                (-3.3, 0.85),
                (0.2, -2.75),
            ][i]
        };
        let scale = if matches!(species, Species::Spider | Species::Meerkat) && first == others {
            0.7
        } else {
            1.
        };
        let base = a.at + DQuat::from_rotation_y(a.heading) * DVec3::new(x, 0., z) * scale;
        let yaw = a.heading
            + (individual_seed(a.seed ^ 0x796177, i as u64) as f64 / u32::MAX as f64 - 0.5) * 0.55;
        let orientation = DQuat::from_rotation_y(yaw);
        let animal = (0..6).find_map(|trial| {
            let yaw = a.heading + trial as f64 * 2.399963229728653;
            let p = base + DVec3::new(yaw.cos(), 0., yaw.sin()) * (0.38 * trial as f64);
            let member = stance(world, &rig, p, orientation)?;
            room.admit(world, &rig, &member.poses(), false)?;
            Some(member)
        })?;
        animals.push((species, animal));
    }
    Some(animals)
}

fn flight(world: &World, a: Anchor, custom: Option<&species::Definition>) -> Option<Flock> {
    let seed = a.seed ^ wildlife::SKY;
    let mut crest = f64::NEG_INFINITY;
    for i in 0..a.count {
        let c = cell(flock::spawn(seed, i, a.at, a.heading, false))?;
        crest = crest.max(world.column(c.x, c.z).height_m());
    }
    [4.5, 10., 18.].into_iter().find_map(|rise| {
        let at = a.at.with_y(crest + rise);
        let flock = if let Some(d) = custom {
            d.flight(seed, at, a.heading).ok()?
        } else {
            Flock::new(seed, a.count, at, a.heading)
        };
        let mut room = Clearance::default();
        for bird in &flock.birds {
            room.admit(world, bird.rig(), &bird.poses(), false)?;
        }
        Some(flock)
    })
}

fn school(world: &World, a: Anchor, custom: Option<&species::Definition>) -> Option<School> {
    let c = cell(a.at)?;
    let surface = world
        .highlands_watershed
        .as_ref()
        .and_then(|basin| basin.water_span(c.x, c.z))
        .map(|[_, top]| (top + 1) as f64 * voxel_size())
        .unwrap_or_else(|| world.column(c.x, c.z).height_m());
    [1.35, 0.74].into_iter().find_map(|depth| {
        let at = a.at.with_y(surface - depth);
        if !world.contains_water(cell(at)?) {
            return None;
        }
        let seed = a.seed ^ wildlife::LAKE;
        // A custom swimmer can be longer than the stock separation.
        // Only start a school when every posed cell fits at the same time.
        let spacings: &[f64] = if custom.is_some() {
            &[1., 1.4, 1.9, 2.5]
        } else {
            &[1.]
        };
        spacings.iter().find_map(|&spacing| {
            let group = if let Some(d) = custom {
                d.school(seed, at, a.heading, spacing).ok()?
            } else {
                School::new(seed, a.count, at, a.heading)
            };
            let mut room = Clearance::default();
            for fish in &group.fish {
                room.admit(world, fish.rig(), &fish.poses(), true)?;
            }
            Some(group)
        })
    })
}

#[cfg(test)]
pub(super) fn populate(world: &World, a: Anchor) -> Option<Box<Scene>> {
    populate_with(world, a, None)
}

// Reserve one in three territories for the native roster. An imported
// hunter can encounter prey, and unfit soils keep their original species.
fn eligible(world: &World, a: Anchor, d: &species::Definition) -> bool {
    a.key.habitat == d.habitat()
        && a.seed % 3 != 0
        && (a.key.habitat != Habitat::Herd
            || habitat_at(world, a).is_some_and(|(soil, green)| d.accepts(soil, green)))
}
pub(super) fn populate_with(
    world: &World,
    mut a: Anchor,
    custom: Option<&species::Definition>,
) -> Option<Box<Scene>> {
    if a != a.key.anchor(world.seed()) {
        return None;
    }
    let mut s = Box::new(Scene::seeded(a.seed));
    let custom = custom.filter(|d| eligible(world, a, d));
    s.profile = custom.map(|d| d.spec);
    if let Some(d) = custom {
        a.count = d.spec.group;
    }
    s.wild.enabled = true;
    match a.key.habitat {
        Habitat::Herd => {
            for (slot, (species, animal)) in herd(world, a, custom)?.into_iter().enumerate() {
                let id = slot as u64 + 1;
                let home = animal.body().at;
                s.register(Owner::Walker(id), species, animal.rig(), home, a.seed);
                s.pack.insert(id, animal).ok()?;
                wildlife::assign_actor(&mut s.pack, id, &s.actors[slot], home);
            }
        }
        Habitat::Flock => {
            let flock = flight(world, a, custom)?;
            for (i, b) in flock.birds.iter().enumerate() {
                s.register(
                    Owner::Flock(i),
                    Species::Conure,
                    b.rig(),
                    b.body().at,
                    a.seed,
                );
            }
            s.wild.flock = Some(flock);
        }
        Habitat::School => {
            let group = school(world, a, custom)?;
            for (i, f) in group.fish.iter().enumerate() {
                s.register(Owner::School(i), Species::Koi, f.rig(), f.body().at, a.seed);
            }
            s.wild.school = Some(group);
        }
    }
    if let Some(d) = custom {
        for actor in &mut s.actors {
            actor.definition = Some(d.text.clone());
        }
    }
    s.publish();
    Some(s)
}

struct Subject {
    body: DVec3,
    crown: DVec3,
    centre: DVec3,
    half: DVec3,
}
impl Subject {
    fn new(rig: &Rig, poses: &[Segment]) -> Self {
        let mut lo = DVec3::splat(f64::INFINITY);
        let mut hi = -lo;
        for (part, pose) in rig.parts().zip(poses) {
            for b in &part.cells {
                let p = pose.point(b.center);
                lo = lo.min(p);
                hi = hi.max(p);
            }
        }
        Self {
            body: poses[0].at,
            crown: rig
                .trunk
                .cells
                .iter()
                .map(|v| poses[0].point(v.center))
                .max_by(|a, b| a.y.total_cmp(&b.y))
                .unwrap_or(poses[0].at),
            centre: (lo + hi) * 0.5,
            half: (hi - lo) * 0.5 + DVec3::splat(0.87 * rig.pitch),
        }
    }
}

// Minimum eye distance along this direction such that every occupied
// box is inside the 60° lens, leaving a border. For the right image edge,
// dot(p, right) <= tan(half_angle) * (distance + dot(p, forward)).
fn range(targets: &[Subject], aim: DVec3, forward: DVec3) -> f64 {
    let right = forward.cross(DVec3::Y).normalize();
    let up = right.cross(forward);
    [right / 0.7, -right / 0.7, up / 0.43, -up / 0.43]
        .into_iter()
        .map(|side| {
            let axis = side - forward;
            targets
                .iter()
                .map(|t| (t.centre - aim).dot(axis) + t.half.dot(axis.abs()))
                .fold(0., f64::max)
        })
        .fold(3.25, f64::max)
}

fn view(
    world: &World,
    targets: &[Subject],
    heading: f64,
    airborne: bool,
) -> Option<(DVec3, DVec3)> {
    let centre = targets.iter().map(|t| t.centre).sum::<DVec3>() / targets.len() as f64;
    let along = DVec3::new(heading.cos(), 0., -heading.sin());
    let side = along.cross(DVec3::Y);
    let aim = centre + along * if airborne { 1.35 } else { 0.1 };
    let small = targets.iter().all(|t| t.half.y < 0.55);
    let rise = if small && !airborne { 0.52 } else { 0.3 };
    for (forward, lateral) in [
        (0.32_f64, 1.),
        (0.32, -1.),
        (-0.58, 1.),
        (-0.58, -1.),
        (-1., 0.12),
    ] {
        let end = if airborne { -forward.abs() } else { forward };
        let dir = -(along * end + side * lateral + DVec3::Y * rise).normalize();
        let distance = range(targets, aim, dir);
        let mut eye = aim - dir * distance;
        let c = cell(eye)?;
        let roof = world.column(c.x, c.z).height_m();
        eye.y = eye.y.max(roof + 1.9);
        if eye.y - centre.y > distance
            || world.material(cell(eye)?) != Material::Air
            || eye.distance(aim) + 0.01 < range(targets, aim, (aim - eye).normalize())
        {
            continue;
        }
        let visible = targets
            .iter()
            .filter(|t| {
                let delta = t.body - eye;
                frontier_world::raycast(world, eye.to_array(), delta.to_array(), delta.length())
                    .is_none()
            })
            .count();
        if visible >= targets.len().div_ceil(2)
            && !crate::walking::aabb_blocked(eye.to_array(), |c| world.blocking_material(c))
        {
            return Some((eye, aim));
        }
    }
    None
}

// Understory may hide the entire group at eye level. Only use the
// fallback if we can see an actual posed trunk cell from clear air.
fn close_view(world: &World, targets: &[Subject], heading: f64) -> Option<(DVec3, DVec3)> {
    for t in targets {
        let aim = t.crown;
        for i in 0..6 {
            let lateral =
                DQuat::from_rotation_y(heading + i as f64 * std::f64::consts::FRAC_PI_3) * DVec3::X;
            let dir = (lateral - DVec3::Y * 1.4).normalize();
            let distance = range(std::slice::from_ref(t), aim, dir).max(3.4);
            let eye = aim - dir * distance;
            if world.material(cell(eye)?) == Material::Air
                && frontier_world::raycast(world, eye.to_array(), dir.to_array(), distance)
                    .is_none()
                && !crate::walking::aabb_blocked(eye.to_array(), |c| world.blocking_material(c))
            {
                return Some((eye, aim));
            }
        }
    }
    None
}

fn custom_view(world: &World, focus: DVec3, d: &species::Definition) -> Option<(DVec3, DVec3)> {
    let mut close = None;
    // A whole valley can be taller than a small animal. Try the nearest
    // basin first, then look farther for a natural gap. This only selects
    // the initial camera, never the residency radius or the home territory.
    let land = d.habitat() == Habitat::Herd;
    let radius = if land { 1800. } else { 720. };
    for (i, mut a) in nearby(world.seed(), focus, radius)
        .into_iter()
        .filter(|a| eligible(world, *a, d))
        .take(if land { 160 } else { 32 })
        .enumerate()
    {
        if (i >= 32 || a.distance(focus) > 720.) && close.is_some() {
            return close;
        }
        // Match first activation, without making model grids, GPU
        // proxies, or social records for every rejected candidate.
        a.count = d.spec.group;
        let targets: Vec<_> = match d.habitat() {
            Habitat::Herd => {
                let Some(group) = herd(world, a, Some(d)) else {
                    continue;
                };
                group
                    .iter()
                    .map(|(_, m)| Subject::new(m.rig(), &m.poses()))
                    .collect()
            }
            Habitat::Flock => {
                let Some(group) = flight(world, a, Some(d)) else {
                    continue;
                };
                group
                    .birds
                    .iter()
                    .map(|m| Subject::new(m.rig(), &m.poses()))
                    .collect()
            }
            Habitat::School => {
                let Some(group) = school(world, a, Some(d)) else {
                    continue;
                };
                group
                    .fish
                    .iter()
                    .map(|m| Subject::new(m.rig(), &m.poses()))
                    .collect()
            }
        };
        if d.habitat() == Habitat::School {
            let aim = targets.iter().map(|t| t.centre).sum::<DVec3>() / targets.len() as f64;
            for i in 0..8 {
                let dir =
                    DQuat::from_rotation_y(a.heading + i as f64 * std::f64::consts::FRAC_PI_4)
                        * DVec3::X;
                let eye = aim - dir * range(&targets, aim, dir);
                if world.contains_water(cell(eye)?)
                    && !crate::walking::aabb_blocked(eye.to_array(), |c| world.blocking_material(c))
                    && targets
                        .iter()
                        .filter(|t| {
                            let delta = t.body - eye;
                            frontier_world::raycast_cells(
                                eye.to_array(),
                                delta.to_array(),
                                delta.length(),
                                |c| {
                                    let m = world.blocking_material(c);
                                    m.is_blocking().then_some(m)
                                },
                            )
                            .is_none()
                        })
                        .count()
                        >= targets.len().div_ceil(2)
                {
                    return Some((eye, aim));
                }
            }
        } else if let Some(camera) = view(world, &targets, a.heading, d.habitat() == Habitat::Flock)
        {
            return Some(camera);
        } else if close.is_none() && d.habitat() == Habitat::Herd {
            close = close_view(world, &targets, a.heading);
        }
    }
    close
}

/// Choose a clear opening shot of a nearby natural group. Validate the
/// same native bodies as first activation without building any GPU models.
pub(crate) fn expedition_view(world: &World, focus: DVec3) -> Option<(DVec3, DVec3)> {
    if let Ok(Some(d)) = species::configured() {
        if let Some(v) = custom_view(world, focus, &d) {
            return Some(v);
        }
        eprintln!(
            "No clear opening view for {} nearby. Other territories remain available.",
            d.model.name()
        );
    }
    let candidates = nearby(world.seed(), focus, 240.);
    for &a in candidates
        .iter()
        .filter(|a| a.key.habitat == Habitat::Herd)
        .take(5)
    {
        let Some(group) = herd(world, a, None) else {
            continue;
        };
        let targets: Vec<_> = group
            .iter()
            .map(|(_, m)| Subject::new(m.rig(), &m.poses()))
            .collect();
        if let Some(camera) = view(world, &targets, a.heading, false) {
            return Some(camera);
        }
    }
    for &a in candidates
        .iter()
        .filter(|a| a.key.habitat == Habitat::Flock)
        .take(2)
    {
        let Some(group) = flight(world, a, None) else {
            continue;
        };
        let targets: Vec<_> = group
            .birds
            .iter()
            .map(|m| Subject::new(m.rig(), &m.poses()))
            .collect();
        if let Some(camera) = view(world, &targets, a.heading, true) {
            return Some(camera);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use frontier_creatures::territory::Key;

    #[test]
    fn close_view_picks_a_visible_trunk_cell_and_respects_leaf_cover() {
        let mut world = World::empty(68);
        let centre = DVec3::splat(0.03125);
        let top = centre + DVec3::Y * 0.125;
        let subject = Subject {
            body: centre,
            centre,
            crown: top,
            half: DVec3::splat(0.16),
        };
        let subjects = [subject];
        world.set(cell(centre).unwrap(), Material::Leaf);
        assert_eq!(close_view(&world, &subjects, 0.).unwrap().1, top);
        world.set(cell(top).unwrap(), Material::Leaf);
        assert!(close_view(&world, &subjects, 0.).is_none());
    }

    #[test]
    fn dry_territories_need_supported_feet_and_unobstructed_bodies() {
        let mut world = World::empty(68);
        let a = Key {
            x: -17,
            z: 43,
            habitat: Habitat::Herd,
        }
        .anchor(world.seed());
        assert!(populate(&world, a).is_none());
        let origin = cell(a.at).unwrap();
        world.set_batch((origin.x - 100..=origin.x + 100).flat_map(|x| {
            (origin.z - 100..=origin.z + 100).map(move |z| (Cell { x, y: -1, z }, Material::Grass))
        }));
        let scene = populate(&world, a).expect("dry bed");
        assert_eq!(scene.pack.len(), a.count);
        assert_eq!(scene.actors.len(), a.count);
        let (eye, aim) = expedition_view(&world, a.at).unwrap();
        assert!(aim.distance(a.at) < 3.);
        assert!(eye.distance(aim) > 3.);
        let animal = scene.animal(1);
        let at = animal.body();
        let site = cell(at.point(animal.rig().trunk.cells[0].center)).unwrap();
        world.set(site, Material::Wood);
        // Either a new safe stance or a vacant territory is acceptable.
        if let Some(changed) = populate(&world, a) {
            assert_ne!(changed.animal(1).body().at, at.at);
        }
        world.set(site, Material::Air);
        assert_eq!(populate(&world, a).unwrap().animal(1).body().at, at.at);
        world.set(origin, Material::Water);
        assert!(populate(&world, a).is_none());
    }

    #[test]
    fn school_needs_continuous_water_and_the_flock_clears_a_placed_block() {
        let mut world = World::empty(803);
        let key = Key {
            x: 7,
            z: -3,
            habitat: Habitat::Flock,
        };
        let air = key.anchor(world.seed());
        let s = populate(&world, air).unwrap();
        assert_eq!(s.actors.len(), air.count);
        let b = s.wild.bird(0);
        let site = cell(b.body().point(b.rig().trunk.cells[0].center)).unwrap();
        world.set(site, Material::Wood);
        let next = populate(&world, air).unwrap();
        assert!(next.wild.bird(0).body().at.y > b.body().at.y);

        let a = Key {
            habitat: Habitat::School,
            ..key
        }
        .anchor(world.seed());
        assert!(populate(&world, a).is_none());
        let at = a.at.with_y(-1.35);
        let group = School::new(a.seed ^ wildlife::LAKE, a.count, at, a.heading);
        let mut room = Clearance::default();
        for f in &group.fish {
            room.admit(&world, f.rig(), &f.poses(), false).unwrap();
        }
        room.occupied.insert(cell(at).unwrap());
        world.set_batch(room.occupied.into_iter().map(|p| (p, Material::Water)));
        let s = populate(&world, a).unwrap();
        assert_eq!(s.actors.len(), a.count);
        let fish = s.wild.fish(1);
        let p = cell(fish.body().point(fish.rig().trunk.cells[0].center)).unwrap();
        world.set(p, Material::Air);
        assert!(populate(&world, a).is_none());
    }
}
