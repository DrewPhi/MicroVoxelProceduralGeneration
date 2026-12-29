//! Publish scene model poses, rigid bodies, water geometry and shadow receivers.
use super::*;

impl scene_view::Consumer for Gpu {
    type Output = ();

    fn publish(&mut self, scene: scene_view::View<'_>) {
        if let Some(terrain) = self.earth.get() {
            terrain.ocean(&self.queue, scene.water);
        }
        self.set_aircraft_pose(scene.world, scene.aircraft, scene.parked, scene.camera);
        self.update_fragments(scene.bodies, scene.display);
        self.update_water_geometry(scene.airborne, scene.display);
        self.update_scene_models(
            scene.models,
            scene.vessel,
            scene.display,
            scene.aspect,
            scene.active,
            scene.now,
        );
    }
}

impl Gpu {
    pub(crate) fn set_aircraft_pose(
        &mut self,
        world: &World,
        aircraft: Option<&aircraft::Aircraft>,
        parked: Option<&(aircraft::Aircraft, Camera)>,
        camera: Camera,
    ) {
        self.airframe_pose = aircraft
            .map(|plane| plane.presentation(camera))
            .or_else(|| {
                parked.map(|(plane, pose)| aircraft::Presentation {
                    engine_running: false,
                    ..plane.presentation(*pose)
                })
            });
        if let Some(pose) = self.airframe_pose {
            if self
                .airframe
                .as_ref()
                .is_none_or(|model| model.samples != self.sample_count || model.kind != pose.kind)
            {
                self.airframe = Some(aircraft_model::Model::new_for(
                    &self.device,
                    self.scene_format,
                    self.sample_count,
                    pose.kind,
                ));
            }
        }
        if let (Some(model), Some(pose)) = (&mut self.airframe, self.airframe_pose) {
            if let Some(plane) = aircraft.or_else(|| parked.map(|(plane, _)| plane)) {
                model.set_structure(&self.device, plane.attached());
            }
            model.update_airflow(
                &self.device,
                &self.queue,
                aircraft.and_then(aircraft::Aircraft::airflow),
            );
            let controls = self
                .rolling
                .as_ref()
                .and_then(|r| r.lattice.as_ref())
                .and_then(|lattice| lattice.controls_for_chart(world));
            model.update_chart(world, &self.queue, pose.pose.position, controls);
        }
    }

    pub(crate) fn update_fragments(&mut self, bodies: &[destruction::Fragment], camera: Camera) {
        // Compile the debris pipeline when the aircraft first appears so a
        // driver's first-use compilation does not land on the impact frame.
        if (!bodies.is_empty() || self.airframe_pose.is_some())
            && self
                .fragments
                .as_ref()
                .is_none_or(|display| display.samples != self.sample_count)
        {
            self.fragments = Some(destruction_gpu::Display::new(
                &self.device,
                self.scene_format,
                self.sample_count,
            ));
        }
        if let Some(display) = &mut self.fragments {
            display.update(&self.device, &self.queue, bodies, camera);
        }
    }
    pub(crate) fn update_water_geometry(
        &mut self,
        frame: water_view::Airborne<'_>,
        camera: Camera,
    ) {
        if !frame.is_empty()
            && self
                .airborne_water
                .as_ref()
                .is_none_or(|display| display.samples != self.sample_count)
        {
            self.airborne_water = Some(water_voxel_gpu::Display::new(
                &self.device,
                self.scene_format,
                self.sample_count,
            ));
        }
        if let Some(display) = &mut self.airborne_water {
            display.update(&self.device, &self.queue, frame, camera);
        }
    }

    pub(crate) fn update_mining(
        &mut self,
        mining: Option<&mining::Mining>,
        camera: Camera,
        aspect: f32,
        active: bool,
        now: Instant,
    ) {
        self.update_scene_models(mining, None, camera, aspect, active, now);
    }

    pub(crate) fn update_scene_models(
        &mut self,
        mining: Option<&mining::Mining>,
        vessel: Option<&mining::Mining>,
        camera: Camera,
        aspect: f32,
        active: bool,
        now: Instant,
    ) {
        // Allocate the pipeline with the practice scene or held bomb.
        // A first collapse should not compile shaders on the contact frame.
        let practice = mining::demolition::requested();
        let Some(mining) = mining.filter(|mining| practice || mining.has_models(active) || vessel.is_some())
        else {
            // The compositor restores the cached standing-only depth after
            // the last detached caster disappears from the scene.
            if let Some(display) = &mut self.mining_display {
                display.clear();
            }
            return;
        };
        if (mining.has_detached() || mining.has_creatures() || practice || mining::bombs_enabled())
            && self
                .earth.get_mut()
                .is_some_and(|terrain| terrain.enable_moving_shadows(&self.device))
        {
            // Rebind even if a held tool already allocated the body display
            // before an animal or detached assembly appeared in the scene.
            self.mining_display = None;
        }
        let receiver = self
            .rolling
            .as_ref()
            .map(|rolling| &rolling.woodland_shadow().receiver)
            .or_else(|| self.earth.get().map(|terrain| terrain.shadow_receiver()));
        if self
            .mining_display
            .as_ref()
            .is_none_or(|display| display.samples != self.sample_count)
        {
            self.mining_display = Some(mining_gpu::Display::new(
                &self.device,
                self.scene_format,
                self.sample_count,
                receiver,
            ));
        }
        self.mining_display.as_mut().unwrap().update(
            &self.device,
            &self.queue,
            mining,
            vessel,
            camera,
            aspect,
            active,
            now,
            receiver,
        );
    }
}
