//! Window lifecycle, device events and dispatch.
use super::*;

impl ApplicationHandler for Viewer {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.window.is_some() {
            return;
        }
        let setup = (|| -> Result<()> {
            let window = Arc::new(
                event_loop.create_window(
                    Window::default_attributes()
                        .with_title(if flags::studio() {"Frontier Studio"} else if std::env::var_os("FRONTIER_DESKTOP").is_some() {"MicroVoxel | Earth 6.8"} else {"Frontier native fixture — click to capture mouse"})
                        .with_inner_size(winit::dpi::PhysicalSize::new(self.width, self.height)),
                )?,
            );
            let trace_startup = std::env::var_os("FRONTIER_WORLD_SAVE").is_some();
            if trace_startup {
                eprintln!("Play startup window ready, initializing graphics");
            }
            let initial = if self.rolling_terrain && !self.game.world.is_highlands() && !self.game.world.is_empty_source() {
                native_lattice::start_initial_window(&self.game.world, self.game.camera, &self.visual_settings)
            } else {
                None
            };
            let instance = wgpu::Instance::new(&wgpu::InstanceDescriptor::default());
            let surface = instance.create_surface(window.clone())?;
            let mut gpu = pollster::block_on(Gpu::new(
                &instance,
                Some(&surface),
                None,
                self.mesh.as_ref().unwrap(),
                self.sample_count,
                self.voxel_filter,
                self.visual_settings.module_flora
                    || self.game.world.fbm_terrain()
                        .is_some_and(|s| s.params().recipe == frontier_world::FbmRecipe::Alpine),
            ))?;
            if trace_startup {
                eprintln!("Play startup graphics ready");
            }
            gpu.init_summary_contention(&self.game.world)?;
            if let Some(snapshot) = self.brick_initial.take() {
                gpu.install_bricks(&snapshot, brick_skip_mode(&self.renderer))?;
            }
            gpu.configure_visuals(&self.game.world, &self.visual_settings);
            // Choose the native atmospheric shader before the first
            // rolling terrain pass, including a restored forecast.
            if let Some(session) = &self.game.world_weather {
                let frame = session.frame();
                gpu.weather_fraction = frame.fraction(self.game.weather_clock.seconds);
                gpu.weather_frame = Some(frame);
            }
            if self.rolling_terrain {
                let extent = window.inner_size();
                gpu.init_rolling_primed(&self.game.world, self.game.camera, initial, [extent.width, extent.height])?;
                window.set_title("Frontier — rolling terrain");
                if self.benchmark_input_lock {
                    gpu.settle_naadf(&self.game.world, self.game.camera)?;
                    gpu.settle_vegetation(&self.game.world, self.game.camera, self.width, self.height)?;
                }
            }
            gpu.set_aircraft_pose(
                &self.game.world,
                self.game.aircraft.as_ref(),
                self.game.parked_aircraft.as_ref(),
                self.game.camera,
            );
            self.gpu_probe = gpu_probe::GpuProbe::new(&gpu.device, &gpu.queue);
            if let Some(view) = &mut self.adaptive_view {
                view.poll(&mut gpu, self.game.camera, self.width, self.height)?;
            }
            if let Some(data) = self.terrain_data.take() {
                if self.surface_layout == "quadtree" {
                    let probe = surface_compare::SurfaceCompareGpu::new(
                        &gpu.device,
                        gpu.scene_format,
                        gpu.sample_count,
                        &data.data,
                    );
                    probe.set_voxel_filter(gpu.voxel_filter);
                    gpu.surface_probe = Some(probe);
                }
                if gpu.surface_probe.is_none() {
                    let mut terrain = terrain::TerrainGpu::new_with_samples(
                        &gpu.device,
                        gpu.scene_format,
                        &data.data,
                        gpu.sample_count,
                    );
                    terrain.set_voxel_filter(gpu.voxel_filter);
                    terrain.upload(&gpu.queue, &data);
                    gpu.terrain = Some(terrain);
                }
            }
            gpu.volume_owner = self.game.world.topology_base_cells().is_some();
            if let Some(prepared) = self.hybrid_initial.take() {
                gpu.init_hybrid(prepared)?;
                if let Some(stream) = &mut self.hybrid_stream {
                    stream.published(gpu.hybrid.as_ref().unwrap().center());
                }
            }
            if let Some(cover) = self.page_initial.take() {
                gpu.init_pages(&cover);
            }
            let size = window.inner_size();
            let mut usage = wgpu::TextureUsages::RENDER_ATTACHMENT;
            if self.record_frames.is_some() {
                if !self.fixed_replay || !gpu.can_record_surface {
                    return Err("Recording requires a fixed replay and a copyable presentation surface".into());
                }
                usage |= wgpu::TextureUsages::COPY_SRC;
            }
            let config = wgpu::SurfaceConfiguration {
                usage,
                format: gpu.format,
                width: size.width.max(1),
                height: size.height.max(1),
                present_mode: if self.uncapped {
                    wgpu::PresentMode::AutoNoVsync
                } else {
                    wgpu::PresentMode::Fifo
                },
                desired_maximum_frame_latency: 2,
                alpha_mode: wgpu::CompositeAlphaMode::Auto,
                view_formats: vec![],
            };
            surface.configure(&gpu.device, &config);
            self.depth = Some(gpu.texture(config.width, config.height, true));
            self.multisample = gpu.multisample_texture(config.width, config.height);
            if self.visual_menu_enabled {
                self.settings_ui = Some(settings_ui::SettingsUi::new(
                    &window,
                    &gpu.device,
                    gpu.format,
                    self.visual_settings.clone(),
                    self.rolling_terrain,
                ));
                if flags::studio() {
                    let host = self.game.project.as_ref().ok_or("Studio requires a mounted project")?;
                    self.settings_ui.as_mut().unwrap().studio = Some(
                        studio::Studio::new(host.session.clone(), self.game.world.clone())?);
                }
            }
            if self.visual_menu_enabled
                || self.visual_settings.atmosphere
                || self.visual_settings.render_scale != 1.
                || self.visual_settings.edge_aa > 0.
                || gpu.scene_format != gpu.format
            {
                self.atmosphere = Some(atmosphere::Atmosphere::new_with_scene_format(
                    &gpu.device,
                    gpu.format,
                    config.width,
                    config.height,
                    self.visual_settings.render_scale,
                    gpu.sample_count,
                    gpu.scene_format,
                ));
            }
            self.config = Some(config);
            self.gpu = Some(gpu);
            self.surface = Some(surface);
            self.window = Some(window);
            self.mesh = None;
            self.last_frame = Instant::now();
            self.route_started = self.last_frame;
            Ok(())
        })();
        if let Err(error) = setup {
            self.error = Some(error.to_string());
            event_loop.exit();
        }
    }
    fn device_event(
        &mut self,
        _event_loop: &ActiveEventLoop,
        _device_id: winit::event::DeviceId,
        event: DeviceEvent,
    ) {
        if !self.benchmark_input_lock && self.grabbed && self.pending_teleport.is_none() {
            if let DeviceEvent::MouseMotion { delta } = event {
                if let Some(trace) = &mut self.control_trace {
                    trace.motion(delta);
                } else {
                    if self.measure_scene { self.input_wait.dispatch(); }
                    self.look_by(delta);
                }
            }
        }
    }
    fn window_event(
        &mut self,
        event_loop: &ActiveEventLoop,
        _window_id: WindowId,
        event: WindowEvent,
    ) {
        if self.control_trace.is_some() && self.trace_event(&event, event_loop) {
            return;
        }
        if self.visual_input(&event) {
            return;
        }
        match event {
            WindowEvent::CloseRequested => {
                if self.benchmark_input_lock {
                    self.error = Some("benchmark interrupted by window close".into());
                }
                event_loop.exit();
            }
            WindowEvent::Resized(size) => self.resize(size.width, size.height),
            WindowEvent::Occluded(value) => {
                if self.minimized && !value && physics::enabled() {
                    self.last_frame = Instant::now();
                }
                self.minimized = value;
            }
            WindowEvent::Focused(false) if self.build_study.is_none() => {
                self.cockpit_cursor = false;
                self.keys.clear();
                self.grab(false);
            }
            WindowEvent::CursorMoved { position, .. } if self.cockpit_cursor => {
                let previous = self.pointer.replace(position);
                if let (Some(previous), Some(plane)) = (previous, &mut self.game.aircraft) {
                    plane.drag_cockpit(position.y - previous.y);
                }
            }
            WindowEvent::CursorLeft { .. } if self.cockpit_cursor => {
                self.pointer = None;
                if let Some(plane) = &mut self.game.aircraft {
                    plane.set_cockpit_control(None);
                }
            }
            WindowEvent::MouseWheel { delta, .. } if self.grabbed && !self.benchmark_input_lock => {
                if let Some(voyage) = &mut self.game.voyage {
                    voyage.zoom(match delta {
                        winit::event::MouseScrollDelta::LineDelta(_, lines) => lines,
                        winit::event::MouseScrollDelta::PixelDelta(pixels) => pixels.y as f32 / 48.,
                    });
                }
            }
            WindowEvent::MouseInput { state, button, .. } => {
                if self.benchmark_input_lock || self.pending_teleport.is_some() {
                    return;
                }
                if self.measure_scene { self.input_wait.dispatch(); }
                if self.cockpit_cursor {
                    if button == MouseButton::Left {
                        let control = if state == ElementState::Pressed {
                            self.cockpit_pointer()
                                .and_then(|pointer| self.cockpit_control(pointer))
                        } else {
                            None
                        };
                        if let Some(plane) = &mut self.game.aircraft {
                            plane.set_cockpit_control(control);
                        }
                    }
                } else if !self.grabbed {
                    if state == ElementState::Pressed {
                        self.grab(true);
                    }
                } else if button == MouseButton::Middle {
                    let down = state == ElementState::Pressed;
                    if !down || (!self.game.player_edit.enabled && self.can_mine()) {
                        if let Some(mining) = self.game.mining.as_mut().filter(|m| m.accepts_input) {
                            mining.repeat(down);
                        }
                    }
                } else if self.game.aircraft.is_none() && self.game.voyage.is_none()
                    && matches!(button, MouseButton::Left | MouseButton::Right)
                {
                    if self.game.player_edit.enabled {
                        self.player_mouse(button, state);
                    } else if button == MouseButton::Left && self.game.mining.as_ref().is_some_and(|m| m.accepts_input) {
                        if self.can_mine() {
                            let mining = self.game.mining.as_mut().unwrap();
                            let now = Instant::now();
                            match state {
                                ElementState::Pressed => mining.press(now),
                                ElementState::Released => {
                                    let reach = shared_world::Reach::near(
                                        self.game.camera.position, self.game.rowing.as_ref(), self.game.parked_aircraft.as_ref(),
                                    );
                                    mining.release_near(&mut self.game.world, self.game.camera, now, &reach);
                                }
                            }
                        }
                    } else if state == ElementState::Pressed {
                        // The Earth rowboat starts without a mining tool. Keep
                        // a seated click from creating one via terrain edits.
                        if self.game.rowing.as_ref().is_some_and(|(boat, _)| boat.aboard())
                            && self.game.world.is_highlands() && frontier_world::volume_fbm::earth::enabled()
                        {
                            return;
                        }
                        self.edit(button == MouseButton::Right);
                    }
                }
            }
            WindowEvent::KeyboardInput { event, .. } => {
                if let PhysicalKey::Code(key) = event.physical_key {
                    if self.benchmark_input_lock {
                        if key == KeyCode::Escape && event.state == ElementState::Pressed {
                            self.error = Some("benchmark interrupted by Escape".into());
                            event_loop.exit();
                        }
                        return;
                    }
                    if self.measure_scene && !event.repeat { self.input_wait.dispatch(); }
                    self.play_key(key, event.state, event.repeat);
                }
            }
            WindowEvent::RedrawRequested => {
                if let Err(error) = self.render() {
                    self.error = Some(error.to_string());
                    event_loop.exit();
                }
                if self.control_trace.as_ref().is_some_and(|t| t.done) {
                    event_loop.exit();
                }
                if self.live_hangar.as_ref().is_some_and(|run| run.done) {
                    event_loop.exit();
                }
                if self.adaptive_route_started
                    && (self.frame_limit.is_some_and(|limit| {
                        self.total_frames.saturating_sub(self.route_frame_origin) >= limit
                    }) || self
                        .seconds
                        .is_some_and(|limit| self.route_started.elapsed().as_secs_f64() >= limit))
                {
                    event_loop.exit();
                }
            }
            _ => (),
        }
    }
    fn about_to_wait(&mut self, _: &ActiveEventLoop) {
        if let Some(window) = &self.window {
            window.request_redraw();
        }
    }
}
