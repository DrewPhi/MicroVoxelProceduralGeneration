//! In-game terrain pass. Use the game's camera, ocean, world revisions
//! and depth attachment, with the same field and traversal as the viewer.
use crate::{Camera, Gpu, OceanField, Result};
use frontier_world::{highlands, volume_fbm as field, World};
use glam::IVec3;
use std::cell::RefCell;
use wgpu::util::DeviceExt;
#[path = "bin/volume_fbm/habitat.rs"]
mod habitat;
include!("bin/volume_fbm/grid.rs");

struct Frame {
    size: [u32; 2],
    pixels: wgpu::Buffer,
    beams: wgpu::Buffer,
    work: wgpu::Buffer,
    display: wgpu::BindGroup,
}
struct State {
    origin: IVec3,
    stream: Stream,
    grid: Option<wgpu::Buffer>,
    cache: Option<wgpu::Buffer>,
    edits: wgpu::Buffer,
    cursor: frontier_world::EditCursor,
    bind: Option<wgpu::BindGroup>,
    frame: Option<Frame>,
    last: Option<([f32; 16], i32)>,
    recorded: bool,
}
pub(super) struct Highlands {
    seed: u64,
    camera: wgpu::Buffer,
    waves: wgpu::Buffer,
    wake: wgpu::Buffer,
    regions: std::cell::Cell<u32>,
    peak: std::cell::Cell<i32>,
    plants: wgpu::Buffer,
    trace: wgpu::ComputePipeline,
    resume: wgpu::ComputePipeline,
    water_tile: wgpu::ComputePipeline,
    beam: wgpu::ComputePipeline,
    expand: wgpu::ComputePipeline,
    roof: wgpu::ComputePipeline,
    light: wgpu::ComputePipeline,
    display: wgpu::RenderPipeline,
    state: RefCell<State>,
}
fn buffer(d: &wgpu::Device, size: u64, usage: wgpu::BufferUsages) -> wgpu::Buffer {
    d.create_buffer(&wgpu::BufferDescriptor {
        label: Some("Highlands"),
        size,
        usage,
        mapped_at_creation: false,
    })
}
fn edit_buffer(d: &wgpu::Device, world: &World) -> wgpu::Buffer {
    d.create_buffer_init(&wgpu::util::BufferInitDescriptor {
        label: Some("Highlands edits"),
        contents: bytemuck::cast_slice(&crate::highland_edits::pack(world)),
        usage: wgpu::BufferUsages::STORAGE,
    })
}
fn bind(
    d: &wgpu::Device,
    layout: &wgpu::BindGroupLayout,
    buffers: &[&wgpu::Buffer],
) -> wgpu::BindGroup {
    d.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("Highlands"),
        layout,
        entries: &buffers
            .iter()
            .enumerate()
            .map(|(i, b)| wgpu::BindGroupEntry {
                binding: i as u32,
                resource: b.as_entire_binding(),
            })
            .collect::<Vec<_>>(),
    })
}
impl Highlands {
    pub(super) fn new(gpu: &Gpu, world: &World) -> Self {
        let d = &gpu.device;
        let uniform = wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST;
        let camera = buffer(d, std::mem::size_of::<View>() as u64, uniform);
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
            usage: wgpu::BufferUsages::STORAGE,
        });
        let src = format!(
            "const ATLAS_VARIANTS:u32={}u;\n{}\n{}",
            habitat::ATLAS_VARIANTS,
            include_str!("bin/volume_fbm/trace.wgsl"),
            include_str!("ocean_field.wgsl")
        );
        let module = d.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("Highlands field"),
            source: wgpu::ShaderSource::Wgsl(src.into()),
        });
        let make = |name: &str, resume: bool, layout: Option<&wgpu::PipelineLayout>| {
            let constants = [
                ("GAME_EDITS", 1.),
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
        let trace = make("trace", false, None);
        let layout = d.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: None,
            bind_group_layouts: &[&trace.get_bind_group_layout(0)],
            push_constant_ranges: &[],
        });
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
            camera,
            waves,
            wake: buffer(
                d,
                64 + 4 * 128 * 128 + 4 * 512 * 512,
                wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
            ),
            regions: std::cell::Cell::new(0),
            peak: std::cell::Cell::new(0),
            plants,
            trace,
            display,
            resume: make("trace", true, Some(&layout)),
            water_tile: make("waterTile", false, Some(&layout)),
            beam: make("beam", false, Some(&layout)),
            expand: make("expand", false, Some(&layout)),
            roof: make("roofMap", false, Some(&layout)),
            light: make("illuminate", false, Some(&layout)),
            state: RefCell::new(State {
                origin: IVec3::splat(i32::MAX / 4),
                stream: Stream::default(),
                grid: None,
                cache: None,
                edits: edit_buffer(d, world),
                cursor: world.edit_cursor(),
                bind: None,
                frame: None,
                last: None,
                recorded: false,
            }),
        }
    }
    pub(super) fn update(&mut self, d: &wgpu::Device, world: &World) {
        let state = self.state.get_mut();
        if !world
            .edit_candidates(&state.cursor)
            .is_some_and(|v| v.is_empty())
        {
            state.edits = edit_buffer(d, world);
            state.cursor = world.edit_cursor();
            state.bind = None;
        }
    }
    pub(super) fn ocean(&self, q: &wgpu::Queue, surface: Option<&crate::voxel_waves::Surface>) {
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
                    &self.wake,
                    (64 + count * SIDE * SIDE) as u64,
                    bytemuck::cast_slice(heights),
                );
                count += 1;
            }
        }
        self.regions.set(count as u32);
        if count > 0 {
            q.write_buffer(&self.wake, 0, bytemuck::cast_slice(&origins[..count]));
        }
        let field = surface.map_or_else(Default::default, |s| s.ocean.field);
        self.peak.set(field.grid[2]);
        q.write_buffer(&self.waves, 0, bytemuck::bytes_of(&field));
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
        let storage = wgpu::BufferUsages::STORAGE;
        let n = u64::from(width) * u64::from(height);
        let history = n * 32 <= u64::from(d.limits().max_storage_buffer_binding_size);
        if s.frame.as_ref().is_none_or(|f| f.size != size) {
            let pixels = buffer(d, n * if history { 32 } else { 8 }, storage);
            s.frame = Some(Frame {
                size,
                display: bind(
                    d,
                    &self.display.get_bind_group_layout(0),
                    &[&self.camera, &pixels],
                ),
                pixels,
                beams: buffer(
                    d,
                    u64::from(width.div_ceil(4) * height.div_ceil(4)) * 48,
                    storage,
                ),
                work: buffer(d, 16 + n * 16, storage | wgpu::BufferUsages::COPY_DST),
            });
            s.bind = None;
        }
        let cell = (camera.position * 16.).floor().as_ivec3() - IVec3::Y * highlands::DATUM;
        let origin = s.origin;
        let mut refresh = None;
        if let Some((next, upload)) =
            s.stream
                .update(d, cell >> 10u32, origin, highlands::recipe(self.seed), true)?
        {
            let map = &s.stream.data.as_ref().unwrap().map;
            let n = SIDE * SIDE * LAYERS;
            let bytes = (n + 2 + 98 * map[n + 1] as usize + SIDE * SIDE * (LAYERS + 1)) as u64 * 4;
            refresh = Some(map[n]);
            if bytes > u64::from(d.limits().max_storage_buffer_binding_size) {
                return Err("Highlands terrain cache exceeds GPU binding limit".into());
            }
            if s.cache.as_ref().is_none_or(|b| b.size() != bytes) {
                s.cache = Some(buffer(d, bytes, storage | wgpu::BufferUsages::COPY_DST));
            }
            let slots = upload.slots.unwrap();
            encoder.copy_buffer_to_buffer(&slots, 0, s.cache.as_ref().unwrap(), 0, slots.size());
            s.grid = Some(upload.grid);
            s.origin = next;
            s.bind = None;
        }
        if s.bind.is_none() {
            // Edits, a new stream window and viewport changes all invalidate hits.
            s.last = None;
            s.recorded = false;
            let f = s.frame.as_ref().unwrap();
            s.bind = Some(bind(
                d,
                &self.trace.get_bind_group_layout(0),
                &[
                    &self.camera,
                    s.grid.as_ref().unwrap(),
                    &f.pixels,
                    &s.edits,
                    &f.beams,
                    s.cache.as_ref().unwrap(),
                    &self.wake,
                    &f.work,
                    &self.plants,
                    &self.waves,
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
        let mut view = View {
            eye: cell.as_vec3().extend(96000.).to_array(),
            forward: forward.extend(camera.far).to_array(),
            right: (right * (half * width as f32 / height as f32))
                .extend(0.)
                .to_array(),
            up: (right.cross(forward) * half)
                .extend(self.regions.get() as f32)
                .to_array(),
            size: [width, height, self.seed as u32, 0],
            origin: s.origin.extend(2).to_array(),
            sunlight: sun.extend(clouds).to_array(),
            drift: [time * 64., time * 80., 4., 5.],
        };
        // Record only the second identical projection. Moving players pay
        // no extra history writes. No reprojection or color history.
        let key = (
            bytemuck::cast([view.eye, view.forward, view.right, view.up]),
            self.peak.get(),
        );
        let same = history && s.last == Some(key);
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
        encoder.clear_buffer(&f.work, 0, Some(4));
        let mut p = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
            label: Some("Highlands visibility"),
            timestamp_writes,
        });
        p.set_bind_group(0, s.bind.as_ref().unwrap(), &[]);
        if let Some(count) = refresh {
            p.set_pipeline(&self.roof);
            p.dispatch_workgroups(29, 29, 1);
            p.set_pipeline(&self.light);
            p.dispatch_workgroups(29, 57, 13);
            if count > 0 {
                p.set_pipeline(&self.expand);
                p.dispatch_workgroups(256, count.div_ceil(256), 1);
            }
        }
        if (cell.y + highlands::DATUM).abs() <= 256 {
            p.set_pipeline(&self.water_tile);
            p.dispatch_workgroups(16, 64, 1);
        }
        if !reuse {
            p.set_pipeline(&self.beam);
            p.dispatch_workgroups(width.div_ceil(32), height.div_ceil(32), 1);
        }
        p.set_pipeline(&self.trace);
        p.dispatch_workgroups(width.div_ceil(8), height.div_ceil(8), 1);
        if !reuse {
            p.set_pipeline(&self.resume);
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
    fn lookup(&self, cell: frontier_world::Cell) -> Option<(habitat::Site, IVec3)> {
        let y = cell.y.checked_sub(i64::from(highlands::DATUM))?;
        if !(-1536..4096).contains(&y) {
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
            Some((*v.lookup(p, &mut l.sampler, &mut l.cursor)?, p))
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
    fn voxel(&self, cell: frontier_world::Cell) -> Option<frontier_world::vegetation::PlantVoxel> {
        let (site, p) = self.lookup(cell)?;
        Self::sample(site, p, cell)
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
        for x in -40..=40 {
            for y in 0..224 {
                for z in -40..=40 {
                    let local = Cell {
                        x: x.into(),
                        y: y.into(),
                        z: z.into(),
                    };
                    let Some(v) = Self::sample(site, site.root + IVec3::new(x, y, z), local) else {
                        continue;
                    };
                    min.x = min.x.min(local.x);
                    min.z = min.z.min(local.z);
                    max.x = max.x.max(local.x + 1);
                    max.y = max.y.max(local.y + 1);
                    max.z = max.z.max(local.z + 1);
                    voxels.push(v);
                }
            }
        }
        Some(PlantModel { voxels, min, max })
    }
}

#[test]
fn highlands_forest_cut_releases_native_crown_once() {
    use frontier_world::{Cell, Material};
    let mut w = world(19);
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
    for x in -229..=-220 {
        for z in -390..=-380 {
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
                w.replay_terrain_edits(cuts.iter().map(|&c| (c, Material::Air)));
                let pieces = w.detach_cut_trees(&cuts);
                assert!(pieces
                    .iter()
                    .flat_map(|b| &b.voxels)
                    .any(|v| v.material == Material::Wood));
                for v in pieces.iter().flat_map(|b| &b.voxels) {
                    assert_eq!(w.material(v.cell), Material::Air);
                }
                assert!(w.detach_cut_trees(&cuts).is_empty());
                return;
            }
        }
    }
    panic!("no tree at the forest start");
}
