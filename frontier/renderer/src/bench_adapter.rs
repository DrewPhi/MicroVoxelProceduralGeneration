//! Headless `voxel-bench` adapter wrapping Frontier's real wgpu renderer.
//!
//! Uses `Gpu::new` with `Rgba32Float`, `MSAA=1`, `atmosphere=false`, `vsync=false`
//! so every benchmark frame is graded directly against the independent CPU DDA
//! oracle in `voxel-bench`.

use super::{mesh, Camera, Gpu};
use frontier_world::{FbmParams, FbmRecipe, Material, World};
use glam::DVec3;
use std::time::Instant;
use voxel_bench::{
    AdapterInfo, BenchError, CameraPose, CapturedFrame, EditOp, FrameOutput, FrameRequest,
    LoadStats, VoxelBenchTarget, WorldRecipe, WorldSpec,
};

pub struct FrontierBenchTarget {
    instance: wgpu::Instance,
    gpu: Option<Gpu>,
    adapter_info: AdapterInfo,
    world: Option<World>,
    recipe_bounds: ([i64; 3], [usize; 3]),
    revision: u64,
    cached_size: (u32, u32),
    color_tex: Option<wgpu::Texture>,
    depth_tex: Option<wgpu::Texture>,
    color_view: Option<wgpu::TextureView>,
    depth_view: Option<wgpu::TextureView>,
}

impl FrontierBenchTarget {
    pub fn new() -> Result<Self, BenchError> {
        let instance = wgpu::Instance::default();
        let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            compatible_surface: None,
            force_fallback_adapter: false,
        }))
        .ok_or_else(|| BenchError::new("no compatible GPU adapter found for headless bench"))?;
        let info = adapter.get_info();
        let adapter_info = AdapterInfo {
            renderer_name: "frontier-native-mesh".to_owned(),
            adapter_name: info.name,
            backend: format!("{:?}", info.backend),
            driver: format!("{} {}", info.driver, info.driver_info).trim().to_owned(),
            device_type: format!("{:?}", info.device_type),
            vsync: false,
            render_scale_is_one: true,
            msaa_samples: 1,
            atmosphere_enabled: false,
            disk_cache_enabled: false,
        };
        Ok(Self {
            instance,
            gpu: None,
            adapter_info,
            world: None,
            recipe_bounds: ([-128, -32, -128], [256, 224, 256]),
            revision: 0,
            cached_size: (0, 0),
            color_tex: None,
            depth_tex: None,
            color_view: None,
            depth_view: None,
        })
    }

    fn build_mesh(world: &World, min_cell: [i64; 3], size_cells: [usize; 3]) -> mesh::Mesh {
        let min = frontier_world::Cell {
            x: min_cell[0],
            y: min_cell[1],
            z: min_cell[2],
        };
        mesh::extract_conforming(|cell| world.material(cell), min, size_cells)
    }

    fn ensure_targets(&mut self, width: u32, height: u32) {
        if self.cached_size == (width, height) && self.color_tex.is_some() && self.depth_tex.is_some()
        {
            return;
        }
        let gpu = self.gpu.as_ref().expect("gpu initialized in load_world");
        let color = gpu.texture(width, height, false);
        let depth = gpu.texture(width, height, true);
        self.color_view = Some(color.create_view(&Default::default()));
        self.depth_view = Some(depth.create_view(&Default::default()));
        self.color_tex = Some(color);
        self.depth_tex = Some(depth);
        self.cached_size = (width, height);
    }

    fn camera_from_pose(pose: &CameraPose) -> Camera {
        let mut cam = Camera::fixture();
        cam.position = DVec3::from_array(pose.eye);
        let dir = (DVec3::from_array(pose.target) - cam.position).normalize();
        cam.yaw = dir.x.atan2(dir.z) as f32;
        cam.pitch = dir.y.asin() as f32;
        cam.roll = 0.0;
        cam.fov_y = pose.fov_y_deg as f32;
        cam.far = pose.far_m as f32;
        let forward = dir;
        let right = forward.cross(DVec3::Y).normalize();
        let up = right.cross(forward);
        cam.exact = Some(super::ExactCamera {
            forward,
            right,
            up,
            fov_y_radians: pose.fov_y_deg.to_radians(),
            near: pose.near_m,
            far: pose.far_m,
        });
        cam
    }
}

impl VoxelBenchTarget for FrontierBenchTarget {
    fn adapter_info(&self) -> AdapterInfo {
        self.adapter_info.clone()
    }

    fn load_world(&mut self, spec: &WorldSpec) -> Result<LoadStats, BenchError> {
        let start = Instant::now();
        let (world, min_cell, size_cells) = match &spec.recipe {
            WorldRecipe::Fixture {
                min_cell,
                size_cells,
            } => (World::new(spec.seed), *min_cell, *size_cells),
            WorldRecipe::LegacyTerrain {
                scale_m,
                amplitude_m,
                octaves,
                roughness,
            } => {
                let w = World::fbm(
                    spec.seed,
                    FbmParams {
                        recipe: FbmRecipe::Legacy,
                        horizontal_scale: *scale_m,
                        amplitude: *amplitude_m,
                        octaves: *octaves,
                        roughness: *roughness,
                        ..FbmParams::default()
                    },
                )
                .map_err(|e| BenchError::new(format!("legacy world error: {e:?}")))?;
                (w, [-128, 1400, -128], [256, 256, 256])
            }
            WorldRecipe::RegionalTerrain {
                scale_m,
                amplitude_m,
                octaves,
                roughness,
            } => {
                let w = World::fbm(
                    spec.seed,
                    FbmParams {
                        recipe: FbmRecipe::Regional,
                        horizontal_scale: *scale_m,
                        amplitude: *amplitude_m,
                        octaves: *octaves,
                        roughness: *roughness,
                        ..FbmParams::default()
                    },
                )
                .map_err(|e| BenchError::new(format!("regional world error: {e:?}")))?;
                (w, [-128, 0, -128], [256, 256, 256])
            }
        };

        let extracted = Self::build_mesh(&world, min_cell, size_cells);
        match &mut self.gpu {
            Some(gpu) => {
                gpu.replace_mesh(&extracted);
            }
            None => {
                let gpu = pollster::block_on(Gpu::new(
                    &self.instance,
                    None,
                    Some(wgpu::TextureFormat::Rgba32Float),
                    &extracted,
                    1,
                    false,
                    true,
                ))
                .map_err(|e| BenchError::new(format!("gpu init failed: {e}")))?;
                self.gpu = Some(gpu);
            }
        }
        self.world = Some(world);
        self.recipe_bounds = (min_cell, size_cells);
        self.revision = 0;

        Ok(LoadStats {
            self_reported_ready_ms: Some(start.elapsed().as_secs_f64() * 1000.0),
            rss_bytes: None,
            vram_bytes: None,
        })
    }

    fn apply_edit(&mut self, revision: u64, ops: &[EditOp]) -> Result<(), BenchError> {
        let world = self
            .world
            .as_mut()
            .ok_or_else(|| BenchError::new("apply_edit called before load_world"))?;
        for op in ops {
            op.apply_to_world(world);
        }
        let (min_cell, size_cells) = self.recipe_bounds;
        let extracted = Self::build_mesh(world, min_cell, size_cells);
        let gpu = self
            .gpu
            .as_mut()
            .ok_or_else(|| BenchError::new("gpu missing during apply_edit"))?;
        gpu.replace_mesh(&extracted);
        self.revision = revision;
        Ok(())
    }

    fn render_frame(&mut self, req: &FrameRequest) -> Result<FrameOutput, BenchError> {
        self.ensure_targets(req.width, req.height);
        let gpu = self
            .gpu
            .as_ref()
            .ok_or_else(|| BenchError::new("render_frame called before load_world"))?;
        let color_tex = self.color_tex.as_ref().unwrap();
        let depth_tex = self.depth_tex.as_ref().unwrap();
        let color_view = self.color_view.as_ref().unwrap();
        let depth_view = self.depth_view.as_ref().unwrap();
        let camera = Self::camera_from_pose(&req.pose);

        let encode_start = Instant::now();
        let mut encoder = gpu.device.create_command_encoder(&Default::default());
        gpu.draw(
            &mut encoder,
            color_view,
            None,
            depth_view,
            &camera,
            req.width,
            req.height,
            None,
            None,
        );
        let cpu_encode_ms = encode_start.elapsed().as_secs_f64() * 1000.0;

        if !req.capture {
            gpu.queue.submit(Some(encoder.finish()));
            gpu.device.poll(wgpu::Maintain::Wait);
            return Ok(FrameOutput {
                epoch: req.epoch,
                revision_rendered: self.revision,
                coverage_ready: true,
                gpu_ms: None,
                cpu_encode_ms: Some(cpu_encode_ms),
                rss_bytes: None,
                vram_bytes: None,
                captured: None,
            });
        }

        // Capture unclipped linear RGB (Rgba32Float = 16 B/px) + depth (R32Float = 4 B/px).
        let color_row = (req.width * 16 + 255) & !255;
        let depth_row = (req.width * 4 + 255) & !255;
        let color_buf = gpu.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("bench color readback"),
            size: color_row as u64 * req.height as u64,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let depth_buf = gpu.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("bench depth readback"),
            size: depth_row as u64 * req.height as u64,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        encoder.copy_texture_to_buffer(
            wgpu::TexelCopyTextureInfo {
                texture: color_tex,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            wgpu::TexelCopyBufferInfo {
                buffer: &color_buf,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(color_row),
                    rows_per_image: Some(req.height),
                },
            },
            wgpu::Extent3d {
                width: req.width,
                height: req.height,
                depth_or_array_layers: 1,
            },
        );
        encoder.copy_texture_to_buffer(
            wgpu::TexelCopyTextureInfo {
                texture: depth_tex,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::DepthOnly,
            },
            wgpu::TexelCopyBufferInfo {
                buffer: &depth_buf,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(depth_row),
                    rows_per_image: Some(req.height),
                },
            },
            wgpu::Extent3d {
                width: req.width,
                height: req.height,
                depth_or_array_layers: 1,
            },
        );
        gpu.queue.submit(Some(encoder.finish()));

        let (ctx, crx) = std::sync::mpsc::channel();
        color_buf.slice(..).map_async(wgpu::MapMode::Read, move |r| {
            let _ = ctx.send(r);
        });
        let (dtx, drx) = std::sync::mpsc::channel();
        depth_buf.slice(..).map_async(wgpu::MapMode::Read, move |r| {
            let _ = dtx.send(r);
        });
        gpu.device.poll(wgpu::Maintain::Wait);
        crx.recv()
            .map_err(|e| BenchError::new(format!("color readback recv: {e}")))?
            .map_err(|e| BenchError::new(format!("color map failed: {e}")))?;
        drx.recv()
            .map_err(|e| BenchError::new(format!("depth readback recv: {e}")))?
            .map_err(|e| BenchError::new(format!("depth map failed: {e}")))?;

        let n = (req.width as usize) * (req.height as usize);
        let mut linear_rgb = Vec::with_capacity(n * 3);
        let cmap = color_buf.slice(..).get_mapped_range();
        for scan in cmap.chunks_exact(color_row as usize) {
            let floats: &[f32] = bytemuck::cast_slice(&scan[..(req.width as usize * 16)]);
            for px in floats.chunks_exact(4) {
                linear_rgb.push(px[0]);
                linear_rgb.push(px[1]);
                linear_rgb.push(px[2]);
            }
        }
        drop(cmap);
        color_buf.unmap();

        let mut depth_ndc = Vec::with_capacity(n);
        let dmap = depth_buf.slice(..).get_mapped_range();
        for scan in dmap.chunks_exact(depth_row as usize) {
            let floats: &[f32] = bytemuck::cast_slice(&scan[..(req.width as usize * 4)]);
            depth_ndc.extend_from_slice(floats);
        }
        drop(dmap);
        depth_buf.unmap();

        let _ = Material::Air;

        Ok(FrameOutput {
            epoch: req.epoch,
            revision_rendered: self.revision,
            coverage_ready: true,
            gpu_ms: None,
            cpu_encode_ms: Some(cpu_encode_ms),
            rss_bytes: None,
            vram_bytes: None,
            captured: Some(CapturedFrame {
                width: req.width,
                height: req.height,
                linear_rgb,
                depth_ndc,
            }),
        })
    }
}
