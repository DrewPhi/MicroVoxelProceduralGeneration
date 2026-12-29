//! Greenfield native fixture and experimental moving FBM surface viewer.
mod desktop;
mod adaptive_geometry;
mod adaptive_gpu;
mod adaptive_stream;
mod adaptive_view;
mod aircraft;
mod save_file;
mod shared_world;
mod control_trace;
mod aircraft_damage;
mod aircraft_model;
mod aircraft_shadow;
mod airflow_preview;
mod appearance_hierarchy;
mod appearance_map;
mod appearance_method;
mod appearance_visibility;
mod atmosphere;
pub mod brick_ray;
mod build_memory;
mod celestial;
mod cloud_shape;
mod frame_record;
mod cold_source_cache;
pub mod column_mesh;
mod derived_disk_cache;
mod derived_disk_writeback;
mod destruction;
mod destruction_gpu;
mod impact_support;
mod development_resources;
mod discrete_water_live;
mod flight_audio;
mod flight_feedback;
mod exact_vegetation;
mod module_flora;
mod flight_instruments;
mod foreground_depth;
mod formation_mesh;
mod formation_shadow;
pub mod gpu_ordered_profiles;
mod gpu_probe;
pub mod gpu_summary_probe;
mod grid_checkpoint;
mod ground_cover;
mod hybrid;
mod hybrid_gpu;
mod integrated_profiles;
mod live_water;
mod lod_curve;
pub mod mesh;
mod mining;
mod mining_gpu;
mod falling_body;
mod model_preview;
mod moving_water_live;
mod water_voxels;
mod spillway;
mod voxel_waves;
mod ocean;
pub use ocean::{Field as OceanField, Ocean};
mod collision_cache;
mod rowboat;
mod frigate;
mod ocean_launch;
mod boarding;
mod shore;
mod water_voxel_gpu;
mod naadf;
mod native_fbm;
mod native_stream;
mod options;
mod page_terrain;
pub mod physical_pressure_gpu;
mod playability;
mod physics;
mod medium;
mod pickaxe;
mod pickaxe_demo;
mod play_water;
mod player_edit;
mod procedural_water_live;
mod rolling_terrain;
mod native_lattice;
mod highlands;
#[cfg(any(test,feature="worktree-shaders"))]
mod unified;
mod highlands_play;
mod highland_edits;
mod rolling_walk;
mod flyover;
mod rolling_woodland_shadow;
mod settings;
mod settings_ui;
#[cfg(test)]
mod source_cache_probe;
mod source_page_cache;
mod spatial_appearance;
mod streaming_haze;
mod surface_compare;
mod terrain;
mod terrain_horizon;
mod terrain_light;
mod vegetation;
mod vegetation_generation_lab;
mod vegetation_gpu;
pub mod vegetation_lab;
mod vegetation_mesher;
mod vegetation_scene;
mod viewer_visual;
pub mod volume;
mod walking;
mod weather_panel;
mod woodland_impostor;
mod woodland_volume;
mod world_weather;

use frontier_world::{voxel_size, Cell, Material, World};
use glam::{DVec3, Mat4, Vec2, Vec3};
use std::{
    collections::HashSet,
    error::Error,
    path::{Path, PathBuf},
    sync::Arc,
    time::Instant,
};
use wgpu::util::DeviceExt;
use winit::{
    application::ApplicationHandler,
    event::{DeviceEvent, ElementState, MouseButton, WindowEvent},
    event_loop::{ActiveEventLoop, EventLoop},
    keyboard::{KeyCode, PhysicalKey},
    window::{CursorGrabMode, Window, WindowId},
};

pub const SEED: u64 = 7;
const WIDTH: u32 = 1280;
const HEIGHT: u32 = 720;
const SHADER: &str = include_str!("voxel.wgsl");
const NATIVE_CAMERA_BYTES: u64 = 112;
/// Specialize the shared cell/meter conversions once per shader module.
fn voxel_shader<'a>(source: impl Into<std::borrow::Cow<'a, str>>) -> std::borrow::Cow<'a, str> {
    let source = terrain_light::specialize_shader(source.into());
    if !source.contains("NATIVE_VOXEL_METERS") && !source.contains("VOXELS_PER_METER") {
        return source;
    }
    let meters = voxel_size() as f32;
    let cells = meters.recip();
    let detail_m = vegetation::ground_detail::DETAIL_VOXEL_M;
    format!("const NATIVE_VOXEL_METERS: f32 = {meters:e};\nconst VOXELS_PER_METER: f32 = {cells:e};\nconst GROUND_DETAIL_VOXEL_METERS: f32 = {detail_m:e};\n{source}").into()
}

type Result<T> = std::result::Result<T, Box<dyn Error>>;
/// Renderer shader/filter contract; independent of canonical source appearance.
const ADAPTIVE_RENDER_APPEARANCE_VERSION: u32 = 2;

fn renderer_appearance_json(world: &World, adaptive: bool) -> String {
    if !adaptive {
        return "\"render_appearance_version\":1".into();
    }
    let mode = adaptive_geometry::appearance_mode(world);
    let version = if world.vegetation_enabled() && ground_cover::enabled() {
        7
    } else if appearance_method::debug_view() != 0 {
        5
    } else if adaptive_geometry::near_profile_shared()
        || appearance_method::near_blend() != 0
        || appearance_map::effective_filter_radius(16) > 0
        || appearance_method::map_anisotropy() > 1
    {
        6
    } else if appearance_method::voxel_grain().is_some() {
        4
    } else if appearance_method::for_world(world) == appearance_method::Method::Baseline {
        ADAPTIVE_RENDER_APPEARANCE_VERSION
    } else {
        3
    };
    let mut result=format!(
        "\"render_appearance_version\":{version},\"adaptive_appearance\":{{\"spatial_profiles\":{},\"profile_probe_cells\":{},\"profile_footprint\":\"{}\",\"near_detail\":{},\"method\":\"{}\",\"map_intervals\":{},\"visibility_grid\":{},\"visibility_spatial\":{},\"voxel_grain_amplitude\":{},\"debug_view\":{},\"near_profile_shared\":{},\"near_blend\":{},\"map_prefilter_radius_cells\":{},\"map_anisotropy_taps\":{},\"map_prefilter_mode\":{:?},\"map_filter_soft_surfaces\":{}}}",
        mode.spatial_profiles,
        mode.probe_cells,
        if mode.half_footprint { "half" } else { "full" },
        adaptive_stream::near_detail_setting(world),
        appearance_method::for_world(world).name(),
        appearance_map::map_intervals(),
        appearance_visibility::grid_side(),
        appearance_visibility::spatial_enabled(),
        appearance_method::voxel_grain().unwrap_or(0.055),
        appearance_method::debug_view(),
        adaptive_geometry::near_profile_shared(),
        appearance_method::near_blend(),
        appearance_map::effective_filter_radius(16),
        appearance_method::map_anisotropy(),
        match appearance_map::map_prefilter() {appearance_map::MapPrefilter::Off=>"off",appearance_map::MapPrefilter::NativeBox{..}=>"native-box",appearance_map::MapPrefilter::Footprint=>"footprint"},
        appearance_method::map_filter_soft_surfaces(),
    );
    result.push_str(&format!(
        ",\"ground_cover\":{},\"post_aa_strength\":{}",
        ground_cover::stats_json(),
        atmosphere::post_aa_strength()
    ));
    result
}

/// CPU command encoding only; GPU execution is measured separately.
struct EncodeTimer<'a>(&'a std::cell::Cell<f64>, &'a std::cell::Cell<f64>, Instant);
impl Drop for EncodeTimer<'_> {
    fn drop(&mut self) {
        let ms = self.2.elapsed().as_secs_f64() * 1000.;
        self.0.set(self.0.get() + ms);
        self.1.set(ms);
    }
}

/// Pair the preceding presented frame's CPU draw work with its frame interval.
/// Captures can invoke Gpu::draw independently, so retain a value in the viewer
/// rather than reading the GPU's last duration when the next interval arrives.
struct DrawEncodeFrames {
    pending_ms: Option<f64>,
    encode: frontier_runtime::FrameStats,
    frame: frontier_runtime::FrameStats,
}
impl DrawEncodeFrames {
    fn new() -> Self {
        Self {
            pending_ms: None,
            encode: frontier_runtime::FrameStats::new(10000),
            frame: frontier_runtime::FrameStats::new(10000),
        }
    }
    fn record_interval(&mut self, measured: bool, frame_ms: f64) {
        if let Some(encode_ms) = self.pending_ms.take() {
            if measured
                && frame_ms.is_finite()
                && frame_ms >= 0.
                && encode_ms.is_finite()
                && encode_ms >= 0.
            {
                self.encode.record(encode_ms);
                self.frame.record(frame_ms);
            }
        }
    }
    fn json(&self) -> String {
        let encode = self.encode.summary();
        let frame = self.frame.summary();
        let number = |x: Option<f64>| x.map_or("null".into(), |v| v.to_string());
        format!(
            "{{\"samples\":{},\"accepted_frames\":{},\"p50_ms\":{},\"p95_ms\":{},\"p99_ms\":{},\"includes_warmup_capture\":false,\"scope\":\"Gpu::draw wall time: queue writes, optional summary dispatch encoding, render pass begin/end, bundle replay or direct draw encoding; excludes adaptive.prepare, command finish/submit, present, atmosphere and UI\",\"sample_policy\":\"preceding presented draw paired with the next accepted frame interval after route start and warmup; bounded rolling 10000 samples\",\"matched_frame_interval\":{{\"samples\":{},\"accepted_frames\":{},\"p50_ms\":{},\"p95_ms\":{},\"p99_ms\":{}}},\"gpu_samples_paired\":false,\"gpu_scope\":\"gpu_render_pass is a separately counted asynchronous terrain-pass subset; not whole-frame GPU time\"}}",
            encode.sample_count, encode.accepted_frames,
            number(encode.p50_ms), number(encode.p95_ms), number(encode.p99_ms),
            frame.sample_count, frame.accepted_frames,
            number(frame.p50_ms), number(frame.p95_ms), number(frame.p99_ms),
        )
    }
}

#[derive(Clone, Copy, PartialEq)]
struct Camera {
    position: DVec3,
    yaw: f32,
    pitch: f32,
    roll: f32,
    far: f32,
    fov_y: f32,
}
impl Camera {
    fn fixture() -> Self {
        let position = DVec3::new(11., 9., -15.);
        let direction = (DVec3::new(-1., 3., 1.) - position).normalize();
        Self {
            position,
            far: 20000.,
            fov_y: 60.,
            yaw: direction.x.atan2(direction.z) as f32,
            pitch: direction.y.asin() as f32,
            roll: 0.,
        }
    }
    /// Headless comparisons must apply the requested eye before planning coverage.
    fn set_explicit_pose(&mut self, eye: Option<[f64; 3]>, target: Option<[f64; 3]>) {
        if let (Some(eye), Some(target)) = (eye, target) {
            self.position = DVec3::from_array(eye);
            let direction = (DVec3::from_array(target) - self.position).normalize();
            self.yaw = direction.x.atan2(direction.z) as f32;
            self.pitch = direction.y.asin() as f32;
        }
    }
    fn direction(&self) -> Vec3 {
        Vec3::new(
            self.yaw.sin() * self.pitch.cos(),
            self.pitch.sin(),
            self.yaw.cos() * self.pitch.cos(),
        )
    }
    fn matrix(&self, origin: DVec3, aspect: f32) -> Mat4 {
        let eye = (self.position - origin).as_vec3();
        Mat4::perspective_rh(self.fov_y.to_radians(), aspect, 0.025, self.far)
            * Mat4::look_to_rh(eye, self.direction(), self.view_up())
    }
    fn pointer_ray(&self, pointer: Vec2, aspect: f32) -> Vec3 {
        let forward = self.direction();
        let right = forward.cross(self.view_up()).normalize();
        let up = right.cross(forward);
        let ndc = pointer * Vec2::new(2., -2.) + Vec2::new(-1., 1.);
        let half_height = (self.fov_y.to_radians() * 0.5).tan();
        (forward + half_height * (right * ndc.x * aspect + up * ndc.y)).normalize()
    }

    fn view_up(&self) -> Vec3 {
        // Derive the zero-roll frame from heading even with the nose vertical.
        let (sin_yaw, cos_yaw) = self.yaw.sin_cos();
        let (sin_pitch, cos_pitch) = self.pitch.sin_cos();
        let level_up = Vec3::new(-sin_yaw * sin_pitch, cos_pitch, -cos_yaw * sin_pitch);
        glam::Quat::from_axis_angle(self.direction().normalize(), self.roll) * level_up
    }
}

fn brick_skip_mode(renderer: &str) -> u32 {
    match renderer {
        "brick-skip" => 1,
        "brick-directional" => 2,
        _ => 0,
    }
}

#[derive(Default)]
struct BrickCacheMetrics {
    builds: u64,
    latest_build_ms: f64,
    total_build_ms: f64,
    latest_gpu_bytes: usize,
    uploaded_bytes: u64,
    latest_scratch_bytes: usize,
    peak_scratch_bytes: usize,
}

struct Gpu {
    can_record_surface: bool,
    airframe: Option<aircraft_model::Model>,
    airframe_pose: Option<aircraft::Presentation>,
    fragments: Option<destruction_gpu::Display>,
    airborne_water: Option<water_voxel_gpu::Display>,
    frigate_display: Option<frigate::Display>,
    mining_display: Option<mining_gpu::Display>,
    weather_frame: Option<Arc<world_weather::Frame>>,
    weather_fraction: f32,
    visual_settings: Option<settings::VisualSettings>,
    regional_appearance: bool,
    alpine_appearance: bool,
    terrain_shadow_appearance: bool,
    terrain_amplitude: f32,
    device: wgpu::Device,
    queue: wgpu::Queue,
    pipeline: wgpu::RenderPipeline,
    native_layout: wgpu::BindGroupLayout,
    hybrid_pipeline: wgpu::RenderPipeline,
    hybrid: Option<hybrid_gpu::HybridGpu>,
    pages: Option<page_terrain::PageGpu>,
    adaptive: Option<adaptive_gpu::AdaptiveGpu>,
    rolling: Option<rolling_terrain::RollingTerrain>,
    highlands: Option<highlands::Highlands>,
    formation_mesh: formation_mesh::FormationMesh,
    rolling_probe_depth: std::cell::Cell<Option<f32>>,
    vegetation: Option<vegetation_gpu::VegetationGpu>,
    exact_vegetation: Option<exact_vegetation::ExactVegetation>,
    vegetation_stream: Option<vegetation::VegetationStream>,
    vegetation_background_paused: bool,
    naadf: Option<naadf::Experiment>,
    naadf_gpu_stages: Option<std::sync::Arc<naadf::gpu_stages::Profiler>>,
    naadf_pipelines: naadf::PipelineCache,
    naadf_serial: u64,
    naadf_raster_restored: bool,
    vegetation_stats: vegetation::VegetationStats,
    vegetation_inspection: Vec<vegetation::ShadowInspection>,
    vegetation_caster_roots: Vec<[i64; 3]>,
    vegetation_revision: u64,
    vegetation_samples: u32,
    vegetation_indirect_supported: bool,
    summary_contention: Option<gpu_summary_probe::GpuSummaryProbe>,
    summary_contention_startup_ms: f64,
    draw_encode_cpu_ms: std::cell::Cell<f64>,
    last_draw_encode_cpu_ms: std::cell::Cell<f64>,
    draw_encode_calls: std::cell::Cell<u64>,
    summary_contention_dispatches: std::cell::Cell<u64>,
    volume_owner: bool,
    brick: Option<brick_ray::BrickRayGpu>,
    brick_skip_mode: u32,
    brick_cache_metrics: BrickCacheMetrics,
    surface_probe: Option<surface_compare::SurfaceCompareGpu>,
    uniform: wgpu::Buffer,
    bind_group: wgpu::BindGroup,
    vertices: wgpu::Buffer,
    indices: wgpu::Buffer,
    index_count: u32,
    origin: DVec3,
    format: wgpu::TextureFormat,
    /// Linear scene target; output/UI/capture retain `format`.
    scene_format: wgpu::TextureFormat,
    medium_ground_height: f32,
    ground_field: std::cell::RefCell<terrain_light::GroundField>,
    camera_submerged: std::cell::Cell<bool>,
    water_time: std::cell::Cell<f32>,
    sample_count: u32,
    voxel_filter: bool,
    terrain: Option<terrain::TerrainGpu>,
    adapter_info: String,
}
impl Gpu {
    async fn new(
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
            highlands: None,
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
    fn install_bricks(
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
    fn init_summary_contention(&mut self, world: &World) -> Result<()> {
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
    fn init_hybrid(&mut self, prepared: hybrid_gpu::Prepared) -> Result<()> {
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
    fn init_pages(&mut self, cover: &page_terrain::Cover) {
        let mut pages =
            page_terrain::PageGpu::new(&self.device, self.scene_format, self.sample_count);
        pages.upload(&self.queue, cover);
        self.pages = Some(pages);
    }
    fn replace_mesh(&mut self, mesh: &mesh::Mesh) {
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
    fn texture(&self, width: u32, height: u32, depth: bool) -> wgpu::Texture {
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
    fn multisample_texture(&self, width: u32, height: u32) -> Option<wgpu::Texture> {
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
    fn set_aircraft_pose(
        &mut self,
        world: &World,
        aircraft: Option<&aircraft::Aircraft>,
        parked: Option<&(aircraft::Aircraft, Camera)>,
        camera: Camera,
    ) {
        self.airframe_pose = aircraft
            .map(|plane| plane.presentation(camera))
            .or_else(|| {
                parked.map(|(plane, pose)| aircraft::Presentation {
                    engine_running: false,
                    ..plane.presentation(*pose)
                })
            });
        if let Some(pose) = self.airframe_pose {
            if self
                .airframe
                .as_ref()
                .is_none_or(|model| model.samples != self.sample_count || model.kind != pose.kind)
            {
                self.airframe = Some(aircraft_model::Model::new_for(
                    &self.device,
                    self.scene_format,
                    self.sample_count,
                    pose.kind,
                ));
            }
        }
        if let (Some(model), Some(pose)) = (&mut self.airframe, self.airframe_pose) {
            if let Some(plane) = aircraft.or_else(|| parked.map(|(plane, _)| plane)) {
                model.set_structure(&self.device, plane.attached());
            }
            model.update_airflow(
                &self.device,
                &self.queue,
                aircraft.and_then(aircraft::Aircraft::airflow),
            );
            let controls = self.rolling.as_ref().and_then(|r| r.lattice.as_ref())
                .and_then(|lattice| lattice.controls_for_chart(world));
            model.update_chart(world, &self.queue, pose.pose.position, controls);
        }
    }

    fn update_fragments(&mut self, bodies: &[destruction::Fragment], camera: Camera) {
        // Compile the debris pipeline when the aircraft first appears so a
        // driver's first-use compilation does not land on the impact frame.
        if (!bodies.is_empty() || self.airframe_pose.is_some())
            && self
                .fragments
                .as_ref()
                .is_none_or(|display| display.samples != self.sample_count)
        {
            self.fragments = Some(destruction_gpu::Display::new(
                &self.device,
                self.scene_format,
                self.sample_count,
            ));
        }
        if let Some(display) = &mut self.fragments {
            display.update(&self.device, &self.queue, bodies, camera);
        }
    }
    fn update_airborne_water(&mut self, cells: &[Cell], camera: Camera) {
        self.update_water_geometry(cells, &[], &[], camera);
    }

    fn update_water_geometry(&mut self, cells: &[Cell], optics: &[u8], runs: &[spillway::WaterRun], camera: Camera) {
        if (!cells.is_empty() || !runs.is_empty()) && self.airborne_water.as_ref().is_none_or(|display| display.samples != self.sample_count) {
            self.airborne_water = Some(water_voxel_gpu::Display::new(&self.device, self.scene_format, self.sample_count));
        }
        if let Some(display) = &mut self.airborne_water {
            display.update(&self.device, &self.queue, cells, optics, runs, camera);
        }
    }

    fn update_mining(&mut self, mining: Option<&mining::Mining>, camera: Camera, aspect: f32, active: bool, now: Instant) {
        self.update_scene_models(mining, None, camera, aspect, active, now);
    }

    fn update_scene_models(&mut self, mining: Option<&mining::Mining>, vessel: Option<&mining::Mining>, camera: Camera, aspect: f32, active: bool, now: Instant) {
        let Some(mining) = mining.filter(|mining| mining.has_models(active) || vessel.is_some()) else {
            // The compositor restores the cached standing-only depth after
            // the last detached caster disappears from the scene.
            if let Some(display)=&mut self.mining_display { display.clear(); }
            return;
        };
        if mining.has_creatures()
            && self.highlands.as_mut().is_some_and(|terrain|terrain.enable_moving_shadows(&self.device)) {
            // Rebind even if a held tool already allocated the body display
            // before an animal spawned or was restored from a checkpoint.
            self.mining_display = None;
        }
        let receiver = self.rolling.as_ref().map(|rolling| &rolling.woodland_shadow().receiver)
            .or_else(||self.highlands.as_ref().map(|terrain| &terrain.moving.receiver));
        if self.mining_display.as_ref().is_none_or(|display| display.samples != self.sample_count) {
            self.mining_display = Some(mining_gpu::Display::new(&self.device, self.scene_format, self.sample_count, receiver));
        }
        self.mining_display.as_mut().unwrap().update(&self.device, &self.queue, mining, vessel, camera, aspect, active, now, receiver);
    }

    fn draw(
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
        let local_volume = self.highlands.as_ref().is_some_and(|t| t.local_volume());
        if let Some(terrain) = &self.highlands {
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
            terrain.encode(self, encoder, *camera, [width,height], begin, stages)
                .expect("Highlands visibility");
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
        if self.highlands.is_some() || self.rolling.is_some() {
            if let Some(terrain) = &self.highlands {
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
    fn prepare_ground_light(&self, world: &World, camera: Camera) {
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

    fn observe_water_camera(
        &self, camera: &Camera, world: &World, water: Option<&play_water::Interactions>, elapsed: f32,
    ) {
        let cell = Cell::from_meters(camera.position.to_array());
        self.camera_submerged.set(water.map_or_else(
            || world.contains_water(cell),
            |w| w.voxels.contains(cell) || medium::Water { world, surface: Some(&w.motion) }.wet(cell),
        ));
        self.water_time.set(elapsed);
    }

    fn capture_viewport(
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

    fn capture(
        &self,
        world: &World,
        camera: &Camera,
        path: &Path,
        width: u32,
        height: u32,
    ) -> Result<()> {
        self.capture_frame(world, camera, path, width, height, true)
    }

    fn capture_frame(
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
    fn capture_with_post(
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
        let terrain_renderer = if self.highlands.is_some() {
            "highlands"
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
        if let Some(terrain) = &self.highlands {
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

const ARENA_MIN: Cell = Cell {
    x: -128,
    y: -32,
    z: -128,
};
const ARENA_SIZE: [usize; 3] = [256, 224, 256];
fn fixture_mesh(world: &World) -> mesh::Mesh {
    mesh::extract(|p| world.material(p), ARENA_MIN, ARENA_SIZE)
}
fn inside_arena(cell: Cell) -> bool {
    (ARENA_MIN.x..ARENA_MIN.x + ARENA_SIZE[0] as i64).contains(&cell.x)
        && (ARENA_MIN.y..ARENA_MIN.y + ARENA_SIZE[1] as i64).contains(&cell.y)
        && (ARENA_MIN.z..ARENA_MIN.z + ARENA_SIZE[2] as i64).contains(&cell.z)
}
const EDIT_REACH: f64 = 8.;

/// Picking always queries the canonical source. A pending rebuild permits no second edit.
fn edit_target(
    world: &World,
    origin: [f64; 3],
    direction: [f64; 3],
    place: bool,
    pending: bool,
) -> Option<(Cell, f64)> {
    edit_target_in(world, origin, direction, place, pending, |cell| {
        if let Some(base) = world.topology_base_cells() {
            world.volume_owned(cell) && (base - 80..base + 160).contains(&cell.y)
        } else {
            inside_arena(cell)
        }
    })
}
/// The canonical hit and its placement neighbor must both belong to the
/// supported native renderer. A procedural far surface alone grants no edits.
fn edit_target_in(
    world: &World,
    origin: [f64; 3],
    direction: [f64; 3],
    place: bool,
    pending: bool,
    owns: impl Fn(Cell) -> bool,
) -> Option<(Cell, f64)> {
    if pending {
        return None;
    }
    let hit = frontier_world::raycast(world, origin, direction, EDIT_REACH)?;
    if !owns(hit.cell) {
        return None;
    }
    if place && hit.material == Material::Water && play_water::in_channel(world, hit.cell) {
        // Build from a real bed or bank through one continuous surveyed wet
        // run. Each click advances a supported wall by one native cell.
        let mut entered = false;
        let bed = frontier_world::raycast_cells(origin, direction, EDIT_REACH, |c| {
            let material = world.material(c);
            if !entered && material == Material::Air {
                return None;
            }
            entered = true;
            if material == Material::Water && owns(c) && play_water::in_channel(world, c) {
                None
            } else {
                Some(material)
            }
        });
        let bed = bed.filter(|h| h.material.is_blocking() && owns(h.cell))?;
        let c = player_edit::neighbor(bed)?;
        return (owns(c) && play_water::in_channel(world, c) && world.contains_water(c))
            .then_some((c, bed.distance));
    }
    let cell = if place { player_edit::neighbor(hit)? } else { hit.cell };
    // A tied DDA crossing skips the cells touched only at an edge. The
    // chosen face neighbour can therefore already have a different owner.
    (owns(cell) && (!place || world.material(cell) == Material::Air))
        .then_some((cell, hit.distance))
}

struct PendingEdit {
    receiver: std::sync::mpsc::Receiver<(
        mesh::Mesh,
        u64,
        std::time::Duration,
        Option<brick_ray::BrickSnapshot>,
    )>,
    started: Instant,
    staged_world: Option<World>,
    detached: Vec<frontier_world::tree_felling::DetachedVoxelBody>,
}
impl PendingEdit {
    fn start_volume(snapshot: World) -> Self {
        let revision = snapshot.revision();
        let (sender, receiver) = std::sync::mpsc::channel();
        let started = Instant::now();
        let staged_world = Some(snapshot.clone());
        std::thread::spawn(move || match volume::build(&snapshot) {
            Ok(mesh) => {
                let _ = sender.send((mesh, revision, started.elapsed(), None));
            }
            Err(error) => eprintln!("volume edit build failed: {error}"),
        });
        Self {
            receiver,
            started,
            staged_world,
            detached: Vec::new(),
        }
    }
    #[cfg(test)]
    fn start(snapshot: World, min: Cell, size: [usize; 3]) -> Self {
        Self::start_backend(snapshot, min, size, false, false)
    }
    fn start_backend(
        snapshot: World,
        min: Cell,
        size: [usize; 3],
        ray: bool,
        directional: bool,
    ) -> Self {
        let revision = snapshot.revision();
        let (sender, receiver) = std::sync::mpsc::channel();
        let started = Instant::now();
        let staged_world = Some(snapshot.clone());
        std::thread::spawn(move || {
            let mesh = mesh::extract(|p| snapshot.material(p), min, size);
            let bricks = ray.then(|| {
                let mut bricks =
                    brick_ray::BrickSnapshot::build(|p| snapshot.material(p), min, size);
                if directional {
                    bricks.build_directional_bounds();
                }
                bricks
            });
            let _ = sender.send((mesh, revision, started.elapsed(), bricks));
        });
        Self {
            receiver,
            started,
            staged_world,
            detached: Vec::new(),
        }
    }
}

/// Deterministic edit transaction: save every original canonical material,
/// including existing player overrides, before placing a 16³-cell stone cube.
fn edit_test_addition(world: &World) -> (World, Vec<(Cell, Material)>) {
    let bottom = world.topology_base_cells().map_or(84, |base| base + 36);
    let mut snapshot = world.clone();
    let mut original = Vec::with_capacity(16 * 16 * 16);
    for z in -32..-16 {
        for y in bottom..bottom + 16 {
            for x in 64..80 {
                let cell = Cell { x, y, z };
                original.push((cell, world.material(cell)));
                snapshot.set(cell, Material::Stone);
            }
        }
    }
    (snapshot, original)
}
fn edit_test_restore(world: &World, original: &[(Cell, Material)]) -> World {
    let mut snapshot = world.clone();
    for &(cell, material) in original {
        snapshot.set(cell, material);
    }
    snapshot
}
struct EditTest {
    /// 0 waiting to add, 1 addition queued/published, 2 restoration queued,
    /// 3 restoration published. Publication, rather than request, starts delay.
    phase: u8,
    next_seconds: f64,
    original: Vec<(Cell, Material)>,
}
impl Default for EditTest {
    fn default() -> Self {
        Self {
            phase: 0,
            next_seconds: 2.,
            original: Vec::new(),
        }
    }
}

mod project_host;

struct Viewer {
    project: Option<project_host::Host>,
    rolling_terrain: bool,
    aircraft: Option<aircraft::Aircraft>,
    parked_aircraft: Option<(aircraft::Aircraft, Camera)>,
    flight_aircraft: aircraft_model::ModelKind,
    flight_wind: Vec3,
    airborne_radar: bool,
    world_weather: Option<world_weather::Session>,
    weather_clock: world_weather::Clock,
    flight_audio: flight_audio::Audio,
    destruction: destruction::Scene,
    live_water: Option<discrete_water_live::WaterDriver>,
    play_water: Option<play_water::Interactions>,
    player_edit: player_edit::PlayerEdit,
    mining: Option<mining::Mining>,
    voyage: Option<frigate::Trial>,
    rowing: Option<(rowboat::Boat, mining::Mining)>,
    skipping: Option<falling_body::skip_trial::Trial>,
    #[cfg(feature = "skip-camera-replay")]
    skip_eyes: Vec<DVec3>,
    queued_player_action: Option<(frontier_world::edit::EditTransaction, Instant, Camera)>,
    visual_settings: settings::VisualSettings,
    torch_check_revision: Option<u64>,
    settings_ui: Option<settings_ui::SettingsUi>,
    atmosphere: Option<atmosphere::Atmosphere>,
    visual_menu_enabled: bool,
    visual_started: Instant,
    display_frame_ms: f64,
    throughput: development_resources::ThroughputGovernor,
    resource_checked: Instant,
    resource_available_mib: Option<usize>,
    resource_process_mib: Option<f64>,
    resource_pressure: bool,
    visual_build_mib: usize,
    visual_disk_cache: Option<PathBuf>,
    visual_disk_mib: usize,

    adaptive_view: Option<adaptive_view::AdaptiveView>,
    adaptive_route_quality: adaptive_view::RouteQualityStats,
    adaptive_route_started: bool,
    adaptive_wait_quality: bool,
    last_preparation_present: Option<Instant>,
    benchmark_input_lock: bool,
    control_trace: Option<control_trace::Trace>,
    fixed_replay: bool,
    pick_replay: bool,
    record_frames: Option<PathBuf>,
    benchmark_flight: bool,
    route_frame_origin: u64,
    renderer: String,
    surface_layout: String,
    brick_initial: Option<brick_ray::BrickSnapshot>,
    gpu_probe: Option<gpu_probe::GpuProbe>,
    pending_teleport: Option<(u64, Camera, Instant)>,
    teleport_destinations: std::collections::VecDeque<[f64; 2]>,
    next_teleport_seconds: f64,
    teleport_count: u64,
    teleport_last_ms: f64,
    teleport_start_jobs: u64,
    teleport_start_upload: u64,
    teleport_records: Vec<String>,
    edit_test: Option<EditTest>,
    edit_published_count: u64,
    edit_build_ms: f64,
    edit_input_to_publish_ms: f64,
    edit_records: Vec<String>,

    mesh: Option<mesh::Mesh>,
    window: Option<Arc<Window>>,
    surface: Option<wgpu::Surface<'static>>,
    gpu: Option<Gpu>,
    config: Option<wgpu::SurfaceConfiguration>,
    depth: Option<wgpu::Texture>,
    multisample: Option<wgpu::Texture>,
    camera: Camera,
    walking: walking::WalkingCamera,
    mine_slot: Option<walking::save::Slot>,
    throw_started: Option<Instant>,
    frame_trace: playability::FrameTrace,
    shadow_trace: playability::ShadowTrace,
    keys: HashSet<KeyCode>,
    wildlife_lens: mining::WildlifeLens,
    grabbed: bool,
    cockpit_cursor: bool,
    pointer: Option<winit::dpi::PhysicalPosition<f64>>,
    minimized: bool,
    last_frame: Instant,
    scene_time: physics::SceneTime,
    scene_cost: [f64; 8],
    peak_scene_cost: [f64; 8],
    measure_scene: bool,
    input_wait: playability::InputWait,
    presentation: physics::Presentation,
    fps_start: Instant,
    frames: u32,
    capture_number: u32,
    error: Option<String>,
    width: u32,
    height: u32,
    frame_limit: Option<u64>,
    seconds: Option<f64>,
    total_frames: u64,
    stats: frontier_runtime::FrameStats,
    draw_encode_frames: DrawEncodeFrames,
    world: World,
    pending_edit: Option<PendingEdit>,
    terrain_data: Option<terrain::TerrainUpdate>,
    hybrid_initial: Option<hybrid_gpu::Prepared>,
    page_initial: Option<page_terrain::Cover>,
    page_stream: Option<page_terrain::Stream>,
    page_pending: Option<page_terrain::Cover>,
    page_spacing: u32,
    fbm: bool,
    hybrid: bool,
    hybrid_stream: Option<hybrid_gpu::Stream>,
    sample_count: u32,
    voxel_filter: bool,
    initial_camera: Camera,
    route: frontier_runtime::routes::Route,
    uncapped: bool,
    warmup: u64,
    route_step: f64,
    route_speed: f64,
    route_realtime: bool,
    route_started: Instant,
    terrain_streamer: Option<terrain::TerrainStreamer>,
    terrain_static: bool,
    terrain_uploads: u64,
    terrain_upload_bytes: u64,
    terrain_upload_ms: f64,
    terrain_prepare_ms: f64,
    terrain_center_lag_max_m: f64,
    terrain_center_lag_end_m: f64,
}
impl Viewer {
    fn set_walking(&mut self, walking: bool) {
        self.throw_started = None;
        self.visual_settings.walking = walking;
        self.walking.reset();
        if let Some(ui) = &mut self.settings_ui {
            ui.set_walking(walking);
        }
    }
    fn leave_aircraft(&mut self) -> bool {
        let Some((pose, walker)) = self
            .aircraft
            .as_mut()
            .and_then(|p| p.step_out(&self.world, self.camera))
        else {
            return false;
        };
        self.parked_aircraft = self.aircraft.take().map(|p| (p, pose));
        self.camera = walker;
        self.set_walking(true);
        self.close_cockpit_cursor();
        true
    }
    fn use_aircraft(&mut self) {
        if self.aircraft.is_some() {
            self.leave_aircraft();
        } else if let Some((plane, pose)) = &self.parked_aircraft {
            if plane.can_board_here(&self.world, *pose, self.camera.position) {
                let (plane, pose) = self.parked_aircraft.take().unwrap();
                self.camera = pose;
                self.aircraft = Some(plane);
                self.set_walking(false);
            }
        } else {
            let mut pose = self.camera;
            let mut plane =
                aircraft::Aircraft::enter_as(&self.world, &mut pose, self.flight_aircraft);
            plane.enable_damage();
            plane.set_wind(self.flight_wind);
            plane.radar.equipped = self.airborne_radar;
            if !self.visual_settings.walking || plane.on_ground() {
                self.camera = pose;
                self.aircraft = Some(plane);
                self.set_walking(false);
            }
        }
    }
    fn display_camera(&self) -> Camera {
        // Only the displayed eye moves. The stone, simulation interest and
        // water queries retain their live follow camera in this diagnostic.
        #[cfg(feature = "skip-camera-replay")]
        if let Some(&position) = self.skip_eyes.get(self.total_frames as usize) {
            return Camera { position, ..self.camera };
        }
        self.aircraft
            .as_ref()
            .map_or_else(|| self.wildlife_lens.view(self.camera), |plane| plane.display_camera(self.camera))
    }
    fn begin_teleport(&mut self, destination: [f64; 2]) -> Result<()> {
        self.player_edit.cancel();
        let Some(stream) = &mut self.hybrid_stream else {
            return Ok(());
        };
        self.teleport_start_jobs = stream.native.metrics().jobs;
        self.teleport_start_upload = self
            .gpu
            .as_ref()
            .and_then(|g| g.hybrid.as_ref())
            .map_or(0, |g| g.upload_bytes);
        let id = stream.request_teleport(destination)?;
        let mut target = self.camera.clone();
        target.position = DVec3::new(
            destination[0],
            self.world.height_m(destination[0], destination[1]) + 1.7,
            destination[1],
        );
        self.pending_teleport = Some((id, target, Instant::now()));
        self.route = frontier_runtime::routes::Route::Stationary;
        self.keys.clear();
        if let Some(window) = &self.window {
            window.set_title("Frontier — preparing teleport destination");
        }
        Ok(())
    }
    fn poll_terrain(&mut self) {
        if let (Some(view), Some(gpu)) = (&mut self.adaptive_view, &mut self.gpu) {
            let (width, height) = self
                .atmosphere
                .as_ref()
                .map_or((self.width, self.height), |a| a.dimensions());
            if let Err(error) = view.poll(gpu, self.camera, width, height) {
                self.error = Some(error);
            }
            return;
        }
        if let Some(stream) = &mut self.hybrid_stream {
            if let Err(error) = stream.poll(
                [self.camera.position.x, self.camera.position.z],
                !self.terrain_static,
            ) {
                self.error = Some(error);
                return;
            }
            let desired = stream.native.desired_center();
            // Native desired_revision is a camera/cover transaction epoch, not
            // a change to canonical source content.
            let native_epoch = stream.native.desired_revision();
            let source_revision = self.world.revision();
            let mut pages_ready = true;
            if let Some(pages) = &mut self.page_stream {
                pages.request(desired, source_revision, native_epoch);
                if self.page_pending.as_ref().is_some_and(|c| {
                    !c.matches(desired, source_revision, native_epoch, self.page_spacing)
                }) {
                    self.page_pending = None;
                }
                if let Some(cover) = pages.poll() {
                    self.page_pending = Some(cover);
                }
                pages_ready = self.page_pending.as_ref().is_some_and(|c| {
                    c.matches(desired, source_revision, native_epoch, self.page_spacing)
                }) || self
                    .gpu
                    .as_ref()
                    .and_then(|g| g.pages.as_ref())
                    .is_some_and(|p| {
                        p.center == page_terrain::snapped_center(desired, self.page_spacing)
                            && p.source_revision == source_revision
                    });
            }
            if let Some(gpu) = &mut self.gpu {
                if let (Some(hybrid), Some(terrain)) = (&mut gpu.hybrid, &mut gpu.terrain) {
                    if !hybrid.has_pending() {
                        if let Some(ready) = stream.ready.take() {
                            if ready.native.center == stream.native.desired_center() {
                                if let Err(error) = hybrid.stage(ready) {
                                    self.error = Some(error);
                                    return;
                                }
                            } else {
                                stream.discard(ready);
                            }
                        }
                    }
                    if pages_ready
                        && hybrid.upload(
                            &gpu.device,
                            &gpu.queue,
                            &gpu.native_layout,
                            terrain,
                            stream.native.desired_center(),
                            stream.native.desired_revision(),
                        )
                    {
                        if let Some(cover) = self.page_pending.take() {
                            if let Some(pages) = &mut gpu.pages {
                                pages.upload(&gpu.queue, &cover);
                            }
                        }
                        stream.published(hybrid.center());
                    }
                    // Edits can invalidate derived pages without creating a new
                    // native camera transaction. Do not strand that refresh:
                    // its existing native owner is already coherent and current.
                    if self.page_pending.as_ref().is_some_and(|cover| {
                        cover.can_publish(
                            source_revision,
                            self.page_spacing,
                            (hybrid.center(), hybrid.revision()),
                            (desired, native_epoch),
                        )
                    }) {
                        if let (Some(cover), Some(pages)) =
                            (self.page_pending.take(), &mut gpu.pages)
                        {
                            pages.upload(&gpu.queue, &cover);
                        }
                    }
                }
            }
            if self
                .pending_teleport
                .as_ref()
                .is_some_and(|(id, _, _)| stream.teleport_ready(*id))
            {
                let (id, camera, started) = self.pending_teleport.take().unwrap();
                self.camera = camera;
                stream.finish_teleport(id);
                self.teleport_count += 1;
                self.teleport_last_ms = started.elapsed().as_secs_f64() * 1000.;
                let jobs = stream.native.metrics().jobs - self.teleport_start_jobs;
                let upload = self
                    .gpu
                    .as_ref()
                    .and_then(|g| g.hybrid.as_ref())
                    .map_or(0, |g| g.upload_bytes)
                    - self.teleport_start_upload;
                self.teleport_records.push(format!(
                    "{{\"readiness_ms\":{},\"native_jobs\":{},\"native_upload_bytes\":{}}}",
                    self.teleport_last_ms, jobs, upload
                ));
                self.next_teleport_seconds = self.route_started.elapsed().as_secs_f64() + 2.;
                eprintln!(
                    "teleport {} ready in {:.1}ms at {:?}",
                    id, self.teleport_last_ms, self.camera.position
                );
                if let Some(window) = &self.window {
                    window.set_title("Frontier — destination ready");
                }
            }
            return;
        }
        let Some(streamer) = &mut self.terrain_streamer else {
            return;
        };
        if !self.terrain_static {
            streamer.request([self.camera.position.x, self.camera.position.z]);
        }
        if let Some(update) = streamer.poll() {
            if let Some(gpu) = &mut self.gpu {
                if let Some(terrain) = &mut gpu.terrain {
                    let started = Instant::now();
                    let upload_bytes = terrain.upload(&gpu.queue, &update);
                    self.terrain_upload_ms += started.elapsed().as_secs_f64() * 1000.;
                    self.terrain_uploads += 1;
                    self.terrain_upload_bytes += upload_bytes;
                }
            }
        }
    }
    fn receive_structural_bodies(&mut self, bodies: Vec<frontier_world::tree_felling::DetachedVoxelBody>) {
        if !bodies.is_empty() {
            self.mining.get_or_insert_with(Default::default)
                .ingest_detached(bodies, Vec3::ZERO, self.world.seed());
        }
    }
    fn player_mouse(&mut self, button: MouseButton, state: ElementState) {
        if self.queued_player_action.is_some() {
            self.player_edit.message = "Action waiting for water step".into();
            return;
        }
        let Some(live) = &self.live_water else {
            return;
        };
        let native = self.gpu.as_ref().and_then(|gpu| gpu.naadf.as_ref());
        let transaction = match (button, state) {
            (MouseButton::Left, ElementState::Pressed) => {
                self.player_edit
                    .begin(&self.world, live.inventory(), self.camera, native);
                None
            }
            (MouseButton::Left, ElementState::Released) => {
                self.player_edit
                    .release(&self.world, live.inventory(), self.camera, native)
            }
            (MouseButton::Right, ElementState::Pressed) => self.player_edit.placement(
                &self.world,
                live.inventory(),
                self.camera,
                matches!(live, discrete_water_live::WaterDriver::Discrete(_)),
                native,
            ),
            _ => None,
        };
        if let Some(transaction) = transaction {
            if !self.transaction_visible(&transaction) {
                self.player_edit.message = "Terrain target changed or obstructed".into();
                return;
            }
            let Some(live) = &mut self.live_water else {
                return;
            };
            match live.apply_player_transaction(&mut self.world, &transaction, |c| {
                native.is_some_and(|n| n.owns_native_edit_cell(c))
            }) {
                Ok(bodies) => {
                    self.receive_structural_bodies(bodies);
                    self.player_edit.message = format!("Committed action {}", transaction.sequence)
                }
                Err("Water step pending; retry edit") => {
                    self.queued_player_action = Some((transaction, Instant::now(), self.camera));
                    self.player_edit.message = "Action queued for water step (up to 500 ms)".into();
                }
                Err(message) => self.player_edit.message = message.into(),
            }
        }
    }
    // Recheck the original face when a water step defers the commit.
    // Neither small camera motion nor a moving hull changes terrain revision.
    fn transaction_visible(&self, tx: &frontier_world::edit::EditTransaction) -> bool {
        let (eye, dir) = highlands::pick_ray(&self.world, self.camera);
        let Some(hit) = frontier_world::raycast_solid(
            &self.world, eye.to_array(), dir.as_dvec3().to_array(), self.player_edit.settings.reach_m,
        ) else { return false };
        let Some(&(first, _)) = tx.expected.first() else { return false };
        let place = tx.place.map(|_| first);
        let target = if place.is_some() { player_edit::neighbor(hit) } else { Some(hit.cell) };
        target == Some(first)
            && self.gpu.as_ref().and_then(|g| g.naadf.as_ref())
                .is_some_and(|n| n.owns_native_edit_cell(hit.cell))
            && !self.actors_block_edit(eye, dir, hit.distance, place)
    }
    fn retry_queued_player_action(&mut self) {
        let Some((transaction, queued, pose)) = self.queued_player_action.take() else {
            return;
        };
        let moved = pose.position.distance(self.camera.position) > 0.25
            || pose.direction().dot(self.camera.direction()) < 0.98;
        let valid = transaction.expected.iter().all(|&(c, _)| {
            player_edit::reachable(c, self.camera, self.player_edit.settings.reach_m)
        });
        if queued.elapsed().as_secs_f64() > 0.5
            || moved
            || !valid
            || !self.grabbed
            || self.pending_teleport.is_some()
            || !self.transaction_visible(&transaction)
        {
            self.player_edit.message = "Queued action expired or player moved; retry edit".into();
            return;
        }
        let Some(live) = &mut self.live_water else {
            return;
        };
        let native = self.gpu.as_ref().and_then(|g| g.naadf.as_ref());
        if live
            .static_world()
            .is_some_and(|source| !native.is_some_and(|n| n.ready_for_water_source(source)))
        {
            self.queued_player_action = Some((transaction, queued, pose));
            return;
        }
        match live.apply_player_transaction(&mut self.world, &transaction, |c| {
            native.is_some_and(|n| n.owns_native_edit_cell(c))
        }) {
            Ok(bodies) => {
                self.receive_structural_bodies(bodies);
                self.player_edit.message =
                    format!("Committed queued action {}", transaction.sequence)
            }
            Err("Water step pending; retry edit") => {
                self.queued_player_action = Some((transaction, queued, pose))
            }
            Err(message) => self.player_edit.message = message.into(),
        }
    }
    fn actors_block_edit(&self, eye: DVec3, dir: Vec3, distance: f64, place: Option<Cell>) -> bool {
        if place.is_some_and(|c| player_edit::intersects_body(
            c, self.visual_settings.walking.then_some(&self.walking), self.camera.position,
        )) || self.mining.as_ref().is_some_and(|m| m.blocks_edit(eye, dir, distance, place)) {
            return true;
        }
        let reach = shared_world::Reach::near(eye, self.rowing.as_ref(), self.parked_aircraft.as_ref());
        reach.blocked(eye, dir, distance) || place.is_some_and(|c| reach.overlaps(c))
    }
    fn pick_edit_target(&self, place: bool) -> Option<Cell> {
        let (eye, dir) = highlands::pick_ray(&self.world, self.camera);
        let origin = eye.to_array();
        let direction = dir.as_dvec3().to_array();
        let pending = self.pending_edit.is_some();
        let (cell, distance) = if self.world.is_highlands() || self.world.is_empty_source() {
            edit_target_in(&self.world, origin, direction, place, pending, |_| true)
        } else if let Some(rolling) = self.gpu.as_ref().and_then(|gpu| gpu.rolling.as_ref()) {
            edit_target_in(&self.world, origin, direction, place, pending, |cell| {
                rolling.owns_column(cell)
            })
        } else if self.live_water.is_some() {
            edit_target_in(&self.world, origin, direction, place, pending, |cell| {
                self.gpu
                    .as_ref()
                    .and_then(|gpu| gpu.naadf.as_ref())
                    .is_some_and(|native| native.owns_native_edit_cell(cell))
            })
        } else {
            edit_target(&self.world, origin, direction, place, pending)
        }?;
        (!self.actors_block_edit(eye, dir, distance, place.then_some(cell))).then_some(cell)
    }
    fn edit(&mut self, place: bool) {
        if self.rolling_terrain {
            if let Some(cell) = self.pick_edit_target(place) {
                if place && self.world.contains_water(cell) {
                    let Some(water) = &mut self.play_water else { return };
                    if let Err(error) = water.place_channel_stone(&mut self.world, cell) {
                        eprintln!("Wet placement rejected: {error}");
                        return;
                    }
                } else {
                    self.world.set(cell, if place { Material::Stone } else { Material::Air });
                }
                self.mining.get_or_insert_with(Default::default).terrain_changed(
                    &self.world, vec![cell], Vec3::ZERO);
            }
            return;
        }
        if self.live_water.is_none()
            && self.world.fbm_terrain().is_some()
            && self.world.topology_base_cells().is_none()
        {
            eprintln!(
                "FBM comparison scenes have edits disabled; use --scene fixture for exact editing"
            );
            return;
        }
        let Some(cell) = self.pick_edit_target(place) else {
            return;
        };
        if let Some(live) = &mut self.live_water {
            let bodies = live.edit_with_support(
                &mut self.world,
                cell,
                if place {
                    Material::Stone
                } else {
                    Material::Air
                },
            );
            self.receive_structural_bodies(bodies);
            return;
        }
        let mut snapshot = self.world.clone();
        snapshot.set(
            cell,
            if place {
                Material::Stone
            } else {
                Material::Air
            },
        );
        let bodies = snapshot.detach_unsupported_voxels(&[cell]);
        self.queue_edit(
            snapshot,
            if place { "place" } else { "remove" },
            Instant::now(),
        );
        self.pending_edit.as_mut().unwrap().detached = bodies;
    }
    fn queue_edit(&mut self, snapshot: World, label: &str, input: Instant) {
        let revision = snapshot.revision();
        let mut pending = if self.world.topology_base_cells().is_some() {
            PendingEdit::start_volume(snapshot)
        } else {
            PendingEdit::start_backend(
                snapshot,
                ARENA_MIN,
                ARENA_SIZE,
                self.renderer != "mesh",
                self.renderer == "brick-directional",
            )
        };
        pending.started = input;
        self.pending_edit = Some(pending);
        eprintln!("edit {label}: revision {revision} rebuilding; further edits wait");
    }
    fn drive_edit_test(&mut self) {
        if self.pending_edit.is_some() {
            return;
        }
        let Some(test) = &mut self.edit_test else {
            return;
        };
        if self.route_started.elapsed().as_secs_f64() < test.next_seconds {
            return;
        }
        let input = Instant::now();
        match test.phase {
            0 => {
                let (snapshot, original) = edit_test_addition(&self.world);
                test.original = original;
                test.phase = 1;
                test.next_seconds = f64::INFINITY;
                self.queue_edit(snapshot, "test add 1m cube", input);
            }
            1 => {
                let snapshot = edit_test_restore(&self.world, &test.original);
                test.phase = 2;
                test.next_seconds = f64::INFINITY;
                self.queue_edit(snapshot, "test restore original materials", input);
            }
            _ => {}
        }
    }
    fn poll_edit(&mut self) {
        let Some(pending) = &self.pending_edit else {
            return;
        };
        match pending.receiver.try_recv() {
            Ok((mesh, revision, build_time, bricks)) => {
                if revision
                    == pending
                        .staged_world
                        .as_ref()
                        .unwrap_or(&self.world)
                        .revision()
                {
                    if let Some(gpu) = &mut self.gpu {
                        if let Some(bricks) = &bricks {
                            if let Err(error) =
                                gpu.install_bricks(bricks, brick_skip_mode(&self.renderer))
                            {
                                self.error = Some(error.to_string());
                                return;
                            }
                        } else {
                            gpu.replace_mesh(&mesh);
                        }
                    }
                    if let Some(staged) = &pending.staged_world {
                        self.world = staged.clone();
                        if let Some(view) = &mut self.adaptive_view {
                            view.publish_volume_revision(&self.world);
                        }
                    }
                    self.edit_published_count += 1;
                    self.edit_build_ms = build_time.as_secs_f64() * 1000.;
                    self.edit_input_to_publish_ms = pending.started.elapsed().as_secs_f64() * 1000.;
                    self.edit_records.push(format!(
                        "{{\"revision\":{},\"build_ms\":{},\"input_to_publish_ms\":{}}}",
                        revision, self.edit_build_ms, self.edit_input_to_publish_ms
                    ));
                    if let Some(test) = &mut self.edit_test {
                        if test.phase == 1 && !test.next_seconds.is_finite() {
                            test.next_seconds = self.route_started.elapsed().as_secs_f64() + 2.;
                        } else if test.phase == 2 {
                            test.phase = 3;
                        }
                    }
                    eprintln!(
                        "published edit revision {}: build {:.3}s, input-to-publish {:.3}s",
                        revision,
                        build_time.as_secs_f64(),
                        pending.started.elapsed().as_secs_f64()
                    );
                    let bodies = std::mem::take(&mut self.pending_edit.as_mut().unwrap().detached);
                    self.receive_structural_bodies(bodies);
                } else {
                    eprintln!("discarded obsolete edit mesh revision {}", revision);
                }
                self.pending_edit = None;
            }
            Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                eprintln!("edit mesh worker disconnected");
                self.pending_edit = None;
            }
            Err(std::sync::mpsc::TryRecvError::Empty) => (),
        }
    }
    fn cockpit_pointer(&self) -> Option<Vec2> {
        let pointer = self.pointer.filter(|_| self.cockpit_cursor)?;
        let position = Vec2::new(
            pointer.x as f32 / self.width as f32,
            pointer.y as f32 / self.height as f32,
        );
        (position.cmpge(Vec2::ZERO).all() && position.cmplt(Vec2::ONE).all()).then_some(position)
    }

    fn cockpit_control(&self, pointer: Vec2) -> Option<aircraft_model::CockpitControl> {
        self.aircraft.as_ref()?.cockpit_control(
            self.camera,
            pointer,
            self.width as f32 / self.height as f32,
        )
    }

    fn close_cockpit_cursor(&mut self) {
        if std::mem::take(&mut self.cockpit_cursor) {
            self.grab(true);
        }
    }

    fn toggle_cockpit_cursor(&mut self) {
        if self.cockpit_cursor {
            self.close_cockpit_cursor();
        } else if self
            .aircraft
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

    fn can_mine(&self) -> bool {
        self.grabbed && self.mining.as_ref().is_some_and(|m| m.accepts_input)
            && self.aircraft.is_none() && self.rowing.as_ref().is_none_or(|(boat,_)| !boat.aboard()) && self.pending_teleport.is_none()
            && self.settings_ui.as_ref().is_none_or(|ui| !ui.owns_cursor())
    }

    fn grab(&mut self, grabbed: bool) {
        if !grabbed {
            if let Some(voyage) = &mut self.voyage { voyage.release(); }
            if let Some(m) = &mut self.mining { m.release_creature_keys(); }
        }
        self.pointer = None;
        if !grabbed {
            self.throw_started = None;
            self.player_edit.cancel();
            if let Some(mining) = self.mining.as_mut().filter(|_| !self.pick_replay) {
                mining.cancel();
            }
        }
        if let Some(plane) = &mut self.aircraft {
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
    fn resize(&mut self, width: u32, height: u32) {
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
    fn look_by(&mut self, delta: (f64, f64)) {
        if let Some(voyage) = &mut self.voyage {
            voyage.look(delta);
            return;
        }
        if let Some(plane) = &mut self.aircraft {
            plane.look(delta);
        } else {
            let gain = 0.002 / self.wildlife_lens.magnification();
            self.camera.yaw -= delta.0 as f32 * gain;
            self.camera.pitch =
                (self.camera.pitch - delta.1 as f32 * gain).clamp(-1.55, 1.55);
        }
    }

    fn play_key(&mut self, key: KeyCode, state: ElementState, repeat: bool) {
        if matches!(key, KeyCode::ArrowUp | KeyCode::ArrowDown | KeyCode::ArrowLeft
            | KeyCode::ArrowRight | KeyCode::PageUp | KeyCode::PageDown)
            && self.can_mine()
            && self.mining.as_mut().is_some_and(|m| m.creature_motor_key(key, state == ElementState::Pressed))
        {
            return;
        }
        if self.build_key(key, state, repeat) {
            return;
        }
        if self
            .mining
            .as_mut()
            .is_some_and(|m| m.rotor_key(key, state, repeat))
        {
            return;
        }
        if let Some(voyage) = &mut self.voyage {
            if !matches!(key, KeyCode::Escape | KeyCode::F12) {
                if self.grabbed || state == ElementState::Released {
                    voyage.key(key, state == ElementState::Pressed, repeat);
                }
                return;
            }
        }
        if physics::enabled() && key == KeyCode::KeyY && self.aircraft.is_none() {
            if !self.can_mine() {
                self.throw_started = None;
            } else if !repeat {
                match state {
                    ElementState::Pressed => self.throw_started = Some(self.input_now()),
                    ElementState::Released => {
                        if let Some(start) = self.throw_started.take() {
                            let charge = (self.input_now().saturating_duration_since(start).as_secs_f32() / 0.8).min(1.);
                            let reach = shared_world::Reach::near(self.camera.position, self.rowing.as_ref(), self.parked_aircraft.as_ref());
                            if !self.mining.as_mut().unwrap().throw_collected(&self.world, self.camera, charge, reach) {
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
                && self.mining.as_mut().is_some_and(|m| m.creature_order_at(
                    &self.world, self.wildlife_lens.view(self.camera), self.width as f32 / self.height.max(1) as f32, key,
                )) {
                return;
            }
            let seated = self.rowing.as_ref().is_some_and(|(boat,_)| boat.aboard());
            if key == KeyCode::KeyG && !repeat && self.can_mine() && mining::bombs_enabled() {
                self.mining.as_mut().unwrap().throw_or_detonate(&mut self.world, self.camera);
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
                if self.grabbed && !repeat && !seated && self.aircraft.is_none() {
                    if let Err(e) = self.visit_vehicle(key == KeyCode::F8) {
                        eprintln!("Cannot reach vehicle: {e}");
                    }
                }
                return;
            }
            if shared && self.aircraft.is_none() && key == KeyCode::KeyG {
                if self.grabbed && !repeat { self.stand_or_sit(); }
                return;
            }
            if shared && (key == KeyCode::F7 || (key == KeyCode::KeyV && self.aircraft.is_some())) {
                if self.grabbed && !repeat && !seated {
                    if self.aircraft.is_some() || self.parked_aircraft.is_some() {
                        self.use_aircraft();
                    } else {
                        eprintln!("No intact aircraft in this world");
                    }
                }
                return;
            }
            if self.rowing.is_some() && (key == KeyCode::KeyV || (key == KeyCode::KeyF && (!shared || seated))) {
                if self.grabbed && self.aircraft.is_none() && key == KeyCode::KeyV && !repeat {
                    self.change_seat();
                }
                return;
            }
            if key == KeyCode::F6 && !repeat && physics::enabled() {
                if shared { self.inspect_scene(); }
                if let Some(mining) = &mut self.mining {
                    mining.inspect_target(&self.world, self.camera);
                }
                return;
            }
            if physics::enabled() && self.aircraft.is_some() && self.rowing.is_none()
                && !repeat && matches!(key, KeyCode::F5 | KeyCode::F9)
            {
                if let Err(e) = self.flight_checkpoint(key == KeyCode::F9) {
                    eprintln!("Flight checkpoint failed: {e}");
                }
                return;
            }
            if physics::enabled() && self.aircraft.is_none() && self.rowing.is_none()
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
                if let Some((boat, models)) = &mut self.rowing {
                    let ashore = !boat.aboard();
                    boat.reset(models);
                    if ashore { self.set_walking(false); }
                }
            }
            if let Some((boat,models))=self.rowing.as_mut().filter(|(boat,_)|boat.trial() && boat.aboard() && !repeat) {
                if matches!(key, KeyCode::F5|KeyCode::F9) {
                    if let Some(water)=self.play_water.as_mut() {
                        match boat.checkpoint(models,&mut water.motion,&self.world,key==KeyCode::F9,
                            save_file::Atmosphere{session:self.world_weather.as_mut(),clock:&mut self.weather_clock,settings:&mut self.visual_settings}) {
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
            if self.player_edit.enabled && !repeat {
                let slot = match key {
                    KeyCode::Digit1 => Some(0),
                    KeyCode::Digit2 => Some(1),
                    KeyCode::Digit3 => Some(2),
                    KeyCode::Digit4 => Some(3),
                    KeyCode::Digit5 => Some(4),
                    KeyCode::Digit6 => Some(5),
                    KeyCode::Digit7 => Some(6),
                    _ => None,
                };
                if let (Some(slot), Some(live)) = (slot, &mut self.live_water) {
                    live.inventory_mut().select_slot(slot);
                }
            }
            if matches!(key, KeyCode::KeyX | KeyCode::KeyZ)
                && !repeat && !self.player_edit.enabled && self.can_mine()
                && self.visual_settings.native_lattice
                && woodland_volume::render_option("FRONTIER_QUARRY_SAW", false)
            {
                let count = self.mining.as_mut().unwrap().quarry_cut(
                    &mut self.world, self.camera, key == KeyCode::KeyZ);
                eprintln!("Quarry cut removed {count} native stone cells");
            }
            if key == KeyCode::KeyB && !repeat && self.can_mine()
                && self.visual_settings.native_lattice {
                let (eye, direction) = highlands::pick_ray(&self.world, self.camera);
                let Some(edit) = settings::PlacedTorch::plan(
                    &self.visual_settings.torches, &self.world, eye.to_array(), direction.as_dvec3().to_array(),
                    |distance, place| self.actors_block_edit(eye, direction, distance, place),
                ) else { return };
                let changed = edit.apply(&mut self.visual_settings.torches, &mut self.world);
                if !changed.is_empty() {
                    self.mining.get_or_insert_with(Default::default).terrain_changed(
                        &self.world, changed, Vec3::ZERO);
                }
            }
            if key == KeyCode::KeyG
                && !repeat
                && self.aircraft.as_ref().is_none_or(|plane| {
                    plane.kind() == aircraft_model::ModelKind::Skyhawk
                })
            {
                if let Some(live) = &mut self.live_water {
                    live.open_dam(&mut self.world);
                }
            }
            if key == KeyCode::KeyP && !repeat && !self.player_edit.enabled {
                if let Some(c) = self.pick_edit_target(true) {
                    if let Some(live) = &mut self.live_water {
                        if let Err(e) = live.add_water(&mut self.world, c) {
                            self.error = Some(e.to_string());
                        }
                    }
                }
            }
            if key == KeyCode::KeyC && !repeat {
                if let Some(plane) = &mut self.aircraft {
                    plane.toggle_view(&mut self.camera, &self.world);
                }
                self.close_cockpit_cursor();
            }
            if key == KeyCode::Tab && !repeat {
                self.toggle_cockpit_cursor();
            }
            let freelook_available = self.grabbed;
            if let Some(plane) = &mut self.aircraft {
                match key {
                    KeyCode::KeyL if !repeat && freelook_available => {
                        plane.toggle_look()
                    }
                    KeyCode::KeyO if !repeat => plane.toggle_doors(),
                    KeyCode::KeyH if !repeat => plane.toggle_hold(self.camera),
                    KeyCode::KeyZ if !repeat => plane.select_flap(1),
                    KeyCode::KeyX if !repeat => plane.select_flap(-1),
                    KeyCode::KeyY if !repeat => plane.toggle_airflow(),
                    KeyCode::KeyJ if !repeat => {
                        plane.toggle_camera_motion(&mut self.camera, &self.world)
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
                if self.aircraft.is_some() {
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
                let target = if (self.camera.position.x - home[0]).abs() > 100. {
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
                        &self.world,
                        self.camera,
                        display,
                        &path,
                        config.width,
                        config.height,
                        self.play_water.as_ref(),
                    ) {
                        eprintln!("capture failed: {error}");
                    }
                }
            }
        } else {
            self.keys.remove(&key);
        }
    }

    fn advance_scene(&mut self, dt: f32, now: Instant,
        weather_frame: Option<&world_weather::Frame>, weather_fraction: f32,
        last: bool) -> Result<()> {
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
        let air = aircraft::Air { frame: weather_frame, fraction: weather_fraction, fallback: self.flight_wind };
        if let Some(water) = &mut self.play_water {
            water.voxels.finish_frame(&mut water.falls);
            record(6);
            if self.fixed_replay { water.motion.finish_replay_patch(&self.world); }
            water.motion.dry_hull = self.rowing.as_ref().and_then(|(b,_)| b.dry_hull());
        }
        if let Some(water) = self.play_water.as_mut().filter(|_| play_water::physical_surface(&self.world)) {
            static OCEAN: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
            if *OCEAN.get_or_init(|| std::env::var_os("FRONTIER_OCEAN").is_none_or(|v| v != "0")) {
                water.motion.observe(&self.world);
                water.motion.ocean.advance(self.camera.position, self.world.seed(), dt, |point| {
                    let v = weather_frame.as_ref().map_or(Vec3::new(2.7,0.,1.2),
                        |frame| frame.interpolate_wind(point, weather_fraction));
                    glam::Vec2::new(v.x, v.z)
                });
                if let Some(shore) = &mut water.motion.shore {
                    shore.advance(&water.motion.ocean.field, dt);
                }
            }
        }
        record(0);
        let parked_start = self.parked_aircraft.as_ref().map(|(_, pose)| *pose);
        let mut pilot_start = None;
        if physics::enabled() {
            aircraft::advance_parked(&mut self.parked_aircraft, &mut self.world,
                &mut self.destruction, dt, air, self.play_water.as_mut().map(|w| &mut w.motion));
        }
        let watching_weather = self
            .settings_ui
            .as_ref()
            .is_some_and(|ui| ui.radar_open() && !ui.menu_open());
        let clicking_cockpit = self.cockpit_cursor
            && self.aircraft.is_some()
            && self.settings_ui.as_ref().is_none_or(|ui| !ui.owns_cursor());
        let piloting = !self.benchmark_input_lock
            && (self.grabbed || clicking_cockpit || watching_weather && self.aircraft.is_some());
        let seat_replay = self.fixed_replay
            && self.rowing.as_ref().is_some_and(|(boat, _)| boat.trial())
            && boarding::enabled();
        if seat_replay {
            self.seat_replay()?;
        }
        let swimming_beside_boat = self.rowing.as_ref().is_some_and(|(boat, _)| !boat.aboard());
        if self.voyage.is_none()
            && (self.rowing.is_none() || swimming_beside_boat)
            && self.skipping.is_none()
            && (piloting
                || self.benchmark_flight
                || swimming_beside_boat
                || mining::Mining::grove_motion())
            && self.pending_teleport.is_none()
        {
            if let Some(plane) = &mut self.aircraft {
                let axis = |positive, negative| {
                    f32::from(self.keys.contains(&positive))
                        - f32::from(self.keys.contains(&negative))
                };
                let was_grounded = plane.on_ground();
                let controls = aircraft::FlightInput {
                    roll: axis(KeyCode::KeyD, KeyCode::KeyA),
                    pitch: axis(KeyCode::KeyS, KeyCode::KeyW),
                    rudder: axis(KeyCode::KeyE, KeyCode::KeyQ),
                    throttle_rate: f32::from(
                        self.keys.contains(&KeyCode::ShiftLeft)
                            || self.keys.contains(&KeyCode::ShiftRight),
                    ) - f32::from(
                        self.keys.contains(&KeyCode::ControlLeft)
                            || self.keys.contains(&KeyCode::ControlRight),
                    ),
                    brake: self.keys.contains(&KeyCode::Space),
                    keyboard: true,
                };
                pilot_start = Some(plane.exterior_pose().unwrap_or(self.camera));
                let flying = if physics::enabled() || weather_frame.is_some() {
                    plane.advance_in_air(
                        &mut self.camera,
                        &self.world,
                        controls,
                        dt,
                        air,
                        self.play_water.as_mut().map(|water| &mut water.motion),
                    )
                } else {
                    plane.advance(&mut self.camera, &self.world, controls, dt)
                };
                if !flying {
                    eprintln!("Aircraft impact at {:?}", self.camera.position);
                    self.flight_audio.impact();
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
                    self.set_walking(false);
                    self.close_cockpit_cursor();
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
                let forward = Vec3::new(self.camera.yaw.sin(), 0., self.camera.yaw.cos());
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
                let fast_flight = self.fbm
                    || (!self.visual_settings.walking
                        && self.world.fbm_terrain().is_some_and(|terrain| {
                            terrain.params().recipe.has_watershed_drainage()
                        }));
                let speed: f32 = if self.keys.contains(&KeyCode::ShiftLeft)
                    || self.keys.contains(&KeyCode::ShiftRight)
                {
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
                if (self.visual_settings.walking || (swimming_beside_boat && !shared_world::enabled())) && (self.world.fbm_terrain().is_some() || self.world.is_empty_source()) {
                    let before = self.walking.physical_eye()
                        .map_or(self.camera.position, DVec3::from_array);
                    let sample = medium::character(&self.world, self.play_water.as_ref(), before);
                    let dive = piloting && (self.keys.contains(&KeyCode::ControlLeft)
                        || self.keys.contains(&KeyCode::ControlRight));
                    self.walking.water_input(sample.surface, dive, sample.current);
                    let horizontal =
                        Vec3::new(movement.x, 0., movement.z).normalize_or_zero() * speed.min(6.);
                    let horizontal = self
                        .mining
                        .as_mut()
                        .and_then(|m| m.grove_walk(&mut self.camera))
                        .unwrap_or(horizontal);
                    if let Some(m) = &mut self.mining {
                        if physics::enabled() {
                            let reach = shared_world::Reach::near(before, self.rowing.as_ref(), self.parked_aircraft.as_ref());
                            m.move_piece(&self.world, self.camera, self.keys.contains(&KeyCode::BracketLeft),
                                self.keys.contains(&KeyCode::BracketRight), dt, None, reach);
                        }
                        m.prepare_foot_contact(before, [horizontal.x as f64, horizontal.z as f64], dt, self.walking.crouch_offset());
                    }
                    let mut mining = self.mining.as_ref().map(|m| m.walking_query());
                    let hull = self.rowing.as_mut().and_then(|(boat,models)|
                        models.detached.first_mut().map(|body| (boat, body.model_collider())));
                    let collider = shared_world::Reach::near(before, None, self.parked_aircraft.as_ref());
                    self.camera.position =
                        DVec3::from_array(self.walking.advance_with_hull(
                            self.camera.position.to_array(),
                            [horizontal.x as f64, horizontal.z as f64],
                            (piloting && self.keys.contains(&KeyCode::Space))
                                || (swimming_beside_boat && seat_replay),
                            dt as f64,
                            self.visual_settings.step_smoothing,
                            hull,
                            |cell| {
                                if collider.parked_solid(cell) {
                                    return frontier_world::Material::Stone;
                                }
                                if let Some(material) = mining.as_mut().and_then(|sample| sample(cell)) {
                                    return material;
                                }
                                self.world.blocking_material(cell)
                            },
                        ));
                    if let Some(water) = &mut self.play_water {
                        let after = self.walking.physical_eye()
                            .map_or(self.camera.position, DVec3::from_array);
                        water.player(&self.world, before, after, self.walking.wet_fraction(), sample.wake_stage, dt);
                    }
                } else {
                    self.camera.position +=
                        movement.normalize_or_zero().as_dvec3() * (dt * speed) as f64;
                }
            }
        }
        if let Some(damage) = self
            .aircraft
            .as_mut()
            .and_then(|plane| plane.damage.as_mut())
        {
            if !damage.impacts.is_empty() {
                self.flight_audio.impact();
            }
            if !damage.fragments.is_empty() {
                self.flight_audio
                    .fracture(damage.fragments.iter().map(|body| body.shape.mass).sum());
            }
            self.destruction.receive(&mut self.world, damage);
        }
        record(1);
        self.destruction.advance_in_air(&mut self.world, self.camera.position, dt, air,
            self.play_water.as_ref().map(|water| &water.motion));
        if let Some(cuts) = self.destruction.support_cuts.as_mut().filter(|c| !c.is_empty()) {
            let cuts = std::mem::take(cuts);
            let mining = self.mining.get_or_insert_with(Default::default);
            // Transfer the old cracks before clearing the standing faces,
            // including the first impact in a flight with no mining tool.
            self.destruction.release_ejecta(mining);
            mining.terrain_changed(&self.world, cuts, Vec3::ZERO);
        }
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
                let before = self.walking.physical_eye()
                    .map_or(self.camera.position, DVec3::from_array);
                let sample = medium::character(&self.world, self.play_water.as_ref(), before);
                self.walking.water_input(sample.surface, false, sample.current);
                if let Some(m) = &mut self.mining {
                    m.prepare_foot_contact(before, velocity, dt, self.walking.crouch_offset());
                }
                let mut mining = self.mining.as_ref().map(|m| m.walking_query());
                self.camera.position = DVec3::from_array(self.walking.advance_presented_sampled(
                    self.camera.position.to_array(),
                    velocity,
                    false,
                    dt as f64,
                    self.visual_settings.step_smoothing,
                    |cell| mining.as_mut().and_then(|sample| sample(cell))
                        .unwrap_or_else(||self.world.blocking_material(cell)),
                ));
                if let Some(water) = &mut self.play_water {
                    let after = self.walking.physical_eye()
                        .map_or(self.camera.position, DVec3::from_array);
                    water.player(&self.world, before, after, self.walking.wet_fraction(), sample.wake_stage, dt);
                }
            } else {
                self.camera.position = DVec3::from_array(pose.position);
                if self.fbm || self.hybrid {
                    let floor = self
                        .world
                        .fbm_terrain()
                        .unwrap()
                        .height_m(self.camera.position.x, self.camera.position.z)
                        + if self.hybrid { 1.7 } else { 10. };
                    self.camera.position.y = self.camera.position.y.max(floor);
                }
            }
            self.camera.yaw = pose.yaw as f32;
            self.camera.pitch = pose.pitch as f32;
            self.camera.roll = pose.roll as f32;
        }
        if let Some(live) = &mut self.live_water {
            live.observe_camera(self.camera);
            if self
                .gpu
                .as_ref()
                .and_then(|g| g.naadf.as_ref())
                .is_some_and(|n| {
                    live.static_world()
                        .map_or_else(|| n.ready(), |source| n.ready_for_water_source(source))
                })
            {
                live.update(&mut self.world, self.camera)?;
            } else {
                live.wait_for_render();
            }
            let bodies = live.take_released_bodies();
            self.receive_structural_bodies(bodies);
        }
        if last && !self.benchmark_input_lock {
            let jolt = self
                .aircraft
                .as_mut()
                .map_or_else(flight_feedback::Jolt::default, |plane| {
                    plane.feedback.take_jolt()
                });
            self.flight_audio
                .update(self.aircraft.as_ref(), self.camera, jolt);
        }
        if let (Some(weather), Some(plane)) = (
            &mut self.world_weather,
            self.aircraft.as_ref().filter(|plane| last && plane.shows_weather()),
        ) {
            let pose = plane.exterior_pose().unwrap_or(self.camera);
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
        let observing = self.keys.contains(&KeyCode::KeyQ) && self.can_mine()
            && self.aircraft.is_none() && self.voyage.is_none()
            && self.mining.as_ref().is_some_and(|m| m.has_creatures() || mining::expedition_enabled());
        self.wildlife_lens.update(observing, dt);
        // Protect the full unzoomed field so releasing Q can't reveal
        // groups that appeared or vanished just outside the narrower view.
        let streaming_view = last.then(|| {
            let mut view = self.display_camera();
            view.fov_y = view.fov_y.max(self.camera.fov_y);
            (view, self.width as f32 / self.height.max(1) as f32)
        });
        if let Some(mining) = &mut self.mining {
            if !mining_active { mining.release_creature_keys(); }
            if self.pick_replay {
                // Window focus changes must not release a fixed input.
                mining.repeat(true);
            }
            // Buoyancy sees the most recently published native surface. Clear
            // stale crests after terrain edits before sampling displaced water.
            let surface = self.play_water.as_mut()
                .filter(|_| play_water::physical_surface(&self.world))
                .and_then(|water| {
                    water.motion.observe(&self.world);
                    (water.motion.ocean.field.limit()>0 || water.motion.regions().next().is_some()).then_some(&water.motion)
                });
            if let Some(host) = &mut self.project {
                let lattice = self
                    .gpu
                    .as_mut()
                    .and_then(|g| g.rolling.as_mut())
                    .and_then(|r| r.lattice.as_mut());
                host.advance(&mut self.world, mining, dt, lattice)?;
            }
            if self.visual_settings.walking
                && physics::enabled()
                && self.aircraft.is_none()
                && self.pending_teleport.is_none()
                && self.rowing.as_ref().is_none_or(|(boat, _)| !boat.aboard())
            {
                mining
                    .support
                    .standing_load(&self.world, &self.walking, dt, mining.carried_kg());
            }
            mining.grove_trial(&mut self.world);
            mining.rotor_trial(&self.world, dt, air, if self.visual_settings.walking {
                self.walking.occupied_bounds()
            } else { None })?;
            if self.pending_teleport.is_none() {
                let walker = self.visual_settings.walking && self.aircraft.is_none()
                    && self.rowing.as_ref().is_none_or(|(boat, _)| !boat.aboard());
                mining.creature_trial(&mut self.world, self.camera, streaming_view, dt, air,
                    walker.then_some(&mut self.walking), surface);
            }
            mining.interactive_contacts = physics::enabled() && !shared_world::enabled()
                && !self.fixed_replay && self.control_trace.is_none() && !self.pick_replay;
            mining.track_wreckage(!self.destruction.bodies.is_empty()
                || self.parked_aircraft.is_some() || self.aircraft.is_some());
            mining.advance_in_scene(
                &mut self.world, self.camera, mining_active, dt, surface,
                self.rowing.as_mut(), Some(air), self.parked_aircraft.as_ref(),
            );
            if let Some(water) = self.play_water.as_mut().filter(|_| play_water::physical_surface(&self.world)) {
                mining.creature_wakes(&self.world, &mut water.motion);
            }
            if physics::enabled() && dt > 0. {
                if let Some((plane, pose)) = &mut self.parked_aircraft {
                    plane.strike_debris(parked_start.unwrap_or(*pose), pose,
                        &mut mining.detached, &mut mining.contacts, &mut self.destruction);
                }
                if let Some(plane) = &mut self.aircraft {
                    let start = pilot_start.unwrap_or_else(|| plane.exterior_pose().unwrap_or(self.camera));
                    plane.strike_piloted(&self.world, start, &mut self.camera,
                        &mut mining.detached, &mut mining.contacts, &mut self.destruction);
                }
                if self.rowing.is_none() {
                    self.destruction.resolve_actors_in(&mut mining.detached,&mut mining.contacts,None,&self.world,dt);
                }
            }
            if let Some(ui) = self.settings_ui.as_mut().filter(|_| last) {
                let reach = if mining_active && mining.has_target() {
                    shared_world::Reach::near(
                        self.camera.position, self.rowing.as_ref(), self.parked_aircraft.as_ref(),
                    )
                } else {
                    Default::default()
                };
                ui.set_mining_overlay(mining.overlay_near(
                    &self.world,
                    self.camera,
                    self.width as f32 / self.height as f32,
                    mining_active,
                    now,
                    &reach,
                ));
            }
        }
        if let Some(water) = &mut self.play_water {
            let impacts = self.destruction.falling_fragments()
                .chain(self.mining.iter().flat_map(|m|m.water_impacts(dt)));
            water.impacts(&self.world, self.camera.position, impacts);
        }
        // Consume water sweeps with the original body indices before replacing
        // a parent with its children. Only deterministic replays join workers
        // at frame boundaries. Interactive play polls them asynchronously.
        if self.fixed_replay || self.control_trace.is_some() {
            if let Some(mining) = self.mining.as_mut().filter(|m| m.pending()) {
                mining.finish_pending(&mut self.world)?;
            }
        }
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
            let native = self.world.is_highlands() || self.world.is_empty_source() || self.gpu.as_ref().and_then(|gpu| gpu.rolling.as_ref())
                .is_some_and(|rolling| rolling.lattice.is_some());
            let bed = water.rubble.update_frame(&self.world, self.mining.as_ref(), &water.voxels,
                !self.fixed_replay && self.control_trace.is_none() && !shared_world::enabled()
                    && self.rowing.is_none() && !self.pick_replay);
            let eye = self.camera.position;
            let overlapped = water.voxels.with_surface_step(&mut water.falls, bed, eye, dt, native, last,
                !self.fixed_replay && !shared_world::enabled() && self.control_trace.is_none()
                    && self.rowing.is_none() && self.mining.is_some(), |falls| {
                if play_water::physical_surface(&self.world) {
                    let wind=weather_frame.as_ref().map_or(Vec3::new(2.7,0.,1.2),
                        |frame|frame.interpolate_wind(eye,weather_fraction));
                    water.motion.observe(&self.world);
                    water.motion.ambient(
                        &self.world, eye, self.camera.direction().as_dvec3(),
                        [wind.x,wind.z], weather_frame.is_some(), dt,
                    );
                    water.motion.advance(dt);
                }
                record(5);
                if let Some(voxels) = falls.before_boat(|voxels| {
                    if self.fixed_replay { voxels.finish_survey(bed, eye, true); }
                    voxels.advance_scene(bed, eye, dt, &water.motion, native, last);
                }) {
                    voxels.apply_landings(&self.world, &mut water.motion, eye, dt);
                }
                record(6);
                if let Some((boat, models)) = &mut self.rowing {
                    let key = |code| f32::from(piloting && !swimming_beside_boat && self.keys.contains(&code));
                    let drive = if swimming_beside_boat || (seat_replay && boat.elapsed < 4.5) {
                        [0.; 2]
                    } else if self.fixed_replay { [1.; 2] } else {
                        let row = key(KeyCode::KeyW) - key(KeyCode::KeyS);
                        let turn = key(KeyCode::KeyA) - key(KeyCode::KeyD);
                        [(row+turn).clamp(-1.,1.), (row-turn).clamp(-1.,1.)]
                    };
                    let mut wind = weather_frame.as_ref().map_or(Vec3::ZERO, |frame| {
                        frame.interpolate_wind(boat.position(), weather_fraction)
                    });
                    wind.y = 0.;
                    let water = &mut water.motion;
                    if boat.trial() {
                        if self.fixed_replay && !seat_replay {
                            let layout=rowboat::Layout {
                                cargo: if boat.elapsed<1. {0} else if boat.elapsed<5. {1} else {-1},
                                breach:(2.0..6.0).contains(&boat.elapsed),
                            };
                            boat.refit(layout,models);
                            boat.bail=boat.elapsed>=7.;
                        } else {boat.bail=key(KeyCode::KeyB)>0.;}
                    }
                    if physics::enabled() {
                        let before = boat.contact_pose();
                        boat.advance_on(&self.world, water, wind, dt, drive);
                        if let Some(mining) = &mut self.mining {
                            let vessel = models.detached.first_mut().map(|grid| (&mut *boat, before, grid));
                            self.destruction.resolve_actors_in(&mut mining.detached, &mut mining.contacts, vessel, &self.world, dt);
                        }
                        if !boat.aboard() && self.visual_settings.walking {
                            boat.sweep_swimmer(before, &mut self.walking);
                        }
                    } else if boat.trial() {
                        boat.advance_in(&water.ocean.field, wind, dt, drive, Some(&self.world));
                    } else {
                        boat.advance(&water.ocean.field, wind, dt, drive);
                    }
                    water.track(&self.world, boat.position(), boat.stage());
                    for (i, (point, momentum)) in boat.wake.into_iter().enumerate() {
                        let radius = match i { 0 => 0.24, 1 | 2 => 0.14, _ => 0.18 };
                        water.push(&self.world, point, boat.stage(), momentum, radius);
                    }
                    for (body, (pivot, rotation)) in models.detached.iter_mut().zip(boat.poses()) {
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
                    voyage.advance(&self.world, &mut water.motion, &mut self.camera, dt, |point| {
                        weather_frame.map_or(Vec3::ZERO, |frame| frame.interpolate_wind(point, weather_fraction))
                    });
                }
                record(7);
            });
            // Charge only the exposed wait to waterfall wall time.
            if overlapped { record(6); }
        } else {
            record(6);
            record(7);
        }
        for (total, cost) in self.scene_cost.iter_mut().zip(costs) {
            *total += cost;
        }
        Ok(())
    }

    fn render(&mut self) -> Result<()> {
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
        // One shared deadline for character, vehicles, fracture and fluid.
        // Scripted standalone comparisons retain their original cadence.
        let shared = shared_world::enabled() && !fixed_step;
        let (steps, dt, simulation_seconds) = if shared {
            let count = if self.control_trace.is_some() {
                self.scene_time.advance_ticks(physics::HZ / 30)
            } else {
                self.scene_time.advance(interval)
            };
            // Report from the authoritative clock, including any restored
            // time. Only a complete overdue slice counts as a delayed frame.
            let (tick, pending) = self.scene_time.parts();
            let hz = physics::HZ as u128;
            let nanos = |ns: u128| std::time::Duration::new(
                (ns / 1_000_000_000) as u64, (ns % 1_000_000_000) as u32);
            let elapsed = u128::from(tick) * 1_000_000_000;
            let stats = &mut self.presentation;
            stats.admitted = nanos(elapsed / hz);
            stats.requested = nanos((elapsed + pending) / hz);
            stats.peak_debt = stats.peak_debt.max(stats.outstanding());
            stats.delayed += u64::from(pending >= physics::VEHICLE as u128 * 1_000_000_000);
            (count, physics::SceneTime::DT,
             count as f64 * physics::VEHICLE as f64 / physics::HZ as f64)
        } else {
            let secs = if fixed_step { self.route_step }
                else if physics::enabled() { self.presentation.advance(interval).as_secs_f64() }
                else { interval.as_secs_f64().min(0.1) };
            (1, secs as f32, secs)
        };
        self.last_frame = now;
        if shared_world::enabled() { self.sync_carried_load(); }
        if self.player_edit.enabled {
            self.retry_queued_player_action();
            if !self.grabbed || self.pending_teleport.is_some() {
                self.player_edit.cancel();
            }
            self.player_edit.update(
                &self.world,
                self.camera,
                self.gpu.as_ref().and_then(|g| g.naadf.as_ref()),
            );
            if let (Some(ui), Some(live)) = (&mut self.settings_ui, &self.live_water) {
                ui.set_player_overlay(self.player_edit.overlay(
                    live.inventory(),
                    self.camera,
                    self.width as f32 / self.height.max(1) as f32,
                ));
            }
        }
        let forecast = (self.fixed_replay || self.control_trace.is_some()) && physics::enabled()
            && self.visual_settings.time_speed > 0.
            && self.world_weather.as_ref().is_some_and(|weather| weather.replay_allowed);
        let weather_frame = if forecast {
            Some(self.world_weather.as_mut().unwrap()
                .replay_frame(&self.weather_clock, self.camera.position)?)
        } else {
            self.world_weather.as_ref().map(|weather| weather.frame())
        };
        self.weather_clock.tick(
            if fixed_step || physics::enabled() { simulation_seconds } else { interval.as_secs_f64().min(0.25) },
            self.visual_settings.time_speed,
            self.visual_settings.day_length,
            weather_frame.as_ref().map(|frame| frame.current.time),
        );
        let weather_fraction = weather_frame
            .as_ref()
            .map_or(0., |frame| frame.fraction(self.weather_clock.seconds));
        self.update_visual_ui(
            interval.as_secs_f64() * 1000.,
            weather_frame.as_deref(),
            weather_fraction,
        )?;
        self.visual_settings.celestial = self.visual_settings.day_night.then(|| {
            weather_frame.as_ref().map_or_else(
                || celestial::Light::at(self.weather_clock.solar_day()),
                |frame| frame.sky_light(&self.weather_clock),
            )
        });
        if let (Some(weather), Some(frame)) = (self.world_weather.as_mut().filter(|_| !forecast), &weather_frame) {
            weather.request_step(
                frame,
                &self.weather_clock,
                self.visual_settings.time_speed,
                self.camera.position,
            );
        }
        self.update_resource_throughput(interval.as_secs_f64() * 1000.)?;
        let previous_cost = self.scene_cost;
        let editing = self.studio_frame();
        for step in 0..if editing { 0 } else { steps } {
            let last = step + 1 == steps;
            self.advance_scene(dt, now, weather_frame.as_deref(), weather_fraction, last)?;
        }
        if self.measure_scene {
            // Keep the component breakdown of one actual frame, including
            // all catch-up slices, rather than adding unrelated maxima.
            let frame = std::array::from_fn(|i| self.scene_cost[i] - previous_cost[i]);
            if frame.iter().sum::<f64>() > self.peak_scene_cost.iter().sum::<f64>() {
                self.peak_scene_cost = frame;
            }
        }
        if let (Some(voyage), Some(ui)) = (&self.voyage, &mut self.settings_ui) {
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
            if let Some(terrain) = &gpu.highlands {
                terrain.ocean(&gpu.queue, self.play_water.as_ref().map(|w| &w.motion));
            }
            if let Some(native) = gpu.rolling.as_ref().and_then(|rolling| rolling.lattice.as_ref()) {
                native.update_waves(&gpu.queue, self.play_water.as_ref().map(|water| &water.waves));
                native.ocean.set(self.play_water.as_ref().map_or_else(Default::default, |w| w.motion.ocean.field));
                native.boat.set(self.rowing.as_ref().map_or_else(Default::default,
                    |(boat, _)| boat.mask(display_camera.position)));
                native.update_voxel_water(&gpu.queue, self.play_water.as_ref().map(|water| &water.motion));
                native.update_flow_water(&gpu.queue, self.play_water.as_ref().map(|water| &water.voxels),
                    self.play_water.as_ref().and_then(|water| water.motion.shore.as_ref()));
            }
            if self.torch_check_revision != Some(self.world.revision()) {
                for slot in &mut self.visual_settings.torches {
                    if slot.is_some_and(|torch| !torch.intact(&self.world)) { *slot = None; }
                }
                self.torch_check_revision = Some(self.world.revision());
            }
            gpu.visual_settings = Some(self.visual_settings.clone());
            gpu.set_aircraft_pose(
                &self.world,
                self.aircraft.as_ref(),
                self.parked_aircraft.as_ref(),
                self.camera,
            );
            gpu.update_fragments(&self.destruction.bodies, display_camera);
            if let Some(water) = &self.play_water {
                let jet = water.motion.stream.cells.as_slice();
                let local = water.voxels.cells();
                let combined;
                let cells = if self.world.highlands_spring.is_none() || jet.is_empty() {
                    local
                } else if local.is_empty() {
                    jet
                } else {
                    combined = [jet, local].concat();
                    combined.as_slice()
                };
                let optics = if self.world.highlands_spring.is_some() {
                    water.motion.stream.optics.as_slice()
                } else { &[] };
                gpu.update_water_geometry(cells, optics, water.voxels.runs(), display_camera);
            } else {
                gpu.update_airborne_water(&[], display_camera);
            }

            // The vessel has a separate rigid solver. Share its native
            // draw list without inserting the hull into mining gravity.
            let vessel = self.rowing.as_ref().map(|(_, models)| models);
            let models = self.skipping.as_ref().map(|trial| &trial.models)
                .or(self.mining.as_ref()).or(vessel);
            gpu.update_scene_models(models, vessel.filter(|_| self.mining.is_some()), display_camera,
                self.width as f32 / self.height as f32, mining_active, now);
            if let Some(voyage) = &mut self.voyage {
                let display = gpu.frigate_display.get_or_insert_with(|| frigate::Display::new(
                    &gpu.device, &gpu.queue, gpu.scene_format, gpu.sample_count, voyage));
                display.update(&gpu.device, &gpu.queue, voyage, display_camera,
                    self.width as f32 / self.height as f32, self.visual_settings.terrain_light_direction(), self.fixed_replay);
            }
            gpu.weather_fraction = weather_fraction;
            gpu.weather_frame = weather_frame;
            if let (Some(model), Some(weather)) = (&mut gpu.airframe, &self.world_weather) {
                let image = weather.instrument();
                let time = self.weather_clock.seconds;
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
                self.mining.as_mut(),
                gpu.rolling.as_mut().and_then(|r| r.lattice.as_mut()),
            ) {
                if let Some(edit) = mining.support.staged_edit.take() {
                    lattice.stage_edit(edit);
                }
            }
            gpu.update_rolling(&self.world, self.camera)?;
            if let Some(mining) = self.mining.as_mut() {
                mining.support.edit_builder = gpu.rolling.as_ref()
                    .and_then(|r| r.lattice.as_ref())
                    .and_then(|l| l.edit_builder());
            }
            gpu.update_vegetation(
                self.live_water
                    .as_ref()
                    .and_then(|v| v.static_world())
                    .unwrap_or(&self.world),
                if self.visual_settings.exact_vegetation {
                    display_camera
                } else {
                    self.camera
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
                self.live_water
                    .as_ref()
                    .and_then(|v| v.static_world())
                    .unwrap_or(&self.world),
                self.camera,
            );
            if let Some((origin, dimensions, generation, states)) =
                self.live_water.as_ref().and_then(|v| v.dynamic_water())
            {
                if let Some(mut experiment) = gpu.naadf.take() {
                    if self
                        .live_water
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
                .is_some_and(|n| n.bounds_for(self.camera).is_none())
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
            if !pages.contains(self.camera.position, self.camera.far) {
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
                    .is_some_and(|g| g.highlands.is_some() || g.rolling.as_ref().is_some_and(|r| r.coverage_ready()))))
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
                (self.camera.position.x - center[0]).hypot(self.camera.position.z - center[1]);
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
                &self.camera,
                &self.world,
                self.play_water.as_ref(),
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
            &self.world,
            self.play_water.as_ref(),
            visual_time.unwrap_or_else(|| self.visual_started.elapsed().as_secs_f32()),
        );

        gpu.prepare_ground_light(&self.world, display);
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
                if gpu.rolling.is_some() || gpu.highlands.is_some() {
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
        if let Some(dir) = &self.record_frames {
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
            yaw: self.camera.yaw,
            #[cfg(feature = "skip-camera-replay")]
            eye: if self.skip_eyes.is_empty() { self.camera.position } else { display.position }.to_array(),
            #[cfg(not(feature = "skip-camera-replay"))]
            eye: self.camera.position.to_array(),
            physical_eye: if self.visual_settings.walking {
                self.walking.physical_eye()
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
            } else if let Some(voyage) = &self.voyage {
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
                window.set_title(&format!("Frontier {} | {:.0} FPS | {} triangles | center aim: L remove / R stone | {} | Esc settings / F12", if self.fbm { "FBM experimental rings (surface only; bounded coverage)" } else { if self.hybrid {if self.world.topology_base_cells().is_some() { "bounded exact cave/bridge owner + moving terrain" } else { "moving 64m native chunks + coherent collar + GPU proxy (heightfield only)" }} else if self.world.fbm_terrain().is_some() {"exact FBM native crop (cutaway; edits disabled)"} else {"native fixture"} }, self.frames as f64 / elapsed, gpu.terrain.as_ref().map_or(gpu.index_count, |t| t.index_count) / 3, if self.pending_teleport.is_some() { "preparing teleport destination" } else if self.pending_edit.is_some() { "edit building" } else { "ready" }));
            }
            self.frames = 0;
            self.fps_start = now;
        }
        Ok(())
    }
}
impl ApplicationHandler for Viewer {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.window.is_some() {
            return;
        }
        let setup = (|| -> Result<()> {
            let window = Arc::new(
                event_loop.create_window(
                    Window::default_attributes()
                        .with_title(if project_host::studio::enabled() {"Frontier Studio"} else if std::env::var_os("FRONTIER_DESKTOP").is_some() {"MicroVoxel | Earth 6.8"} else {"Frontier native fixture — click to capture mouse"})
                        .with_inner_size(winit::dpi::PhysicalSize::new(self.width, self.height)),
                )?,
            );
            let trace_startup = std::env::var_os("FRONTIER_WORLD_SAVE").is_some();
            if trace_startup {
                eprintln!("Play startup window ready, initializing graphics");
            }
            let initial = if self.rolling_terrain && !self.world.is_highlands() && !self.world.is_empty_source() {
                native_lattice::start_initial_window(&self.world, self.camera, &self.visual_settings)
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
                    || self.world.fbm_terrain()
                        .is_some_and(|s| s.params().recipe == frontier_world::FbmRecipe::Alpine),
            ))?;
            if trace_startup {
                eprintln!("Play startup graphics ready");
            }
            gpu.init_summary_contention(&self.world)?;
            if let Some(snapshot) = self.brick_initial.take() {
                gpu.install_bricks(&snapshot, brick_skip_mode(&self.renderer))?;
            }
            gpu.configure_visuals(&self.world, &self.visual_settings);
            // Choose the native atmospheric shader before the first
            // rolling terrain pass, including a restored forecast.
            if let Some(session) = &self.world_weather {
                let frame = session.frame();
                gpu.weather_fraction = frame.fraction(self.weather_clock.seconds);
                gpu.weather_frame = Some(frame);
            }
            if self.rolling_terrain {
                let extent = window.inner_size();
                gpu.init_rolling_primed(&self.world, self.camera, initial, [extent.width, extent.height])?;
                window.set_title("Frontier — rolling terrain");
                if self.benchmark_input_lock {
                    gpu.settle_naadf(&self.world, self.camera)?;
                    gpu.settle_vegetation(&self.world, self.camera, self.width, self.height)?;
                }
            }
            gpu.set_aircraft_pose(
                &self.world,
                self.aircraft.as_ref(),
                self.parked_aircraft.as_ref(),
                self.camera,
            );
            self.gpu_probe = gpu_probe::GpuProbe::new(&gpu.device, &gpu.queue);
            if let Some(view) = &mut self.adaptive_view {
                view.poll(&mut gpu, self.camera, self.width, self.height)?;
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
            gpu.volume_owner = self.world.topology_base_cells().is_some();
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
                if project_host::studio::enabled() {
                    let host = self.project.as_ref().ok_or("Studio requires a mounted project")?;
                    self.settings_ui.as_mut().unwrap().studio = Some(
                        project_host::studio::Studio::new(host.session.clone(), self.world.clone())?);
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
            WindowEvent::Focused(false) => {
                self.cockpit_cursor = false;
                self.keys.clear();
                self.grab(false);
            }
            WindowEvent::CursorMoved { position, .. } if self.cockpit_cursor => {
                let previous = self.pointer.replace(position);
                if let (Some(previous), Some(plane)) = (previous, &mut self.aircraft) {
                    plane.drag_cockpit(position.y - previous.y);
                }
            }
            WindowEvent::CursorLeft { .. } if self.cockpit_cursor => {
                self.pointer = None;
                if let Some(plane) = &mut self.aircraft {
                    plane.set_cockpit_control(None);
                }
            }
            WindowEvent::MouseWheel { delta, .. } if self.grabbed && !self.benchmark_input_lock => {
                if let Some(voyage) = &mut self.voyage {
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
                        if let Some(plane) = &mut self.aircraft {
                            plane.set_cockpit_control(control);
                        }
                    }
                } else if !self.grabbed {
                    if state == ElementState::Pressed {
                        self.grab(true);
                    }
                } else if button == MouseButton::Middle {
                    let down = state == ElementState::Pressed;
                    if !down || (!self.player_edit.enabled && self.can_mine()) {
                        if let Some(mining) = self.mining.as_mut().filter(|m| m.accepts_input) {
                            mining.repeat(down);
                        }
                    }
                } else if self.aircraft.is_none() && self.voyage.is_none()
                    && matches!(button, MouseButton::Left | MouseButton::Right)
                {
                    if self.player_edit.enabled {
                        self.player_mouse(button, state);
                    } else if button == MouseButton::Left && self.mining.as_ref().is_some_and(|m| m.accepts_input) {
                        if self.can_mine() {
                            let mining = self.mining.as_mut().unwrap();
                            let now = Instant::now();
                            match state {
                                ElementState::Pressed => mining.press(now),
                                ElementState::Released => {
                                    let reach = shared_world::Reach::near(
                                        self.camera.position, self.rowing.as_ref(), self.parked_aircraft.as_ref(),
                                    );
                                    mining.release_near(&mut self.world, self.camera, now, &reach);
                                }
                            }
                        }
                    } else if state == ElementState::Pressed {
                        // The Earth rowboat starts without a mining tool. Keep
                        // a seated click from creating one via terrain edits.
                        if self.rowing.as_ref().is_some_and(|(boat, _)| boat.aboard())
                            && self.world.is_highlands() && frontier_world::volume_fbm::earth::enabled()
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

fn capture_pose(
    camera: &mut Camera,
    world: &World,
    route: frontier_runtime::routes::Route,
    speed: f64,
    time: Option<f64>,
    hybrid: bool,
) {
    if let Some(time) = time {
        let pose = route.pose_at(
            time,
            camera.position.to_array(),
            camera.yaw as f64,
            camera.pitch as f64,
            speed,
        );
        camera.position = DVec3::from_array(pose.position);
        camera.yaw = pose.yaw as f32;
        camera.pitch = pose.pitch as f32;
        camera.roll = pose.roll as f32;
        if !world.is_empty_source() {
            camera.position.y = camera.position.y.max(
                world.height_m(camera.position.x, camera.position.z) + if hybrid { 1.7 } else { 10. },
            );
        }
    }
}

/// Runs the interactive fixture or captures it without a window using `--capture PATH`.
/// Camera movement never rebuilds geometry; edits rebuild on one bounded background worker.
pub fn run() -> Result<()> {
    let mut startup = std::env::args_os().skip(1);
    let first = startup.next();
    let packaged = std::env::current_exe()?.file_stem().is_some_and(|stem|
        stem.to_string_lossy().to_ascii_lowercase().starts_with("microvoxel"));
    match first.as_deref().and_then(|v|v.to_str()) {
        Some("--launcher") => return desktop::run(),
        Some("--launcher-check") => return desktop::check(),
        Some("--launcher-capture") => return desktop::capture(startup.next().ok_or("Missing capture directory")?.into()),
        None if packaged && first.is_none() => return desktop::run(),
        Some(arg) if packaged && arg.starts_with("-psn_") => return desktop::run(),
        _ => {}
    }
    mining::configure_bomb_strength()?;
    let mut args = std::env::args().skip(1);
    match args.next().as_deref() {
        #[cfg(feature="worktree-shaders")]
        Some("--unified") => return unified::run(args),
        Some("--model-preview") => return model_preview::run(args),
        Some("--pickaxe-demo") => return pickaxe_demo::run(args),
        _ => {}
    }
    appearance_method::initialize_application();
    let Some(options::Options {
        live_water: live_water_enabled,
        discrete_water,
        procedural_water,
        moving_water,
        water_river_rate,
        player_edit: player_edit_enabled,
        red_pickaxe,
        hand,
        inventory_capacity,
        water_active_radius,
        water_history_cells,
        water_save,
        water_demo,
        atmosphere: atmosphere_option,
        visual,
        render_scale,
        capture,
        capture_on_exit,
        rolling_terrain,
        flight_aircraft,
        flight_chase,
        flight_parked,
        flight_altitude,
        flight_heading,
        flight_wind,
        world_weather: weather_config,
        airborne_radar,
        flight_walkup,
        rolling_walk_frames,
        formation_site,
        seconds,
        width,
        height,
        frame_limit,
        scene,
        camera_preset,
        seed,
        start_xz,
        params,
        route,
        uncapped,
        warmup,
        report_path,
        route_step,
        route_speed,
        route_realtime,
        terrain_static,
        view_levels,
        page_spacing,
        msaa,
        capture_route_time,
        capture_coverage_shift,
        voxel_filter,
        renderer,
        surface_layout,
        teleport_test,
        edit_test,
        eye,
        target: explicit_target,
        fov_y,
        capture_linear,
        capture_far,
        pixel_error,
        capture_unresolved,
        adaptive_wait_quality,
        adaptive_cache_mib,
        adaptive_workers,
        adaptive_refinements,
        adaptive_direct_native,
        adaptive_build_mib,
        adaptive_disk_cache,
        adaptive_disk_mib,
        benchmark_input_lock,
        benchmark_flight,
        native_bins,
    }) = options::parse()?
    else {
        return Ok(());
    };
    let visual_menu_enabled =
        scene == "adaptive" && !benchmark_input_lock && !adaptive_wait_quality;
    let jet_trial = std::env::var("FRONTIER_JETSKI").as_deref() == Ok("1");
    let sail_trial = std::env::var("FRONTIER_CONSTITUTION").as_deref() == Ok("1");
    let mining_enabled = rolling_terrain && visual.native_lattice && visual_menu_enabled
        && !live_water_enabled && !player_edit_enabled
        && !jet_trial && !sail_trial;
    let spec = project_host::specification(mining_enabled)?;
    let seed = spec.as_ref().map_or(seed, |project| project.seed);
    mining::validate_creatures(seed)?;
    // Resolve the manifest before validating the native backend and seed.
    // Authored projects own their camera and generator, including headless.
    let highlands = spec.as_ref().map_or_else(
        || std::env::var("FRONTIER_HIGHLANDS").as_deref() == Ok("1"),
        |project| project.uses_volume_renderer(),
    );
    if highlands && (!rolling_terrain || !visual.native_lattice
        || voxel_size() != frontier_world::VOXEL_SIZE || seed > u64::from(u32::MAX)
        || msaa != 1 || capture_far.is_none_or(|d| d > crate::highlands::range_limit())
        || (shared_world::enabled() && seed!=8) || formation_site.is_some()
        || std::env::var("FRONTIER_KARST").as_deref()==Ok("1")) {
        return Err("Use tools/play_highlands.sh with a 32-bit seed and no karst or formation fixture".into());
    }
    let voxel_filter = voxel_filter && !highlands;
    let mining_enabled = mining_enabled
        && !(highlands && std::env::var_os("FRONTIER_ROWBOAT").is_some());
    if red_pickaxe && !mining_enabled {
        return Err("--red-pickaxe requires the playable native terrain renderer".into());
    }
    let visual_disk_cache = adaptive_disk_cache.clone();
    let mut visual_settings = settings::VisualSettings {
        pixel_error,
        view_distance: capture_far.unwrap_or(20000.),
        render_scale,
        msaa,
        workers: adaptive_workers,
        refinements: adaptive_refinements,
        cache_mib: adaptive_cache_mib,
        voxel_filter,
        atmosphere: atmosphere_option.unwrap_or(
            params.recipe != frontier_world::FbmRecipe::Legacy
                && !capture_linear
                && !benchmark_input_lock
                && !adaptive_wait_quality,
        ),
        ..visual
    };
    if highlands {
        visual_settings.constrain_highlands();
    }
    if capture_linear {
        visual_settings.atmosphere = false;
        visual_settings.render_scale = 1.;
    }
    if visual_settings.day_night && !highlands {
        visual_settings.atmosphere = true;
    }
    if visual_settings.beauty
        && params.recipe != frontier_world::FbmRecipe::Legacy
        && !capture_linear
    {
        appearance_method::initialize_meadow_application();
    }
    adaptive_geometry::distant_voxels::Mode::initialize_application();
    let graded_source = if !highlands && (visual_settings.native_lattice || (rolling_terrain && flight_parked)) {
        let terrain = frontier_world::FbmTerrain::new(seed, params)?;
        let terrain = if visual_settings.native_detail {
            let mut terrain = terrain.with_native_detail();
            if std::env::var("FRONTIER_KARST").as_deref()==Ok("1") {
                if params.recipe != frontier_world::FbmRecipe::Eroded || flight_parked || shared_world::enabled() {
                    return Err("karst preview requires Eroded terrain without a graded runway".into());
                }
                terrain = terrain.with_karst();
            }
            if live_water_enabled {
                terrain
            } else {
                terrain.with_physical_waterfalls()
            }
        } else if visual_settings.native_lattice {
            terrain.with_native_lattice()
        } else {
            terrain
        };
        Some(if flight_parked || shared_world::enabled() {
            let near = eye.map_or(start_xz, |eye| [eye[0], eye[2]]);
            let runway = aircraft::find_dirt_runway(&terrain, near)
                .ok_or("no dry aerodrome site near spawn; pick another --start-xz or seed")?;
            let [x, z] = runway.center_m();
            eprintln!(
                "Dirt runway: 520 × 24 m at ({x:.1}, {z:.1}), elevation {:.1} m",
                runway.height_m()
            );
            terrain.with_dirt_runway(runway)
        } else {
            terrain
        })
    } else {
        None
    };
    let world = if spec.as_ref().is_some_and(|p| p.is_empty_source()) {
        World::empty(seed)
    } else if highlands {
        if flight_parked || shared_world::enabled() {
            let site = if std::env::var_os("FRONTIER_DESKTOP").is_some() {
                aircraft::surface_runway(seed, start_xz)
                    .ok_or("No level runway site found. Try a different seed or Wilderness.")?
            } else if flight_aircraft == aircraft_model::ModelKind::Sr71 {
                aircraft::jet_runway(seed, start_xz)
            } else { aircraft::highlands_runway() };
            let [x, z] = site.center_m();
            eprintln!("Highlands runway: {} at ({x}, {z}), elevation {} m, seed {seed}", if site.paved {"4200 × 60 m"} else {"520 × 24 m"}, site.height_m());
            highlands::airfield(seed, site)
        } else {
            highlands::world(seed)
        }
    } else if let Some(source) = graded_source {
        World::from_fbm_terrain(source)
    } else if scene == "hybrid-topology"
        || scene == "adaptive-topology"
        || scene == "pages-topology"
    {
        World::fbm_topology(seed, params)?
    } else if scene == "fixture" {
        World::new(seed)
    } else {
        World::fbm(seed, params)?
    };
    let params = world.fbm_terrain().map_or(params, |t| t.params());
    let world = if let Some(site) = formation_site {
        let world = world.with_formation_site(site);
        for rock in world.rock_formations() {
            eprintln!("Voxel formation {:?} at {:?}", rock.kind(), rock.center_m());
        }
        world
    } else {
        world
    };
    let mut world = world
        .with_vegetation_enabled(visual_settings.vegetation)
        .with_module_flora(visual_settings.module_flora);

    let ocean_launch = if highlands && spec.is_none()
        && frontier_world::volume_fbm::earth::enabled()
        && (sail_trial || jet_trial || std::env::var_os("FRONTIER_ROWBOAT").is_some())
    {
        Some(ocean_launch::survey(&world)?)
    } else {
        None
    };
    let (eye, explicit_target) = if let Some(p) = ocean_launch {
        (Some((p + DVec3::new(2.9, 2.5, 3.5)).to_array()), Some((p + DVec3::Y * 0.45).to_array()))
    } else if highlands && spec.is_none() {
        highlands_play::prepare(&mut world, eye, explicit_target)?
    } else { (eye, explicit_target) };
    let mut project = spec
        .map(|spec| project_host::Host::mount(spec, &mut world))
        .transpose()?;
    let (eye, explicit_target) = if let Some(host) = &mut project {
        if host.run_headless(&mut world)? {
            return Ok(());
        }
        (Some(host.session.eye), Some(host.session.target))
    } else {
        (eye, explicit_target)
    };
    let mut live_water = if live_water_enabled {
        Some(discrete_water_live::WaterDriver::new(
            &mut world,
            water_save,
            water_active_radius,
            water_history_cells,
            discrete_water,
            procedural_water,
            moving_water,
            water_river_rate,
        )?)
    } else {
        None
    };
    if let Some(live) = &mut live_water {
        if live.inventory().total() > inventory_capacity {
            return Err("saved inventory exceeds requested capacity".into());
        }
        live.inventory_mut().capacity = inventory_capacity;
    }
    if world.vegetation_enabled() {
        frontier_world::vegetation::prewarm_models();
    }
    let fbm = match scene.as_str() {
        "fbm" => true,
        "fixture" | "fbm-native" | "hybrid" | "hybrid-static" | "hybrid-topology" | "adaptive"
        | "adaptive-topology" | "pages" | "pages-topology" => false,
        _ => return Err("--scene requires fixture|fbm|fbm-native|hybrid|hybrid-static".into()),
    };
    let mut adaptive_view = None;
    let mut terrain_data = None;
    let mut terrain_streamer = None;
    let mut terrain_prepare_ms = 0.;
    let mut hybrid_stream = None;
    let mut hybrid_initial = None;
    let mut camera = Camera::fixture();
    let [start_x, start_z] = start_xz;
    let mesh = if scene.starts_with("adaptive") {
        camera.position = DVec3::new(start_x, world.height_m(start_x, start_z) + 1.7, start_z);
        camera.yaw = 0.;
        camera.pitch = -0.08;
        if scene == "adaptive-topology" {
            let base = world.topology_base_cells().unwrap() as f64 * voxel_size();
            let pose = match camera_preset.as_str() {
                "cave" => Some((
                    DVec3::new(-3., base - 2., -6.8),
                    DVec3::new(-3., base - 2., 1.),
                )),
                "bridge" => Some((
                    DVec3::new(4., base - 2., -2.8),
                    DVec3::new(4., base + 1., -1.5),
                )),
                "topology" => Some((
                    DVec3::new(12., base + 10., -15.),
                    DVec3::new(0., base - 1., -1.),
                )),
                _ => None,
            };
            if let Some((eye, target)) = pose {
                let direction = (target - eye).normalize();
                camera.position = eye;
                camera.yaw = direction.x.atan2(direction.z) as f32;
                camera.pitch = direction.y.asin() as f32;
            }
        }
        if !highlands && camera_preset == "seeded-world" {
            if let Some(source) = world.fbm_terrain() {
                (camera.yaw, camera.pitch) =
                    terrain::seeded_world_heading(source, start_x, start_z);
            }
        }
        if camera_preset == "alpine" {
            let target = DVec3::new(0., 650., 3300.);
            let direction = (target - camera.position).normalize();
            camera.yaw = direction.x.atan2(direction.z) as f32;
            camera.pitch = direction.y.asin() as f32;
        }
        if camera_preset == "aerial" {
            camera.position.y += 300.;
            camera.pitch = -0.3;
            if let Some(source) = world
                .fbm_terrain()
                .filter(|t| t.params().recipe.has_watershed_drainage())
            {
                camera.yaw = terrain::seeded_world_heading(source, start_x, start_z).0;
            }
        }
        capture_pose(
            &mut camera,
            &world,
            route,
            route_speed.unwrap_or(3.),
            capture_route_time,
            true,
        );
        camera.set_explicit_pose(eye, explicit_target);
        // Final capture clip and projection are applied before first worker demand.
        camera.far = capture_far.unwrap_or(20000.);
        camera.fov_y = fov_y;
        if let Some(live) = &mut live_water {
            if water_demo && live.demo_center().is_none() {
                live.demo(&mut world, &mut camera)?;
            } else if live.demo_center().is_some() {
                live.position_demo_camera(&mut camera);
            }
        }
        // Far surface pages remain immutable. Live terrain/fluid overrides are
        // presented by the canonical native volume and its ownership mask.
        let surface_world = if live_water.is_some() {
            live_water::immutable_surface_world(&world)?
        } else {
            world.clone()
        };
        if !rolling_terrain {
            adaptive_view = Some(adaptive_view::AdaptiveView::new(
                surface_world,
                pixel_error,
                adaptive_cache_mib * 1024 * 1024,
                native_bins,
                adaptive_workers,
                adaptive_refinements,
                adaptive_direct_native,
                adaptive_build_mib * 1024 * 1024,
                adaptive_disk_cache.map(|path| adaptive_stream::DiskCacheConfig {
                    path,
                    budget_bytes: (adaptive_disk_mib * 1024 * 1024) as u64,
                    max_entry_bytes: 64 * 1024 * 1024,
                }),
            )?);
            if let Some(view) = &mut adaptive_view {
                view.reconfigure(adaptive_stream::StreamSettings {
                    native_radius_m: visual_settings.native_radius_m,
                    ..view.stream_settings()
                })?;
                view.set_upload_budget(visual_settings.upload_mib);
            }
        }
        if scene == "adaptive-topology" {
            volume::build(&world)?
        } else {
            mesh::Mesh {
                vertices: vec![],
                indices: vec![],
                origin: Cell { x: 0, y: 0, z: 0 },
                exposed_native_faces: 0,
            }
        }
    } else if fbm {
        let source = world.fbm_terrain().unwrap();
        let (position, target) = match camera_preset.as_str() {
            "valley" => (
                DVec3::new(
                    start_x,
                    source.height_m(start_x, start_z - 20.) + 8.,
                    start_z - 20.,
                ),
                DVec3::new(
                    start_x + 100.,
                    source.height_m(start_x + 100., start_z + 400.) + 70.,
                    start_z + 400.,
                ),
            ),
            "aerial" => (
                DVec3::new(
                    start_x + 800.,
                    source.height_m(start_x + 800., start_z - 900.) + 600.,
                    start_z - 900.,
                ),
                DVec3::new(
                    start_x,
                    source.height_m(start_x, start_z + 200.),
                    start_z + 200.,
                ),
            ),
            _ => return Err("--camera requires valley|aerial".into()),
        };
        let direction = (target - position).normalize();
        camera = Camera {
            position,
            roll: 0.,
            far: 20000.,
            fov_y: 60.,
            yaw: direction.x.atan2(direction.z) as f32,
            pitch: direction.y.asin() as f32,
        };
        capture_pose(
            &mut camera,
            &world,
            route,
            route_speed.unwrap_or(80.),
            capture_route_time,
            false,
        );
        camera.set_explicit_pose(eye, explicit_target);
        let preparing = Instant::now();
        let mut streamer = terrain::TerrainStreamer::with_levels(source.clone(), view_levels)?;
        streamer.request([camera.position.x, camera.position.z]);
        eprintln!("preparing initial coherent FBM coverage on background worker");
        terrain_data = Some(loop {
            if let Some(update) = streamer.poll() {
                break update;
            }
            if preparing.elapsed().as_secs() >= 120 {
                return Err("initial FBM coverage did not become ready within 120 seconds".into());
            }
            std::thread::sleep(std::time::Duration::from_millis(2));
        });
        terrain_prepare_ms = preparing.elapsed().as_secs_f64() * 1000.;
        terrain_streamer = Some(streamer);
        eprintln!("initial FBM coverage ready in {:.1}ms", terrain_prepare_ms);
        mesh::Mesh {
            vertices: Vec::new(),
            indices: Vec::new(),
            origin: Cell { x: 0, y: 0, z: 0 },
            exposed_native_faces: 0,
        }
    } else if scene.starts_with("hybrid") || scene.starts_with("pages") {
        let base = world.topology_base_cells().unwrap_or(0) as f64 * voxel_size();
        let (position, target) = match camera_preset.as_str() {
            "cave" if scene == "hybrid-topology" || scene == "pages-topology" => (
                DVec3::new(-3., base - 2., -6.8),
                DVec3::new(-3., base - 2., 1.),
            ),
            "bridge" if scene == "hybrid-topology" || scene == "pages-topology" => (
                DVec3::new(4., base - 2., -2.8),
                DVec3::new(4., base + 1., -1.5),
            ),
            "topology" if scene == "hybrid-topology" || scene == "pages-topology" => (
                DVec3::new(12., base + 10., -15.),
                DVec3::new(0., base - 1., -1.),
            ),
            "valley" => {
                let position = DVec3::new(start_x, world.height_m(start_x, start_z) + 1.7, start_z);
                // Startup-only canonical probes choose an open/downhill view;
                // keep the eye at walking height rather than lifting it over terrain.
                let yaw = (0..16)
                    .map(|i| {
                        let yaw = i as f64 * std::f64::consts::TAU / 16.;
                        let obstruction = [4., 16., 64., 256.]
                            .into_iter()
                            .map(|distance| {
                                (world.height_m(
                                    start_x + yaw.sin() * distance,
                                    start_z + yaw.cos() * distance,
                                ) - position.y)
                                    .atan2(distance)
                            })
                            .fold(f64::NEG_INFINITY, f64::max);
                        (yaw, obstruction)
                    })
                    .min_by(|a, b| a.1.total_cmp(&b.1))
                    .unwrap()
                    .0;
                eprintln!(
                    "hybrid walking camera: open-view yaw {:.1} degrees, eye {:.3}m",
                    yaw.to_degrees(),
                    position.y
                );
                (
                    position,
                    position + DVec3::new(yaw.sin() * 40., -2., yaw.cos() * 40.),
                )
            }
            "aerial" => (
                DVec3::new(
                    start_x + 70.,
                    world.height_m(start_x, start_z) + 90.,
                    start_z - 70.,
                ),
                DVec3::new(start_x, world.height_m(start_x, start_z), start_z),
            ),
            _ => return Err("--camera requires valley|aerial".into()),
        };
        let direction = (target - position).normalize();
        camera = Camera {
            position,
            roll: 0.,
            yaw: direction.x.atan2(direction.z) as f32,
            pitch: direction.y.asin() as f32,
            far: (terrain::half_extent(view_levels) * 3.) as f32,
            fov_y: 60.,
        };
        capture_pose(
            &mut camera,
            &world,
            route,
            route_speed.unwrap_or(3.),
            capture_route_time,
            true,
        );
        camera.set_explicit_pose(eye, explicit_target);
        if scene == "hybrid-static" {
            hybrid::build(&world, view_levels)?
        } else {
            let preparing = Instant::now();
            let mut stream = hybrid_gpu::Stream::new(
                if world.topology_base_cells().is_some() {
                    World::fbm(seed, params)?
                } else {
                    world.clone()
                },
                view_levels,
            )?;
            let prepared = loop {
                stream.poll(
                    [
                        camera.position.x + capture_coverage_shift,
                        camera.position.z,
                    ],
                    true,
                )?;
                if let Some(ready) = stream.ready.take() {
                    break ready;
                }
                if preparing.elapsed().as_secs() > 120 {
                    return Err("initial native/proxy cover timed out".into());
                }
                std::thread::sleep(std::time::Duration::from_millis(2));
            };
            terrain_prepare_ms = preparing.elapsed().as_secs_f64() * 1000.;
            eprintln!(
                "initial coherent native/proxy/collar ready in {:.1}ms",
                terrain_prepare_ms
            );
            hybrid_initial = Some(prepared);
            hybrid_stream = Some(stream);
            if world.topology_base_cells().is_some() {
                volume::build(&world)?
            } else {
                mesh::Mesh {
                    vertices: Vec::new(),
                    indices: Vec::new(),
                    origin: Cell { x: 0, y: 0, z: 0 },
                    exposed_native_faces: 0,
                }
            }
        }
    } else if scene == "fbm-native" {
        let (mesh, position, target) = native_fbm::build(&world)?;
        let position = DVec3::from_array(position);
        let direction = (DVec3::from_array(target) - position).normalize();
        camera = Camera {
            position,
            roll: 0.,
            far: 20000.,
            fov_y: 60.,
            yaw: direction.x.atan2(direction.z) as f32,
            pitch: direction.y.asin() as f32,
        };
        mesh
    } else {
        let started = Instant::now();
        let mesh = fixture_mesh(&world);
        eprintln!(
            "native fixture: {} faces, {} greedy quads in {:.2}s",
            mesh.exposed_native_faces,
            mesh.indices.len() / 6,
            started.elapsed().as_secs_f64()
        );
        mesh
    };
    if scene == "fixture" {
        let view = match camera_preset.as_str() {
            "cave" => Some((DVec3::new(-3., 3., -7.), DVec3::new(-3., 3., 6.))),
            "bridge" => Some((DVec3::new(4.5, 2.8, -2.5), DVec3::new(4.5, 4.1, -1.5))),
            _ => None,
        };
        if let Some((eye, target)) = view {
            let direction = (target - eye).normalize();
            camera.position = eye;
            camera.yaw = direction.x.atan2(direction.z) as f32;
            camera.pitch = direction.y.asin() as f32;
        }
    }
    let brick_initial = (renderer != "mesh").then(|| {
        let mut snapshot =
            brick_ray::BrickSnapshot::build(|p| world.material(p), ARENA_MIN, ARENA_SIZE);
        if renderer == "brick-directional" {
            snapshot.build_directional_bounds();
        }
        snapshot
    });
    let mesh = if brick_initial.is_some() {
        mesh::Mesh {
            vertices: Vec::new(),
            indices: Vec::new(),
            origin: ARENA_MIN,
            exposed_native_faces: 0,
        }
    } else {
        mesh
    };
    camera.far = (terrain::half_extent(view_levels) * 3.).max(20000.) as f32;
    camera.fov_y = fov_y;
    if let Some(far) = capture_far {
        camera.far = far;
    }
    camera.set_explicit_pose(eye, explicit_target);
    let mut parked_aircraft = None;
    let aircraft = if let Some(chase) = flight_chase {
        let mut plane = if let Some(runway) = world.fbm_terrain().and_then(|t| t.dirt_runway()) {
            aircraft::Aircraft::park_on_runway(&world, &mut camera, runway, flight_aircraft)
                .ok_or("unable to place aircraft on the graded runway")?
        } else if flight_parked {
            aircraft::Aircraft::park_as(&world, &mut camera, flight_aircraft)
                .ok_or("no suitable parking spot near spawn; pick another --start-xz or seed")?
        } else {
            if eye.is_none() {
                camera.position.y += flight_altitude.unwrap_or(320.);
                if let Some(heading) = flight_heading {
                    camera.yaw = (180. - heading).to_radians();
                    camera.pitch = 0.;
                } else if let Some(source) = world
                    .fbm_terrain()
                    .filter(|t| t.params().recipe == frontier_world::FbmRecipe::Eroded)
                {
                    // Ground-level screening can pick a ridge that fills the
                    // airborne view. Judge visibility at the actual altitude.
                    let (yaw, _, nearby_high) = terrain::seeded_heading_at_height(
                        source,
                        camera.position.x,
                        camera.position.z,
                        camera.position.y,
                        true,
                    );
                    camera.yaw = yaw;
                    if flight_altitude.is_none() {
                        camera.position.y = camera.position.y.max(nearby_high + 65.);
                    }
                    camera.pitch = 0.;
                }
            }
            aircraft::Aircraft::enter_as(&world, &mut camera, flight_aircraft)
        };
        plane.set_wind(flight_wind);
        if rolling_terrain
            && (capture.is_none() || flight_aircraft == aircraft_model::ModelKind::Da62)
        {
            plane.enable_damage();
        }
        plane.radar.equipped = airborne_radar;
        if flight_walkup {
            let (pose, walker) = plane
                .step_out(&world, camera)
                .ok_or("both cabin doors are obstructed at spawn")?;
            parked_aircraft = Some((plane, pose));
            camera = walker;
            visual_settings.walking = true;
            None
        } else {
            if chase {
                plane.toggle_view(&mut camera, &world);
            }
            Some(plane)
        }
    } else {
        None
    };
    let world_weather = weather_config
        .map(|config| {
            let [x, z] = config.center.unwrap_or(start_xz);
            world_weather::Session::new(&world, config, DVec3::new(x, 0., z), capture.is_none())
        })
        .transpose()?;
    let solar = frontier_runtime::weather::SolarClock::new(
        visual_settings.clock_start,
        visual_settings.day_length,
    );
    let weather_clock = world_weather::Clock::new(
        world_weather
            .as_ref()
            .map_or(visual_settings.clock_start, |weather| {
                weather.frame().current.time
            }),
        world_weather
            .as_ref()
            .map_or(solar, |weather| weather.frame().solar),
    );
    visual_settings.celestial = visual_settings.day_night.then(|| {
        world_weather.as_ref().map_or_else(
            || celestial::Light::at(weather_clock.solar_day()),
            |weather| weather.frame().sky_light(&weather_clock),
        )
    });
    let mut page_stream = None;
    let mut page_initial = None;
    if scene.starts_with("pages") {
        camera.far = capture_far.unwrap_or(300. * page_spacing as f32);
        if camera.far as f64 > page_terrain::guaranteed_radius(page_spacing) {
            return Err(format!("page experiment far {}m exceeds guaranteed finite coverage {}m; increase --page-spacing",camera.far,page_terrain::guaranteed_radius(page_spacing)).into());
        }
        let prepared = hybrid_initial
            .as_ref()
            .expect("pages require hybrid native ownership");
        let mut pages =
            page_terrain::Stream::new(world.fbm_terrain().unwrap().clone(), page_spacing);
        pages.request(
            prepared.native.center,
            world.revision(),
            prepared.native.revision,
        );
        let started = Instant::now();
        loop {
            if let Some(cover) = pages.poll() {
                page_initial = Some(cover);
                break;
            }
            if started.elapsed().as_secs() > 120 {
                return Err("initial source pages timed out".into());
            }
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        eprintln!(
            "initial source pages ready in {:.1}ms; spacing={}m, finite guaranteed radius={}m",
            started.elapsed().as_secs_f64() * 1000.,
            page_spacing,
            page_terrain::guaranteed_radius(page_spacing)
        );
        terrain_prepare_ms += started.elapsed().as_secs_f64() * 1000.;
        page_stream = Some(pages);
    }
    if let Some(directory) = rolling_walk_frames {
        return rolling_walk::capture(
            &world,
            camera,
            &visual_settings,
            width,
            height,
            frame_limit.unwrap_or(240),
            route_step,
            route_speed.unwrap_or(1.45),
            route,
            &directory,
        );
    }
    if let Some(path) = capture {
        if std::env::var_os("FRONTIER_DESKTOP_SURVEY").is_some() {
            let strip = world.fbm_terrain().and_then(|t| t.dirt_runway()).ok_or("No runway")?;
            let [x,z] = strip.center_m();
            let center = DVec3::new(x,strip.height_m(),z);
            let (axis,side) = if strip.along_x() {(DVec3::X,DVec3::Z)} else {(DVec3::Z,DVec3::X)};
            let at = center - axis * 2380. + side * 215. + DVec3::Y * 220.;
            camera.set_explicit_pose(Some(at.to_array()),Some((center-axis*1800.).to_array()));
        }
        if std::env::var("FRONTIER_CAPTURE_DIAGNOSTICS").as_deref() == Ok("1")
            && (appearance_method::debug_view() != 0
                || !capture_linear
                || msaa != 1
                || visual_settings.atmosphere
                || visual_settings.terrain_shadows)
        {
            return Err("diagnostic capture set requires normal view, --capture-linear --msaa 1, atmosphere/shadows off".into());
        }
        let initial = if rolling_terrain && !highlands {
            native_lattice::start_initial_window(&world, camera, &visual_settings)
        } else {
            None
        };
        let instance = wgpu::Instance::new(&wgpu::InstanceDescriptor::default());
        let mut gpu = pollster::block_on(Gpu::new(
            &instance,
            None,
            capture_linear.then_some(wgpu::TextureFormat::Rgba32Float),
            &mesh,
            msaa,
            voxel_filter,
            !capture_linear && (visual_settings.module_flora || params.recipe == frontier_world::FbmRecipe::Alpine),
        ))?;
        gpu.init_summary_contention(&world)?;
        gpu.volume_owner = world.topology_base_cells().is_some();
        if let Some(snapshot) = &brick_initial {
            gpu.install_bricks(snapshot, brick_skip_mode(&renderer))?;
        }
        if let Some(data) = &terrain_data {
            if surface_layout == "quadtree" {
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
                terrain.upload(&gpu.queue, data);
                gpu.terrain = Some(terrain);
            }
        }
        if let Some(prepared) = hybrid_initial.take() {
            gpu.init_hybrid(prepared)?;
        }
        if let Some(cover) = page_initial.take() {
            gpu.init_pages(&cover);
        }
        gpu.configure_visuals(&world, &visual_settings);
        if std::env::var_os("FRONTIER_FLYOVER_PIPE").is_some() {
            if !highlands || project.is_some() || capture_linear || world_weather.is_some() {
                return Err("flyover requires a generated Highlands still, weather off".into());
            }
            return flyover::run(&mut gpu, camera, &path, width, height);
        }
        gpu.set_aircraft_pose(&world, aircraft.as_ref(), parked_aircraft.as_ref(), camera);
        if let Some(weather) = &world_weather {
            let frame = weather.frame();
            if let (Some(model), Some(plane)) = (&mut gpu.airframe, &aircraft) {
                let pose = plane.exterior_pose().unwrap_or(camera);
                let image = frontier_runtime::weather::radar::render(
                    Some(&frame.current),
                    frame.mosaic.as_deref(),
                    frontier_runtime::weather::radar::Request {
                        position: pose.position,
                        yaw: pose.yaw,
                        controls: plane.radar,
                    },
                    flight_wind,
                );
                model.update_weather_radar(&gpu.queue, Some(Arc::new(image)), frame.current.time);
            }
            gpu.weather_frame = Some(frame);
            gpu.weather_fraction = 1.;
        }
        if rolling_terrain {
            gpu.init_rolling_primed(&world, camera, initial, [width, height])?;
            gpu.settle_naadf(&world, camera)?;
        }
        if let Some(view) = &mut adaptive_view {
            if visual_settings.naadf_enabled {
                view.poll(&mut gpu, camera, width, height)?;
                gpu.settle_naadf(&world, camera)?;
                view.set_naadf_owner(gpu.naadf.as_ref().and_then(|n| n.desired_owner()));
            }
            view.settle(&mut gpu, camera, width, height, capture_unresolved)?;
        }
        if gpu
            .pages
            .as_ref()
            .is_some_and(|p| !p.contains(camera.position, camera.far))
        {
            return Err(
                "initial page experiment finite cover cannot cover requested camera/far".into(),
            );
        }
        let display = aircraft
            .as_ref()
            .map_or(camera, |plane| plane.display_camera(camera));
        let vegetation_camera = if visual_settings.exact_vegetation {
            display
        } else {
            camera
        };
        gpu.settle_vegetation(&world, vegetation_camera, width, height)?;
        gpu.settle_naadf(&world, camera)?;
        if red_pickaxe && aircraft.is_none() {
            let mining = mining::Mining::new(true);
            gpu.update_mining(Some(&mining), display, width as f32 / height as f32, true, Instant::now());
        }
        // Time only visibility, including uploads and queue completion.
        // Never charge PNG encoding, readback or aircraft setup to terrain.
        if let (Some(scene), Ok(value)) = (&gpu.highlands, std::env::var("FRONTIER_RANGE_BENCH")) {
            let frames = value.parse::<usize>()?;
            if !(1..=200).contains(&frames) {
                return Err("FRONTIER_RANGE_BENCH must be 1..=200".into());
            }
            gpu.device.poll(wgpu::Maintain::Wait);
            let step = std::env::var("FRONTIER_RANGE_STEP_M").unwrap_or_default();
            let step = if step.is_empty() { 0. } else { step.parse::<f64>()? };
            if !step.is_finite() || step.abs() > 1000. {
                return Err("Invalid survey step".into());
            }
            let turn = std::env::var("FRONTIER_RANGE_TURN_DEG")
                .map_or(Ok(0.), |v| v.parse::<f32>())?;
            if !turn.is_finite() || turn.abs() > 180. {
                return Err("Invalid survey turn".into());
            }
            let mut pose = display;
            for frame in 0..frames {
                pose.position.x = display.position.x + step * frame as f64;
                pose.yaw = display.yaw + turn.to_radians() * frame as f32;
                let start = Instant::now();
                let mut encoder = gpu.device.create_command_encoder(&Default::default());
                scene.encode(&gpu, &mut encoder, pose, [width, height], None, None)?;
                gpu.queue.submit([encoder.finish()]);
                gpu.device.poll(wgpu::Maintain::Wait);
                eprintln!("visibility frame={frame} ms={:.3}", start.elapsed().as_secs_f64() * 1000.);
            }
        }
        gpu.capture(&world, &display, &path, width, height)?;
        if let (Some(scene), Some(file)) = (&gpu.highlands, std::env::var_os("FRONTIER_RANGE_HITS")) {
            scene.save_hits(&gpu, std::path::Path::new(&file))?;
        }
        let metadata_path = path.with_extension("capture.json");
        let mut metadata = std::fs::read_to_string(&metadata_path)?;
        metadata.pop(); // capture writes exactly one JSON object.
        if let Some(session) = &world_weather {
            metadata.push_str(&format!(
                ",\"world_weather\":{}",
                session.frame().report(display.position)
            ));
        }
        let bounds = if scene == "fixture" {
            ",\"native_min_cell\":[-128,-32,-128],\"native_size_cells\":[256,224,256]"
        } else {
            ""
        };
        let source_version = world
            .fbm_terrain()
            .map_or(frontier_world::SOURCE_VERSION, |source| {
                source.source_version()
            });
        // --renderer selects a fixture backend and defaults to "mesh" even
        // when the active terrain pipeline is the native voxel lattice.
        let renderer = if world.is_empty_source() {
            "volumetric-authored"
        } else if highlands {
            "volumetric-highlands"
        } else if gpu.rolling.as_ref().is_some_and(|r| r.lattice.is_some()) {
            "native-lattice"
        } else {
            renderer.as_str()
        };
        if world.is_empty_source() || highlands {
            let recipe = if world.is_empty_source() {
                "Empty"
            } else {
                frontier_world::highlands::source_name()
            };
            metadata.push_str(&format!(",\"seed\":{seed},\"scene\":{scene:?},\"renderer\":{renderer:?},\"source_version\":{source_version},\"edit_revision\":{}{bounds},\"terrain_recipe\":\"{recipe}\",\"appearance_version\":{},\"surface_layout\":\"volume\",\"view_levels\":1}}", world.revision(), world.fbm_terrain().map_or(0, |source| source.appearance_version())));
        } else {
            metadata.push_str(&format!(",\"seed\":{seed},\"scene\":{scene:?},\"renderer\":{renderer:?},\"source_version\":{source_version},\"edit_revision\":{}{bounds},\"terrain_recipe\":\"{:?}\",\"horizontal_scale_m\":{},\"amplitude_m\":{},\"octaves\":{},\"roughness\":{},\"appearance_version\":{},\"surface_layout\":{surface_layout:?},\"view_levels\":{view_levels}}}", world.revision(), params.recipe, params.horizontal_scale, params.amplitude, params.octaves, params.roughness, world.fbm_terrain().map_or(0, |source| source.appearance_version())));
        }
        metadata.pop();
        metadata.push_str(&format!(
            ",{}}}",
            renderer_appearance_json(&world, adaptive_view.is_some())
        ));
        if let Some(pages) = &gpu.pages {
            metadata.pop();
            metadata.push_str(&format!(
                ",\"page_experiment\":{}}}",
                pages.json(
                    page_stream
                        .as_ref()
                        .map_or(Default::default(), |s| s.stats()),
                    gpu.terrain
                        .as_ref()
                        .map_or(0, |t| t.resident_buffer_bytes())
                )
            ));
        }
        if let Some(view) = &adaptive_view {
            metadata.pop();
            let distant_geometry = if world.topology_base_cells().is_some() {
                "surface"
            } else {
                adaptive_geometry::distant_voxels::Mode::current().label()
            };
            metadata.push_str(&format!(
                ",\"distant_geometry\":{distant_geometry:?},\"adaptive\":{}}}",
                view.json()
            ));
        }
        std::fs::write(metadata_path, &metadata)?;
        if std::env::var("FRONTIER_CAPTURE_DIAGNOSTICS").as_deref() == Ok("1") {
            let view = adaptive_view
                .as_ref()
                .ok_or("diagnostic set requires adaptive terrain")?;
            let directory = path.parent().unwrap_or(Path::new("."));
            for (name, mode) in [
                ("lod", 1u32),
                ("normals", 2),
                ("flat", 3),
                ("paint", 4),
                ("blend", 5),
                ("raw-light", 6),
                ("material", 7),
                ("profile", 8),
            ] {
                let adaptive = gpu
                    .adaptive
                    .as_mut()
                    .ok_or("missing adaptive diagnostic renderer")?;
                adaptive.set_debug_view(mode);
                adaptive.prepare(
                    &gpu.device,
                    &gpu.queue,
                    &camera,
                    width,
                    height,
                    &view.owners,
                    view.pixel_error,
                );
                let destination = directory.join(format!("{name}.png"));
                gpu.capture(&world, &camera, &destination, width, height)?;
                let mut diagnostic =
                    metadata.replace("\"debug_view\":0", &format!("\"debug_view\":{mode}"));
                for version in [2, 3, 4, 6] {
                    diagnostic = diagnostic.replace(
                        &format!("\"render_appearance_version\":{version}"),
                        "\"render_appearance_version\":5",
                    );
                }
                diagnostic.pop();
                diagnostic.push_str(",\"diagnostic_geometry_frozen\":true}");
                std::fs::write(destination.with_extension("capture.json"), diagnostic)?;
            }
        }
        return Ok(());
    }
    // Initialize the platform input connection on the main thread before
    // restoring play sessions or starting persistent waterfall work. Keep
    // windowless captures above this point independent of X11.
    // Fresh expeditions have their own F5/F9 slot. Only play_path triggers
    // automatic load and exit save. Keep captures and benchmarks independent.
    let autosave_expedition = std::env::var("FRONTIER_EXPEDITION_SAVE").as_deref() == Ok("1");
    let expedition_slot = if mining_enabled && mining::expedition_enabled() && project.is_none()
        && frame_limit.is_none() && seconds.is_none() && report_path.is_none()
        && capture.is_none() && capture_on_exit.is_none() && !benchmark_input_lock
    {
        walking::save::expedition_path(&world, autosave_expedition)
    } else { None };
    let play_path = std::env::var_os("FRONTIER_WORLD_SAVE").map(std::path::PathBuf::from)
        .or_else(|| expedition_slot.clone().filter(|_| autosave_expedition));
    if play_path.is_some() {
        eprintln!("Play startup pid={} opening platform input", std::process::id());
    }
    let event_loop = EventLoop::new()?;
    if play_path.is_some() {
        eprintln!("Play startup platform input ready");
    }
    let now = Instant::now();
    let adaptive_route_started =
        adaptive_view.is_none() && !(rolling_terrain && adaptive_wait_quality);
    let mut mining = project.as_mut().and_then(|host| host.restored_mining.take())
        .or_else(|| mining_enabled.then(|| mining::Mining::new(red_pickaxe)));
    if benchmark_input_lock && world.is_highlands()
        && (mining::conure_enabled() || mining::has_walkers() || mining::koi_enabled() || mining::expedition_enabled())
    {
        // Explicit companion previews also run under replay input lock.
        mining.get_or_insert_with(Default::default);
    }
    if mining::bombs_enabled() && mining.is_some() {
        eprintln!("Earth bombs enabled. Click to capture input. G throws, G again detonates early.");
    }
    if let Some(live) = &mut live_water {
        let saved = live.saved_bodies();
        if !saved.is_empty() {
            for body in &mut *saved { body.restored(&world); }
            mining.get_or_insert_with(Default::default).detached.append(saved);
        }
    }
    let mut viewer = Viewer {
        project,
        rolling_terrain,
        aircraft,
        parked_aircraft,
        flight_aircraft,
        flight_wind,
        airborne_radar,
        world_weather,
        weather_clock,
        flight_audio: Default::default(),
        destruction: destruction::Scene::interactive(),
        live_water,
        play_water: (rolling_terrain && visual_settings.native_lattice && !live_water_enabled)
            .then(play_water::Interactions::default),
        player_edit: player_edit::PlayerEdit::new(player_edit_enabled, hand),
        mining,
        voyage: None,
        rowing: None,
        skipping: None,
        #[cfg(feature = "skip-camera-replay")]
        skip_eyes: Vec::new(),
        queued_player_action: None,
        visual_settings,
        torch_check_revision: None,
        settings_ui: None,
        atmosphere: None,
        visual_menu_enabled,
        visual_started: now,
        display_frame_ms: 0.,
        throughput: Default::default(),
        resource_checked: Instant::now() - std::time::Duration::from_secs(2),
        resource_available_mib: None,
        resource_process_mib: None,
        resource_pressure: false,
        visual_build_mib: adaptive_build_mib,
        visual_disk_cache,
        visual_disk_mib: adaptive_disk_mib,
        adaptive_view,
        adaptive_route_quality: Default::default(),
        adaptive_route_started,
        adaptive_wait_quality,
        last_preparation_present: None,
        benchmark_input_lock: benchmark_input_lock || adaptive_wait_quality,
        record_frames: std::env::var_os("FRONTIER_RECORD_FRAMES").map(PathBuf::from),
        pick_replay: false,
        control_trace: control_trace::Trace::open(benchmark_input_lock)?,
        fixed_replay: benchmark_input_lock && !route_realtime
            && std::env::var("FRONTIER_FIXED_REPLAY").as_deref() == Ok("1"),
        benchmark_flight,
        route_frame_origin: 0,
        renderer,
        surface_layout,
        brick_initial,
        gpu_probe: None,
        pending_teleport: None,
        teleport_destinations: if teleport_test {
            [
                [512., 0.],
                [camera.position.x, camera.position.z],
                [512., 0.],
                [512., 0.],
            ]
            .into()
        } else {
            Default::default()
        },
        next_teleport_seconds: 2.,
        teleport_count: 0,
        teleport_last_ms: 0.,
        teleport_start_jobs: 0,
        teleport_start_upload: 0,
        teleport_records: Vec::new(),
        edit_test: edit_test.then(EditTest::default),
        edit_published_count: 0,
        edit_build_ms: 0.,
        edit_input_to_publish_ms: 0.,
        edit_records: Vec::new(),
        mesh: Some(mesh),
        window: None,
        surface: None,
        gpu: None,
        config: None,
        depth: None,
        multisample: None,
        sample_count: msaa,
        voxel_filter,
        initial_camera: camera,
        camera,
        walking: Default::default(),
        mine_slot: None,
        throw_started: None,
        frame_trace: Default::default(),
        shadow_trace: Default::default(),
        terrain_data,
        hybrid_initial,
        page_initial,
        page_stream,
        page_pending: None,
        page_spacing,
        hybrid_stream,
        fbm,
        hybrid: scene == "hybrid"
            || scene == "hybrid-topology"
            || scene.starts_with("adaptive")
            || scene.starts_with("pages"),
        route,
        uncapped,
        warmup,
        route_step,
        route_speed: route_speed.unwrap_or(if fbm {
            80.
        } else if scene.starts_with("hybrid")
            || scene.starts_with("adaptive")
            || scene.starts_with("pages")
        {
            3.
        } else {
            2.
        }),
        route_realtime,
        route_started: now,
        terrain_streamer,
        terrain_static,
        terrain_uploads: 0,
        terrain_upload_bytes: 0,
        terrain_upload_ms: 0.,
        terrain_prepare_ms,
        terrain_center_lag_max_m: 0.,
        terrain_center_lag_end_m: 0.,
        keys: HashSet::new(),
        wildlife_lens: Default::default(),
        grabbed: false,
        cockpit_cursor: false,
        pointer: None,
        minimized: false,
        last_frame: now,
        scene_time: Default::default(),
        scene_cost: [0.; 8],
        peak_scene_cost: [0.; 8],
        measure_scene: report_path.is_some(),
        input_wait: Default::default(),
        presentation: Default::default(),
        fps_start: now,
        frames: 0,
        capture_number: 0,
        error: None,
        width,
        height,
        frame_limit,
        seconds,
        total_frames: 0,
        stats: frontier_runtime::FrameStats::new(10000),
        draw_encode_frames: DrawEncodeFrames::new(),
        world,
        pending_edit: None,
    };
    let water_path = std::env::var_os("FRONTIER_WATER_SAVE").map(std::path::PathBuf::from);
    // Reproduce holding the repeat button, with no synthetic edits, impulses
    // or hidden tool replacements. Keep input replays isolated from player saves.
    if std::env::var("FRONTIER_PICK_REPLAY").as_deref() == Ok("1") {
        if !viewer.fixed_replay || !viewer.rolling_terrain || !viewer.visual_settings.native_lattice
            || play_path.is_some() || water_path.is_some() || viewer.live_water.is_some()
            || viewer.aircraft.is_some() || viewer.mining.is_some()
            || std::env::var("FRONTIER_WAVE_RAFT").as_deref() == Ok("1")
        {
            return Err("FRONTIER_PICK_REPLAY needs fixed native playback without a save or raft".into());
        }
        viewer.pick_replay = true;
        viewer.mining = Some(mining::Mining::new(true));
    }
    if std::env::var("FRONTIER_WAVE_RAFT").as_deref() == Ok("1") {
        if play_path.is_some() || water_path.is_some() || viewer.play_water.is_none()
            || !matches!(viewer.world.seed(), 7 | 83) || !play_water::physical_surface(&viewer.world)
        {
            return Err("The raft fixture needs tools/waves_63.sh without a save".into());
        }
        let pivot = Cell::from_meters(if viewer.world.seed() == 7 {
            [0., 0., -1346.]
        } else {
            [-11004., 101.75, -28156.]
        });
        let raft = voxel_waves::raft(pivot);
        if !raft.voxels.iter().all(|v| {
            let c = v.cell;
            viewer.world.material(c) == Material::Air
                && viewer.world.contains_water(Cell { y: c.y - 1, ..c })
        }) {
            return Err("The raft fixture needs open water at the selected spawn".into());
        }
        viewer.mining.get_or_insert_with(Default::default)
            .ingest_detached(vec![raft], Vec3::ZERO, viewer.world.seed());
    }
    if shared_world::enabled() && (!physics::enabled() || !boarding::enabled()
        || play_path.is_none() || viewer.benchmark_input_lock || viewer.route != frontier_runtime::routes::Route::Stationary
        || viewer.world.seed() != (if highlands {8} else {19}) || viewer.aircraft.is_some() || viewer.parked_aircraft.is_some()
        || !play_water::physical_surface(&viewer.world) || !ocean::coastal()
        || std::env::var_os("FRONTIER_ROWBOAT").is_some()) {
        return Err("Use tools/world_64.sh with interactive seed 19 and native water".into());
    }
    if play_path.is_some() || (physics::enabled() && viewer.mining.is_some()
        && viewer.play_water.is_some() && water_path.is_none() && viewer.live_water.is_none()
        && !viewer.fixed_replay)
    {
        if water_path.is_some() || viewer.live_water.is_some() || viewer.play_water.is_none() || (viewer.mining.is_none() && !viewer.fixed_replay) {
            return Err("FRONTIER_WORLD_SAVE needs native play without separate water saves or the discrete driver".into());
        }
        let slot = play_path.as_deref().or(expedition_slot.as_deref());
        viewer.mine_slot = Some(walking::save::Slot::new(&viewer.world, viewer.camera, red_pickaxe, slot));
        if play_path.is_some() {
            viewer.load_mine(false)?;
            if shared_world::enabled() && viewer.rowing.is_none() {
                let (mut boat, pieces) = rowboat::Boat::from_launch(false)?;
                if highlands {
                    boat.launch_highlands(&viewer.world)?;
                } else {
                    boat.launch_river(&viewer.world)?;
                }
                let mut models = mining::Mining::default();
                models.ingest_detached(pieces, Vec3::ZERO, viewer.world.seed());
                viewer.rowing = Some((boat,models));
                viewer.park_aircraft_on_strip()?;
                viewer.set_walking(false);
            }
        }
    }
    if let (Some(path), Some(water)) = (&water_path, &mut viewer.play_water) {
        water.voxels.start_session(&viewer.world, path)?;
    }
    if let Ok(value) = std::env::var("FRONTIER_SURF") {
        if value != "0" && value != "1" {
            if play_path.is_some() || water_path.is_some() || viewer.mining.is_some()
                || !play_water::physical_surface(&viewer.world)
                || std::env::var("FRONTIER_OCEAN").as_deref() == Ok("0") {
                return Err("Surf preview requires an unedited ocean without player saves".into());
            }
            let water = viewer.play_water.as_mut().ok_or("Surf requires the native renderer")?;
            water.motion.shore = Some(shore::Shore::new(&viewer.world, &value)?);
        }
    }
    // The original seed puts the launch 115 m inside rock in Highlands.
    let open_ocean = ocean_launch.is_some() || viewer.world.seed() == if highlands { 8 } else { 7 };
    if let Ok(mode) = std::env::var("FRONTIER_ROWBOAT") {
        let river = !highlands && mode=="river" && viewer.world.seed()==19;
        if !(river || (matches!(mode.as_str(), "head" | "beam") && open_ocean))
            || viewer.play_water.is_none() || !play_water::physical_surface(&viewer.world)
            || play_path.is_some() || water_path.is_some() || viewer.mining.is_some()
            || viewer.aircraft.is_some() || std::env::var("FRONTIER_OCEAN").as_deref()==Ok("0")
            || !ocean::coastal() || (!river && viewer.camera.position.distance(ocean_launch.unwrap_or(DVec3::new(0.,0.,-5500.)))>15.) {
            return Err("Use tools/rowboat_63.sh or tools/hull_64.sh without player saves".into());
        }
        let (mut boat, pieces) = rowboat::Boat::from_launch(mode=="beam")?;
        if let Some(p) = ocean_launch {
            boat.launch_at_sea(p);
        } else if river {
            boat.launch_river(&viewer.world)?;
        } else if boat.trial() && woodland_volume::render_option("FRONTIER_HULL_BEACH", false) {
            boat.launch_beach(&viewer.world)?;
        }
        let mut models = mining::Mining::default();
        models.ingest_detached(pieces, Vec3::ZERO, viewer.world.seed());
        viewer.rowing = Some((boat, models));
    }
    if jet_trial || sail_trial {
        if !open_ocean || viewer.play_water.is_none() || !play_water::physical_surface(&viewer.world)
            || viewer.rowing.is_some() || viewer.aircraft.is_some() || viewer.mining.is_some()
            || !ocean::coastal() || shared_world::enabled() || !physics::enabled()
            || (jet_trial && sail_trial) || std::env::var_os("FRONTIER_SKIP_TRIAL").is_some() {
            return Err("Use tools/jetski_64.sh or tools/constitution_64.sh for the open ocean".into());
        }
        viewer.voyage = Some(frigate::Trial::new(&viewer.world, jet_trial, &mut viewer.camera, ocean_launch));
    }
    if let Ok(mode) = std::env::var("FRONTIER_SKIP_TRIAL") {
        if !matches!(mode.as_str(), "flat" | "steep" | "round" | "slow" | "nospin")
            || !open_ocean || viewer.play_water.is_none() || !play_water::physical_surface(&viewer.world)
            || viewer.rowing.is_some() || play_path.is_some() || water_path.is_some()
            || viewer.mining.is_some() || viewer.aircraft.is_some()
            || viewer.camera.position.distance(DVec3::new(0., 0., -5500.)) > 15. {
            return Err("Use tools/skip_63.sh to launch the open ocean stone trial".into());
        }
        viewer.skipping = Some(falling_body::skip_trial::Trial::new(&mode));
        #[cfg(feature = "skip-camera-replay")]
        if let Some(path) = std::env::var_os("FRONTIER_SKIP_EYES") {
            if !viewer.fixed_replay || viewer.warmup != 0 {
                return Err("Eye replay requires a locked throw with no warmup".into());
            }
            for row in std::fs::read_to_string(path)?.lines() {
                let mut cols = row.split_whitespace();
                let mut next = || -> Result<f64> { Ok(cols.next().ok_or("missing eye value")?.parse()?) };
                let eye = DVec3::new(next()?, next()?, next()?);
                if !eye.is_finite() || cols.next().is_some() {
                    return Err("expected three finite eye coordinates".into());
                }
                viewer.skip_eyes.push(eye);
            }
            if viewer.skip_eyes.len() != 270 {
                return Err("Expected 270 eyes for the fixed stone throw".into());
            }
        }
    }
    if play_path.is_some() {
        eprintln!("Play session ready. Creating window and graphics device.");
    }
    event_loop.run_app(&mut viewer)?;
    if let Some(water) = &mut viewer.play_water {
        water.voxels.finish_frame(&mut water.falls);
    }
    if viewer.error.is_none() {
        if let Some(trace) = &mut viewer.control_trace {
            trace.close()?;
        }
    }
    if let Some(trial) = &viewer.skipping { trial.report(); }
    if let Some(voyage) = &viewer.voyage { eprintln!("{}", voyage.status()); }
    if let Some((boat, _)) = &viewer.rowing { eprintln!("{}", boat.summary()); }
    if let Some(shore) = viewer.play_water.as_ref().and_then(|w| w.motion.shore.as_ref()) {
        shore.report();
    }
    if play_path.is_some() && viewer.error.is_none() {
        viewer.save_mine(false)?;
    }
    if let (Some(path), Some(water)) = (&water_path, &viewer.play_water) {
        if viewer.error.is_none() { water.voxels.save_session(&viewer.world, path)?; }
    }
    if let Some(live) = &mut viewer.live_water {
        let loose = live.take_released_bodies();
        if !loose.is_empty() {
            viewer.mining.get_or_insert_with(Default::default).ingest_detached(loose,Vec3::ZERO,viewer.world.seed());
        }
        if let Some(mining)=&mut viewer.mining {
            mining.finish_pending(&mut viewer.world)?;
            std::mem::swap(live.saved_bodies(), &mut mining.detached);
        }
        let saved = live.save(&mut viewer.world);
        if let Some(mining)=&mut viewer.mining {
            std::mem::swap(live.saved_bodies(), &mut mining.detached);
        }
        saved?;
    }
    let route_elapsed_seconds = if viewer.adaptive_route_started {
        viewer.route_started.elapsed().as_secs_f64()
    } else {
        0.
    };
    if let Some(path) = capture_on_exit {
        let display = viewer.display_camera();
        if let (Some(gpu), Some(config)) = (&mut viewer.gpu, &viewer.config) {
            if viewer.live_water.is_some() {
                gpu.settle_naadf(
                    viewer
                        .live_water
                        .as_ref()
                        .and_then(|v| v.static_world())
                        .unwrap_or(&viewer.world),
                    viewer.camera,
                )?;
                if let Some((origin, dimensions, generation, states)) =
                    viewer.live_water.as_ref().and_then(|v| v.dynamic_water())
                {
                    if let Some(mut experiment) = gpu.naadf.take() {
                        experiment
                            .set_dynamic_water(gpu, origin, dimensions, generation, states)?;
                        gpu.naadf = Some(experiment);
                    }
                }
            }
            gpu.capture_viewport(&viewer.world, viewer.camera, display, &path, config.width, config.height,
                viewer.play_water.as_ref())?;
            if let Some(adaptive) = &viewer.adaptive_view {
                let metadata_path = path.with_extension("capture.json");
                let mut metadata = std::fs::read_to_string(&metadata_path)?;
                metadata.pop();
                metadata.push_str(&format!(
                    ",\"scene\":{scene:?},\"seed\":{seed},\"adaptive\":{},{}}}",
                    adaptive.json(),
                    renderer_appearance_json(&viewer.world, true),
                ));
                std::fs::write(metadata_path, metadata)?;
                if !adaptive.quality_ready {
                    eprintln!(
                        "interactive diagnostic capture has unresolved adaptive quality: {}",
                        adaptive.json()
                    );
                }
            }
        }
    }
    eprintln!(
        "frame intervals (includes presentation; not isolated GPU timing): {:?}",
        viewer.stats.summary()
    );
    if let Some(path) = report_path {
        let report = frontier_runtime::benchmark::BenchmarkReport {
            scene: scene.clone(),
            seed,
            route: format!("{:?}", route),
            output_width: viewer.config.as_ref().map_or(width, |c| c.width),
            output_height: viewer.config.as_ref().map_or(height, |c| c.height),
            adapter: viewer
                .gpu
                .as_ref()
                .map(|g| g.adapter_info.clone())
                .unwrap_or_default(),
            vsync: !uncapped,
            warmup_frames: warmup,
            frames: viewer.stats.summary(),
            isolated_gpu_ms: viewer
                .gpu_probe
                .as_ref()
                .and_then(|p| p.stats.summary().p50_ms),
            used_memory_bytes: None,
            committed_memory_bytes: None,
        };
        let mut json = report.to_json();
        json.pop();
        json.push_str(&format!(
            ",\"shadow_inspector\":{}}}",
            viewer.shadow_trace.json()
        ));
        json.pop();
        json.push_str(&format!(
            ",\"process_memory\":{}}}",
            playability::process_memory_json()
        ));
        json.pop();
        json.push_str(&format!(",\"benchmark_interrupted\":{},\"benchmark_failed\":{},\"benchmark_requested_seconds\":{},\"benchmark_requested_frames\":{}}}",viewer.error.as_deref().is_some_and(|e|e.starts_with("benchmark interrupted")),viewer.error.is_some(),seconds.map_or("null".into(),|v|v.to_string()),frame_limit.map_or("null".into(),|v|v.to_string())));
        if let Some(view) = &viewer.adaptive_view {
            json.pop();
            json.push_str(&format!(
                ",\"adaptive\":{},\"distant_geometry\":{:?},\"adaptive_wait_quality\":{},\"adaptive_route_quality\":{},\"adaptive_preparation_policy\":\"{}\",\"benchmark_input_lock\":{}}}",
                view.json(),
                if viewer.world.topology_base_cells().is_some() {
                    "surface"
                } else {
                    adaptive_geometry::distant_voxels::Mode::current().label()
                },
                viewer.adaptive_wait_quality,
                viewer.adaptive_route_quality.json(),
                if viewer.benchmark_input_lock && viewer.visual_settings.naadf_enabled {"wait_for_naadf_snapshot_and_requested_raster_quality"} else if viewer.adaptive_wait_quality {"clear1Hz_poll20Hz_until_refinement_reserve"} else {"normal_interactive_rendering"},
                viewer.benchmark_input_lock
            ));
        }
        json.pop();
        let number = |x: Option<f64>| x.map_or("null".into(), |v| v.to_string());
        let volumetric = viewer.world.is_empty_source() || viewer.world.is_highlands();
        let recipe = if viewer.world.is_empty_source() {
            "Empty".to_owned()
        } else if viewer.world.is_highlands() {
            frontier_world::highlands::source_name().to_owned()
        } else {
            format!("{:?}", params.recipe)
        };
        json.push_str(&format!(
            ",\"terrain_recipe\":\"{}\",\"appearance_version\":{},{}}}",
            recipe,
            viewer
                .world
                .fbm_terrain()
                .map_or(0, |source| source.appearance_version()),
            renderer_appearance_json(&viewer.world, viewer.adaptive_view.is_some()),
        ));
        json.pop();
        json.push_str(&format!(",\"source\":{{\"version\":{},\"native_voxel_m\":{},\"horizontal_scale_m\":{},\"amplitude_m\":{},\"octaves\":{},\"roughness\":{}}},\"representation\":{{\"name\":\"{}\",\"surface_only\":{},\"fixed_center\":{},\"half_extent_m\":{},\"finest_spacing_m\":{},\"levels\":{},\"triangles\":{},\"gpu_page_bytes\":{}}},\"route_height_policy\":\"FBM proxy routes clamp to canonical surface +10m; hybrid routes clamp +1.7m; freefly unconstrained\",\"route_step_seconds\":{},\"camera_start\":{{\"position\":[{},{},{}],\"yaw\":{},\"pitch\":{}}}}}",
            viewer.world.fbm_terrain().map_or(frontier_world::SOURCE_VERSION, |source| source.source_version()),voxel_size(),number((!volumetric).then_some(params.horizontal_scale as f64)),number((!volumetric).then_some(params.amplitude as f64)),number((!volumetric).then_some(params.octaves as f64)),number((!volumetric).then_some(params.roughness as f64)),
            if viewer.world.is_empty_source() {"volumetric_authored_native"} else if viewer.world.is_highlands() {"volumetric_highlands_native_3d_fbm"} else if viewer.visual_settings.native_detail {"multiscale_relief_exact_native_voxel_columns"} else if viewer.visual_settings.native_lattice {"fixed_lattice_exact_native_voxel_columns"} else if rolling_terrain {"rolling_meshless_heightfield_and_exact_voxel_columns"} else if scene.starts_with("pages") {"bounded_uniform_reusable_gpu_source_pages_with_native_collar"} else if scene.starts_with("adaptive") {"adaptive_pooled_canonical_clusters"} else if fbm {if viewer.surface_layout=="quadtree" {"bounded_adaptive_quadtree_probe"} else if terrain_static {"experimental_static_nested_surface_grids"} else {"experimental_moving_nested_surface_grids"}} else if scene.starts_with("hybrid") && scene!="hybrid-static" {"moving_chunked_native_64m_coherent_collar_gpu_proxy"} else if scene=="hybrid-static" {"fixed_native_64m_cpu_proxy_reference"} else if viewer.renderer!="mesh" {"exact_native_brick_rays"} else {"exact_native_greedy"},!volumetric && (scene=="adaptive" || scene=="pages" || fbm || (scene.starts_with("hybrid") && scene!="hybrid-topology")),(fbm && terrain_static) || scene=="hybrid-static" || (scene=="hybrid" && terrain_static),if scene.starts_with("pages") {page_terrain::HALF_EXTENT_M*page_spacing as f64} else if scene.starts_with("adaptive") {viewer.camera.far as f64} else if fbm || scene.starts_with("hybrid") {terrain::half_extent(view_levels)} else if scene=="fbm-native" {4.} else {8.},if fbm {0.5} else {voxel_size()},if fbm || scene.starts_with("hybrid") {view_levels} else {1},viewer.gpu.as_ref().map_or(0,|g|g.adaptive.as_ref().map_or_else(||g.surface_probe.as_ref().map_or_else(||g.pages.as_ref().map_or_else(||g.terrain.as_ref().map_or(g.index_count,|t|t.index_count)/3,|_|(page_terrain::MAX_PAGES*page_terrain::SIDE*page_terrain::SIDE*2) as u32)+g.hybrid.as_ref().map_or(0,|h|h.triangles())+if g.volume_owner {g.index_count/3}else{0},|p|p.stats().triangles),|_|viewer.adaptive_view.as_ref().map_or(0,|v|v.stats.triangles as u32)+if g.volume_owner {g.index_count/3}else{0})),if scene.starts_with("pages") {page_terrain::GPU_BYTES} else if fbm || scene.starts_with("hybrid") {terrain::page_bytes(view_levels)} else {0},route_step,viewer.initial_camera.position.x,viewer.initial_camera.position.y,viewer.initial_camera.position.z,viewer.initial_camera.yaw,viewer.initial_camera.pitch));
        if let Some(gpu) = &viewer.gpu {
            json.pop();
            json.push_str(&format!(",{}}}", gpu.vegetation_json()));
            if let Some(report) = gpu.rolling.as_ref().and_then(|r| r.lattice.as_ref())
                .and_then(|l| l.flora.as_ref()).and_then(|flora| flora.bin_report(&gpu.device, &gpu.queue))
            {
                json.pop();
                json.push_str(&format!(",{report}}}"));
            }
        }
        if scene == "hybrid" || scene == "hybrid-topology" {
            json.pop();
            json.push_str(&format!(",\"hybrid_scope\":{{\"native_half_extent_m\":32,\"approximate_collar_outer_m\":34,\"moving_native_ownership\":true,\"edits_supported\":{},\"volume_handoff_passed\":false,\"proxy_error_bound_certified\":false}}}}",scene=="hybrid-topology"));
        }
        json.pop();
        json.push_str(&format!(
            r#","fixed_replay":{},"native_shading_filter":{}}}"#,
            viewer.fixed_replay, viewer.visual_settings.native_shading_filter
        ));
        if physics::enabled() {
            let w=&viewer.weather_clock;
            json.pop();
            json.push_str(&format!(
                r#","weather_time":{{"outstanding_s":{},"peak_debt_s":{},"cancelled_on_pause_s":{}}}}}"#,
                w.credit,w.peak_credit,w.cancelled));
            for (name, values) in [("scene_cpu_ms", viewer.scene_cost), ("peak_scene_frame_cpu_ms", viewer.peak_scene_cost)] {
                let [ocean, controls, solids, mining, flow, wakes, falls, boat] = values;
                json.pop();
                json.push_str(&format!(
                    r#","{name}":{{"ocean":{ocean},"controls":{controls},"solids":{solids},"mining":{mining},"flow":{flow},"wakes":{wakes},"falls":{falls},"boat":{boat}}}}}"#));
            }
            json.pop();
            json.push_str(&format!(r#","input_to_present":{}}}"#, viewer.input_wait.json(viewer.control_trace.is_some())));
            let p=&viewer.presentation;
            json.pop();
            json.push_str(&format!(
                r#","interactive_physics":{{"requested_ns":{},"admitted_ns":{},"peak_debt_ns":{},"outstanding_ns":{},"delayed_frames":{}}}}}"#,
                p.requested.as_nanos(),p.admitted.as_nanos(),p.peak_debt.as_nanos(),
                p.outstanding().as_nanos(),p.delayed));
        }
        let streaming = viewer
            .terrain_streamer
            .as_ref()
            .map(|s| s.metrics())
            .or_else(|| viewer.hybrid_stream.as_ref().map(|s| s.terrain.metrics()))
            .unwrap_or_default();
        json.pop();
        json.push_str(&format!(",\"route_clock\":\"{}\",\"route_elapsed_seconds\":{},\"route_speed_mps\":{},\"streaming\":{{\"initial_preparation_ms\":{},\"uploads\":{},\"upload_bytes\":{},\"upload_cpu_ms\":{},\"camera_to_center_max_m\":{},\"camera_to_center_end_m\":{},\"requests\":{},\"publications\":{},\"stale_rejections\":{},\"generated_pages\":{},\"generated_samples\":{},\"cache_hits\":{},\"reused_vertex_samples\":{},\"cancellations\":{},\"resident_bytes\":{},\"inflight_bytes\":{},\"generation_ms\":{}}}}}",
            if route_realtime { "realtime" } else { "frame" },
            route_elapsed_seconds, viewer.route_speed, viewer.terrain_prepare_ms,
            viewer.terrain_uploads, viewer.terrain_upload_bytes, viewer.terrain_upload_ms,
            viewer.terrain_center_lag_max_m, viewer.terrain_center_lag_end_m,
            streaming.requests, streaming.publications, streaming.stale_rejections,
            streaming.generated_pages, streaming.generated_samples, streaming.cache_hits, streaming.reused_samples,
            streaming.cancellations, streaming.resident_bytes, streaming.inflight_bytes,
            streaming.generation_ms));
        json.pop();
        json.push_str(&format!(
            ",\"msaa_samples\":{},\"voxel_filter\":{}}}",
            viewer.sample_count, viewer.voxel_filter
        ));
        // Record the actual presentation settings, including interactive changes.
        // Terrain pass timestamps exclude atmosphere/UI; frame intervals include them.
        json.pop();
        json.push_str(&format!(
            ",\"experiments\":{{\"native_profile_reuse\":{},\"native_summary_reuse\":{}}}}}",
            adaptive_geometry::native_profile_reuse_enabled(),
            adaptive_geometry::native_summary_reuse_enabled()
        ));
        let visual = &viewer.visual_settings;
        json.pop();
        json.push_str(&format!(
            ",\"visual\":{{\"atmosphere\":{},\"render_scale\":{},\"exposure\":{},\"fog_density\":{},\"fog_height_falloff\":{},\"sun_elevation\":{},\"sun_azimuth\":{},\"cloud_coverage\":{},\"cloud_speed\":{},\"overcast\":{},\"terrain_shadows_requested\":{},\"terrain_shadows_active\":{},\"shadow_map_size\":2048,\"shadow_footprint_m\":2048,\"shadow_casters\":\"published_adaptive_terrain_owners_only\",\"menu_enabled\":{},\"gpu_timing_scope\":\"opaque_scene_pass_without_atmosphere_or_ui\",\"settings_may_have_changed\":{}}},\"projection\":{{\"fov_y_degrees\":{},\"near_m\":0.025,\"far_m\":{}}}}}",
            visual.atmosphere, visual.render_scale, visual.exposure,
            visual.fog_density, visual.fog_height_falloff, visual.sun_elevation,
            visual.sun_azimuth, visual.cloud_coverage, visual.cloud_speed,
            visual.overcast, visual.terrain_shadows, viewer.gpu.as_ref().and_then(|gpu| gpu.adaptive.as_ref()).is_some_and(|adaptive| adaptive.shadows_active()), viewer.visual_menu_enabled, viewer.visual_menu_enabled,
            viewer.camera.fov_y, viewer.camera.far
        ));
        json.pop();
        json.push_str(&format!(",\"beauty\":{}}}", visual.beauty));
        json.pop();
        json.push_str(&format!(
            ",\"development_resources\":{{\"profile\":\"{}\",\"available_mib\":{},\"process_mib\":{},\"background_paused\":{},\"native_radius_m\":{},\"vegetation_near_m\":{},\"terrain_cpu_mib\":{},\"build_mib\":{},\"terrain_gpu_mib\":{},\"plant_cpu_mib\":{},\"plant_gpu_mib\":{},\"plant_triangle_budget\":{},\"native_geometry\":\"{}\"}}}}",
            visual.resource_profile.label(),
            viewer.resource_available_mib.map_or("null".into(), |n| n.to_string()),
            viewer.resource_process_mib.map_or("null".into(), |n| n.to_string()),
            viewer.resource_pressure, visual.native_radius_m, visual.vegetation_near_m,
            visual.cache_mib, visual.build_mib, visual.terrain_gpu_mib,
            visual.plant_cpu_mib, visual.plant_gpu_mib, visual.triangle_budget,
            adaptive_geometry::native_geometry_mode()
        ));
        if let Some(gpu) = &viewer.gpu {
            if let Some(stages) = &gpu.naadf_gpu_stages {
                stages.flush(&gpu.device);
            }
            json.pop();
            json.push_str(&format!(
                ",\"naadf_gpu_stages\":{}}}",
                naadf::gpu_stages::json(gpu.naadf_gpu_stages.as_deref(), &gpu.device)
            ));
        }
        if let Some(n) = viewer.gpu.as_ref().and_then(|g| g.naadf.as_ref()) {
            json.pop();
            json.push_str(&format!(",\"naadf\":{}}}", n.json()));
            if let Some(owner) = n.desired_owner() {
                let counts = viewer
                    .gpu
                    .as_ref()
                    .and_then(|g| g.adaptive.as_ref())
                    .map_or((0, 0), |a| a.naadf_residency(&owner));
                json.pop();
                json.push_str(&format!(",\"hybrid_mesh_residency\":{{\"certified_interior_clusters_retained\":{},\"overlap_boundary_clusters_retained\":{}}}}}",counts.0,counts.1));
            }

            if let Some(probe) = &viewer.gpu_probe {
                let t = probe.naadf_stats.summary();
                json.pop();
                let (omit_voxel_shadows, omit_mesh_shadows) = naadf::ray_profile();
                json.push_str(&format!(
                    ",\"naadf_ray_profile\":{{\"voxel_shadows\":{},\"mesh_receiver_shadows\":{}}}",
                    !omit_voxel_shadows, !omit_mesh_shadows
                ));
                json.push_str(&format!(",\"naadf_gpu_pass\":{{\"samples\":{},\"p50_ms\":{},\"p95_ms\":{},\"p99_ms\":{},\"scope\":\"primary exact visibility and its direct shadows; includes render pass setup and any active traversal compute prepass; mesh receiver NAADF shadow queries are in raster spans\"}}}}",t.sample_count,t.p50_ms.map_or("null".into(),|v|v.to_string()),t.p95_ms.map_or("null".into(),|v|v.to_string()),t.p99_ms.map_or("null".into(),|v|v.to_string())));
            }
        }
        if let Some(pages) = viewer.gpu.as_ref().and_then(|g| g.pages.as_ref()) {
            json.pop();
            json.push_str(&format!(
                ",\"page_experiment\":{}}}",
                pages.json(
                    viewer
                        .page_stream
                        .as_ref()
                        .map_or(Default::default(), |s| s.stats()),
                    viewer
                        .gpu
                        .as_ref()
                        .and_then(|g| g.terrain.as_ref())
                        .map_or(0, |t| t.resident_buffer_bytes())
                )
            ));
        }
        if let (Some(stream), Some(hybrid)) = (
            &viewer.hybrid_stream,
            viewer.gpu.as_ref().and_then(|g| g.hybrid.as_ref()),
        ) {
            let native = stream.native.metrics();
            json.pop();
            json.push_str(&format!(",\"native_streaming\":{{\"chunk_m\":8,\"core_m\":{},\"requests\":{},\"jobs\":{},\"cache_hits\":{},\"reused_chunks\":{},\"cancellations\":{},\"stale_rejections\":{},\"cpu_cache_chunks\":{},\"cpu_cache_bytes\":{},\"pending_chunks\":{},\"gpu_upload_queue\":{},\"gpu_resident_bytes\":{},\"gpu_chunk_uploads\":{},\"gpu_upload_bytes\":{},\"gpu_upload_cpu_ms\":{},\"coherent_publications\":{},\"last_upload_to_publish_ms\":{},\"last_cpu_generation_ms\":{},\"coverage_lag_end_m\":{}}}}}",native_stream::CORE_METERS,native.requests,native.jobs,native.cache_hits,native.reused_chunks,native.cancellations,native.stale_rejections,native.cache_chunks,native.cache_bytes,native.pending_chunks,hybrid.queued(),hybrid.bytes(),hybrid.uploads,hybrid.upload_bytes,hybrid.upload_ms,hybrid.publications,hybrid.last_publish_ms,native.last_job_ms,viewer.terrain_center_lag_end_m));
        }
        if let Some(hybrid) = viewer.gpu.as_ref().and_then(|g| g.hybrid.as_ref()) {
            json.pop();
            json.push_str(&format!(",\"native_gpu_budget\":{{\"cache_target_bytes\":536870912,\"hard_transition_bytes\":1073741824,\"cache_target_chunks\":128,\"active_and_pending_protected\":true,\"peak_resident_bytes\":{},\"oversized_single_chunk_uploads\":{},\"max_frame_chunk_upload_bytes\":{},\"stale_cover_rejections\":{},\"chunk_cache_hits\":{},\"published_epoch\":{},\"published_center\":[{},{}]}}}}",hybrid.peak_bytes,hybrid.oversized_uploads,hybrid.max_frame_upload_bytes,hybrid.stale_rejections,hybrid.cache_hits,hybrid.revision(),hybrid.center()[0],hybrid.center()[1]));
        }
        if let Some(gpu) = &viewer.gpu {
            json.pop();
            json.push_str(&format!(",\"gpu_summary_contention\":{{\"enabled\":{},\"pages\":{},\"logical_buffer_bytes\":{},\"startup_ms\":{},\"dispatches\":{},\"per_frame_readback\":false}}}}", gpu.summary_contention.is_some(), gpu.summary_contention.as_ref().map_or(0, |p| p.loaded_pages()), gpu.summary_contention.as_ref().map_or(0, |p| p.resident_bytes()), gpu.summary_contention_startup_ms, gpu.summary_contention_dispatches.get()));
        }
        if let Some(gpu) = &viewer.gpu {
            json.pop();
            json.push_str(&format!(",\"draw_encode_cpu\":{{\"total_ms\":{},\"calls\":{},\"includes_warmup_capture\":true}}}}", gpu.draw_encode_cpu_ms.get(), gpu.draw_encode_calls.get()));
        }
        json.pop();
        json.push_str(&format!(
            ",\"draw_encode_cpu_measured\":{}}}",
            viewer.draw_encode_frames.json()
        ));
        json.pop();
        let gpu_stats = viewer.gpu_probe.as_ref().map(|p| p.stats.summary());
        let number = |x: Option<f64>| x.map_or("null".into(), |v| v.to_string());
        let backend = if viewer.world.is_empty_source() {
            "volumetric-authored"
        } else if viewer.world.is_highlands() {
            "volumetric-highlands"
        } else if viewer
            .gpu
            .as_ref()
            .and_then(|g| g.rolling.as_ref())
            .is_some_and(|r| r.lattice.is_some())
        {
            "native-lattice"
        } else {
            viewer.renderer.as_str()
        };
        json.push_str(&format!(",\"renderer_backend\":\"{}\",\"gpu_render_pass\":{{\"samples\":{},\"p50_ms\":{},\"p95_ms\":{},\"p99_ms\":{}}},\"teleports\":{{\"completed\":{},\"last_readiness_ms\":{}}},\"prediction_horizon_seconds\":{},\"brick_gpu_bytes\":{}}}",
            backend, gpu_stats.as_ref().map_or(0,|s| s.sample_count), number(gpu_stats.as_ref().and_then(|s|s.p50_ms)), number(gpu_stats.as_ref().and_then(|s|s.p95_ms)), number(gpu_stats.as_ref().and_then(|s|s.p99_ms)), viewer.teleport_count, viewer.teleport_last_ms,
            number(viewer.hybrid_stream.as_ref().map(|s|s.prediction_horizon_seconds())), viewer.gpu.as_ref().and_then(|g|g.brick.as_ref()).map_or(0,|b|b.resident_bytes)));
        json.pop();
        json.push_str(&format!(
            ",\"frame_observations\":{},\"step_smoothing\":{}}}",
            viewer.frame_trace.json(),
            viewer.visual_settings.step_smoothing
        ));
        let full = viewer
            .gpu_probe
            .as_ref()
            .filter(|p| p.full_supported)
            .map(|p| p.full_stats.summary());
        json.pop();
        json.push_str(&format!(
            ",\"lighting\":{{\"ground_bounce\":{},\"sunbeams\":{},\"streaming_haze\":{},\"peak_haze_regions\":{},\"aerial_tint\":{},\"shadow_tint\":{},\"sun_warmth\":{}}}",
            visual.ground_bounce,
            visual.sunbeams,
            visual.streaming_haze,
            viewer.atmosphere.as_ref().map_or(0, |a| a.peak_haze_regions()),
            visual.light_tints.aerial,
            visual.light_tints.shadow,
            visual.light_tints.sunlight,
        ));
        json.push_str(&format!(",\"gpu_full_render\":{{\"supported\":{},\"samples\":{},\"p50_ms\":{},\"p95_ms\":{},\"p99_ms\":{},\"scope\":\"GPU command span: shadows, opaque terrain and plants, atmosphere, UI; excludes prior uploads, CPU preparation and presentation; asynchronous unpaired timestamps\"}}}}",
            full.is_some(),full.as_ref().map_or(0,|s|s.sample_count),number(full.as_ref().and_then(|s|s.p50_ms)),number(full.as_ref().and_then(|s|s.p95_ms)),number(full.as_ref().and_then(|s|s.p99_ms))));
        if let Some(probe) = viewer.gpu_probe.as_ref().filter(|p| p.vegetation_supported) {
            let local = viewer.gpu.as_ref().and_then(|gpu| gpu.highlands.as_ref())
                .is_some_and(|terrain| terrain.local_volume());
            let names = if local {
                ["prepare", "beam", "trace", "after_trace", "resume", "shade", "resolve"]
            } else {
                ["beam", "trace", "repair", "placement", "placement_depth", "placement_sites", "placement_tiles"]
            };
            for (name, stage) in names.iter().zip(&probe.native_stages) {
                let stats = stage.summary();
                json.pop();
                json.push_str(&format!(",\"native_{name}_gpu\":{{\"samples\":{},\"p50_ms\":{},\"p95_ms\":{},\"p99_ms\":{}}}}}", stats.sample_count,number(stats.p50_ms),number(stats.p95_ms),number(stats.p99_ms)));
            }
            let native = probe.native_visibility_stats.summary();
            json.pop();
            json.push_str(&format!(",\"native_visibility_gpu\":{{\"samples\":{},\"p50_ms\":{},\"p95_ms\":{},\"p99_ms\":{},\"scope\":\"native terrain traversal and vegetation placement; excludes draw and shadows\"}}}}",
                native.sample_count, number(native.p50_ms), number(native.p95_ms), number(native.p99_ms)));
        }
        if let Some(probe) = &viewer.gpu_probe {
            let color = probe.plant_color_stats.summary();
            let shadow = probe.plant_shadow_stats.summary();
            json.pop();
            json.push_str(&format!(",\"vegetation_gpu_timing\":{{\"supported\":{},\"color_samples\":{},\"color_p50_ms\":{},\"color_p95_ms\":{},\"shadow_samples\":{},\"shadow_p50_ms\":{},\"shadow_p95_ms\":{},\"scope\":\"asynchronous vegetation color and plant-only shadow spans; excludes terrain and CPU generation\"}}}}", probe.vegetation_supported,color.sample_count,number(color.p50_ms),number(color.p95_ms),shadow.sample_count,number(shadow.p50_ms),number(shadow.p95_ms)));
        }
        if let Some(gpu) = &viewer.gpu {
            let m = &gpu.brick_cache_metrics;
            json.pop();
            json.push_str(&format!(",\"brick_directional_cache\":{{\"builds\":{},\"latest_build_ms\":{},\"total_build_ms\":{},\"gpu_bytes\":{},\"uploaded_bytes\":{},\"latest_scratch_bytes\":{},\"peak_scratch_bytes\":{},\"immutable_revision_publication\":true}}}}", m.builds, m.latest_build_ms, m.total_build_ms, m.latest_gpu_bytes, m.uploaded_bytes, m.latest_scratch_bytes, m.peak_scratch_bytes));
        }
        if let Some(session) = &viewer.world_weather {
            json.pop();
            json.push_str(&format!(
                ",\"world_weather\":{}}}",
                session.frame().report(viewer.camera.position)
            ));
        }
        if let Some(rolling) = viewer.gpu.as_ref().and_then(|gpu| gpu.rolling.as_ref()) {
            json.pop();
            json.push_str(&format!(",\"rolling_cache\":{}}}", rolling.cache_report()));
        }
        if let Some(live) = &viewer.live_water {
            json.pop();
            json.push_str(&format!(",\"live_water\":{}}}", live.diagnostics_json()));
        }
        json.pop();
        if let Some(voyage) = &viewer.voyage {
            let (name, data) = voyage.report();
            json.push_str(&format!(r#","{name}":{data}"#));
        }
        if let Some(p) = ocean_launch {
            json.push_str(&format!(r#","ocean_launch_m":{:?}"#, p.to_array()));
        }
        if let Some(water) = &viewer.play_water {
            if let Some([_,lip,pool])=viewer.world.highlands_spring {
                let cells=water.motion.stream.cells.len();
                let drop_m = (lip.y - pool.y) as f64 * voxel_size();
                json.push_str(&format!(r#","highlands_spring":{{"lip_cells":[{},{},{}],"pool_cells":[{},{},{}],"drop_m":{drop_m},"airborne_cells":{cells}}}"#,
                    lip.x, lip.y, lip.z, pool.x, pool.y, pool.z));
            }
            let [supplied, airborne, returned] = water.voxels.counts();
            let (sources, columns, ticks) = water.voxels.spillway_work();
            json.push_str(&format!(
                r#","water_work":{{"sources":{sources},"active_columns":{columns},"ticks":{ticks}}}"#));
            json.push_str(&format!(r#","wake_impulses":{}"#, water.motion.impulse_totals_json()));
            let active:usize=water.motion.regions().filter_map(|s|s.frame()).map(|(_,_,cells)|cells.iter().filter(|&&v|v!=0).count()).sum();
            let transfers=water.motion.transfers;
            let cpu=water.motion.cpu_ms;
            json.push_str(&format!(",\"voxel_ripples\":{{\"transfers\":{transfers},\"active_columns\":{active},\"physics_total_ms\":{cpu:.3}}}"));
            json.push_str(&format!(",\"airborne_water\":{{\"supplied_voxels\":{supplied},\"airborne_voxels\":{airborne},\"returned_voxels\":{returned}}}"));
            let [inflow, upper, film, pool, exported, landed, backwater, imported] = water.voxels.spillway_counts();
            json.push_str(&format!(",\"spillway_water\":{{\"inflow\":{inflow},\"upstream_storage\":{upper},\"film_voxels\":{film},\"pool_storage\":{pool},\"exported\":{exported},\"pool_received\":{landed},\"initial_backwater\":{backwater},\"pool_imported\":{imported}}}"));
        }
        json.push_str(&format!(",\"topology_owner\":{{\"enabled\":{},\"world_revision\":{},\"exact_at_all_distances\":{},\"full_G3_passed\":false}}}}",viewer.world.topology_base_cells().is_some(),viewer.world.revision(),viewer.world.topology_base_cells().is_some()));
        if let Some(probe) = viewer.gpu.as_ref().and_then(|g| g.surface_probe.as_ref()) {
            let stats = probe.stats();
            json.pop();
            json.push_str(&format!(",\"surface_comparison\":{{\"layout\":\"quadtree\",\"leaves\":{},\"triangles\":{},\"last_selection_ms\":{},\"page_bytes\":{},\"instance_upload_bytes\":{},\"static_source_pages\":true,\"full_CDLOD\":false}}}}",stats.leaves,stats.triangles,stats.selection_ms,stats.page_bytes,stats.instance_upload_bytes));
        }
        json.pop();
        json.push_str(&format!(
            ",\"teleport_readiness\":[{}],\"gpu_timing_dropped\":{}}}",
            viewer.teleport_records.join(","),
            viewer.gpu_probe.as_ref().map_or(0, |p| p.dropped)
        ));
        json.pop();
        json.push_str(&format!(",\"edits\":{{\"test_enabled\":{},\"test_restored\":{},\"published_count\":{},\"last_build_ms\":{},\"last_input_to_publish_ms\":{},\"world_revision\":{},\"records\":[{}]}}}}",
            viewer.edit_test.is_some(),viewer.edit_test.as_ref().is_some_and(|t|t.phase==3),
            viewer.edit_published_count,viewer.edit_build_ms,viewer.edit_input_to_publish_ms,
            viewer.world.revision(),viewer.edit_records.join(",")));
        if let Some((plane, camera)) = viewer
            .aircraft
            .as_ref()
            .map(|p| (p, viewer.camera))
            .or_else(|| viewer.parked_aircraft.as_ref().map(|(p, c)| (p, *c)))
        {
            let state = plane.presentation(camera);
            let pose = state.pose;
            let (separation, rates) = plane.aerodynamic_state();
            json.pop();
            json.push_str(&format!(
                ",\"aircraft\":{{\"position_m\":{:?},\"speed_mps\":{},\"roll_degrees\":{},\"pitch_degrees\":{},\"chase_view\":{},\"on_ground\":{},\"occupied\":{},\"throttle\":{},\"door_fraction\":{},\"radio_khz\":{},\"flight_hold\":{},\"angle_of_attack_degrees\":{},\"stall_warning\":{},\"wing_separation_left_right\":{:?},\"angular_velocity_body_rad_s\":{:?},\"cabin_jolts\":{},\"display_roll_degrees\":{},\"head_offset_m\":{:?}}}}}",
                pose.position.to_array(), plane.airspeed_mps(), pose.roll.to_degrees(), pose.pitch.to_degrees(),
                plane.exterior_pose().is_some(), plane.on_ground(), viewer.aircraft.is_some(), state.instruments.throttle, state.door, state.radio_khz, state.hold, state.instruments.angle_of_attack, state.instruments.stall_warning, separation, rates,
                plane.feedback.jolts, plane.display_camera(camera).roll.to_degrees(), plane.feedback.eye().to_array(),
            ));
        }
        json.pop();
        json.push_str(&format!(
            ",\"destruction\":{}}}",
            viewer.destruction.report()
        ));
        if let Some(mining) = &viewer.mining {
            for (name, enabled, species) in mining::report_species() {
                let (count, ticks) = mining.creature_stats(species);
                if enabled || count>0 {
                    let (weak,cut,paddling)=mining.creature_condition(species);
                    let positions = mining.creature_positions(species);
                    let models = serde_json::to_string(&mining.creature_names(species))?;
                    json.pop();
                    json.push_str(&format!(",\"{name}_models\":{models}"));
                    json.push_str(&format!(",\"{name}_parts\":{count},\"{name}_ticks\":{ticks},\"{name}_positions\":{positions:?},\"{name}_weak_motors\":{weak},\"{name}_broken_joints\":{cut},\"{name}_paddling\":{paddling}}}"));
                }
            }
            json.pop();
            json.push_str(&format!(",\"mining\":{}}}", mining.report()));
            if let Some(report) = mining.wildlife_report() {
                json.pop();
                json.push_str(&format!(",\"wildlife\":{report}}}"));
            }
            if let Some(report) = mining.burrow_report() {
                json.pop();
                json.push_str(&format!(",\"burrow\":{report}}}"));
            }
        }
        if viewer.visual_settings.native_lattice {
            let heads: Vec<_> = viewer.visual_settings.torches.iter().flatten()
                .map(|t| [t.head.x,t.head.y,t.head.z]).collect();
            json.pop();
            json.push_str(&format!(",\"torch_cells\":{heads:?}}}"));
        }
        if let Some(water) = &viewer.play_water {
            json.pop();
            json.push_str(&format!(
                ",\"water_interactions\":{{\"wave_steps\":{},\"contacts\":{},\"flow_transfers\":{},\"wet_fraction\":{}}}}}",
                water.waves.frame(), water.waves.contacts()+water.motion.contacts, water.flow_transfers,
                viewer.walking.wet_fraction(),
            ));
        }
        if let Some((plane, damage)) = viewer
            .aircraft
            .as_ref()
            .and_then(|plane| plane.damage.as_ref().map(|damage| (plane, damage)))
        {
            json.pop();
            json.push_str(&format!(",\"airframe_structure\":{{\"connected_mask\":{},\"peak_utilization\":{},\"wing_deflection_m\":{:?}}}}}", damage.active, damage.peak_seen, plane.presentation(viewer.camera).wing_flex));
        }
        json.pop();
        json.push_str(&format!(",\"world_clock\":{{\"seconds\":{},\"solar_day\":{},\"day_length_s\":{},\"speed\":{},\"day_night\":{},\"radar_open\":{}}}}}",
            viewer.weather_clock.seconds, viewer.weather_clock.solar_day(), viewer.visual_settings.day_length,
            viewer.visual_settings.time_speed, viewer.visual_settings.day_night,
            viewer.settings_ui.as_ref().is_some_and(|ui| ui.radar_open())));
        if let Some(terrain) = viewer.gpu.as_ref().and_then(|gpu| gpu.highlands.as_ref()) {
            terrain.annotate_report(&mut json)?;
        }
        std::fs::write(&path, json)?;
        eprintln!("benchmark JSON: {}", path.display());
    }
    if let Some(error) = viewer.error {
        return Err(error.into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    #[test]
    fn renderer_appearance_metadata_reports_resolved_world_modes() {
        for recipe in [
            frontier_world::FbmRecipe::Legacy,
            frontier_world::FbmRecipe::Alpine,
        ] {
            let world = frontier_world::World::fbm(
                super::SEED,
                frontier_world::FbmParams {
                    recipe,
                    ..Default::default()
                },
            )
            .unwrap();
            let mode = super::adaptive_geometry::appearance_mode(&world);
            let metadata = super::renderer_appearance_json(&world, true);
            assert!(metadata.contains("\"render_appearance_version\":2"));
            assert!(metadata.contains(&format!("\"spatial_profiles\":{}", mode.spatial_profiles)));
            assert!(metadata.contains(&format!("\"profile_probe_cells\":{}", mode.probe_cells)));
            assert!(metadata.contains(&format!(
                "\"profile_footprint\":\"{}\"",
                if mode.half_footprint { "half" } else { "full" }
            )));
            assert!(metadata.contains(&format!(
                "\"near_detail\":{}",
                super::adaptive_stream::near_detail_setting(&world)
            )));
            assert!(!metadata.contains("\"appearance_version\":"));
            assert_eq!(
                super::renderer_appearance_json(&world, false),
                "\"render_appearance_version\":1"
            );
        }
    }

    #[test]
    fn measured_encode_excludes_warmup_missing_draws_and_reset_history() {
        let mut stats = super::DrawEncodeFrames::new();
        stats.pending_ms = Some(99.);
        stats.record_interval(false, 100.); // settling or warmup
        stats.record_interval(true, 100.); // no presented draw to pair
        assert_eq!(stats.encode.summary().sample_count, 0);
        stats.pending_ms = Some(0.5);
        stats.record_interval(true, 10.);
        assert_eq!(stats.encode.summary().p50_ms, Some(0.5));
        assert_eq!(stats.frame.summary().p50_ms, Some(10.));
        stats.pending_ms = Some(3.);
        stats = super::DrawEncodeFrames::new(); // route publication reset
        stats.record_interval(true, 100.);
        assert_eq!(stats.encode.summary().sample_count, 0);
        assert_eq!(stats.frame.summary().sample_count, 0);
    }

    #[test]
    fn measured_encode_keeps_presented_value_when_capture_overwrites_gpu_timer() {
        let last_gpu_draw = std::cell::Cell::new(0.5);
        let mut stats = super::DrawEncodeFrames::new();
        stats.pending_ms = Some(last_gpu_draw.get());
        last_gpu_draw.set(100.); // an independent capture calls Gpu::draw
        stats.record_interval(true, 10.);
        assert_eq!(stats.encode.summary().p95_ms, Some(0.5));
        assert_eq!(stats.frame.summary().p95_ms, Some(10.));
        assert!(stats.json().contains("\"gpu_samples_paired\":false"));
        assert!(stats.json().contains("\"includes_warmup_capture\":false"));
    }

    #[test]
    fn measured_encode_invalid_intervals_do_not_desynchronize_paired_samples() {
        let mut stats = super::DrawEncodeFrames::new();
        for (encode, frame) in [(1., f64::NAN), (f64::INFINITY, 2.), (-1., 2.)] {
            stats.pending_ms = Some(encode);
            stats.record_interval(true, frame);
        }
        for i in 0..10001 {
            stats.pending_ms = Some(i as f64 / 1000.);
            stats.record_interval(true, i as f64);
        }
        let encode = stats.encode.summary();
        let frame = stats.frame.summary();
        assert_eq!(encode.sample_count, 10000);
        assert_eq!(frame.sample_count, encode.sample_count);
        assert_eq!(encode.accepted_frames, 10001);
        assert_eq!(frame.accepted_frames, encode.accepted_frames);
        assert_eq!(encode.p95_ms, frame.p95_ms.map(|v| v / 1000.));
    }
    #[test]
    fn scripted_cube_snapshot_restores_original_materials_including_existing_edits() {
        use super::*;
        for mut world in [
            World::new(SEED),
            World::fbm_topology(SEED, Default::default()).unwrap(),
        ] {
            let (_, cells) = edit_test_addition(&world);
            assert_eq!(cells.len(), 4096);
            assert!(cells.iter().all(|(c, m)| *m == Material::Air
                && if world.topology_base_cells().is_some() {
                    world.volume_owned(*c)
                } else {
                    inside_arena(*c)
                }));
            let a = cells[0].0;
            let b = cells[1].0;
            world.set(a, Material::Wood);
            world.set(b, Material::Soil);
            let original_revision = world.revision();
            let (added, original) = edit_test_addition(&world);
            assert_eq!(world.material(a), Material::Wood);
            assert!(added.revision() > original_revision);
            assert!(original
                .iter()
                .all(|(c, _)| added.material(*c) == Material::Stone));
            // Exercise the same immutable background snapshot contract with a
            // small extraction extent, independently of renderer publication.
            let pending = PendingEdit::start(added.clone(), a, [16; 3]);
            world.set(a, Material::Air);
            let built = pending
                .receiver
                .recv_timeout(std::time::Duration::from_secs(3))
                .unwrap();
            assert_eq!(built.1, added.revision());
            assert!(!built.0.indices.is_empty());
            let restored = edit_test_restore(&added, &original);
            assert!(restored.revision() > added.revision());
            for &(cell, material) in &original {
                assert_eq!(restored.material(cell), material);
            }
            assert_eq!(restored.material(a), Material::Wood);
            assert_eq!(restored.material(b), Material::Soil);
            let outside = Cell { x: 63, ..a };
            assert_eq!(restored.material(outside), added.material(outside));
        }
    }
    #[test]
    fn directional_edit_worker_rebuilds_cache_for_immutable_added_and_removed_revisions() {
        use super::*;
        let mut world = World::new(SEED);
        let min = Cell {
            x: 0,
            y: 1600,
            z: 0,
        };
        let target = Cell {
            x: 8,
            y: 1608,
            z: 8,
        };
        for material in [Material::Wood, Material::Air] {
            world.set(target, material);
            let revision = world.revision();
            let pending = PendingEdit::start_backend(world.clone(), min, [17; 3], true, true);
            // Further edits cannot mutate either the canonical worker input or
            // the cache derived from that same revision.
            world.set(target, Material::Stone);
            let (_, got_revision, _, bricks) = pending
                .receiver
                .recv_timeout(std::time::Duration::from_secs(3))
                .unwrap();
            assert_eq!(got_revision, revision);
            let bricks = bricks.unwrap();
            assert_eq!(bricks.directional_bounds.len(), bricks.headers.len() * 4);
            let target_brick = (1 * 3 + 1) * 3 + 1;
            assert_eq!(
                bricks.headers[target_brick * 2] == 0,
                material == Material::Air
            );
            for octant in 0..8 {
                assert_eq!(
                    bricks.directional_bounds[target_brick * 8 + octant] == 0,
                    material != Material::Air
                );
            }
        }
    }
    #[test]
    fn asynchronous_edit_snapshot_preserves_revision_and_changes_geometry() {
        use super::*;
        let mut world = World::new(SEED);
        let target = Cell { x: 0, y: 176, z: 0 };
        world.set(target, Material::Stone);
        let before = PendingEdit::start(world.clone(), target, [1; 3])
            .receiver
            .recv_timeout(std::time::Duration::from_secs(2))
            .unwrap();
        assert_eq!(before.1, world.revision());
        assert_eq!(before.0.indices.len(), 36);
        world.set(target, Material::Air);
        let expected_revision = world.revision();
        let pending = PendingEdit::start(world.clone(), target, [1; 3]);
        // A later mutation cannot change the immutable worker snapshot.
        world.set(target, Material::Wood);
        let after = pending
            .receiver
            .recv_timeout(std::time::Duration::from_secs(2))
            .unwrap();
        assert_eq!(after.1, expected_revision);
        assert_ne!(after.1, world.revision()); // publication guard rejects this snapshot
        assert!(after.0.indices.is_empty());
    }
    #[test]
    fn edits_pick_native_cell_and_adjacent_air_and_reject_pending() {
        use super::*;
        let mut world = World::new(SEED);
        // Isolated fixture cell in the air above the mountain.
        let target = Cell { x: 0, y: 176, z: 0 };
        world.set(target, Material::Stone);
        let origin = [-0.1, 11.03125, 0.03125];
        let direction = [1., 0., 0.];
        assert_eq!(
            edit_target(&world, origin, direction, false, false).map(|(c, _)| c),
            Some(target)
        );
        assert_eq!(
            edit_target(&world, origin, direction, true, false).map(|(c, _)| c),
            Some(Cell { x: -1, ..target })
        );
        assert_eq!(edit_target(&world, origin, direction, false, true), None);
        assert_eq!(edit_target(&world, origin, direction, true, true), None);
    }
    #[test]
    fn highlands_camera_placement_respects_the_owner_skipped_at_an_edge() {
        use super::*;
        let mut world = World::empty(77);
        let start = Cell { x: -9001, y: 203, z: -5000 };
        let origin = start.center_m();
        let hit = Cell { x: start.x - 1, z: start.z - 1, ..start };
        let side = Cell { x: start.x, ..hit };
        let pick = |w: &World, place| {
            edit_target_in(w, origin, [-1., 0., -1.], place, false, |_| true).map(|t| t.0)
        };
        world.set(hit, Material::Stone);
        assert_eq!(pick(&world, true), Some(side));
        for medium in [Material::Ice, Material::Wood, Material::Leaf] {
            world.set(side, medium);
            let revision = world.revision();
            assert_eq!(pick(&world, false), Some(hit));
            assert_eq!(pick(&world, true), None);
            assert_eq!((world.material(side), world.revision()), (medium, revision));
        }
        world.set(side, Material::Air);
        assert_eq!(pick(&world, true), Some(side));
    }

    #[test]
    fn live_edit_picks_negative_nonorigin_terrain_only_with_native_residency() {
        use super::*;
        let mut world = World::fbm(SEED, Default::default()).unwrap();
        let x = -4097;
        let z = -8193;
        let y = (world.ground_height_m(x as f64 * voxel_size(), z as f64 * voxel_size())
            / voxel_size()) as i64
            + 32;
        let target = Cell { x, y, z };
        let neighbor = Cell { x: x - 1, ..target };
        world.set(target, Material::Stone);
        world.set(neighbor, Material::Air);
        let origin = [
            (x as f64 - 0.5) * voxel_size(),
            (y as f64 + 0.5) * voxel_size(),
            (z as f64 + 0.5) * voxel_size(),
        ];
        let pick = |place, pending, owns: &dyn Fn(Cell) -> bool| {
            edit_target_in(&world, origin, [1., 0., 0.], place, pending, owns).map(|(c, _)| c)
        };
        assert!(!inside_arena(target));
        assert_eq!(pick(false, false, &|c| c == target), Some(target));
        assert_eq!(
            pick(true, false, &|c| c == target || c == neighbor),
            Some(neighbor)
        );
        assert_eq!(pick(true, false, &|c| c == target), None);
        assert_eq!(pick(true, false, &|c| c == neighbor), None);
        assert_eq!(pick(false, false, &|_| false), None);
        assert_eq!(pick(false, true, &|_| true), None);
    }
    #[test]
    fn edit_bounds_are_half_open_and_do_not_place_outside_mesh() {
        use super::*;
        assert!(inside_arena(ARENA_MIN));
        assert!(!inside_arena(Cell { x: 128, y: 0, z: 0 }));
        assert!(!inside_arena(Cell {
            x: -129,
            y: 0,
            z: 0
        }));
        assert!(!inside_arena(Cell { x: 0, y: 192, z: 0 }));
        let mut world = World::new(SEED);
        world.set(
            Cell {
                x: -128,
                y: 176,
                z: 0,
            },
            Material::Stone,
        );
        assert_eq!(
            edit_target(&world, [-8.1, 11.03125, 0.03125], [1., 0., 0.], true, false),
            None
        );
        assert_eq!(
            edit_target(
                &world,
                [-8.1, 11.03125, 0.03125],
                [1., 0., 0.],
                false,
                false
            ).map(|(c, _)| c),
            Some(Cell {
                x: -128,
                y: 176,
                z: 0
            })
        );
    }
    #[test]
    fn wgsl_is_valid() {
        let module = naga::front::wgsl::parse_str(&crate::voxel_shader(super::SHADER)).unwrap();
        naga::valid::Validator::new(
            naga::valid::ValidationFlags::all(),
            naga::valid::Capabilities::empty(),
        )
        .validate(&module)
        .unwrap();
    }
    #[test]
    fn local_camera_is_stable_at_large_origins() {
        let mut camera = super::Camera::fixture();
        let original = camera.matrix(glam::DVec3::ZERO, 1.);
        let offset = glam::DVec3::new(1e9, -1e9, 1e9);
        camera.position += offset;
        assert!(original.abs_diff_eq(camera.matrix(offset, 1.), 1e-5));
    }
}

/// Export bounded canonical voxels for isolated renderer benchmarks.
pub fn export_voxel_fixtures(
    path: &std::path::Path,
) -> std::result::Result<(), Box<dyn std::error::Error>> {
    naadf::fixture::export(path)
}
