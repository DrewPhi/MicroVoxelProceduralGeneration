//! Pass ordering and composition of terrain, scene objects, atmosphere and overlays.
use super::*;

impl Gpu {
    pub(crate) fn draw(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        view: &wgpu::TextureView,
        resolve: Option<&wgpu::TextureView>,
        depth: &wgpu::TextureView,
        camera: &Camera,
        width: u32,
        height: u32,
        timestamps: Option<wgpu::RenderPassTimestampWrites<'_>>,
        plant_timings: Option<gpu_probe::VegetationTiming<'_>>,
    ) {
        let _encode_timer = EncodeTimer(
            &self.draw_encode_cpu_ms,
            &self.last_draw_encode_cpu_ms,
            Instant::now(),
        );
        self.draw_encode_calls.set(self.draw_encode_calls.get() + 1);
        if let (Some(model), Some(pose)) = (&self.airframe, self.airframe_pose) {
            let sun = self
                .visual_settings
                .as_ref()
                .map_or(Vec3::Y, |s| s.light_direction());
            model.prepare(
                &self.queue,
                *camera,
                pose,
                width as f32 / height as f32,
                sun,
                self.water_time.get(),
            );
        }
        if let (Some(rolling), Some(settings)) = (&self.rolling, &self.visual_settings) {
            if self.rolling_probe_depth.get().is_none() {
                rolling.encode_terrain_horizon(&self.queue, encoder, settings);
            }
            let caster = self.airframe_pose.filter(|_| {
                !settings.visibility_benchmark && self.rolling_probe_depth.get().is_none()
            });
            let rock_mesh = self
                .formation_mesh
                .revision
                .filter(|_| {
                    settings.terrain_shadows
                        && !settings.terrain_gray
                        && self.rolling_probe_depth.get().is_none()
                })
                .map(|revision| {
                    (
                        revision,
                        self.origin,
                        &self.vertices,
                        &self.indices,
                        self.index_count,
                    )
                });
            rolling.formation_shadow().encode(
                &self.queue,
                encoder,
                *camera,
                settings.terrain_light_direction(),
                rock_mesh,
            );
            let shadow = rolling.aircraft_shadow();
            if let (Some(model), Some(projection)) = (
                self.airframe.as_ref(),
                shadow.prepare(
                    &self.queue,
                    *camera,
                    caster.map(|p| p.pose),
                    settings.terrain_light_direction(),
                ),
            ) {
                model.draw_shadow(&self.queue, encoder, &shadow.depth, projection);
            }
        }
        if let Some(mining) = &self.mining_display {
            mining.prepare(
                &self.queue,
                *camera,
                width as f32 / height as f32,
                self.visual_settings.as_ref(),
                self.camera_submerged.get(),
            );
        }
        if let Some(fragments) = &self.fragments {
            let sun = self
                .visual_settings
                .as_ref()
                .map_or(Vec3::Y, |s| s.light_direction());
            fragments.prepare(&self.queue, *camera, width as f32 / height as f32, sun);
        }
        if let Some(water) = &self.airborne_water {
            let sun = self.visual_settings.as_ref().map_or(Vec3::Y, |settings| settings.light_direction());
            water.prepare(&self.queue, *camera, width as f32 / height as f32, sun);
        }
        self.queue.write_buffer(
            &self.uniform,
            0,
            bytemuck::cast_slice(
                &camera
                    .matrix(self.origin, width as f32 / height as f32)
                    .to_cols_array(),
            ),
        );
        self.queue.write_buffer(
            &self.uniform,
            64,
            bytemuck::cast_slice(
                &(camera.position - self.origin)
                    .as_vec3()
                    .extend(if self.volume_owner { 1. } else { 0. })
                    .to_array(),
            ),
        );
        let paint_origin = [
            (self.origin.x / frontier_world::voxel_size()).round() as i64 as u32,
            (self.origin.y / frontier_world::voxel_size()).round() as i64 as u32,
            (self.origin.z / frontier_world::voxel_size()).round() as i64 as u32,
            0u32,
        ];
        self.queue
            .write_buffer(&self.uniform, 80, bytemuck::cast_slice(&paint_origin));
        let formation_light = self.visual_settings.as_ref().map_or([0.; 4], |s| {
            s.terrain_light_direction()
                .extend(if self.formation_mesh.revision.is_some() {
                    1.
                } else {
                    0.
                })
                .to_array()
        });
        self.queue
            .write_buffer(&self.uniform, 96, bytemuck::cast_slice(&formation_light));
        if let Some(brick) = &self.brick {
            brick.update_camera_mode(
                &self.queue,
                camera.matrix(self.origin, width as f32 / height as f32),
                (camera.position - self.origin).as_vec3(),
                width,
                height,
                self.brick_skip_mode,
            );
        }
        if let Some(probe) = &self.summary_contention {
            probe
                .encode_resident(encoder)
                .expect("initialized bounded summary diagnostic");
            self.summary_contention_dispatches
                .set(self.summary_contention_dispatches.get() + 1);
        }
        if let (Some(pages), Some(hybrid)) = (&self.pages, &self.hybrid) {
            pages.prepare(
                &self.queue,
                camera,
                width as f32 / height as f32,
                hybrid.center(),
                self.volume_owner,
                self.voxel_filter,
            );
        }
        if let Some(plants) = &self.vegetation {
            plants.encode_culling(encoder, &self.bind_group);
        }
        let native_plant_shadows = self.rolling.is_some()
            && self.visual_settings.as_ref().is_some_and(|s| s.module_flora);
        let streamed_plant_timings = plant_timings.as_ref().filter(|_| !native_plant_shadows);
        if let Some(adaptive) = &self.adaptive {
            adaptive.encode_coarse_cull(encoder);
            adaptive.draw_shadows(encoder);
            if adaptive.shadow_cascades_active() {
                if let Some(plants) = &self.vegetation {
                    plants.draw_far_shadows(
                        encoder,
                        &self.bind_group,
                        adaptive.far_shadow_view(),
                        adaptive.far_shadow_depth_bind(),
                    );
                }
            }
            if let Some(t) = streamed_plant_timings {
                t.shadow_start(encoder);
            }
            if let Some(rolling) = &self.rolling {
                let shadow = rolling.woodland_shadow();
                let canopy = rolling.canopy_ground_shade();
                if let (Some(settings), Some(vegetation)) =
                    (self.visual_settings.as_ref().filter(|s| !s.module_flora), &self.vegetation)
                {
                    if let Some((view, bind)) = canopy.prepare(
                        &self.queue,
                        *camera,
                        f64::from(self.medium_ground_height),
                        settings,
                    ) {
                        if !vegetation.draw_canopy_ground_shade(
                            encoder,
                            &self.bind_group,
                            view,
                            bind,
                        ) {
                            canopy.reset(&self.queue);
                        }
                    }
                    if let Some(bind) = shadow.prepare(
                        &self.queue,
                        *camera,
                        f64::from(self.medium_ground_height),
                        settings,
                        || vegetation.tree_shadow_depth_signature(),
                    ) {
                        vegetation.draw_rolling_tree_shadows(
                            encoder,
                            &self.bind_group,
                            &shadow.receiver.depth,
                            bind,
                        );
                    }
                } else if !native_plant_shadows {
                    shadow.receiver.set_receiver(&self.queue, None, 0.);
                    canopy.reset(&self.queue);
                }
            } else if adaptive.near_shadows_active() {
                if let Some(vegetation) = &self.vegetation {
                    if !adaptive.reuse_near_plant_shadow(
                        camera,
                        self.origin,
                        vegetation.shadow_depth_signature(),
                    ) {
                        vegetation.draw_shadows(
                            encoder,
                            &self.bind_group,
                            adaptive.near_shadow_view(),
                            adaptive.near_shadow_depth_bind(),
                        );
                    }
                }
            }
            if let Some(t) = streamed_plant_timings {
                t.shadow_end(encoder);
            }
        } else if let Some(t) = streamed_plant_timings {
            t.shadow_start(encoder);
            t.shadow_end(encoder);
        }
        let naadf_bounds = self.naadf.as_ref().and_then(|native| {
            let revision_matches = self
                .rolling
                .as_ref()
                .is_none_or(|rolling| rolling.revision() == native.active_revision());
            if revision_matches {
                native.bounds_for(*camera)
            } else {
                None
            }
        });
        let capture_layer = naadf::capture_layer();
        let mut timestamps = timestamps;
        let local_volume = self.earth.get().is_some_and(|t| t.timed_stages().is_some());
        if let Some(terrain) = self.earth.get() {
            // Include visibility in the terrain timer, ending after composition.
            let begin = timestamps.as_mut().and_then(|t| {
                t.beginning_of_pass_write_index.take().map(|i| wgpu::ComputePassTimestampWrites {
                    query_set: t.query_set,
                    beginning_of_pass_write_index: Some(i),
                    end_of_pass_write_index: None,
                })
            });
            let stages = plant_timings.as_ref().filter(|_| local_volume);
            if let Some(timing) = stages {
                timing.native_visibility_start(encoder);
            }
            terrain.encode(&self.earth_context(), encoder, *camera, [width,height], begin, stages)
                .expect("Earth visibility");
            if let Some(timing) = stages {
                timing.native_visibility_end(encoder);
            }
        }
        let mut cockpit_drawn = false;
        let sky_clear = wgpu::Color { r: 0.34, g: 0.57, b: 0.80, a: 1. };
        if let (Some(rolling), Some(settings)) = (&self.rolling, &self.visual_settings) {
            if let Some(lattice) = &rolling.lattice {
                let in_cabin = self.airframe_pose.is_some_and(|p| p.pose.position.distance(camera.position) < 4.);
                let size = [width, height];
                if lattice.select_airframe(in_cabin && self.airframe.is_some() && capture_layer == naadf::CaptureLayer::Scene, *camera, size) {
                    let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                        label: Some("opaque cockpit before native terrain"),
                        color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                            view, resolve_target: None,
                            ops: wgpu::Operations { load: wgpu::LoadOp::Clear(sky_clear), store: wgpu::StoreOp::Store },
                        })],
                        depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                            view: depth, depth_ops: Some(wgpu::Operations { load: wgpu::LoadOp::Clear(1.), store: wgpu::StoreOp::Store }),
                            stencil_ops: None,
                        }),
                        timestamp_writes: None, occlusion_query_set: None,
                    });
                    self.airframe.as_ref().unwrap().draw_solid_part(&mut pass, None);
                    drop(pass);
                    lattice.copy_airframe(&self.device, encoder, depth, size);
                    cockpit_drawn = true;
                }
            }
            rolling.prepare(
                &self.queue,
                *camera,
                width,
                height,
                naadf_bounds,
                settings,
                self.water_time.get(),
                self.weather_frame.as_ref().map_or(glam::Vec2::new(2.7, 1.2), |frame| {
                    let position = DVec3::new(camera.position.x, f64::from(self.medium_ground_height) + 2., camera.position.z);
                    let wind = frame.previous.sample(position).wind.lerp(frame.current.sample(position).wind, self.weather_fraction);
                    glam::Vec2::new(wind.x, wind.z)
                }),
                self.camera_submerged.get(),
                self.rolling_probe_depth.get().is_some(),
                self.vegetation_stats.tree_radius_m,
            );
            if native_plant_shadows {
                if let Some(timing) = &plant_timings {
                    timing.shadow_start(encoder);
                }
                rolling.encode_module_flora_shadows(
                    encoder, &self.queue, *camera, f64::from(self.medium_ground_height), settings, self.mining_display.as_ref(),
                );
                if let Some(timing) = &plant_timings {
                    timing.shadow_end(encoder);
                }
            }
        }
        let rolling_stages = plant_timings.as_ref().filter(|_| !local_volume);
        if let Some(timing) = rolling_stages {
            timing.native_visibility_start(encoder);
        }
        if let Some(rolling) = &self.rolling {
            rolling.encode_native_visibility(encoder, width, height, rolling_stages);
        }
        if let Some(timing) = rolling_stages {
            timing.native_visibility_end(encoder);
        }
        if let Some(adaptive) = &self.adaptive {
            adaptive.set_naadf_mask(
                &self.queue,
                naadf_bounds,
                camera.position.to_array(),
                self.visual_settings
                    .as_ref()
                    .is_some_and(|s| s.visibility_benchmark),
            );
        }
        if naadf_bounds.is_some() {
            if let Some(t) = &plant_timings {
                t.naadf_compute_start(encoder);
            }
            if let Some(n) = &self.naadf {
                n.prepare(self, *camera, width, height);
                if n.has_traversal_compute() {
                    n.encode_traversal(
                        self,
                        encoder,
                        width,
                        height,
                        capture_layer != naadf::CaptureLayer::Raster,
                    );
                }
            }
        }
        let foreground = self
            .rolling
            .as_ref()
            .and_then(|terrain| terrain.foreground.as_ref())
            .filter(|_| {
                capture_layer == naadf::CaptureLayer::Scene
                    && self.rolling_probe_depth.get().is_none()
                    && (naadf_bounds.is_some() || self.vegetation_stats.selected_instances > 0)
            });
        let (first_timestamps, remaining_timestamps) = if foreground.is_some() {
            let first = timestamps.as_ref().and_then(|t| {
                t.beginning_of_pass_write_index
                    .map(|i| wgpu::RenderPassTimestampWrites {
                        query_set: t.query_set,
                        beginning_of_pass_write_index: Some(i),
                        end_of_pass_write_index: None,
                    })
            });
            let last = timestamps.and_then(|t| {
                t.end_of_pass_write_index
                    .map(|i| wgpu::RenderPassTimestampWrites {
                        query_set: t.query_set,
                        beginning_of_pass_write_index: None,
                        end_of_pass_write_index: Some(i),
                    })
            });
            (first, last)
        } else {
            (timestamps, None)
        };
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("native fixture"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view,
                resolve_target: if foreground.is_some() { None } else { resolve },
                ops: wgpu::Operations {
                    load: if cockpit_drawn { wgpu::LoadOp::Load } else { wgpu::LoadOp::Clear(sky_clear) },
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: depth,
                depth_ops: Some(wgpu::Operations {
                    load: if cockpit_drawn { wgpu::LoadOp::Load } else { wgpu::LoadOp::Clear(1.) },
                    store: wgpu::StoreOp::Store,
                }),
                stencil_ops: None,
            }),
            timestamp_writes: first_timestamps,
            occlusion_query_set: None,
        });
        if let Some(t) = &plant_timings {
            if naadf_bounds.is_none() {
                t.naadf_start(&mut pass);
            }
        }
        if naadf_bounds.is_some() && capture_layer != naadf::CaptureLayer::Raster {
            if let Some(n) = &self.naadf {
                n.draw(
                    &mut pass,
                    self.adaptive.as_ref().unwrap().far_shadow_bind(),
                    self.rolling.as_ref().map(|rolling| rolling.water_bind()),
                    *camera,
                    width,
                    height,
                );
            }
        }
        if let Some(t) = &plant_timings {
            t.naadf_end(&mut pass);
        }
        if naadf_bounds.is_some()
            && matches!(
                capture_layer,
                naadf::CaptureLayer::Steps | naadf::CaptureLayer::Voxels
            )
        {
            return;
        }
        // Dense opaque vegetation occludes expensive terrain shading here.
        // Keep terrain-first as a diagnostic A/B; it was slower on the laptop.
        static PLANTS_FIRST: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        let plants_first = *PLANTS_FIRST.get_or_init(|| {
            std::env::var("FRONTIER_VEGETATION_DRAW_ORDER").as_deref() != Ok("after")
        });
        if self.rolling.is_none() && !plants_first {
            if let Some(adaptive) = &self.adaptive {
                adaptive.draw(&mut pass);
            }
        }
        if let Some(t) = &plant_timings {
            t.color_start(&mut pass);
        }
        if let (Some(vegetation), Some(adaptive)) = (&self.vegetation, &self.adaptive) {
            vegetation.draw(&mut pass, &self.bind_group, adaptive.near_shadow_bind());
        }
        if let Some(plants) = &self.exact_vegetation {
            let terrain = plants.prepare(self, *camera, width, height);
            plants.draw(&mut pass, terrain.as_ref());
        }
        if let Some(rolling) = &self.rolling {
            rolling.draw_module_flora(&mut pass);
        }
        if let Some(t) = &plant_timings {
            t.color_end(&mut pass);
        }
        let mut occlusion = None;
        if let Some(foreground) = foreground {
            drop(pass);
            occlusion = Some(foreground.encode(&self.device, encoder, depth, width, height));
            pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("rolling terrain behind foreground"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view,
                    resolve_target: resolve,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Load,
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: depth,
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Load,
                        store: wgpu::StoreOp::Store,
                    }),
                    stencil_ops: None,
                }),
                timestamp_writes: remaining_timestamps,
                occlusion_query_set: None,
            });
        }
        if self.earth.active() || self.rolling.is_some() {
            if let Some(terrain) = self.earth.get() {
                terrain.draw(&mut pass);
            } else if let Some(rolling) = &self.rolling {
                rolling.draw(&mut pass, occlusion.as_ref());
            }
            if let Some(ship) = &self.frigate_display {
                ship.draw(&mut pass);
            }
            if self.formation_mesh.revision.is_some() {
                pass.set_pipeline(&self.pipeline);
                pass.set_bind_group(0, &self.bind_group, &[]);
                pass.set_vertex_buffer(0, self.vertices.slice(..));
                pass.set_index_buffer(self.indices.slice(..), wgpu::IndexFormat::Uint32);
                pass.draw_indexed(0..self.index_count, 0, 0..1);
            }
            if let Some(mining) = &self.mining_display {
                mining.draw(&mut pass);
            }
            if let Some(fragments) = &self.fragments {
                fragments.draw(&mut pass);
            }
            if let Some(water) = &self.airborne_water {
                water.draw(&mut pass);
            }
            if let Some(model) = self
                .airframe
                .as_ref()
                .filter(|_| self.airframe_pose.is_some())
            {
                if cockpit_drawn {
                    model.draw_transparent_part(&mut pass, None);
                } else {
                    model.draw(&mut pass);
                }
            }
            return;
        }
        if let Some(adaptive) = &self.adaptive {
            if plants_first {
                adaptive.draw(&mut pass);
            }
            if !self.volume_owner {
                return;
            }
        }
        if let Some(brick) = &self.brick {
            brick.draw(&mut pass);
            return;
        }
        if let Some(probe) = &self.surface_probe {
            probe.set_view_position(camera.position.to_array());
            let center = probe.center();
            probe.draw(
                &self.queue,
                &mut pass,
                camera.matrix(
                    DVec3::new(center[0], 0., center[1]),
                    width as f32 / height as f32,
                ),
            );
            return;
        }
        if let Some(terrain) = &self.terrain {
            terrain.set_view_position(camera.position.to_array());
            if let Some(pages) = &self.pages {
                terrain.prepare(
                    &self.queue,
                    camera.matrix(
                        DVec3::new(terrain.center()[0], 0., terrain.center()[1]),
                        width as f32 / height as f32,
                    ),
                );
                pages.draw(&mut pass);
            } else {
                terrain.draw(
                    &self.queue,
                    &mut pass,
                    camera.matrix(
                        DVec3::new(terrain.center()[0], 0., terrain.center()[1]),
                        width as f32 / height as f32,
                    ),
                );
            }
            if let Some(hybrid) = &self.hybrid {
                pass.set_bind_group(1, terrain.appearance_bind(), &[]);
                hybrid.draw(
                    &self.queue,
                    &mut pass,
                    &self.hybrid_pipeline,
                    camera,
                    width as f32 / height as f32,
                );
            }
            if !self.volume_owner {
                return;
            }
        }
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, &self.bind_group, &[]);
        pass.set_vertex_buffer(0, self.vertices.slice(..));
        pass.set_index_buffer(self.indices.slice(..), wgpu::IndexFormat::Uint32);
        pass.draw_indexed(0..self.index_count, 0, 0..1);
    }
    pub(crate) fn prepare_ground_light(&self, world: &World, camera: Camera) {
        let Some(settings) = &self.visual_settings else {
            return;
        };
        if !settings.beauty || settings.visibility_benchmark {
            return;
        }
        let rolling_bounce = self.rolling.is_some() && terrain_light::study_enabled();
        if self.adaptive.is_none() && self.naadf.is_none() && !rolling_bounce {
            return;
        }
        let field = self
            .ground_field
            .borrow_mut()
            .prepare(world, camera, settings);
        let data = field.upload_bytes();
        if let Some(adaptive) = &self.adaptive {
            adaptive.prepare_ground_light(&self.queue, data);
        }
        if let Some(native) = &self.naadf {
            native.prepare_ground_light(&self.queue, data);
        }
        if let Some(rolling) = &self.rolling {
            rolling.prepare_ground_light(&self.queue, data);
        }
    }

    pub(crate) fn observe_water_camera(
        &self, camera: &Camera, world: &World, water: Option<&play_water::Interactions>, elapsed: f32,
    ) {
        let cell = Cell::from_meters(camera.position.to_array());
        self.camera_submerged.set(water.map_or_else(
            || world.contains_water(cell),
            |w| w.voxels.contains(cell) || medium::Water { world, surface: Some(&w.motion) }.wet(cell),
        ));
        self.water_time.set(elapsed);
    }
}
