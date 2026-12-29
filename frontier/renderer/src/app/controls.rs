//! Map platform input into the live session and the cockpit.
use super::*;

impl Viewer {
    pub(crate) fn material_slot(key: KeyCode) -> Option<usize> {
        match key {
            KeyCode::Digit1 => Some(0),
            KeyCode::Digit2 => Some(1),
            KeyCode::Digit3 => Some(2),
            KeyCode::Digit4 => Some(3),
            KeyCode::Digit5 => Some(4),
            KeyCode::Digit6 => Some(5),
            KeyCode::Digit7 => Some(6),
            _ => None,
        }
    }

    pub(crate) fn set_walking(&mut self, walking: bool) {
        self.throw_started = None;
        self.visual_settings.walking = walking;
        self.game.walking.reset();
        if let Some(ui) = &mut self.settings_ui {
            ui.set_walking(walking);
        }
    }
    pub(crate) fn leave_aircraft(&mut self) -> bool {
        let Some((pose, walker)) = self
            .game.aircraft
            .as_mut()
            .and_then(|p| p.step_out(&self.game.world, self.game.camera))
        else {
            return false;
        };
        self.game.parked_aircraft = self.game.aircraft.take().map(|p| (p, pose));
        self.game.camera = walker;
        self.set_walking(true);
        self.close_cockpit_cursor();
        true
    }
    pub(crate) fn use_aircraft(&mut self) {
        if self.game.aircraft.is_some() {
            self.leave_aircraft();
        } else if let Some((plane, pose)) = &self.game.parked_aircraft {
            if plane.can_board_here(&self.game.world, *pose, self.game.camera.position) {
                let (plane, pose) = self.game.parked_aircraft.take().unwrap();
                self.game.camera = pose;
                self.game.aircraft = Some(plane);
                self.set_walking(false);
            }
        } else {
            let mut pose = self.game.camera;
            let mut plane =
                aircraft::Aircraft::enter_as(&self.game.world, &mut pose, self.flight_aircraft);
            plane.enable_damage();
            plane.set_wind(self.game.flight_wind);
            plane.radar.equipped = self.airborne_radar;
            if !self.visual_settings.walking || plane.on_ground() {
                self.game.camera = pose;
                self.game.aircraft = Some(plane);
                self.set_walking(false);
            }
        }
    }
    pub(crate) fn display_camera(&self) -> Camera {
        // Only the displayed eye moves. The stone, simulation interest and
        // water queries retain their live follow camera in this diagnostic.
        #[cfg(feature = "skip-camera-replay")]
        if let Some(&position) = self.skip_eyes.get(self.total_frames as usize) {
            return Camera { position, ..self.game.camera };
        }
        self.game.aircraft
            .as_ref()
            .map_or_else(|| self.game.wildlife_lens.view(self.game.camera), |plane| plane.display_camera(self.game.camera))
    }
    pub(crate) fn cockpit_pointer(&self) -> Option<Vec2> {
        let pointer = self.pointer.filter(|_| self.cockpit_cursor)?;
        let position = Vec2::new(
            pointer.x as f32 / self.width as f32,
            pointer.y as f32 / self.height as f32,
        );
        (position.cmpge(Vec2::ZERO).all() && position.cmplt(Vec2::ONE).all()).then_some(position)
    }

    pub(crate) fn cockpit_control(&self, pointer: Vec2) -> Option<aircraft_model::CockpitControl> {
        self.game.aircraft.as_ref()?.cockpit_control(
            self.game.camera,
            pointer,
            self.width as f32 / self.height as f32,
        )
    }

    pub(crate) fn close_cockpit_cursor(&mut self) {
        if std::mem::take(&mut self.cockpit_cursor) {
            self.grab(true);
        }
    }

    pub(crate) fn toggle_cockpit_cursor(&mut self) {
        if self.cockpit_cursor {
            self.close_cockpit_cursor();
        } else if self
            .game.aircraft
            .as_ref()
            .is_some_and(|plane| plane.exterior_pose().is_none())
        {
            self.cockpit_cursor = true;
            self.grab(false);
            if let Some(window) = &self.window {
                let size = window.inner_size();
                let center = winit::dpi::PhysicalPosition::new(
                    f64::from(size.width) * 0.5,
                    f64::from(size.height) * 0.5,
                );
                if window.set_cursor_position(center).is_ok() {
                    self.pointer = Some(center);
                }
            }
        }
    }

    pub(crate) fn can_mine(&self) -> bool {
        self.grabbed && self.game.mining.as_ref().is_some_and(|m| m.accepts_input)
            && self.game.aircraft.is_none() && self.game.rowing.as_ref().is_none_or(|(boat,_)| !boat.aboard()) && self.pending_teleport.is_none()
            && self.settings_ui.as_ref().is_none_or(|ui| !ui.owns_cursor())
    }

    pub(crate) fn grab(&mut self, grabbed: bool) {
        if !grabbed {
            if let Some(voyage) = &mut self.game.voyage { voyage.release(); }
            if let Some(m) = &mut self.game.mining { m.release_creature_keys(); }
        }
        self.pointer = None;
        if !grabbed {
            self.throw_started = None;
            self.game.player_edit.cancel();
            if let Some(mining) = self.game.mining.as_mut().filter(|_| !self.pick_replay) {
                mining.cancel();
            }
        }
        if let Some(plane) = &mut self.game.aircraft {
            plane.set_cockpit_control(None);
            if !grabbed && !self.cockpit_cursor {
                plane.set_looking(false);
            }
        }
        if let Some(window) = &self.window {
            if grabbed {
                self.grabbed = window
                    .set_cursor_grab(CursorGrabMode::Locked)
                    .or_else(|_| window.set_cursor_grab(CursorGrabMode::Confined))
                    .is_ok();
            } else {
                let _ = window.set_cursor_grab(CursorGrabMode::None);
                self.grabbed = false;
            }
            window.set_cursor_visible(!self.grabbed);
        }
    }
    pub(crate) fn resize(&mut self, width: u32, height: u32) {
        if self.minimized && width>0 && height>0 && physics::enabled() {
            self.last_frame = Instant::now();
        }
        self.minimized = width == 0 || height == 0;
        self.width = width.max(1);
        self.height = height.max(1);
        if width == 0 || height == 0 {
            return;
        }
        let (Some(gpu), Some(surface), Some(config)) = (&self.gpu, &self.surface, &mut self.config)
        else {
            return;
        };
        config.width = width;
        config.height = height;
        surface.configure(&gpu.device, config);
        self.depth = Some(gpu.texture(width, height, true));
        self.multisample = gpu.multisample_texture(width, height);
        if let Some(atmosphere) = &mut self.atmosphere {
            atmosphere.resize(
                &gpu.device,
                width,
                height,
                self.visual_settings.render_scale,
                gpu.sample_count,
            );
        }
    }
    pub(crate) fn look_by(&mut self, delta: (f64, f64)) {
        if let Some(voyage) = &mut self.game.voyage {
            voyage.look(delta);
            return;
        }
        if let Some(plane) = &mut self.game.aircraft {
            plane.look(delta);
        } else {
            let gain = 0.002 / self.game.wildlife_lens.magnification();
            self.game.camera.yaw -= delta.0 as f32 * gain;
            self.game.camera.pitch =
                (self.game.camera.pitch - delta.1 as f32 * gain).clamp(-1.55, 1.55);
        }
    }

    pub(crate) fn play_key(&mut self, key: KeyCode, state: ElementState, repeat: bool) {
        if matches!(key, KeyCode::ArrowUp | KeyCode::ArrowDown | KeyCode::ArrowLeft
            | KeyCode::ArrowRight | KeyCode::PageUp | KeyCode::PageDown)
            && self.can_mine()
            && self.game.mining.as_mut().is_some_and(|m| m.creature_motor_key(key, state == ElementState::Pressed))
        {
            return;
        }
        if matches!(key, KeyCode::F5 | KeyCode::F9) && mining::demolition::requested() {
            if state == ElementState::Pressed && !repeat {
                self.range_checkpoint(key == KeyCode::F9);
            }
            return;
        }
        if self.build_key(key, state, repeat) {
            if state == ElementState::Released {
                self.keys.remove(&key);
            }
            return;
        }
        if self
            .game.mining
            .as_mut()
            .is_some_and(|m| m.rotor_key(key, state, repeat))
        {
            return;
        }
        if let Some(voyage) = &mut self.game.voyage {
            if !matches!(key, KeyCode::Escape | KeyCode::F12) {
                if self.grabbed || state == ElementState::Released {
                    voyage.key(key, state == ElementState::Pressed, repeat);
                }
                return;
            }
        }
        if physics::enabled() && key == KeyCode::KeyY && self.game.aircraft.is_none() {
            if !self.can_mine() {
                self.throw_started = None;
            } else if !repeat {
                match state {
                    ElementState::Pressed => self.throw_started = Some(self.input_now()),
                    ElementState::Released => {
                        if let Some(start) = self.throw_started.take() {
                            let charge = (self.input_now().saturating_duration_since(start).as_secs_f32() / 0.8).min(1.);
                            let reach = shared_world::Reach::near(self.game.camera.position, self.game.rowing.as_ref(), self.game.parked_aircraft.as_ref());
                            if !self.game.mining.as_mut().unwrap().throw_collected(&self.game.world, self.game.camera, charge, reach) {
                                eprintln!("Throw requires a collected fragment and a clear launch");
                            }
                        }
                    }
                }
            }
            return;
        }
        if state == ElementState::Pressed {
            let shared = shared_world::enabled();
            if matches!(key, KeyCode::F1 | KeyCode::F2 | KeyCode::F3) && !repeat && self.can_mine()
                && self.game.mining.as_mut().is_some_and(|m| m.creature_order_at(
                    &self.game.world, self.game.wildlife_lens.view(self.game.camera), self.width as f32 / self.height.max(1) as f32, key,
                )) {
                return;
            }
            let seated = self.game.rowing.as_ref().is_some_and(|(boat,_)| boat.aboard());
            if key == KeyCode::F4 && !repeat && self.can_mine() && mining::demolition::requested() {
                let game = &mut self.game;
                let mut scene = mining::FlightScene {
                    parked: game.parked_aircraft.as_mut(), pilot: None, wreckage: &mut game.destruction,
                };
                game.mining.as_mut().unwrap().range_remote(&mut game.world, Some(&mut scene));
                return;
            }
            if key == KeyCode::KeyG && !repeat && self.can_mine() && mining::bombs_enabled() {
                let game = &mut self.game;
                let mut flight = mining::FlightScene {
                    parked: game.parked_aircraft.as_mut(),
                    pilot: None,
                    wreckage: &mut game.destruction,
                };
                game.mining.as_mut().unwrap().throw_or_detonate_in(
                    &mut game.world, game.camera, Some(&mut flight), game.rowing.as_mut(),
                );
                return;
            }
            if shared && matches!(key, KeyCode::F5 | KeyCode::F9) {
                if !repeat {
                    if let Err(e) = self.mine_checkpoint(key == KeyCode::F9) {
                        eprintln!("World checkpoint failed: {e}");
                    }
                }
                return;
            }
            if shared && matches!(key, KeyCode::F8 | KeyCode::F10) {
                if self.grabbed && !repeat && !seated && self.game.aircraft.is_none() {
                    if let Err(e) = self.visit_vehicle(key == KeyCode::F8) {
                        eprintln!("Cannot reach vehicle: {e}");
                    }
                }
                return;
            }
            if shared && self.game.aircraft.is_none() && key == KeyCode::KeyG {
                if self.grabbed && !repeat { self.stand_or_sit(); }
                return;
            }
            if shared && (key == KeyCode::F7 || (key == KeyCode::KeyV && self.game.aircraft.is_some())) {
                if self.grabbed && !repeat && !seated {
                    if self.game.aircraft.is_some() || self.game.parked_aircraft.is_some() {
                        self.use_aircraft();
                    } else {
                        eprintln!("No intact aircraft in this world");
                    }
                }
                return;
            }
            if self.game.rowing.is_some() && (key == KeyCode::KeyV || (key == KeyCode::KeyF && (!shared || seated))) {
                if self.grabbed && self.game.aircraft.is_none() && key == KeyCode::KeyV && !repeat {
                    self.change_seat();
                }
                return;
            }
            if key == KeyCode::F6 && !repeat && physics::enabled() {
                if shared { self.inspect_scene(); }
                if let Some(mining) = &mut self.game.mining {
                    mining.inspect_target(&self.game.world, self.game.camera);
                }
                return;
            }
            if physics::enabled() && self.game.aircraft.is_some() && self.game.rowing.is_none()
                && !repeat && matches!(key, KeyCode::F5 | KeyCode::F9)
            {
                if let Err(e) = self.flight_checkpoint(key == KeyCode::F9) {
                    eprintln!("Flight checkpoint failed: {e}");
                }
                return;
            }
            if physics::enabled() && self.game.aircraft.is_none() && self.game.rowing.is_none()
                && self.mine_slot.is_some() && matches!(key, KeyCode::F5 | KeyCode::F9)
            {
                if !repeat {
                    if let Err(e) = self.mine_checkpoint(key == KeyCode::F9) {
                        eprintln!("Mining checkpoint failed: {e}");
                    }
                }
                return;
            }
            self.keys.insert(key);
            if key == KeyCode::KeyR && !repeat && (!shared || seated) {
                if let Some((boat, models)) = &mut self.game.rowing {
                    let ashore = !boat.aboard();
                    boat.reset(models);
                    if ashore { self.set_walking(false); }
                }
            }
            if let Some((boat,models))=self.game.rowing.as_mut().filter(|(boat,_)|boat.trial() && boat.aboard() && !repeat) {
                if matches!(key, KeyCode::F5|KeyCode::F9) {
                    if let Some(water)=self.game.play_water.as_mut() {
                        match boat.checkpoint(models,&mut water.motion,&self.game.world,key==KeyCode::F9,
                            save_file::Atmosphere{session:self.game.world_weather.as_mut(),clock:&mut self.game.weather_clock,settings:&mut self.visual_settings}) {
                            Ok(())=>eprintln!("Hull trial checkpoint {key:?}: {}",boat.summary()),
                            Err(e)=>eprintln!("Hull trial checkpoint failed: {e}"),
                        }
                    }
                }
                let mut layout=boat.layout;
                match key {
                    KeyCode::KeyJ=>layout.cargo=-1,
                    KeyCode::KeyK=>layout.cargo=0,
                    KeyCode::KeyL=>layout.cargo=1,
                    KeyCode::KeyH=>layout.breach=!layout.breach,
                    KeyCode::KeyM=>boat.toggle_mooring(),
                    _=>{}
                }
                boat.refit(layout,models);
            }
            if self.game.player_edit.enabled && !repeat {
                if let (Some(slot), Some(live)) = (Self::material_slot(key), &mut self.game.live_water) {
                    live.inventory_mut().select_slot(slot);
                }
            }
            if matches!(key, KeyCode::KeyX | KeyCode::KeyZ)
                && !repeat && !self.game.player_edit.enabled && self.can_mine()
                && self.visual_settings.native_lattice
                && flags::enabled("FRONTIER_QUARRY_SAW", false)
            {
                let count = self.game.mining.as_mut().unwrap().quarry_cut(
                    &mut self.game.world, self.game.camera, key == KeyCode::KeyZ);
                eprintln!("Quarry cut removed {count} native stone cells");
            }
            if key == KeyCode::KeyB && !repeat && self.can_mine()
                && self.visual_settings.native_lattice {
                let (eye, direction) = camera::pick_ray(&self.game.world, self.game.camera);
                let Some(edit) = settings::PlacedTorch::plan(
                    &self.visual_settings.torches, &self.game.world, eye.to_array(), direction.as_dvec3().to_array(),
                    |distance, place| self.actors_block_edit(eye, direction, distance, place),
                ) else { return };
                let changed = edit.apply(&mut self.visual_settings.torches, &mut self.game.world);
                if !changed.is_empty() {
                    self.game.mining.get_or_insert_with(Default::default).terrain_changed(
                        &self.game.world, changed, Vec3::ZERO);
                }
            }
            if key == KeyCode::KeyG
                && !repeat
                && self.game.aircraft.as_ref().is_none_or(|plane| {
                    plane.kind() == aircraft_model::ModelKind::Skyhawk
                })
            {
                if let Some(live) = &mut self.game.live_water {
                    live.open_dam(&mut self.game.world);
                }
            }
            if key == KeyCode::KeyP && !repeat && !self.game.player_edit.enabled {
                if let Some(c) = self.pick_edit_target(true) {
                    if let Some(live) = &mut self.game.live_water {
                        if let Err(e) = live.add_water(&mut self.game.world, c) {
                            self.error = Some(e.to_string());
                        }
                    }
                }
            }
            if key == KeyCode::KeyC && !repeat {
                if let Some(plane) = &mut self.game.aircraft {
                    plane.toggle_view(&mut self.game.camera, &self.game.world);
                }
                self.close_cockpit_cursor();
            }
            if key == KeyCode::Tab && !repeat {
                self.toggle_cockpit_cursor();
            }
            let freelook_available = self.grabbed;
            if let Some(plane) = &mut self.game.aircraft {
                match key {
                    KeyCode::KeyL if !repeat && freelook_available => {
                        plane.toggle_look()
                    }
                    KeyCode::KeyO if !repeat => plane.toggle_doors(),
                    KeyCode::KeyH if !repeat => plane.toggle_hold(self.game.camera),
                    KeyCode::KeyZ if !repeat => plane.select_flap(1),
                    KeyCode::KeyX if !repeat => plane.select_flap(-1),
                    KeyCode::KeyY if !repeat => plane.toggle_airflow(),
                    KeyCode::KeyJ if !repeat => {
                        plane.toggle_camera_motion(&mut self.game.camera, &self.game.world)
                    }
                    KeyCode::KeyN if !repeat => plane.cycle_display(0),
                    KeyCode::KeyM if !repeat => plane.cycle_display(1),
                    KeyCode::KeyK if !repeat => plane.radar.cycle(),
                    KeyCode::KeyI if !repeat => plane.toggle_ignition(),
                    KeyCode::KeyG if !repeat => plane.toggle_gear(),
                    KeyCode::Digit7 if !repeat => plane.toggle_twin_engine(0),
                    KeyCode::Digit8 if !repeat => plane.toggle_twin_engine(1),
                    KeyCode::KeyU if !repeat => plane.toggle_avionics(),
                    KeyCode::Insert => plane.adjust_mixture(0.05),
                    KeyCode::Delete => plane.adjust_mixture(-0.05),
                    KeyCode::Comma if !repeat => plane.radar.adjust_range(-1),
                    KeyCode::Period if !repeat => plane.radar.adjust_range(1),
                    KeyCode::Semicolon if !repeat => {
                        plane.radar.adjust_vertical(-1)
                    }
                    KeyCode::Quote if !repeat => plane.radar.adjust_vertical(1),
                    KeyCode::PageUp => plane.adjust_pitch_trim(1),
                    KeyCode::PageDown => plane.adjust_pitch_trim(-1),
                    KeyCode::BracketLeft => plane.tune_radio(-1),
                    KeyCode::BracketRight => plane.tune_radio(1),
                    _ => {}
                }
            }
            if key == KeyCode::KeyV && !repeat && self.rolling_terrain {
                self.use_aircraft();
            }
            if key == KeyCode::KeyF && !repeat {
                if self.game.aircraft.is_some() {
                    self.leave_aircraft();
                } else {
                    self.set_walking(!self.visual_settings.walking);
                }
            }
            if key == KeyCode::KeyT && !repeat && self.hybrid_stream.is_some() {
                let home = [
                    self.initial_camera.position.x,
                    self.initial_camera.position.z,
                ];
                let target = if (self.game.camera.position.x - home[0]).abs() > 100. {
                    home
                } else {
                    [home[0] + 512., home[1]]
                };
                if let Err(error) = self.begin_teleport(target) {
                    self.error = Some(error.to_string());
                }
            }
            if key == KeyCode::Escape {
                self.grab(false);
            }
            if key == KeyCode::F12 && !repeat {
                let path = PathBuf::from(format!(
                    "frontier-capture-{:03}.png",
                    self.capture_number
                ));
                self.capture_number += 1;
                let display = self.display_camera();
                if let (Some(gpu), Some(config)) = (&mut self.gpu, &self.config) {
                    if let Err(error) = gpu.capture_viewport(
                        &self.game.world,
                        self.game.camera,
                        display,
                        &path,
                        config.width,
                        config.height,
                        self.game.play_water.as_ref(),
                    ) {
                        eprintln!("capture failed: {error}");
                    }
                }
            }
        } else {
            self.keys.remove(&key);
        }
    }
}
