//! Impact handoff to the native articulation solver. Geometry, joint slots
//! and colours survive the transfer. Only one solver advances each animal.
use super::*;
use frontier_creatures::{
    articulation::{bridge::ContactBridge, GetUp, Handle, Scene as Bodies},
    checkpoint::{take, Motion},
    conure::Side,
    swim::{Hydrodynamics, Water},
    Drive, Pose as Segment,
};
use frontier_physics::contact::Site;
use glam::DQuat;

#[derive(Default)]
pub(super) struct Damage {
    // Each bit is a weakened actuator, two wings or up to sixteen legs.
    weak: u16,
    fallen: Option<Box<Fallen>>,
}

struct Fallen {
    bodies: Bodies,
    h: Handle,
    bind: Vec<Segment>,
    // The inactive walker retains its morphology and controller state.
    walker: Option<Animal>,
    recover: Option<GetUp>,
    bridge: ContactBridge,
    water: Hydrodynamics,
}

impl Damage {
    pub(super) fn active(&self) -> bool {
        self.fallen.is_some()
    }
    /// Number of weakened actuators, number of separated joints.
    pub(super) fn counts(&self) -> (usize, usize) {
        let severed = self.fallen.as_ref().map_or(0, |f| {
            (1..f.bind.len())
                .filter(|&i| !f.bodies.attached(f.h.part(i)))
                .count()
        });
        (self.weak.count_ones() as usize, severed)
    }
    pub(super) fn walker(&self) -> Option<&Animal> {
        self.fallen.as_ref()?.walker.as_ref()
    }
    pub(super) fn position(&self) -> Option<DVec3> {
        let f = self.fallen.as_ref()?;
        Some(f.bodies.pose(f.h.part(0)).at)
    }
    pub(super) fn span(&self) -> Option<(DVec3, DVec3)> {
        self.fallen.as_ref().map(|f| f.span())
    }
    pub(super) fn max_link_speed(&self) -> Option<f64> {
        let f = self.fallen.as_ref()?;
        Some(
            (0..f.bind.len())
                .map(|k| {
                    let part = f.h.part(k);
                    f.bodies
                        .point_velocity(part, f.bodies.pose(part).at)
                        .length_squared()
                })
                .fold(0., f64::max)
                .sqrt(),
        )
    }
    pub(super) fn poses(&self) -> Option<Vec<Segment>> {
        let f = self.fallen.as_ref()?;
        Some(f.bodies.poses(f.h))
    }
    pub(super) fn site(&self, part: usize, at: DVec3) -> Option<Site> {
        let f = self.fallen.as_ref()?;
        Some(f.bodies.contact_site(f.h.part(part), at))
    }
    pub(super) fn push(&mut self, part: usize, at: DVec3, j: DVec3) -> bool {
        let Some(f) = &mut self.fallen else {
            return false;
        };
        f.bodies.push(f.h.part(part), at, j);
        true
    }
    pub(super) fn publish(&self, models: &mut [FallingBody], offsets: &[DVec3]) -> bool {
        let Some(f) = &self.fallen else { return false };
        debug_assert_eq!(f.bind.len(), models.len());
        for (local, (model, &offset)) in models.iter_mut().zip(offsets).enumerate() {
            let i = f.h.part(local);
            let p = f.bodies.pose(i);
            model.set_model_pose(p.point(offset), p.orientation.as_quat());
            model.set_model_twist(p.at, f.bodies.point_velocity(i, p.at), f.bodies.spin(i));
        }
        true
    }
}

impl Fallen {
    // Detached shapes can move well beyond the original reach. Bound the
    // current pivots, then let the caller pad by the maximum part radius.
    fn span(&self) -> (DVec3, DVec3) {
        let mut lo = self.bodies.pose(self.h.part(0)).at;
        let mut hi = lo;
        for k in 1..self.bind.len() {
            let at = self.bodies.pose(self.h.part(k)).at;
            lo = lo.min(at);
            hi = hi.max(at);
        }
        (lo, hi)
    }
    fn new(bodies: Bodies, h: Handle, bind: Vec<Segment>) -> Self {
        let mut water = Hydrodynamics::default();
        water
            .register(&bodies, h, DVec3::new(0.5, 0.85, 0.85))
            .expect("valid drag");
        Self {
            bodies,
            h,
            bind,
            walker: None,
            recover: None,
            bridge: Default::default(),
            water,
        }
    }

    fn capture(scene: &Scene, owner: Owner) -> Result<Self, &'static str> {
        let mut bodies = Bodies::default();
        let (h, bind) = match owner {
            Owner::Walker(id) => {
                let a = scene.animal(id);
                (bodies.insert_animal(a)?, a.poses())
            }
            Owner::Flyer | Owner::Flock(_) => {
                let b = scene.bird_for(owner);
                let bind = b.poses();
                let h = bodies.insert(b.rig(), &bind)?;
                bodies.boost(h, b.velocity());
                (h, bind)
            }
            Owner::Koi | Owner::School(_) => {
                let k = scene.swimmer(owner);
                let bind = k.poses();
                let h = bodies.insert(k.rig(), &bind)?;
                for (local, &p) in bind.iter().enumerate() {
                    let i = h.part(local);
                    let (v, w) = k.part_twist(local);
                    let arm = bodies.contact_site(i, p.at).arm;
                    bodies.restore_motion(i, p, v - w.cross(arm), w)?;
                }
                (h, bind)
            }
        };
        Ok(Self::new(bodies, h, bind))
    }

    // Separate the struck joint. If the trunk was hit, fail the closest
    // connected child. Applied impulses act through one world point and
    // spend at most the impact energy set aside for elastic recoil.
    fn sever(&mut self, part: usize, point: DVec3, budget: f64) -> f64 {
        let h = self.h;
        let s = &mut self.bodies;
        let root = h.part(0);
        let hit = if part == 0 {
            let Some(child) = (1..self.bind.len())
                .map(|i| h.part(i))
                .filter(|&i| s.attached_parent(i) == Some(root))
                .min_by(|&a, &b| {
                    let d = |i| s.pose(i).at.distance_squared(point);
                    d(a).total_cmp(&d(b))
                })
            else {
                return 0.;
            };
            child
        } else {
            h.part(part)
        };
        // Only the actual socket can react. In particular, another blow
        // to the tip of a loose wing must never kick the original trunk.
        let Some(parent) = s.attached_parent(hit) else {
            return 0.;
        };
        if !s.sever(hit) {
            return 0.;
        }
        if self.recover.take().is_some() {
            // Stop gathering immediately, including persisted joint drives.
            for k in 1..self.bind.len() {
                s.drive(h.part(k), DQuat::IDENTITY, 0.);
            }
        }
        if budget <= 0. || !budget.is_finite() {
            return 0.;
        }
        let p = -s.contact_site(hit, DVec3::ZERO).arm;
        let a = s.contact_site(hit, p);
        let b = s.contact_site(parent, p);
        let n = b.arm.try_normalize().unwrap_or(DVec3::Y);
        let rate = n.dot(a.velocity - b.velocity);
        let k = n.dot(a.response(n) + b.response(n));
        let target = (rate * rate + 2. * budget * k).sqrt().min(1.8);
        let j = ((target - rate) / k).clamp(0., 1.8 / a.inverse_mass);
        s.push(hit, p, n * j);
        s.push(parent, p, -n * j);
        j * (rate + 0.5 * k * j)
    }
}

fn attach(scene: &mut Scene, index: usize, mut f: Fallen) {
    if let Owner::Walker(id) = scene.actors[index].owner {
        f.walker = scene.pack.remove(id);
    }
    scene.wild.disable(scene.actors[index].owner);
    scene.actors[index].damage.fallen = Some(Box::new(f));
}

/// A successful pounce leaves an intact, unpowered articulated body.
/// Do not respawn, remove geometry, or manufacture a fracture impulse.
pub(super) fn caught(actors: &mut [Actor], pack: &mut Population, id: u64) -> bool {
    let owner = Owner::Walker(id);
    let Some(actor) = actors.iter_mut().find(|a| {
        a.owner == owner
            && !a.damage.active()
            && a.role == Some(frontier_creatures::population::ecology::Role::Prey)
    }) else {
        return false;
    };
    let Some(animal) = pack.animal_mut(id) else {
        return false;
    };
    let mut bodies = Bodies::default();
    let Ok(h) = bodies.insert_animal(animal) else {
        return false;
    };
    let mut f = Fallen::new(bodies, h, animal.poses());
    f.walker = pack.remove(id);
    actor.caught = true;
    actor.damage.fallen = Some(Box::new(f));
    true
}

/// An intact walker can tumble, gather its feet under load, then rejoin
/// its population. A body check by the player never severs a joint.
pub(super) fn stumble(scene: &mut Scene, index: usize) {
    let actor = &scene.actors[index];
    if actor.damage.active() || !matches!(actor.owner, Owner::Walker(_)) {
        return;
    }
    if let Ok(mut f) = Fallen::capture(scene, actor.owner) {
        f.recover = Some(GetUp::default());
        attach(scene, index, f);
    }
}

const BREAK: f64 = 6.125;
pub(super) const STUMBLE: f64 = 2.;

fn weaken(scene: &mut Scene, index: usize, mask: u16) {
    scene.actors[index].damage.weak = mask;
    match scene.actors[index].owner {
        owner @ (Owner::Flyer | Owner::Flock(_)) => {
            let b = if let Owner::Flock(i) = owner {
                &mut scene.wild.flock.as_mut().unwrap().birds[i]
            } else {
                &mut scene.flyer.as_mut().unwrap().bird
            };
            for (i, side) in [Side::Right, Side::Left].into_iter().enumerate() {
                if mask & (1 << i) != 0 {
                    b.set_strength(side, 0.08);
                }
            }
        }
        Owner::Walker(id) => {
            let a = scene.pack.animal_mut(id).unwrap();
            for i in 0..a.feet().len() {
                if mask & (1 << i) != 0 && a.feet()[i].strength() != 0.08 {
                    a.set_leg_strength(i, 0.08).unwrap();
                }
            }
        }
        Owner::Koi | Owner::School(_) => {}
    }
}

// Gameplay thresholds in J/kg of specific impact energy. These are
// material choices for the demo, not biological injury estimates.
pub(super) fn impact(
    scene: &mut Scene,
    owner: Owner,
    part: usize,
    p: DVec3,
    shock: f64,
    budget: f64,
) -> f64 {
    if shock < 0.7 || !shock.is_finite() {
        return 0.;
    }
    let index = scene.actors.iter().position(|a| a.owner == owner).unwrap();
    if !scene.actors[index].damage.active() {
        if part == 0 && matches!(owner, Owner::Walker(_)) && (STUMBLE..BREAK).contains(&shock) {
            stumble(scene, index);
            return 0.;
        }
        let weak = scene.actors[index].damage.weak;
        let limb = match owner {
            Owner::Flyer | Owner::Flock(_) => {
                let bird = scene.bird_for(owner);
                // The last four links are the two two-piece wings.
                let first = scene.actors[index].parts.len() - 4;
                if part >= first {
                    (part - first) / 2
                } else {
                    let pose = bird.body();
                    usize::from((pose.orientation.inverse() * (p - pose.at)).z < 0.)
                }
            }
            Owner::Walker(id) => {
                let a = scene.animal(id);
                if a.feet().is_empty() {
                    // A crawler has no actuator mask. Ordinary contact has
                    // already applied the impulse. A fracture still transfers
                    // the spine to articulated physics below.
                    if shock < BREAK {
                        return 0.;
                    }
                    0
                } else if part > 0 && part <= a.feet().len() * 3 {
                    (part - 1) / 3
                } else {
                    let d = |i: usize| a.body().point(a.rig().limbs[i].socket).distance_squared(p);
                    (0..a.feet().len())
                        .min_by(|&i, &j| d(i).total_cmp(&d(j)))
                        .unwrap()
                }
            }
            Owner::Koi | Owner::School(_) => 0,
        };
        if shock < BREAK && weak & (1 << limb) == 0 {
            if !matches!(owner, Owner::Koi | Owner::School(_)) {
                weaken(scene, index, weak | (1 << limb));
            }
            return 0.;
        }
        let Ok(f) = Fallen::capture(scene, owner) else {
            return 0.;
        };
        attach(scene, index, f);
    } else if shock < BREAK {
        return 0.;
    }
    scene.actors[index]
        .damage
        .fallen
        .as_mut()
        .unwrap()
        .sever(part, p, budget)
}

pub(super) fn step(
    actors: &mut [Actor],
    ecological: bool,
    pack: &mut Population,
    ground: &impl Terrain,
    aquatic: &mut water::Aquatic,
    world: &World,
    surface: Option<&crate::voxel_waves::Surface>,
) {
    if !actors.iter().any(|a| a.damage.active()) {
        return;
    }
    let walkers: Vec<_> = actors
        .iter()
        .filter_map(|a| match a.owner {
            Owner::Walker(id) if !a.damage.active() => Some((id, a.bounds.reach)),
            _ => None,
        })
        .collect();
    let mut reactions = Vec::new();
    for actor in actors {
        let Some(f) = &mut actor.damage.fallen else {
            continue;
        };
        for &(id, reach) in &walkers {
            let a = pack.animal_mut(id).unwrap();
            if (0..f.bind.len()).any(|k| {
                f.bodies.pose(f.h.part(k)).at.distance_squared(a.body().at)
                    < (reach + actor.bounds.reach).powi(2)
            }) {
                f.bridge.resolve(a, &mut f.bodies);
            }
        }
        let (lo, hi) = f.span();
        let pad = DVec3::splat(actor.bounds.reach + voxel_size());
        if !water::dry_box(world, surface, lo - pad, hi + pad) {
            let wet = aquatic.terrain(world, surface);
            let first = f.h.part(0);
            f.water.apply_with_currents(
                &mut f.bodies,
                &wet,
                |_, at| Water {
                    current: wet.current(at),
                    ..Water::default()
                },
                |r| {
                    if r.drag_impulse != DVec3::ZERO {
                        reactions.push((r.part - first, r.at, r.drag_impulse));
                    }
                },
            );
        }
        for (part, at, impulse) in reactions.drain(..) {
            aquatic.react(actor.owner, part, at, impulse);
        }
        if let (Some(get_up), Some(walker), Owner::Walker(id)) =
            (&mut f.recover, &mut f.walker, actor.owner)
        {
            let heading = walker.body().orientation.to_euler(glam::EulerRot::YXZ).0;
            let drive = Drive {
                heading,
                ..Drive::default()
            };
            if get_up.step(&mut f.bodies, f.h, walker, ground, drive) {
                // The population has already ticked. It first advances the
                // returned walker on the next tick, at the inherited pose.
                pack.insert(id, f.walker.take().unwrap())
                    .expect("suspended walker");
                if ecological {
                    wildlife::assign_actor(pack, id, actor, actor.home);
                }
                if actor.returning {
                    pack.set_goal(id, Some(actor.home)).unwrap();
                }
                actor.damage.fallen = None;
            }
        } else {
            f.bodies.step(ground);
        }
    }
}

// Save the original joint frames as well as live segment motion. Rebinding
// joints in the fallen pose would change their stops and reconnect pieces.
impl Damage {
    pub(super) fn encode(&self, out: &mut Vec<u8>, species: Species) {
        // Built-in actors keep the original one-byte record. User-defined
        // walkers may have more than eight independently driven legs.
        if species == Species::Custom {
            out.extend(self.weak.to_le_bytes());
        } else {
            out.push(self.weak.try_into().expect("built-in actuator mask"));
        }
        let Some(f) = &self.fallen else {
            out.push(0);
            return;
        };
        out.push(f.bind.len().try_into().expect("small Earth rig"));
        f.recover.write_motion(out);
        for bind in &f.bind {
            bind.write_motion(out);
        }
        f.bodies.write_fall(f.h, out);
    }
}

pub(super) fn restore(scene: &mut Scene, index: usize, input: &mut &[u8]) -> Result<(), String> {
    let actor = scene.actors.get(index).ok_or("missing actor")?;
    let mut tail = *input;
    let mut weak = u16::from(take::<u8>(&mut tail)?);
    if actor.species == Species::Custom {
        weak |= u16::from(take::<u8>(&mut tail)?) << 8;
    }
    let n = usize::from(take::<u8>(&mut tail)?);
    let rig = match actor.owner {
        Owner::Flyer | Owner::Flock(_) => scene.bird_for(actor.owner).rig(),
        Owner::Walker(id) => scene.animal(id).rig(),
        Owner::Koi | Owner::School(_) => scene.swimmer(actor.owner).rig(),
    };
    let count = match actor.owner {
        Owner::Flyer | Owner::Flock(_) => 2,
        Owner::Walker(_) => rig.limbs.len(),
        Owner::Koi | Owner::School(_) => 0,
    };
    if actor.damage.active()
        || (actor.caught
            && (n == 0 || actor.role != Some(frontier_creatures::population::ecology::Role::Prey)))
        || count > 16
        || (u32::from(weak) >> count) != 0
        || (n != 0 && n != actor.parts.len())
    {
        return Err("invalid injury topology".into());
    }
    if n == 0 {
        weaken(scene, index, weak);
        *input = tail;
        return Ok(());
    }
    let mut src = tail;
    let recover = take::<Option<GetUp>>(&mut src)?;
    let bind = (0..n)
        .map(|_| take::<Segment>(&mut src))
        .collect::<Result<Vec<_>, _>>()?;
    // Every original joint pivot belonged to one intact rig. This
    // restriction never applies to the current positions of fragments.
    if bind
        .iter()
        .any(|p| p.at.distance(bind[0].at) > actor.bounds.reach + rig.pitch)
    {
        return Err("invalid original joint span".into());
    }
    let mut bodies = Bodies::default();
    let handle = bodies.insert(rig, &bind)?;
    bodies.read_fall(handle, &mut src)?;
    let intact = (1..n).all(|k| bodies.attached(handle.part(k)));
    if recover.is_some() != (matches!(actor.owner, Owner::Walker(_)) && intact && !actor.caught) {
        return Err("invalid recovery state for the stored joints".into());
    }
    let mut f = Fallen::new(bodies, handle, bind);
    f.recover = recover;
    weaken(scene, index, weak);
    attach(scene, index, f);
    *input = src;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture(fly: bool) -> (World, Scene) {
        let mut world = World::empty(7);
        let mut camera = Camera::fixture();
        camera.set_explicit_pose(Some([0., 1.6, 0.]), Some([0., 0.4, 4.]));
        if !fly {
            world.set_batch(
                (-30..=30)
                    .flat_map(|x| (23..=94).map(move |z| (Cell { x, y: -1, z }, Material::Soil))),
            );
        }
        let s = Scene::spawn(&world, camera, fly, usize::from(!fly), false).unwrap();
        (world, s)
    }

    #[test]
    fn a_crawler_has_no_leg_to_weaken_and_can_still_lose_a_spine_link() {
        let w = World::empty(89);
        let mut s = Scene::seeded(w.seed());
        let text = frontier_creatures::blueprint::ADDER;
        let rig = blueprint::model(
            blueprint::Controller::Walk,
            text,
            individual_seed(w.seed(), 1),
        )
        .unwrap();
        let at = DVec3::Y;
        let who = Owner::Walker(1);
        s.register(who, Species::Custom, &rig, at, w.seed());
        s.actors[0].definition = Some(text.to_owned());
        s.pack.insert(1, Animal::new(rig, at).unwrap()).unwrap();
        let hit = s.animal(1).poses()[3].at;
        assert!(s.animal(1).muzzle().unwrap().x > at.x);
        impact(&mut s, who, 3, hit, 1., 0.);
        assert_eq!(s.actors[0].damage.counts(), (0, 0));
        impact(&mut s, who, 3, hit, 9., 0.01);
        assert!(s.actors[0].damage.active());
        let mut bytes = vec![];
        s.write_record(&mut bytes, Some(&w)).unwrap();
        let loaded =
            Scene::read_record(&w, w.seed(), &mut bytes.as_slice(), Presentation::Visible).unwrap();
        assert_eq!(
            loaded.actors[0].damage.counts(),
            s.actors[0].damage.counts()
        );
        assert_eq!(loaded.actors[0].damage.counts().1, 1);
    }

    #[test]
    fn local_impulse_severs_a_wing_and_keeps_the_new_motion_after_load() {
        let (world, mut scene) = fixture(true);
        let b = &mut scene.flyer.as_mut().unwrap().bird;
        let mass = b.mass();
        b.push(-b.velocity() * mass);
        scene.publish();
        let outer = scene.actors[0].parts.end - 1;
        let model = &scene.models[outer];
        let id = model.id;
        let point = model.model_pose().0;
        let mut mining = Mining::default();
        mining.companion.scene = Some(Box::new(scene));
        let site = mining.creature_site(Some(id), point).unwrap();
        let j = -Vec3::Y * (mass as f32 * 4.);
        mining.transfer_to_creature(site, j, (mass * 9.) as f32);
        let scene = mining.companion.scene.as_mut().unwrap();
        let f = scene.actors[0].damage.fallen.as_mut().expect("wing impact");
        let part = f.h.part(outer);
        assert!(!f.bodies.attached(part));
        assert!(f.bodies.attached(part - 1));
        assert!((f.bodies.mass(f.h) - mass).abs() < 1e-10);
        assert!(f.bodies.momentum(f.h, point).0.distance(j.as_dvec3()) < 1e-9);
        let start = f.bodies.pose(part).at;
        for _ in 0..24 {
            f.bodies.step(&world);
        }
        let at = f.bodies.pose(part);
        assert!(at.at.y < start.y - 0.10);
        let v = f.bodies.velocity(part);
        scene.publish();
        let model = &scene.models[outer];
        assert_eq!(model.id, id);
        assert!(
            model
                .model_pose()
                .0
                .distance(at.point(scene.offsets[outer]))
                < 1e-6
        );
        let mut bytes = Vec::new();
        scene.actors[0]
            .damage
            .encode(&mut bytes, scene.actors[0].species);
        let (_, mut loaded) = fixture(true);
        let mut short = &bytes[..bytes.len() - 1];
        assert!(restore(&mut loaded, 0, &mut short).is_err());
        assert!(!loaded.actors[0].damage.active());
        let mut input = bytes.as_slice();
        restore(&mut loaded, 0, &mut input).unwrap();
        assert!(input.is_empty());
        let f = loaded.actors[0].damage.fallen.as_ref().unwrap();
        assert!(!f.bodies.attached(part));
        assert_eq!(f.bodies.velocity(part), v);
        assert!(f.bodies.pose(part).at.distance(at.at) < 1e-10);
        loaded.publish();
        assert!(
            loaded.models[outer]
                .model_pose()
                .0
                .distance(model.model_pose().0)
                < 1e-6
        );
    }

    #[test]
    fn weakened_fox_keeps_walking_until_repeated_impact_releases_the_leg() {
        let (world, mut s) = fixture(false);
        let owner = Owner::Walker(1);
        let p = s.animal(1).poses()[1].at;
        impact(&mut s, owner, 1, p, 1., 0.);
        assert!(!s.actors[0].damage.active());
        assert_eq!(s.actors[0].damage.counts(), (1, 0));
        assert_eq!(s.animal(1).feet()[0].strength(), 0.08);
        assert_eq!(s.animal(1).feet()[1].strength(), 1.);
        let mut bytes = Vec::new();
        s.actors[0].damage.encode(&mut bytes, s.actors[0].species);
        let (_, mut loaded) = fixture(false);
        restore(&mut loaded, 0, &mut bytes.as_slice()).unwrap();
        assert_eq!(loaded.animal(1).feet()[0].strength(), 0.08);
        impact(&mut loaded, owner, 1, p, 1., 0.05);
        assert!(loaded.pack.is_empty());
        let f = loaded.actors[0].damage.fallen.as_mut().unwrap();
        assert!(!f.bodies.attached(f.h.part(1)));
        assert!(f.bodies.attached(f.h.part(2)));
        let mut supported = false;
        for _ in 0..64 {
            f.bodies.step(&world);
            supported |= f.bodies.stats.contacts > f.bodies.stats.self_contacts;
        }
        assert!(supported);
        assert!(f.bodies.pose(f.h.part(0)).at.y > 0.);
        loaded.publish();
        let mut bytes = Vec::new();
        loaded.actors[0]
            .damage
            .encode(&mut bytes, loaded.actors[0].species);
        let (_, mut again) = fixture(false);
        restore(&mut again, 0, &mut bytes.as_slice()).unwrap();
        assert!(again.pack.is_empty() && again.actors[0].damage.walker().is_some());
        assert_eq!(again.actors[0].damage.counts(), (1, 1));
    }

    #[test]
    fn intact_tumble_reloads_mid_gather_and_walks_again_without_diverging() {
        let (mut world, s) = fixture(false);
        world.set_batch(
            (-70..=70)
                .flat_map(|x| (-15..=136).map(move |z| (Cell { x, y: -1, z }, Material::Soil))),
        );
        let id = s.models[0].id;
        let mass = s.animal(1).base_mass();
        let point = s.animal(1).body().at;
        let mut mining = Mining::default();
        mining.companion.scene = Some(Box::new(s));
        let site = mining.creature_site(Some(id), point).unwrap();
        let j = Vec3::new(0.15, -2.25, 0.32) * mass as f32;
        mining.transfer_to_creature(site, j, 0.5 * j.length_squared() / mass as f32);
        let mut a = mining.companion;
        assert!(a.scene.as_ref().unwrap().pack.is_empty());
        let advance = |t: &mut Trial| {
            let air = Air {
                frame: None,
                fraction: 0.,
                fallback: Vec3::ZERO,
            };
            t.scene
                .as_mut()
                .unwrap()
                .advance(&world, Camera::fixture(), TICK as f32, air, None);
        };
        let snapshot = |t: &Trial| {
            let mut out = Vec::new();
            t.write(&mut out, None).unwrap();
            out
        };
        let mut gathering = false;
        for _ in 0..600 {
            advance(&mut a);
            let f = a.scene.as_ref().unwrap().actors[0]
                .damage
                .fallen
                .as_ref()
                .unwrap();
            if f.recover.as_ref().unwrap().gathering() {
                gathering = true;
                break;
            }
        }
        assert!(gathering, "failed to gather on a solid floor");
        let mut b = Trial::read(&world, &mut snapshot(&a).as_slice()).unwrap();
        for tick in 0..720 {
            let x = snapshot(&a);
            let y = snapshot(&b);
            assert!(
                x == y,
                "stumble diverged after {tick} ticks at {:?}",
                x.iter().zip(&y).position(|(u, v)| u != v)
            );
            if a.scene.as_ref().unwrap().pack.len() == 1 {
                break;
            }
            advance(&mut a);
            advance(&mut b);
        }
        let s = a.scene.as_ref().unwrap();
        assert_eq!(s.pack.len(), 1);
        assert!(!s.actors[0].damage.active());
        assert_eq!(s.models[0].id, id);
        for _ in 0..1200 {
            advance(&mut a);
            let fox = a.scene.as_ref().unwrap().animal(1);
            if !fox.recovering()
                && (fox.body().orientation * DVec3::Y).y > 0.9
                && fox.feet().iter().any(|f| f.grounded)
            {
                return;
            }
        }
        panic!("returned walker never found its footing");
    }

    #[test]
    fn a_joint_break_interrupts_an_intact_stumble() {
        let (_, mut s) = fixture(false);
        let p = s.animal(1).body().at;
        impact(&mut s, Owner::Walker(1), 0, p, STUMBLE, 0.);
        assert!(s.actors[0]
            .damage
            .fallen
            .as_ref()
            .unwrap()
            .recover
            .is_some());
        impact(&mut s, Owner::Walker(1), 1, p, BREAK, 0.);
        assert!(s.actors[0]
            .damage
            .fallen
            .as_ref()
            .unwrap()
            .recover
            .is_none());
        assert_eq!(s.actors[0].damage.counts(), (0, 1));
    }

    #[test]
    fn another_hit_on_a_loose_leg_does_not_kick_the_original_trunk() {
        let (_, s) = fixture(false);
        let mut f = Fallen::capture(&s, Owner::Walker(1)).unwrap();
        let [root, thigh, shin] = [0, 1, 2].map(|i| f.h.part(i));
        assert!(f.bodies.sever(thigh));
        assert_eq!(f.bodies.attached_parent(shin), Some(thigh));
        let v = f.bodies.velocity(root);
        let w = f.bodies.spin(root);
        let p = f.bodies.pose(shin).at;
        let before = f.bodies.momentum(f.h, p);
        let work = f.sever(2, p, 0.03);
        assert!(work > 0. && work <= 0.03 + 1e-12);
        assert!(!f.bodies.attached(shin));
        assert_eq!(f.bodies.velocity(root), v);
        assert_eq!(f.bodies.spin(root), w);
        let after = f.bodies.momentum(f.h, p);
        assert!(before.0.distance(after.0) < 1e-9);
        assert!(before.1.distance(after.1) < 1e-9);
    }

    #[test]
    fn damaged_koi_keeps_tail_and_fin_velocity_during_the_handoff() {
        use frontier_creatures::swim::{self, Swimmer};
        let mut s = Scene::empty(&World::empty(47));
        let mut swimmer = Swimmer::new(swim::rig(47), DVec3::Y).unwrap();
        for _ in 0..70 {
            swimmer.step(
                &swim::Pond,
                Drive {
                    velocity: DVec3::X,
                    ..Drive::default()
                },
            );
        }
        s.koi = Some(fish::Koi {
            swimmer,
            birth: 0,
            center: DVec3::Y,
            right: DVec3::Z,
            forward: DVec3::X,
            heading: 0.,
            flees: 0.,
        });
        let swimmer = &s.koi.as_ref().unwrap().swimmer;
        let f = Fallen::capture(&s, Owner::Koi).unwrap();
        let mut flexing = false;
        for (k, p) in swimmer.poses().iter().enumerate() {
            let (v, w) = swimmer.part_twist(k);
            let part = f.h.part(k);
            assert!(v.distance(f.bodies.point_velocity(part, p.at)) < 1e-9);
            assert_eq!(w, f.bodies.spin(part));
            flexing |= w.distance(swimmer.spin()) > 1e-3;
        }
        assert!(flexing);
        assert!(swimmer.velocity().distance(f.bodies.center_velocity(f.h)) < 1e-9);
    }

    #[test]
    fn invalid_bind_and_detached_recovery_states_are_rejected() {
        let (_, mut s) = fixture(false);
        stumble(&mut s, 0);
        let f = s.actors[0].damage.fallen.as_mut().unwrap();
        let pos = f.bind[1].at;
        f.bind[1].at += DVec3::Y * 1e5;
        let mut buf = vec![];
        s.actors[0].damage.encode(&mut buf, s.actors[0].species);
        let (_, mut restored) = fixture(false);
        assert!(restore(&mut restored, 0, &mut buf.as_slice()).is_err());
        assert!(!restored.actors[0].damage.active());
        let f = s.actors[0].damage.fallen.as_mut().unwrap();
        f.bind[1].at = pos;
        assert!(f.bodies.sever(f.h.part(1)));
        buf.clear();
        s.actors[0].damage.encode(&mut buf, s.actors[0].species);
        assert!(restore(&mut restored, 0, &mut buf.as_slice()).is_err());
        assert!(!restored.actors[0].damage.active());
    }

    #[test]
    fn loose_paw_hits_a_live_bird_swimmer_or_other_articulation_locally() {
        use frontier_creatures::swim::{self, Swimmer};
        for (fish, broken) in [(false, false), (true, false), (false, true)] {
            let (_, mut s) = fixture(false);
            let at = DVec3::new(-8., 14., 10.);
            let (rig, poses) = if fish {
                let swimmer = Swimmer::new(swim::rig(47), at).unwrap();
                s.register(Owner::Koi, Species::Koi, swimmer.rig(), at, 7);
                s.koi = Some(fish::Koi {
                    swimmer,
                    birth: 0,
                    center: at,
                    right: DVec3::X,
                    forward: DVec3::Z,
                    heading: 0.,
                    flees: 0.,
                });
                let k = &s.koi.as_ref().unwrap().swimmer;
                (k.rig(), k.poses())
            } else {
                let bird = Bird::new(83, at);
                s.register(Owner::Flyer, Species::Conure, bird.rig(), at, 7);
                s.flyer = Some(Flyer {
                    bird,
                    heading: 0.,
                    floor: None,
                    alert: 0.,
                });
                let b = &s.flyer.as_ref().unwrap().bird;
                (b.rig(), b.poses())
            };
            let top = rig
                .parts()
                .zip(poses)
                .flat_map(|(part, p)| part.cells.iter().map(move |c| p.point(c.center)))
                .max_by(|a, b| a.y.total_cmp(&b.y))
                .unwrap();
            if broken {
                let f = Fallen::capture(&s, Owner::Flyer).unwrap();
                attach(&mut s, 1, f);
            }
            impact(&mut s, Owner::Walker(1), 3, DVec3::ZERO, 8., 0.);
            // Leave the player-visible proxies and torso at the spawn
            // point. Move only a detached paw, well outside the old reach.
            assert!(!pair::exchange_fallen(
                &mut s.actors,
                &mut s.flyer,
                &mut s.koi,
                &mut s.wild
            ));
            let bottom = s
                .animal(1)
                .rig()
                .parts()
                .nth(3)
                .unwrap()
                .cells
                .iter()
                .map(|c| c.center)
                .min_by(|a, b| a.y.total_cmp(&b.y))
                .unwrap();
            let f = s.actors[0].damage.fallen.as_mut().unwrap();
            let paw = f.h.part(3);
            let p = Segment {
                at: top + DVec3::Y * (0.88 * voxel_size()) - bottom,
                orientation: DQuat::IDENTITY,
            };
            f.bodies
                .restore_motion(paw, p, -DVec3::Y, DVec3::ZERO)
                .unwrap();
            let v = f.bodies.velocity(f.h.part(0));
            let initial = f.bodies.momentum(f.h, at).0;
            assert!(pair::exchange_fallen(
                &mut s.actors,
                &mut s.flyer,
                &mut s.koi,
                &mut s.wild
            ));
            let f = s.actors[0].damage.fallen.as_ref().unwrap();
            assert!(f.bodies.velocity(paw).y > -1.);
            assert_eq!(f.bodies.velocity(f.h.part(0)), v);
            let target = if broken {
                let f = s.actors[1].damage.fallen.as_ref().unwrap();
                f.bodies.momentum(f.h, at).0
            } else if fish {
                let k = &s.koi.as_ref().unwrap().swimmer;
                k.velocity() * k.mass()
            } else {
                let b = &s.flyer.as_ref().unwrap().bird;
                b.velocity() * b.mass()
            };
            assert!(target.y < 0.);
            assert!((f.bodies.momentum(f.h, at).0 + target).distance(initial) < 1e-9);
        }
    }

    #[test]
    fn blast_takes_over_and_loose_parts_remain_pickable() {
        let (world, scene) = fixture(true);
        let center = scene.flyer.as_ref().unwrap().bird.body().at;
        let mut mining = Mining::default();
        mining.companion.scene = Some(Box::new(scene));
        mining.blast_creature(&world, center - DVec3::Z * 0.4, 1.25);
        let s = mining.companion.scene.as_mut().unwrap();
        let f = s.actors[0].damage.fallen.as_ref().unwrap();
        let k = (1..f.bind.len())
            .find(|&k| !f.bodies.attached(f.h.part(k)))
            .unwrap();
        let at = f.bodies.pose(f.h.part(k)).at;
        let id = s.models[k].id;
        let site = mining.creature_site(Some(id), at).unwrap();
        let j = Vec3::X * 0.001;
        let dv = site.response(j);
        mining.transfer_to_creature(site, j, 0.);
        let after = mining.creature_site(Some(id), at).unwrap();
        assert!(after.velocity.distance(site.velocity + dv) < 1e-5);
    }
}
