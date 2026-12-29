//! Desktop host, scene composition and rendering. See docs/MODULES.md for ownership.
mod desktop;
mod flags;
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
mod water_view;
mod scene_view;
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
mod camera;
mod native_eye;
mod earth;
use camera::Camera;
use earth::{Backend, Survey};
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
use glam::{DVec3, Vec2, Vec3};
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
    earth: earth::Installed,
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
mod gpu;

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
mod studio;
mod edit_cache;
mod simulation;

struct Viewer {
    game: edit_cache::Session,
    rolling_terrain: bool,
    flight_aircraft: aircraft_model::ModelKind,
    airborne_radar: bool,
    flight_audio: flight_audio::Audio,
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
    build_study: Option<mining::BuildStudy>,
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
    mine_slot: Option<walking::save::Slot>,
    throw_started: Option<Instant>,
    frame_trace: playability::FrameTrace,
    shadow_trace: playability::ShadowTrace,
    keys: HashSet<KeyCode>,
    grabbed: bool,
    cockpit_cursor: bool,
    pointer: Option<winit::dpi::PhysicalPosition<f64>>,
    minimized: bool,
    last_frame: Instant,
    scene_cost: [f64; 8],
    peak_scene_cost: [f64; 8],
    measure_scene: bool,
    input_wait: playability::InputWait,
    presentation: physics::Presentation,
    live_hangar: Option<app::live::LiveHangar>,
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
mod app;
pub use app::run;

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
