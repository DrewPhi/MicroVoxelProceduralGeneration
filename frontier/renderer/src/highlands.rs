//! In-game terrain pass. Use the game's camera, ocean, world revisions
//! and depth attachment, with the same field and traversal as the viewer.
use crate::{Camera, Gpu, OceanField, Result};
pub(crate) use frontier_habitat::{airfield, forest_slices, world};
use frontier_habitat::{self as habitat, atlas};
use frontier_world::{highlands, volume_fbm as field, World};
use glam::IVec3;
use std::cell::RefCell;
use wgpu::util::DeviceExt;
#[path = "highlands_sampling.rs"]
mod sampling;
#[path = "highlands_shadow.rs"]
mod shadow;
#[path = "nearby.rs"]
mod nearby;
#[path = "highlands_weather.rs"]
mod sky_water;
#[path = "highlands_report.rs"]
mod report;
include!("bin/volume_fbm/grid.rs");
#[cfg(test)]
#[path = "bin/volume_fbm/window_tests.rs"]
mod window_tests;

impl NativeEye {
    const SCALE: i32 = 1 << 19;

    fn from_meters(position: glam::DVec3) -> Self {
        let p = position * 16.;
        let lo = p.floor();
        let cell = lo.as_ivec3() - IVec3::Y * highlands::DATUM;
        // Preserve the half-open cell even within one quantum of a face.
        // Zero uniquely identifies an exact plane for negative-going rays.
        let phase = (p - lo).to_array().map(|x| {
            if x == 0. {
                0
            } else {
                ((x * f64::from(Self::SCALE)).round() as i32).clamp(1, Self::SCALE - 1)
            }
        });
        Self {
            cell: cell.extend(0).to_array(),
            phase: IVec3::from_array(phase).extend(0).to_array(),
        }
    }
}

/// The rendered center line uses the uploaded Q19 eye and a Q22 direction.
/// In particular, sin(PI) in f32 is slightly negative. Treating that residue
/// as motion would select the opposite column on a grid plane. Occupancy
/// and reach still come from the live world, independent of render history.
pub(super) fn pick_ray(world: &World, camera: Camera) -> (glam::DVec3, glam::Vec3) {
    let direction = camera.direction();
    if !(world.is_highlands() || world.is_empty_source())
        || frontier_world::voxel_size() != frontier_world::VOXEL_SIZE
        || !camera.position.is_finite()
        || (camera.position * 16.).abs().max_element() > f64::from(i32::MAX - highlands::DATUM)
    {
        return (camera.position, direction);
    }
    let native = NativeEye::from_meters(camera.position);
    let cell = IVec3::from_slice(&native.cell) + IVec3::Y * highlands::DATUM;
    let phase = IVec3::from_slice(&native.phase).as_dvec3() / f64::from(NativeEye::SCALE);
    let origin = (cell.as_dvec3() + phase) * frontier_world::VOXEL_SIZE;
    const Q: f32 = (1 << 22) as f32;
    let d = direction
        .normalize()
        .to_array()
        .map(|v| (v * Q).round_ties_even() / Q);
    (origin, glam::Vec3::from_array(d))
}

#[derive(Clone, Copy, PartialEq)]
struct HitKey {
    native: NativeEye,
    projection: [[f32; 4]; 3],
    peak: i32,
}
impl HitKey {
    fn new(view: &View, peak: i32) -> Self {
        Self {
            native: view.native,
            // The forward vector also carries the requested far distance.
            projection: [view.forward, view.right, view.up],
            peak,
        }
    }
}

// Match trace.wgsl strideWords(), plus one tile id in the update list.
// Earth adds two native shoot masks, sixteen words of slope costs
// and one word of XZ reach bounds.
fn cached_tile_words() -> usize {
    98 + 19 * usize::from(field::earth::enabled())
}

// Shared canopy masks remain in the terrain slot. The 128 native
// instance descriptors live in the separate geometry binding.
fn local_tile_words() -> usize {
    cached_tile_words() + 21 * usize::from(field::earth::enabled())
}

// Binding 6 starts with current ocean disturbances, the moving hull
// mask and a generated surface tile. Growth preserves the CPU inputs.
const WAKE_BYTES: u64 = 64 + 4 * 128 * 128;
const SURFACE_BYTES: u64 = WAKE_BYTES + std::mem::size_of::<crate::rowboat::WaterMask>() as u64;
const OCEAN_BYTES: u64 = SURFACE_BYTES + 4 * 512 * 512;
const GEOMETRY_USAGE: wgpu::BufferUsages = wgpu::BufferUsages::STORAGE
    .union(wgpu::BufferUsages::COPY_SRC)
    .union(wgpu::BufferUsages::COPY_DST);

fn geometry_layout(capacity: u32, limit: u64) -> Result<(u32, u64)> {
    let base = OCEAN_BYTES + 128 * 4 * u64::from(capacity);
    if base > limit {
        return Err(format!("Native plant instances need {base} bytes, GPU allows {limit}").into());
    }
    let (side, extra) = nearby::allocation(limit - base);
    Ok((side, base + 4 * extra as u64))
}

#[test]
fn highlands_camera_geometry_preserves_all_instances_before_allocating_masks() {
    let bytes = OCEAN_BYTES + 128 * 4 * 125_000;
    assert!(geometry_layout(125_000, bytes - 1).is_err());
    assert_eq!(geometry_layout(125_000, bytes).unwrap(), (0, bytes));
    let (side, allocated) = geometry_layout(125_000, 128 << 20).unwrap();
    assert_eq!(side, 2048);
    assert!(allocated <= 128 << 20);
    assert_eq!(OCEAN_BYTES, 4 * (4100 * 4 + 408 + 512 * 512));
}

struct Frame {
    size: [u32; 2],
    pixels: wgpu::Buffer,
    beams: Option<wgpu::Buffer>,
    work: Option<wgpu::Buffer>,
    display: wgpu::BindGroup,
}
struct Sky {
    clock: Option<f32>,
    drift: glam::Vec2,
    light: glam::Vec3,
    job: Option<std::thread::JoinHandle<(glam::Vec3, Vec<u32>)>>,
}

impl Sky {
    fn advance(
        &mut self,
        time: f32,
        wind: glam::Vec2,
        sun: glam::Vec3,
        gpu: &Gpu,
        plants: Option<&wgpu::Buffer>,
    ) -> bool {
        let dt = time - self.clock.replace(time).unwrap_or(0.);
        if dt < 0. {
            self.drift = glam::Vec2::ZERO;
        }
        self.drift += wind * dt.max(0.) * 16.;
        let Some(plants) = plants else {
            self.light = sun;
            return false;
        };
        let mut refreshed = false;
        if self.job.as_ref().is_some_and(|job| job.is_finished()) {
            if let Ok((light, data)) = self.job.take().unwrap().join() {
                // Only the suffix changes. Walking columns, when present,
                // precede the surf distances and oriented shadows.
                let offset = atlas().len() - habitat::ATLAS_VARIANTS;
                gpu.queue.write_buffer(
                    plants,
                    plants.size() - (data.len() - offset) as u64 * 4,
                    bytemuck::cast_slice(&data[offset..]),
                );
                self.light = light;
                refreshed = true;
            }
        }
        if self.job.is_none() && self.light.dot(sun) < 0.99939 {
            self.job = std::thread::Builder::new()
                .name("highlands-sun".into())
                .spawn(move || {
                    let mut data = atlas().to_vec();
                    habitat::shadow_maps(&mut data, sun);
                    (sun, data)
                })
                .ok();
        }
        refreshed
    }
}
#[path = "edit_light.rs"]
mod edit_light;

#[path = "horizon.rs"]
mod horizon;
#[path = "long_range.rs"]
mod long_range;
#[path = "hit_audit.rs"]
mod hit_audit;
pub(crate) fn range_limit() -> f32 {
    if field::earth::enabled() { 800_000. } else { 6000. }
}

struct State {
    activity: report::Activity,
    sequence: sampling::Sequence,
    pages: long_range::Cache,
    horizon: horizon::Cache,
    edit_light: edit_light::Cache,
    sky: Sky,
    origin: IVec3,
    stream: Stream,
    grid: Option<wgpu::Buffer>,
    cache: Option<wgpu::Buffer>,
    edits: Option<wgpu::Buffer>,
    journal: crate::highland_edits::Edits,
    displaced: std::collections::HashMap<frontier_world::Cell, bool>,
    bind: Option<wgpu::BindGroup>,
    frame: Option<Frame>,
    last: Option<HitKey>,
    recorded: Option<crate::highland_edits::DryGuard>,
    projection_epoch: i32,
    near_side: u32,
    near_patch: Option<[i32; 4]>,
}
pub(super) struct Highlands {
    pub(super) moving:shadow::Moving,
    paged: bool,
    audit_hits: bool,
    integrated_meadow: bool,
    sampling: u32,
    reference: u32,
    seed: u64,
    camera: wgpu::Buffer,
    clouds: Option<sky_water::Volume>,
    trace: wgpu::ComputePipeline,
    landscape: Option<Landscape>,
    display: wgpu::RenderPipeline,
    state: RefCell<State>,
}
/// Only generated worlds allocate these resources. Authored scenes share
/// the same edit journal, depth resolve, camera and sky.
struct Landscape {
    waves: wgpu::Buffer,
    hull_mask: bool,
    geometry: RefCell<wgpu::Buffer>,
    regions: std::cell::Cell<u32>,
    peak: std::cell::Cell<i32>,
    plants: wgpu::Buffer,
    walk: Option<wgpu::ComputePipeline>,
    resume: wgpu::ComputePipeline,
    tail: Option<wgpu::ComputePipeline>,
    shade_hits: Option<wgpu::ComputePipeline>,
    cloud_deck: Option<wgpu::ComputePipeline>,
    water_tile: wgpu::ComputePipeline,
    beam: wgpu::ComputePipeline,
    publish: Option<wgpu::ComputePipeline>,
    expand: wgpu::ComputePipeline,
    canopy: Option<wgpu::ComputePipeline>,
    sectors: Option<wgpu::ComputePipeline>,
    roof: wgpu::ComputePipeline,
    light: wgpu::ComputePipeline,
    near_patch: Option<wgpu::ComputePipeline>,
    nearby: Option<wgpu::ComputePipeline>,
    nearby_blocks: Option<wgpu::ComputePipeline>,
    resolve: Option<wgpu::ComputePipeline>,
    reconstruction: Option<wgpu::ComputePipeline>,
    horizon: Option<horizon::Pipelines>,
}
fn buffer(d: &wgpu::Device, size: u64, usage: wgpu::BufferUsages) -> wgpu::Buffer {
    d.create_buffer(&wgpu::BufferDescriptor {
        label: Some("Highlands"),
        size,
        usage,
        mapped_at_creation: false,
    })
}
fn bind(
    d: &wgpu::Device,
    layout: &wgpu::BindGroupLayout,
    buffers: &[Option<&wgpu::Buffer>],
) -> wgpu::BindGroup {
    bind_sky(d, layout, buffers, None)
}
fn bind_sky(
    d: &wgpu::Device,
    layout: &wgpu::BindGroupLayout,
    buffers: &[Option<&wgpu::Buffer>],
    clouds: Option<&sky_water::Volume>,
) -> wgpu::BindGroup {
    let mut entries: Vec<_> = buffers.iter().enumerate().filter_map(|(i, b)| {
        b.map(|b| wgpu::BindGroupEntry {
            binding: i as u32, resource: b.as_entire_binding(),
        })
    }).collect();
    if let Some(sky) = clouds {
        entries.push(wgpu::BindGroupEntry {
            binding: 12, resource: wgpu::BindingResource::TextureView(&sky.view),
        });
        entries.push(wgpu::BindGroupEntry {
            binding: 13, resource: wgpu::BindingResource::Sampler(&sky.sampler),
        });
    }
    d.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("Highlands"),
        layout,
        entries: &entries,
    })
}
// Original 3D noise corners for the two horizontal habitat slices,
// packed once per local Earth window, including a phase guard.
const MEADOW_WORDS: usize = 2 * (450 * 450 + 114 * 114);
// The cloud grid borrows one 16-byte continuation record per knot.
// Reserve a neighbour on the high side for the bilinear sample.
const SKY_INTERVAL: u32 = 3;
fn sky_knots(span: u32) -> u32 {
    span.saturating_sub(1) / SKY_INTERVAL + 2
}
#[test]
fn highlands_camera_cloud_grid_borrows_only_completed_slots() {
    // sharedSky() uses the direct integral on smaller images.
    for span in 4..=16384 {
        let knots = sky_knots(span);
        let last = (span - 1) / SKY_INTERVAL;
        assert!(last + 1 < knots && knots <= span);
        assert!((knots - 2) * SKY_INTERVAL < span);
        assert!((knots - 1) * SKY_INTERVAL >= span);
    }
}

// A display-sized window can grow beyond the adapter's history binding
// limit. The full-rate path still needs a second plane for meadowFront.
// Its two planes fit whenever the larger continuation buffer fits.
fn pixel_storage(n: u64, limit: u64, allow_history: bool, extra: u64, meadow: bool) -> (bool, u64) {
    let full = n * 32 + extra;
    if allow_history && full <= limit {
        (true, full)
    } else {
        (false, n * if meadow { 16 } else { 8 })
    }
}

#[test]
fn highlands_camera_screen_resize_retains_meadow_hits_on_small_bindings() {
    let limit = 128 << 20;
    let hd = 1920 * 1080;
    let uhd = 3840 * 2160;
    assert_eq!(pixel_storage(hd, limit, true, 160, true), (true, hd * 32 + 160));
    assert_eq!(pixel_storage(uhd, limit, true, 160, true), (false, uhd * 16));
    assert!(uhd * 16 + 144 <= limit);
    assert_eq!(pixel_storage(uhd, limit, true, 0, false), (false, uhd * 8));
    assert_eq!(pixel_storage(uhd, limit * 2, true, 160, true), (true, uhd * 32 + 160));
}

fn terrain_shader(curved: bool, simulation: bool) -> String {
    // Read exactly the source under test between iterations. The normal
    // executable remains self-contained. Keep tools/evaluate.py SHADERS
    // in sync so a live shader edit invalidates the captured gallery.
    macro_rules! source {
        ($file:literal) => {{
            #[cfg(any(test, feature = "worktree-shaders"))]
            let src = std::fs::read_to_string(concat!(
                env!("CARGO_MANIFEST_DIR"), "/src/", $file
            )).expect(concat!("missing renderer/src/", $file));
            #[cfg(not(any(test, feature = "worktree-shaders")))]
            let src = include_str!($file);
            src
        }};
    }
    let mut src = format!(
        "const TOP:i32={}; const ATLAS_VARIANTS:u32={}u;\n{}\n{}",
        field::earth::top(), habitat::ATLAS_VARIANTS,
        source!("bin/volume_fbm/trace.wgsl"),
        include_str!("ocean_field.wgsl")
    );
    src.push_str(&source!("interleaved.wgsl"));
    src.push_str(&source!("nearby.wgsl"));
    src.push_str(&source!("horizon.wgsl"));
    if simulation {
        src.push_str(&source!("highlands_weather.wgsl"));
    } else {
        src.push_str(&source!("bin/volume_fbm/static_weather.wgsl"));
    }
    if curved {
        src.push_str(include_str!("curved_flight.wgsl"));
    }
    src
}

#[test]
fn highlands_wgsl_is_valid() {
    use naga::valid::{Capabilities, ValidationFlags, Validator};
    let check = |source: &str, capabilities| {
        let module = naga::front::wgsl::parse_str(source)
            .unwrap_or_else(|e| panic!("{}", e.emit_to_string(source)));
        Validator::new(ValidationFlags::all(), capabilities)
            .validate(&module)
            .unwrap_or_else(|e| panic!("{}", e.emit_to_string(source)));
    };
    check(&terrain_shader(false, false), Capabilities::empty());
    check(&terrain_shader(false, true), Capabilities::empty());
    check(&terrain_shader(true, false), Capabilities::FLOAT64 | Capabilities::SHADER_INT64);
    check(&publish_shader(), Capabilities::empty());
    check(&shadow::source(), Capabilities::empty());
}

impl Highlands {
    pub(super) fn local_volume(&self) -> bool {
        self.landscape.is_some() && !self.paged
    }

    pub(super) fn new(gpu: &Gpu, world: &World, initial: Camera) -> Self {
        let d = &gpu.device;
        // Overlap the first exact density and climate window with plant
        // shadows and pipeline creation. Stream::update validates its bounds
        // against the actual first eye, including a late checkpoint restore.
        let base = (initial.position * 16.).floor().as_ivec3() >> 10u32;
        let origin = IVec3::new(base.x - 112, -24, base.z - 112);
        let device = d.clone();
        let recipe = highlands::recipe(world.seed());
        let generated = !world.is_empty_source();
        let paged = generated && (initial.far > 6000.
            || std::env::var_os("FRONTIER_FORCE_PAGES").is_some());
        let audit_hits = generated && std::env::var_os("FRONTIER_RANGE_HITS").is_some();
        let extend = generated
            && !paged
            && !audit_hits
            && initial.far == 6000.
            && field::earth::enabled()
            && horizon::requested();
        let local_earth = generated && !paged && !audit_hits && field::earth::enabled();
        let reference = if local_earth {
            sampling::reference_samples()
        } else {
            1
        };
        let (sampling, integrated_meadow) = if local_earth && reference == 1 {
            sampling::requested(!extend && std::env::var_os("FRONTIER_FLYOVER_PIPE").is_none())
        } else {
            (0, false)
        };
        let horizon = if extend {
            horizon::Cache::start(world.seed(), NativeEye::from_meters(initial.position))
        } else {
            horizon::Cache::default()
        };
        let pending = if !generated || paged {
            None
        } else {
            std::thread::Builder::new()
                .name("initial Highlands".into())
                .spawn(move || {
                    let grid = build(origin, recipe, true, None);
                    let upload = grid.upload_local(&device, None);
                    (origin, grid, upload)
                })
                .ok()
        };
        let uniform = wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST;
        let camera = buffer(d, std::mem::size_of::<View>() as u64, uniform);
        let clouds = (generated && field::earth::enabled() && !paged && gpu.weather_frame.is_some())
            .then(|| sky_water::Volume::new(d));
        let module = d.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("Highlands field"),
            source: wgpu::ShaderSource::Wgsl(terrain_shader(long_range::curved(), clouds.is_some()).into()),
        });
        let hull_mask = generated && (std::env::var_os("FRONTIER_ROWBOAT").is_some()
            || crate::shared_world::enabled());
        let make = |name: &str, resume: bool, layout: Option<&wgpu::PipelineLayout>| {
            let constants = [
                ("EARTH", f64::from(field::earth::enabled())),
                ("GAME_EDITS", 1.),
                ("HULL_MASK", f64::from(hull_mask)),
                ("INTEGRATE_MEADOW", f64::from(integrated_meadow)),
                ("PAGED", f64::from(paged)),
                ("LONG_EDIT_RAY", f64::from(name == "shadeHorizon")),
                ("SPHERICAL", f64::from(paged && long_range::curved())),
                ("AUDIT_HITS", f64::from(audit_hits)),
                ("SPATIAL_SAMPLES", f64::from(reference)),
                ("SKY_INTERVAL", f64::from(SKY_INTERVAL)),
                ("TREES", 1.),
                ("WIDTH", 4.),
                ("OCEAN", 1.),
                ("CACHE", 1.),
                ("PACKED", 1.),
                ("SPLIT", 100.),
                ("AUTO_SPLIT", 1.),
                ("WALK_ONLY", f64::from(name == "walkFront")),
                ("RESUME", f64::from(resume)),
                ("REQUEUE", f64::from(generated && !paged)),
                ("NEAR_VOLUME", f64::from(generated && !paged && field::earth::enabled())),
                ("LAST_WAVE", f64::from(name == "traceTail")),
                ("DEFER_MATERIALS", f64::from(generated && !paged)),
                ("SHADE_HITS", f64::from(name == "shadeHits")),
                ("INTERLEAVED", f64::from(sampling > 0)),
                ("AA_MODE", f64::from(sampling)),
                ("TEMPORAL", 1.),
                ("WILD", 1.),
                ("HIGHLANDS", 1.),
                ("CURVE", f64::from(field::CURVE)),
                ("ALPINE", 1.),
            ]
            .into_iter()
            .map(|(k, v)| (k.to_owned(), v))
            .collect();
            d.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                label: Some(name),
                module: &module,
                entry_point: Some(match name {
                    "traceTail" | "shadeHits" | "walkFront" => "trace",
                    _ => name,
                }),
                layout,
                compilation_options: wgpu::PipelineCompilationOptions {
                    constants: &constants,
                    ..Default::default()
                },
                cache: None,
            })
        };
        let trace = make(
            if generated { "trace" } else { "traceAuthored" },
            false,
            None,
        );
        let layout = d.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: None,
            bind_group_layouts: &[&trace.get_bind_group_layout(0)],
            push_constant_ranges: &[],
        });
        let trace = if paged && long_range::curved() {
            make("curvedTrace", false, Some(&layout))
        } else {
            trace
        };
        let present = d.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("Highlands scene depth"),
            source: wgpu::ShaderSource::Wgsl(shadow::source().into()),
        });
        let display = d.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("Highlands composite"),
            layout: None,
            vertex: wgpu::VertexState {
                module: &present,
                entry_point: Some("vertex"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            fragment: Some(wgpu::FragmentState {
                module: &present,
                entry_point: Some("fragment"),
                compilation_options: Default::default(),
                targets: &[Some(gpu.scene_format.into())],
            }),
            primitive: Default::default(),
            depth_stencil: Some(wgpu::DepthStencilState {
                format: wgpu::TextureFormat::Depth32Float,
                depth_write_enabled: true,
                depth_compare: wgpu::CompareFunction::LessEqual,
                stencil: Default::default(),
                bias: Default::default(),
            }),
            multisample: wgpu::MultisampleState {
                count: gpu.sample_count,
                ..Default::default()
            },
            multiview: None,
            cache: None,
        });
        Self {
            moving:shadow::Moving::new(d,&display,1),
            seed: world.seed(),
            paged,
            audit_hits,
            integrated_meadow,
            sampling,
            reference,
            camera,
            clouds,
            trace,
            display,
            landscape: generated.then(|| {
                let waves = buffer(d, std::mem::size_of::<OceanField>() as u64, uniform);
                let mut flora = atlas().to_vec();
                if !paged && field::earth::enabled() {
                    nearby::add_columns(&mut flora);
                }
                habitat::shadow_maps(
                    &mut flora,
                    gpu.visual_settings
                        .as_ref()
                        .unwrap()
                        .terrain_light_direction(),
                );
                let plants = d.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                    label: Some("Highlands plant atlas"),
                    contents: bytemuck::cast_slice(&flora),
                    usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
                });
                Landscape {
                    waves,
                    hull_mask,
                    geometry: RefCell::new(buffer(d, OCEAN_BYTES, GEOMETRY_USAGE)),
                    regions: std::cell::Cell::new(0),
                    peak: std::cell::Cell::new(0),
                    plants,
                    walk: (!paged && field::earth::enabled())
                        .then(|| make("walkFront", false, Some(&layout))),
                    resume: make("trace", true, Some(&layout)),
                    tail: (!paged).then(|| make("traceTail", true, Some(&layout))),
                    shade_hits: (!paged).then(|| make("shadeHits", false, Some(&layout))),
                    cloud_deck: (!paged && field::earth::enabled() && reference == 1)
                        .then(|| make("prepareSky", false, Some(&layout))),
                    water_tile: make("waterTile", false, Some(&layout)),
                    beam: make("beam", false, Some(&layout)),
                    publish: (!paged).then(|| publish_pipeline(d)),
                    expand: make("expand", false, Some(&layout)),
                    canopy: (!paged && field::earth::enabled())
                        .then(|| make("publishCanopy", false, Some(&layout))),
                    sectors: (!paged && field::earth::enabled())
                        .then(|| make("publishSectors", false, Some(&layout))),
                    roof: make("roofMap", false, Some(&layout)),
                    resolve: paged.then(|| make("resolveFlight",false,Some(&layout))),
                    reconstruction: (sampling > 0)
                        .then(|| make("resolveSamples", false, Some(&layout))),
                    light: make("illuminate", false, Some(&layout)),
                    near_patch: (!paged && field::earth::enabled())
                        .then(|| make("surveyPatch", false, Some(&layout))),
                    nearby: (!paged && field::earth::enabled())
                        .then(|| make("surveyNearby", false, Some(&layout))),
                    nearby_blocks: (!paged && field::earth::enabled())
                        .then(|| make("surveyNearbyBlocks", false, Some(&layout))),
                    horizon: extend.then(|| {
                        horizon::Pipelines::new(
                            d,
                            make("buildHorizon", false, None),
                            make("shadeHorizon", false, None),
                        )
                    }),
                }
            }),
            state: RefCell::new(State {
                activity: Default::default(),
                sequence: Default::default(),
                pages: Default::default(),
                horizon,
                edit_light: edit_light::Cache::new(),
                sky: Sky {
                    clock: None,
                    drift: glam::Vec2::ZERO,
                    light: gpu
                        .visual_settings
                        .as_ref()
                        .unwrap()
                        .terrain_light_direction(),
                    job: None,
                },
                origin: IVec3::splat(i32::MAX / 4),
                stream: Stream {
                    data: None,
                    pending,
                },
                grid: None,
                cache: None,
                edits: None,
                journal: crate::highland_edits::Edits::new(world),
                displaced: Default::default(),
                bind: None,
                frame: None,
                last: None,
                recorded: None,
                projection_epoch: 0,
                near_side: 0,
                near_patch: None,
            }),
        }
    }
    /// Only for the flyover survey. Keep the immutable
    /// plant atlas and pipelines. All seed-specific buffers, streaming work
    /// and projection history must start fresh, even at identical coordinates.
    pub(super) fn survey_seed(&mut self, world: &World) {
        self.seed = world.seed();
        self.state.get_mut().pages = Default::default();
        let s = self.state.get_mut();
        s.origin = IVec3::splat(i32::MAX / 4);
        s.stream = Stream { data: None, pending: None };
        s.activity = Default::default();
        s.sequence = Default::default();
        s.journal = crate::highland_edits::Edits::new(world);
        s.displaced.clear();
        s.edit_light = edit_light::Cache::new();
        s.horizon = horizon::Cache::default();
        s.grid = None;
        s.cache = None;
        s.edits = None;
        s.bind = None;
        s.frame = None;
        s.last = None;
        s.recorded = None;
        s.projection_epoch = 0;
        s.near_side = 0;
        s.near_patch = None;
    }
    pub(super) fn update(&mut self, _d: &wgpu::Device, world: &World) {
        let state = self.state.get_mut();
        let changed = state.journal.update(world);
        state.journal.update_water(world, &state.displaced, changed);
        if self.landscape.is_some() {
            state.edit_light.refresh(world, state.sky.light, &mut state.journal);
        }
        if changed {
            state.horizon.previous = None;
            state.last = None;
            state.recorded = None;
        }
    }
    pub(super) fn ocean(&self, q: &wgpu::Queue, surface: Option<&crate::voxel_waves::Surface>) {
        let Some(terrain) = &self.landscape else {
            return;
        };
        use crate::voxel_waves::{MAX_LIFT, REGIONS, SIDE};
        // Shader binding 6 stores the signed wake tiles instead of viewer history.
        const _: () = assert!(REGIONS == 4 && SIDE == 128 && MAX_LIFT == 8);
        let mut origins = [[0i32; 4]; REGIONS];
        let mut count = 0;
        let mut state = self.state.borrow_mut();
        state.displaced.clear();
        if let Some(surface) = surface {
            surface.publish_highlands(&mut state.displaced, |header, packed| {
                origins[count] = header;
                debug_assert_eq!(packed.len(), SIDE * SIDE);
                q.write_buffer(
                    &terrain.geometry.borrow(),
                    (64 + count * SIDE * SIDE) as u64,
                    packed,
                );
                count += 1;
            });
        }
        let displaced = state.displaced.len();
        state.activity.peak_displaced = state.activity.peak_displaced.max(displaced);
        state.activity.displaced_frames += u64::from(displaced != 0);
        state.activity.wake_frames += u64::from(count != 0);
        terrain.regions.set(count as u32);
        if count > 0 {
            q.write_buffer(&terrain.geometry.borrow(), 0, bytemuck::cast_slice(&origins[..count]));
        }
        if terrain.hull_mask {
            let mask = surface.and_then(|s| s.dry_hull.as_ref())
                .map(|h| h.water_mask()).unwrap_or_default();
            q.write_buffer(&terrain.geometry.borrow(), WAKE_BYTES, bytemuck::bytes_of(&mask));
        }
        let field = surface.map_or_else(Default::default, |s| s.ocean.field);
        terrain.peak.set(field.grid[2]);
        q.write_buffer(&terrain.waves, 0, bytemuck::bytes_of(&field));
    }
    pub(super) fn encode(
        &self,
        gpu: &Gpu,
        encoder: &mut wgpu::CommandEncoder,
        camera: Camera,
        size: [u32; 2],
        timestamp_writes: Option<wgpu::ComputePassTimestampWrites<'_>>,
        stages: Option<&crate::gpu_probe::VegetationTiming<'_>>,
    ) -> Result<()> {
        self.moving.encode(gpu,encoder,camera);
        // Submit each offline subsample separately. Its uniform write must
        // precede that dispatch, with no CPU readback until the final image.
        // The game and timed runs always encode just one sample.
        for sample in 0..self.reference - 1 {
            let mut frame = gpu.device.create_command_encoder(&Default::default());
            self.encode_sample(gpu, &mut frame, camera, size, None, None, sample)?;
            gpu.queue.submit(Some(frame.finish()));
        }
        self.encode_sample(gpu, encoder, camera, size, timestamp_writes, stages, self.reference - 1)
    }

    fn encode_sample(
        &self,
        gpu: &Gpu,
        encoder: &mut wgpu::CommandEncoder,
        camera: Camera,
        size: [u32; 2],
        timestamp_writes: Option<wgpu::ComputePassTimestampWrites<'_>>,
        stages: Option<&crate::gpu_probe::VegetationTiming<'_>>,
        sample: u32,
    ) -> Result<()> {
        let d = &gpu.device;
        let [width, height] = size;
        let mut s = self.state.borrow_mut();
        let State { journal, edits, .. } = &mut *s;
        if journal.upload(d, &gpu.queue, edits)? {
            s.bind = None;
        }
        let storage = wgpu::BufferUsages::STORAGE;
        let n = u64::from(width) * u64::from(height);
        let generated = self.landscape.is_some();
        // Validate all requested frame buffers before allocation. A binding
        // limit should produce an actionable error, never a device panic.
        let limit = u64::from(d.limits().max_storage_buffer_binding_size).min(d.limits().max_buffer_size);
        let work_bytes = n * 16 + 144;
        if n * 8 > limit || (generated && work_bytes > limit) {
            return Err(format!("native volume frame {width}x{height} exceeds the device storage limit ({limit} bytes per binding)").into());
        }
        // Paged flight writes its current winner to work.jobs. It
        // neither resumes beams nor records temporal dry-hit history.
        // Keep the additional three words of vec2 only for an audit.
        // Two camera records live past the four complete image planes.
        // The measurement plane may be full even during movement.
        let rays = hit_audit::extra_bytes(self.audit_hits, self.paged)
            + if self.sampling > 0 { 20 * 8 } else { 0 };
        let (history, pixel_bytes) = pixel_storage(
            n, limit, generated && (!self.paged || self.audit_hits), rays, self.integrated_meadow,
        );
        if self.audit_hits && !history {
            return Err(format!("Flight hit audit needs {} bytes in one buffer", n * 32 + rays).into());
        }
        if self.reference > 1 && !history {
            return Err("Spatial reference needs 32 bytes per pixel".into());
        }
        if s.frame.as_ref().is_none_or(|f| f.size != size) {
            // A new buffer contains neither dry hits nor valid beam metadata.
            s.last = None;
            s.recorded = None;
            s.projection_epoch = 0;
            let pixels = buffer(d, pixel_bytes,
                storage | wgpu::BufferUsages::COPY_SRC);
            let work =
                generated.then(|| buffer(d, work_bytes, storage | wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::COPY_SRC));
            s.frame = Some(Frame {
                size,
                display: bind(
                    d,
                    &self.display.get_bind_group_layout(0),
                    &[Some(&self.camera), Some(&pixels)],
                ),
                pixels,
                beams: generated.then(|| {
                    buffer(
                        d,
                        // The shared pipeline layout includes a beam binding.
                        if self.paged { 48 } else { u64::from(width.div_ceil(4) * height.div_ceil(4)) * 48 },
                        storage,
                    )
                }),
                work,
            });
            s.bind = None;
        }
        let native = NativeEye::from_meters(camera.position);
        let cell = IVec3::from_slice(&native.cell);
        let origin = s.origin;
        let mut refresh = None;
        let paged = self.paged;
        if generated && (camera.far > range_limit() || (!paged && camera.far > 6000.)) {
            return Err("Reinitialize Highlands to change the traversal range".into());
        }
        if generated && !paged {
            if self.landscape.as_ref().is_some_and(|v| v.horizon.is_some()) {
                s.horizon.prefetch(self.seed, native);
            }
            let started = std::time::Instant::now();
            if let Some((next, upload)) =
                s.stream
                    .update(d, cell >> 10u32, origin, highlands::recipe(self.seed), true)?
            {
                let (updates, capacity) = s.stream.data.as_ref().unwrap().local_counts();
                let cold = s.grid.is_none();
                let packet = upload.slots.as_ref().map_or(0, wgpu::Buffer::size);
                s.activity.publish(cold, packet, updates, started.elapsed().as_micros() as u64);
                let n = SIDE * SIDE * layers();
                // One pair of saturation limits per 8x8 roof tile.
                let limits = SIDE.div_ceil(8).pow(2);
                let earth = field::earth::enabled();
                let meadow = MEADOW_WORDS * usize::from(earth);
                let words = n + 2 + local_tile_words() * capacity as usize + meadow
                    + limits + SIDE * SIDE * (layers() + 1);
                let bytes = words as u64 * 4;
                refresh = Some(updates);
                if bytes > limit {
                    return Err(format!("Highlands terrain needs {bytes} bytes, GPU allows {limit}").into());
                }
                if earth {
                    let (side, size) = geometry_layout(capacity, limit)?;
                    let terrain = self.landscape.as_ref().unwrap();
                    let mut geometry = terrain.geometry.borrow_mut();
                    if geometry.size() != size || side != s.near_side {
                        // Growth already schedules every mixed tile for
                        // expansion. Carry only the authored wave input.
                        let next = buffer(d, size, GEOMETRY_USAGE);
                        encoder.copy_buffer_to_buffer(&geometry, 0, &next, 0, SURFACE_BYTES);
                        *geometry = next;
                        s.near_patch = None;
                    }
                    s.near_side = side;
                }
                if s.cache.as_ref().is_none_or(|b| b.size() != bytes) {
                    s.cache = Some(buffer(d, bytes, storage | wgpu::BufferUsages::COPY_DST));
                    s.near_patch = None;
                }
                upload.publish(
                    d,
                    encoder,
                    self.landscape.as_ref().unwrap().publish.as_ref().unwrap(),
                    s.grid.as_ref(),
                    s.cache.as_ref().unwrap(),
                    updates,
                );
                s.grid = Some(upload.grid);
                s.origin = next;
                s.bind = None;
            }
        }
        if !paged && s.bind.is_none() {
            // Hits, beam certificates and reprojection are world-relative.
            // Rebinding an overlapping stream window or an illumination
            // buffer preserves the same geometry at every native cell.
            // survey_seed, journal.update and frame replacement invalidate
            // history at the point where an actual dependency changes.
            let f = s.frame.as_ref().unwrap();
            let geometry = self.landscape.as_ref().map(|v| v.geometry.borrow());
            s.bind = Some(bind_sky(
                d,
                &self.trace.get_bind_group_layout(0),
                &[
                    Some(&self.camera),
                    s.grid.as_ref(),
                    Some(&f.pixels),
                    s.edits.as_ref(),
                    f.beams.as_ref(),
                    s.cache.as_ref(),
                    geometry.as_deref(),
                    f.work.as_ref(),
                    self.landscape.as_ref().map(|v| &v.plants),
                    self.landscape.as_ref().map(|v| &v.waves),
                ],
                self.clouds.as_ref(),
            ));
            if let Some((pipelines, terrain)) = self.landscape.as_ref().and_then(|v| {
                v.horizon.as_ref().map(|p| (p, v))
            }) {
                let State { horizon, grid, cache, edits, frame, .. } = &mut *s;
                horizon.bind(
                    d,
                    pipelines,
                    &self.camera,
                    grid.as_ref().unwrap(),
                    &frame.as_ref().unwrap().pixels,
                    edits.as_ref().unwrap(),
                    cache.as_ref().unwrap(),
                    geometry.as_deref().unwrap(),
                    &terrain.plants,
                    &terrain.waves,
                    self.clouds.as_ref(),
                );
            }
        }
        let mut horizon_changed = false;
        if let Some(pipelines) = self.landscape.as_ref().and_then(|v| v.horizon.as_ref()) {
            s.horizon.active = camera.far == 6000. && cell.y >= -highlands::DATUM;
            if s.horizon.active {
                horizon_changed = s.horizon.update(gpu, pipelines, self.seed, native)?;
            }
        }
        let forward = camera.direction();
        let right = forward.cross(camera.view_up()).normalize();
        let half = (0.5 * camera.fov_y.to_radians()).tan();
        let mut sun = glam::Vec3::new(0.57, 0.48, -0.7).normalize();
        let mut clouds = 0.45;
        if let Some(settings) = &gpu.visual_settings {
            clouds = settings.overcast;
            sun = settings.terrain_light_direction();
        }
        let time = gpu.water_time.get();
        let mut wind = glam::Vec2::new(4., 5.);
        let mut rain = 0f32;
        let mut solver = [[0.; 4]; 3];
        if let Some(frame) = &gpu.weather_frame {
            let fraction = gpu.weather_fraction;
            let v = frame.interpolate_wind(camera.position, fraction);
            wind = glam::Vec2::new(v.x, v.z);
            let air = sky_water::column(&frame.previous, camera.position)
                .lerp(sky_water::column(&frame.current, camera.position), fraction);
            if let Some(volume) = &self.clouds {
                solver = volume.prepare(&gpu.queue, frame, fraction, cell);
            }
            rain = (air.x / 15.).clamp(0., 1.).sqrt();
            clouds = clouds.max((1. - (-air.y * 2600.).exp()).max(rain));
        }
        let (day, moon) = gpu
            .visual_settings
            .as_ref()
            .and_then(|v| v.celestial)
            .map_or((1., 0.), |l| {
                ((l.daylight + 0.26 * l.twilight).min(1.), l.moonlight)
            });
        let relight = s.sky.advance(
            time, wind, sun, gpu, self.landscape.as_ref().map(|t| &t.plants),
        );
        let range = if paged { camera.far } else { camera.far.min(6000.) } * 16.;
        // Diagnostic only. Preserve the 6 km camera, stream, and simulation.
        // Count both the shortened traversal and any change in miss shading.
        #[cfg(feature = "worktree-shaders")]
        let range = diagnostic_range_m().map_or(range, |m| range.min(m as f32 * 16.));
        let opaque = generated && !s.journal.cuts_deep_water(cell.to_array(), range);
        let current_patch = if generated && !paged && field::earth::enabled() {
            nearby::window(cell, forward, s.origin, s.stream.data.as_deref().unwrap(), s.near_side)
        } else {
            [0; 4]
        };
        let mut view = View {
            eye: cell.as_vec3().extend(range).to_array(),
            forward: forward.extend(camera.far).to_array(),
            // Page entry owns right.w on long-range flight. A local
            // offline reference uses it to defer the linear resolve
            // only on samples whose horizon is actually dispatched.
            right: (right * (half * width as f32 / height as f32))
                .extend(f32::from(self.reference > 1 && s.horizon.active))
                .to_array(),
            up: (right.cross(forward) * half)
                .extend(
                    self.landscape
                        .as_ref()
                        .map_or(0., |v| v.regions.get() as f32),
                )
                .to_array(),
            size: [width, height, self.seed as u32, sample],
            origin: s.origin.extend(2 * i32::from(opaque)).to_array(),
            sunlight: sun.extend(clouds).to_array(),
            drift: [s.sky.drift.x, s.sky.drift.y, wind.x, wind.y],
            // The local solver has already scattered light along
            // the ray. Reserve the uniform rain pass for other modes.
            weather: [day, moon, if self.clouds.is_some() { 0. } else { rain }, time],
            shadow: s
                .sky
                .light
                .extend(s.journal.light_flags(s.edit_light.probes))
                .to_array(),
            crowns: s.edit_light.tops,
            native,
            previous_patch: s.near_patch.unwrap_or_default(),
            current_patch,
            solver,
            sky_controls: [
                gpu.visual_settings.as_ref().map_or(0.48, |v| v.cloud_coverage),
                1450., 2750., 0.,
            ],
        };
        s.activity.encoded += 1;
        if paged {
            gpu.queue.write_buffer(&self.camera, 0, bytemuck::bytes_of(&view));
            return self.encode_pages(gpu, &mut s, view, timestamp_writes);
        }
        // Only the native path can cache a complete set of dry hits.
        // Sparse display history shares the allocation, so any transition
        // into native reuse first records a fresh complete frame.
        let key = HitKey::new(&view, self.landscape.as_ref().map_or(0, |v| v.peak.get()));
        // Translation preserves every quantized ray direction. Tag beam
        // proofs with their projection, even when the old slab still fits a
        // rotated view. Saturation disables reuse until frame reallocation.
        if self.reference > 1 || s.last.is_none_or(|last| last.projection != key.projection) {
            s.projection_epoch = (s.projection_epoch + 1).min(i32::MAX >> 3);
        }
        if s.projection_epoch < i32::MAX >> 3 {
            view.origin[3] |= s.projection_epoch << 3;
        }
        let same = history && self.reference == 1 && !self.audit_hits && s.last == Some(key);
        let previous = s.last;
        let resolve = s.sequence.prepare(
            self.sampling, previous, key, !history, &mut view,
        );
        // A stationary temporal sequence still samples different parts
        // of each pixel. It owns both history planes until a reset.
        // Water alone can move the meadow guard or expose a dry tunnel.
        // Keep the dry archive separate from the temporal sample sequence.
        let record = (same && !resolve)
            .then(|| s.journal.dry_guard(opaque, self.integrated_meadow));
        let reuse = record.is_some() && record == s.recorded;
        if reuse {
            s.activity.reused += 1;
            view.origin[3] |= 1;
        } else if record.is_some() {
            view.origin[3] |= 4;
        }
        s.last = Some(key);
        s.recorded = record;
        // Reusable across lighting and journal updates. The patch stores
        // only unedited terrain and possible growth. A ray that may
        // intersect an edit still goes through normal edit resolution.
        let mut survey = None;
        if let Some(pipe) = self.landscape.as_ref().and_then(|l| l.near_patch.as_ref()) {
            if current_patch[3] != 0 && s.near_patch != Some(current_patch) {
                let previous = s.near_patch;
                let side = s.near_side;
                s.activity.patch(previous, current_patch, side);
                s.near_patch = Some(current_patch);
                survey = Some(pipe);
            }
        }
        gpu.queue
            .write_buffer(&self.camera, 0, bytemuck::bytes_of(&view));
        let f = s.frame.as_ref().unwrap();
        if let Some(work) = &f.work {
            // Clear just the three live queue counts. Two later words
            // retain the local tree census until the next beam dispatch.
            // The paged path manages separate counters in encode_pages.
            encoder.clear_buffer(work, 0, Some(12));
        }
        let mut p = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
            label: Some("Highlands visibility"),
            timestamp_writes,
        });
        p.set_bind_group(0, s.bind.as_ref().unwrap(), &[]);
        let Some(terrain) = &self.landscape else {
            p.set_pipeline(&self.trace);
            p.dispatch_workgroups(width.div_ceil(8), height.div_ceil(8), 1);
            return Ok(());
        };
        if let Some(count) = refresh {
            p.set_pipeline(&terrain.roof);
            p.dispatch_workgroups(29, 29, 1);

            if count > 0 {
                p.set_pipeline(&terrain.expand);
                p.dispatch_workgroups(256, count.div_ceil(256), 1);
                // Neighbouring expansion groups must finish before reading
                // the immutable root descriptors and overhang masks.
                if let Some(canopy) = &terrain.canopy {
                    p.set_pipeline(canopy);
                    p.dispatch_workgroups(count.div_ceil(64), 1, 1);
                }
                if let Some(sectors) = &terrain.sectors {
                    p.set_pipeline(sectors);
                    p.dispatch_workgroups(256, count.div_ceil(256), 1);
                }
            }
        }
        if refresh.is_some() || relight {
            p.set_pipeline(&terrain.light);
            p.dispatch_workgroups(29, 57, (layers() as u32).div_ceil(4));
        }
        if let Some(pipe) = survey {
            let side = s.near_side;
            p.set_pipeline(pipe);
            p.dispatch_workgroups(side / 8, side / 8, 1);
            if let Some(nearby) = &terrain.nearby {
                p.set_pipeline(nearby);
                p.dispatch_workgroups(side / 16, side / 16, 1);
            }
            if let Some(blocks) = &terrain.nearby_blocks {
                p.set_pipeline(blocks);
                p.dispatch_workgroups((side / 64).div_ceil(8), (side / 64).div_ceil(8), 16);
            }
        }
        if (cell.y + highlands::DATUM).abs() <= 256 {
            p.set_pipeline(&terrain.water_tile);
            p.dispatch_workgroups(16, 64, 1);
        }
        // Share the seven asynchronous stage spans with the rolling
        // renderer. These paths are exclusive. No pass break or readback
        // is added, and skipped stages still get both time boundaries.
        let mark = |pass: &mut wgpu::ComputePass<'_>, index: u32| {
            if let Some(timing) = stages {
                pass.write_timestamp(timing.query, timing.first + 8 + index);
            }
        };
        mark(&mut p, 0);
        if !reuse {
            p.set_pipeline(&terrain.beam);
            p.dispatch_workgroups(width.div_ceil(32), height.div_ceil(32), 1);
        }
        mark(&mut p, 1);
        let stride = view.native.cell[3].max(1) as u32;
        // Extra diagonal samples share the existing work queue. The two
        // phases never own the same pixel. Stops use the old local archive.
        let planes = if stride > 1 && view.native.phase[3] & (1 << 17) == 0
            && sampling::paired(self.sampling)
        { 2 } else { 1 };
        if !reuse {
            if let Some(walk) = &terrain.walk {
                p.set_pipeline(walk);
                p.dispatch_workgroups(width.div_ceil(8 * stride), height.div_ceil(8 * stride), planes);
            }
        }
        p.set_pipeline(&self.trace);
        p.dispatch_workgroups(width.div_ceil(8 * stride), height.div_ceil(8 * stride), planes);
        mark(&mut p, 2);
        if !reuse {
            p.set_pipeline(&terrain.resume);
            // The queue cannot contain more entries than primary rays.
            // Its row stride remains the full width in the WGSL kernel.
            let groups = width.div_ceil(8);
            let samples = width.div_ceil(stride) * height.div_ceil(stride) * planes;
            p.dispatch_workgroups(groups, samples.div_ceil(64 * groups), 1);
            if let Some(tail) = &terrain.tail {
                p.set_pipeline(tail);
                p.dispatch_workgroups(groups, samples.div_ceil(64 * groups), 1);
            }
        }
        mark(&mut p, 3);
        // All continuations have published their exact dry hit. The same
        // queue can now hold cloud radiance and transmittance. Cover the
        // last interpolation neighbour even when a row ends mid tile.
        if let Some(deck) = &terrain.cloud_deck {
            p.set_pipeline(deck);
            p.dispatch_workgroups(sky_knots(width).div_ceil(8), sky_knots(height).div_ceil(8), 1);
        }
        // Regroup neighbouring pixels for material, water and lighting.
        if let Some(shade) = &terrain.shade_hits {
            p.set_pipeline(shade);
            p.dispatch_workgroups(width.div_ceil(8 * stride), height.div_ceil(8 * stride), planes);
        }
        mark(&mut p, 4);
        if resolve {
            p.set_pipeline(terrain.reconstruction.as_ref().unwrap());
            p.dispatch_workgroups(width.div_ceil(8), height.div_ceil(8), 1);
        }
        // Fill only missing colours after motion history has been saved.
        // Native hit records and reconstruction history remain unchanged.
        if let Some(pipelines) = &terrain.horizon {
            s.horizon.dispatch(&mut p, pipelines, horizon_changed, size);
        }
        Ok(())
    }
    pub(super) fn draw(&self, pass: &mut wgpu::RenderPass<'_>) {
        let state = self.state.borrow();
        pass.set_pipeline(&self.display);
        pass.set_bind_group(0, &state.frame.as_ref().unwrap().display, &[]);
        pass.set_bind_group(1, &self.moving.bind, &[]);
        pass.draw(0..3, 0..1);
    }
}

#[test]
fn highlands_camera_preserves_planes_and_pick_range() {
    use frontier_world::{raycast_cells, Material};
    use glam::DVec3;
    let q = NativeEye::SCALE;
    for x in [-16_777_217, -1, 0, 16_777_217] {
        for phase in [0, 1, q / 2, q - 1] {
            let p = DVec3::new(f64::from(x) + f64::from(phase) / f64::from(q), -1., 7.) / 16.;
            let origin = NativeEye::from_meters(p);
            assert_eq!(origin.cell, [x, -1 - highlands::DATUM, 7, 0]);
            assert_eq!(origin.phase, [phase, 0, 0, 0]);
            for sign in [-1, 1] {
                let backwards = sign < 0;
                let first = x - i32::from(backwards && phase == 0);
                let gap = if backwards && phase != 0 { phase } else { q - phase };
                let distance = f64::from(gap) / (16. * f64::from(q));
                let pick = |limit| {
                    raycast_cells(p.to_array(), [f64::from(sign), 0., 0.], limit, |c| {
                        (c.x == i64::from(first + sign)).then_some(Material::Stone)
                    })
                };
                assert!(pick(distance * 0.999).is_none());
                let hit = pick(distance).unwrap();
                assert_eq!(hit.distance, distance);
                assert_eq!(hit.normal, [-sign, 0, 0]);
            }
        }
    }
}

#[test]
fn highlands_camera_reuses_only_identical_dry_hits() {
    use glam::DVec3;
    let mut v: View = bytemuck::Zeroable::zeroed();
    v.forward[3] = 6000.;
    let start = DVec3::new(-37037., 500., 23399.);
    v.native = NativeEye::from_meters(start);
    let first = HitKey::new(&v, 0);
    assert!(first == HitKey::new(&v, 0));
    v.native = NativeEye::from_meters(start + DVec3::X * 0.05);
    let moved = HitKey::new(&v, 0);
    assert_eq!(first.native.cell, moved.native.cell);
    assert_eq!(first.projection, moved.projection);
    assert!(first != moved);
    v.native = NativeEye::from_meters(start);
    assert!(first == HitKey::new(&v, 0));
    assert!(first != HitKey::new(&v, 1));
    v.forward[3] = 100.;
    assert!(first != HitKey::new(&v, 0));
}

#[cfg(feature = "worktree-shaders")]
fn diagnostic_range_m() -> Option<u32> {
    static LIMIT: std::sync::OnceLock<Option<u32>> = std::sync::OnceLock::new();
    *LIMIT.get_or_init(|| {
        std::env::var("FRONTIER_EVAL_RANGE_M").ok()?.parse().ok()
            .filter(|m| (1..6000).contains(m))
    })
}
