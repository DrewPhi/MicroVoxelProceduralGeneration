//! Interactions between resident territories. Keys identify ownership and
//! determine stable solver order. Only real body positions determine proximity.
use super::*;
use frontier_creatures::{population::ecology::Role, territory::Key};
use std::collections::BTreeMap;

const SIGHT: f64 = 8.;
const SCAN: u64 = 24;
type Live = BTreeMap<Key, Box<Scene>>;

#[derive(Clone, Copy)]
struct Span {
    lo: DVec3,
    hi: DVec3,
}

impl Span {
    const EMPTY: Self = Self {
        lo: DVec3::splat(f64::INFINITY),
        hi: DVec3::splat(f64::NEG_INFINITY),
    };

    fn actor(a: &Actor, at: DVec3, travel: f64) -> Self {
        let (lo, hi) = a.damage.span().unwrap_or((at, at));
        let pad = DVec3::splat(a.bounds.reach + travel);
        Self {
            lo: lo - pad,
            hi: hi + pad,
        }
    }

    fn scene(s: &Scene, predict: bool) -> Self {
        let mut span = Self::EMPTY;
        for a in &s.actors {
            // Batch at most 100 ms. Include ballistic travel, even of severed
            // links, plus a metre per actor for acceleration or deflection.
            let travel = if predict {
                let speed = a.damage.max_link_speed().unwrap_or_else(|| match a.owner {
                    Owner::Walker(id) => s.animal(id).velocity().length(),
                    Owner::Flock(_) | Owner::Flyer => s.bird_for(a.owner).velocity().length(),
                    Owner::School(_) | Owner::Koi => s.swimmer(a.owner).velocity().length(),
                });
                0.1 * speed + 1.
            } else {
                0.
            };
            let body = Self::actor(a, s.marker_at(a), travel);
            span.lo = span.lo.min(body.lo);
            span.hi = span.hi.max(body.hi);
        }
        span
    }

    fn overlaps(self, other: Self, gap: f64) -> bool {
        let pad = DVec3::splat(gap);
        self.lo.cmple(other.hi + pad).all() && other.lo.cmple(self.hi + pad).all()
    }
}

/// Decide whether the next short batch needs lockstep advancement. At
/// most six expedition territories are resident. Keep isolated groups
/// on the normal bulk path, including when their keys are adjacent.
pub(super) fn near(live: &Live) -> bool {
    if live.len() < 2 {
        return false;
    }
    let mut previous = [Span::EMPTY; expedition::ACTIVE];
    for (i, scene) in live.values().enumerate() {
        let span = Span::scene(scene, true);
        if i >= previous.len() || previous[..i].iter().any(|&s| s.overlaps(span, SIGHT)) {
            return true;
        }
        previous[i] = span;
    }
    false
}

#[derive(Clone, Copy)]
struct Member {
    at: DVec3,
    bounds: Span,
    owner: Owner,
    role: Option<Role>,
    active: bool,
}

impl Member {
    fn new(s: &Scene, a: &Actor) -> Self {
        let at = s.marker_at(a);
        Self {
            at,
            bounds: Span::actor(a, at, 0.),
            owner: a.owner,
            role: wildlife::role(a.species),
            active: !a.damage.active() && !a.caught,
        }
    }

    fn range(self, other: Self) -> f64 {
        if !self.active || !other.active {
            return 0.;
        }
        let hunter = other.role == Some(Role::Hunter);
        match self.owner {
            // Population chooses the highest priority perception and owns
            // manual control. Never copy a foreign actor ID into a hunt.
            Owner::Walker(_) if self.role.is_some() && other.role.is_some() => {
                if self.role == Some(Role::Hunter) && other.role == Some(Role::Prey) {
                    SIGHT
                } else {
                    3.5
                }
            }
            Owner::Flock(_) if hunter => 3.5,
            Owner::Flock(_) => 1.4,
            Owner::School(_) if hunter => 2.,
            Owner::School(_) => 0.85,
            _ => 0.,
        }
    }

    fn notice(self, scene: &mut Scene, other: Self, range: f64) {
        match self.owner {
            Owner::Walker(id) => {
                scene.pack.notice(id, other.at, other.role.unwrap());
            }
            Owner::Flock(i) => {
                scene
                    .wild
                    .flock
                    .as_mut()
                    .unwrap()
                    .notice(i, other.at, range);
            }
            Owner::School(i) => {
                scene
                    .wild
                    .school
                    .as_mut()
                    .unwrap()
                    .notice(i, other.at, range);
            }
            _ => {}
        }
    }
}

// The two local clocks may differ after a park/resume. Only the observer
// whose sensor is due receives the signal. If both are due, share one DDA.
fn observe(a: &mut Scene, p: Member, b: &mut Scene, q: Member, world: &World, scan: [bool; 2]) {
    let ra = if scan[0] { p.range(q) } else { 0. };
    let rb = if scan[1] { q.range(p) } else { 0. };
    let delta = q.at - p.at;
    let d2 = delta.length_squared();
    if d2 >= ra.max(rb).powi(2) {
        return;
    }
    let blocked = frontier_world::raycast_cells(
        p.at.to_array(),
        delta.to_array(),
        d2.sqrt(),
        a.cache.begin(world, a.actors.len()),
    )
    .is_some();
    if !blocked {
        if d2 < ra * ra {
            p.notice(a, q, ra);
        }
        if d2 < rb * rb {
            q.notice(b, p, rb);
        }
    }
}

// Local pounces have already been resolved. The host transfers an animal
// only after its live muzzle contact and intervening terrain are verified.
// This changes motor ownership without changing the poses this tick.
fn pounce(a: &mut Scene, hunter: Owner, b: &mut Scene, prey: Owner, world: &World) -> bool {
    let (Owner::Walker(hunter), Owner::Walker(prey)) = (hunter, prey) else {
        return false;
    };
    let ground = Ground(RefCell::new(a.cache.begin(world, a.actors.len())), world);
    a.pack
        .capture_neighbor(&mut b.pack, hunter, prey, &ground, |pack, prey| {
            a.wild
                .transfer_prey(pack, &mut b.actors, &mut b.orders, prey)
        })
}

#[cfg(test)]
fn interact(live: &mut Live, world: &World) {
    interact_stepped(live, world, u64::MAX);
}

/// Bit i of advanced means the i-th resident in key order stepped. A
/// stationary pair does not repeat a solve on a third party's extra tick.
/// Either body can still hit the other while their fractional clocks differ.
pub(super) fn interact_stepped(live: &mut Live, world: &World, advanced: u64) {
    let count = live.len();
    assert!(count <= expedition::ACTIVE);
    let mut entries = live.values_mut();
    let mut groups: [_; expedition::ACTIVE] = std::array::from_fn(|i| {
        entries.next().map(|s| {
            let step = advanced & (1 << i) != 0;
            let scan = step && s.ticks() % SCAN == 0;
            (Span::scene(s, false), s.as_mut(), step, scan)
        })
    });
    for i in 0..count {
        let (left, right) = groups.split_at_mut(i + 1);
        let (sa, a, step_a, scan_a) = left[i].as_mut().unwrap();
        for (sb, b, step_b, scan_b) in right.iter_mut().flatten() {
            if !*step_a && !*step_b {
                continue;
            }
            let scan = *scan_a || *scan_b;
            if !sa.overlaps(*sb, if scan { SIGHT } else { 0. }) {
                continue;
            }
            for x in 0..a.actors.len() {
                let mut p = Member::new(a, &a.actors[x]);
                if !p.bounds.overlaps(*sb, if scan { SIGHT } else { 0. }) {
                    continue;
                }
                for y in 0..b.actors.len() {
                    let q = Member::new(b, &b.actors[y]);
                    if scan {
                        observe(a, p, b, q, world, [*scan_a, *scan_b]);
                    }
                    if p.bounds.overlaps(q.bounds, 0.) {
                        pair::exchange_neighbors(a, x, b, y);
                        if p.active && q.active {
                            match (p.role, q.role) {
                                (Some(Role::Hunter), Some(Role::Prey)) => {
                                    pounce(a, p.owner, b, q.owner, world);
                                }
                                (Some(Role::Prey), Some(Role::Hunter)) => {
                                    p.active = !pounce(b, q.owner, a, p.owner, world);
                                }
                                _ => {}
                            }
                        }
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use frontier_creatures::{flock::Flock, population::ecology::Activity, Drive};

    fn key(x: i64) -> Key {
        Key {
            x,
            ..Default::default()
        }
    }

    fn walker(species: Species, at: DVec3) -> Box<Scene> {
        let mut s = Box::new(Scene::seeded(68));
        s.wild.enabled = true;
        let seed = individual_seed(68, 1);
        let rig = if species == Species::Fox {
            fox(seed)
        } else {
            frontier_creatures::meerkat::rig(seed)
        };
        let animal = Animal::new(rig, at).unwrap();
        s.register(Owner::Walker(1), species, animal.rig(), at, 68);
        s.pack.insert(1, animal).unwrap();
        wildlife::assign(&mut s.pack, 1, species, at);
        s
    }

    fn flock(at: DVec3) -> Box<Scene> {
        let mut s = Box::new(Scene::seeded(68));
        s.wild.enabled = true;
        let bird = Bird::new(68, at);
        s.register(Owner::Flock(0), Species::Conure, bird.rig(), at, 68);
        s.wild.flock = Some(Flock::from_members(68, vec![bird], at, 0.));
        s
    }

    fn checkpoint(scene: &Scene, w: &World) -> Vec<u8> {
        let mut bytes = vec![];
        scene.write_record(&mut bytes, Some(w)).unwrap();
        bytes
    }

    fn restore(scene: &Scene, w: &World) -> Box<Scene> {
        let bytes = checkpoint(scene, w);
        let mut input = bytes.as_slice();
        let loaded = Scene::read_record(w, 68, &mut input, Presentation::Visible).unwrap();
        assert!(input.is_empty());
        assert_eq!(checkpoint(&loaded, w), bytes);
        loaded
    }

    #[test]
    fn pounce_rechecks_edited_cover_and_transfers_to_the_prey_scene_once() {
        let mut w = World::empty(68);
        let origin = DVec3::new(2., 3., 2.);
        let mut hunter = walker(Species::Fox, origin);
        assert!(hunter.pack.notice(1, origin + DVec3::X, Role::Prey));
        hunter.pack.step(&w, None);
        hunter.clock.tick = PERIOD;
        assert_eq!(hunter.pack.activity(1), Some(Activity::Chase));
        let tip = hunter.animal(1).muzzle().unwrap();
        let rig = frontier_creatures::meerkat::rig(individual_seed(68, 1));
        let prey = walker(Species::Meerkat, tip - rig.trunk.cells[0].center);
        let wall = Cell::from_meters(((tip + origin) * 0.5).to_array());
        for k in [-1, 1] {
            let mut groups =
                Live::from([(key(k), restore(&hunter, &w)), (key(0), restore(&prey, &w))]);
            w.set(wall, Material::Stone);
            interact(&mut groups, &w);
            assert!(!groups[&key(0)].actors[0].caught);
            assert_eq!(groups[&key(k)].pack.activity(1), Some(Activity::Chase));
            w.set(wall, Material::Air);
            interact(&mut groups, &w);
            let prey = restore(&groups[&key(0)], &w);
            assert!(prey.pack.is_empty());
            assert!(prey.actors[0].caught && prey.actors[0].damage.active());
            let fed = restore(&groups[&key(k)], &w);
            assert_eq!(fed.pack.activity(1), Some(Activity::Rest));
            // The same prey slot in another territory must not award a
            // second meal while the hunter rests.
            groups.insert(
                key(2),
                walker(Species::Meerkat, tip - rig.trunk.cells[0].center),
            );
            interact(&mut groups, &w);
            assert!(!groups[&key(2)].actors[0].caught);
            assert_eq!(groups[&key(k)].pack.activity(1), Some(Activity::Rest));
        }
    }

    #[test]
    fn neighboring_hunter_respects_walls_and_manual_control_despite_equal_local_ids() {
        let at = DVec3::new(0., 1.24, 2.34);
        let mut w = World::empty(68);
        for (wall, manual) in [(true, false), (false, true), (false, false)] {
            let mut groups = Live::from([
                (key(0), walker(Species::Fox, at - DVec3::X)),
                (key(91), walker(Species::Meerkat, at + DVec3::X)),
            ]);
            assert!(near(&groups));
            w.set(
                Cell::from_meters(at.to_array()),
                if wall { Material::Wood } else { Material::Air },
            );
            if manual {
                groups
                    .get_mut(&key(91))
                    .unwrap()
                    .pack
                    .set_drive(1, Some(Drive::default()))
                    .unwrap();
            }
            interact(&mut groups, &w);
            let prey = &mut groups.get_mut(&key(91)).unwrap().pack;
            prey.step(&w, None);
            assert_eq!(prey.activity(1) == Some(Activity::Flee), !wall && !manual);
            assert_eq!(prey.behavior(1) == Some(Behavior::Controlled), manual);
            assert!(groups.values().all(|s| !s.actors[0].caught));
        }
    }

    #[test]
    fn sight_follows_observer_clock_and_invalidates_edited_occluders() {
        let at = DVec3::new(0., 3.24, 2.34);
        let mut w = World::empty(68);
        let mut groups = Live::from([
            (key(0), walker(Species::Fox, at - DVec3::X)),
            (key(1), flock(at + DVec3::X)),
        ]);
        let alarm = |g: &Live| g[&key(1)].wild.flock.as_ref().unwrap().fleeing();
        let wall = Cell::from_meters(at.to_array());
        w.set(wall, Material::Stone);
        interact(&mut groups, &w);
        assert_eq!(alarm(&groups), 0);
        w.set(wall, Material::Air);
        interact_stepped(&mut groups, &w, 0b01);
        assert_eq!(alarm(&groups), 0);
        groups.get_mut(&key(1)).unwrap().clock.tick = PERIOD;
        interact(&mut groups, &w);
        assert_eq!(alarm(&groups), 0);
        groups.get_mut(&key(1)).unwrap().clock.tick = SCAN * PERIOD;
        interact(&mut groups, &w);
        assert_eq!(alarm(&groups), 1);
    }

    #[test]
    fn distant_groups_do_not_interact_and_fast_travel_wakes_the_broad_phase() {
        let w = World::empty(68);
        let mut groups = Live::from([
            (key(0), flock(DVec3::ZERO)),
            (key(1), flock(16. * DVec3::X)),
        ]);
        assert!(!near(&groups));
        let b = &mut groups
            .get_mut(&key(0))
            .unwrap()
            .wild
            .flock
            .as_mut()
            .unwrap()
            .birds[0];
        b.push(DVec3::X * b.mass() * 110.);
        let initial = b.velocity();
        assert!(near(&groups));
        interact(&mut groups, &w);
        assert_eq!(groups[&key(0)].wild.bird(0).velocity(), initial);
        assert_eq!(groups[&key(1)].wild.bird(0).velocity(), DVec3::ZERO);
        assert!(groups
            .values()
            .all(|s| s.wild.flock.as_ref().unwrap().fleeing() == 0));
    }

    #[test]
    fn bird_strikes_live_or_fallen_walker_without_overwriting_player_disturbance() {
        let w = World::empty(68);
        for fallen in [false, true] {
            let mut fox = walker(Species::Fox, DVec3::Y);
            let animal = fox.animal(1);
            let top = animal
                .rig()
                .parts()
                .zip(animal.poses())
                .flat_map(|(part, pose)| part.cells.iter().map(move |c| pose.point(c.center)))
                .max_by(|a, b| a.y.total_cmp(&b.y))
                .unwrap();
            let template = Bird::new(68, DVec3::ZERO);
            let bottom = template
                .rig()
                .parts()
                .zip(template.poses())
                .flat_map(|(part, pose)| part.cells.iter().map(move |c| pose.point(c.center)))
                .min_by(|a, b| a.y.total_cmp(&b.y))
                .unwrap();
            let separation = (animal.rig().pitch + template.rig().pitch) * 0.49;
            let mut birds = flock(top - bottom + DVec3::Y * separation);
            let b = &mut birds.wild.flock.as_mut().unwrap().birds[0];
            let before = -DVec3::Y * (3. * b.mass());
            b.push(before);
            if fallen {
                damage::stumble(&mut fox, 0);
                assert!(fox.actors[0].damage.active());
            }
            let disturbance = Some((DVec3::Z, 200));
            fox.disturbance = disturbance;
            let mut groups = Live::from([
                (key(0), fox),
                (key(1), birds),
                (key(2), flock(DVec3::splat(30.))),
            ]);
            interact_stepped(&mut groups, &w, 0b100);
            assert!((groups[&key(1)].wild.bird(0).velocity().y + 3.).abs() < 1e-10);
            interact_stepped(&mut groups, &w, 0b010);
            let fox = &groups[&key(0)];
            let b = groups[&key(1)].wild.bird(0);
            assert!(b.velocity().y > -3. + 1e-5);
            assert_eq!(fox.disturbance, disturbance);
            assert_eq!(groups[&key(1)].disturbance, None);
            if !fallen {
                let a = fox.animal(1);
                let after = b.velocity() * b.mass() + a.velocity() * a.base_mass();
                assert!(before.distance(after) < 1e-10);
                assert!(a.velocity().y < 0.);
            }
        }
    }
}
