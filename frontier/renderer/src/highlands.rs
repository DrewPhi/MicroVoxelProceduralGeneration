//! In-game terrain pass. Use the game's camera, ocean, world revisions
//! and depth attachment, with the same field and traversal as the viewer.
use crate::{Camera, Gpu, OceanField, Result};
use frontier_world::{highlands, volume_fbm as field, World};
use glam::IVec3;
use std::cell::RefCell;
use wgpu::util::DeviceExt;
#[path = "bin/volume_fbm/habitat.rs"]
mod habitat;
#[path = "highlands_shoots.rs"]
mod highlands_shoots;
include!("bin/volume_fbm/grid.rs");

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
                // The immutable pigments precede the oriented shadow maps.
                let offset = atlas().len() - habitat::ATLAS_VARIANTS;
                gpu.queue.write_buffer(
                    plants,
                    offset as u64 * 4,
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
type Tops = [[i32; 4]; 128];

/// A missing or colliding entry simply pays for the regular edit walk.
/// Only lower an instance bound after checking every occupied sample.
fn crown_tops(world: &World) -> Tops {
    let mut tops = [[0; 4]; 128];
    let mut checked = std::collections::HashSet::new();
    let flora = Flora(world.seed());
    for (c, m) in world.terrain_edits().step_by(113).take(4096) {
        if m != frontier_world::Material::Air {
            continue;
        }
        let Some((site, _)) = flora.lookup(c) else {
            continue;
        };
        if !site.is_tree() || !checked.insert(site.root) {
            continue;
        }
        let mut height = 0;
        site.visit_occupied(atlas(), |v| {
            if v.y < height {
                return;
            }
            let p = site.root + v;
            let at = frontier_world::Cell {
                x: p.x.into(),
                y: (p.y + highlands::DATUM).into(),
                z: p.z.into(),
            };
            if world.cell_overrides(at).0 != Some(frontier_world::Material::Air) {
                height = v.y + 1;
            }
        });
        let [x, y, z] = site.root.to_array();
        let index = ((x as u32)
            .wrapping_mul(73)
            .wrapping_add((z as u32).wrapping_mul(37)))
            & 127;
        tops[index as usize] = [x, y, z, height + 1];
        if checked.len() == 128 {
            break;
        }
    }
    tops
}

struct CrownCache {
    tops: Tops,
    pending: Option<std::thread::JoinHandle<(World, Tops)>>,
    needed: bool,
    source: Option<frontier_world::SolidSnapshot>,
}
impl CrownCache {
    fn refresh(&mut self, world: &World, changed: bool) {
        if changed
            && !self
                .source
                .as_ref()
                .is_some_and(|old| world.matches_solid_snapshot(old))
        {
            self.source = None;
            self.tops = [[0; 4]; 128];
            self.needed = true;
        }
        if self.pending.as_ref().is_some_and(|job| job.is_finished()) {
            if let Ok((source, tops)) = self.pending.take().unwrap().join() {
                if world.shares_source_lineage(&source) && world.shares_terrain_edits(&source) {
                    self.tops = tops;
                    self.source = Some(source.solid_snapshot());
                    self.needed = false;
                }
            }
        }
        if self.needed && self.pending.is_none() {
            self.needed = false;
            if world.terrain_edits().len() > 512 {
                let source = world.clone();
                self.pending = std::thread::Builder::new()
                    .name("edited plant bounds".into())
                    .spawn(move || {
                        let tops = crown_tops(&source);
                        (source, tops)
                    })
                    .ok();
            }
        }
    }
}

#[path = "long_range.rs"]
mod long_range;
pub(crate) fn range_limit() -> f32 {
    if field::earth::enabled() { 800_000. } else { 6000. }
}

struct State {
    pages: long_range::Cache,
    crowns: CrownCache,
    sky: Sky,
    origin: IVec3,
    stream: Stream,
    grid: Option<wgpu::Buffer>,
    cache: Option<wgpu::Buffer>,
    edits: Option<wgpu::Buffer>,
    journal: crate::highland_edits::Edits,
    bind: Option<wgpu::BindGroup>,
    frame: Option<Frame>,
    last: Option<([f32; 16], i32)>,
    recorded: bool,
    projection_epoch: i32,
}
pub(super) struct Highlands {
    paged: bool,
    audit_hits: bool,
    seed: u64,
    camera: wgpu::Buffer,
    trace: wgpu::ComputePipeline,
    landscape: Option<Landscape>,
    display: wgpu::RenderPipeline,
    state: RefCell<State>,
}
/// Only generated worlds allocate these resources. Authored scenes share
/// the same edit journal, depth resolve, camera and sky.
struct Landscape {
    waves: wgpu::Buffer,
    wake: wgpu::Buffer,
    regions: std::cell::Cell<u32>,
    peak: std::cell::Cell<i32>,
    plants: wgpu::Buffer,
    resume: wgpu::ComputePipeline,
    water_tile: wgpu::ComputePipeline,
    beam: wgpu::ComputePipeline,
    expand: wgpu::ComputePipeline,
    roof: wgpu::ComputePipeline,
    light: wgpu::ComputePipeline,
    resolve: Option<wgpu::ComputePipeline>,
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
    d.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("Highlands"),
        layout,
        entries: &buffers
            .iter()
            .enumerate()
            .filter_map(|(i, b)| {
                b.map(|b| wgpu::BindGroupEntry {
                    binding: i as u32,
                    resource: b.as_entire_binding(),
                })
            })
            .collect::<Vec<_>>(),
    })
}
impl Highlands {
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
        let pending = if !generated || paged {
            None
        } else {
            std::thread::Builder::new()
                .name("initial Highlands".into())
                .spawn(move || {
                    let grid = build(origin, recipe, true, None);
                    let upload = grid.upload(&device);
                    (origin, grid, upload)
                })
                .ok()
        };
        let uniform = wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST;
        let camera = buffer(d, std::mem::size_of::<View>() as u64, uniform);
        let mut src = format!(
            "const TOP:i32={}; const ATLAS_VARIANTS:u32={}u;\n{}\n{}",
            field::earth::top(), habitat::ATLAS_VARIANTS,
            include_str!("bin/volume_fbm/trace.wgsl"),
            include_str!("ocean_field.wgsl")
        );
        if long_range::curved() {
            src.push_str(include_str!("curved_flight.wgsl"));
        }
        let module = d.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("Highlands field"),
            source: wgpu::ShaderSource::Wgsl(src.into()),
        });
        let make = |name: &str, resume: bool, layout: Option<&wgpu::PipelineLayout>| {
            let constants = [
                ("EARTH", f64::from(field::earth::enabled())),
                ("GAME_EDITS", 1.),
                ("PAGED", f64::from(paged)),
                ("SPHERICAL", f64::from(paged && long_range::curved())),
                ("AUDIT_HITS", f64::from(audit_hits)),
                ("TREES", 1.),
                ("WIDTH", 4.),
                ("OCEAN", 1.),
                ("CACHE", 1.),
                ("PACKED", 1.),
                ("SPLIT", 100.),
                ("AUTO_SPLIT", 1.),
                ("RESUME", f64::from(resume)),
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
                entry_point: Some(name),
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
            source: wgpu::ShaderSource::Wgsl(include_str!("highlands.wgsl").into()),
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
            seed: world.seed(),
            paged,
            audit_hits,
            camera,
            trace,
            display,
            landscape: generated.then(|| {
                let waves = buffer(d, std::mem::size_of::<OceanField>() as u64, uniform);
                let mut flora = atlas().to_vec();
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
                    wake: buffer(
                        d,
                        64 + 4 * 128 * 128 + 4 * 512 * 512,
                        wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
                    ),
                    regions: std::cell::Cell::new(0),
                    peak: std::cell::Cell::new(0),
                    plants,
                    resume: make("trace", true, Some(&layout)),
                    water_tile: make("waterTile", false, Some(&layout)),
                    beam: make("beam", false, Some(&layout)),
                    expand: make("expand", false, Some(&layout)),
                    roof: make("roofMap", false, Some(&layout)),
                    resolve: paged.then(|| make("resolveFlight",false,Some(&layout))),
                    light: make("illuminate", false, Some(&layout)),
                }
            }),
            state: RefCell::new(State {
                pages: Default::default(),
                crowns: CrownCache {
                    tops: [[0; 4]; 128],
                    pending: None,
                    needed: true,
                    source: None,
                },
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
                bind: None,
                frame: None,
                last: None,
                recorded: false,
                projection_epoch: 0,
            }),
        }
    }
    /// Only for the fixed-light, no-simulation survey. Keep the immutable
    /// plant atlas and pipelines. All seed-specific buffers, streaming work
    /// and projection history must start fresh, even at identical coordinates.
    pub(super) fn survey_seed(&mut self, world: &World) {
        self.seed = world.seed();
        self.state.get_mut().pages = Default::default();
        let s = self.state.get_mut();
        s.origin = IVec3::splat(i32::MAX / 4);
        s.stream = Stream { data: None, pending: None };
        s.journal = crate::highland_edits::Edits::new(world);
        s.crowns = CrownCache { tops: [[0; 4]; 128], pending: None, needed: true, source: None };
        s.grid = None;
        s.cache = None;
        s.edits = None;
        s.bind = None;
        s.frame = None;
        s.last = None;
        s.recorded = false;
        s.projection_epoch = 0;
    }
    pub(super) fn update(&mut self, _d: &wgpu::Device, world: &World) {
        let state = self.state.get_mut();
        let changed = state.journal.update(world);
        if self.landscape.is_some() {
            state.crowns.refresh(world, changed);
        }
        if changed {
            state.last = None;
            state.recorded = false;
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
        if let Some(surface) = surface {
            for (_, bounds, heights) in surface.regions().filter_map(|r| r.frame()) {
                origins[count] = [bounds.origin[0] as i32, bounds.origin[1] as i32, 0, 0];
                debug_assert_eq!(heights.len(), SIDE * SIDE);
                q.write_buffer(
                    &terrain.wake,
                    (64 + count * SIDE * SIDE) as u64,
                    bytemuck::cast_slice(heights),
                );
                count += 1;
            }
        }
        terrain.regions.set(count as u32);
        if count > 0 {
            q.write_buffer(&terrain.wake, 0, bytemuck::cast_slice(&origins[..count]));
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
        if n * 8 > limit || (generated && n * 16 + 144 > limit) {
            return Err(format!("native volume frame {width}x{height} exceeds the device storage limit ({limit} bytes per binding)").into());
        }
        // Paged flight writes its current winner to work.jobs. It
        // neither resumes beams nor records temporal dry-hit history.
        // Keep the additional three words of vec2 only for an audit.
        let history = generated && (!self.paged || self.audit_hits) && n * 32 <= limit;
        if self.audit_hits && !history {
            return Err("Flight hit audit needs 32 bytes per pixel".into());
        }
        if s.frame.as_ref().is_none_or(|f| f.size != size) {
            // A new buffer contains neither dry hits nor valid beam metadata.
            s.last = None;
            s.recorded = false;
            s.projection_epoch = 0;
            let pixels = buffer(d, n * if history { 32 } else { 8 },
                storage | wgpu::BufferUsages::COPY_SRC);
            let work =
                generated.then(|| buffer(d, 144 + n * 16, storage | wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::COPY_SRC));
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
        let cell = (camera.position * 16.).floor().as_ivec3() - IVec3::Y * highlands::DATUM;
        let origin = s.origin;
        let mut refresh = None;
        let paged = self.paged;
        if generated && (camera.far > range_limit() || (!paged && camera.far > 6000.)) {
            return Err("Reinitialize Highlands to change the traversal range".into());
        }
        if generated && !paged {
            if let Some((next, upload)) =
                s.stream
                    .update(d, cell >> 10u32, origin, highlands::recipe(self.seed), true)?
            {
                let map = &s.stream.data.as_ref().unwrap().map;
                let n = SIDE * SIDE * layers();
                let bytes =
                    (n + 2 + (98 + 2 * usize::from(field::earth::enabled())) * map[n + 1] as usize + SIDE * SIDE * (layers() + 1)) as u64 * 4;
                refresh = Some(map[n]);
                if bytes > u64::from(d.limits().max_storage_buffer_binding_size) {
                    return Err("Highlands terrain cache exceeds GPU binding limit".into());
                }
                if s.cache.as_ref().is_none_or(|b| b.size() != bytes) {
                    s.cache = Some(buffer(d, bytes, storage | wgpu::BufferUsages::COPY_DST));
                }
                let slots = upload.slots.unwrap();
                encoder.copy_buffer_to_buffer(
                    &slots,
                    0,
                    s.cache.as_ref().unwrap(),
                    0,
                    slots.size(),
                );
                s.grid = Some(upload.grid);
                s.origin = next;
                s.bind = None;
            }
        }
        if !paged && s.bind.is_none() {
            // Edits, a new stream window and viewport changes all invalidate hits.
            s.last = None;
            s.recorded = false;
            let f = s.frame.as_ref().unwrap();
            s.bind = Some(bind(
                d,
                &self.trace.get_bind_group_layout(0),
                &[
                    Some(&self.camera),
                    s.grid.as_ref(),
                    Some(&f.pixels),
                    s.edits.as_ref(),
                    f.beams.as_ref(),
                    s.cache.as_ref(),
                    self.landscape.as_ref().map(|v| &v.wake),
                    f.work.as_ref(),
                    self.landscape.as_ref().map(|v| &v.plants),
                    self.landscape.as_ref().map(|v| &v.waves),
                ],
            ));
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
        if let Some(frame) = &gpu.weather_frame {
            let fraction = gpu.weather_fraction;
            let v = frame.interpolate_wind(camera.position, fraction);
            wind = glam::Vec2::new(v.x, v.z);
            let sample = |snapshot: &frontier_runtime::weather::Snapshot| {
                let rain = snapshot.sample(camera.position).rain_rate_mm_h();
                let mut deck = 0f32;
                for h in [300., 800., 1500., 2500.] {
                    let at = camera.position + glam::DVec3::Y * h;
                    deck = deck.max(snapshot.sample(at).cloud_potential(at.y as f32));
                }
                glam::Vec2::new(rain, deck)
            };
            let air = sample(&frame.previous).lerp(sample(&frame.current), fraction);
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
        let mut view = View {
            eye: cell.as_vec3().extend(96000.).to_array(),
            forward: forward.extend(camera.far).to_array(),
            right: (right * (half * width as f32 / height as f32))
                .extend(0.)
                .to_array(),
            up: (right.cross(forward) * half)
                .extend(
                    self.landscape
                        .as_ref()
                        .map_or(0., |v| v.regions.get() as f32),
                )
                .to_array(),
            size: [width, height, self.seed as u32, 0],
            origin: s.origin.extend(2).to_array(),
            sunlight: sun.extend(clouds).to_array(),
            drift: [s.sky.drift.x, s.sky.drift.y, wind.x, wind.y],
            weather: [day, moon, rain, time],
            shadow: s
                .sky
                .light
                .extend(if s.crowns.tops.iter().any(|c| c[3] > 0) {
                    1.
                } else {
                    0.
                })
                .to_array(),
            crowns: s.crowns.tops,
        };
        if paged {
            view.eye[3] = camera.far * 16.;
            gpu.queue.write_buffer(&self.camera, 0, bytemuck::bytes_of(&view));
            return self.encode_pages(gpu, &mut s, view, timestamp_writes);
        }
        // Record only the second identical projection. Moving players pay
        // no extra history writes. No reprojection or color history.
        let key: ([f32; 16], i32) = (
            bytemuck::cast([view.eye, view.forward, view.right, view.up]),
            self.landscape.as_ref().map_or(0, |v| v.peak.get()),
        );
        // Translation preserves every quantized ray direction. Tag beam
        // proofs with their projection, even when the old slab still fits a
        // rotated view. Saturation disables reuse until frame reallocation.
        if s.last.is_none_or(|last| last.0[4..] != key.0[4..]) {
            s.projection_epoch = (s.projection_epoch + 1).min(i32::MAX >> 3);
        }
        if s.projection_epoch < i32::MAX >> 3 {
            view.origin[3] |= s.projection_epoch << 3;
        }
        let same = history && !self.audit_hits && s.last == Some(key);
        let reuse = same && s.recorded;
        if reuse {
            view.origin[3] |= 1;
        } else if same {
            view.origin[3] |= 4;
        }
        s.last = Some(key);
        s.recorded = same;
        gpu.queue
            .write_buffer(&self.camera, 0, bytemuck::bytes_of(&view));
        let f = s.frame.as_ref().unwrap();
        if let Some(work) = &f.work {
            encoder.clear_buffer(work, 0, Some(4));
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
            }
        }
        if refresh.is_some() || relight {
            p.set_pipeline(&terrain.light);
            p.dispatch_workgroups(29, 57, (layers() as u32).div_ceil(4));
        }
        if (cell.y + highlands::DATUM).abs() <= 256 {
            p.set_pipeline(&terrain.water_tile);
            p.dispatch_workgroups(16, 64, 1);
        }
        if !reuse {
            p.set_pipeline(&terrain.beam);
            p.dispatch_workgroups(width.div_ceil(32), height.div_ceil(32), 1);
        }
        p.set_pipeline(&self.trace);
        p.dispatch_workgroups(width.div_ceil(8), height.div_ceil(8), 1);
        if !reuse {
            p.set_pipeline(&terrain.resume);
            p.dispatch_workgroups(width.div_ceil(8), height.div_ceil(8), 1);
        }
        Ok(())
    }
    pub(super) fn draw(&self, pass: &mut wgpu::RenderPass<'_>) {
        let state = self.state.borrow();
        pass.set_pipeline(&self.display);
        pass.set_bind_group(0, &state.frame.as_ref().unwrap().display, &[]);
        pass.draw(0..3, 0..1);
    }
}

// CPU gameplay queries share the exact plant atlas and site rules with the GPU.
// Cache the two vertical site candidates and climate locally for coherent probes.
fn atlas() -> &'static [u32] {
    static ATLAS: std::sync::OnceLock<Vec<u32>> = std::sync::OnceLock::new();
    ATLAS.get_or_init(|| habitat::models(true))
}

struct LocalPlants {
    seed: u64,
    origin: IVec3,
    climate: Vec<u32>,
    sampler: field::Sampler,
    cursor: habitat::Cursor,
}
thread_local! {
    static PLANTS:RefCell<Option<LocalPlants>>=const{ RefCell::new(None) };
}
#[derive(Debug)]
struct Flora(u64);
pub(super) fn world(seed: u64) -> World {
    World::highlands(seed).with_highlands_flora(std::sync::Arc::new(Flora(seed)))
}
pub(super) fn airfield(seed: u64, strip: frontier_world::DirtRunway) -> World {
    let base = World::highlands(seed);
    let terrain = base.fbm_terrain().unwrap().clone().with_dirt_runway(strip);
    World::from_fbm_terrain(terrain).with_highlands_flora(std::sync::Arc::new(Flora(seed)))
}
impl Flora {
    fn altitude() -> std::ops::Range<i64> {
        -1536..if field::earth::enabled() { 32768 } else { 4096 }
    }

    fn lookup(&self, cell: frontier_world::Cell) -> Option<(habitat::Site, IVec3)> {
        self.at_site(cell, |site, p, _, _| Some((site?, p)))
    }
    fn plant(
        &self,
        cell: frontier_world::Cell,
        world: Option<&World>,
    ) -> Option<frontier_world::vegetation::PlantVoxel> {
        self.at_site(cell, |site, p, a, sampler| match site {
            Some(site) => Self::sample(site, p, cell),
            None => highlands_shoots::shoot(a, sampler, p, cell, world),
        })
    }
    fn at_site<T>(
        &self,
        cell: frontier_world::Cell,
        sample: impl FnOnce(Option<habitat::Site>, IVec3, &habitat::Audit<'_>, &mut field::Sampler) -> Option<T>,
    ) -> Option<T> {
        let y = cell.y.checked_sub(i64::from(highlands::DATUM))?;
        if !Self::altitude().contains(&y) {
            return None;
        }
        let p = IVec3::new(cell.x.try_into().ok()?, y as i32, cell.z.try_into().ok()?);
        PLANTS.with_borrow_mut(|slot| {
            let recipe = highlands::recipe(self.0);
            let origin = ((p >> 10u32) - IVec3::splat(112)).with_y(-24);
            if slot
                .as_ref()
                .is_none_or(|v| v.seed != self.0 || (v.origin - origin).abs().max_element() > 64)
            {
                let mut climate = Vec::new();
                habitat::climate(origin, &mut climate, self.0 as u32);
                *slot = Some(LocalPlants {
                    seed: self.0,
                    origin,
                    climate,
                    sampler: field::Sampler::new(recipe),
                    cursor: Default::default(),
                });
            }
            let l = slot.as_mut().unwrap();
            let v = habitat::Audit {
                recipe,
                origin: l.origin,
                climate: &l.climate,
                atlas: atlas(),
            };
            let site = v.lookup(p, &mut l.sampler, &mut l.cursor).copied();
            sample(site, p, &v, &mut l.sampler)
        })
    }
    fn sample(
        site: habitat::Site,
        p: IVec3,
        cell: frontier_world::Cell,
    ) -> Option<frontier_world::vegetation::PlantVoxel> {
        let pigment = site.pigment(p, atlas())?;
        use frontier_world::Material;
        let material = if site.is_stone() {
            Material::Stone
        } else if pigment & (1 << 24) != 0 {
            Material::Leaf
        } else if site.is_flower() {
            Material::Flower
        } else {
            Material::Wood
        };
        let color = [0, 8, 16].map(|n| ((pigment >> n) & 255u32) as f32 / 255.);
        Some(frontier_world::vegetation::PlantVoxel {
            cell,
            material,
            color,
        })
    }
}
impl highlands::HighlandsFlora for Flora {
    fn may_intersect(&self, region: frontier_world::volume_summary::CellBounds) -> bool {
        let datum = i64::from(highlands::DATUM);
        region.max.y > datum + Self::altitude().start && region.min.y < datum + Self::altitude().end
    }
    fn voxel(&self, cell: frontier_world::Cell) -> Option<frontier_world::vegetation::PlantVoxel> {
        self.plant(cell, None)
    }
    fn voxel_in_world(&self, cell: frontier_world::Cell, world: &World) -> Option<frontier_world::vegetation::PlantVoxel> {
        self.plant(cell, Some(world))
    }
    fn tree_root(&self, cell: frontier_world::Cell) -> Option<frontier_world::Cell> {
        let (site, _) = self.lookup(cell)?;
        site.is_tree().then_some(frontier_world::Cell {
            x: site.root.x.into(),
            y: (site.root.y + highlands::DATUM).into(),
            z: site.root.z.into(),
        })
    }
    fn tree_model(
        &self,
        cell: frontier_world::Cell,
    ) -> Option<frontier_world::vegetation::PlantModel> {
        use frontier_world::{vegetation::PlantModel, Cell};
        let (site, _) = self.lookup(cell)?;
        if !site.is_tree() {
            return None;
        }
        let mut voxels = Vec::new();
        let mut min = Cell { x: 0, y: -1, z: 0 };
        let mut max = Cell { x: 1, y: 1, z: 1 };
        site.visit_occupied(atlas(), |p| {
            let local = Cell {
                x: p.x.into(),
                y: p.y.into(),
                z: p.z.into(),
            };
            let v = Self::sample(site, site.root + p, local).expect("occupied atlas page");
            min.x = min.x.min(local.x);
            min.z = min.z.min(local.z);
            max.x = max.x.max(local.x + 1);
            max.y = max.y.max(local.y + 1);
            max.z = max.z.max(local.z + 1);
            voxels.push(v);
        });
        // Keep the original X,Y,Z order for deterministic fracture and saves.
        voxels.sort_unstable_by_key(|v| v.cell);
        Some(PlantModel { voxels, min, max })
    }
}

pub(crate) fn forest_slices(w: &World) -> Vec<Vec<frontier_world::Cell>> {
    use frontier_world::{Cell, Material};
    let origin = IVec3::new(-140, -24, -160);
    let mut climate = Vec::new();
    habitat::climate(origin, &mut climate, 19);
    let recipe = highlands::recipe(19);
    let mut sampler = field::Sampler::new(recipe);
    let audit = habitat::Audit {
        atlas: atlas(),
        climate: &climate,
        origin,
        recipe,
    };
    // Search around the forest start and cut a full trunk cross-section.
    let mut trunks = Vec::new();
    let mut sites: Vec<_> = (-229i32..=-212)
        .flat_map(|x| (-390i32..=-373).map(move |z| (x, z)))
        .collect();
    sites.sort_by_key(|&(x, z)| (x + 225).pow(2) + (z + 385).pow(2));
    'survey: for (x, z) in sites {
        for y in 4..=8 {
            let Some(site) = audit.site(IVec3::new(x, y, z), &mut sampler) else {
                continue;
            };
            if !site.is_tree() || site.height_m(atlas()) < 4. {
                continue;
            }
            let mut cuts = Vec::new();
            for dx in -40..=40 {
                for dz in -40..=40 {
                    let p = site.root + IVec3::new(dx, 24, dz);
                    if !site.occupied(p, atlas()) {
                        continue;
                    }
                    let c = Cell {
                        x: p.x.into(),
                        y: (p.y + highlands::DATUM).into(),
                        z: p.z.into(),
                    };
                    if w.material(c) == Material::Wood {
                        cuts.push(c);
                    }
                }
            }
            if cuts.is_empty() {
                continue;
            }
            trunks.push(cuts);
            if trunks.len() == 6 {
                break 'survey;
            }
        }
    }
    trunks
}

#[test]
fn highlands_forest_cut_releases_six_native_crowns_once() {
    use frontier_world::{Cell, Material};
    let mut w = world(19);
    let trunks = forest_slices(&w);
    assert_eq!(trunks.len(), 6);
    let cuts: Vec<_> = trunks.concat();
    w.replay_terrain_edits(cuts.iter().map(|&c| (c, Material::Air)));
    let pieces = w.detach_cut_trees(&cuts);
    let tops = crown_tops(&w);
    assert!(tops.iter().any(|t| t[3] > 0 && t[3] <= 25));
    for &[x, y, z, h] in &tops {
        if h == 0 {
            continue;
        }
        let root = Cell {
            x: x.into(),
            y: (y + highlands::DATUM).into(),
            z: z.into(),
        };
        let (site, _) = trunks
            .iter()
            .flatten()
            .filter_map(|c| Flora(19).lookup(*c))
            .find(|(site, _)| site.root == IVec3::new(x, y, z))
            .unwrap();
        site.visit_occupied(atlas(), |v| {
            if v.y >= h - 1 {
                assert_eq!(
                    w.material(Cell {
                        x: root.x + i64::from(v.x),
                        y: root.y + i64::from(v.y),
                        z: root.z + i64::from(v.z)
                    }),
                    Material::Air
                );
            }
        });
    }
    let mut occupied = std::collections::HashSet::new();
    for v in pieces.iter().flat_map(|b| &b.voxels) {
        assert!(occupied.insert(v.cell));
        assert_eq!(w.material(v.cell), Material::Air);
    }
    for trunk in trunks {
        assert!(
            trunk
                .iter()
                .any(|c| occupied.contains(&Cell { y: c.y + 1, ..*c })),
            "no crown above cut {:?}",
            trunk[0]
        );
    }
    assert!(w.detach_cut_trees(&cuts).is_empty());
}
