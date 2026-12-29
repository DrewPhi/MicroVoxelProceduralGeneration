//! Creature loads use the same native cells as the Earth water solver.
//! Read a single published surface, accumulate impulses, then return them
//! after all actors have integrated. No earlier actor can stir its own
//! incident water or change what another actor sees in the same frame.
use super::*;
use crate::{
    collision_cache::BedPages,
    voxel_waves::{Surface, ACTIVE_DEPTH_M, MAX_LIFT},
};
use frontier_creatures::{swim::Swimmer, Drive};
use frontier_world::EditCursor;

/// Conservative closed AABB in metres. Unedited Highlands water is below
/// sea level. A false result still needs exact pose sampling to decide
/// wet contact. Includes live fluids, waves and streams.
pub(super) fn dry_box(world: &World, surface: Option<&Surface>, lo: DVec3, hi: DVec3) -> bool {
    if !(world.is_highlands() || world.is_empty_source())
        || world.topology_base_cells().is_some()
        || !lo.cmple(hi).all()
    {
        return false;
    }
    let (Some(low), Some(high)) = (
        voxel_grid().checked_cell(lo.to_array()),
        voxel_grid().checked_cell(hi.to_array()),
    ) else {
        return false;
    };
    let crest = surface.map_or(0, |s| s.ocean.field.limit() + MAX_LIFT);
    (world.is_empty_source() || low.y >= i64::from(crest))
        && !world.may_touch_live_water(low, high)
        && surface.is_none_or(|s| !s.touches(low, high))
}

#[derive(Default)]
struct Cells {
    bed: BedPages,
    cursor: Option<EditCursor>,
    moving: BedPages,
}

impl Cells {
    fn begin(&mut self, world: &World) {
        if let Some(cursor) = &self.cursor {
            match world.edit_candidates(cursor) {
                Some(edits) => {
                    for c in edits {
                        self.bed.invalidate(c);
                    }
                }
                None => self.bed.clear(),
            }
        }
        self.cursor = Some(world.edit_cursor());
        // A wave or moving dry compartment need not change world revision.
        self.moving.clear();
    }
}

pub(super) struct Wet<'a> {
    cells: RefCell<&'a mut Cells>,
    world: &'a World,
    surface: Option<&'a Surface>,
    player: Option<(Cell, Cell)>,
}
impl Terrain for Wet<'_> {
    fn forage(&self, c: Cell) -> Material {
        wildlife::forage(self.world, c)
    }
    fn grid(&self) -> VoxelGrid {
        voxel_grid()
    }
    fn material(&self, c: Cell) -> Material {
        if self.player.is_some_and(|(lo, hi)| {
            c.x >= lo.x && c.x < hi.x && c.y >= lo.y && c.y < hi.y && c.z >= lo.z && c.z < hi.z
        }) {
            return Material::Wood;
        }
        let mut pages = self.cells.borrow_mut();
        let Cells { bed, moving, .. } = &mut **pages;
        let Some(s) = self.surface else {
            return bed.sample_with(c, || self.world.material(c));
        };
        moving.sample_with(c, || {
            let m = bed.sample_with(c, || self.world.material(c));
            if !matches!(m, Material::Air | Material::Water) {
                return m;
            }
            if s.dry_hull
                .as_ref()
                .is_some_and(|h| h.contains(DVec3::from_array(c.center_m())))
            {
                return Material::Air;
            }
            match s.occupancy(c) {
                Some(true) => Material::Water,
                Some(false) => Material::Air,
                None => m,
            }
        })
    }
}

struct Layer {
    stage: f64,
    head: f64,
    weight: f64,
}
impl<'a> Wet<'a> {
    fn new(cells: &'a mut Cells, world: &'a World, surface: Option<&'a Surface>) -> Self {
        Self {
            cells: RefCell::new(cells),
            world,
            surface,
            player: None,
        }
    }
    // Follow only the connected column through the actual immersed point.
    // A roof, buried aquifer, drained cell or unrelated perched basin cannot
    // feed the nearest surveyed surface. Four decay lengths bound the scan.
    fn layer(&self, p: DVec3) -> Option<Layer> {
        let s = self.surface?;
        let c = self.grid().checked_cell(p.to_array())?;
        if self.material(c) != Material::Water {
            return None;
        }
        let dx = self.grid().size_m();
        let h = f64::from(ACTIVE_DEPTH_M);
        let end = c.y + (4. * h / dx).ceil() as i64;
        for y in c.y + 1..=end {
            let a = Cell { y, ..c };
            match self.material(a) {
                Material::Water => continue,
                Material::Air
                    if !s
                        .dry_hull
                        .as_ref()
                        .is_some_and(|h| h.contains(DVec3::from_array(a.center_m()))) => {}
                _ => return None,
            }
            let head = y as f64 * dx;
            let stage = s.coupled_stage(self.world, p, head)?;
            if (s.stage(p, Some(stage))? - head).abs() > 0.5 * dx {
                return None;
            }
            // Approximate the pressure mode by an exponential with depth
            // scale H. Use the same coefficient for interpolation of wave
            // velocities and projection of the opposite momentum. The
            // taper reaches zero exactly at the scan limit.
            let tail = (-4.0_f64).exp();
            let weight = (((p.y - head) / h).exp() - tail) / (1. - tail);
            return (weight > 0.).then_some(Layer {
                stage,
                head,
                weight,
            });
        }
        None
    }

    pub(super) fn current(&self, at: DVec3) -> DVec3 {
        let medium = crate::medium::Water {
            world: self.world,
            surface: self.surface,
        };
        let c = Cell::from_meters(at.to_array());
        if self.material(c) != Material::Water {
            return DVec3::ZERO;
        }
        if let Some(s) = self.surface {
            if s.stream.cells.binary_search(&c).is_ok() {
                return medium.incident(at, 0.).as_dvec3();
            }
            if let Some(layer) = self.layer(at) {
                let mut v = medium.current(at, layer.stage).as_dvec3();
                // Replace the shallow interpolation used for surface
                // contacts with the same depth projection as the wake.
                if crate::physics::enabled() {
                    v -= s.wake_current(at, layer.stage).as_dvec3();
                    v += s
                        .wake_current(at.with_y(layer.head), layer.stage)
                        .as_dvec3()
                        * layer.weight;
                }
                return v;
            }
        }
        DVec3::ZERO
    }
}

/// A part may submit many submerged intersections per tick. Coalesce
/// adjacent ones by impulse magnitude, without cancelling the opposite
/// kicks from left/right paws or from the tail and trunk.
struct Bin {
    owner: Owner,
    part: usize,
    point: DVec3,
    weight: f64,
    impulse: DVec3,
}
#[derive(Default)]
struct Wakes(Vec<Bin>);
impl Wakes {
    fn add(&mut self, owner: Owner, part: usize, at: DVec3, j: DVec3) {
        let w = j.length();
        if !(w > 0. && w.is_finite() && at.is_finite()) {
            return;
        }
        let radius = 2. * voxel_size();
        if let Some(bin) = self.0.iter_mut().rev().find(|b| {
            b.owner == owner && b.part == part && b.point.distance_squared(at) < radius * radius
        }) {
            bin.weight += w;
            bin.point += (at - bin.point) * (w / bin.weight);
            bin.impulse += j;
        } else {
            self.0.push(Bin {
                owner,
                part,
                point: at,
                weight: w,
                impulse: j,
            });
        }
    }
}

#[derive(Default)]
pub(super) struct Aquatic {
    cells: Cells,
    wakes: Wakes,
}

impl Aquatic {
    pub(super) fn begin(&mut self, world: &World) {
        self.cells.begin(world);
        self.wakes.0.clear();
    }
    pub(super) fn terrain<'a>(
        &'a mut self,
        world: &'a World,
        surface: Option<&'a Surface>,
    ) -> Wet<'a> {
        Wet::new(&mut self.cells, world, surface)
    }
    pub(super) fn react(&mut self, owner: Owner, part: usize, position: DVec3, impulse: DVec3) {
        self.wakes.add(owner, part, position, impulse);
    }
    pub(super) fn swim(
        &mut self,
        a: &mut Swimmer,
        world: &World,
        player: Option<(Cell, Cell)>,
        surface: Option<&Surface>,
        drive: Drive,
    ) {
        self.swim_member(Owner::Koi, a, world, player, surface, drive)
    }
    pub(super) fn swim_member(
        &mut self,
        owner: Owner,
        a: &mut Swimmer,
        world: &World,
        player: Option<(Cell, Cell)>,
        surface: Option<&Surface>,
        drive: Drive,
    ) {
        let mut water = Wet::new(&mut self.cells, world, surface);
        water.player = player;
        a.set_current(water.current(a.center()));
        #[cfg(test)]
        if cost::REFERENCE.get() {
            a.step_with_reactions(&water, drive, |r| {
                self.wakes.add(owner, r.part, r.at, r.dynamic)
            });
            return;
        }
        let local = frontier_creatures::flock::LocalTerrain::new(&water, a.center());
        a.step_with_reactions(&local, drive, |r| {
            self.wakes.add(owner, r.part, r.at, r.dynamic)
        });
    }

    pub(super) fn step_pack(
        &mut self,
        pack: &mut Population,
        world: &World,
        ground: &impl Terrain,
        threat: Option<DVec3>,
        surface: Option<&Surface>,
    ) {
        let water = Wet::new(&mut self.cells, world, surface);
        pack.step_near_water(
            &water,
            ground,
            threat,
            |_, lo, hi| !dry_box(world, surface, lo, hi),
            |_, p| water.current(p),
            |id, r| {
                self.wakes.add(Owner::Walker(id), r.part, r.at, r.dynamic);
            },
        );
    }

    fn flush(&mut self, world: &World, surface: &mut Surface) {
        if self.wakes.0.is_empty() {
            return;
        }
        // Edits and impacts may have intervened since sampling.
        surface.observe(world);
        self.cells.begin(world);
        for bin in self.wakes.0.drain(..) {
            let Some(layer) = Wet::new(&mut self.cells, world, Some(surface)).layer(bin.point)
            else {
                continue;
            };
            let momentum = (bin.impulse * layer.weight).as_vec3();
            surface.push(
                world,
                bin.point.with_y(layer.stage),
                layer.stage,
                momentum,
                2. * voxel_size(),
            );
        }
    }
}

impl Mining {
    pub(crate) fn creature_wakes(&mut self, world: &World, surface: &mut Surface) {
        for s in self.companion.scenes_mut() {
            s.water.flush(world, surface);
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    fn calm() -> Air<'static> {
        Air {
            frame: None,
            fraction: 0.,
            fallback: Vec3::ZERO,
        }
    }

    #[test]
    fn earth_swimmer_drives_a_measurable_wake_and_feels_it_on_the_next_step() {
        if !frontier_world::volume_fbm::earth::enabled() {
            return;
        }
        let world = crate::highlands::world(44);
        let mut camera = Camera::fixture();
        camera.set_explicit_pose(
            Some([-12976., -0.56, 45056.]),
            Some([-12976., -0.66, 45059.2]),
        );
        let spawn = || Scene::spawn(&world, camera, false, 0, true).unwrap();
        let mut ghost = spawn();
        let mut live = Mining::default();
        live.companion.scene = Some(Box::new(spawn()));
        // No wind, global ocean field, ambient contacts or external strikes.
        let mut waves = Surface::default();
        waves.observe(&world);
        let revision = world.revision();
        let mut peak_flow = 0_f64;
        let mut divergence = 0_f64;
        for _ in 0..45 {
            let s = live.companion.scene.as_mut().unwrap();
            s.advance_wet(&world, camera, 1. / 30., calm(), None, Some(&waves));
            ghost.advance(&world, camera, 1. / 30., calm(), None);
            let swimmer = &s.koi.as_ref().unwrap().swimmer;
            let p = swimmer.center();
            assert!(swimmer.wet() > 0.98 && swimmer.velocity().length() < 2.);
            let wake = s.water.terrain(&world, Some(&waves)).current(p).length();
            peak_flow = peak_flow.max(wake);
            divergence = divergence.max(p.distance(ghost.koi.as_ref().unwrap().swimmer.center()));
            live.creature_wakes(&world, &mut waves);
            waves.finish_replay_patch(&world);
            let applied = waves.contacts;
            live.creature_wakes(&world, &mut waves);
            assert_eq!(
                waves.contacts, applied,
                "a reaction can be consumed only once"
            );
            waves.advance(1. / 30.);
        }
        assert_eq!(world.revision(), revision);
        assert!(waves.contacts > 0);
        if crate::physics::enabled() {
            assert!(
                peak_flow > 1e-6 && divergence > 1e-8,
                "contacts={} peak={peak_flow} m/s displacement={divergence} m",
                waves.contacts
            );
        }
        eprintln!(
            "Earth 44 koi contacts={} peak={peak_flow} m/s displacement={divergence} m",
            waves.contacts
        );
    }

    #[test]
    fn sealed_water_cannot_feed_waves_through_rock_and_reopens_after_mining() {
        if !frontier_world::volume_fbm::earth::enabled() {
            return;
        }
        let mut world = crate::highlands::world(44);
        let mut waves = Surface::default();
        let p = DVec3::new(-12976.1, -0.51, 45059.);
        let mut a = Aquatic::default();
        let roof = Cell::from_meters(p.with_y(-0.22).to_array());
        let original = world.clone();
        let mut push = |world: &World, waves: &mut Surface| {
            a.begin(world);
            a.react(Owner::Koi, 0, p, DVec3::X);
            a.flush(world, waves);
            waves.finish_replay_patch(world);
        };
        push(&world, &mut waves);
        assert_eq!(waves.contacts, 1);
        assert!(waves.wake_current(p.with_y(0.), 0.).x > 0.);
        world.set(roof, Material::Stone);
        push(&world, &mut waves);
        assert_eq!(waves.contacts, 1);
        world.set(roof, Material::Air);
        push(&world, &mut waves);
        assert_eq!(waves.contacts, 1, "a dry gap also disconnects the layers");
        world.set(roof, Material::Water);
        push(&world, &mut waves);
        assert_eq!(waves.contacts, 2);
        // Explicit water stays pinned while the open layer above it
        // transmits the wake into surrounding water.
        assert!(waves.wake_current(p.with_y(0.), 0.).x > 0.);
        assert_eq!(world.cell_overrides(roof).0, Some(Material::Water));
        assert!(waves.is_water(&world, roof));
        assert!(
            waves
                .wake_current(p.with_y(0.) + DVec3::X * voxel_size(), 0.)
                .x
                > 0.
        );
        world = original;
        push(&world, &mut waves);
        assert_eq!(waves.contacts, 3);
        assert!(waves.wake_current(p.with_y(0.), 0.).x > 0.);
        assert!(a
            .terrain(&world, Some(&waves))
            .layer(p.with_y(-3.))
            .is_none());
    }

    #[test]
    fn walker_enters_a_native_pool_loses_support_on_drain_and_swims_again() {
        use frontier_creatures::swim::shore_height;
        let mut world = World::empty(68);
        let mut camera = Camera::fixture();
        camera.set_explicit_pose(Some([-0.75, 2.6, 0.]), Some([-0.75, 1.4, 4.]));
        world.set_batch((-32..=68).flat_map(|x| {
            (38..=73).map(move |z| {
                (
                    Cell {
                        x,
                        y: shore_height(x) - 1,
                        z,
                    },
                    Material::Sand,
                )
            })
        }));
        let fill = |world: &mut World, wet| {
            world.set_fluid_occupancy((0..=68).flat_map(|x| {
                (38..=73)
                    .flat_map(move |z| (shore_height(x)..16).map(move |y| (Cell { x, y, z }, wet)))
            }));
        };
        fill(&mut world, true);
        let mut scene = Scene::spawn(&world, camera, false, 1, false).unwrap();
        scene
            .pack
            .set_drive(
                1,
                Some(Drive {
                    velocity: DVec3::X * 0.55,
                    ..Drive::default()
                }),
            )
            .unwrap();
        let mut wet_frames = 0;
        let mut paw_kicks = 0.;
        for _ in 0..390 {
            scene.advance(&world, camera, 1. / 30., calm(), None);
            if scene.pack.swimming(1) {
                wet_frames += 1;
                for b in &scene.water.wakes.0 {
                    if b.owner == Owner::Walker(1) && [3, 6, 9, 12].contains(&b.part) {
                        paw_kicks += b.impulse.length();
                    }
                }
            }
            let fox = scene.animal(1);
            assert!(fox.velocity().length() < 4. && fox.spin().length() < 25.);
            // Drain only once the walker has reached the deep end where
            // the floor is low enough for a clear free fall.
            if fox.body().at.x > 2.05 && scene.pack.swimming(1) {
                break;
            }
        }
        let floating = scene.animal(1).body().at;
        assert!(
            wet_frames > 10 && paw_kicks > 0.01 && floating.x > 1.6,
            "entered={wet_frames} impulse={paw_kicks} Ns at {floating:?}"
        );
        fill(&mut world, false);
        for _ in 0..10 {
            scene.advance(&world, camera, 1. / 30., calm(), None);
            assert!(!scene.pack.swimming(1));
            assert!(scene.water.wakes.0.is_empty());
        }
        assert!(scene.animal(1).body().at.y < floating.y - 0.25);
        fill(&mut world, true);
        scene.advance(&world, camera, 1. / 30., calm(), None);
        assert!(scene.pack.swimming(1));
    }

    #[test]
    fn one_f3_order_crosses_native_liquid_and_replants_on_the_far_bank() {
        use frontier_creatures::swim::ford_height;
        use winit::keyboard::KeyCode;

        let mut world = World::empty(68);
        let columns = || (-56..=56).flat_map(|x| (16..=94).map(move |z| (x, z)));
        world.set_batch(columns().map(|(x, z)| {
            (
                Cell {
                    x,
                    y: ford_height(x) - 1,
                    z,
                },
                Material::Sand,
            )
        }));
        world.set_fluid_occupancy(
            columns()
                .flat_map(|(x, z)| (ford_height(x)..16).map(move |y| (Cell { x, y, z }, true))),
        );
        let revision = world.revision();
        let mut camera = Camera::fixture();
        camera.set_explicit_pose(Some([-2., 2.6, 0.]), Some([-2., 1.4, 4.]));
        let mut mining = Mining::default();
        mining.companion.scene = Some(Box::new(
            Scene::spawn(&world, camera, false, 1, false).unwrap(),
        ));
        camera.set_explicit_pose(Some([-2., 3., 0.]), Some([2.25, 1., 3.45]));
        assert!(mining.creature_order(&world, camera, KeyCode::F3));
        let scene = mining.companion.scene.as_mut().unwrap();
        assert!(scene.orders.active());
        let mut unsupported = 0;
        let mut mixed = 0;
        let mut landed = 0;
        for _ in 0..600 {
            scene.advance(&world, camera, 1. / 30., calm(), None);
            let fox = scene.animal(1);
            let p = fox.body();
            assert!((p.orientation * DVec3::Y).y > 0.65 && fox.velocity().length() < 3.);
            let loaded = fox.feet().iter().any(|paw| paw.load > 1.);
            if scene.pack.swimming(1) {
                if loaded {
                    mixed += 1;
                } else {
                    unsupported += 1;
                }
            } else if p.at.x > 1.95 && (p.at.z - 3.45).abs() < 0.45 && loaded {
                landed += 1;
                if landed == 12 {
                    break;
                }
            }
        }
        assert_eq!(world.revision(), revision);
        assert!(
            unsupported > 5 && mixed > 0 && landed == 12,
            "swimming={unsupported} mixed={mixed} landed={landed} at {:?}",
            scene.animal(1).body()
        );
    }
}
