//! Project time and publication. The host owns rigid dynamics and optional
//! display resources. Only a live structural tick needs a worker thread.
use crate::project::{Session, Update};
use frontier_world::World;
use serde_json::Value;
use std::{path::Path, thread::JoinHandle};

pub type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;
const HZ: u32 = 60;
const MAX_FRAME_TICKS: usize = 6;

/// Install released geometry from a committed tick, before dynamics runs.
pub trait Host {
    fn apply(&mut self, world: &World, update: Update);
}

pub fn step(session: &mut Session, world: &mut World, host: &mut impl Host) -> Result<()> {
    let update = session.step(world)?;
    host.apply(world, update);
    Ok(())
}

/// Preparing a snapshot must not mutate the live scene. An intervening edit
/// can discard the result, in which case the same command tick is retried.
pub trait LiveHost: Host {
    type Prepared: Send + 'static;
    fn prepare(&self) -> impl FnOnce(&World, Update, bool) -> Self::Prepared + Send + 'static;
    fn publish(&mut self, prepared: Self::Prepared);
    fn paused(&mut self, _session: &Session) {}
}

struct Pending<P> {
    revision: u64,
    job: JoinHandle<std::result::Result<(Session, World, P), String>>,
}

/// Keep one schedule per mounted session. While a structural tick is in
/// flight, elapsed time accumulates and the caller can keep simulating bodies.
pub struct Schedule<P> {
    pending: Option<Pending<P>>,
    elapsed: f64,
    until: Option<u32>,
}

impl<P: Send + 'static> Schedule<P> {
    pub fn new(until: Option<u32>) -> Self {
        Self {
            pending: None,
            elapsed: 0.,
            until,
        }
    }

    pub fn pending(&self) -> bool {
        self.pending.is_some()
    }

    pub fn ready(&self) -> bool {
        self.pending.as_ref().is_none_or(|p| p.job.is_finished())
    }

    pub fn advance(
        &mut self,
        session: &mut Session,
        world: &mut World,
        dt: f32,
        host: &mut impl LiveHost<Prepared = P>,
    ) -> Result<()> {
        if self.until == Some(session.completed_ticks()) {
            return Ok(());
        }
        self.elapsed += f64::from(dt) * f64::from(HZ);
        if !self.ready() {
            return Ok(());
        }
        if let Some(p) = self.pending.take() {
            let result = p
                .job
                .join()
                .map_err(|_| "structural project worker interrupted")?;
            if p.revision == world.revision() {
                let (scene, snapshot, prepared) = result?;
                if world.shares_terrain_source_lineage(&snapshot) {
                    *world = snapshot;
                    *session = scene;
                    host.publish(prepared);
                    self.elapsed -= 1.;
                }
            }
        }
        for _ in 0..MAX_FRAME_TICKS {
            if self.until == Some(session.completed_ticks()) {
                host.paused(session);
                break;
            }
            if self.elapsed < 1. {
                break;
            }
            if session.structural_tick_due() {
                let mut scene = session.clone();
                let mut snapshot = world.clone();
                let revision = snapshot.revision();
                let prepare = host.prepare();
                let job = std::thread::Builder::new()
                    .name("project-support".into())
                    .spawn(move || {
                        let update = scene.step(&mut snapshot)?;
                        let prepared = prepare(&snapshot, update, snapshot.revision() != revision);
                        Ok((scene, snapshot, prepared))
                    })?;
                self.pending = Some(Pending { revision, job });
                break;
            }
            step(session, world, host)?;
            self.elapsed -= 1.;
        }
        Ok(())
    }
}

pub type Motion = (u64, [f64; 3], [f32; 4], bool);

/// Headless adapters restore before stepping and settle pending work before
/// returning from each dynamics tick. Checkpoints are whole tick boundaries.
pub trait HeadlessHost: Host {
    fn start(&mut self, _session: &mut Session, _world: &mut World) -> Result<()> {
        Ok(())
    }
    fn dynamics(&mut self, world: &mut World, dt: f32) -> Result<()>;
    fn finish(&mut self, _session: &Session, _world: &World) -> Result<()> {
        Ok(())
    }
    fn rigid_digest(&self) -> Result<u64>;
    /// Return save-local identities. Process-global allocator IDs can change
    /// after a checkpoint omits bodies retired by earlier fractures.
    fn motion(&self) -> impl Iterator<Item = Motion>;
}

/// Run exactly the requested number of additional ticks, independent of the
/// live frame budget and pause setting. Inspect the final state before saving.
pub fn run_headless(
    session: &mut Session,
    world: &mut World,
    ticks: u32,
    queries: Option<&Path>,
    host: &mut impl HeadlessHost,
) -> Result<Value> {
    if ticks > HZ * 3600 {
        return Err("headless run exceeds one hour".into());
    }
    host.start(session, world)?;
    for _ in 0..ticks {
        step(session, world, host)?;
        host.dynamics(world, 1. / HZ as f32)?;
    }
    let mut state = session.describe();
    if let Some(path) = queries {
        state["queries"] = session.inspect(world, std::fs::File::open(path)?)?;
    }
    host.finish(session, world)?;
    state["rigid_digest"] = format!("{:016x}", host.rigid_digest()?).into();
    state["bodies"] = host.motion().count().into();
    state["motion"] = Session::motion_sample(host.motion());
    state["sleeping"] = host.motion().filter(|pose| pose.3).count().into();
    Ok(state)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::project::Project;
    use frontier_world::{FbmParams, FbmRecipe, FbmTerrain};

    // Observe native releases without linking the renderer or a rigid solver.
    #[derive(Default)]
    struct Recorder {
        events: Vec<Value>,
        releases: Vec<Motion>,
        ticks: u32,
    }
    impl Recorder {
        fn accept(&mut self, update: Update) {
            self.events.extend(update.events);
            for body in update.bodies {
                self.releases.push((
                    self.releases.len() as u64,
                    body.pivot.center_m(),
                    [0., 0., 0., 1.],
                    false,
                ));
            }
        }
    }
    impl Host for Recorder {
        fn apply(&mut self, _: &World, update: Update) {
            self.accept(update);
        }
    }
    impl HeadlessHost for Recorder {
        fn dynamics(&mut self, _: &mut World, dt: f32) -> Result<()> {
            assert_eq!(dt, 1. / 60.);
            if self.ticks == 180 {
                assert!(!self.releases.is_empty());
            }
            self.ticks += 1;
            Ok(())
        }
        fn rigid_digest(&self) -> Result<u64> {
            Ok(u64::from(self.ticks))
        }
        fn motion(&self) -> impl Iterator<Item = Motion> {
            self.releases.iter().copied()
        }
    }
    impl LiveHost for Recorder {
        type Prepared = Update;
        fn prepare(&self) -> impl FnOnce(&World, Update, bool) -> Update + Send + 'static {
            |_: &World, update: Update, _: bool| update
        }
        fn publish(&mut self, update: Update) {
            self.accept(update);
        }
    }

    #[test]
    fn bridge_headless_and_live_schedules_publish_the_same_releases() -> Result<()> {
        let project = Project::read(include_bytes!("../../examples/bridge.json").as_slice())?;
        let source = FbmTerrain::new(
            project.seed,
            FbmParams {
                recipe: FbmRecipe::Eroded,
                ..Default::default()
            },
        )?;
        let mut world =
            World::from_fbm_terrain(source.with_native_detail().with_physical_waterfalls())
                .with_vegetation()
                .with_module_flora(true);
        let mut session = project.mount(&mut world)?;
        let (mut live_world, mut live_session) = (world.clone(), session.clone());
        let mut offline = Recorder::default();
        let state = run_headless(&mut session, &mut world, 181, None, &mut offline)?;
        assert_eq!(state["tick"], 181);
        assert_eq!(state["bodies"], offline.releases.len());
        assert_eq!(state["rigid_digest"], "00000000000000b5");

        let mut schedule = Schedule::new(Some(181));
        let mut live = Recorder::default();
        schedule.advance(&mut live_session, &mut live_world, 4., &mut live)?;
        assert_eq!(live_session.completed_ticks(), 6);
        while live_session.completed_ticks() < 181 {
            while !schedule.ready() {
                std::thread::yield_now();
            }
            schedule.advance(&mut live_session, &mut live_world, 0., &mut live)?;
        }
        assert!(!schedule.pending());
        assert_eq!(live_session.describe(), session.describe());
        assert_eq!(live.events, offline.events);
        assert_eq!(live.releases, offline.releases);
        assert!(live_world.changed_override_cells(&world).is_empty());
        Ok(())
    }
}
