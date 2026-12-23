//! Shared native project adapter. Only the windowed path owns a GPU.
use super::{mining::Mining, Camera, Result};
use frontier_runtime::project::{Project, Session};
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
    Ok(Some(Project::read(std::fs::File::open(path)?)?))
}
struct Prepared {
    scene: Session,
    world: World,
    bodies: Vec<crate::falling_body::FallingBody>,
    status: String,
    edit: Option<crate::native_lattice::PreparedInitialWindow>,
}
struct Pending {
    revision: u64,
    job: std::thread::JoinHandle<std::result::Result<Prepared, String>>,
}

pub(super) struct Host {
    pending: Option<Pending>,
    pub session: Session,
    elapsed: f64,
    until: Option<u32>,
}
impl Host {
    pub fn mount(project: Project, world: &mut World) -> Result<Self> {
        let session = project.mount(world)?;
        eprintln!("project mounted {}", session.describe());
        Ok(Self {
            session,
            pending: None,
            elapsed: 0.,
            until: env::var("FRONTIER_PROJECT_UNTIL")
                .ok()
                .map(|s| s.parse())
                .transpose()?,
        })
    }
    fn step(session: &mut Session, world: &mut World, mining: &mut Mining) -> Result<()> {
        let update = session.step(world)?;
        if !update.events.is_empty() {
            eprintln!("project update {}", update.status());
        }
        if !update.bodies.is_empty() {
            mining.ingest_detached(update.bodies, Vec3::ZERO, world.seed());
        }
        Ok(())
    }
    pub fn advance(
        &mut self,
        world: &mut World,
        mining: &mut Mining,
        dt: f32,
        mut lattice: Option<&mut crate::native_lattice::NativeLattice>,
    ) -> Result<()> {
        if self.until == Some(self.session.completed_ticks()) {
            return Ok(());
        }
        self.elapsed += f64::from(dt) * 60.;
        // Never commit an older snapshot over a new player edit. Only the
        // command cursor waits for the worker. Existing rigid bodies keep moving.
        if self.pending.as_ref().is_some_and(|p| !p.job.is_finished()) {
            return Ok(());
        }
        if let Some(p) = self.pending.take() {
            let result = p
                .job
                .join()
                .map_err(|_| "structural project worker interrupted")?;
            if p.revision == world.revision() {
                let next = result?;
                if world.shares_terrain_source_lineage(&next.world) {
                    if let (Some(lattice), Some(edit)) = (lattice.as_deref_mut(), next.edit) {
                        lattice.stage_edit(edit);
                    }
                    *world = next.world;
                    self.session = next.scene;
                    if !next.bodies.is_empty() {
                        mining.ingest_prepared(next.bodies);
                    }
                    eprintln!("project update {}", next.status);
                    self.elapsed -= 1.;
                }
            }
        }
        // Keep deferred ticks for the next frame. Avoid a catch-up spiral if
        // a busy world repeatedly invalidates a support job.
        for _ in 0..6 {
            if self.until == Some(self.session.completed_ticks()) {
                eprintln!("project paused {}", self.session.describe());
                break;
            }
            if self.elapsed < 1. {
                break;
            }
            if self.session.structural_tick_due() {
                let mut scene = self.session.clone();
                let mut snapshot = world.clone();
                let revision = snapshot.revision();
                let builder = lattice.as_deref().and_then(|l| l.edit_builder());
                let job = std::thread::Builder::new()
                    .name("project-support".into())
                    .spawn(move || {
                        let update = scene.step(&mut snapshot)?;
                        let status = update.status().to_string();
                        let seed = snapshot.seed();
                        let bodies = update
                            .bodies
                            .into_iter()
                            .map(|b| crate::falling_body::FallingBody::new(b, Vec3::ZERO, seed))
                            .collect();
                        let edit = builder
                            .filter(|_| snapshot.revision() != revision)
                            .map(|builder| builder.build(&snapshot));
                        Ok(Prepared {
                            edit,
                            scene,
                            world: snapshot,
                            bodies,
                            status,
                        })
                    })?;
                self.pending = Some(Pending {
                    revision: world.revision(),
                    job,
                });
                break;
            }
            Self::step(&mut self.session, world, mining)?;
            self.elapsed -= 1.;
        }
        Ok(())
    }
    pub fn run_headless(&mut self, world: &mut World) -> Result<bool> {
        let Some(ticks) = env::var_os("FRONTIER_PROJECT_TICKS") else {
            return Ok(false);
        };
        let ticks: u32 = ticks.to_str().ok_or("invalid tick count")?.parse()?;
        if ticks > 216000 {
            return Err("headless run exceeds one hour".into());
        }
        let mut mining = Mining::new(true);
        if let Some(path) = env::var_os("FRONTIER_PROJECT_RESTORE") {
            checkpoint::restore(Path::new(&path), &mut self.session, world, &mut mining)?;
        }
        let mut camera = Camera::fixture();
        camera.set_explicit_pose(Some(self.session.eye), Some(self.session.target));
        for _ in 0..ticks {
            Self::step(&mut self.session, world, &mut mining)?;
            mining.advance(world, camera, false, 1. / 60.);
            if mining.pending() {
                mining.finish_pending(world)?;
            }
        }
        let mut state = self.session.describe();
        if let Some(path) = env::var_os("FRONTIER_PROJECT_QUERIES") {
            state["queries"] = self.session.inspect(world, std::fs::File::open(path)?)?;
        }
        if let Some(path) = env::var_os("FRONTIER_PROJECT_CHECKPOINT") {
            checkpoint::save(Path::new(&path), &self.session, world, &mining)?;
        }
        state["rigid_digest"] =
            format!("{:016x}", crate::mining::session::trace_state(&mining)?).into();
        state["bodies"] = mining.detached.len().into();
        state["motion"] = Session::motion_sample(mining.detached.iter().map(|b| {
            let (p, q) = b.world_pose();
            (b.id, p.to_array(), q.to_array(), b.sleeping())
        }));
        state["sleeping"] = mining
            .detached
            .iter()
            .filter(|b| b.sleeping())
            .count()
            .into();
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
        let worker = host
            .pending
            .as_ref()
            .expect("expected project support check");
        while !worker.job.is_finished() {
            std::thread::yield_now();
        }
        host.advance(&mut world, &mut mining, 0., None)?;
    }
    assert!(host.pending.is_none());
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
