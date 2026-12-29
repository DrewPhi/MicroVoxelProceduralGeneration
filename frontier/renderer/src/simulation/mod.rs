//! The persistent running scene, independent of the window and render backend.
//! E is a worker-produced edit payload. The host supplies a publisher only when
//! a derived cache actually needs it. All systems edit this one World.
use crate::{
    aircraft, destruction, discrete_water_live, falling_body, frigate, mining, physics, play_water,
    player_edit, project_host, rowboat, walking, world_weather, Camera,
};
use frontier_world::World;
use glam::Vec3;

mod actors;
mod movement;
mod water;
pub(crate) use movement::Input;
pub(crate) use water::BoatInput;

pub(crate) struct Session<E> {
    pub(crate) world: World,
    pub(crate) camera: Camera,
    pub(crate) walking: walking::WalkingCamera,
    pub(crate) aircraft: Option<aircraft::Aircraft>,
    pub(crate) parked_aircraft: Option<(aircraft::Aircraft, Camera)>,
    pub(crate) flight_wind: Vec3,
    pub(crate) destruction: destruction::Scene,
    pub(crate) play_water: Option<play_water::Interactions>,
    pub(crate) player_edit: player_edit::PlayerEdit,
    pub(crate) mining: Option<mining::Mining>,
    pub(crate) voyage: Option<frigate::Trial>,
    pub(crate) rowing: Option<(rowboat::Boat, mining::Mining)>,
    pub(crate) skipping: Option<falling_body::skip_trial::Trial>,
    pub(crate) live_water: Option<discrete_water_live::WaterDriver>,
    pub(crate) wildlife_lens: mining::WildlifeLens,
    pub(crate) world_weather: Option<world_weather::Session>,
    pub(crate) weather_clock: world_weather::Clock,
    pub(crate) scene_time: physics::SceneTime,
    pub(crate) project: Option<project_host::Host<E>>,
}

/// Immutable inputs shared by all systems for one admitted slice of time.
#[derive(Clone, Copy)]
pub(crate) struct Tick<'a> {
    pub dt: f32,
    pub last: bool,
    pub air: aircraft::Air<'a>,
    pub walking: bool,
    pub teleporting: bool,
    pub fixed_replay: bool,
    pub pick_replay: bool,
    pub tracing: bool,
}

impl<E> Session<E> {
    pub(crate) fn new(
        world: World,
        camera: Camera,
        weather_clock: world_weather::Clock,
        player_edit: player_edit::PlayerEdit,
    ) -> Self {
        Self {
            world,
            camera,
            weather_clock,
            player_edit,
            walking: Default::default(),
            aircraft: None,
            parked_aircraft: None,
            flight_wind: Vec3::ZERO,
            destruction: destruction::Scene::interactive(),
            play_water: None,
            mining: None,
            voyage: None,
            rowing: None,
            skipping: None,
            live_water: None,
            wildlife_lens: Default::default(),
            world_weather: None,
            scene_time: Default::default(),
            project: None,
        }
    }

    pub(crate) fn receive_structural_bodies(
        &mut self,
        bodies: Vec<frontier_world::tree_felling::DetachedVoxelBody>,
    ) {
        if !bodies.is_empty() {
            self.mining
                .get_or_insert_with(Default::default)
                .ingest_detached(bodies, Vec3::ZERO, self.world.seed());
        }
    }
}
