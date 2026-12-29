//! Offscreen targets, readback and capture metadata.
use super::*;

impl Gpu {
    pub(crate) fn capture_viewport(
        &mut self, world: &World, camera: Camera, display: Camera, path: &Path, width: u32, height: u32,
        water: Option<&play_water::Interactions>,
    ) -> Result<()> {
        // A capture can arrive between the resize event and the first redraw.
        if self.rolling.as_mut().and_then(|r| r.lattice.as_mut())
            .is_some_and(|lattice| lattice.reserve_screen(&self.device, [width, height]))
        {
            self.update_rolling(world, camera)?;
        }
        self.capture_with_post(world, &display, path, width, height, true, &mut None, water)
    }

    pub(crate) fn capture(
        &self,
        world: &World,
        camera: &Camera,
        path: &Path,
        width: u32,
        height: u32,
    ) -> Result<()> {
        self.capture_frame(world, camera, path, width, height, true)
    }

    pub(crate) fn capture_frame(
        &self,
        world: &World,
        camera: &Camera,
        path: &Path,
        width: u32,
        height: u32,
        diagnostics: bool,
    ) -> Result<()> {
        self.capture_with_post(world, camera, path, width, height, diagnostics, &mut None, None)
    }

    // A batch can reuse the postprocess pipeline while device, resolution
    // and settings stay fixed. Single captures always use a fresh attachment.
    pub(crate) fn capture_with_post(
        &self,
        world: &World,
        camera: &Camera,
        path: &Path,
        width: u32,
        height: u32,
        diagnostics: bool,
        post: &mut Option<atmosphere::Atmosphere>,
        water: Option<&play_water::Interactions>,
    ) -> Result<()> {
        // F12 must capture the wave phase on screen. Standalone stills start at zero.
        let elapsed = self.water_time.get();
        self.observe_water_camera(camera, world, water, elapsed);
        self.prepare_ground_light(world, *camera);
        let texture = self.texture(width, height, false);
        let depth = self.texture(width, height, true);
        let floating = self.format == wgpu::TextureFormat::Rgba32Float;
        let bpp = if floating { 16 } else { 4 };
        let row = (width * bpp + 255) & !255;
        let depth_row = (width * 4 + 255) & !255;
        let buffer = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("capture readback"),
            size: row as u64 * height as u64,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut encoder = self.device.create_command_encoder(&Default::default());
        let target = texture.create_view(&Default::default());
        let multisample = self.multisample_texture(width, height);
        let multisample_view = multisample
            .as_ref()
            .map(|t| t.create_view(&Default::default()));
        let post_settings = self.visual_settings.as_ref().filter(|s| {
            self.rolling_probe_depth.get().is_none()
                && (s.atmosphere
                    || s.exposure != 1.
                    || s.render_scale != 1.
                    || s.edge_aa > 0.
                    || self.scene_format != self.format)
                && !floating
        });
        let mut post_attachment_bytes = 0u64;
        if let Some(settings) = post_settings {
            let atmosphere = post.get_or_insert_with(|| atmosphere::Atmosphere::new_with_scene_format(
                &self.device,
                self.format,
                width,
                height,
                settings.render_scale,
                self.sample_count,
                self.scene_format,
            ));
            post_attachment_bytes = atmosphere.attachment_bytes();
            let (rw, rh) = atmosphere.dimensions();
            atmosphere.set_medium_ground_height(self.medium_ground_height);
            atmosphere.set_lighting_context(
                camera,
                self.adaptive.as_ref(),
                None,
                self.camera_submerged.get(),
                elapsed,
            );
            atmosphere.set_world_weather(
                &self.queue,
                self.weather_frame.as_deref(),
                camera.position,
                self.weather_fraction,
                false,
            );
            atmosphere.prepare(
                &self.queue,
                camera
                    .matrix(camera.position, rw as f32 / rh as f32)
                    .inverse(),
                Vec3::ZERO,
                camera.position,
                settings,
                elapsed,
                if self.rolling.is_some() {
                    camera.far
                } else {
                    0.
                },
            );
            self.draw(
                &mut encoder,
                atmosphere.msaa_view().unwrap_or(atmosphere.scene_view()),
                atmosphere.msaa_view().map(|_| atmosphere.scene_view()),
                atmosphere.depth_view(),
                camera,
                rw,
                rh,
                None,
                None,
            );
            atmosphere.encode_with_shadows(&mut encoder, &target, self.adaptive.as_ref());
        } else {
            self.draw(
                &mut encoder,
                multisample_view.as_ref().unwrap_or(&target),
                multisample_view.as_ref().map(|_| &target),
                &depth.create_view(&Default::default()),
                camera,
                width,
                height,
                None,
                None,
            );
        }
        encoder.copy_texture_to_buffer(
            wgpu::TexelCopyTextureInfo {
                texture: &texture,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            wgpu::TexelCopyBufferInfo {
                buffer: &buffer,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(row),
                    rows_per_image: Some(height),
                },
            },
            wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
        );
        let probe = self.rolling_probe_depth.get().is_some();
        let depth_buffer = ((diagnostics || probe)
            && self.sample_count == 1
            && post_settings.is_none())
        .then(|| {
            self.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("depth capture readback"),
                size: depth_row as u64 * height as u64,
                usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
                mapped_at_creation: false,
            })
        });
        if let Some(buffer) = &depth_buffer {
            encoder.copy_texture_to_buffer(
                wgpu::TexelCopyTextureInfo {
                    texture: &depth,
                    mip_level: 0,
                    origin: wgpu::Origin3d::ZERO,
                    aspect: wgpu::TextureAspect::DepthOnly,
                },
                wgpu::TexelCopyBufferInfo {
                    buffer,
                    layout: wgpu::TexelCopyBufferLayout {
                        offset: 0,
                        bytes_per_row: Some(depth_row),
                        rows_per_image: Some(height),
                    },
                },
                wgpu::Extent3d {
                    width,
                    height,
                    depth_or_array_layers: 1,
                },
            );
        }
        // Copy the native center rays from this draw, before any later frame can
        // reuse the storage. This diagnostic deliberately excludes final compositing.
        let lattice = self.rolling.as_ref().and_then(|r| r.lattice.as_ref());
        let hit_copy = if native_lattice::capture_hits_enabled() {
            if post_settings.is_some_and(|s| s.render_scale != 1.) {
                return Err("native ray capture requires render scale 1".into());
            }
            let hits = lattice.and_then(|l| l.center_hits(width, height))
                .ok_or("native ray capture requires a full-resolution compute hit buffer")?;
            let size = u64::from(width) * u64::from(height) * 8;
            let copy = self.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("diagnostic native center rays"),
                size,
                usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
                mapped_at_creation: false,
            });
            encoder.copy_buffer_to_buffer(hits, 0, &copy, 0, size);
            Some(copy)
        } else {
            None
        };
        self.queue.submit(Some(encoder.finish()));
        if let Some(stages) = &self.naadf_gpu_stages {
            stages.submitted_render();
        }
        let (tx, rx) = std::sync::mpsc::channel();
        buffer
            .slice(..)
            .map_async(wgpu::MapMode::Read, move |result| {
                let _ = tx.send(result);
            });
        self.device.poll(wgpu::Maintain::Wait);
        rx.recv()??;
        if let Some(stages) = &self.naadf_gpu_stages {
            stages.flush(&self.device);
        }
        if let Some(copy) = &hit_copy {
            let (tx, rx) = std::sync::mpsc::channel();
            copy.slice(..).map_async(wgpu::MapMode::Read, move |r| {
                let _ = tx.send(r);
            });
            self.device.poll(wgpu::Maintain::Wait);
            rx.recv()??;
            std::fs::write(path.with_extension("hits.bin"), &*copy.slice(..).get_mapped_range())?;
            copy.unmap();
        }
        let mapped = buffer.slice(..).get_mapped_range();
        let mut pixels = Vec::with_capacity((width * height * 4) as usize);
        for scanline in mapped.chunks_exact(row as usize) {
            pixels.extend_from_slice(&scanline[..(width * bpp) as usize]);
        }
        if self.format == wgpu::TextureFormat::Bgra8UnormSrgb
            || self.format == wgpu::TextureFormat::Bgra8Unorm
        {
            for pixel in pixels.chunks_exact_mut(4) {
                pixel.swap(0, 2);
            }
        }
        if let Some(buffer) = &depth_buffer {
            let (tx, rx) = std::sync::mpsc::channel();
            buffer.slice(..).map_async(wgpu::MapMode::Read, move |r| {
                let _ = tx.send(r);
            });
            self.device.poll(wgpu::Maintain::Wait);
            rx.recv()??;
            let bytes = buffer.slice(..).get_mapped_range();
            if probe {
                let offset = (height / 2 * depth_row + width / 2 * 4) as usize;
                self.rolling_probe_depth.set(Some(f32::from_le_bytes(
                    bytes[offset..offset + 4].try_into().unwrap(),
                )));
            }
            if diagnostics {
                let mut packed = Vec::with_capacity((width * height * 4) as usize);
                for row_bytes in bytes.chunks_exact(depth_row as usize) {
                    packed.extend_from_slice(&row_bytes[..width as usize * 4]);
                }
                let coverage: Vec<u8> = packed
                    .chunks_exact(4)
                    .flat_map(|bytes| {
                        let d = f32::from_le_bytes(bytes.try_into().unwrap());
                        (if d.is_finite() && d >= 0. && d < 1. {
                            1f32
                        } else {
                            0f32
                        })
                        .to_le_bytes()
                    })
                    .collect();
                std::fs::write(path.with_extension("coverage.f32"), coverage)?;
                std::fs::write(path.with_extension("depth.f32"), packed)?;
            }
        } else if diagnostics {
            // Do not leave diagnostic files from an earlier non-postprocessed capture.
            for extension in ["depth.f32", "coverage.f32"] {
                match std::fs::remove_file(path.with_extension(extension)) {
                    Ok(()) => (),
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => (),
                    Err(e) => return Err(e.into()),
                }
            }
        }
        if !diagnostics {
            let mut png = png::Encoder::new(std::fs::File::create(path)?, width, height);
            png.set_color(png::ColorType::Rgba);
            png.set_depth(png::BitDepth::Eight);
            png.set_compression(png::Compression::Fast);
            png.write_header()?.write_image_data(&pixels)?;
            return Ok(());
        }
        // Float captures preserve unclipped shader radiance. Ordinary captures
        // decode their actual quantized target, retaining that limitation.
        let srgb = matches!(
            self.format,
            wgpu::TextureFormat::Bgra8UnormSrgb | wgpu::TextureFormat::Rgba8UnormSrgb
        );
        let mut linear = Vec::with_capacity(width as usize * height as usize * 12);
        if floating {
            let mut preview = Vec::with_capacity(width as usize * height as usize * 4);
            for pixel in pixels.chunks_exact(16) {
                for channel in pixel[..12].chunks_exact(4) {
                    linear.extend_from_slice(channel);
                    let v = f32::from_le_bytes(channel.try_into().unwrap()).max(0.);
                    let v = if v <= 0.0031308 {
                        12.92 * v
                    } else {
                        1.055 * v.powf(1. / 2.4) - 0.055
                    };
                    preview.push((v.clamp(0., 1.) * 255. + 0.5) as u8);
                }
                preview.push(255);
            }
            pixels = preview;
        } else {
            for pixel in pixels.chunks_exact(4) {
                for &byte in &pixel[..3] {
                    let v = byte as f32 / 255.;
                    let v = if srgb {
                        if v <= 0.04045 {
                            v / 12.92
                        } else {
                            ((v + 0.055) / 1.055).powf(2.4)
                        }
                    } else {
                        v
                    };
                    linear.extend_from_slice(&v.to_le_bytes());
                }
            }
        }
        std::fs::write(path.with_extension("linear_rgb.f32"), linear)?;
        let color_encoding = if self
            .visual_settings
            .as_ref()
            .is_some_and(|s| s.capture_terrain_distance)
        {
            "rolling_ray_distance_metres"
        } else if floating {
            "linear_rgb_float32_render_target"
        } else {
            "linear_rgb_decoded_from_8bit_target"
        };
        let samples = self.sample_count as u64;
        let mut capture_render_texture_bytes = width as u64
            * height as u64
            * (bpp as u64 + samples * 4 + if samples > 1 { samples * bpp as u64 } else { 0 });
        capture_render_texture_bytes += post_attachment_bytes;
        let capture_readback_bytes = hit_copy.as_ref().map_or(0, wgpu::Buffer::size) + (row as u64
            + if depth_buffer.is_some() {
                depth_row as u64
            } else {
                0
            })
            * height as u64;
        let eye = camera.position.to_array();
        let target = (camera.position + camera.direction().as_dvec3()).to_array();
        let native_voxel_m = voxel_size();
        let terrain_renderer = if let Some(terrain) = self.earth.get() {
            terrain.name()
        } else if self.rolling.is_some() {
            "rolling"
        } else if self.adaptive.is_some() {
            "packed"
        } else {
            "scene-specific"
        };
        std::fs::write(path.with_extension("capture.json"), format!(
            "{{\"width\":{width},\"height\":{height},\"native_voxel_m\":{native_voxel_m},\"eye\":{eye:?},\"target\":{target:?},\"fov_y_degrees\":{},\"near\":0.025,\"far\":{},\"samples\":{},\"depth_encoding\":\"ndc_0_1\",\"color_encoding\":{color_encoding:?},\"voxel_filter\":{},\"adapter\":{:?},\"terrain_renderer\":{terrain_renderer:?},\"capture_render_texture_bytes\":{capture_render_texture_bytes},\"capture_readback_bytes\":{capture_readback_bytes}}}",
            camera.fov_y, camera.far, self.sample_count, self.voxel_filter, self.adapter_info
        ))?;
        if let Some(settings) = &self.visual_settings {
            let metadata_path = path.with_extension("capture.json");
            let mut metadata = std::fs::read_to_string(&metadata_path)?;
            metadata.pop();
            let shadows_active = self.adaptive.as_ref().is_some_and(|a| a.shadows_active());
            metadata.push_str(&format!(
                ",\"atmosphere\":{},\"render_scale\":{},\"postprocessed\":{},\"depth_available\":{},\"visual\":{{\"atmosphere\":{},\"render_scale\":{},\"exposure\":{},\"fog_density\":{},\"fog_height_falloff\":{},\"sun_elevation\":{},\"sun_azimuth\":{},\"cloud_coverage\":{},\"cloud_speed\":{},\"overcast\":{},\"terrain_shadows_requested\":{},\"terrain_shadows_active\":{},\"shadow_map_size\":2048,\"shadow_footprint_m\":2048,\"shadow_casters\":\"published_adaptive_terrain_owners_only\",\"gpu_timing_scope\":\"opaque_scene_pass_without_atmosphere_or_ui\"}}}}",
                settings.atmosphere, settings.render_scale, post_settings.is_some(), depth_buffer.is_some(),
                settings.atmosphere, settings.render_scale, settings.exposure,
                settings.fog_density, settings.fog_height_falloff, settings.sun_elevation,
                settings.sun_azimuth, settings.cloud_coverage, settings.cloud_speed,
                settings.overcast, settings.terrain_shadows, shadows_active
            ));
            metadata.pop();
            metadata.push_str(&format!(
                ",\"beauty\":{},\"scene_color_format\":{:?},\"native_shading_filter\":{},\"light_tints\":{{\"aerial\":{},\"shadow\":{},\"sun_warmth\":{}}}}}",
                settings.beauty,
                format!("{:?}", self.scene_format),
                settings.native_shading_filter,
                settings.light_tints.aerial,
                settings.light_tints.shadow,
                settings.light_tints.sunlight,
            ));
            let atmosphere_debug = match std::env::var("FRONTIER_ATMOSPHERE_DEBUG").as_deref() {
                Ok("air") => 1,
                Ok("visibility") => 2,
                Ok("no-air") => 3,
                _ => 0,
            };
            metadata.pop();
            metadata.push_str(&format!(
                ",\"medium_ground_height_m\":{},\"atmosphere_debug_code\":{atmosphere_debug}}}",
                self.medium_ground_height
            ));
            std::fs::write(metadata_path, metadata)?;
        }
        let metadata_path = path.with_extension("capture.json");
        let mut metadata = std::fs::read_to_string(&metadata_path)?;
        metadata.pop();
        metadata.push_str(&format!(
            ",\"camera_submerged\":{},{}}}",
            self.camera_submerged.get(),
            self.vegetation_json()
        ));
        metadata.pop();
        metadata.push_str(&format!(
            ",\"naadf_gpu_stages\":{}}}",
            naadf::gpu_stages::json(self.naadf_gpu_stages.as_deref(), &self.device)
        ));
        let matrix = camera.matrix(camera.position, width as f32 / height as f32);
        let hits = if hit_copy.is_some() { r#""lattice_encode_hit_v1_le""# } else { "null" };
        let native = lattice.map_or_else(|| "null".to_owned(), |l| l.report());
        metadata.pop();
        metadata.push_str(&format!(
            r#","native_lattice":{native},"native_hits":{hits},"eye_relative_view_projection_columns":{:?},"water_time_s":{elapsed}}}"#,
            matrix.to_cols_array()
        ));
        if let Some(n) = &self.naadf {
            metadata.pop();
            metadata.push_str(&format!(",\"naadf\":{}}}", n.json()));
            if let Some(counters) = n
                .traversal_diagnostics(self)
                .map_err(std::io::Error::other)?
            {
                metadata.pop();
                metadata.push_str(&format!(",\"naadf_traversal_diagnostics\":{counters}}}"));
            }
        }
        if let Some(plane) = self.airframe_pose {
            metadata.pop();
            metadata.push_str(&format!(
                ",\"cockpit\":{{\"aircraft\":\"{}\",\"gear\":{},\"right_power\":{},\"throttle\":{},\"mixture\":{},\"ignition\":{},\"engine_running\":{},\"avionics\":{},\"flaps_degrees\":{}}}}}",
                plane.kind.name(),
                plane.gear,
                plane.right_power,
                plane.instruments.throttle,
                plane.mixture,
                plane.ignition,
                plane.engine_running,
                plane.avionics,
                plane.instruments.flaps_degrees,
            ));
        }
        if let Some(terrain) = self.earth.get() {
            terrain.annotate_report(&mut metadata)?;
        }
        std::fs::write(metadata_path, metadata)?;
        let mut png = png::Encoder::new(std::fs::File::create(path)?, width, height);
        png.set_color(png::ColorType::Rgba);
        png.set_depth(png::BitDepth::Eight);
        png.write_header()?.write_image_data(&pixels)?;
        eprintln!("captured {} ({}x{})", path.display(), width, height);
        Ok(())
    }
}
