//! Camera motion, walking, flight and aircraft impacts. Audio and cursor
//! changes are consequences returned to the host, never simulation inputs.
use super::Session;
use crate::{aircraft, medium, mining, physics, shared_world, Camera};
use glam::{DVec3, Vec3};

#[derive(Default)]
pub(crate) struct Input {
    pub flight: aircraft::FlightInput,
    pub movement: Vec3,
    pub fast: bool,
    pub dive: bool,
    pub jump: bool,
    pub rotate_left: bool,
    pub rotate_right: bool,
    pub piloting: bool,
    pub seat_replay: bool,
    pub benchmark_flight: bool,
    pub teleporting: bool,
    pub fbm: bool,
    pub walking: bool,
    pub step_smoothing: bool,
}

#[derive(Default)]
pub(crate) struct Events {
    pub pilot_start: Option<Camera>,
    pub impact: bool,
    pub wrecked: bool,
    pub fracture: Option<f32>,
}

impl<E> Session<E> {
    pub(crate) fn advance_parked(&mut self, dt: f32, air: aircraft::Air<'_>) -> Option<Camera> {
        let parked_start = self.parked_aircraft.as_ref().map(|(_, pose)| *pose);
        if physics::enabled() {
            aircraft::advance_parked(
                &mut self.parked_aircraft,
                &mut self.world,
                &mut self.destruction,
                dt,
                air,
                self.play_water.as_mut().map(|w| &mut w.motion),
            );
        }
        parked_start
    }

    pub(crate) fn move_player(&mut self, dt: f32, air: aircraft::Air<'_>, input: Input) -> Events {
        let mut events = Events::default();
        let piloting = input.piloting;
        let seat_replay = input.seat_replay;
        let swimming_beside_boat = self.rowing.as_ref().is_some_and(|(boat, _)| !boat.aboard());
        if self.voyage.is_none()
            && (self.rowing.is_none() || swimming_beside_boat)
            && self.skipping.is_none()
            && (piloting
                || input.benchmark_flight
                || swimming_beside_boat
                || mining::Mining::grove_motion())
            && !input.teleporting
        {
            if let Some(plane) = &mut self.aircraft {
                let was_grounded = plane.on_ground();
                events.pilot_start = Some(plane.exterior_pose().unwrap_or(self.camera));
                let flying = if physics::enabled() || air.frame.is_some() {
                    plane.advance_in_air(
                        &mut self.camera,
                        &self.world,
                        input.flight,
                        dt,
                        air,
                        self.play_water.as_mut().map(|water| &mut water.motion),
                    )
                } else {
                    plane.advance(&mut self.camera, &self.world, input.flight, dt)
                };
                if !flying {
                    eprintln!("Aircraft impact at {:?}", self.camera.position);
                    events.impact = true;
                    let mut plane = self.aircraft.take().unwrap();
                    plane.wreck(self.camera);
                    if let Some(damage) = &mut plane.damage {
                        let view = self.camera;
                        let wreck = view.position;
                        let offset = -view.direction().as_dvec3() * 8. + DVec3::Y * 4.;
                        let back = frontier_world::raycast_solid(
                            &self.world,
                            wreck.to_array(),
                            offset.to_array(),
                            offset.length(),
                        )
                        .map_or(offset.length(), |hit| (hit.distance - 0.15).max(0.));
                        self.camera.position += offset.normalize() * back;
                        self.camera.position.y = self.camera.position.y.max(
                            self.world
                                .height_m(self.camera.position.x, self.camera.position.z)
                                + 1.8,
                        );
                        if self.camera.position.distance_squared(wreck) > 0.01 {
                            self.camera.set_explicit_pose(
                                Some(self.camera.position.to_array()),
                                Some(wreck.to_array()),
                            );
                        }
                        self.camera.roll = 0.;
                        self.destruction.receive(&mut self.world, damage);
                    }
                    events.wrecked = true;
                } else if was_grounded != plane.on_ground() {
                    eprintln!(
                        "Aircraft {} at {:.0} kt",
                        if plane.on_ground() {
                            "touchdown"
                        } else {
                            "airborne"
                        },
                        plane.airspeed_mps() * 1.94384
                    );
                }
            } else {
                let fast_flight = input.fbm
                    || (!input.walking
                        && self.world.fbm_terrain().is_some_and(|terrain| {
                            terrain.params().recipe.has_watershed_drainage()
                        }));
                let speed: f32 = if input.fast {
                    if fast_flight {
                        80.
                    } else {
                        15.
                    }
                } else {
                    if fast_flight {
                        35.
                    } else {
                        3.
                    }
                };
                if (input.walking || (swimming_beside_boat && !shared_world::enabled()))
                    && (self.world.fbm_terrain().is_some() || self.world.is_empty_source())
                {
                    let before = self
                        .walking
                        .physical_eye()
                        .map_or(self.camera.position, DVec3::from_array);
                    let sample = medium::character(&self.world, self.play_water.as_ref(), before);
                    let dive = piloting && (input.dive);
                    self.walking
                        .water_input(sample.surface, dive, sample.current);
                    let horizontal = Vec3::new(input.movement.x, 0., input.movement.z)
                        .normalize_or_zero()
                        * speed.min(6.);
                    let horizontal = self
                        .mining
                        .as_mut()
                        .and_then(|m| m.grove_walk(&mut self.camera))
                        .unwrap_or(horizontal);
                    if let Some(m) = &mut self.mining {
                        if physics::enabled() {
                            let reach = shared_world::Reach::near(
                                before,
                                self.rowing.as_ref(),
                                self.parked_aircraft.as_ref(),
                            );
                            m.move_piece(
                                &self.world,
                                self.camera,
                                input.rotate_left,
                                input.rotate_right,
                                dt,
                                None,
                                reach,
                            );
                        }
                        m.prepare_foot_contact(
                            before,
                            [horizontal.x as f64, horizontal.z as f64],
                            dt,
                            self.walking.crouch_offset(),
                        );
                    }
                    let mut mining = self.mining.as_ref().map(|m| m.walking_query());
                    let hull = self.rowing.as_mut().and_then(|(boat, models)| {
                        models
                            .detached
                            .first_mut()
                            .map(|body| (boat, body.model_collider()))
                    });
                    let collider =
                        shared_world::Reach::near(before, None, self.parked_aircraft.as_ref());
                    self.camera.position = DVec3::from_array(self.walking.advance_with_hull(
                        self.camera.position.to_array(),
                        [horizontal.x as f64, horizontal.z as f64],
                        (piloting && input.jump) || (swimming_beside_boat && seat_replay),
                        dt as f64,
                        input.step_smoothing,
                        hull,
                        |cell| {
                            if collider.parked_solid(cell) {
                                return frontier_world::Material::Stone;
                            }
                            if let Some(material) = mining.as_mut().and_then(|sample| sample(cell))
                            {
                                return material;
                            }
                            self.world.blocking_material(cell)
                        },
                    ));
                    if let Some(water) = &mut self.play_water {
                        let after = self
                            .walking
                            .physical_eye()
                            .map_or(self.camera.position, DVec3::from_array);
                        water.player(
                            &self.world,
                            before,
                            after,
                            self.walking.wet_fraction(),
                            sample.wake_stage,
                            dt,
                        );
                    }
                } else {
                    self.camera.position +=
                        input.movement.normalize_or_zero().as_dvec3() * (dt * speed) as f64;
                }
            }
        }
        if let Some(damage) = self
            .aircraft
            .as_mut()
            .and_then(|plane| plane.damage.as_mut())
        {
            if !damage.impacts.is_empty() {
                events.impact = true;
            }
            if !damage.fragments.is_empty() {
                events.fracture = Some(damage.fragments.iter().map(|body| body.shape.mass).sum());
            }
            self.destruction.receive(&mut self.world, damage);
        }
        events
    }

    pub(crate) fn advance_destruction(&mut self, dt: f32, air: aircraft::Air<'_>) {
        self.destruction.advance_in_air(
            &mut self.world,
            self.camera.position,
            dt,
            air,
            self.play_water.as_ref().map(|water| &water.motion),
        );
        if let Some(cuts) = self
            .destruction
            .support_cuts
            .as_mut()
            .filter(|c| !c.is_empty())
        {
            let cuts = std::mem::take(cuts);
            let mining = self.mining.get_or_insert_with(Default::default);
            // Transfer the old cracks before clearing the standing faces,
            // including the first impact in a flight with no mining tool.
            self.destruction.release_ejecta(mining);
            mining.terrain_changed(&self.world, cuts, Vec3::ZERO);
        }
    }
}
