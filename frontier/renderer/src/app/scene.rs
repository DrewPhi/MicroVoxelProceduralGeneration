//! Host orchestration. Resolve platform input, playback and presentation
//! around the simulation stages without executing a second physics tick.
use super::*;

impl Viewer {
    pub(super) fn advance_scene(
        &mut self,
        dt: f32,
        now: Instant,
        weather_frame: Option<&world_weather::Frame>,
        weather_fraction: f32,
        last: bool,
    ) -> Result<()> {
        // Aggregate work only for requested reports. Keep timing probes
        // outside the hot loops over water cells, contacts and bodies.
        let mut start = self.measure_scene.then(Instant::now);
        let mut costs = [0.; 8];
        let mut record = |slot: usize| {
            if let Some(prev) = &mut start {
                let end = Instant::now();
                costs[slot] += (end - *prev).as_secs_f64() * 1000.;
                *prev = end;
            }
        };
        let air = aircraft::Air {
            frame: weather_frame,
            fraction: weather_fraction,
            fallback: self.game.flight_wind,
        };
        self.game
            .begin_water(dt, air, self.fixed_replay, &mut record);
        record(0);
        let parked_start = self.game.advance_parked(dt, air);
        let watching_weather = self
            .settings_ui
            .as_ref()
            .is_some_and(|ui| ui.radar_open() && !ui.menu_open());
        let clicking_cockpit = self.cockpit_cursor
            && self.game.aircraft.is_some()
            && self.settings_ui.as_ref().is_none_or(|ui| !ui.owns_cursor());
        let piloting = !self.benchmark_input_lock
            && (self.grabbed
                || clicking_cockpit
                || watching_weather && self.game.aircraft.is_some());
        let seat_replay = self.fixed_replay
            && self
                .game
                .rowing
                .as_ref()
                .is_some_and(|(boat, _)| boat.trial())
            && boarding::enabled();
        if seat_replay {
            self.seat_replay()?;
        }
        let swimming_beside_boat = self
            .game
            .rowing
            .as_ref()
            .is_some_and(|(boat, _)| !boat.aboard());
        let events = self
            .game
            .move_player(dt, air, self.movement_input(piloting, seat_replay));
        if events.impact {
            self.flight_audio.impact();
        }
        if let Some(mass) = events.fracture {
            self.flight_audio.fracture(mass);
        }
        if events.wrecked {
            self.set_walking(false);
            self.close_cockpit_cursor();
        }
        record(1);
        self.game.advance_destruction(dt, air);
        let pose = self.route.pose_at(
            if !self.adaptive_route_started {
                0.
            } else if self.route_realtime {
                self.route_started.elapsed().as_secs_f64()
            } else {
                self.total_frames.saturating_sub(self.route_frame_origin) as f64 * self.route_step
            },
            self.initial_camera.position.to_array(),
            self.initial_camera.yaw as f64,
            self.initial_camera.pitch as f64,
            self.route_speed,
        );
        if self.adaptive_route_started
            && self.pending_teleport.is_none()
            && !matches!(self.route, frontier_runtime::routes::Route::Stationary)
        {
            if self.route.grounded() {
                let t = if self.route_realtime {
                    self.route_started.elapsed().as_secs_f64()
                } else {
                    self.total_frames.saturating_sub(self.route_frame_origin) as f64
                        * self.route_step
                };
                let previous = self.route.pose_at(
                    (t - dt as f64).max(0.),
                    self.initial_camera.position.to_array(),
                    self.initial_camera.yaw as f64,
                    self.initial_camera.pitch as f64,
                    self.route_speed,
                );
                let velocity = [
                    (pose.position[0] - previous.position[0]) / dt.max(0.000001) as f64,
                    (pose.position[2] - previous.position[2]) / dt.max(0.000001) as f64,
                ];
                let before = self
                    .game
                    .walking
                    .physical_eye()
                    .map_or(self.game.camera.position, DVec3::from_array);
                let sample =
                    medium::character(&self.game.world, self.game.play_water.as_ref(), before);
                self.game
                    .walking
                    .water_input(sample.surface, false, sample.current);
                if let Some(m) = &mut self.game.mining {
                    m.prepare_foot_contact(before, velocity, dt, self.game.walking.crouch_offset());
                }
                let mut mining = self.game.mining.as_ref().map(|m| m.walking_query());
                self.game.camera.position =
                    DVec3::from_array(self.game.walking.advance_presented_sampled(
                        self.game.camera.position.to_array(),
                        velocity,
                        false,
                        dt as f64,
                        self.visual_settings.step_smoothing,
                        |cell| {
                            mining
                                .as_mut()
                                .and_then(|sample| sample(cell))
                                .unwrap_or_else(|| self.game.world.blocking_material(cell))
                        },
                    ));
                if let Some(water) = &mut self.game.play_water {
                    let after = self
                        .game
                        .walking
                        .physical_eye()
                        .map_or(self.game.camera.position, DVec3::from_array);
                    water.player(
                        &self.game.world,
                        before,
                        after,
                        self.game.walking.wet_fraction(),
                        sample.wake_stage,
                        dt,
                    );
                }
            } else {
                self.game.camera.position = DVec3::from_array(pose.position);
                if self.fbm || self.hybrid {
                    let floor = self
                        .game
                        .world
                        .fbm_terrain()
                        .unwrap()
                        .height_m(self.game.camera.position.x, self.game.camera.position.z)
                        + if self.hybrid { 1.7 } else { 10. };
                    self.game.camera.position.y = self.game.camera.position.y.max(floor);
                }
            }
            self.game.camera.yaw = pose.yaw as f32;
            self.game.camera.pitch = pose.pitch as f32;
            self.game.camera.roll = pose.roll as f32;
        }
        if let Some(live) = &mut self.game.live_water {
            live.observe_camera(self.game.camera);
            if self
                .gpu
                .as_ref()
                .and_then(|g| g.naadf.as_ref())
                .is_some_and(|n| {
                    live.static_world()
                        .map_or_else(|| n.ready(), |source| n.ready_for_water_source(source))
                })
            {
                live.update(&mut self.game.world, self.game.camera)?;
            } else {
                live.wait_for_render();
            }
            let bodies = live.take_released_bodies();
            self.game.receive_structural_bodies(bodies);
        }
        if last && !self.benchmark_input_lock {
            let jolt = self
                .game
                .aircraft
                .as_mut()
                .map_or_else(flight_feedback::Jolt::default, |plane| {
                    plane.feedback.take_jolt()
                });
            self.flight_audio
                .update(self.game.aircraft.as_ref(), self.game.camera, jolt);
        }
        if let (Some(weather), Some(plane)) = (
            &mut self.game.world_weather,
            self.game
                .aircraft
                .as_ref()
                .filter(|plane| last && plane.shows_weather()),
        ) {
            let pose = plane.exterior_pose().unwrap_or(self.game.camera);
            weather.request_instrument(frontier_runtime::weather::radar::Request {
                position: pose.position,
                yaw: pose.yaw,
                controls: plane.radar,
            });
        }
        record(2);
        let mining_active = self.can_mine() || self.pick_replay;
        if last {
            self.update_build_preview();
        }
        let observing = self.keys.contains(&KeyCode::KeyQ)
            && self.can_mine()
            && self.game.aircraft.is_none()
            && self.game.voyage.is_none()
            && self
                .game
                .mining
                .as_ref()
                .is_some_and(|m| m.has_creatures() || mining::expedition_enabled());
        self.game.wildlife_lens.update(observing, dt);
        // Protect the full unzoomed field so releasing Q can't reveal
        // groups that appeared or vanished just outside the narrower view.
        let streaming_view = last.then(|| {
            let mut view = self.display_camera();
            view.fov_y = view.fov_y.max(self.game.camera.fov_y);
            (view, self.width as f32 / self.height.max(1) as f32)
        });
        let tick = simulation::Tick {
            dt,
            air,
            last,
            walking: self.visual_settings.walking,
            teleporting: self.pending_teleport.is_some(),
            pick_replay: self.pick_replay,
            fixed_replay: self.fixed_replay,
            tracing: self.control_trace.is_some(),
        };
        let lattice = self
            .gpu
            .as_mut()
            .and_then(|g| g.rolling.as_mut())
            .and_then(|r| r.lattice.as_mut());
        self.game.advance_actors(
            tick,
            mining_active,
            streaming_view,
            parked_start,
            events.pilot_start,
            lattice,
        )?;
        if let Some(mining) = &mut self.game.mining {
            if let Some(ui) = self.settings_ui.as_mut().filter(|_| last) {
                let reach = if mining_active && mining.has_target() {
                    shared_world::Reach::near(
                        self.game.camera.position,
                        self.game.rowing.as_ref(),
                        self.game.parked_aircraft.as_ref(),
                    )
                } else {
                    Default::default()
                };
                ui.set_mining_overlay(mining.overlay_near(
                    &self.game.world,
                    self.game.wildlife_lens.view(self.game.camera),
                    self.width as f32 / self.height as f32,
                    mining_active,
                    now,
                    &reach,
                ));
            }
        }
        self.game.finish_impacts(tick)?;
        let native_window = self
            .gpu
            .as_ref()
            .and_then(|gpu| gpu.rolling.as_ref())
            .is_some_and(|rolling| rolling.lattice.is_some());
        let key = |code| f32::from(piloting && !swimming_beside_boat && self.keys.contains(&code));
        let boat = simulation::BoatInput {
            row: key(KeyCode::KeyW) - key(KeyCode::KeyS),
            turn: key(KeyCode::KeyA) - key(KeyCode::KeyD),
            bail: key(KeyCode::KeyB) > 0.,
            swimming: swimming_beside_boat,
            fixed_replay: self.fixed_replay,
            seat_replay,
        };
        self.game
            .advance_water(tick, boat, native_window, &mut record);
        for (total, cost) in self.scene_cost.iter_mut().zip(costs) {
            *total += cost;
        }
        Ok(())
    }

    fn movement_input(&self, piloting: bool, seat_replay: bool) -> simulation::Input {
        let axis = |positive, negative| {
            f32::from(self.keys.contains(&positive)) - f32::from(self.keys.contains(&negative))
        };
        let controls = aircraft::FlightInput {
            roll: axis(KeyCode::KeyD, KeyCode::KeyA),
            pitch: axis(KeyCode::KeyS, KeyCode::KeyW),
            rudder: axis(KeyCode::KeyE, KeyCode::KeyQ),
            throttle_rate: f32::from(
                self.keys.contains(&KeyCode::ShiftLeft) || self.keys.contains(&KeyCode::ShiftRight),
            ) - f32::from(
                self.keys.contains(&KeyCode::ControlLeft)
                    || self.keys.contains(&KeyCode::ControlRight),
            ),
            brake: self.keys.contains(&KeyCode::Space),
            keyboard: true,
        };
        let forward = Vec3::new(self.game.camera.yaw.sin(), 0., self.game.camera.yaw.cos());
        let right = forward.cross(Vec3::Y);
        let mut movement = Vec3::ZERO;
        for (key, direction) in [
            (KeyCode::KeyW, forward),
            (KeyCode::KeyS, -forward),
            (KeyCode::KeyD, right),
            (KeyCode::KeyA, -right),
            (KeyCode::Space, Vec3::Y),
            (KeyCode::ControlLeft, -Vec3::Y),
            (KeyCode::ControlRight, -Vec3::Y),
        ] {
            if piloting && self.keys.contains(&key) {
                movement += direction;
            }
        }
        simulation::Input {
            flight: controls,
            movement,
            piloting,
            seat_replay,
            dive: self.keys.contains(&KeyCode::ControlLeft)
                || self.keys.contains(&KeyCode::ControlRight),
            fast: self.keys.contains(&KeyCode::ShiftLeft)
                || self.keys.contains(&KeyCode::ShiftRight),
            jump: self.keys.contains(&KeyCode::Space),
            rotate_left: self.keys.contains(&KeyCode::BracketLeft),
            rotate_right: self.keys.contains(&KeyCode::BracketRight),
            walking: self.visual_settings.walking,
            step_smoothing: self.visual_settings.step_smoothing,
            benchmark_flight: self.benchmark_flight,
            teleporting: self.pending_teleport.is_some(),
            fbm: self.fbm,
        }
    }
}
