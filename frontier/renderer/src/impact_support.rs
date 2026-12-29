//! Resolve disconnected geometry and prepare its rigid bodies on one worker.
//! The standing geometry remains visible until its replacement is ready.
use crate::falling_body::FallingBody;
use crate::edit_cache::Builder;
use frontier_world::{BeamLoad, Cell, SupportCache, World};
use glam::{DVec3, Vec3};
use std::{
    sync::Arc,
    thread::{self, JoinHandle},
};

#[path = "support_blast.rs"]
pub(crate) mod blast;

struct Cut {
    blast: Option<blast::Load>,
    cells: Vec<Cell>,
    impulse: Vec3,
}

struct Job<E> {
    source: World,
    cuts: Arc<Vec<Cut>>,
    handle: JoinHandle<Prepared<E>>,
}

struct Prepared<E> {
    world: World,
    cache: SupportCache,
    bodies: Vec<FallingBody>,
    transfers: Vec<(blast::Receipt, blast::Transfer)>,
    edit: Option<E>,
    #[cfg(test)]
    times_ms: [f64; 2],
}

pub(crate) struct ImpactSupport<B: Builder> {
    pending: Vec<Cut>,
    // Do not transfer material while a blast is still removing cells.
    // Keep older jobs for ordinary revalidation after the final cut.
    pub(crate) cutting: bool,
    cache: SupportCache,
    load_delay: f32,
    sampled_load: Option<(u64, Cell, f64)>,
    worker: Option<Job<B::Edit>>,
    pub(super) edit_builder: Option<B>,
    pub(super) staged_edit: Option<B::Edit>,
    #[cfg(test)]
    pub(crate) times_ms: [f64; 2],
}

impl<B: Builder> Default for ImpactSupport<B> {
    fn default() -> Self {
        Self {
            pending: Vec::new(),
            cutting: false,
            cache: SupportCache::default(),
            load_delay: 0.,
            sampled_load: None,
            worker: None,
            edit_builder: None,
            staged_edit: None,
            #[cfg(test)]
            times_ms: [0.; 2],
        }
    }
}

impl<B: Builder> ImpactSupport<B> {
    // The single-batch blast is a complete sphere in this exact snapshot.
    // Keep the full list for retries and mixed impulses. If the queue is
    // busy or a publication fails, run the ordinary support search.
    pub(crate) fn request_blast(
        &mut self, world: &World, cells: Vec<Cell>, load: blast::Load, full: bool,
    ) {
        if cells.is_empty() { return; }
        let sphere = full && !self.cutting && !self.active() && world.is_highlands()
            && frontier_world::volume_fbm::earth::enabled();
        let bounds = (load.center, load.squared);
        self.pending.push(Cut { cells, impulse: Vec3::ZERO, blast: Some(load) });
        if sphere {
            self.submit(world, None, Some(bounds));
        } else {
            self.start(world);
        }
    }

    pub(crate) fn request(&mut self, world: &World, cells: Vec<Cell>, impulse: Vec3) {
        if !cells.is_empty() {
            self.pending.push(Cut { cells, impulse, blast: None });
            self.start(world);
        }
    }

    /// Admit at most one contact every 100 ms. Never backlog footsteps
    /// behind actual cuts, and never copy a world for generated terrain.
    pub(crate) fn standing_load(
        &mut self,
        world: &World,
        walking: &crate::walking::WalkingCamera,
        dt: f32,
        carried_kg: f64,
    ) {
        self.load_delay = (self.load_delay - dt).max(0.);
        if dt <= 0. || self.load_delay > 0. || self.cutting || self.active() {
            return;
        }
        self.load_delay = 0.1;
        let Some(cell) = walking.standing_cell() else {
            self.sampled_load = None;
            return;
        };
        let key = (world.revision(), cell, carried_kg);
        if self.sampled_load == Some(key) {
            return;
        }
        self.sampled_load = Some(key);
        if world.is_constructed_solid(cell)
            && crate::flags::enabled("FRONTIER_SECTION_LOAD", true)
        {
            self.submit(
                world,
                Some(BeamLoad {
                    cell,
                    newtons: (crate::walking::PLAYER_KG + carried_kg) * 9.80665,
                }),
                None,
            );
        }
    }

    fn start(&mut self, world: &World) {
        if self.cutting || self.worker.is_some() || self.pending.is_empty() {
            return;
        }
        self.submit(world, None, None);
    }

    fn submit(&mut self, world: &World, load: Option<BeamLoad>, sphere: Option<(Cell, i64)>) {
        debug_assert_eq!(load.is_some(), self.pending.is_empty());
        let cuts = Arc::new(std::mem::take(&mut self.pending));
        let task_cuts = cuts.clone();
        let mut next = world.clone();
        let mut cache = std::mem::take(&mut self.cache);
        let builder = self.edit_builder.clone();
        let spawn = thread::Builder::new()
            .name("frontier-structural-support".into())
            .spawn(move || {
                let mut changed: Vec<_> = task_cuts
                    .iter()
                    .flat_map(|cut| cut.cells.iter().copied())
                    .collect();
                if let Some((center, squared)) = sphere {
                    debug_assert_eq!(task_cuts.len(), 1);
                    crate::mining::retain_boundary(&mut changed, center, squared);
                }
                changed.sort_unstable();
                changed.dedup();
                #[cfg(test)]
                let start = std::time::Instant::now();
                let intact = task_cuts.iter().any(|c|c.blast.is_some()).then(||next.clone());
                let (rocks, parts) = if let Some(load) = load {
                    next.fracture_platform(load)
                        .map(|(_, rocks, plants)| (rocks, plants))
                        .unwrap_or_default()
                } else if crate::flags::enabled("FRONTIER_SECTION_LOAD", true) {
                    next.excavate_loaded_cached(&changed, &mut cache)
                } else {
                    next.detach_packed_cached(&changed, &mut cache)
                };
                #[cfg(test)]
                let split = std::time::Instant::now();
                // A blast frontier can join queued placements or impact cuts.
                // When they agree, no pivot needs to search the entire crater.
                let common = task_cuts.first().map_or(Vec3::ZERO, |cut| cut.impulse);
                let uniform = task_cuts.iter().skip(1).all(|cut| cut.impulse == common);
                let impulse = |cell: Cell| {
                    if uniform {
                        return common;
                    }
                    let pivot = DVec3::from_array(cell.center_m());
                    task_cuts
                        .iter()
                        .flat_map(|cut| {
                            cut.cells.iter().map(move |p| {
                                (
                                    DVec3::from_array(p.center_m()).distance_squared(pivot),
                                    cut.impulse,
                                )
                            })
                        })
                        .min_by(|a, b| a.0.total_cmp(&b.0))
                        .map_or(Vec3::ZERO, |p| p.1)
                };
                let mut bodies: Vec<_> = rocks
                    .into_iter()
                    .map(|rock| {
                        let pivot = rock.pivot();
                        let impact = impulse(pivot);
                        let mut body = FallingBody::from_runs(rock, impact);
                        if next.is_highlands() {
                            body.pigment_frame = crate::highland_edits::point(pivot)
                                .map(|at| (at, next.seed() as u32));
                        }
                        body
                    })
                    .chain(parts.into_iter().map(|part| {
                        let impact = impulse(part.pivot);
                        FallingBody::new(part, impact, next.seed())
                    }))
                    .collect();
                let transfers = task_cuts.iter().filter_map(|cut| {
                    let load = cut.blast.as_ref()?;
                    Some((load.receipt.clone(), load.apply(intact.as_ref()?, &cut.cells, &mut bodies)))
                }).collect();
                FallingBody::share_payloads(&mut bodies);
                // The initiating cut can be tiny even when it releases an
                // entire ledge. Size this work from the detached geometry.
                let edit = builder
                    .filter(|_| bodies.iter().map(FallingBody::native_cells).sum::<usize>() >= 4096)
                    .map(|builder| builder.build(&next));
                Prepared {
                    world: next,
                    transfers,
                    cache,
                    bodies,
                    edit,
                    #[cfg(test)]
                    times_ms: [
                        split.duration_since(start).as_secs_f64() * 1000.,
                        split.elapsed().as_secs_f64() * 1000.,
                    ],
                }
            });
        match spawn {
            Ok(handle) => {
                self.worker = Some(Job {
                    source: world.clone(),
                    cuts,
                    handle,
                })
            }
            Err(_) => {
                self.sampled_load = None;
                self.pending = Arc::into_inner(cuts).unwrap();
            }
        }
    }

    // Live polling and checkpoint barriers must use identical publication
    // rules. Keep all cut records in submission order on a retry, even
    // when a checkpoint fails before its caller can write a file.
    fn complete(
        &mut self,
        job: Job<B::Edit>,
        world: &mut World,
        bodies: &mut Vec<FallingBody>,
    ) -> crate::Result<()> {
        let result = job.handle.join();
        if !world.shares_terrain_source_lineage(&job.source) {
            // A replaced scene owns its own support queue.
            return Ok(());
        }
        let interrupted = result.is_err();
        // Empty cuts denote a standing-load snapshot. A newer cut may
        // alter its bending moment even if disjoint from the failed cells.
        // Reject the entire stale sample and resample at the current feet.
        if job.cuts.is_empty()
            && (!world.shares_source_lineage(&job.source)
                || !world.shares_terrain_edits(&job.source)
                || interrupted)
        {
            self.sampled_load = None;
            return if interrupted {
                Err("platform worker interrupted".into())
            } else {
                Ok(())
            };
        }
        if let Ok(mut ready) = result {
            // Validated against the next worker's own snapshot on checkout.
            self.cache = ready.cache;
            #[cfg(test)]
            for (total, ms) in self.times_ms.iter_mut().zip(ready.times_ms) {
                *total += ms;
            }
            // A disjoint removal cannot reconnect an island, but removing
            // a hanging load can leave an otherwise failing section intact.
            // A negative result is also invalid if a support disappeared.
            let unchanged = world.shares_source_lineage(&job.source)
                && world.shares_terrain_edits(&job.source);
            if ready.bodies.is_empty() {
                if unchanged {
                    return Ok(());
                }
            } else if (unchanged || !self.cache.fractured_under_load())
                && world.publish_support_result(&job.source, ready.world)
            {
                // Rebases and recenters are rejected by the lattice's
                // revision and window checks before any GPU writes.
                self.staged_edit = ready.edit;
                for (receipt, event) in ready.transfers { receipt.record(event); }
                bodies.append(&mut ready.bodies);
                return Ok(());
            }
        }
        let mut retry = Arc::into_inner(job.cuts).expect("joined support job");
        retry.append(&mut self.pending);
        self.pending = retry;
        if interrupted {
            return Err("support worker interrupted, cuts retained for retry".into());
        }
        Ok(())
    }

    pub(crate) fn poll(&mut self, world: &mut World, bodies: &mut Vec<FallingBody>) {
        if self.cutting {
            return;
        }
        if self
            .worker
            .as_ref()
            .is_some_and(|job| job.handle.is_finished())
        {
            let job = self.worker.take().unwrap();
            if let Err(error) = self.complete(job, world, bodies) {
                eprintln!("{error}");
            }
        }
        self.start(world);
    }

    pub(crate) fn finish(
        &mut self,
        world: &mut World,
        bodies: &mut Vec<FallingBody>,
    ) -> crate::Result<()> {
        // Replays can drain at the end of each frame of a single blast.
        // Checkpointing has a separate barrier in Mining::check_bomb_save.
        if self.cutting {
            return Ok(());
        }
        // The barrier exclusively owns the world and the queue. Only
        // the already-running job can be stale. A second job starts at
        // the current revision with every remaining cut and must commit.
        // If publication still fails, preserve the cuts and refuse this
        // checkpoint instead of relaunching the same job indefinitely.
        let existing = self.worker.take();
        if let Some(job) = existing {
            self.complete(job, world, bodies)?;
        }
        if !self.pending.is_empty() {
            self.start(world);
            let job = self
                .worker
                .take()
                .ok_or("failed to start the checkpoint support worker")?;
            self.complete(job, world, bodies)?;
            if self.active() {
                return Err("fresh support result rejected, cuts retained for retry".into());
            }
        }
        Ok(())
    }

    pub(crate) fn active(&self) -> bool {
        self.worker.is_some() || !self.pending.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use frontier_world::Material;

    #[derive(Clone)]
    struct Revision;
    impl Builder for Revision {
        type Edit = u64;
        fn build(self, world: &World) -> u64 { world.revision() }
    }
    type ImpactSupport = super::ImpactSupport<Revision>;

    #[test]
    fn platform_weight_rejects_a_stale_moment_then_transfers_the_break_once() {
        let mut world = World::new(8);
        let cell = Cell {
            x: 432,
            y: 240,
            z: 400,
        };
        world.set_batch((400..=464).map(|x| (Cell { x, ..cell }, frontier_world::Material::Wood)));
        for x in [400, 464] {
            world.set_batch(
                (-32..240).map(|y| (Cell { x, y, ..cell }, frontier_world::Material::Stone)),
            );
        }
        let mut queue = ImpactSupport::default();
        let mut bodies = Vec::new();
        let mut walker = crate::walking::WalkingCamera::default();
        let mut eye = cell.center_m();
        eye[1] += crate::walking::EYE_HEIGHT + 0.5 * frontier_world::voxel_size();
        walker.advance(&world, eye, [0.; 2], false, 1. / 60.);
        assert_eq!(walker.standing_cell(), Some(cell));
        queue.standing_load(&world, &walker, 1. / 60., 0.);
        assert!(queue.active());
        let changed = Cell { x: 900, ..cell };
        world.set(changed, frontier_world::Material::Stone);
        queue.finish(&mut world, &mut bodies).unwrap();
        assert!(bodies.is_empty());
        queue.standing_load(&world, &walker, 0.125, 0.);
        queue.finish(&mut world, &mut bodies).unwrap();
        queue.finish(&mut world, &mut bodies).unwrap();
        assert_eq!(bodies.len(), 1);
        assert_eq!(world.material(changed), frontier_world::Material::Stone);
    }

    #[test]
    fn removing_weights_before_publication_spares_an_overloaded_deck() {
        let p = |x, y| Cell { x, y, z: 0 };
        let pier = p(16, -1);
        let mut w = World::empty(8).with_anchors([p(0, 0), p(32, 0), pier]).unwrap();
        let weights: Vec<_> = [12, 20].into_iter()
            .flat_map(|x| (-96..0).map(move |y| p(x, y)))
            .collect();
        w.set_batch((0..=32).map(|x| (p(x, 0), Material::Wood))
            .chain([(pier, Material::Stone)])
            .chain(weights.iter().map(|&c| (c, Material::Stone))));
        w.set(pier, Material::Air);
        let mut q = ImpactSupport::default();
        q.request(&w, vec![pier], Vec3::ZERO);
        assert!(q.worker.is_some());
        w.set_batch(weights.iter().map(|&c| (c, Material::Air)));
        q.request(&w, weights, Vec3::ZERO);
        let mut bodies = Vec::new();
        q.finish(&mut w, &mut bodies).unwrap();
        assert!(bodies.is_empty() && !q.active());
        assert!((0..=32).all(|x| w.material(p(x, 0)) == Material::Wood));
    }

    #[test]
    fn continuous_cuts_publish_before_the_last_request() {
        let mut w = World::new(8);
        let mut q = ImpactSupport::default();
        let mut bodies = Vec::new();
        let bases: Vec<_> = (0..24)
            .map(|n| Cell {
                x: 32 * n,
                y: 520,
                z: -22,
            })
            .collect();
        for &c in &bases {
            let ground = w.column(c.x, c.z).ground_height_cells();
            w.set_batch((ground - 1..=c.y + 8).map(|y| (Cell { y, ..c }, Material::Stone)));
        }
        for (i, &c) in bases.iter().enumerate() {
            w.set(c, Material::Air);
            q.request(&w, vec![c], Vec3::ZERO);
            if i == 1 {
                // Hold publication until the second edit has already landed.
                let start = std::time::Instant::now();
                while bodies.is_empty() {
                    q.poll(&mut w, &mut bodies);
                    assert!(start.elapsed().as_secs() < 5);
                    std::thread::yield_now();
                }
                assert_eq!(bodies.len(), 1);
                assert_eq!(w.material(c), Material::Air);
            }
            q.poll(&mut w, &mut bodies);
        }
        q.finish(&mut w, &mut bodies).unwrap();
        assert_eq!(bodies.len(), bases.len());
        assert!(bodies
            .iter()
            .all(|b| b.grids.cells.iter().filter(|&&v| v != 0).count() == 8));
        for c in bases {
            assert!((c.y..=c.y + 8).all(|y| w.material(Cell { y, ..c }) == Material::Air));
        }
    }

    #[test]
    fn checkpoint_retries_empty_result_and_preserves_interrupted_work() {
        for interrupted in [false, true] {
            let mut world = World::new(7);
            let c = Cell {
                x: 19,
                y: 512,
                z: -8,
            };
            let ground = world.column(c.x, c.z).ground_height_cells();
            world.set_batch((ground - 1..=c.y + 5).map(|y| (Cell { y, ..c }, Material::Stone)));
            // First search sees the intact footing. Delay publication until
            // an edit invalidates its negative result.
            let mut support = ImpactSupport::default();
            if interrupted {
                support.worker = Some(Job {
                    source: world.clone(),
                    cuts: Arc::new(vec![Cut {
                        blast: None,
                        cells: vec![c],
                        impulse: Vec3::ZERO,
                    }]),
                    handle: thread::spawn(|| panic!("interrupted test worker")),
                });
            } else {
                support.request(&world, vec![c], Vec3::ZERO);
            }
            world.set(c, Material::Air);
            let mut pieces = Vec::new();
            if interrupted {
                assert!(support.finish(&mut world, &mut pieces).is_err());
                assert!(support.active() && pieces.is_empty());
            }
            support.finish(&mut world, &mut pieces).unwrap();
            support.finish(&mut world, &mut pieces).unwrap();
            assert_eq!(pieces.len(), 1);
            assert_eq!(pieces[0].grids.cells.iter().filter(|&&w| w != 0).count(), 5);
            assert_eq!(world.material(Cell { y: c.y + 1, ..c }), Material::Air);
            assert!(!support.active());
        }
    }

    #[test]
    fn intervening_cut_retries_and_publishes_each_body_once() {
        let mut world = World::new(7);
        let cut = Cell {
            x: 19,
            y: 512,
            z: -8,
        };
        let y = cut.y + 1;
        let ground = world.column(cut.x, cut.z).ground_height_cells();
        world.set_batch((ground - 1..=cut.y).map(|y| (Cell { y, ..cut }, Material::Stone)));
        world.set_batch((0..6).map(|i| {
            (
                Cell {
                    x: cut.x + i,
                    y,
                    ..cut
                },
                Material::Stone,
            )
        }));
        world.set(cut, Material::Air);
        let mut queue = ImpactSupport::default();
        queue.request(&world, vec![cut], Vec3::X);
        let intervening = Cell {
            x: cut.x + 150,
            y: ground - 1,
            ..cut
        };
        world.set(intervening, Material::Air);
        queue.request(&world, vec![cut, intervening], Vec3::ZERO);
        let mut bodies = Vec::new();
        let start = std::time::Instant::now();
        while queue.active() {
            assert!(start.elapsed() < std::time::Duration::from_secs(5));
            queue.poll(&mut world, &mut bodies);
            std::thread::yield_now();
        }
        assert_eq!(bodies.len(), 1);
        assert_eq!(bodies[0].grids.cells.iter().filter(|&&v| v != 0).count(), 6);
        assert_eq!(world.material(Cell { y, ..cut }), Material::Air);
        assert_eq!(world.material(intervening), Material::Air);
    }
}
