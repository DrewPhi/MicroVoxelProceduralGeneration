//! Opt-in Earth ecology. The camera selects an initial habitat only.
//! Every member remains a native actor, including when the camera leaves.
use super::*;
use frontier_creatures::{
    checkpoint::{take, Motion},
    flock::{Flock, School},
    population::ecology::{Activity, Event, Role},
    swim::Swimmer,
};

pub(super) const FLOCK_ID: u64 = 0x1000;
pub(super) const SCHOOL_ID: u64 = 0x2000;
pub(super) const MAX_GROUP: usize = 12;
pub(super) const MAX_ACTORS: usize = MAX_WALKERS + 2 * MAX_GROUP;
const BIRDS: usize = 8;
const FISH: usize = 7;
pub(super) const SKY: u64 = 0x616972;
pub(super) const LAKE: u64 = 0x6c616b65;

pub(super) fn enabled() -> bool {
    static ENABLED: OnceLock<bool> = OnceLock::new();
    *ENABLED.get_or_init(|| std::env::var("FRONTIER_ECOLOGY").as_deref() == Ok("1"))
}

#[derive(Default)]
pub(super) struct Wildlife {
    pub enabled: bool,
    pub flock: Option<Flock>,
    pub school: Option<School>,
    pub birth: u64,
    // Collect across a fixed game step, then commit once through Mining.
    pub(super) bites: u64,
    pub(super) catches: u64,
    fleeing: u64,
    pursuing: u64,
}

impl Owner {
    pub(super) fn grouped(self) -> bool {
        matches!(self, Self::Flock(_) | Self::School(_))
    }
}
pub(super) fn assign(pack: &mut Population, id: u64, species: Species, home: DVec3) {
    if let Some(role) = role(species) {
        pack.set_ecology(id, role, home).expect("registered animal");
        if species == Species::Spider {
            pack.set_herd(id, 1).expect("spider brood");
        }
    }
}
pub(super) fn assign_actor(pack: &mut Population, id: u64, a: &Actor, home: DVec3) {
    if a.species != Species::Custom {
        assign(pack, id, a.species, home);
    } else if let Some(role) = a.role {
        pack.set_ecology(id, role, home)
            .expect("registered wild animal");
    }
}
pub(super) fn profile_role(
    species: Species,
    profile: Option<frontier_creatures::blueprint::Wildlife>,
) -> Option<Role> {
    use frontier_creatures::blueprint::Diet;
    if species == Species::Custom {
        return Some(match profile?.diet {
            Diet::Plants => Role::Grazer,
            Diet::Prey => Role::Hunter,
            Diet::Forage => Role::Prey,
        });
    }
    role(species)
}
pub(super) fn role(species: Species) -> Option<Role> {
    match species {
        Species::Meerkat | Species::Spider => Some(Role::Prey),
        Species::Deer => Some(Role::Grazer),
        Species::Fox => Some(Role::Hunter),
        _ => None,
    }
}

// A constructed leaf wall is not a meadow. Never consume player overrides.
pub(super) fn forage(world: &World, c: Cell) -> Material {
    if world.cell_overrides(c).0.is_some() {
        Material::Air
    } else {
        world.material(c)
    }
}

/// Recheck each candidate against the current world before it changes.
/// Multiple mouths can reach one leaf and a player may have replaced it
/// since the last perception step.
pub(super) fn validated_bites(
    world: &World,
    candidates: impl IntoIterator<Item = Cell>,
) -> Vec<Cell> {
    let mut cells: Vec<_> = candidates.into_iter().collect();
    cells.sort_unstable();
    cells.dedup();
    cells.retain(|&c| matches!(forage(world, c), Material::Leaf | Material::Flower));
    cells
}

/// Publish the validated cuts in one edit, before the world can change.
/// This lets dormant groups checkpoint first. The caller forwards the same
/// cells to Mining::terrain_changed to invalidate physical support.
pub(super) fn apply_bites(world: &mut World, cells: &[Cell]) {
    if !cells.is_empty() {
        world.set_batch(cells.iter().map(|&c| (c, Material::Air)));
    }
}

impl Wildlife {
    pub(super) fn bird(&self, i: usize) -> &Bird {
        &self.flock.as_ref().unwrap().birds[i]
    }
    pub(super) fn fish(&self, i: usize) -> &Swimmer {
        &self.school.as_ref().unwrap().fish[i]
    }
    pub(super) fn push(&mut self, owner: Owner, point: DVec3, impulse: DVec3) {
        match owner {
            Owner::Flock(i) => self.flock.as_mut().unwrap().birds[i].push(impulse),
            Owner::School(i) => self.school.as_mut().unwrap().fish[i].push(point, impulse),
            _ => unreachable!(),
        }
    }
    pub(super) fn disable(&mut self, owner: Owner) {
        match owner {
            Owner::Flock(i) => self.flock.as_mut().unwrap().set_active(i, false),
            Owner::School(i) => self.school.as_mut().unwrap().set_active(i, false),
            _ => {}
        }
    }
    pub(super) fn counts(&self) -> (usize, usize) {
        (
            self.flock.as_ref().map_or(0, |g| g.birds.len()),
            self.school.as_ref().map_or(0, |g| g.fish.len()),
        )
    }
    pub(super) fn step(
        &mut self,
        ground: &impl Terrain,
        air: Air<'_>,
        world: &World,
        surface: Option<&crate::voxel_waves::Surface>,
        water: &mut water::Aquatic,
        player: Option<(Cell, Cell)>,
        threat: Option<DVec3>,
        orders: &mut orders::Orders,
    ) {
        if let Some(group) = &mut self.flock {
            // The physical player hull is a contact obstacle. The visual
            // sensor must see the actual player through to the target.
            group.steer(&water.terrain(world, surface), threat);
            for i in 0..group.birds.len() {
                if !group.active(i) {
                    continue;
                }
                let d = group.command(i, orders.drive(Owner::Flock(i), 4.5));
                let bird = &mut group.birds[i];
                let flight = Flight {
                    mode: Mode::Flap,
                    velocity: d.velocity,
                    heading: d.heading,
                    wind: air.wind(bird.body().at).as_dvec3(),
                };
                #[cfg(test)]
                if cost::REFERENCE.get() {
                    bird.step(ground, flight);
                    continue;
                }
                let local = frontier_creatures::flock::LocalTerrain::new(ground, bird.body().at);
                bird.step(&local, flight);
            }
        }
        if let Some(group) = &mut self.school {
            group.steer(&water.terrain(world, surface), threat);
            for i in 0..group.fish.len() {
                if !group.active(i) {
                    continue;
                }
                let owner = Owner::School(i);
                let mut d = group.command(i, orders.drive(owner, 0.9));
                let fish = &mut group.fish[i];
                d.enabled = fish.wet() > 0.01;
                water.swim_member(owner, fish, world, player, surface, d);
            }
        }
    }

    pub(super) fn write(&self, out: &mut Vec<u8>) {
        let (birds, fish) = self.counts();
        birds.write_motion(out);
        fish.write_motion(out);
        self.birth.write_motion(out);
        self.bites.write_motion(out);
        self.catches.write_motion(out);
        self.fleeing.write_motion(out);
        self.pursuing.write_motion(out);
        if let Some(g) = &self.flock {
            g.write_motion(out);
        }
        if let Some(g) = &self.school {
            g.write_motion(out);
        }
    }
    pub(super) fn read(
        seed: u64,
        ticks: u64,
        src: &mut &[u8],
        custom: Option<&species::Definition>,
    ) -> crate::Result<Self> {
        let birds: usize = take(src)?;
        let fish: usize = take(src)?;
        let birth: u64 = take(src)?;
        if birds > MAX_GROUP || fish > MAX_GROUP || birth > ticks || (fish == 0 && birth != 0) {
            return Err("invalid wildlife population".into());
        }
        let mut wild = Self {
            enabled: true,
            birth,
            bites: take(src)?,
            catches: take(src)?,
            fleeing: take(src)?,
            pursuing: take(src)?,
            ..Default::default()
        };
        if birds > 0 {
            let mut g = if let Some(d) = custom {
                if birds != d.spec.group {
                    return Err("invalid custom flock size".into());
                }
                d.flight(seed ^ SKY, DVec3::ZERO, 0.)?
            } else {
                Flock::new(seed ^ SKY, birds, DVec3::ZERO, 0.)
            };
            g.read_motion(src)?;
            wild.flock = Some(g);
        }
        if fish > 0 {
            let mut g = if let Some(d) = custom {
                if fish != d.spec.group {
                    return Err("invalid custom school size".into());
                }
                d.school(seed ^ LAKE, DVec3::ZERO, 0., 1.)?
            } else {
                School::new(seed ^ LAKE, fish, DVec3::ZERO, 0.)
            };
            g.read_motion(src)?;
            wild.school = Some(g);
        }
        Ok(wild)
    }
}

impl Scene {
    pub(super) fn startle(&mut self, at: DVec3, radius: f64) {
        if !self.wild.enabled {
            return;
        }
        let _ = self.pack.startle(at, radius);
        if let Some(g) = &mut self.wild.flock {
            let _ = g.startle(at, radius);
        }
        if let Some(g) = &mut self.wild.school {
            let _ = g.startle(at, radius);
        }
    }
    pub(super) fn bird_for(&self, owner: Owner) -> &Bird {
        match owner {
            Owner::Flyer => &self.flyer.as_ref().unwrap().bird,
            Owner::Flock(i) => self.wild.bird(i),
            _ => unreachable!(),
        }
    }
    pub(super) fn swimmer(&self, owner: Owner) -> &Swimmer {
        match owner {
            Owner::Koi => &self.koi.as_ref().unwrap().swimmer,
            Owner::School(i) => self.wild.fish(i),
            _ => unreachable!(),
        }
    }
    pub(super) fn spawn_flock(&mut self, world: &World, camera: Camera, ground: &impl Terrain) {
        let (forward, right) = basis(camera);
        // Begin with a crossing, then a turn into the valley. The launch
        // bearing is the only camera-dependent input to the steering.
        let right = right * frontier_creatures::flock::circulation(world.seed() ^ SKY);
        let heading = (-right.z).atan2(right.x);
        for (distance, rise, count) in [(7.8, 1.25, BIRDS), (10., 2.8, BIRDS), (5., 1., 4)] {
            let at = camera.position + forward * distance + DVec3::Y * rise - right * 2.;
            let group = Flock::new(world.seed() ^ SKY, count, at, heading);
            if !group.birds.iter().all(|b| {
                b.rig().parts().zip(b.poses()).all(|(part, pose)| {
                    part.cells.iter().all(|v| {
                        voxel_grid()
                            .checked_cell(pose.point(v.center).to_array())
                            .is_some_and(|c| {
                                !world.contains_water(c) && !ground.material(c).is_blocking()
                            })
                    })
                })
            }) {
                continue;
            }
            for (i, b) in group.birds.iter().enumerate() {
                self.register(
                    Owner::Flock(i),
                    Species::Conure,
                    b.rig(),
                    b.body().at,
                    world.seed(),
                );
            }
            self.wild.flock = Some(group);
            return;
        }
    }
    pub(super) fn spawn_school(&mut self, world: &World, camera: Camera) {
        let (forward, right) = basis(camera);
        let right = right * frontier_creatures::flock::circulation(world.seed() ^ LAKE);
        let heading = (-right.z).atan2(right.x);
        let mut pages = crate::collision_cache::BedPages::default();
        for (distance, depth, count) in [
            (3.4, 0.3, FISH),
            (4.1, 0.8, FISH),
            (3., 1.25, 4),
            (2.5, 0.35, 3),
        ] {
            let at = camera.position + forward * distance - DVec3::Y * depth - right * 0.9;
            let group = School::new(world.seed() ^ LAKE, count, at, heading);
            if !group.fish.iter().all(|f| {
                f.rig().parts().zip(f.poses()).all(|(part, pose)| {
                    part.cells.iter().all(|v| {
                        voxel_grid()
                            .checked_cell(pose.point(v.center).to_array())
                            .is_some_and(|c| {
                                pages.sample_with(c, || world.material(c)) == Material::Water
                            })
                    })
                })
            }) {
                continue;
            }
            for (i, f) in group.fish.iter().enumerate() {
                self.register(
                    Owner::School(i),
                    Species::Koi,
                    f.rig(),
                    f.body().at,
                    world.seed(),
                );
            }
            self.wild.school = Some(group);
            self.wild.birth = self.ticks();
            return;
        }
    }
    // Drain in simulation order. Ecology mutates the same world seen by
    // the next frame, including the CPU queries and GPU edit journal.
    pub(super) fn collect_bites(&mut self, world: &World) -> Vec<Cell> {
        self.wild
            .take_captures(&mut self.pack, &mut self.actors, &mut self.orders);
        let candidates = std::iter::from_fn(|| self.pack.pop_event()).filter_map(|event| {
            if let Event::Bite { cell, .. } = event {
                Some(cell)
            } else {
                None
            }
        });
        let cells = validated_bites(world, candidates);
        self.wild.bites = self.wild.bites.saturating_add(cells.len() as u64);
        cells
    }

    pub(super) fn consume(&mut self, world: &mut World) -> Vec<Cell> {
        let cells = self.collect_bites(world);
        apply_bites(world, &cells);
        cells
    }
}

impl Wildlife {
    pub(super) fn transfer_prey(
        &mut self,
        pack: &mut Population,
        actors: &mut [Actor],
        orders: &mut orders::Orders,
        prey: u64,
    ) -> bool {
        if !damage::caught(actors, pack, prey) {
            return false;
        }
        orders.on_capture(prey);
        self.catches = self.catches.saturating_add(1);
        true
    }
    pub(super) fn take_captures(
        &mut self,
        pack: &mut Population,
        actors: &mut [Actor],
        orders: &mut orders::Orders,
    ) {
        while let Some((hunter, prey)) = pack.pop_capture() {
            if pack.activity(hunter).is_some() {
                self.transfer_prey(pack, actors, orders, prey);
            }
        }
    }
    pub(super) fn note_activity(&mut self, pack: &Population) {
        for (id, _) in pack.animals() {
            match pack.activity(id) {
                Some(Activity::Flee) => self.fleeing = self.fleeing.saturating_add(1),
                Some(Activity::Chase | Activity::Stalk) => {
                    self.pursuing = self.pursuing.saturating_add(1)
                }
                _ => {}
            }
        }
    }
}
impl Mining {
    pub(in crate::mining) fn startle_near_edit(&mut self, cells: &[Cell]) {
        if let Some(c) = cells.first() {
            let at = DVec3::from_array(c.center_m());
            let radius = (3. + (cells.len() as f64).sqrt()).min(20.);
            for s in self.companion.scenes_mut() {
                s.startle(at, radius);
            }
        }
    }
    pub(crate) fn wildlife_report(&self) -> Option<serde_json::Value> {
        let mut behaviors = Vec::new();
        let mut families = vec![];
        let (mut birds, mut fish, mut bites, mut catches, mut fleeing, mut pursuing) =
            (0usize, 0usize, 0u64, 0u64, 0u64, 0u64);
        if !self.companion.scenes().any(|s| s.wild.enabled) && self.companion.expedition.is_none() {
            return None;
        }
        for (i, s) in self.companion.scenes().enumerate() {
            let w = &s.wild;
            let (births, cuts, nest) = s.life.stats();
            families.push(serde_json::json!({"actors":s.actors.len(),"births":births,"dig_cuts":cuts,"nest_cells":nest,"custom":s.profile.is_some()}));
            let (b, f) = w.counts();
            birds += b;
            fish += f;
            bites = bites.saturating_add(w.bites);
            catches = catches.saturating_add(w.catches);
            fleeing = fleeing.saturating_add(w.fleeing);
            pursuing = pursuing.saturating_add(w.pursuing);
            for (id, _) in s.pack.animals() {
                if let Some(a) = s.pack.activity(id) {
                    behaviors
                        .push(serde_json::json!({"group":i,"id":id,"activity":format!("{a:?}")}));
                }
            }
        }
        let groups = self.companion.expedition.as_ref().map(|e| {
            e.live
                .keys()
                .map(|k| serde_json::json!({"x":k.x,"z":k.z,"habitat":format!("{:?}",k.habitat)}))
                .collect::<Vec<_>>()
        });
        let (offscreen_ticks, offscreen_cells) = self
            .companion
            .expedition
            .as_ref()
            .map_or((0, 0), |e| e.background_counts());
        Some(serde_json::json!({
            "offscreen_group_ticks":offscreen_ticks,"offscreen_grazed_cells":offscreen_cells,
            "families":families,
            "birds":birds,"fish":fish,"grazed_cells":bites,"captures":catches,
            "flee_actor_ticks":fleeing,"pursuit_actor_ticks":pursuing,"walkers":behaviors,
            "territories":groups,"sleeping":self.companion.expedition.as_ref().map_or(0,|e|e.sleeping.len())
        }))
    }
}

/// Observation changes only the display projection. The base camera,
/// interaction reach, streaming radius and physics stay in world units.
#[derive(Default)]
pub(crate) struct WildlifeLens(f32);
impl WildlifeLens {
    pub(crate) fn update(&mut self, held: bool, seconds: f32) {
        let step = seconds.max(0.) / 0.32;
        self.0 = (self.0 + if held { step } else { -step }).clamp(0., 1.);
    }
    pub(crate) fn magnification(&self) -> f32 {
        if self.0 == 0. {
            return 1.;
        }
        let t = self.0;
        6f32.powf(t * t * (3. - 2. * t))
    }
    pub(crate) fn view(&self, mut c: Camera) -> Camera {
        if self.0 != 0. {
            let half = (c.fov_y.to_radians() * 0.5).tan();
            c.fov_y = 2. * (half / self.magnification()).atan().to_degrees();
        }
        c
    }
}

#[test]
fn field_glasses_magnify_the_same_subject_at_any_base_fov() {
    for fov in [38., 60., 90.] {
        let mut base = Camera::fixture();
        base.fov_y = fov;
        let eye = base.position;
        let project = |c: Camera| {
            let p = c.matrix(eye, 16. / 9.) * (base.direction() * 300. + Vec3::Y * 2.).extend(1.);
            p.y / p.w
        };
        let mut lens = WildlifeLens::default();
        let start = project(base);
        for _ in 0..40 {
            let old = lens.magnification();
            lens.update(true, 0.01);
            assert!(lens.magnification() >= old);
        }
        let close = lens.view(base);
        assert!((project(close) / start - 6.).abs() < 0.001);
        assert_eq!(close.position, eye);
        assert_eq!(close.direction(), base.direction());
        assert_eq!(close.far, base.far);
        lens.update(false, 0.5);
        assert_eq!(lens.view(base).fov_y, fov);
    }
}
