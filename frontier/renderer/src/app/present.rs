//! Frame pacing, scene scheduling, uploads, presentation and telemetry.
use super::*;

impl Viewer {
    pub(crate) fn render(&mut self) -> Result<()> {
        if self.minimized {
            return Ok(());
        }
        self.poll_edit();
        if self.adaptive_route_started {
            self.drive_edit_test();
        }
        if self.pending_teleport.is_none()
            && self.route_started.elapsed().as_secs_f64() >= self.next_teleport_seconds
        {
            if let Some(destination) = self.teleport_destinations.pop_front() {
                self.begin_teleport(destination)?;
            }
        }
        let now = Instant::now();
        let interval = now.duration_since(self.last_frame);
        let measure_interval = self.adaptive_route_started
            && self.total_frames > self.warmup + self.route_frame_origin;
        self.draw_encode_frames
            .record_interval(measure_interval, interval.as_secs_f64() * 1000.);
        if measure_interval {
            self.stats.record(interval.as_secs_f64() * 1000.);
        }
        // A frame-clock route alone does not fix the walking integrator.
        // Keep measured presentation intervals real in either mode.
        if self.control_trace.is_some() && !self.begin_trace_tick()? {
            return Ok(());
        }
        let fixed_step = self.fixed_replay || self.benchmark_flight;
        let physics_interval = match &mut self.live_hangar {
            Some(run) => run.interval(self.total_frames, self.warmup, now, interval, self.presentation.requested),
            None => interval,
        };
        let physics::FrameAdmission { steps, dt, simulation_seconds } = self.game.scene_time.admit_frame(
            &mut self.presentation,
            physics::FrameRequest {
                interval: physics_interval,
                fixed_seconds: fixed_step.then_some(self.route_step),
                shared_world: shared_world::enabled() || self.live_hangar.is_some(),
                control_trace: self.control_trace.is_some(),
                timed_physics: physics::enabled(),
            },
        );
        self.last_frame = now;
        if self.fixed_replay {
            if let Some(mut study) = self.build_study.take() {
                study.step(self)?;
                self.build_study = Some(study);
            } else if let Some(mining) = &mut self.game.mining {
                let mut scene = mining::FlightScene {
                    parked: self.game.parked_aircraft.as_mut(), pilot: None,
                    wreckage: &mut self.game.destruction,
                };
                mining.range_frame(&mut self.game.world, self.total_frames, &mut self.game.camera, &mut scene)?;
            }
        }
        if shared_world::enabled() { self.sync_carried_load(); }
        if self.game.player_edit.enabled {
            self.retry_queued_player_action();
            if !self.grabbed || self.pending_teleport.is_some() {
                self.game.player_edit.cancel();
            }
            self.game.player_edit.update(
                &self.game.world,
                self.game.camera,
                self.gpu.as_ref().and_then(|g| g.naadf.as_ref()),
            );
            if let (Some(ui), Some(live)) = (&mut self.settings_ui, &self.game.live_water) {
                ui.set_player_overlay(self.game.player_edit.overlay(
                    live.inventory(),
                    self.game.camera,
                    self.width as f32 / self.height.max(1) as f32,
                ));
            }
        }
        let forecast = (self.fixed_replay || self.control_trace.is_some()) && physics::enabled()
            && self.visual_settings.time_speed > 0.
            && self.game.world_weather.as_ref().is_some_and(|weather| weather.replay_allowed);
        let weather_frame = if forecast {
            Some(self.game.world_weather.as_mut().unwrap()
                .replay_frame(&self.game.weather_clock, self.game.camera.position)?)
        } else {
            self.game.world_weather.as_ref().map(|weather| weather.frame())
        };
        self.game.weather_clock.tick(
            if fixed_step || physics::enabled() { simulation_seconds } else { interval.as_secs_f64().min(0.25) },
            self.visual_settings.time_speed,
            self.visual_settings.day_length,
            weather_frame.as_ref().map(|frame| frame.current.time),
        );
        let weather_fraction = weather_frame
            .as_ref()
            .map_or(0., |frame| frame.fraction(self.game.weather_clock.seconds));
        self.update_visual_ui(
            interval.as_secs_f64() * 1000.,
            weather_frame.as_deref(),
            weather_fraction,
        )?;
        self.visual_settings.celestial = self.visual_settings.day_night.then(|| {
            weather_frame.as_ref().map_or_else(
                || celestial::Light::at(self.game.weather_clock.solar_day()),
                |frame| frame.sky_light(&self.game.weather_clock),
            )
        });
        if let (Some(weather), Some(frame)) = (self.game.world_weather.as_mut().filter(|_| !forecast), &weather_frame) {
            weather.request_step(
                frame,
                &self.game.weather_clock,
                self.visual_settings.time_speed,
                self.game.camera.position,
            );
        }
        self.update_resource_throughput(interval.as_secs_f64() * 1000.)?;
        let previous_cost = self.scene_cost;
        let editing = self.studio_frame();
        for step in 0..if editing { 0 } else { steps } {
            let last = step + 1 == steps;
            if let Some(run) = &mut self.live_hangar {
                let mut flight = mining::FlightScene {
                    parked: self.game.parked_aircraft.as_mut(), pilot: None,
                    wreckage: &mut self.game.destruction,
                };
                let tools = self.game.mining.as_mut().ok_or("Missing hangar")?;
                tools.live_range_step(&mut self.game.world, run.slice(self.total_frames), &mut self.game.camera, &mut flight)?;
            }
            self.advance_scene(dt, now, weather_frame.as_deref(), weather_fraction, last)?;
        }
        if let Some(run) = &mut self.live_hangar {
            run.finish(&mut self.game)?;
        }
        if self.measure_scene {
            // Keep the component breakdown of one actual frame, including
            // all catch-up slices, rather than adding unrelated maxima.
            let frame = std::array::from_fn(|i| self.scene_cost[i] - previous_cost[i]);
            if frame.iter().sum::<f64>() > self.peak_scene_cost.iter().sum::<f64>() {
                self.peak_scene_cost = frame;
            }
        }
        if let (Some(voyage), Some(ui)) = (&self.game.voyage, &mut self.settings_ui) {
            ui.sailing = Some(voyage.instruments());
        }
        let mining_active = self.can_mine() || self.pick_replay;
        if self.control_trace.is_some() {
            self.finish_trace_tick()?;
        }
        let terrain_started = Instant::now();
        self.poll_terrain();
        let terrain_ms = terrain_started.elapsed().as_secs_f64() * 1000.;
        let plants_started = Instant::now();
        let display_camera = self.display_camera();
        if let Some(gpu) = &mut self.gpu {
            if let Some(native) = gpu.rolling.as_ref().and_then(|rolling| rolling.lattice.as_ref()) {
                native.update_waves(&gpu.queue, self.game.play_water.as_ref().map(|water| &water.waves));
                native.ocean.set(self.game.play_water.as_ref().map_or_else(Default::default, |w| w.motion.ocean.field));
                native.boat.set(self.game.rowing.as_ref().map_or_else(Default::default,
                    |(boat, _)| boat.mask(display_camera.position)));
                native.update_voxel_water(&gpu.queue, self.game.play_water.as_ref().map(|water| &water.motion));
                native.update_flow_water(&gpu.queue, self.game.play_water.as_ref().map(|water| &water.voxels),
                    self.game.play_water.as_ref().and_then(|water| water.motion.shore.as_ref()));
            }
            if self.torch_check_revision != Some(self.game.world.revision()) {
                for slot in &mut self.visual_settings.torches {
                    if slot.is_some_and(|torch| !torch.intact(&self.game.world)) { *slot = None; }
                }
                self.torch_check_revision = Some(self.game.world.revision());
            }
            gpu.visual_settings = Some(self.visual_settings.clone());
            self.game.publish(
                gpu, display_camera, self.width as f32 / self.height as f32, mining_active, now,
            );
            if let Some(voyage) = &mut self.game.voyage {
                let display = gpu.frigate_display.get_or_insert_with(|| frigate::Display::new(
                    &gpu.device, &gpu.queue, gpu.scene_format, gpu.sample_count, voyage));
                display.update(&gpu.device, &gpu.queue, voyage, display_camera,
                    self.width as f32 / self.height as f32, self.visual_settings.terrain_light_direction(), self.fixed_replay);
            }
            gpu.weather_fraction = weather_fraction;
            gpu.weather_frame = weather_frame;
            if let (Some(model), Some(weather)) = (&mut gpu.airframe, &self.game.world_weather) {
                let image = weather.instrument();
                let time = self.game.weather_clock.seconds;
                model.update_weather_radar(&gpu.queue, image, time);
            }
            let (width, height) = self
                .atmosphere
                .as_ref()
                .map_or((self.width, self.height), |a| a.dimensions());
            if let Some(lattice) = gpu.rolling.as_mut().and_then(|r| r.lattice.as_mut()) {
                lattice.reserve_screen(&gpu.device, [width, height]);
            }
            if let (Some(mining), Some(lattice)) = (
                self.game.mining.as_mut(),
                gpu.rolling.as_mut().and_then(|r| r.lattice.as_mut()),
            ) {
                if let Some(edit) = mining.support.staged_edit.take() {
                    lattice.stage_edit(edit);
                }
            }
            gpu.update_rolling(&self.game.world, self.game.camera)?;
            if let Some(mining) = self.game.mining.as_mut() {
                mining.support.edit_builder = gpu.rolling.as_ref()
                    .and_then(|r| r.lattice.as_ref())
                    .and_then(|l| l.edit_builder());
            }
            gpu.update_vegetation(
                self.game.live_water
                    .as_ref()
                    .and_then(|v| v.static_world())
                    .unwrap_or(&self.game.world),
                if self.visual_settings.exact_vegetation {
                    display_camera
                } else {
                    self.game.camera
                },
                width,
                height,
            )?;
        }
        let vegetation_ms = plants_started.elapsed().as_secs_f64() * 1000.;
        if let Some(gpu) = &self.gpu {
            self.shadow_trace.observe(
                self.visual_started.elapsed().as_secs_f64(),
                &gpu.vegetation_inspection,
                &gpu.vegetation_caster_roots,
            );
        }
        if let Some(gpu) = &mut self.gpu {
            // Use the current frame's restoration proof, never last frame's
            // potentially pre-transition vegetation readiness.
            let restore_id = gpu.naadf.as_ref().map_or(Some(0), |n| n.restore_owner_id());
            let plants = &gpu.vegetation_stats;
            let plant_coverage = if restore_id.is_some_and(|id| id != 0) {
                // An incoming strip must not wait for refinements elsewhere.
                // Only admitted fallback coverage in the retiring area matters.
                plants.naadf_retire_unresolved == 0
            } else {
                plants.pending_jobs == 0
                    && plants.missing_tiles == 0
                    && plants.missing_meshes == 0
                    && plants.coverage_unresolved == 0
                    && plants.requested_native_unresolved == 0
            };
            gpu.naadf_raster_restored = restore_id.is_some()
                && plant_coverage
                && self.adaptive_view.as_ref().is_none_or(|v| {
                    Some(v.published_naadf_owner) == restore_id && v.coverage_ready
                });
            gpu.update_naadf(
                self.game.live_water
                    .as_ref()
                    .and_then(|v| v.static_world())
                    .unwrap_or(&self.game.world),
                self.game.camera,
            );
            if let Some((origin, dimensions, generation, states)) =
                self.game.live_water.as_ref().and_then(|v| v.dynamic_water())
            {
                if let Some(mut experiment) = gpu.naadf.take() {
                    if self
                        .game.live_water
                        .as_ref()
                        .and_then(|v| v.static_world())
                        .is_some_and(|source| experiment.ready_for_water_source(source))
                    {
                        experiment
                            .set_dynamic_water(gpu, origin, dimensions, generation, states)?;
                    }
                    if let Some(adaptive) = &mut gpu.adaptive {
                        adaptive.set_naadf_shadow(&gpu.device, experiment.shadow_bindings());
                    }
                    gpu.naadf = Some(experiment);
                }
            }

            let owner = gpu.naadf.as_ref().and_then(|n| n.desired_owner());
            if let Some(view) = &mut self.adaptive_view {
                view.set_naadf_owner(owner.clone());
            }
            if let Some(stream) = &mut gpu.vegetation_stream {
                stream.set_naadf_owner(owner);
            }
        }
        if self
            .adaptive_view
            .as_ref()
            .is_some_and(|v| v.published_naadf_owner != 0)
            && self
                .gpu
                .as_ref()
                .and_then(|g| g.naadf.as_ref())
                .is_some_and(|n| n.bounds_for(self.game.camera).is_none())
        {
            // Keep the last coherent presentation while a changed canonical
            // source restores its mesh cover. Flush uploads without drawing holes.
            if let Some(gpu) = &self.gpu {
                gpu.queue.submit(std::iter::empty());
                gpu.device.poll(wgpu::Maintain::Poll);
            }
            return Ok(());
        }
        if let Some(pages) = self.gpu.as_ref().and_then(|g| g.pages.as_ref()) {
            if !pages.contains(self.game.camera.position, self.game.camera.far) {
                return Err("page experiment camera outran its coherent finite cover; readiness failed (no incomplete cover presented)".into());
            }
        }
        if measure_interval {
            if let Some(view) = &self.adaptive_view {
                self.adaptive_route_quality.record(view);
            }
        }
        if let Some(error) = &self.error {
            return Err(error.clone().into());
        }
        if !self.adaptive_route_started && self.adaptive_wait_quality {
            if let Some(view) = &self.adaptive_view {
                if (!view.refinement_ready
                    || self.gpu.as_ref().is_some_and(|g| {
                        g.vegetation_stats.pending_jobs > 0
                            || g.vegetation_stats.coverage_unresolved > 0
                            || g.vegetation_stats.requested_native_unresolved > 0
                    }))
                    && (view.preparation_refused() || view.preparation_elapsed_seconds() >= 120.)
                {
                    return Err(format!(
                        "adaptive settled benchmark could not meet initial quality: {}",
                        view.json()
                    )
                    .into());
                }
            }
            if self.rolling_terrain && self.route_started.elapsed().as_secs_f64() >= 120. {
                return Err(
                    "rolling terrain benchmark did not finish preparing vegetation coverage".into(),
                );
            }
        }
        // Finite locked measurements must measure the selected representation,
        // rather than counting its raster fallback while the snapshot builds.
        let waiting_naadf = self.benchmark_input_lock
            && self.visual_settings.naadf_enabled
            && !self
                .gpu
                .as_ref()
                .and_then(|g| g.naadf.as_ref())
                .is_some_and(|n| {
                    n.ready_for_capture()
                        && self.adaptive_view.as_ref().is_none_or(|v| {
                            n.desired_owner()
                                .is_some_and(|o| v.published_naadf_owner == o.id)
                        })
                });
        if waiting_naadf {
            if let Some(error) = self
                .gpu
                .as_ref()
                .and_then(|g| g.naadf.as_ref())
                .and_then(|n| n.error.as_ref())
            {
                return Err(format!("NAADF benchmark preparation failed: {error}").into());
            }
            if self
                .adaptive_view
                .as_ref()
                .is_some_and(|v| v.preparation_elapsed_seconds() > 300.)
            {
                return Err("NAADF benchmark preparation timed out".into());
            }
        }
        if !self.adaptive_route_started
            && !waiting_naadf
            && (!self.adaptive_wait_quality
                || self.gpu.as_ref().is_none_or(|g| {
                    g.vegetation_stats.pending_jobs == 0
                        && g.vegetation_stats.coverage_unresolved == 0
                        && g.vegetation_stats.requested_native_unresolved == 0
                }))
            && (self.adaptive_view.as_ref().is_some_and(|v| {
                v.coverage_ready && (!self.adaptive_wait_quality || v.refinement_ready)
            }) || (self.rolling_terrain
                && self
                    .gpu
                    .as_ref()
                    .is_some_and(|g| g.earth.active() || g.rolling.as_ref().is_some_and(|r| r.coverage_ready()))))
        {
            self.adaptive_route_started = true;
            self.route_started = Instant::now();
            self.route_frame_origin = self.total_frames;
            self.stats = frontier_runtime::FrameStats::new(10000);
            self.draw_encode_frames = DrawEncodeFrames::new();
            if let Some(probe) = &mut self.gpu_probe {
                probe.stats = frontier_runtime::FrameStats::new(10000);
                probe.full_stats = frontier_runtime::FrameStats::new(10000);
                probe.plant_color_stats = frontier_runtime::FrameStats::new(10000);
                probe.plant_shadow_stats = frontier_runtime::FrameStats::new(10000);
                probe.naadf_stats = frontier_runtime::FrameStats::new(10000);
            }
            eprintln!(
                "adaptive route starts after {} publication",
                if self.adaptive_wait_quality {
                    "settled quality with refinement reserve"
                } else {
                    "coarse coverage"
                }
            );
        }
        if let Some(terrain) = self.gpu.as_ref().and_then(|g| g.terrain.as_ref()) {
            let center = terrain.center();
            self.terrain_center_lag_end_m =
                (self.game.camera.position.x - center[0]).hypot(self.game.camera.position.z - center[1]);
            self.terrain_center_lag_max_m = self
                .terrain_center_lag_max_m
                .max(self.terrain_center_lag_end_m);
        }
        let (Some(gpu), Some(surface), Some(config), Some(depth)) =
            (&self.gpu, &self.surface, &self.config, &self.depth)
        else {
            return Ok(());
        };
        let window = self.window.as_ref().unwrap();
        // Resize events own dimensions. X11 inner_size() performs a server
        // round trip and can serialize CPU preparation against presentation.
        if self.minimized {
            return Ok(());
        }
        let benchmark_preparing = self.adaptive_wait_quality && !self.adaptive_route_started;
        if benchmark_preparing {
            // Explicit settled-benchmark mode gives source preparation the UMA
            // budget. Normal interactive coarse startup still renders normally.
            gpu.queue.submit(std::iter::empty());
            gpu.device.poll(wgpu::Maintain::Poll);
            if self
                .last_preparation_present
                .is_some_and(|last| last.elapsed().as_secs_f64() < 1.)
            {
                std::thread::sleep(std::time::Duration::from_millis(50));
                return Ok(());
            }
            self.last_preparation_present = Some(Instant::now());
        }
        let preparation_ms = now.elapsed().as_secs_f64() * 1000.;
        let frame = match surface.get_current_texture() {
            Ok(frame) => frame,
            Err(wgpu::SurfaceError::Lost | wgpu::SurfaceError::Outdated) => {
                surface.configure(&gpu.device, config);
                return Ok(());
            }
            Err(wgpu::SurfaceError::Timeout) => return Ok(()),
            Err(error) => return Err(error.into()),
        };
        let visual_time = self.fixed_replay.then(|| {
            ((self.total_frames.saturating_sub(self.route_frame_origin) + 1) as f64
                * self.route_step) as f32
        });
        if benchmark_preparing {
            gpu.observe_water_camera(
                &self.game.camera,
                &self.game.world,
                self.game.play_water.as_ref(),
                visual_time.unwrap_or_else(|| self.visual_started.elapsed().as_secs_f32()),
            );
            let target = frame.texture.create_view(&Default::default());
            let mut encoder = gpu.device.create_command_encoder(&Default::default());
            {
                let _pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("settled benchmark preparation clear"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: &target,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Clear(wgpu::Color {
                                r: 0.34,
                                g: 0.57,
                                b: 0.80,
                                a: 1.,
                            }),
                            store: wgpu::StoreOp::Store,
                        },
                    })],
                    depth_stencil_attachment: None,
                    timestamp_writes: None,
                    occlusion_query_set: None,
                });
            }
            gpu.queue.submit(Some(encoder.finish()));
            frame.present();
            std::thread::sleep(std::time::Duration::from_millis(50));
            return Ok(());
        }
        let timing = self.gpu_probe.as_mut().and_then(|probe| {
            probe.poll(&gpu.device);
            probe.acquire(
                self.adaptive_route_started
                    && self.total_frames >= self.warmup + self.route_frame_origin,
            )
        });
        let mut encoder = gpu.device.create_command_encoder(&Default::default());
        if let (Some(probe), Some(slot)) = (&self.gpu_probe, timing) {
            probe.begin_frame(&mut encoder, slot);
        }
        let display = self.display_camera();
        gpu.observe_water_camera(
            &display,
            &self.game.world,
            self.game.play_water.as_ref(),
            visual_time.unwrap_or_else(|| self.visual_started.elapsed().as_secs_f32()),
        );

        gpu.prepare_ground_light(&self.game.world, display);
        let target = frame.texture.create_view(&Default::default());
        let multisample_view = self
            .multisample
            .as_ref()
            .map(|t| t.create_view(&Default::default()));
        if let Some(atmosphere) = &self.atmosphere {
            let (width, height) = atmosphere.dimensions();
            atmosphere.set_medium_ground_height(gpu.medium_ground_height);
            atmosphere.set_lighting_context(
                &display,
                gpu.adaptive.as_ref(),
                self.adaptive_view.as_ref(),
                gpu.camera_submerged.get(),
                visual_time.unwrap_or_else(|| self.visual_started.elapsed().as_secs_f32()),
            );
            atmosphere.set_world_weather(
                &gpu.queue,
                gpu.weather_frame.as_deref(),
                display.position,
                gpu.weather_fraction,
                true,
            );
            atmosphere.prepare(
                &gpu.queue,
                display
                    .matrix(display.position, width as f32 / height as f32)
                    .inverse(),
                Vec3::ZERO,
                display.position,
                &self.visual_settings,
                visual_time.unwrap_or_else(|| self.visual_started.elapsed().as_secs_f32()),
                if gpu.rolling.is_some() || gpu.earth.active() {
                    display.far
                } else {
                    0.
                },
            );
            gpu.draw(
                &mut encoder,
                atmosphere.msaa_view().unwrap_or(atmosphere.scene_view()),
                atmosphere.msaa_view().map(|_| atmosphere.scene_view()),
                atmosphere.depth_view(),
                &display,
                width,
                height,
                timing.and_then(|slot| self.gpu_probe.as_ref().map(|p| p.writes(slot))),
                timing.and_then(|slot| {
                    self.gpu_probe
                        .as_ref()
                        .and_then(|p| p.vegetation_writes(slot))
                }),
            );
            atmosphere.encode_with_shadows(&mut encoder, &target, gpu.adaptive.as_ref());
        } else {
            gpu.draw(
                &mut encoder,
                multisample_view.as_ref().unwrap_or(&target),
                multisample_view.as_ref().map(|_| &target),
                &depth.create_view(&Default::default()),
                &display,
                config.width,
                config.height,
                timing.and_then(|slot| self.gpu_probe.as_ref().map(|p| p.writes(slot))),
                timing.and_then(|slot| {
                    self.gpu_probe
                        .as_ref()
                        .and_then(|p| p.vegetation_writes(slot))
                }),
            );
        }
        if let Some(ui) = &self.settings_ui {
            ui.render(&mut encoder, &target);
        }
        if let (Some(probe), Some(slot)) = (&self.gpu_probe, timing) {
            probe.end_frame(&mut encoder, slot);
            probe.resolve(&mut encoder, slot);
        }
        gpu.queue.submit(Some(encoder.finish()));
        if let Some(stages) = &gpu.naadf_gpu_stages {
            stages.submitted_render();
        }
        if let (Some(probe), Some(slot)) = (&mut self.gpu_probe, timing) {
            probe.submitted(slot);
        }
        if let Some(dir) = self.record_frames.as_ref().filter(|_| {
            self.build_study.as_ref().is_none_or(|s| s.record(self.total_frames))
        }) {
            frame_record::record(gpu, &frame.texture, dir, self.total_frames)?;
        }
        frame.present();
        if self.measure_scene { self.input_wait.presented(steps > 0); }
        self.frame_trace.record(playability::Observation {
            seconds: self.visual_started.elapsed().as_secs_f64(),
            frame_ms: interval.as_secs_f64() * 1000.,
            prepare_ms: preparation_ms,
            terrain_ms,
            vegetation_ms,
            yaw: self.game.camera.yaw,
            #[cfg(feature = "skip-camera-replay")]
            eye: if self.skip_eyes.is_empty() { self.game.camera.position } else { display.position }.to_array(),
            #[cfg(not(feature = "skip-camera-replay"))]
            eye: self.game.camera.position.to_array(),
            physical_eye: if self.visual_settings.walking {
                self.game.walking.physical_eye()
            } else {
                None
            },
            terrain_pending: self.adaptive_view.as_ref().map_or(0, |v| v.pending_count),
            terrain_ready: self.adaptive_view.as_ref().is_none_or(|v| v.quality_ready),
            terrain_coverage: self.adaptive_view.as_ref().is_none_or(|v| v.coverage_ready),
            terrain_error_px: self
                .adaptive_view
                .as_ref()
                .filter(|v| v.coverage_ready)
                .and_then(|v| v.stats.current_max_error_px),
            terrain_unresolved: self
                .adaptive_view
                .as_ref()
                .map_or(0, |v| v.stats.current_unresolved_clusters),
            terrain_epoch: self.adaptive_view.as_ref().map_or(0, |v| v.published_epoch),
            native_clusters: self.adaptive_view.as_ref().map_or(0, |v| v.native_clusters),
            terrain_owner: self
                .adaptive_view
                .as_ref()
                .map_or(0, |v| v.published_naadf_owner),
            watched_tile_cells: self
                .adaptive_view
                .as_ref()
                .and_then(|v| v.watched_tile_cells),
            plant_pending: gpu.vegetation_stats.pending_jobs,
            plant_triangles: gpu.vegetation_stats.triangles,
            plant_tree_lods: gpu.vegetation_stats.tree_lod_histogram,
            plant_lod_changes: gpu.vegetation_stats.tree_lod_changes,
            plant_coarsenings: gpu.vegetation_stats.tree_coarsenings,
            plant_demand: gpu.vegetation_stats.demanded_by_species,
            plant_ready: gpu.vegetation_stats.ready_by_species,
            shadow_admitted: gpu
                .vegetation
                .as_ref()
                .map_or(0, |v| v.stats().shadow_admitted),
            shadow_removed: gpu
                .vegetation
                .as_ref()
                .map_or(0, |v| v.stats().shadow_removed),
            shadow_triangles: gpu
                .vegetation
                .as_ref()
                .map_or(0, |v| v.stats().shadow_triangles),
            shadow_lod_changes: gpu.vegetation_stats.shadow_lod_changes,
            shadow_lods: gpu.vegetation_stats.shadow_lod_histogram,
            plant_selected_mesh_evictions: gpu.vegetation_stats.selected_mesh_evictions,
            plant_cpu_bytes: gpu.vegetation_stats.total_cpu_geometry_bytes,
        });
        self.draw_encode_frames.pending_ms = Some(gpu.last_draw_encode_cpu_ms.get());
        if let Some(ui) = &mut self.settings_ui {
            ui.finish_frame();
        }
        self.frames += 1;
        self.total_frames += 1;
        let elapsed = now.duration_since(self.fps_start).as_secs_f64();
        if elapsed >= 0.5 {
            if self.settings_ui.as_ref().is_some_and(|ui| ui.studio.is_some()) {
                window.set_title(&format!("Frontier Studio | {:.0} FPS", self.frames as f64 / elapsed));
            } else if let Some(voyage) = &self.game.voyage {
                window.set_title(&format!("{} | {:.0} FPS", voyage.status(), self.frames as f64 / elapsed));
            } else if let Some(view) = &self.adaptive_view {
                let state = if self.pending_edit.is_some() {
                    "edit building"
                } else if !view.coverage_ready {
                    "loading coverage"
                } else if view.quality_ready {
                    "quality ready"
                } else {
                    "refining"
                };
                let triangles = view.stats.triangles
                    + if gpu.volume_owner {
                        u64::from(gpu.index_count / 3)
                    } else {
                        0
                    };
                window.set_title(&format!(
                    "Frontier adaptive clusters{} | {:.0} FPS | {} triangles | {} px error | {} | Esc settings / F12",
                    if gpu.volume_owner { " + exact cave/bridge owner" } else { "" },
                    self.frames as f64 / elapsed, triangles, view.pixel_error, state
                ));
            } else if self.rolling_terrain {
                window.set_title(&format!(
                    "Frontier {} | {:.0} FPS | Esc settings / F12",
                    if self.visual_settings.native_detail {"native detail"} else if self.visual_settings.native_lattice {"native lattice"} else {"rolling terrain"},
                    self.frames as f64 / elapsed
                ));
            } else {
                window.set_title(&format!("Frontier {} | {:.0} FPS | {} triangles | center aim: L remove / R stone | {} | Esc settings / F12", if self.fbm { "FBM experimental rings (surface only; bounded coverage)" } else { if self.hybrid {if self.game.world.topology_base_cells().is_some() { "bounded exact cave/bridge owner + moving terrain" } else { "moving 64m native chunks + coherent collar + GPU proxy (heightfield only)" }} else if self.game.world.fbm_terrain().is_some() {"exact FBM native crop (cutaway; edits disabled)"} else {"native fixture"} }, self.frames as f64 / elapsed, gpu.terrain.as_ref().map_or(gpu.index_count, |t| t.index_count) / 3, if self.pending_teleport.is_some() { "preparing teleport destination" } else if self.pending_edit.is_some() { "edit building" } else { "ready" }));
            }
            self.frames = 0;
            self.fps_start = now;
        }
        Ok(())
    }
}
