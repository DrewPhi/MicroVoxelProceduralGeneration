//! One shared read of the admitted scene. Borrowing the current revision
//! prevents a consumer from storing stale actor lists or editing the world.
use crate::{
    aircraft::Aircraft, destruction::Fragment, mining::Mining, simulation::Session, water_view,
    Camera,
};
use frontier_world::World;
use std::time::Instant;

pub(crate) struct View<'a> {
    pub world: &'a World,
    pub camera: Camera,
    pub display: Camera,
    pub aircraft: Option<&'a Aircraft>,
    pub parked: Option<&'a (Aircraft, Camera)>,
    pub bodies: &'a [Fragment],
    pub models: Option<&'a Mining>,
    pub vessel: Option<&'a Mining>,
    pub water: water_view::Surface<'a>,
    pub airborne: water_view::Airborne<'a>,
    pub aspect: f32,
    pub active: bool,
    pub now: Instant,
}

// The consumer owns its own state and output. For example, the desktop host
// records GPU uploads, while an inspector can return a first hit directly.
pub(crate) trait Consumer {
    type Output;
    fn publish(&mut self, scene: View<'_>) -> Self::Output;
}

impl<E> Session<E> {
    pub(crate) fn publish<C: Consumer>(
        &self,
        consumer: &mut C,
        display: Camera,
        aspect: f32,
        active: bool,
        now: Instant,
    ) -> C::Output {
        // Boat timber belongs to the vessel even when its geometry is drawn
        // alongside the player's rigid bodies. Never add it to mining gravity.
        let vessel = self.rowing.as_ref().map(|(_, models)| models);
        let models = self
            .skipping
            .as_ref()
            .map(|trial| &trial.models)
            .or(self.mining.as_ref())
            .or(vessel);
        consumer.publish(View {
            world: &self.world,
            camera: self.camera,
            display,
            aircraft: self.aircraft.as_ref(),
            parked: self.parked_aircraft.as_ref(),
            bodies: &self.destruction.bodies,
            models,
            vessel: vessel.filter(|_| self.mining.is_some()),
            water: water_view::Surface::new(self.play_water.as_ref()),
            airborne: water_view::Airborne::new(
                self.play_water.as_ref(),
                self.world.highlands_spring.is_some(),
            ),
            aspect,
            active,
            now,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{camera, player_edit::PlayerEdit, simulation::Input, world_weather::Clock};
    use frontier_runtime::weather::SolarClock;
    use frontier_world::{raycast_solid, Cell, Material};
    use glam::{DVec3, Vec3};

    struct Inspector;
    impl Consumer for Inspector {
        type Output = (u64, Option<Cell>);

        fn publish(&mut self, scene: View<'_>) -> Self::Output {
            let (origin, direction) = camera::pick_ray(scene.world, scene.display);
            let hit = raycast_solid(
                scene.world,
                origin.to_array(),
                direction.as_dvec3().to_array(),
                6.,
            );
            assert!(scene.airborne.is_empty());
            (scene.world.revision(), hit.map(|h| h.cell))
        }
    }

    #[test]
    fn headless_movement_and_publication_observe_construction_and_removal() {
        let mut camera = Camera::fixture();
        camera.position = DVec3::new(0.03125, 0.03125, 0.03125);
        camera.pitch = 0.;
        camera.yaw = 0.;
        let clock = Clock::new(0., SolarClock::new(0., 1200.));
        let mut scene = Session::<()>::new(
            World::empty(44),
            camera,
            clock,
            PlayerEdit::new(false, Default::default()),
        );
        let mut inspector = Inspector;
        let mut observe =
            |s: &Session<()>| s.publish(&mut inspector, s.camera, 1., true, Instant::now());
        let start = observe(&scene);
        assert!(start.1.is_none());
        let block = Cell { x: 0, y: 0, z: 24 };
        scene.world.set(block, Material::Stone);
        let revision = scene.world.revision();
        let air = crate::aircraft::Air {
            frame: None,
            fraction: 0.,
            fallback: Vec3::ZERO,
        };
        let input = Input {
            movement: Vec3::Z,
            piloting: true,
            ..Default::default()
        };
        scene.move_player(1. / 60., air, input);
        assert!(scene.camera.position.z > camera.position.z);
        assert_ne!(start.0, revision);
        assert_eq!(observe(&scene), (revision, Some(block)));
        assert_eq!(scene.world.revision(), revision);
        scene.world.set(block, Material::Air);
        let end = observe(&scene);
        assert_ne!(end.0, revision);
        assert!(end.1.is_none());
    }
}
