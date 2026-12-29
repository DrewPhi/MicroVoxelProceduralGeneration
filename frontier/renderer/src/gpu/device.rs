//! Device setup, resources and surface attachments.
use super::*;

impl Gpu {
    pub(crate) fn earth_context(&self) -> earth::Context<'_> {
        earth::Context {
            device: &self.device,
            queue: &self.queue,
            scene_format: self.scene_format,
            sample_count: self.sample_count,
            visual_settings: self.visual_settings.as_ref(),
            weather_frame: self.weather_frame.as_deref(),
            weather_fraction: self.weather_fraction,
            water_time: self.water_time.get(),
            camera_submerged: self.camera_submerged.get(),
            mining_display: self.mining_display.as_ref(),
        }
    }

    pub(crate) async fn new(
        instance: &wgpu::Instance,
        surface: Option<&wgpu::Surface<'_>>,
        format: Option<wgpu::TextureFormat>,
        mesh: &mesh::Mesh,
        sample_count: u32,
        voxel_filter: bool,
        hdr_scene: bool,
    ) -> Result<Self> {
        let adapter = instance
            .request_adapter(&wgpu::RequestAdapterOptions {
                power_preference: wgpu::PowerPreference::HighPerformance,
                compatible_surface: surface,
                force_fallback_adapter: false,
            })
            .await
            .ok_or("no compatible GPU adapter (try Vulkan software ICD for headless capture)")?;
        eprintln!("adapter: {:?}", adapter.get_info());
        let output_format = format.unwrap_or_else(|| {
            surface
                .map(|s| {
                    s.get_capabilities(&adapter)
                        .formats
                        .into_iter()
                        .find(|f| f.is_srgb())
                        .unwrap_or(wgpu::TextureFormat::Bgra8UnormSrgb)
                })
                .unwrap_or(wgpu::TextureFormat::Rgba8UnormSrgb)
        });
        let format = if hdr_scene && output_format != wgpu::TextureFormat::Rgba32Float {
            wgpu::TextureFormat::Rgba16Float
        } else {
            output_format
        };
        let indirect_features = if adaptive_gpu::coarse_batch::requested() {
            adaptive_gpu::coarse_batch::features()
        } else {
            wgpu::Features::empty()
        };
        let shell_features = if std::env::var_os("FRONTIER_CURVED_FLIGHT").is_some() {
            let required = wgpu::Features::SHADER_F64 | wgpu::Features::SHADER_INT64;
            if !adapter.features().contains(required) {
                return Err("Curved flight requires GPU float64 and int64 shader support".into());
            }
            required
        } else {
            wgpu::Features::empty()
        };
        let (device, queue) = adapter
            .request_device(
                &wgpu::DeviceDescriptor {
                    label: Some("Frontier device"),
                    required_features: adapter.features()
                        & (wgpu::Features::TIMESTAMP_QUERY
                            | wgpu::Features::TIMESTAMP_QUERY_INSIDE_ENCODERS
                            | wgpu::Features::TIMESTAMP_QUERY_INSIDE_PASSES
                            | shell_features | indirect_features),
                    required_limits: wgpu::Limits {
                        max_buffer_size: adapter.limits().max_buffer_size,
                        max_storage_buffer_binding_size: adapter
                            .limits()
                            .max_storage_buffer_binding_size,
                        ..wgpu::Limits::default()
                    },
                    memory_hints: wgpu::MemoryHints::MemoryUsage,
                },
                None,
            )
            .await?;
        let vertex_bytes = mesh.vertices.len() as u64 * std::mem::size_of::<mesh::Vertex>() as u64;
        let index_bytes = mesh.indices.len() as u64 * std::mem::size_of::<u32>() as u64;
        let limit = device.limits().max_buffer_size;
        if vertex_bytes > limit || index_bytes > limit {
            return Err(format!("scene exceeds GPU buffer budget: vertices={vertex_bytes} bytes, indices={index_bytes} bytes; per-buffer device limit={limit} bytes. Reduce source relief or native fixture extent.").into());
        }
        let uniform = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("camera relative matrix"),
            size: NATIVE_CAMERA_BYTES,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("camera layout"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::VERTEX_FRAGMENT | wgpu::ShaderStages::COMPUTE,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            }],
        });
        let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("camera"),
            layout: &layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: uniform.as_entire_binding(),
            }],
        });
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("native voxel"),
            source: wgpu::ShaderSource::Wgsl(crate::voxel_shader(SHADER)),
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("native voxel"),
            bind_group_layouts: &[&layout],
            push_constant_ranges: &[],
        });
        let attributes = wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32x3, 2 => Float32x3];
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("native voxel"),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs_main"),
                compilation_options: Default::default(),
                buffers: &[wgpu::VertexBufferLayout {
                    array_stride: std::mem::size_of::<mesh::Vertex>() as u64,
                    step_mode: wgpu::VertexStepMode::Vertex,
                    attributes: &attributes,
                }],
            },
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs_main"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format,
                    blend: None,
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            primitive: wgpu::PrimitiveState {
                cull_mode: Some(wgpu::Face::Back),
                ..Default::default()
            },
            depth_stencil: Some(wgpu::DepthStencilState {
                format: wgpu::TextureFormat::Depth32Float,
                depth_write_enabled: true,
                depth_compare: wgpu::CompareFunction::Less,
                stencil: Default::default(),
                bias: Default::default(),
            }),
            multisample: wgpu::MultisampleState {
                count: sample_count,
                ..Default::default()
            },
            multiview: None,
            cache: None,
        });
        let appearance_layout = terrain::TerrainGpu::appearance_layout(&device);
        let hybrid_pipeline_layout =
            device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("hybrid appearance"),
                bind_group_layouts: &[&layout, &appearance_layout],
                push_constant_ranges: &[],
            });
        let hybrid_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("native voxel"),
            layout: Some(&hybrid_pipeline_layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs_main"),
                compilation_options: Default::default(),
                buffers: &[wgpu::VertexBufferLayout {
                    array_stride: std::mem::size_of::<mesh::Vertex>() as u64,
                    step_mode: wgpu::VertexStepMode::Vertex,
                    attributes: &attributes,
                }],
            },
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs_hybrid"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format,
                    blend: None,
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            primitive: wgpu::PrimitiveState {
                cull_mode: Some(wgpu::Face::Back),
                ..Default::default()
            },
            depth_stencil: Some(wgpu::DepthStencilState {
                format: wgpu::TextureFormat::Depth32Float,
                depth_write_enabled: true,
                depth_compare: wgpu::CompareFunction::Less,
                stencil: Default::default(),
                bias: Default::default(),
            }),
            multisample: wgpu::MultisampleState {
                count: sample_count,
                ..Default::default()
            },
            multiview: None,
            cache: None,
        });
        let vertices = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("fixture vertices"),
            contents: bytemuck::cast_slice(&mesh.vertices),
            usage: wgpu::BufferUsages::VERTEX,
        });
        let indices = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("fixture indices"),
            contents: bytemuck::cast_slice(&mesh.indices),
            usage: wgpu::BufferUsages::INDEX,
        });
        let naadf_gpu_stages = naadf::gpu_stages::Profiler::new(&device, &queue);
        Ok(Self {
            can_record_surface: surface.is_some_and(|s| s.get_capabilities(&adapter).usages.contains(wgpu::TextureUsages::COPY_SRC)),
            naadf_gpu_stages,
            naadf_pipelines: Default::default(),
            visual_settings: None,
            regional_appearance: false,
            alpine_appearance: false,
            terrain_shadow_appearance: false,
            terrain_amplitude: 1000.,
            device,
            queue,
            pipeline,
            native_layout: layout,
            hybrid_pipeline,
            hybrid: None,
            pages: None,
            adaptive: None,
            rolling: None,
            earth: Default::default(),
            formation_mesh: Default::default(),
            airframe: None,
            airframe_pose: None,
            fragments: None,
            airborne_water: None,
            frigate_display: None,
            mining_display: None,
            weather_frame: None,
            weather_fraction: 0.,
            rolling_probe_depth: std::cell::Cell::new(None),
            vegetation: None,
            exact_vegetation: None,
            vegetation_stream: None,
            vegetation_background_paused: false,
            naadf: None,
            naadf_serial: 0,
            naadf_raster_restored: true,
            vegetation_stats: Default::default(),
            vegetation_inspection: Vec::new(),
            vegetation_caster_roots: Vec::new(),
            vegetation_revision: 0,
            vegetation_samples: sample_count,
            vegetation_indirect_supported: adapter
                .get_downlevel_capabilities()
                .flags
                .contains(wgpu::DownlevelFlags::INDIRECT_EXECUTION),
            summary_contention: None,
            summary_contention_startup_ms: 0.,
            draw_encode_cpu_ms: std::cell::Cell::new(0.),
            last_draw_encode_cpu_ms: std::cell::Cell::new(0.),
            draw_encode_calls: std::cell::Cell::new(0),
            summary_contention_dispatches: std::cell::Cell::new(0),
            volume_owner: false,
            brick: None,
            brick_skip_mode: 0,
            brick_cache_metrics: Default::default(),
            surface_probe: None,
            uniform,
            bind_group,
            vertices,
            indices,
            index_count: mesh.indices.len() as u32,
            origin: DVec3::new(
                mesh.origin.x as f64,
                mesh.origin.y as f64,
                mesh.origin.z as f64,
            ) * voxel_size(),
            format: output_format,
            scene_format: format,
            medium_ground_height: 0.,
            ground_field: Default::default(),
            camera_submerged: Default::default(),
            water_time: Default::default(),
            sample_count,
            voxel_filter,
            terrain: None,
            adapter_info: format!("{:?}", adapter.get_info()),
        })
    }
    pub(crate) fn install_bricks(
        &mut self,
        snapshot: &brick_ray::BrickSnapshot,
        skip_mode: u32,
    ) -> Result<()> {
        self.brick = Some(brick_ray::BrickRayGpu::new(
            &self.device,
            snapshot,
            self.scene_format,
            self.sample_count,
        )?);
        self.brick_skip_mode = skip_mode;
        let metrics = &mut self.brick_cache_metrics;
        metrics.latest_build_ms = snapshot.directional_build_ms;
        metrics.latest_gpu_bytes = snapshot.directional_bytes();
        metrics.latest_scratch_bytes = snapshot.directional_scratch_bytes;
        metrics.peak_scratch_bytes = metrics
            .peak_scratch_bytes
            .max(snapshot.directional_scratch_bytes);
        if !snapshot.directional_bounds.is_empty() {
            metrics.builds += 1;
            metrics.total_build_ms += snapshot.directional_build_ms;
            metrics.uploaded_bytes += snapshot.directional_bytes() as u64;
        }
        self.origin = DVec3::new(
            snapshot.origin.x as f64,
            snapshot.origin.y as f64,
            snapshot.origin.z as f64,
        ) * voxel_size();
        Ok(())
    }
    /// Opt-in contention experiment. Startup checks exact parity; frames only
    /// enqueue resident compute and never wait for or consume its output.
    pub(crate) fn init_summary_contention(&mut self, world: &World) -> Result<()> {
        if std::env::var_os("FRONTIER_GPU_SUMMARY_CONTENTION").is_none_or(|v| v != "1") {
            return Ok(());
        }
        let started = Instant::now();
        let pages = (0..gpu_summary_probe::MAX_PAGES)
            .map(|i| gpu_summary_probe::CanonicalPage::sample(world, [i as i64 * 128, -512]))
            .collect::<std::result::Result<Vec<_>, _>>()?;
        let expected = pages
            .iter()
            .map(|p| p.cpu_patch_counts(16))
            .collect::<std::result::Result<Vec<_>, _>>()?
            .into_iter()
            .flatten()
            .collect::<Vec<_>>();
        let mut probe = gpu_summary_probe::GpuSummaryProbe::new(&self.device, pages.len())?;
        probe.upload(&self.queue, &pages)?;
        let (actual, _) = probe.run_blocking(&self.device, &self.queue)?;
        if actual != expected {
            return Err("GPU contention probe canonical parity failed".into());
        }
        self.summary_contention_startup_ms = started.elapsed().as_secs_f64() * 1000.;
        self.summary_contention = Some(probe);
        Ok(())
    }
    pub(crate) fn init_hybrid(&mut self, prepared: hybrid_gpu::Prepared) -> Result<()> {
        let terrain = terrain::TerrainGpu::new_with_samples(
            &self.device,
            self.scene_format,
            &prepared.terrain.data,
            self.sample_count,
        );
        terrain.set_voxel_filter(self.voxel_filter);
        let mut terrain = terrain;
        terrain.set_volume_owner(self.volume_owner);
        self.terrain = Some(terrain);
        let center = prepared.native.center;
        let revision = prepared.native.revision;
        let mut hybrid = hybrid_gpu::HybridGpu::new();
        hybrid.stage(prepared)?;
        while !hybrid.upload(
            &self.device,
            &self.queue,
            &self.native_layout,
            self.terrain.as_mut().unwrap(),
            center,
            revision,
        ) {
            self.queue.submit(std::iter::empty());
            self.device.poll(wgpu::Maintain::Wait);
        }
        self.hybrid = Some(hybrid);
        Ok(())
    }
    pub(crate) fn init_pages(&mut self, cover: &page_terrain::Cover) {
        let mut pages =
            page_terrain::PageGpu::new(&self.device, self.scene_format, self.sample_count);
        pages.upload(&self.queue, cover);
        self.pages = Some(pages);
    }
    pub(crate) fn replace_mesh(&mut self, mesh: &mesh::Mesh) {
        self.vertices = self
            .device
            .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("edited vertices"),
                contents: bytemuck::cast_slice(&mesh.vertices),
                usage: wgpu::BufferUsages::VERTEX,
            });
        self.indices = self
            .device
            .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("edited indices"),
                contents: bytemuck::cast_slice(&mesh.indices),
                usage: wgpu::BufferUsages::INDEX,
            });
        self.index_count = mesh.indices.len() as u32;
        self.origin = DVec3::new(
            mesh.origin.x as f64,
            mesh.origin.y as f64,
            mesh.origin.z as f64,
        ) * voxel_size();
    }
    pub(crate) fn texture(&self, width: u32, height: u32, depth: bool) -> wgpu::Texture {
        self.device.create_texture(&wgpu::TextureDescriptor {
            label: Some(if depth { "depth" } else { "capture" }),
            size: wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: if depth { self.sample_count } else { 1 },
            dimension: wgpu::TextureDimension::D2,
            format: if depth {
                wgpu::TextureFormat::Depth32Float
            } else {
                self.format
            },
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                | if depth {
                    wgpu::TextureUsages::TEXTURE_BINDING
                } else {
                    wgpu::TextureUsages::empty()
                }
                | if depth && self.sample_count > 1 {
                    wgpu::TextureUsages::empty()
                } else {
                    wgpu::TextureUsages::COPY_SRC
                },
            view_formats: &[],
        })
    }
    pub(crate) fn multisample_texture(&self, width: u32, height: u32) -> Option<wgpu::Texture> {
        if self.sample_count == 1 {
            return None;
        }
        Some(self.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("MSAA coverage"),
            size: wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: self.sample_count,
            dimension: wgpu::TextureDimension::D2,
            format: self.format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            view_formats: &[],
        }))
    }
}
