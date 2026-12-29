//! Solitary Earth excavation. The reserved walker stays in its Population
//! slot so impact handoff, checkpoints and proxy publication share one owner.
//! The command supplies motor goals, never a pose or a terrain mask.
use super::*;
use frontier_creatures::{
    checkpoint::{take, Motion},
    dig::{Direction, Excavator, Tunnel},
    Drive,
};

// A measured section of the erg. Only this authored task designates the
// native surface layer as loose sediment. No spawn-time terrain edits.
const SEED: u64 = 1270969192;
const START: Cell = Cell {
    x: -168443,
    y: 1948,
    z: -160008,
};
const FACE: Direction = Direction::PosX;
const LENGTH: i64 = 108;
const ID: u64 = 1;

fn entrance() -> DVec3 {
    DVec3::new(START.x as f64, START.y as f64, START.z as f64) * voxel_grid().size_m()
}

fn supported(world: &World) -> bool {
    world.seed() == SEED
        && world.is_highlands()
        && voxel_grid().size_m() == 0.0625
        && frontier_world::volume_fbm::earth::enabled()
        && world
            .fbm_terrain()
            .is_some_and(|f| f.dirt_runway().is_none())
}

fn plan(rig: &Rig) -> Result<Tunnel, &'static str> {
    let s = rig.pitch;
    // As in the cutaway experiment, one loose cell per braced stroke
    // at most. No tool charge or uncommitted edits cross the tick.
    let tool = Excavator::new(s * 5.5, s.powi(3) / TICK)?.on_earth_dune(16);
    Ok(Tunnel::new(rig, START, FACE, LENGTH, 0.52, tool)?.with_bracing())
}

pub(super) struct Task {
    tunnel: Tunnel,
    removed: u64,
    interrupted: bool,
    complete: bool,
}

impl Task {
    pub(super) fn accepts(&self, scene: &Scene) -> bool {
        scene.actors.len() == 1
            && scene.actors[0].owner == Owner::Walker(ID)
            && scene.actors[0].species == Species::Meerkat
            && scene.actors[0]
                .home
                .distance(entrance() + DVec3::Y * scene.animal(ID).rig().clearance)
                < 1e-6
    }

    pub(super) fn encode(&self, out: &mut Vec<u8>) {
        ID.write_motion(out);
        self.removed.write_motion(out);
        self.interrupted.write_motion(out);
        self.complete.write_motion(out);
    }

    pub(super) fn decode(src: &mut &[u8]) -> crate::Result<Task> {
        let id: u64 = take(src)?;
        let removed: u64 = take(src)?;
        let interrupted = take(src)?;
        let complete = take(src)?;
        // Restore the trusted command, not a list of target coordinates.
        // Its next tick rescans the live volume at the current body.
        let tunnel = plan(&frontier_creatures::meerkat::rig(individual_seed(SEED, ID)))?;
        let [width, height] = tunnel.opening_cells();
        if id != ID || removed > (width * height * LENGTH) as u64 || (interrupted && complete) {
            return Err("invalid burrow state".into());
        }
        Ok(Task {
            tunnel,
            removed,
            interrupted,
            complete,
        })
    }

    fn cue(&self) -> &'static str {
        if self.interrupted {
            "Interrupted"
        } else if self.complete {
            "Through"
        } else {
            self.tunnel.cue()
        }
    }
}

impl Scene {
    fn excavator(world: &World) -> Option<Self> {
        if !supported(world) {
            return None;
        }
        let rig = frontier_creatures::meerkat::rig(individual_seed(SEED, ID));
        let tunnel = plan(&rig).ok()?;
        let [width, height] = tunnel.opening_cells();
        // Reject a built-up or previously excavated entrance. Once moving,
        // Tunnel checks each exposed cell, floor, depth and tools on demand.
        for u in -5..9 {
            for w in -width / 2..width / 2 {
                for h in -1..height {
                    let d = FACE.offset(u, h, w);
                    let c = Cell {
                        x: START.x + d.x,
                        y: START.y + d.y,
                        z: START.z + d.z,
                    };
                    if world.has_cell_override(c)
                        || (h < 0 && u >= 0 && !world.material(c).is_blocking())
                        || (h >= 0 && world.material(c) != Material::Air)
                    {
                        return None;
                    }
                }
            }
        }
        let forward = FACE.axes().0;
        let heading = (-forward.z).atan2(forward.x);
        let at = entrance() + DVec3::Y * rig.clearance;
        // This entrance is aligned to the +X rest pose.
        let animal = Animal::new(rig, at).ok()?;
        for (part, pose) in animal.rig().parts().zip(animal.poses()) {
            for b in &part.cells {
                let c = voxel_grid().checked_cell(pose.point(b.center).to_array())?;
                if world.material(c) != Material::Air {
                    return None;
                }
            }
        }
        let mut scene = Scene::empty(world);
        scene.register(Owner::Walker(ID), Species::Meerkat, animal.rig(), at, SEED);
        scene.pack.insert(ID, animal).ok()?;
        // Stay still at the end of the cut. Uncommanded roam would try
        // to turn the entire body sideways in a narrow trench.
        scene
            .pack
            .set_drive(
                ID,
                Some(Drive {
                    heading,
                    gaze: forward,
                    ..Drive::default()
                }),
            )
            .ok()?;
        scene.burrow = Some(Task {
            tunnel,
            removed: 0,
            interrupted: false,
            complete: false,
        });
        scene.publish();
        Some(scene)
    }

    fn advance_burrow(
        &mut self,
        world: &mut World,
        dt: f32,
        player: Option<(DVec3, DVec3)>,
    ) -> Option<Vec<Cell>> {
        let t = self.burrow.as_ref()?;
        if t.interrupted || t.complete {
            return None;
        }
        let at = self.animal(ID).body().at;
        let relative = at - entrance();
        let (forward, side) = FACE.axes();
        let s = voxel_grid().size_m();
        // Surrender control before the normal flow takes ownership of
        // impulses, articulation, swimming or player interaction. Never
        // resume from an old goal after the actor has been dislodged.
        if !supported(world)
            || !t.accepts(self)
            || self.actors[0].damage.active()
            || self.actors[0].damage.counts() != (0, 0)
            || self.pack.swimming(ID)
            || self
                .disturbance
                .is_some_and(|(_, until)| self.ticks() < until)
            || player.is_some_and(|(lo, hi)| {
                at.distance(at.clamp(lo, hi)) < self.actors[0].bounds.reach + 0.25
            })
            || self.animal(ID).recovering()
            || relative.dot(side).abs() > s * 2.
            || !(-2.0..=LENGTH as f64).contains(&(relative.dot(forward) / s))
            || !(0.0..=8.0).contains(&(relative.y / s))
            || voxel_grid()
                .checked_cell(at.to_array())
                .is_none_or(|c| world.contains_water(c))
        {
            self.burrow.as_mut()?.interrupted = true;
            let _ = self.pack.set_drive(ID, None);
            return None;
        }
        let t = self.burrow.as_mut()?;
        let animal = self.pack.animal_mut(ID)?;
        let steps = self.clock.advance(dt, PERIOD);
        let mut cells = vec![];
        let cache = &mut self.cache;
        for _ in 0..steps {
            if let Some((c, _)) = t
                .tunnel
                .step_with_motion(world, animal, |w, a, drive, target| {
                    let ground = Ground(RefCell::new(cache.begin(w, 1)), w);
                    if let Some((limb, point)) = target {
                        a.step_reaching(&ground, drive, limb, point)
                    } else {
                        a.step(&ground, drive);
                        true
                    }
                })
            {
                cells.push(c);
                t.removed += 1;
            }
        }
        t.complete = t.tunnel.finished();
        if steps != 0 {
            self.publish();
        }
        Some(cells)
    }
}

impl Mining {
    pub(super) fn step_burrow(
        &mut self,
        world: &mut World,
        camera: Camera,
        dt: f32,
        walker: Option<&mut crate::walking::WalkingCamera>,
    ) -> bool {
        if self.companion.scene.is_none() {
            static ENABLED: OnceLock<bool> = OnceLock::new();
            if !*ENABLED.get_or_init(|| std::env::var("FRONTIER_BURROW").as_deref() == Ok("1"))
                || walkers() != [Species::Meerkat]
                || conure_enabled()
                || koi_enabled()
                || camera.position.distance(entrance()) > 8.
            {
                return false;
            }
            self.companion.scene = Scene::excavator(world).map(Box::new);
        }
        let Some(scene) = &mut self.companion.scene else {
            return false;
        };
        let Some(cells) = scene.advance_burrow(world, dt, walker.and_then(|w| w.occupied_bounds()))
        else {
            return false;
        };
        if !cells.is_empty() {
            // Same invalidation and structural-support queue as a player
            // edit. Zero explosive impulse for a pawful of loose sand.
            self.terrain_changed(world, cells, Vec3::ZERO);
        }
        true
    }

    pub(crate) fn burrow_report(&self) -> Option<String> {
        let t = self.companion.scene.as_ref()?.burrow.as_ref()?;
        let [width, height] = t.tunnel.opening_cells();
        Some(format!(
            r#"{{"id":{ID},"start_cell":[{},{},{}],"opening_cells":[{width},{height}],"length_cells":{LENGTH},"removed":{},"cue":"{}","finished":{},"interrupted":{}}}"#,
            START.x,
            START.y,
            START.z,
            t.removed,
            t.cue(),
            t.complete,
            t.interrupted
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const DT: f32 = 0.033333333;
    fn fixture(world: &World) -> Mining {
        let mut mining = Mining::new(false);
        mining.companion.scene = Some(Box::new(Scene::excavator(world).expect("erg approach")));
        mining
    }
    fn state(m: &Mining) -> (&Scene, &Task) {
        let s = m.companion.scene.as_ref().unwrap();
        (s, s.burrow.as_ref().unwrap())
    }
    fn cell(u: i64, h: i64, w: i64) -> Cell {
        let d = FACE.offset(u, h, w);
        Cell {
            x: START.x + d.x,
            y: START.y + d.y,
            z: START.z + d.z,
        }
    }
    #[test]
    fn clear_earth_by_reach_then_walk_into_the_live_cut() {
        if !frontier_world::volume_fbm::earth::enabled() {
            return;
        }
        let mut world = frontier_habitat::world(SEED);
        let natural = world.clone();
        let cursor = world.edit_cursor();
        let mut pages = crate::highland_edits::Edits::new(&world);
        let mut mining = fixture(&world);
        let mut cache = spawn::GroundCache::default();
        let c = cell(9, 0, 0);
        assert_eq!(cache.begin(&world, 1)(c), Some(Material::Stone));
        mining.aim_signature = Some(((entrance(), Vec3::X, 0, 0, 0), world.solid_snapshot()));
        let mut camera = Camera::fixture();
        camera.set_explicit_pose(
            Some([-10528.09, 122.82, -9998.67]),
            Some([-10527.08, 121.88, -10000.5]),
        );
        for _ in 0..32 {
            assert!(mining.step_burrow(&mut world, camera, DT, None));
        }
        let (s, t) = state(&mining);
        assert_eq!(s.ticks(), 255);
        let a = s.animal(ID);
        let p = a.body().at;
        assert!(t.removed > 0, "{} {p:?}", t.cue());
        assert!(p.x > entrance().x && (a.body().orientation * DVec3::Y).y > 0.8);
        let v = p - camera.position;
        assert!(camera.direction().as_dvec3().dot(v.normalize()) > 0.92);
        assert!(frontier_world::raycast(
            &world,
            camera.position.to_array(),
            v.to_array(),
            v.length()
        )
        .is_none());
        assert_eq!(world.revision() - natural.revision(), t.removed);
        assert!(mining.aim_signature.is_none());
        assert!(mining.support.active());
        assert_eq!(world.terrain_render_snapshot().material(c), Material::Air);
        let edits = world.edit_candidates(&cursor).unwrap();
        assert_eq!(edits.len() as u64, t.removed);
        assert!(pages.update(&world));
        assert!(pages.take_queued_edit_bytes() > 0);
        for c in edits {
            assert_eq!(natural.material(c), Material::Stone);
            assert_eq!(world.material(c), Material::Air);
            assert!(world.has_cell_override(c));
            pages.assert_terrain_edit(c, Material::Air);
        }
        assert_eq!(cache.begin(&world, 1)(c), None);
        // Round trip the play record into a freshly generated Earth.
        // Its edit revision differs, so no saved target list can be trusted.
        use crate::{mining::session, play_water::Interactions};
        mining.finish_pending(&mut world).unwrap();
        assert!(!mining.pending());
        let save = session::encode(&world, &mining, &mut Interactions::default()).unwrap();
        let (mut other_world, mut resume, _) =
            session::load(frontier_habitat::world(SEED), false, vec![], Some(&save)).unwrap();
        assert!(world.changed_terrain_overrides(&other_world).is_empty());
        for _ in 0..24 {
            assert!(mining.step_burrow(&mut world, camera, DT, None));
            assert!(resume.step_burrow(&mut other_world, camera, DT, None));
        }
        let mut left = vec![];
        let mut right = vec![];
        mining.companion.write(&mut left, Some(&world)).unwrap();
        resume
            .companion
            .write(&mut right, Some(&other_world))
            .unwrap();
        let mismatch = left.iter().zip(&right).position(|(a, b)| a != b);
        assert!(
            left == right,
            "reloaded controller diverged at {mismatch:?}, {:?} / {:?}",
            mining.burrow_report(),
            resume.burrow_report()
        );
        assert!(world.changed_terrain_overrides(&other_world).is_empty());
        let mut last_cut = (0, 0);
        for frame in 0..2500 {
            if !mining.step_burrow(&mut world, camera, DT, None) {
                break;
            }
            let (s, t) = state(&mining);
            assert!(!t.interrupted);
            let a = s.animal(ID);
            if t.removed != last_cut.1 {
                last_cut = (frame, t.removed);
            }
            assert!(
                frame - last_cut.0 < 150,
                "stalled {} at {:?}, tick {} removed {}, velocity {:?} spin {:?}, feet {:?}",
                t.cue(),
                a.body(),
                s.ticks(),
                t.removed,
                a.velocity(),
                a.spin(),
                a.feet()
                    .iter()
                    .map(|f| (f.grounded, f.swinging(), f.load, f.at))
                    .collect::<Vec<_>>()
            );
            for (part, pose) in a.rig().parts().zip(a.poses()) {
                for b in &part.cells {
                    let c = voxel_grid()
                        .checked_cell(pose.point(b.center).to_array())
                        .unwrap();
                    assert!(
                        !world.material(c).is_blocking(),
                        "{} at tick {} overlaps {c:?}, cue {} p {:?} removed {}",
                        part.name,
                        s.ticks(),
                        t.cue(),
                        a.body(),
                        t.removed
                    );
                }
            }
            if t.complete {
                break;
            }
        }
        let (s, t) = state(&mining);
        assert!(
            t.complete,
            "{} {:?}, removed {} profile {:?}",
            t.cue(),
            s.animal(ID).body(),
            t.removed,
            (0..LENGTH)
                .step_by(5)
                .map(|u| world.column(START.x + u, START.z).ground_height_cells() - START.y)
                .collect::<Vec<_>>()
        );
        let body = s.animal(ID).body();
        assert!(body.at.x - entrance().x > (LENGTH - 9) as f64 * voxel_grid().size_m());
        let [width, height] = t.tunnel.opening_cells();
        let mut cuts = 0;
        for u in 0..LENGTH {
            for w in -width / 2..width / 2 {
                assert_eq!(world.material(cell(u, -1, w)), Material::Stone);
                for h in 0..height {
                    let c = cell(u, h, w);
                    cuts += u64::from(natural.material(c).is_blocking());
                    assert_eq!(world.material(c), Material::Air, "missed {c:?}");
                }
                let top = cell(u, height, w);
                assert_eq!(
                    world.material(top),
                    natural.material(top),
                    "cut above {top:?}"
                );
                if u >= LENGTH - 16 {
                    assert!(world.material(top).is_blocking(), "missing roof at {top:?}");
                }
            }
        }
        assert_eq!(t.removed, cuts);
        assert_eq!(world.revision() - natural.revision(), cuts);
        let ceiling =
            frontier_world::raycast(&world, body.at.to_array(), DVec3::Y.to_array(), 1.).unwrap();
        assert_eq!(ceiling.cell.y, START.y + height);
    }

    #[test]
    fn never_cut_placed_blocks_or_continue_after_contact() {
        if !frontier_world::volume_fbm::earth::enabled() {
            return;
        }
        assert!(Scene::excavator(&World::highlands(SEED + 1)).is_none());
        let mut world = frontier_habitat::world(SEED);
        let mut s = Scene::excavator(&world).unwrap();
        // An authored block can have exactly the same material tag as
        // the natural surface. Material matching alone is insufficient.
        let barrier = (-3..3).map(|w| cell(9, 0, w));
        world.replay_terrain_edits(barrier.clone().map(|c| (c, Material::Stone)));
        let before = world.revision();
        for _ in 0..48 {
            assert!(s.advance_burrow(&mut world, DT, None).unwrap().is_empty());
        }
        assert_eq!(world.revision(), before);
        assert_eq!(s.burrow.as_ref().unwrap().cue(), "Blocked");
        // A new hole across the floor invalidates pending work, too.
        world.excavate_batch(barrier.chain([cell(10, -1, 0)]));
        for _ in 0..32 {
            assert!(s.advance_burrow(&mut world, DT, None).unwrap().is_empty());
        }
        assert_eq!(s.burrow.as_ref().unwrap().cue(), "No floor");
        let p = s.animal(ID).body().at;
        let tick = s.ticks();
        assert!(s.advance_burrow(&mut world, DT, Some((p, p))).is_none());
        assert!(s.advance_burrow(&mut world, DT, None).is_none());
        assert_eq!(s.ticks(), tick);
        assert_eq!(s.burrow.as_ref().unwrap().cue(), "Interrupted");
        world.set(cell(3, 0, 0), Material::Wood);
        assert!(Scene::excavator(&world).is_none());
    }
}
