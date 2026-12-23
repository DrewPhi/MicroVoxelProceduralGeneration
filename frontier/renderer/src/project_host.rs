//! Shared native project adapter. Only the windowed path owns a GPU.
use super::{mining::Mining, Camera, Result};
use frontier_runtime::{
    project::{Project, Session, Update},
    simulation,
};
use frontier_world::World;
use glam::Vec3;
use std::env;
use std::path::Path;

#[path = "project_checkpoint.rs"]
mod checkpoint;

pub(super) fn specification(playable: bool) -> Result<Option<Project>> {
    let Some(path) = env::var_os("FRONTIER_PROJECT") else {
        if env::var_os("FRONTIER_PROJECT_TICKS").is_some() {
            return Err("missing FRONTIER_PROJECT".into());
        }
        return Ok(None);
    };
    if !playable
        || !crate::physics::enabled()
        || crate::shared_world::enabled()
        || [
            "FRONTIER_WORLD_SAVE",
            "FRONTIER_GROVE_TRIAL",
            "FRONTIER_ROTOR_TRIAL",
        ]
        .iter()
        .any(|k| env::var_os(k).is_some())
    {
        return Err("projects require an unsaved standalone native physics scene".into());
    }
    let project = Project::read(std::fs::File::open(path)?)?;
    if project.is_highlands() && env::var_os("FRONTIER_ROWBOAT").is_some() {
        return Err("Highlands projects require standalone play without a boat fixture".into());
    }
    Ok(Some(project))
}

struct Prepared {
    bodies: Vec<crate::falling_body::FallingBody>,
    status: String,
    edit: Option<crate::native_lattice::PreparedInitialWindow>,
}

struct Adapter<'a, Scene> {
    mining: &'a mut Mining,
    scene: Scene,
}

impl<T> simulation::Host for Adapter<'_, T> {
    fn apply(&mut self, world: &World, update: Update) {
        if !update.events.is_empty() {
            eprintln!("project update {}", update.status());
        }
        if !update.bodies.is_empty() {
            self.mining
                .ingest_detached(update.bodies, Vec3::ZERO, world.seed());
        }
    }
}

impl simulation::LiveHost for Adapter<'_, Option<&mut crate::native_lattice::NativeLattice>> {
    type Prepared = Prepared;

    fn prepare(&self) -> impl FnOnce(&World, Update, bool) -> Prepared + Send + 'static {
        let builder = self.scene.as_deref().and_then(|l| l.edit_builder());
        move |world: &World, update: Update, changed: bool| {
            let status = update.status().to_string();
            let bodies = update
                .bodies
                .into_iter()
                .map(|b| crate::falling_body::FallingBody::new(b, Vec3::ZERO, world.seed()))
                .collect();
            let edit = builder.filter(|_| changed).map(|b| b.build(world));
            Prepared {
                bodies,
                status,
                edit,
            }
        }
    }

    fn publish(&mut self, prepared: Prepared) {
        if let (Some(lattice), Some(edit)) = (self.scene.as_deref_mut(), prepared.edit) {
            lattice.stage_edit(edit);
        }
        if !prepared.bodies.is_empty() {
            self.mining.ingest_prepared(prepared.bodies);
        }
        eprintln!("project update {}", prepared.status);
    }

    fn paused(&mut self, session: &Session) {
        eprintln!("project paused {}", session.describe());
    }
}

impl simulation::HeadlessHost for Adapter<'_, Camera> {
    fn start(&mut self, session: &mut Session, world: &mut World) -> Result<()> {
        if let Some(path) = env::var_os("FRONTIER_PROJECT_RESTORE") {
            checkpoint::restore(Path::new(&path), session, world, self.mining)?;
        }
        self.scene
            .set_explicit_pose(Some(session.eye), Some(session.target));
        Ok(())
    }

    fn dynamics(&mut self, world: &mut World, dt: f32) -> Result<()> {
        self.mining.advance(world, self.scene, false, dt);
        if self.mining.pending() {
            self.mining.finish_pending(world)?;
        }
        Ok(())
    }

    fn finish(&mut self, session: &Session, world: &World) -> Result<()> {
        if let Some(path) = env::var_os("FRONTIER_PROJECT_CHECKPOINT") {
            checkpoint::save(Path::new(&path), session, world, self.mining)?;
        }
        Ok(())
    }

    fn rigid_digest(&self) -> Result<u64> {
        crate::mining::session::trace_state(self.mining)
    }

    fn motion(&self) -> impl Iterator<Item = simulation::Motion> {
        self.mining.detached.iter().map(|b| {
            let (p, q) = b.world_pose();
            (b.id, p.to_array(), q.to_array(), b.sleeping())
        })
    }
}

pub(super) struct Host {
    schedule: simulation::Schedule<Prepared>,
    pub session: Session,
}

impl Host {
    pub fn mount(project: Project, world: &mut World) -> Result<Self> {
        let session = project.mount(world)?;
        eprintln!("project mounted {}", session.describe());
        let until = env::var("FRONTIER_PROJECT_UNTIL")
            .ok()
            .map(|s| s.parse())
            .transpose()?;
        Ok(Self {
            session,
            schedule: simulation::Schedule::new(until),
        })
    }

    #[cfg(test)]
    fn step(session: &mut Session, world: &mut World, mining: &mut Mining) -> Result<()> {
        simulation::step(session, world, &mut Adapter { mining, scene: () })
    }

    pub fn advance(
        &mut self,
        world: &mut World,
        mining: &mut Mining,
        dt: f32,
        lattice: Option<&mut crate::native_lattice::NativeLattice>,
    ) -> Result<()> {
        self.schedule.advance(
            &mut self.session,
            world,
            dt,
            &mut Adapter {
                mining,
                scene: lattice,
            },
        )
    }

    pub fn run_headless(&mut self, world: &mut World) -> Result<bool> {
        let Some(ticks) = env::var_os("FRONTIER_PROJECT_TICKS") else {
            return Ok(false);
        };
        let ticks = ticks.to_str().ok_or("invalid tick count")?.parse()?;
        let queries = env::var_os("FRONTIER_PROJECT_QUERIES");
        let state = simulation::run_headless(
            &mut self.session,
            world,
            ticks,
            queries.as_deref().map(Path::new),
            &mut Adapter {
                mining: &mut Mining::new(true),
                scene: Camera::fixture(),
            },
        )?;
        println!("{state}");
        Ok(true)
    }
}

#[cfg(test)]
#[test]
fn stale_post_removal_rechecks_player_edits_before_publication() -> Result<()> {
    use frontier_world::{Cell, FbmParams, FbmRecipe, FbmTerrain, Material};
    let manifest = include_str!("../../examples/bridge.json");
    let project = Project::read(manifest.as_bytes())?;
    let terrain = FbmTerrain::new(
        project.seed,
        FbmParams {
            recipe: FbmRecipe::Eroded,
            ..Default::default()
        },
    )?;
    let mut world =
        World::from_fbm_terrain(terrain.with_native_detail().with_physical_waterfalls())
            .with_vegetation()
            .with_module_flora(true);
    let mut host = Host::mount(project, &mut world)?;
    let mut mining = Mining::new(true);
    for _ in 0..120 {
        Host::step(&mut host.session, &mut world, &mut mining)?;
    }
    host.advance(&mut world, &mut mining, 1. / 60., None)?;
    let cell = Cell {
        y: host.session.origin.y + 40,
        ..host.session.origin
    };
    assert_eq!(world.material(cell), Material::Stone);
    world.set(cell, Material::Ice);
    for _ in 0..2 {
        assert!(host.schedule.pending());
        while !host.schedule.ready() {
            std::thread::yield_now();
        }
        host.advance(&mut world, &mut mining, 0., None)?;
    }
    assert!(!host.schedule.pending());
    assert_eq!(world.material(cell), Material::Ice);
    assert_eq!(
        world.material(Cell {
            y: cell.y + 1,
            ..cell
        }),
        Material::Stone
    );
    assert_eq!(host.session.describe()["tick"], 121);
    assert!(mining.detached.is_empty());
    Ok(())
}
