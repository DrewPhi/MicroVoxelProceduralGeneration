//! Structural load, creature simulation, rigid contacts and fracture handoff.
use super::{Session, Tick};
use crate::{physics, play_water, edit_cache::EditStage, shared_world, Camera, Result};

impl<E: Send + 'static> Session<E> {
    pub(crate) fn advance_actors(
        &mut self,
        tick: Tick<'_>,
        mining_active: bool,
        streaming_view: Option<(Camera, f32)>,
        parked_start: Option<Camera>,
        pilot_start: Option<Camera>,
        edits: Option<impl EditStage<Edit = E>>,
    ) -> Result<()> {
        let Tick { dt, air, .. } = tick;
        let start = crate::mining::Mining::profile_physics();
        if let Some(mining) = &mut self.mining {
            if !mining_active {
                mining.release_creature_keys();
            }
            if tick.pick_replay {
                // Window focus changes must not release a fixed input.
                mining.repeat(true);
            }
            // Buoyancy sees the most recently published native surface. Clear
            // stale crests after terrain edits before sampling displaced water.
            let surface = self
                .play_water
                .as_mut()
                .filter(|_| play_water::physical_surface(&self.world))
                .and_then(|water| {
                    water.motion.observe(&self.world);
                    (water.motion.ocean.field.limit() > 0
                        || water.motion.regions().next().is_some())
                    .then_some(&water.motion)
                });
            if let Some(host) = &mut self.project {
                host.advance(&mut self.world, mining, dt, edits)?;
            }
            if tick.walking
                && physics::enabled()
                && self.aircraft.is_none()
                && !tick.teleporting
                && self.rowing.as_ref().is_none_or(|(boat, _)| !boat.aboard())
            {
                mining
                    .support
                    .standing_load(&self.world, &self.walking, dt, mining.carried_kg());
            }
            mining.grove_trial(&mut self.world);
            mining.rotor_trial(
                &self.world,
                dt,
                air,
                if tick.walking {
                    self.walking.occupied_bounds()
                } else {
                    None
                },
            )?;
            if !tick.teleporting {
                let walker = tick.walking
                    && self.aircraft.is_none()
                    && self.rowing.as_ref().is_none_or(|(boat, _)| !boat.aboard());
                mining.creature_trial(
                    &mut self.world,
                    self.camera,
                    streaming_view,
                    dt,
                    air,
                    walker.then_some(&mut self.walking),
                    surface,
                );
            }
            mining.interactive_contacts = physics::enabled()
                && !shared_world::enabled()
                && !tick.fixed_replay
                && !tick.tracing
                && !tick.pick_replay;
            mining.track_wreckage(
                !self.destruction.bodies.is_empty()
                    || self.parked_aircraft.is_some()
                    || self.aircraft.is_some(),
            );
            if tick.walking && !tick.teleporting && self.aircraft.is_none()
                && self.rowing.as_ref().is_none_or(|(boat, _)| !boat.aboard())
                && crate::walking::impact::enabled()
            {
                mining.contacts.walker = self.walking.rubble_target(mining.carried_kg());
            }
            let prepared = crate::mining::Mining::profile_physics();
            mining.advance_in_scene(
                &mut self.world,
                self.camera,
                mining_active,
                dt,
                surface,
                self.rowing.as_mut(),
                Some(air),
                Some(crate::mining::FlightScene {
                    parked: self.parked_aircraft.as_mut(),
                    pilot: self.aircraft.as_mut().map(|plane| {
                        let pose = plane.exterior_pose().unwrap_or(self.camera);
                        (plane, pose)
                    }),
                    wreckage: &mut self.destruction,
                }),
            );
            if let Some(walker) = mining.contacts.walker.take() {
                walker.publish(&mut self.walking);
            }
            if let Some(water) = self
                .play_water
                .as_mut()
                .filter(|_| play_water::physical_surface(&self.world))
            {
                mining.creature_wakes(&self.world, &mut water.motion);
            }
            let integrated = crate::mining::Mining::profile_physics();
            if physics::enabled() && dt > 0. {
                if let Some((plane, pose)) = &mut self.parked_aircraft {
                    plane.strike_debris(
                        parked_start.unwrap_or(*pose),
                        pose,
                        &mut mining.detached,
                        &mut mining.contacts,
                        &mut self.destruction,
                    );
                }
                if let Some(plane) = &mut self.aircraft {
                    let start =
                        pilot_start.unwrap_or_else(|| plane.exterior_pose().unwrap_or(self.camera));
                    plane.strike_piloted(
                        &self.world,
                        start,
                        &mut self.camera,
                        &mut mining.detached,
                        &mut mining.contacts,
                        &mut self.destruction,
                    );
                }
                let struck = crate::mining::Mining::profile_physics();
                if self.rowing.is_none() {
                    self.destruction.resolve_actors_in(
                        &mut mining.detached,
                        &mut mining.contacts,
                        None,
                        &self.world,
                        dt,
                    );
                }
                if let (Some(a),Some(b),Some(c),Some(d)) = (start,prepared,integrated,struck) {
                    eprintln!("physics_actors prepare_us={} integrate_us={} aircraft_us={} wreckage_us={}",
                        (b-a).as_micros(), (c-b).as_micros(), (d-c).as_micros(), d.elapsed().as_micros());
                }
            }
        }
        Ok(())
    }

    pub(crate) fn finish_impacts(&mut self, tick: Tick<'_>) -> Result<()> {
        let dt = tick.dt;
        if let Some(water) = &mut self.play_water {
            let start = crate::mining::Mining::profile_physics();
            let impacts = self
                .destruction
                .falling_fragments()
                .chain(self.mining.iter().flat_map(|m| m.water_impacts(dt)));
            water.impacts(&self.world, self.camera.position, impacts);
            if let Some(t) = start {
                eprintln!("physics_coupling water_us={}", t.elapsed().as_micros());
            }
        }
        // Consume water sweeps with the original body indices before replacing
        // a parent with its children. Only deterministic replays join workers
        // at frame boundaries. Interactive play polls them asynchronously.
        if tick.fixed_replay || tick.tracing {
            if let Some(mining) = self.mining.as_mut().filter(|m| m.pending()) {
                mining.finish_pending(&mut self.world)?;
            }
        }
        Ok(())
    }
}
