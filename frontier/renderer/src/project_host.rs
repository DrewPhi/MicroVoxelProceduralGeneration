//! Shared native project adapter. Only the windowed path owns a GPU.
use super::{edit_cache::{Builder, EditStage}, mining::Mining, Camera, Result};
use frontier_runtime::{
    editor::{Dynamics, Editor},
    project::{BodyVoxels, Project, Session, Update},
    simulation,
};
use frontier_world::World;
use glam::Vec3;
use std::env;
use std::path::Path;

#[path = "project_checkpoint.rs"]
pub(crate) mod checkpoint;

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
    if crate::flags::studio() && !project.uses_volume_renderer() {
        return Err("Studio requires a highlands or empty project".into());
    }
    if project.uses_volume_renderer() && env::var_os("FRONTIER_ROWBOAT").is_some() {
        return Err("Volume projects require standalone play without a boat fixture".into());
    }
    Ok(Some(project))
}

pub(crate) struct Prepared<E> {
    bodies: Vec<crate::falling_body::FallingBody>,
    status: String,
    edit: Option<E>,
}

pub(crate) struct Adapter<'a, Scene> {
    pub(crate) mining: &'a mut Mining,
    pub(crate) scene: Scene,
}

/// Live worker and synchronous/headless hosts must launch identical debris.
fn prepare_bodies(update: Update, seed: u64) -> Vec<crate::falling_body::FallingBody> {
    use crate::falling_body::FallingBody;
    use frontier_world::tree_felling::DetachedVoxelBody;
    let mut impulses = update.impulses.into_iter();
    let mut bodies: Vec<_> = update
        .bodies
        .into_iter()
        .map(|piece| {
            let mut body = match piece.voxels {
                BodyVoxels::Detailed(voxels) => FallingBody::new(
                    DetachedVoxelBody {
                        pivot: piece.pivot,
                        module: piece.module,
                        voxels,
                    },
                    Vec3::ZERO,
                    seed,
                ),
                BodyVoxels::Terrain(rock) => FallingBody::from_runs(rock, Vec3::ZERO),
            };
            if let Some((point, impulse)) = impulses.next().filter(|(_, j)| *j != [0.; 3]) {
                let site = body.contact_site(glam::DVec3::from_array(point));
                body.contact_reaction(site, glam::DVec3::from_array(impulse));
            }
            body
        })
        .collect();
    FallingBody::share_payloads(&mut bodies);
    bodies
}

impl<T> simulation::Host for Adapter<'_, T> {
    fn apply(&mut self, world: &World, update: Update) {
        if !update.events.is_empty() {
            eprintln!("project update {}", update.status());
        }
        if !update.bodies.is_empty() {
            self.mining
                .ingest_prepared(prepare_bodies(update, world.seed()));
        }
    }
}

impl<S: EditStage> simulation::LiveHost for Adapter<'_, Option<S>> {
    type Prepared = Prepared<S::Edit>;

    fn prepare(&self) -> impl FnOnce(&World, Update, bool) -> Self::Prepared + Send + 'static {
        let builder = self.scene.as_ref().and_then(|stage| stage.prepare_edit());
        move |world: &World, update: Update, changed: bool| {
            let status = update.status().to_string();
            let bodies = prepare_bodies(update, world.seed());
            let edit = builder.filter(|_| changed).map(|builder| builder.build(world));
            Prepared {
                bodies,
                status,
                edit,
            }
        }
    }

    fn publish(&mut self, prepared: Self::Prepared) {
        if let (Some(stage), Some(edit)) = (self.scene.as_mut(), prepared.edit) {
            stage.stage_edit(edit);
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
        self.mining.assign_project_labels()
    }

    fn dynamics(&mut self, world: &mut World, dt: f32) -> Result<()> {
        self.mining.advance(world, self.scene, false, dt);
        if self.mining.pending() {
            self.mining.finish_pending(world)?;
        }
        // Record identities even if a later tick retires one of the bodies.
        // A checkpoint can then resume without recycling its label.
        self.mining.assign_project_labels()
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
            let id = self.mining.project_label(b.id)
                .expect("project labels assigned before motion inspection");
            (id, p.to_array(), q.to_array(), b.sleeping())
        })
    }
}

impl Dynamics for Adapter<'_, Camera> {
    fn snapshot(&self, session: &Session, world: &World) -> Result<Vec<u8>> {
        let (mut header, bytes) = checkpoint::encode(session, world, self.mining)?;
        header.extend(bytes);
        Ok(header)
    }

    fn restore(&mut self, data: &[u8], session: &mut Session, world: &mut World) -> Result<()> {
        checkpoint::decode(data, session, world, self.mining)
    }

    fn assign_ids(&mut self) -> Result<()> {
        self.mining.assign_project_labels()
    }

}

pub(super) struct Host<E> {
    pub restored_mining: Option<Mining>,
    schedule: simulation::Schedule<Prepared<E>>,
    pub session: Session,
}

#[cfg(test)]
impl Host<()> {
    fn step(session: &mut Session, world: &mut World, mining: &mut Mining) -> Result<()> {
        simulation::step(session, world, &mut Adapter { mining, scene: () })
    }
}

impl<E: Send + 'static> Host<E> {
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
            restored_mining: None,
        })
    }

    /// A draft fork has a new timeline. Discard pending publications with
    /// the old schedule before accepting the replacement session.
    pub(crate) fn replace_draft(&mut self, session: Session) {
        self.schedule = simulation::Schedule::new(None);
        self.session = session;
    }

    pub fn advance(
        &mut self,
        world: &mut World,
        mining: &mut Mining,
        dt: f32,
        edits: Option<impl EditStage<Edit = E>>,
    ) -> Result<()> {
        self.schedule.advance(
            &mut self.session,
            world,
            dt,
            &mut Adapter {
                mining,
                scene: edits,
            },
        )
    }

    pub fn run_headless(&mut self, world: &mut World) -> Result<bool> {
        if let Some(path) = env::var_os("FRONTIER_PROJECT_COMMANDS") {
            let mut mining = Mining::new(true);
            let mut adapter = Adapter {
                mining: &mut mining,
                scene: Camera::fixture(),
            };
            let mut editor = Editor::new(&mut self.session, world, &mut adapter)?;
            if path == "-" {
                editor.run(std::io::stdin().lock(), std::io::stdout().lock())?;
            } else {
                let file = std::io::BufReader::new(std::fs::File::open(path)?);
                editor.run(file, std::io::stdout().lock())?;
            }
            editor.finish()?;
            return Ok(true);
        }
        let Some(ticks) = env::var_os("FRONTIER_PROJECT_TICKS") else {
            if crate::flags::studio() { return Ok(false); }
            if let Some(path) = env::var_os("FRONTIER_PROJECT_RESTORE") {
                let mut mining = Mining::new(true);
                checkpoint::restore(Path::new(&path), &mut self.session, world, &mut mining)?;
                self.restored_mining = Some(mining);
            }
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
mod window_tests {
    use super::*;
    use simulation::LiveHost;

    pub(super) struct Recorder<'a>(Option<&'a mut Vec<u64>>);

    #[derive(Clone)]
    struct Revision;
    impl Builder for Revision {
        type Edit = u64;
        fn build(self, world: &World) -> u64 { world.revision() }
    }

    impl EditStage for Recorder<'_> {
        type Edit = u64;

        fn prepare_edit(&self) -> Option<impl Builder<Edit = u64>> {
            self.0.as_ref()?;
            Some(Revision)
        }

        fn stage_edit(&mut self, edit: u64) {
            self.0.as_mut().unwrap().push(edit);
        }
    }

    #[test]
    fn project_stages_only_changed_snapshots_with_a_live_window() {
        let world = World::empty(17);
        let update = || Update {
            events: Vec::new(),
            bodies: Vec::new(),
            impulses: Vec::new(),
        };
        let mut mining = Mining::new(true);
        let mut staged = Vec::new();
        let mut adapter = Adapter {
            mining: &mut mining,
            scene: Some(Recorder(Some(&mut staged))),
        };
        let unchanged = adapter.prepare()(&world, update(), false);
        assert!(unchanged.edit.is_none());
        adapter.publish(unchanged);
        let changed = adapter.prepare()(&world, update(), true);
        adapter.publish(changed);

        // The display can disappear between worker dispatch and publication.
        let in_flight = adapter.prepare()(&world, update(), true);
        assert!(in_flight.edit.is_some());
        adapter.scene = None;
        adapter.publish(in_flight);
        assert!(adapter.prepare()(&world, update(), true).edit.is_none());
        adapter.scene = Some(Recorder(None));
        assert!(adapter.prepare()(&world, update(), true).edit.is_none());
        assert_eq!(staged, [world.revision()]);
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
    host.advance(&mut world, &mut mining, 1. / 60., None::<window_tests::Recorder>)?;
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
        host.advance(&mut world, &mut mining, 0., None::<window_tests::Recorder>)?;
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

#[cfg(test)]
#[test]
fn command_history_restores_falling_ids_and_rejects_stale_writes() -> Result<()> {
    use frontier_runtime::editor::{Command, Edit};
    use frontier_world::{FbmParams, FbmRecipe, FbmTerrain};
    let project = Project::read(include_bytes!("../../examples/bridge.json").as_slice())?;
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
    let mut session = project.mount(&mut world)?;
    let mut mining = Mining::new(true);
    let mut adapter = Adapter {
        mining: &mut mining,
        scene: Camera::fixture(),
    };
    let mut editor = Editor::new(&mut session, &mut world, &mut adapter)?;
    let edit = |x, expect: &str| Edit {
        at: [x, 48, 0],
        size: [1, 1, 1],
        expect: expect.into(),
        material: "ice".into(),
    };
    assert!(editor
        .execute(Command::Transaction {
            edits: vec![edit(0, "wood"), edit(1, "stone")],
            if_version: Some(0)
        })
        .is_err());
    editor.execute(Command::AssertCell {
        at: [0, 48, 0],
        material: "wood".into(),
    })?;
    editor.execute(Command::Step { ticks: 181 })?;
    let poses = editor.execute(Command::Motion { start: 0 })?;
    assert!(!poses["result"].as_array().unwrap().is_empty());
    editor.execute(Command::Undo)?;
    assert!(editor
        .execute(Command::Transaction {
            edits: vec![edit(0, "wood")],
            if_version: Some(0)
        })
        .is_err());
    editor.execute(Command::Redo)?;
    let restored = editor.execute(Command::Motion { start: 0 })?;
    assert_eq!(poses["result"], restored["result"]);
    editor.execute(Command::Undo)?;
    editor.execute(Command::Transaction {
        edits: vec![edit(0, "wood")],
        if_version: Some(4),
    })?;
    assert!(editor.execute(Command::Redo).is_err());
    Ok(())
}
