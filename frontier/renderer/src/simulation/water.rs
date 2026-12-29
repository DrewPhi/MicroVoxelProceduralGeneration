//! Water exchange order is part of the simulation contract. Complete the
//! previous slice, publish impacts, advance finite water once, then exchange
//! momentum with the hull against the newly published surface.
use super::{Session, Tick};
use crate::{aircraft, physics, play_water, rowboat, shared_world};
use glam::{DVec3, Vec3};

#[derive(Default)]
pub(crate) struct BoatInput {
    pub row: f32,
    pub turn: f32,
    pub bail: bool,
    pub swimming: bool,
    pub seat_replay: bool,
    pub fixed_replay: bool,
}

impl BoatInput {
    fn drive(&self, elapsed: f32) -> ([f32; 2], bool) {
        let drive = if self.swimming || (self.seat_replay && elapsed < 4.5) {
            [0.; 2]
        } else if self.fixed_replay {
            [1.; 2]
        } else {
            [
                (self.row + self.turn).clamp(-1., 1.),
                (self.row - self.turn).clamp(-1., 1.),
            ]
        };
        (drive, self.bail)
    }
}

impl<E> Session<E> {
    pub(crate) fn begin_water(
        &mut self,
        dt: f32,
        air: aircraft::Air<'_>,
        fixed_replay: bool,
        mut record: impl FnMut(usize),
    ) {
        let weather_frame = air.frame;
        let weather_fraction = air.fraction;
        if let Some(water) = &mut self.play_water {
            water.voxels.finish_frame(&mut water.falls);
            record(6);
            if fixed_replay {
                water.motion.finish_replay_patch(&self.world);
            }
            water.motion.dry_hull = self.rowing.as_ref().and_then(|(b, _)| b.dry_hull());
        }
        if let Some(water) = self
            .play_water
            .as_mut()
            .filter(|_| play_water::physical_surface(&self.world))
        {
            static OCEAN: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
            if *OCEAN.get_or_init(|| std::env::var_os("FRONTIER_OCEAN").is_none_or(|v| v != "0")) {
                water.motion.observe(&self.world);
                water
                    .motion
                    .ocean
                    .advance(self.camera.position, self.world.seed(), dt, |point| {
                        let v = weather_frame
                            .as_ref()
                            .map_or(Vec3::new(2.7, 0., 1.2), |frame| {
                                frame.interpolate_wind(point, weather_fraction)
                            });
                        glam::Vec2::new(v.x, v.z)
                    });
                if let Some(shore) = &mut water.motion.shore {
                    shore.advance(&water.motion.ocean.field, dt);
                }
            }
        }
    }

    pub(crate) fn advance_water(
        &mut self,
        tick: Tick<'_>,
        controls: BoatInput,
        native_window: bool,
        mut record: impl FnMut(usize),
    ) {
        let Tick { dt, last, air, .. } = tick;
        let weather_frame = air.frame;
        let weather_fraction = air.fraction;
        if let Some(water) = &mut self.play_water {
            if let Some(trial) = &mut self.skipping {
                trial.advance(&self.world, water, dt);
                let mut focus = trial.position();
                focus.y = 0.18 + (focus.y - 0.5).max(0.) * 0.8;
                self.camera.position = focus - self.camera.direction().as_dvec3() * 3.25;
            }
            record(3);
            // Channels and tanks own the finite-fluid clock and volume ledger.
            // A second local-flow worker would redistribute the same water
            // after a breach, even while the project clock is paused.
            if !self
                .project
                .as_ref()
                .is_some_and(|p| p.session.owns_water())
            {
                water.flow(&mut self.world, self.camera.position, dt);
                if self.world.highlands_spring.is_some() {
                    water.motion.stream.advance(&mut self.world, dt);
                }
            }
            water.waves.apply_edits(&self.world);
            water.waves.advance(dt);
            record(4);
            let native = self.world.is_highlands() || self.world.is_empty_source() || native_window;
            let bed = water.rubble.update_frame(
                &self.world,
                self.mining.as_ref(),
                &water.voxels,
                !tick.fixed_replay
                    && !tick.tracing
                    && !shared_world::enabled()
                    && self.rowing.is_none()
                    && !tick.pick_replay,
            );
            let eye = self.camera.position;
            let overlapped = water.voxels.with_surface_step(
                &mut water.falls,
                bed,
                eye,
                dt,
                native,
                last,
                !tick.fixed_replay
                    && !shared_world::enabled()
                    && !tick.tracing
                    && self.rowing.is_none()
                    && self.mining.is_some(),
                |falls| {
                    if play_water::physical_surface(&self.world) {
                        let wind = weather_frame
                            .as_ref()
                            .map_or(Vec3::new(2.7, 0., 1.2), |frame| {
                                frame.interpolate_wind(eye, weather_fraction)
                            });
                        water.motion.observe(&self.world);
                        water.motion.ambient(
                            &self.world,
                            eye,
                            self.camera.direction().as_dvec3(),
                            [wind.x, wind.z],
                            weather_frame.is_some(),
                            dt,
                        );
                        water.motion.advance(dt);
                    }
                    record(5);
                    if let Some(voxels) = falls.before_boat(|voxels| {
                        if tick.fixed_replay {
                            voxels.finish_survey(bed, eye, true);
                        }
                        voxels.advance_scene(bed, eye, dt, &water.motion, native, last);
                    }) {
                        voxels.apply_landings(&self.world, &mut water.motion, eye, dt);
                    }
                    record(6);
                    if let Some((boat, models)) = &mut self.rowing {
                        let (drive, bail) = controls.drive(boat.elapsed);
                        let mut wind = weather_frame.as_ref().map_or(Vec3::ZERO, |frame| {
                            frame.interpolate_wind(boat.position(), weather_fraction)
                        });
                        wind.y = 0.;
                        let water = &mut water.motion;
                        if boat.trial() {
                            if tick.fixed_replay && !controls.seat_replay {
                                let layout = rowboat::Layout {
                                    cargo: if boat.elapsed < 1. {
                                        0
                                    } else if boat.elapsed < 5. {
                                        1
                                    } else {
                                        -1
                                    },
                                    breach: (2.0..6.0).contains(&boat.elapsed),
                                };
                                boat.refit(layout, models);
                                boat.bail = boat.elapsed >= 7.;
                            } else {
                                boat.bail = bail;
                            }
                        }
                        if physics::enabled() {
                            let before = boat.contact_pose();
                            boat.advance_on(&self.world, water, wind, dt, drive);
                            if let Some(mining) = &mut self.mining {
                                let vessel = models
                                    .detached
                                    .first_mut()
                                    .map(|grid| (&mut *boat, before, grid));
                                self.destruction.resolve_actors_in(
                                    &mut mining.detached,
                                    &mut mining.contacts,
                                    vessel,
                                    &self.world,
                                    dt,
                                );
                            }
                            if !boat.aboard() && tick.walking {
                                boat.sweep_swimmer(before, &mut self.walking);
                            }
                        } else if boat.trial() {
                            boat.advance_in(&water.ocean.field, wind, dt, drive, Some(&self.world));
                        } else {
                            boat.advance(&water.ocean.field, wind, dt, drive);
                        }
                        water.track(&self.world, boat.position(), boat.stage());
                        for (i, (point, momentum)) in boat.wake.into_iter().enumerate() {
                            let radius = match i {
                                0 => 0.24,
                                1 | 2 => 0.14,
                                _ => 0.18,
                            };
                            water.push(&self.world, point, boat.stage(), momentum, radius);
                        }
                        for (body, (pivot, rotation)) in
                            models.detached.iter_mut().zip(boat.poses())
                        {
                            body.set_model_pose(pivot, rotation);
                        }
                        // Publish the same pose for water exclusions and timber.
                        water.dry_hull = boat.dry_hull();
                        // Orbit the centre of mass without inheriting the boat's roll.
                        if boat.aboard() {
                            self.camera.pitch = self.camera.pitch.clamp(-1.3, -0.23);
                            let focus = boat.position() + DVec3::Y * 0.25;
                            self.camera.position = focus - self.camera.direction().as_dvec3() * 4.8;
                        }
                    }
                    if let Some(voyage) = &mut self.voyage {
                        voyage.advance(
                            &self.world,
                            &mut water.motion,
                            &mut self.camera,
                            dt,
                            |point| {
                                weather_frame.map_or(Vec3::ZERO, |frame| {
                                    frame.interpolate_wind(point, weather_fraction)
                                })
                            },
                        );
                    }
                    record(7);
                },
            );
            // Charge only the exposed wait to waterfall wall time.
            if overlapped {
                record(6);
            }
        } else {
            record(6);
            record(7);
        }
    }
}
