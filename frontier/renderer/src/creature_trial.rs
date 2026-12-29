//! Opt-in Earth actors. One clock, separate wet and solid caches and one list of
//! native GPU proxies. The creature solvers retain all physical ownership.
//! Proxies never enter the rubble solver, inventory or saved terrain.
use super::*;
use crate::{aircraft::Air, collision_cache::CollisionCache, falling_body::FallingBody};
use frontier_creatures::{
    conure::{Bird, Flight, Mode},
    fox, individual_seed,
    population::{Behavior, Population},
    Animal, Rig, Terrain, PERIOD, TICK,
};
use frontier_world::{
    tree_felling::DetachedVoxelBody, vegetation::PlantVoxel, voxel_grid, VoxelGrid,
};
use std::{cell::RefCell, sync::OnceLock};

#[path = "creature_blueprint.rs"]
mod blueprint;
pub(crate) use blueprint::validate_creatures;
#[path = "creature_burrow.rs"]
mod burrow;
#[path = "creature_contact.rs"]
mod contact;
#[path = "creature_damage.rs"]
mod damage;
#[path = "creature_fish.rs"]
mod fish;
#[path = "creature_orders.rs"]
mod orders;
pub(super) use orders::Marker;
#[path = "creature_bounds.rs"]
mod bounds;
#[cfg(test)]
#[path = "creature_browse_tests.rs"]
mod browse_tests;
#[cfg(test)]
#[path = "creature_cost.rs"]
mod cost;
#[path = "creature_expedition.rs"]
mod expedition;
#[path = "creature_habitat.rs"]
mod habitat;
#[path = "creature_life.rs"]
mod life;
#[path = "creature_neighbors.rs"]
mod neighbors;
#[path = "creature_pair.rs"]
mod pair;
#[path = "creature_save.rs"]
mod save;
#[path = "creature_species.rs"]
mod species;
pub(crate) use species::wildlife_slot;
#[path = "creature_spawn.rs"]
mod spawn;
#[path = "creature_water.rs"]
mod water;
#[path = "creature_wildlife.rs"]
mod wildlife;
pub(crate) use expedition::expedition_enabled;
pub(crate) use habitat::expedition_view;
pub(crate) use wildlife::WildlifeLens;

#[derive(Clone, Copy, PartialEq)]
enum Presentation {
    Visible,
    PhysicsOnly,
}

#[derive(Clone, Copy, Default)]
struct Observer {
    walking: bool,
    danger: Option<DVec3>,
    player: Option<(Cell, Cell)>,
}

#[derive(Default)]
pub(super) struct Trial {
    scene: Option<Box<Scene>>,
    expedition: Option<Box<expedition::Expedition>>,
    retry: f32,
}

struct Flyer {
    bird: Bird,
    heading: f64,
    floor: Option<f64>,
    alert: f64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Species {
    Custom,
    Conure,
    Fox,
    Meerkat,
    Deer,
    Spider,
    Humanoid,
    Koi,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Owner {
    Flyer,
    Walker(u64),
    Flock(usize),
    School(usize),
    Koi,
}
// The first five entries are also the on-disk walker tags in FVMOBS01.
// The host chooses the builders. Ground contact and steering only see Rig.
const WALKERS: [(Species, &str, fn(u32) -> Rig); 5] = [
    (Species::Fox, "fox", fox),
    (
        Species::Meerkat,
        "meerkat",
        frontier_creatures::meerkat::rig,
    ),
    (Species::Deer, "deer", frontier_creatures::deer),
    (Species::Spider, "spider", frontier_creatures::spider),
    (
        Species::Humanoid,
        "humanoid",
        frontier_creatures::humanoid::rig,
    ),
];
fn walkers() -> &'static [Species] {
    static ROSTER: OnceLock<Vec<Species>> = OnceLock::new();
    ROSTER.get_or_init(|| {
        let Ok(names) = std::env::var("FRONTIER_WALKERS") else {
            return vec![Species::Fox; fox_count()];
        };
        names
            .split(',')
            .map(str::trim)
            .filter(|v| !v.is_empty())
            .take(MAX_WALKERS)
            .filter_map(|name| {
                if name == "custom" {
                    return Some(Species::Custom);
                }
                let entry = WALKERS.iter().find(|(_, key, _)| name == *key);
                if entry.is_none() {
                    eprintln!("Unknown walker {name}, skipping");
                }
                entry.map(|(s, _, _)| *s)
            })
            .collect()
    })
}
pub(crate) fn has_walkers() -> bool {
    !walkers().is_empty()
}
pub(crate) fn report_species() -> impl Iterator<Item = (&'static str, bool, Species)> {
    [
        ("conure", conure_enabled(), Species::Conure),
        ("koi", koi_enabled(), Species::Koi),
        (
            "custom",
            walkers().contains(&Species::Custom),
            Species::Custom,
        ),
    ]
    .into_iter()
    .chain(
        WALKERS
            .into_iter()
            .map(|(s, key, _)| (key, walkers().contains(&s), s)),
    )
}

struct Actor {
    role: Option<frontier_creatures::population::ecology::Role>,
    definition: Option<String>,
    species: Species,
    owner: Owner,
    parts: std::ops::Range<usize>,
    bounds: pair::Bounds,
    home: DVec3,
    returning: bool,
    damage: damage::Damage,
    caught: bool,
}
struct Scene {
    presentation: Presentation,
    profile: Option<frontier_creatures::blueprint::Wildlife>,
    life: life::Family,
    burrow: Option<burrow::Task>,
    orders: orders::Orders,
    flyer: Option<Flyer>,
    koi: Option<fish::Koi>,
    pack: Population,
    wild: wildlife::Wildlife,
    water: water::Aquatic,
    actors: Vec<Actor>,
    models: Vec<FallingBody>,
    offsets: Vec<DVec3>,
    scratch: Vec<frontier_creatures::Pose>,
    cache: spawn::GroundCache,
    bounds: bounds::Cache,
    clock: frontier_physics::Clock,
    disturbance: Option<(DVec3, u64)>,
}

// Cache only blocking cells. Water, optics and vegetation shading must
// continue using the full world. Cached pages track revision and lineage.
struct Ground<'a, F>(RefCell<F>, &'a World);
impl<F: FnMut(Cell) -> Option<Material>> Terrain for Ground<'_, F> {
    fn forage(&self, c: Cell) -> Material {
        wildlife::forage(self.1, c)
    }
    fn grid(&self) -> VoxelGrid {
        voxel_grid()
    }
    fn material(&self, c: Cell) -> Material {
        self.0.borrow_mut()(c).unwrap_or(Material::Air)
    }
}

fn linear(rgb: u32) -> [f32; 3] {
    [16, 8, 0].map(|shift| {
        let x = ((rgb >> shift) & 255) as f32 / 255.;
        if x <= 0.04045 {
            x / 12.92
        } else {
            ((x + 0.055) / 1.055).powf(2.4)
        }
    })
}

fn basis(camera: Camera) -> (DVec3, DVec3) {
    let (s, c) = f64::from(camera.yaw).sin_cos();
    let forward = DVec3::new(s, 0., c);
    (forward, forward.cross(DVec3::Y))
}

impl Flyer {
    fn spawn(world: &World, camera: Camera, ground: &impl Terrain) -> Option<Self> {
        let (forward, right) = basis(camera);
        let heading = (-right.z).atan2(right.x);
        let seed = world.seed() as u32 ^ 0x1de8_97ad;
        let controller = blueprint::Controller::Fly;
        let model = blueprint::configured(controller)
            .ok()?
            .map(|text| blueprint::model(controller, text, seed))
            .transpose()
            .ok()?;
        // Try open positions within the current view. Never carve a
        // spawn volume or move an existing bird to a new camera position.
        let mut bird = {
            [
                (3.8, -1., 0.),
                (3.4, 0.8, 0.65),
                (2.6, 0., 1.1),
                (2.1, 0., 0.),
            ]
            .into_iter()
            .find_map(|(ahead, side, rise)| {
                let at = camera.position + forward * ahead + right * side + DVec3::Y * rise;
                if world.contains_water(voxel_grid().checked_cell(at.to_array())?) {
                    return None;
                }
                let b = match model.as_ref() {
                    Some(rig) => Bird::from_rig(rig.clone(), at).ok()?,
                    None => Bird::new(seed, at),
                }
                .facing(heading);
                let free = b.rig().parts().zip(b.poses()).all(|(p, t)| {
                    p.cells.iter().all(|cell| {
                        voxel_grid()
                            .checked_cell(t.point(cell.center).to_array())
                            .is_some_and(|c| !ground.material(c).is_blocking())
                    })
                });
                free.then_some(b)
            })?
        };
        bird.push((right * 1.6 + DVec3::Y * 1.1) * bird.mass());

        Some(Self {
            bird,
            heading,
            floor: None,
            alert: 0.,
        })
    }
    fn step(
        &mut self,
        ground: &impl Terrain,
        camera: Camera,
        air: Air<'_>,
        walking: bool,
        tick: u64,
        steering: Option<frontier_creatures::Drive>,
    ) {
        if let Some(d) = steering {
            self.heading = d.heading;
            let wind = air.wind(self.bird.body().at).as_dvec3();
            let goal = Flight::from_drive(d, wind, self.bird.grounded());
            self.bird.step(ground, goal);
            return;
        }
        let (forward, right) = basis(camera);
        // Approach within arm's reach on the near side of the orbit
        // only when there is a physical walker.
        let (ahead, width, depth) = if walking {
            (3., 1.25, 1.43)
        } else {
            (4.2, 1.7, 0.9)
        };
        let aim = camera.position
            + forward * ahead
            + DVec3::Y * (camera.pitch.sin() as f64 * 3.).clamp(-0.8, 1.6);
        let p = self.bird.body().at;
        // Ask for a loiter velocity in front of the walker. Neither
        // the position nor orientation is constrained to that orbit.
        let phase = tick as f64 * TICK * 1.24 - 0.85;
        let (s, c) = phase.sin_cos();
        let mut target = aim + right * (s * width) + forward * (c * depth);
        if tick % 12 == 0 {
            let ahead = p + self.bird.velocity().with_y(0.) * 0.32;
            self.floor = ground.floor(ahead, 0.18, 1.25);
        }
        if let Some(y) = self.floor {
            target.y = target.y.max(y + 1.15);
        }
        let tangent = (right * (c * width) - forward * (s * depth)) * 1.24;
        let mut v = ((target - p) * 1.65 + tangent).clamp_length_max(7.2);
        if self.alert > 0. {
            let away = (p - camera.position).with_y(0.).normalize_or_zero();
            v = v.lerp(away * 4.5 + DVec3::Y * 2.4, (self.alert * 4.).min(1.));
            self.alert = (self.alert - TICK).max(0.);
        }
        v.y = v.y.clamp(-2.4, 2.5);
        if v.with_y(0.).length_squared() > 0.16 {
            self.heading = (-v.z).atan2(v.x);
        }
        self.bird.step(
            ground,
            Flight {
                mode: Mode::Flap,
                velocity: v,
                heading: self.heading,
                wind: air.wind(p).as_dvec3(),
            },
        );
    }
}

impl Scene {
    fn empty(world: &World) -> Self {
        Self::seeded(world.seed())
    }
    fn seeded(seed: u64) -> Self {
        Self {
            presentation: Presentation::Visible,
            profile: None,
            life: Default::default(),
            burrow: None,
            orders: Default::default(),
            water: Default::default(),
            flyer: None,
            koi: None,
            pack: Population::new(seed),
            wild: Default::default(),
            actors: Vec::new(),
            models: Vec::new(),
            offsets: Vec::new(),
            scratch: Vec::new(),
            cache: spawn::GroundCache::default(),
            bounds: Default::default(),
            clock: Default::default(),
            disturbance: None,
        }
    }
    #[cfg(test)]
    fn spawn(world: &World, camera: Camera, fly: bool, count: usize, swim: bool) -> Option<Self> {
        Self::spawn_roster(world, camera, fly, &vec![Species::Fox; count], swim)
    }
    #[cfg(test)]
    fn spawn_roster(
        world: &World,
        camera: Camera,
        fly: bool,
        roster: &[Species],
        swim: bool,
    ) -> Option<Self> {
        Self::spawn_with(world, camera, fly, roster, swim, false)
    }
    fn spawn_with(
        world: &World,
        camera: Camera,
        fly: bool,
        roster: &[Species],
        swim: bool,
        ecology: bool,
    ) -> Option<Self> {
        let count = roster.len().min(MAX_WALKERS);
        let mut scene = Self::empty(world);
        scene.wild.enabled = ecology;
        if fly || count > 0 {
            let mut cache = spawn::GroundCache::default();
            let ground = Ground(RefCell::new(cache.begin(world, count)), world);
            if fly && ecology {
                scene.spawn_flock(world, camera, &ground);
            } else if fly {
                if let Some(f) = Flyer::spawn(world, camera, &ground) {
                    scene.register(
                        Owner::Flyer,
                        Species::Conure,
                        f.bird.rig(),
                        f.bird.body().at,
                        world.seed(),
                    );
                    scene.actors.last_mut().unwrap().definition =
                        blueprint::configured(blueprint::Controller::Fly)
                            .ok()?
                            .map(str::to_owned);
                    scene.flyer = Some(f);
                }
            }
            for (index, &species) in roster.iter().take(count).enumerate() {
                let id = index as u64 + 1;
                let (rig, definition) =
                    blueprint::build(species, individual_seed(world.seed(), id)).ok()?;
                if let Some(animal) =
                    spawn::on_ground(world, camera, &ground, id, &scene.actors, rig)
                {
                    scene.register(
                        Owner::Walker(id),
                        species,
                        animal.rig(),
                        animal.body().at,
                        world.seed(),
                    );
                    scene.actors.last_mut().unwrap().definition = definition;
                    let home = animal.body().at;
                    scene.pack.insert(id, animal).expect("unique actor id");
                    if ecology {
                        wildlife::assign(&mut scene.pack, id, species, home);
                    }
                }
            }
            drop(ground);
            scene.cache = cache;
        }
        if swim {
            scene.spawn_fish(world, camera);
        }
        if scene.actors.is_empty() {
            return None;
        }
        scene.publish();
        Some(scene)
    }

    fn spawn_fish(&mut self, world: &World, camera: Camera) {
        if self.wild.enabled {
            self.spawn_school(world, camera);
            return;
        }
        if let Some(koi) = fish::Koi::spawn(world, camera, self.ticks(), &self.actors) {
            self.register(
                Owner::Koi,
                Species::Koi,
                koi.swimmer.rig(),
                koi.swimmer.body().at,
                world.seed(),
            );
            self.actors.last_mut().unwrap().definition =
                blueprint::configured(blueprint::Controller::Swim)
                    .ok()
                    .flatten()
                    .map(str::to_owned);
            self.koi = Some(koi);
        }
    }

    fn register(&mut self, owner: Owner, species: Species, rig: &Rig, home: DVec3, seed: u64) {
        self.bind(owner, species, rig, home, seed, Presentation::Visible);
    }

    fn bind(
        &mut self,
        owner: Owner,
        species: Species,
        rig: &Rig,
        home: DVec3,
        seed: u64,
        presentation: Presentation,
    ) {
        // Background physics needs the part indices and contact bounds,
        // but none of the per-voxel rendering data. Never publish this
        // scene directly. Promotion rebuilds the presentation from scratch.
        let first = self.actors.last().map_or(0, |a| a.parts.end);
        let parts = first..first + rig.parts().count();
        if presentation == Presentation::Visible {
            debug_assert_eq!(first, self.models.len());
            // Every part has its own lattice origin. Preserve half-cell
            // offsets and joint locations before quantizing the integer deltas.
            for p in rig.parts() {
                let offset = p.cells[0].center;
                let voxels = p
                    .cells
                    .iter()
                    .map(|b| {
                        let [x, y, z] = ((b.center - offset) / rig.pitch)
                            .round()
                            .as_i64vec3()
                            .to_array();
                        PlantVoxel {
                            cell: Cell { x, y, z },
                            material: Material::Wood,
                            color: linear(b.rgb),
                        }
                    })
                    .collect();
                let model = FallingBody::new(
                    DetachedVoxelBody {
                        pivot: Cell { x: 0, y: 0, z: 0 },
                        module: None,
                        voxels,
                    },
                    Vec3::ZERO,
                    seed,
                );
                self.models.push(model);
                self.offsets.push(offset);
            }
        }
        self.actors.push(Actor {
            role: wildlife::profile_role(species, self.profile),
            definition: None,
            owner,
            species,
            parts,
            bounds: pair::Bounds::new(rig),
            home,
            returning: false,
            damage: Default::default(),
            caught: false,
        });
    }

    fn animal(&self, id: u64) -> &Animal {
        self.pack
            .animals()
            .find(|(k, _)| *k == id)
            .map(|(_, a)| a)
            .or_else(|| {
                self.actors
                    .iter()
                    .find(|a| a.owner == Owner::Walker(id))?
                    .damage
                    .walker()
            })
            .expect("registered walker")
    }

    fn publish(&mut self) {
        // One buffer shared by the entire group, sized by the largest rig.
        // The renderer consumes each pose before the next actor overwrites it.
        let mut poses = std::mem::take(&mut self.scratch);
        for actor in &self.actors {
            if actor.damage.publish(
                &mut self.models[actor.parts.clone()],
                &self.offsets[actor.parts.clone()],
            ) {
                continue;
            }
            let (center, v, w) = match actor.owner {
                Owner::Flyer | Owner::Flock(_) => {
                    let b = self.bird_for(actor.owner);
                    b.poses_into(&mut poses);
                    (b.body().at, b.velocity(), DVec3::ZERO)
                }
                Owner::Koi | Owner::School(_) => {
                    let a = self.swimmer(actor.owner);
                    a.poses_into(&mut poses);
                    (a.center(), a.velocity(), a.spin())
                }
                Owner::Walker(id) => {
                    let a = self.animal(id);
                    a.poses_into(&mut poses);
                    (a.body().at, a.velocity(), a.spin())
                }
            };
            debug_assert_eq!(actor.parts.len(), poses.len());
            for (i, p) in actor.parts.clone().zip(&poses) {
                let model = &mut self.models[i];
                model.set_model_pose(p.point(self.offsets[i]), p.orientation.as_quat());
                model.set_model_twist(center, v, w);
            }
        }
        self.scratch = poses;
    }

    fn ticks(&self) -> u64 {
        self.clock.tick / PERIOD
    }
    fn display_name(&self, actor: &Actor) -> String {
        if actor.definition.is_none() {
            return format!("{:?}", actor.species);
        }
        let rig = match actor.owner {
            Owner::Walker(id) => self.animal(id).rig(),
            Owner::Flyer | Owner::Flock(_) => self.bird_for(actor.owner).rig(),
            Owner::Koi | Owner::School(_) => self.swimmer(actor.owner).rig(),
        };
        rig.trunk.name.clone()
    }

    #[cfg(test)]
    fn advance(
        &mut self,
        world: &World,
        camera: Camera,
        dt: f32,
        air: Air<'_>,
        walker: Option<&mut crate::walking::WalkingCamera>,
    ) {
        self.advance_wet(world, camera, dt, air, walker, None);
    }
    fn advance_wet(
        &mut self,
        world: &World,
        camera: Camera,
        dt: f32,
        air: Air<'_>,
        walker: Option<&mut crate::walking::WalkingCamera>,
        surface: Option<&crate::voxel_waves::Surface>,
    ) {
        let start = self.ticks();
        let steps = self.clock.advance(dt, PERIOD);
        if steps == 0 {
            return;
        }
        let observer = self.begin_frame(world, walker);
        self.solve_range(world, camera, air, surface, start..start + steps, observer);
        self.publish();
    }
    // Contact and water bookkeeping belong to the frame, even when
    // neighboring populations have to solve one tick at a time.
    fn begin_frame(
        &mut self,
        world: &World,
        walker: Option<&mut crate::walking::WalkingCamera>,
    ) -> Observer {
        let walking = walker.is_some();
        let danger = walker
            .as_ref()
            .and_then(|w| w.physical_eye())
            .map(|eye| DVec3::from_array(eye) - DVec3::Y * 0.5);
        let player = walker.and_then(|w| self.contact_walker(w));
        self.water.begin(world);
        Observer {
            walking,
            danger,
            player,
        }
    }
    fn solve_range(
        &mut self,
        world: &World,
        camera: Camera,
        air: Air<'_>,
        surface: Option<&crate::voxel_waves::Surface>,
        ticks: std::ops::Range<u64>,
        Observer {
            walking,
            danger,
            player,
        }: Observer,
    ) {
        let disabled = |owner| {
            self.actors
                .iter()
                .any(|a| a.owner == owner && a.damage.active())
        };
        let (skip_bird, skip_fish) = (disabled(Owner::Flyer), disabled(Owner::Koi));
        if let Some(k) = self.koi.as_mut().filter(|_| !skip_fish) {
            // A solitary swimmer never needs a solid-only world snapshot.
            if self.actors.len() == 1 {
                for tick in ticks {
                    k.step(
                        world,
                        player,
                        tick,
                        surface,
                        &mut self.water,
                        self.orders.drive(Owner::Koi, 0.9),
                    );
                }
                return;
            }
        }
        {
            let ground = Ground(
                RefCell::new(self.cache.begin(world, self.actors.len())),
                world,
            );
            let ground = self.bounds.begin(world, &ground);
            // Keep the transient walking hull out of cached terrain. The
            // sight ray to a walker must only test intervening obstacles.
            let flight_ground = Ground(
                RefCell::new(|c: Cell| {
                    if player.is_some_and(|(lo, hi)| {
                        c.x >= lo.x
                            && c.x < hi.x
                            && c.y >= lo.y
                            && c.y < hi.y
                            && c.z >= lo.z
                            && c.z < hi.z
                    }) {
                        Some(Material::Wood)
                    } else {
                        let m = ground.material(c);
                        m.is_blocking().then_some(m)
                    }
                }),
                world,
            );
            for tick in ticks {
                if let Some(f) = self.flyer.as_mut().filter(|_| !skip_bird) {
                    f.step(
                        &flight_ground,
                        camera,
                        air,
                        walking,
                        tick,
                        self.orders.drive(Owner::Flyer, 4.5),
                    );
                }
                if let Some(k) = self.koi.as_mut().filter(|_| !skip_fish) {
                    k.step(
                        world,
                        player,
                        tick,
                        surface,
                        &mut self.water,
                        self.orders.drive(Owner::Koi, 0.9),
                    );
                }
                let threat = self
                    .disturbance
                    .filter(|(_, until)| tick < *until)
                    .map(|(p, _)| p)
                    .or(danger);
                if self.wild.enabled {
                    self.wild.step(
                        &flight_ground,
                        air,
                        world,
                        surface,
                        &mut self.water,
                        player,
                        threat,
                        &mut self.orders,
                    );
                }
                if !self.pack.is_empty() {
                    if !self.wild.enabled && tick % 240 == 0 {
                        spawn::roam(&mut self.pack, &mut self.actors);
                    }
                    if self.orders.active() {
                        // Plan on the current edited water volume. Temporary
                        // capillary waves only affect physical propulsion.
                        let terrain = self.water.terrain(world, None);
                        self.orders.step(&mut self.pack, world, &terrain);
                    }
                    self.water
                        .step_pack(&mut self.pack, world, &ground, threat, surface);
                    if let Some(f) = self.flyer.as_mut().filter(|_| !skip_bird) {
                        if pair::exchange(&mut f.bird, &mut self.pack, &self.actors) {
                            f.alert = 0.45;
                            self.disturbance = Some((f.bird.body().at, tick + 120));
                        }
                    }
                }
                if let Some(k) = self.koi.as_mut().filter(|_| !skip_fish) {
                    if pair::exchange_fish(
                        k,
                        self.flyer.as_mut().filter(|_| !skip_bird),
                        &mut self.pack,
                        &self.actors,
                    ) {
                        self.disturbance = Some((k.swimmer.body().at, tick + 120));
                    }
                }
                if self.wild.enabled {
                    pair::exchange_groups(&self.actors, &mut self.wild, &mut self.pack);
                    self.wild.note_activity(&self.pack);
                }
                pair::exchange_fallen(
                    &mut self.actors,
                    &mut self.flyer,
                    &mut self.koi,
                    &mut self.wild,
                );
                damage::step(
                    &mut self.actors,
                    self.wild.enabled,
                    &mut self.pack,
                    &ground,
                    &mut self.water,
                    world,
                    surface,
                );
                // Transfer after both solvers have run. The new body starts
                // integrating next tick even if several ticks share a frame.
                if self.wild.enabled {
                    self.wild
                        .take_captures(&mut self.pack, &mut self.actors, &mut self.orders);
                }
            }
        }
    }
}

pub(crate) fn conure_enabled() -> bool {
    static ENABLED: OnceLock<bool> = OnceLock::new();
    *ENABLED.get_or_init(|| std::env::var("FRONTIER_CONURE").as_deref() == Ok("1"))
}
pub(crate) fn koi_enabled() -> bool {
    static ENABLED: OnceLock<bool> = OnceLock::new();
    *ENABLED.get_or_init(|| std::env::var("FRONTIER_KOI").as_deref() == Ok("1"))
}
const MAX_WALKERS: usize = 16;
pub(crate) fn fox_count() -> usize {
    static COUNT: OnceLock<usize> = OnceLock::new();
    *COUNT.get_or_init(|| {
        std::env::var("FRONTIER_FOX")
            .ok()
            .and_then(|s| s.parse().ok())
            .unwrap_or(0)
            .min(MAX_WALKERS)
    })
}

impl Mining {
    pub(crate) fn creature_trial(
        &mut self,
        world: &mut World,
        camera: Camera,
        streaming_view: Option<(Camera, f32)>,
        dt: f32,
        air: Air<'_>,
        mut walker: Option<&mut crate::walking::WalkingCamera>,
        surface: Option<&crate::voxel_waves::Surface>,
    ) {
        if !world.is_highlands() || dt <= 0. {
            return;
        }
        if self.companion.expedition.is_some()
            || (self.companion.scene.is_none() && expedition_enabled())
        {
            let e = self
                .companion
                .expedition
                .get_or_insert_with(expedition::Expedition::configured);
            if let Some((view, aspect)) = streaming_view {
                e.stream(world, view, aspect);
            }
            let edits = e.advance(world, camera, dt, air, walker, surface);
            if !edits.is_empty() {
                self.terrain_changed(world, edits, Vec3::ZERO);
            }
            return;
        }
        let (fly, roster, swim) = (conure_enabled(), walkers(), koi_enabled());
        if self.companion.scene.is_none() && !fly && roster.is_empty() && !swim {
            return;
        }
        if self.step_burrow(world, camera, dt, walker.as_deref_mut()) {
            return;
        }
        if self.companion.scene.is_none() {
            self.companion.retry -= dt;
            if self.companion.retry > 0. {
                return;
            }
            self.companion.retry = 1.;
            self.companion.scene =
                Scene::spawn_with(world, camera, fly, roster, swim, wildlife::enabled())
                    .map(Box::new);
        }
        if let Some(scene) = &mut self.companion.scene {
            if swim && scene.koi.is_none() && scene.wild.school.is_none() {
                self.companion.retry -= dt;
                if self.companion.retry <= 0. {
                    self.companion.retry = 1.;
                    scene.spawn_fish(world, camera);
                    if scene.koi.is_some() || scene.wild.school.is_some() {
                        scene.publish();
                    }
                }
            }
            scene.advance_wet(world, camera, dt, air, walker, surface);
            if scene.wild.enabled {
                let cells = scene.consume(world);
                if !cells.is_empty() {
                    self.terrain_changed(world, cells, Vec3::ZERO);
                }
            }
        }
    }
    pub(crate) fn creature_models(&self) -> impl Iterator<Item = &FallingBody> {
        self.creature_model_groups().flatten()
    }
    pub(crate) fn creature_model_groups(&self) -> impl Iterator<Item = &[FallingBody]> {
        self.companion.scenes().map(|s| s.models.as_slice())
    }
    pub(crate) fn has_creatures(&self) -> bool {
        self.companion.scenes().any(|s| !s.models.is_empty())
    }
    pub(crate) fn creature_condition(&self, species: Species) -> (usize, usize, usize) {
        let mut total = (0, 0, 0);
        for s in self.companion.scenes() {
            for a in s.actors.iter().filter(|a| a.species == species) {
                let (weak, cut) = a.damage.counts();
                total.0 += weak;
                total.1 += cut;
                if let Owner::Walker(id) = a.owner {
                    total.2 += usize::from(s.pack.swimming(id));
                }
            }
        }
        total
    }
    /// Count native parts across all loaded groups and report the oldest
    /// native solver age. Queued ecological time is tracked separately.
    pub(crate) fn creature_stats(&self, species: Species) -> (usize, u64) {
        let (mut count, mut age) = (0, 0);
        for s in self.companion.scenes() {
            let n: usize = s
                .actors
                .iter()
                .filter(|a| a.species == species)
                .map(|a| a.parts.len())
                .sum();
            if n > 0 {
                count += n;
                let birth = if species == Species::Koi {
                    s.koi.as_ref().map_or(s.wild.birth, |k| k.birth)
                } else {
                    0
                };
                age = age.max(s.ticks() - birth);
            }
        }
        (count, age)
    }
    pub(crate) fn creature_names(&self, species: Species) -> Vec<String> {
        self.companion
            .scenes()
            .flat_map(|s| {
                s.actors
                    .iter()
                    .filter(|a| a.species == species)
                    .map(move |a| s.display_name(a))
            })
            .collect()
    }
    pub(crate) fn creature_positions(&self, species: Species) -> Vec<[f64; 3]> {
        self.companion
            .scenes()
            .flat_map(|s| {
                s.actors
                    .iter()
                    .filter(|a| a.species == species)
                    .map(move |a| {
                        a.damage
                            .position()
                            .unwrap_or_else(|| match a.owner {
                                Owner::Walker(id) => s.animal(id).body().at,
                                Owner::Flyer | Owner::Flock(_) => s.bird_for(a.owner).body().at,
                                Owner::Koi | Owner::School(_) => s.swimmer(a.owner).body().at,
                            })
                            .to_array()
                    })
            })
            .collect()
    }
}

#[cfg(test)]
#[path = "creature_tests.rs"]
mod tests;
