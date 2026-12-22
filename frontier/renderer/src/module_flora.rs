//! Instanced bounds over a shared atlas of native 4³ occupancy bricks.
use crate::{aircraft_shadow::AircraftShadow, rolling_woodland_shadow::ShadowProjection};
use frontier_world::{module_flora, Material, World};
use wgpu::util::DeviceExt;

const BRICK: i64 = 4;
const TILE: i64 = 16;
const HEADER: usize = 16;
const SLAB_HEIGHT: i64 = 32;
// Tile and brick pointers each pack a 24-bit address and eight child occupancy bits.
const TILE_ADDRESS_BITS: u32 = 24;
const TILE_ADDRESS_MASK: u32 = (1 << TILE_ADDRESS_BITS) - 1;
const INSTANCE_BYTES: u64 = 6 * size_of::<u32>() as u64;
const SITE_METRES: f64 = module_flora::SITE_CELLS as f64 * frontier_world::VOXEL_SIZE;

/// A rotation around the root-cell center preserves horizontal distance.
/// Including the entire planting site also covers placement jitter, fractional
/// camera cells and any future placement within that site.
fn site_padding_metres() -> f64 {
    let jitter = module_flora::SITE_CELLS as f64 * 0.5 + 2.;
    module_flora::templates().iter().map(|plant| {
        let extent = |lo: i64, hi: i64| (lo as f64 - 0.5).abs().max((hi as f64 - 0.5).abs());
        (extent(plant.min.x, plant.max.x) + jitter)
            .hypot(extent(plant.min.z, plant.max.z) + jitter) * frontier_world::VOXEL_SIZE
    }).fold(0., f64::max)
}

/// Two frustum plane inequalities can bound a horizontal coordinate. Cancel
/// their other coordinate with a positive weighted sum. A coefficient >= 1/8
/// bounds the rejected half by eight times the per-site padding.
fn site_dispatch(far: f32, padding: f64, planes: [f32; 4], clip: bool) -> [u32; 2] {
    let radius = ((far + padding as f32) / SITE_METRES as f32).ceil() as u32 + 1;
    let full = 2 * radius + 1;
    let pad = (8. * padding as f32 / SITE_METRES as f32).ceil() as u32 + 2;
    let [a, b, c, d] = planes.map(f64::from);
    let count = |a: f64, b: f64, c: f64, d: f64| {
        let sum = b.abs() + d.abs();
        let cancel = b * d <= 0. && sum > 0. && (a * d.abs() + c * b.abs()).abs() >= sum * 0.126;
        let sites = if clip && cancel {
            full.min(radius + 1 + pad)
        } else {
            full
        };
        sites.div_ceil(8)
    };
    [count(a, b, c, d), count(b, a, d, c)]
}

fn address(p: [usize; 3], dims: [usize; 3]) -> usize {
    p[0] + dims[0] * (p[2] + dims[2] * p[1])
}

fn build_atlas() -> Vec<u32> {
    let mut data = vec![0; HEADER * module_flora::TEMPLATE_COUNT];
    for (kind, tree) in module_flora::templates().iter().enumerate() {
        let min = [tree.min.x, tree.min.y, tree.min.z];
        let max = [tree.max.x, tree.max.y, tree.max.z];
        let lo = min.map(|p| p.div_euclid(TILE) * TILE);
        let dims = std::array::from_fn(|i| (max[i] - lo[i] + TILE - 1) as usize / TILE as usize);
        let index = kind * HEADER;
        let slabs = data.len();
        let slab_count = ((max[1] - lo[1]) as usize).div_ceil(SLAB_HEIGHT as usize);
        let mut envelopes = vec![[i64::MAX, i64::MAX, i64::MIN, i64::MIN]; slab_count];
        for voxel in &tree.voxels {
            let [x, y, z] = [voxel.cell.x, voxel.cell.y, voxel.cell.z];
            let slab = &mut envelopes[((y - lo[1]) / SLAB_HEIGHT) as usize];
            slab[0] = slab[0].min(x);
            slab[1] = slab[1].min(z);
            slab[2] = slab[2].max(x + 1);
            slab[3] = slab[3].max(z + 1);
        }
        let pack = |x: i64, z: i64| (x as u32 & 65535) | ((z as u32 & 65535) << 16);
        for [x0, z0, x1, z1] in envelopes {
            if x0 <= x1 {
                data.extend([pack(x0, z0), pack(x1, z1)]);
            } else {
                data.extend([0x7fff7fff, 0]);
            }
        }
        let tiles = data.len();
        data[index..index + HEADER].copy_from_slice(&[
            lo[0] as u32,
            lo[1] as u32,
            lo[2] as u32,
            tiles as u32,
            dims[0] as u32,
            dims[1] as u32,
            dims[2] as u32,
            slabs as u32,
            min[0] as u32,
            min[1] as u32,
            min[2] as u32,
            0,
            max[0] as u32,
            max[1] as u32,
            max[2] as u32,
            0,
        ]);
        data.resize(tiles + dims.iter().product::<usize>(), 0);
        for voxel in &tree.voxels {
            let p = [voxel.cell.x, voxel.cell.y, voxel.cell.z];
            let p: [usize; 3] = std::array::from_fn(|i| (p[i] - lo[i]) as usize);
            let tile = tiles + address(p.map(|v| v / TILE as usize), dims);
            if data[tile] == 0 {
                data[tile] = data.len() as u32;
                data.resize(data.len() + 64, 0);
            }
            let tile_base = data[tile] & TILE_ADDRESS_MASK;
            let octant = address(p.map(|v| (v / (TILE as usize / 2)) & 1), [2; 3]);
            data[tile] |= 1 << (TILE_ADDRESS_BITS + octant as u32);
            let brick = tile_base as usize + address(p.map(|v| (v / BRICK as usize) % 4), [4; 3]);
            if data[brick] == 0 {
                data[brick] = data.len() as u32;
                data.resize(data.len() + 4, 0);
            }
            let cell = address(p.map(|v| v % BRICK as usize), [4; 3]);
            let material = match voxel.material {
                Material::Wood | Material::Stone => 1,
                Material::Leaf => 2,
                Material::Flower => 3,
                _ => panic!("unsupported canonical woody template material"),
            };
            let subcell = address(p.map(|v| (v / (BRICK as usize / 2)) & 1), [2; 3]);
            data[brick] |= 1 << (TILE_ADDRESS_BITS + subcell as u32);
            let word = (data[brick] & TILE_ADDRESS_MASK) as usize + cell / 16;
            data[word] |= material << (2 * (cell % 16));
        }
    }
    assert!(
        data.len() <= TILE_ADDRESS_MASK as usize + 1,
        "flora atlas exceeds packed tile addresses",
    );
    data
}

// Static plant templates share many identical groups of occupied native
// voxels. Only the immutable storage address changes. Masks and overrides
// continue to identify individual world voxels and individual instances.
fn compact_atlas(source: &[u32]) -> Vec<u32> {
    use std::collections::HashMap;
    let headers = HEADER * module_flora::TEMPLATE_COUNT;
    let mut output = source[..headers].to_vec();
    let mut leaves = HashMap::<[u32; 4], u32>::new();
    let mut directories = HashMap::<[u32; 64], u32>::new();
    for index in (0..headers).step_by(HEADER) {
        let header = &source[index..index + HEADER];
        let tiles = header[3] as usize;
        let count = header[4..7].iter().map(|&v| v as usize).product::<usize>();
        output[index + 7] = output.len() as u32;
        output.extend_from_slice(&source[header[7] as usize..tiles]);
        let new_tiles = output.len();
        output[index + 3] = new_tiles as u32;
        output.resize(new_tiles + count, 0);
        for (i, &tile) in source[tiles..tiles + count].iter().enumerate() {
            if tile == 0 { continue; }
            let start = (tile & TILE_ADDRESS_MASK) as usize;
            let mut directory = [0; 64];
            for (j, &brick) in source[start..start + 64].iter().enumerate() {
                if brick == 0 { continue; }
                let address = (brick & TILE_ADDRESS_MASK) as usize;
                let words = source[address..address + 4].try_into().unwrap();
                let ptr = leaves.entry(words).or_insert_with(|| {
                    let ptr = output.len() as u32;
                    output.extend_from_slice(&words);
                    ptr
                });
                directory[j] = (brick & !TILE_ADDRESS_MASK) | *ptr;
            }
            let ptr = directories.entry(directory).or_insert_with(|| {
                let ptr = output.len() as u32;
                output.extend_from_slice(&directory);
                ptr
            });
            output[new_tiles + i] = (tile & !TILE_ADDRESS_MASK) | *ptr;
        }
    }
    output
}

#[path = "flora_empty_tiles.rs"]
mod empty_tiles;

fn empty_boxes() -> bool {
    crate::woodland_volume::render_option("FRONTIER_FLORA_EMPTY_BOXES", false)
}

fn atlas() -> Vec<u32> {
    let words = build_atlas();
    let mut output = if std::env::var_os("FRONTIER_FLORA_SHARED_BRICKS").is_some_and(|s| s == "1") {
        compact_atlas(&words)
    } else {
        words
    };
    if empty_boxes() { empty_tiles::encode(&mut output); }
    output
}

pub(crate) const SHADER: &str = concat!(
    include_str!("module_flora.wgsl"),
    include_str!("flora_visibility.wgsl"),
);

#[path = "flora_visibility.rs"]
mod visibility;
#[path = "native_flora_edits.rs"]
mod edits;
use visibility::FloraVisibility;

const SHADOW_SITES: u32 = 31;

#[cfg(test)]
std::thread_local! {
    /// Compare original one-cell raster traversal to accelerated tiled traversal on one instance list.
    pub(crate) static REFERENCE_BRICKS: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

struct FloraShadows {
    place: wgpu::ComputePipeline,
    draw: wgpu::RenderPipeline,
    instances: wgpu::Buffer,
    indirect: wgpu::Buffer,
    uniform: wgpu::Buffer,
    placement: Option<wgpu::BindGroup>,
    rendering: Option<wgpu::BindGroup>,
    last: std::cell::Cell<Option<(glam::DVec3, glam::Vec3)>>,
    shadow_updates: std::cell::Cell<u64>,
}

impl FloraShadows {
    fn new(device: &wgpu::Device, shader: &wgpu::ShaderModule, cache_enabled: bool) -> Self {
        let constants = std::collections::HashMap::from([
            ("FLORA_SHADOW".to_owned(), 1.),
            ("FLORA_EMPTY_BOXES".to_owned(), f64::from(empty_boxes())),
            ("FLORA_CACHE".to_owned(), f64::from(cache_enabled)),
        ]);
        let place = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some("light-space canonical plant placement"),
            layout: None,
            module: shader,
            entry_point: Some("flora_place"),
            compilation_options: wgpu::PipelineCompilationOptions {
                constants: &constants,
                ..Default::default()
            },
            cache: None,
        });
        let draw = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("native plant shadow depth"),
            layout: None,
            vertex: wgpu::VertexState {
                module: shader,
                entry_point: Some("flora_vertex"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            fragment: Some(wgpu::FragmentState {
                module: shader,
                entry_point: Some("flora_shadow_fragment"),
                compilation_options: Default::default(),
                targets: &[],
            }),
            primitive: Default::default(),
            depth_stencil: Some(wgpu::DepthStencilState {
                format: wgpu::TextureFormat::Depth32Float,
                depth_write_enabled: true,
                depth_compare: wgpu::CompareFunction::Less,
                stencil: Default::default(),
                bias: Default::default(),
            }),
            multisample: Default::default(),
            multiview: None,
            cache: None,
        });
        let instances = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("light-space canonical plant roots"),
            size: 2 * u64::from(SHADOW_SITES.pow(2)) * INSTANCE_BYTES,
            usage: wgpu::BufferUsages::STORAGE,
            mapped_at_creation: false,
        });
        let indirect = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("plant shadow draw arguments"),
            contents: bytemuck::bytes_of(&[6u32, 0, 0, 0]),
            usage: wgpu::BufferUsages::STORAGE
                | wgpu::BufferUsages::INDIRECT
                | wgpu::BufferUsages::COPY_DST,
        });
        let uniform = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("native plant shadow projection"),
            size: 144,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        Self {
            place,
            draw,
            instances,
            indirect,
            uniform,
            placement: None,
            rendering: None,
            last: std::cell::Cell::new(None),
            shadow_updates: std::cell::Cell::new(0),
        }
    }
}

const DEPTH_TILE_CAPACITY: u32 = 65536;
const SITE_CACHE_SIDE: u64 = (crate::native_lattice::SIDE as u64
    * frontier_world::native_lattice::PITCH_CELLS as u64)
    .div_ceil(module_flora::SITE_CELLS as u64)
    + 1;

pub(crate) struct ModuleFlora {
    reserved_far: f32,
    depth_reduce: Option<wgpu::ComputePipeline>,
    depth_reduce_bind: Option<wgpu::BindGroup>,
    depth_parents: Option<wgpu::ComputePipeline>,
    depth_parents_bind: Option<wgpu::BindGroup>,
    depth_tiles: wgpu::Buffer,
    place: wgpu::ComputePipeline,
    draw: wgpu::RenderPipeline,
    atlas: wgpu::Buffer,
    shadow: FloraShadows,
    instances: wgpu::Buffer,
    indirect: wgpu::Buffer,
    enabled: bool,
    pub(crate) capture_distance: bool,
    placement: Option<wgpu::BindGroup>,
    rendering: Option<wgpu::BindGroup>,
    edits: edits::FloraEdits,
    compute_terrain_depth: bool,
    site_padding: f64,
    clip_site_dispatch: bool,
    site_cache: wgpu::Buffer,
    cache_enabled: bool,
    cache_needs_clear: std::cell::Cell<bool>,
    depth: wgpu::Buffer,
    visibility: Option<FloraVisibility>,
    #[cfg(test)]
    use_original_draw: std::cell::Cell<bool>,
}

fn buffer(binding: u32, b: &wgpu::Buffer) -> wgpu::BindGroupEntry<'_> {
    wgpu::BindGroupEntry {
        binding,
        resource: b.as_entire_binding(),
    }
}

// Each selected site center is inside the padded disk. The disjoint site
// squares then fit inside the disk enlarged by half a square diagonal.
fn maximum_instances(far: f32, padding: f64) -> u64 {
    let support = f64::from(far) + padding + SITE_METRES * std::f64::consts::FRAC_1_SQRT_2;
    2 * (std::f64::consts::PI * (support / SITE_METRES).powi(2)).ceil() as u64
}

fn instance_buffer(device: &wgpu::Device, capacity: u64) -> wgpu::Buffer {
    device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("visible canonical plant roots"),
        size: capacity * INSTANCE_BYTES,
        usage: wgpu::BufferUsages::STORAGE,
        mapped_at_creation: false,
    })
}

impl ModuleFlora {
    pub fn new(
        device: &wgpu::Device,
        shader: &wgpu::ShaderModule,
        format: wgpu::TextureFormat,
        samples: u32,
        compute_terrain_depth: bool,
        capture_distance: bool,
        extent: [u32; 2],
        far: f32,
    ) -> Self {
        let tile_cull = compute_terrain_depth
            && std::env::var_os("FRONTIER_FLORA_OCCLUSION").is_none_or(|v| v != "0");
        let depth_reduce = tile_cull.then(|| device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some("opaque native terrain depth tiles"),
            layout: None,
            module: shader,
            entry_point: Some("flora_reduce_depth"),
            compilation_options: Default::default(),
            cache: None,
        }));
        let reduce_parents = tile_cull
            && std::env::var_os("FRONTIER_FLORA_DEPTH_PARENTS").is_none_or(|v| v != "0");
        let depth_parents = reduce_parents.then(|| device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some("conservative larger plant depth tiles"),
            layout: None,
            module: shader,
            entry_point: Some("flora_reduce_parents"),
            compilation_options: Default::default(),
            cache: None,
        }));
        let depth_tiles = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("opaque terrain limits for native flora"),
            // Each parent level has at most a quarter of the leaf capacity.
            size: 4 * u64::from(if reduce_parents {
                DEPTH_TILE_CAPACITY + DEPTH_TILE_CAPACITY / 2
            } else if tile_cull {
                DEPTH_TILE_CAPACITY
            } else {
                1
            }),
            usage: wgpu::BufferUsages::STORAGE,
            mapped_at_creation: false,
        });
        let site_padding = site_padding_metres();
        let cache_enabled = std::env::var_os("FRONTIER_FLORA_SITE_CACHE").is_none_or(|v| v != "0");
        let site_cache = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("canonical vegetation site cache"),
            size: 8 * if cache_enabled { SITE_CACHE_SIDE * SITE_CACHE_SIDE } else { 1 },
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let clip_site_dispatch = crate::woodland_volume::render_option("FRONTIER_FLORA_SITE_CLIP", false);
        let place_constants = std::collections::HashMap::from([
            ("FLORA_SITE_CLIP".to_owned(),f64::from(clip_site_dispatch)),
            ("FLORA_SITE_EMPTY".to_owned(),f64::from(crate::woodland_volume::render_option("FRONTIER_FLORA_SITE_EMPTY", false))),
            ("FLORA_TILE_CULL".to_owned(), f64::from(tile_cull)),
            ("FLORA_DEPTH_PARENTS".to_owned(), f64::from(reduce_parents)),
            ("FLORA_DEPTH_TILE_CAPACITY".to_owned(), f64::from(DEPTH_TILE_CAPACITY)),
            ("FLORA_SITE_PADDING".to_owned(), site_padding),
            ("FLORA_CACHE".to_owned(), f64::from(cache_enabled)),
        ]);
        let place = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some("canonical woody placement"),
            layout: None,
            module: shader,
            entry_point: Some("flora_place"),
            compilation_options: wgpu::PipelineCompilationOptions { constants: &place_constants, ..Default::default() },
            cache: None,
        });
        let constants = std::collections::HashMap::from([
            ("FLORA_MSAA".to_owned(), f64::from(samples > 1)),
            ("FLORA_EMPTY_BOXES".to_owned(), f64::from(empty_boxes())),
            ("FLORA_POINTER_CACHE".to_owned(), f64::from(std::env::var("FRONTIER_FLORA_POINTER_CACHE")
                .ok().and_then(|value| value.parse::<u32>().ok()).unwrap_or(0) & 3)),
            ("CAPTURE_DISTANCE".to_owned(), f64::from(capture_distance)),
            (
                "FLORA_TERRAIN_DEPTH".to_owned(),
                f64::from(compute_terrain_depth),
            ),
        ]);
        #[cfg(test)]
        let mut raster_constants = constants.clone();
        #[cfg(test)]
        raster_constants.insert("FLORA_SUBBRICKS".into(), f64::from(!REFERENCE_BRICKS.get()));
        #[cfg(not(test))]
        let raster_constants = &constants;
        let draw = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("shared native woody rays"),
            layout: None,
            vertex: wgpu::VertexState {
                module: shader,
                entry_point: Some("flora_vertex"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            fragment: Some(wgpu::FragmentState {
                module: shader,
                entry_point: Some("flora_fragment"),
                compilation_options: wgpu::PipelineCompilationOptions {
                    constants: &raster_constants,
                    ..Default::default()
                },
                targets: &[Some(wgpu::ColorTargetState {
                    format,
                    blend: None,
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            primitive: Default::default(),
            depth_stencil: Some(wgpu::DepthStencilState {
                format: wgpu::TextureFormat::Depth32Float,
                depth_write_enabled: true,
                depth_compare: wgpu::CompareFunction::Less,
                stencil: Default::default(),
                bias: Default::default(),
            }),
            multisample: wgpu::MultisampleState {
                count: samples,
                ..Default::default()
            },
            multiview: None,
            cache: None,
        });
        let atlas = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("shared native woody atlas"),
            contents: bytemuck::cast_slice(&atlas()),
            usage: wgpu::BufferUsages::STORAGE,
        });
        let capacity = maximum_instances(super::native_lattice::MAX_FAR, site_padding);
        let reserved_far = far.clamp(0., super::native_lattice::MAX_FAR);
        // The terrain uses this buffer for its second patch before placing
        // plants. Even a short view must fit that temporary screen data.
        let scratch_bytes = super::native_lattice::max_patch_scratch_bytes(device);
        let slots = maximum_instances(reserved_far, site_padding).max(scratch_bytes.div_ceil(INSTANCE_BYTES));
        let instances = instance_buffer(device, slots);
        let visibility = (samples == 1
            && compute_terrain_depth
            && (!capture_distance || crate::woodland_volume::render_option("FRONTIER_FLORA_POOLED", true))
            && capacity < (1 << 22) - 1
            && FloraVisibility::supported(device)
            && std::env::var_os("FRONTIER_FLORA_TILED").is_none_or(|v| v != "0"))
            .then(|| {
                let coordinates_fit = module_flora::templates().iter().all(|t| {
                    [t.min.x, t.min.y, t.min.z, t.max.x - 1, t.max.y - 1, t.max.z - 1]
                        .into_iter().all(|v| (-512..512).contains(&v))
                });
                coordinates_fit.then(|| FloraVisibility::new(device, shader, format, &constants, extent, tile_cull))
            }).flatten();
        let indirect = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("woody instance draw arguments"),
            contents: bytemuck::cast_slice(&[6u32, 0, 0, 0]),
            usage: wgpu::BufferUsages::STORAGE
                | wgpu::BufferUsages::INDIRECT
                | wgpu::BufferUsages::COPY_DST,
        });
        let depth = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("fallback native forest depth"),
            size: 8,
            usage: wgpu::BufferUsages::STORAGE,
            mapped_at_creation: false,
        });
        Self {
            depth_tiles,
            site_padding,
            clip_site_dispatch,
            depth_reduce,
            depth_reduce_bind: None,
            depth_parents,
            depth_parents_bind: None,
            place,
            draw,
            atlas,
            shadow: FloraShadows::new(device, shader, cache_enabled),
            site_cache,
            cache_enabled,
            cache_needs_clear: std::cell::Cell::new(cache_enabled),
            instances,
            indirect,
            depth,
            enabled: false,
            capture_distance,
            placement: None,
            rendering: None,
            edits: Default::default(),
            compute_terrain_depth,
            visibility,
            reserved_far,
            #[cfg(test)]
            use_original_draw: std::cell::Cell::new(false),
        }
    }

    pub fn publish(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        world: &World,
        view: &wgpu::Buffer,
        lattice: &wgpu::Buffer,
        controls: &wgpu::Buffer,
        roofs: &wgpu::Buffer,
        terrain_edits: &wgpu::Buffer,
        detail: &wgpu::TextureView,
        hits: &wgpu::Buffer,
        native_view: &wgpu::Buffer,
        receiver: &AircraftShadow,
        reuse_edits: bool,
        retain_sites: bool,
        terrain_bindings_changed: bool,
    ) -> crate::Result<()> {
        self.enabled = world.module_flora_enabled();
        let replaced = if reuse_edits && self.edits.ready() {
            false
        } else {
            self.edits.publish(device, queue, world)?
        };
        if !reuse_edits || !retain_sites { self.shadow.last.set(None); }
        if !retain_sites { self.cache_needs_clear.set(self.cache_enabled); }
        if !terrain_bindings_changed && !replaced { return Ok(()); }
        let edits = self.edits.buffer();
        self.depth_reduce_bind = self.depth_reduce.as_ref().map(|pipeline| {
            device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("reduce native hits for plant occlusion"),
                layout: &pipeline.get_bind_group_layout(0),
                entries: &[buffer(0, view), buffer(38, hits), buffer(52, &self.depth_tiles)],
            })
        });
        self.depth_parents_bind = self.depth_parents.as_ref().map(|pipeline| {
            device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("conservative larger plant depth tiles"),
                layout: &pipeline.get_bind_group_layout(0),
                entries: &[buffer(0, view), buffer(52,&self.depth_tiles)],
            })
        });
        let placement = |pipeline: &wgpu::ComputePipeline,
                         instances, indirect| {
            let entries = [
                buffer(0, view),
                buffer(32, lattice),
                buffer(33, controls),
                buffer(34, roofs),
                buffer(35, terrain_edits),
                wgpu::BindGroupEntry {
                    binding: 40,
                    resource: wgpu::BindingResource::TextureView(detail),
                },
                buffer(41, &self.atlas),
                buffer(42, instances),
                buffer(44, indirect),
                buffer(46, &self.shadow.uniform),
                buffer(53, &self.depth_tiles),
                buffer(56, &self.site_cache),
            ];
            device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("canonical plant placement resources"),
                layout: &pipeline.get_bind_group_layout(0),
                entries: &entries,
            })
        };
        self.placement = Some(placement(&self.place, &self.instances, &self.indirect));
        let shadow_placement = placement(&self.shadow.place, &self.shadow.instances, &self.shadow.indirect);
        let shadow = &mut self.shadow;
        shadow.placement = Some(shadow_placement);
        shadow.rendering = Some(device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("native plant shadow tracing resources"),
            layout: &shadow.draw.get_bind_group_layout(0),
            entries: &[
                buffer(32, lattice),
                buffer(41, &self.atlas),
                buffer(43, &shadow.instances),
                buffer(45, edits),
                buffer(46, &shadow.uniform),
            ],
        }));
        let hits = if self.compute_terrain_depth {
            hits
        } else {
            &self.depth
        };
        let mut resources = vec![
            buffer(0, view),
            buffer(38, hits),
            buffer(9, native_view),
            buffer(32, lattice),
            buffer(41, &self.atlas),
            buffer(43, &self.instances),
            buffer(45, edits),
        ];
        resources.extend(receiver.bindings_at(crate::rolling_woodland_shadow::BINDING));
        self.rendering = Some(device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("woody tracing resources"),
            layout: &self.draw.get_bind_group_layout(0),
            entries: &resources,
        }));
        if let Some(visibility) = &mut self.visibility {
            visibility.publish(device, view, lattice, hits, native_view, &self.instances,
                &self.indirect, &self.atlas, edits, receiver, &self.depth_tiles);
        }
        Ok(())
    }

    pub(super) fn reserve_distance(&mut self, device: &wgpu::Device, far: f32) -> bool {
        if far <= self.reserved_far { return false; }
        if maximum_instances(far, self.site_padding) * INSTANCE_BYTES <= self.instances.size() {
            self.reserved_far = far;
            return false;
        }
        // Grow once if the player increases the viewing distance. Placement
        // overwrites the active list every frame, so no roots need copying.
        self.reserved_far = super::native_lattice::MAX_FAR;
        self.instances = instance_buffer(device, maximum_instances(self.reserved_far, self.site_padding));
        true
    }

    pub(super) fn reserve_screen(&mut self, device: &wgpu::Device, extent: [u32; 2]) -> bool {
        self.visibility.as_mut().is_some_and(|v| v.reserve_screen(device, extent))
    }

    // Placement overwrites its active instances before drawing them. The
    // terrain visibility passes can use the storage earlier in the same
    // encoder; the shadow pass has a separate instance list.
    pub(super) fn placement_scratch(&self) -> &wgpu::Buffer {
        &self.instances
    }

    pub fn encode(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        far: f32,
        size: [u32; 2],
        planes: [f32; 4],
        timing: Option<&crate::gpu_probe::VegetationTiming>,
    ) {
        if !self.enabled {
            return;
        }
        let Some(bind) = &self.placement else {
            return;
        };
        self.prepare_site_cache(encoder);
        let [nx, ny] = size.map(|v| v.div_ceil(8));
        if nx.saturating_mul(ny) <= DEPTH_TILE_CAPACITY
            && size[0].saturating_mul(size[1]) <= crate::native_lattice::MAX_COMPUTE_PIXELS
        {
            if let Some((pipeline, resources)) = self.depth_reduce.as_ref().zip(self.depth_reduce_bind.as_ref()) {
                let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                    label: Some("reduce current terrain depth for flora"), ..Default::default()
                });
                pass.set_pipeline(pipeline);
                pass.set_bind_group(0, resources, &[]);
                pass.dispatch_workgroups(nx, ny, 1);
            }
            if let Some((pipeline,resources))=self.depth_parents.as_ref().zip(self.depth_parents_bind.as_ref()) {
                let mut pass=encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                    label: Some("reduce larger native plant depth tiles"), ..Default::default()
                });
                pass.set_pipeline(pipeline);
                pass.set_bind_group(0,resources,&[]);
                pass.dispatch_workgroups(nx.div_ceil(16),ny.div_ceil(16),1);
            }
        }
        if let Some(t) = timing {
            encoder.write_timestamp(t.query, t.first + 11);
        }
        encoder.clear_buffer(&self.indirect, 4, Some(4));
        let [x, z] = site_dispatch(far, self.site_padding, planes, self.clip_site_dispatch);
        let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
            label: Some("native woody projection cull"),
            timestamp_writes: None,
        });
        pass.set_pipeline(&self.place);
        pass.set_bind_group(0, bind, &[]);
        pass.dispatch_workgroups(x, z, 1);
        drop(pass);
        if let Some(t) = timing {
            encoder.write_timestamp(t.query, t.first + 12);
        }
        if let Some(visibility) = &self.visibility {
            visibility.encode(encoder, size);
        }
    }

    #[cfg(test)]
    pub(crate) fn use_original_draw_for_test(&self, original: bool) {
        self.use_original_draw.set(original);
    }

    pub fn draw(&self, pass: &mut wgpu::RenderPass<'_>) {
        if let Some(bind) = self.rendering.as_ref().filter(|_| self.enabled) {
            #[cfg(test)]
            let visibility = self.visibility.as_ref().filter(|_| !self.use_original_draw.get());
            #[cfg(not(test))]
            let visibility = self.visibility.as_ref();
            if visibility.is_some_and(|v| v.draw(pass, (&self.draw, bind))) {
                return;
            }
            pass.set_pipeline(&self.draw);
            pass.set_bind_group(0, bind, &[]);
            pass.draw_indirect(&self.indirect, 0);
        }
    }

    fn prepare_site_cache(&self, encoder: &mut wgpu::CommandEncoder) {
        if self.cache_needs_clear.replace(false) {
            encoder.clear_buffer(&self.site_cache, 0, None);
        }
    }

    pub fn has_shadow_casters(&self) -> bool {
        self.enabled && self.shadow.rendering.is_some()
    }

    pub fn encode_shadow(
        &self,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        projection: ShadowProjection,
        receiver: &AircraftShadow,
        force: bool,
    ) -> bool {
        let shadow = &self.shadow;
        let key = Some((projection.center, projection.light));
        if shadow.last.replace(key) == key && !force {
            return false;
        }
        shadow.shadow_updates.set(shadow.shadow_updates.get() + 1);
        self.prepare_site_cache(encoder);
        let mut data = [0f32; 36];
        data[..16].copy_from_slice(&projection.matrix.to_cols_array());
        data[16..32].copy_from_slice(&projection.matrix.inverse().to_cols_array());
        data[32..].copy_from_slice(&projection.light.extend(crate::rolling_woodland_shadow::DEPTH_M).to_array());
        queue.write_buffer(&shadow.uniform, 0, bytemuck::cast_slice(&data));
        encoder.clear_buffer(&shadow.indirect, 4, Some(4));
        {
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some("off-camera native canopy cull"),
                timestamp_writes: None,
            });
            pass.set_pipeline(&shadow.place);
            pass.set_bind_group(0, shadow.placement.as_ref().unwrap(), &[]);
            pass.dispatch_workgroups(SHADOW_SITES.div_ceil(8), SHADOW_SITES.div_ceil(8), 1);
        }
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("native canopy shadow map"),
            color_attachments: &[],
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: &receiver.depth,
                depth_ops: Some(wgpu::Operations {
                    load: wgpu::LoadOp::Clear(1.),
                    store: wgpu::StoreOp::Store,
                }),
                stencil_ops: None,
            }),
            timestamp_writes: None,
            occlusion_query_set: None,
        });
        pass.set_pipeline(&shadow.draw);
        pass.set_bind_group(0, shadow.rendering.as_ref().unwrap(), &[]);
        pass.draw_indirect(&shadow.indirect, 0);
        true
    }

    fn gpu_bytes(&self) -> u64 {
        self.atlas.size() + self.depth_tiles.size() + self.site_cache.size()
            + self.instances.size()
            + self.indirect.size()
            + self.shadow.instances.size()
            + self.shadow.indirect.size()
            + self.shadow.uniform.size()
            + self.edits.bytes()
            + self.visibility.as_ref().map_or(0, FloraVisibility::bytes)
    }

    pub fn active_gpu_bytes(&self) -> Option<u64> {
        self.enabled.then(|| self.gpu_bytes())
    }

    pub(crate) fn bin_report(&self, device: &wgpu::Device, queue: &wgpu::Queue) -> Option<String> {
        self.visibility.as_ref()?.report_bins(device, queue)
    }

    pub fn json(&self) -> String {
        format!(
            r#""vegetation":{{"mode":"shared_native_modules","enabled":{},"gpu_bytes":{},"atlas_bytes":{},"templates":{},"edit_count":{},"edit_buffer_bytes":{},"last_edit_upload_bytes":{},"last_edit_device_copy_bytes":{},"grass_band_cells":{},"shadow_map_updates":{}}}"#,
            self.enabled,
            self.gpu_bytes(),
            self.atlas.size(),
            module_flora::TEMPLATE_COUNT,
            self.edits.count(),self.edits.bytes(),self.edits.last_upload,self.edits.last_copy,
            module_flora::GRASS_HEIGHT,
            self.shadow.shadow_updates.get(),
        )
    }
}

#[cfg(test)]
#[path = "far_flora_replay.rs"]
mod far_rays;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{mesh, settings::VisualSettings, Camera, Gpu};
    use frontier_world::{
        native_lattice::relief_seed, raycast, Cell, FbmParams, FbmRecipe, FbmTerrain,
    };
    use glam::DVec3;

    #[test]
    fn site_dispatch_contains_every_frustum_and_distance_candidate() {
        let padding = 26.781;
        for far in [15., 120., 6000.] {
            let radius = ((far + padding) / 12f32).ceil() as i32 + 1;
            let full = (2 * radius + 1) as u32;
            for (yaw, half) in [
                (0., 0.25),
                (0.01, 1.2),
                (0.78, 0.9),
                (1.57, 1.53),
                (2.35, 0.25),
                (3.13, 0.93),
                (4.6, 1.0),
                (5.5, 0.72),
                (0., 0.),
            ] {
                let a = glam::Vec2::from_angle(yaw - half + std::f32::consts::FRAC_PI_2);
                let b = glam::Vec2::from_angle(yaw + half - std::f32::consts::FRAC_PI_2);
                let planes = if half == 0. {
                    [0.; 4]
                } else {
                    [a.x, a.y, b.x, b.y]
                };
                let [a, b, c, d] = planes;
                let groups = site_dispatch(far, f64::from(padding), planes, true);
                let pad = (8. * padding / 12.).ceil() as i32 + 2;
                let axis = [a * d.abs() + c * b.abs(), b * c.abs() + d * a.abs()];
                let starts = std::array::from_fn::<_, 2, _>(|i| {
                    if groups[i] < full.div_ceil(8) && axis[i] > 0. {
                        -pad
                    } else {
                        -radius
                    }
                });
                for x in -radius..=radius {
                    for z in -radius..=radius {
                        if [x, z]
                            .into_iter()
                            .enumerate()
                            .all(|(i, v)| v >= starts[i] && v < starts[i] + 8 * groups[i] as i32)
                        {
                            continue;
                        }
                        // A six-metre center offset on either axis covers every
                        // possible fractional eye placement inside its site.
                        let offset = glam::Vec2::new(x as f32, z as f32) * 12.;
                        for eye in [
                            glam::Vec2::new(-6., -6.),
                            glam::Vec2::new(-6., 6.),
                            glam::Vec2::new(6., -6.),
                            glam::Vec2::new(6., 6.),
                        ] {
                            let d0 = offset + eye;
                            assert!(
                                d0.length() > far + padding
                                    || d0
                                        .dot(glam::Vec2::new(a, b))
                                        .min(d0.dot(glam::Vec2::new(c, d)))
                                        < -padding,
                                "missing site ({x},{z}); far={far}, yaw={yaw}, half={half}"
                            );
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn brick_occupancy_bits_match_every_native_material() {
        let data = atlas();
        let mut partial = 0;
        for (header, model) in data[..HEADER * module_flora::TEMPLATE_COUNT]
            .chunks_exact(HEADER).zip(module_flora::templates())
        {
            let unpack_xz = |packed: u32| [i64::from(packed as i16), i64::from((packed >> 16) as i16)];
            let base_y = i64::from(header[1] as i32);
            for voxel in &model.voxels {
                let slab = ((voxel.cell.y - base_y) / SLAB_HEIGHT) as usize;
                let entry = header[7] as usize + 2 * slab;
                let lo = unpack_xz(data[entry]);
                let hi = unpack_xz(data[entry + 1]);
                assert!((lo[0]..hi[0]).contains(&voxel.cell.x));
                assert!((lo[1]..hi[1]).contains(&voxel.cell.z));
            }
            let tiles = header[3] as usize;
            let count = header[4..7].iter().map(|&n| n as usize).product::<usize>();
            for tile in data[tiles..tiles + count].iter().copied().filter(|&p| p != 0) {
                let bricks = (tile & TILE_ADDRESS_MASK) as usize;
                for brick in data[bricks..bricks + 64].iter().copied().filter(|&p| p != 0) {
                    let start = (brick & TILE_ADDRESS_MASK) as usize;
                    let mut octants = 0;
                    for y in 0..4 {
                        for z in 0..4 {
                            for x in 0..4 {
                                let i = address([x, y, z], [4; 3]);
                                if (data[start + i / 16] >> (2 * (i % 16))) & 3 != 0 {
                                    octants |= 1 << address([x / 2, y / 2, z / 2], [2; 3]);
                                }
                            }
                        }
                    }
                    assert_eq!(brick >> TILE_ADDRESS_BITS, octants);
                    partial += usize::from(octants != 255);
                }
            }
        }
        assert!(partial > 0);
    }

    #[test]
    #[ignore = "production Vulkan cut-tree readback"]
    fn felled_trunk_and_stump_match_native_depth() {
        use frontier_world::vegetation::{PlantRecord, Species};
        let terrain = FbmTerrain::new(
            6401777571733596131,
            FbmParams {
                recipe: FbmRecipe::Eroded,
                ..Default::default()
            },
        )
        .unwrap()
        .with_native_detail();
        let root = Cell {
            x: -2408,
            y: terrain.column_cells(-2408, -1780).ground_top - 4,
            z: -1780,
        };
        let record = PlantRecord {
            root,
            rotation: 0,
            species: Species::Rowan,
            seed: 0,
            variant: 0,
        };
        let mut world = World::from_fbm_terrain(terrain)
            .with_vegetation()
            .with_module_flora(true);
        let cut_y = 38;
        let cuts: Vec<_> = module_flora::templates()[10]
            .voxels
            .iter()
            .filter(|v| v.cell.y == cut_y && v.material == Material::Wood)
            .map(|v| record.world_cell(v.cell))
            .collect();
        let eye = DVec3::from_array(
            record
                .world_cell(Cell {
                    x: 31,
                    y: cut_y + 4,
                    z: 0,
                })
                .center_m(),
        );
        let camera = Camera {
            position: eye,
            yaw: -std::f32::consts::FRAC_PI_2,
            pitch: 0.,
            roll: 0.,
            far: 16.,
            fov_y: 53.,
        };
        let settings = VisualSettings {
            view_distance: camera.far,
            native_lattice: true,
            native_detail: true,
            module_flora: true,
            vegetation: true,
            capture_terrain_distance: true,
            msaa: 1,
            ..Default::default()
        };
        let mesh = mesh::Mesh {
            vertices: Vec::new(),
            indices: Vec::new(),
            origin: Cell::default(),
            exposed_native_faces: 0,
        };
        let instance = wgpu::Instance::new(&wgpu::InstanceDescriptor {
            backends: wgpu::Backends::VULKAN,
            ..Default::default()
        });
        let mut gpu = pollster::block_on(Gpu::new(
            &instance,
            None,
            Some(wgpu::TextureFormat::Rgba32Float),
            &mesh,
            1,
            false,
            false,
        ))
        .unwrap();
        gpu.configure_visuals(&world, &settings);
        gpu.init_rolling(&world, camera).unwrap();
        let path =
            std::env::temp_dir().join(format!("frontier-felled-stump-{}.png", std::process::id()));
        const S: u32 = 25;
        let forward = camera.direction();
        let right = forward.cross(camera.view_up()).normalize();
        let up = right.cross(forward).normalize();
        let scale = (camera.fov_y.to_radians() * 0.5).tan();
        let mut prior = Vec::new();
        let mut cleared = 0;
        let mut stump = 0;
        for felled in [false, true] {
            if felled {
                world.set_batch(cuts.iter().map(|&c| (c, Material::Air)));
                let pieces = world.detach_cut_trees(&cuts);
                assert!(pieces.iter().any(|p| p.voxels.len() > 100_000));
                gpu.update_rolling(&world, camera).unwrap();
            }
            gpu.capture(&world, &camera, &path, S, S).unwrap();
            let depths = std::fs::read(path.with_extension("linear_rgb.f32")).unwrap();
            let coverage = std::fs::read(path.with_extension("coverage.f32")).unwrap();
            for y in 0..S {
                for x in 0..S {
                    let i = (y * S + x) as usize;
                    let u = ((2 * x + 1) as f32 / S as f32 - 1.) * scale;
                    let v = ((2 * y + 1) as f32 / S as f32 - 1.) * scale;
                    let ray = forward + right * u - up * v;
                    let hit = raycast(
                        &world,
                        eye.to_array(),
                        ray.as_dvec3().to_array(),
                        camera.far.into(),
                    );
                    let present =
                        f32::from_le_bytes(coverage[i * 4..i * 4 + 4].try_into().unwrap()) == 1.;
                    let depth = f32::from_le_bytes(depths[i * 12..i * 12 + 4].try_into().unwrap());
                    if !felled {
                        prior.push(hit);
                    }
                    if let Some(before) =
                        prior[i].filter(|h| h.material == Material::Wood && h.distance < 3.)
                    {
                        assert_eq!(present, hit.is_some(), "pixel {x},{y} felled={felled}");
                        if let Some(now) = hit {
                            assert!(
                                (f64::from(depth) - now.distance).abs() < 0.025,
                                "pixel {x},{y} felled={felled}: GPU {depth}, CPU {now:?}"
                            );
                        }
                        if felled {
                            if before.cell.y > root.y + cut_y
                                && hit.is_none_or(|now| now.distance > before.distance + 0.25)
                            {
                                cleared += 1;
                            }
                            if before.cell.y < root.y + cut_y
                                && hit.is_some_and(|now| now.cell == before.cell)
                            {
                                stump += 1;
                            }
                        }
                    }
                }
            }
        }
        assert!(
            cleared > 4 && stump > 4,
            "{cleared} freed trunk rays, {stump} surviving stump rays"
        );
        eprintln!("Felling GPU depth matched on {cleared} freed trunk rays and {stump} surviving stump rays.");
        for ext in [
            "png",
            "linear_rgb.f32",
            "coverage.f32",
            "depth.f32",
            "capture.json",
        ] {
            let _ = std::fs::remove_file(path.with_extension(ext));
        }
    }

    #[test]
    #[ignore = "requires a Vulkan GPU for production tree and ground cover ray readback"]
    fn modular_flora_depth_and_cut_cells_match_world_raycast() {
        compare_production_flora_depth(FloraDepthSite::Trunk, false);
    }

    #[test]
    #[ignore = "production Vulkan seeded understory and terrain readback"]
    fn rooted_understory_matches_native_depth_on_a_slope() {
        compare_production_flora_depth(FloraDepthSite::Fern, false);
    }

    #[test]
    #[ignore = "production Vulkan natural cavity and suppressed floating flora readback"]
    fn natural_cavity_disallows_plants_above_its_opening() {
        compare_production_flora_depth(FloraDepthSite::Cavity, false);
    }

    #[test]
    #[ignore = "Vulkan native grove render with one million preexisting edits, before and after mining"]
    fn million_archive_grove_matches_native_depth_after_a_live_stroke() {
        compare_production_flora_depth(FloraDepthSite::Trunk, true);
    }

    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    enum FloraDepthSite { Trunk, Fern, Cavity }

    fn compare_production_flora_depth(site: FloraDepthSite, archived: bool) {
        let understory = site == FloraDepthSite::Fern;
        const SEED: u64 = 6401777571733596131;
        let terrain = FbmTerrain::new(
            SEED,
            FbmParams {
                recipe: FbmRecipe::Eroded,
                ..Default::default()
            },
        )
        .unwrap()
        .with_native_detail();
        let mut world = World::from_fbm_terrain(terrain.clone())
            .with_vegetation()
            .with_module_flora(true);
        if archived {
            world.replay_terrain_edits((0..1_000_000).map(|i| (
                Cell { x: 600_000 + i / 1000, y: 2048 + i / 100 % 10, z: 2 * (i % 100) },
                frontier_world::Material::Air,
            )));
        }
        let fern = understory.then(|| (0i64..32).find_map(|radius| {
            (-radius..=radius).flat_map(|x| (-radius..=radius).map(move |z| [x,z]))
                .filter(|&[x,z]| x.abs().max(z.abs()) == radius)
                .find_map(|[x,z]| {
                    let center = Cell { x:192*x+96, z:192*z+96, y:0 };
                    module_flora::nearby_plants(&terrain, center).find_map(|(kind, record)| {
                        if kind != 21 { return None; }
                        // Ground under one of this species' former peripheral
                        // buds lay at least 0.625 m below its planting plane.
                        let steep = [(-26,-6), (25,-14), (-4,-10)].into_iter().any(|(x,z)| {
                            let p = record.world_cell(Cell { x, y:0, z });
                            p.y-world.column(p.x,p.z).ground_height_cells() >= 10
                                && world.material(p)==Material::Air
                        });
                        steep.then_some(record)
                    })
                })
        }).expect("seeded woodland has a sloped fern site"));
        let old_rock_root = Cell { x:-55996, z:-170808,
            y:terrain.column_cells(-55996,-170808).ground_top - 6 };
        let (eye, look) = if site == FloraDepthSite::Cavity {
            let target = DVec3::from_array(old_rock_root.center_m());
            let offset = DVec3::new(0.23,3.5,0.32);
            (target+offset, -offset.normalize())
        } else if understory {
            // The earlier unrooted patch had five individual ferns here.
            // Frame the planted crown with the formerly floating downhill patch.
            let target = DVec3::from_array(fern.as_ref().unwrap().root.center_m()) + DVec3::new(-0.35,0.15,-0.45);
            let offset = DVec3::new(-1.8,2.0,-2.5);
            (target + offset, -offset.normalize())
        } else { (-13..-3)
            .flat_map(|x| (-13..-3).map(move |z| [x, z]))
            .filter_map(|site| module_flora::woody_site(site, relief_seed(SEED)))
            .filter(|(_, kind, _)| *kind < 11)
            .find_map(|(root, kind, rotation)| {
                let surface = terrain.column_cells(root[0], root[1]);
                if surface.ground_top != surface.visible_top
                    || surface.ground_surface != Material::Grass
                {
                    return None;
                }
                let record = frontier_world::vegetation::PlantRecord {
                    root: Cell {
                        x: root[0],
                        y: surface.ground_top,
                        z: root[1],
                    },
                    rotation,
                    species: frontier_world::vegetation::Species::Rowan,
                    seed: 0,
                    variant: 0,
                };
                let trunk = module_flora::templates()[kind]
                    .voxels
                    .iter()
                    .filter(|v| v.material == Material::Wood && v.cell.y > 12)
                    .min_by_key(|v| (v.cell.y - 26).abs() + v.cell.x.abs() + v.cell.z.abs())?;
                let target = DVec3::from_array(record.world_cell(trunk.cell).center_m());
                [
                    DVec3::new(1.3, 0.5, -2.8),
                    DVec3::new(-2.1, 0.7, -1.9),
                    DVec3::new(2.4, 0.5, 1.2),
                    DVec3::new(-1.2, 0.7, 2.6),
                ]
                .into_iter()
                .find_map(|offset| {
                    let eye = target + offset;
                    let look = -offset.normalize();
                    let hit = raycast(&world, eye.to_array(), look.to_array(), 5.)?;
                    (hit.material == Material::Wood && hit.distance > 1.4).then_some((eye, look))
                })
            })
            .expect("woodland fixture has a visible trunk") };
        let camera = Camera {
            position: eye,
            yaw: look.x.atan2(look.z) as f32,
            pitch: look.y.asin() as f32,
            roll: 0.13,
            far: 60.,
            fov_y: 51.,
        };
        let settings = VisualSettings {
            view_distance: camera.far,
            native_lattice: true,
            native_detail: true,
            module_flora: true,
            vegetation: true,
            capture_terrain_distance: true,
            msaa: 1,
            ..Default::default()
        };
        let mesh = mesh::Mesh {
            vertices: Vec::new(),
            indices: Vec::new(),
            origin: Cell::default(),
            exposed_native_faces: 0,
        };
        let instance = wgpu::Instance::new(&wgpu::InstanceDescriptor {
            backends: wgpu::Backends::VULKAN,
            ..Default::default()
        });
        let mut gpu = pollster::block_on(Gpu::new(
            &instance,
            None,
            Some(wgpu::TextureFormat::Rgba32Float),
            &mesh,
            1,
            false,
            false,
        ))
        .unwrap();
        gpu.configure_visuals(&world, &settings);
        gpu.init_rolling(&world, camera).unwrap();

        let path =
            std::env::temp_dir().join(format!("frontier-module-audit-{}-{site:?}-{archived}.png", std::process::id()));
        let width = 65u32;
        let height = 49u32;
        let forward = camera.direction();
        let right = forward.cross(camera.view_up()).normalize();
        let up = right.cross(forward).normalize();
        let scale = (camera.fov_y.to_radians() * 0.5).tan();
        let right = right * scale * width as f32 / height as f32;
        let up = up * scale;
        let mut prior = Vec::new();
        for edited in [false, true] {
            gpu.capture(&world, &camera, &path, width, height).unwrap();
            let bytes = std::fs::read(path.with_extension("linear_rgb.f32")).unwrap();
            let coverage = std::fs::read(path.with_extension("coverage.f32")).unwrap();
            let mut cuts = Vec::new();
            let mut hits = 0;
            let mut wood = 0;
            let mut fern_hits = 0;
            let mut cleared_rock = 0;
            let mut plants = 0;
            let mut differences = 0;
            let mut worst = 0f64;
            for y in 0..height {
                for x in 0..width {
                    let i = (y * width + x) as usize;
                    let present =
                        f32::from_le_bytes(coverage[i * 4..i * 4 + 4].try_into().unwrap()) == 1.;
                    let distance =
                        f32::from_le_bytes(bytes[i * 12..i * 12 + 4].try_into().unwrap());
                    let u = ((2 * x + 1) as f32 - width as f32) / width as f32;
                    let v = ((2 * y + 1) as f32 - height as f32) / height as f32;
                    let ray = forward + right * u - up * v;
                    let expected = raycast(
                        &world,
                        eye.to_array(),
                        ray.as_dvec3().to_array(),
                        f64::from(camera.far),
                    );
                    assert_eq!(
                        present,
                        expected.is_some(),
                        "module flora coverage at ({x},{y}), edited={edited}"
                    );
                    if site == FloraDepthSite::Cavity {
                        // An opaque boulder used to cover the opening here.
                        // A ray passes through its previous volume before
                        // reaching terrain on the cave floor or walls.
                        let ray = ray.as_dvec3().normalize();
                        let rock_y = old_rock_root.center_m()[1]+0.375;
                        let t = (rock_y-eye.y)/ray.y;
                        let crossing = frontier_world::Cell::from_meters((eye+ray*t).to_array());
                        let record = frontier_world::vegetation::PlantRecord {
                            root: old_rock_root, rotation:1, seed:0, variant:0,
                            species:frontier_world::vegetation::Species::Rowan
                        };
                        if t>0. && expected.is_none_or(|h| h.distance>t+0.125)
                            && module_flora::templates()[26].voxel(record.local_cell(crossing)).is_some() {
                            cleared_rock+=1;
                        }
                    }
                    if let Some(hit) = expected {
                        hits += 1;
                        let error = (f64::from(distance) - hit.distance).abs();
                        worst = worst.max(error);
                        assert!(error < 0.025, "module flora distance at ({x},{y}), edited={edited}: GPU {distance} CPU {hit:?}");
                        wood += usize::from(hit.material == Material::Wood);
                        if hit.material == Material::Leaf && fern.as_ref().is_some_and(|record|
                            module_flora::templates()[21].voxel(record.local_cell(hit.cell)).is_some()) {
                            fern_hits += 1;
                        }
                        if matches!(
                            hit.material,
                            Material::Wood | Material::Leaf | Material::Flower
                        ) {
                            plants += 1;
                            if x % 3 != 0 && y % 3 != 0 {
                                cuts.push((hit.cell, Material::Air));
                            }
                        }
                    }
                    if edited {
                        differences += usize::from(prior[i] != (present, distance));
                    } else {
                        prior.push((present, distance));
                    }
                }
            }
            eprintln!("edited={edited}: {hits} hits, {plants} plant, {wood} wood, {differences} changed pixels, {worst:.6} m maximum error");
            if site == FloraDepthSite::Cavity {
                assert!(cleared_rock>20, "expected rays crossing the previous floating boulder, got {cleared_rock}");
                eprintln!("GPU/CPU depths agree on {cleared_rock} formerly obstructed rays");
                break;
            }
            if !edited {
                assert!(
                    plants > 30 && (if understory { fern_hits > 10 } else { wood > 0 }),
                    "site must exercise plant visibility: {plants} plant, {wood} wood, {fern_hits} fern"
                );
                world.set_batch(cuts);
                gpu.update_rolling(&world, camera).unwrap();

                if understory { continue; }

                // Force a published recenter before comparing edited rays.
                // The grove and its tombstones are still within the shifted cache.
                let publications = |gpu: &Gpu| -> u64 {
                    let report = gpu.rolling.as_ref().unwrap().cache_report();
                    let (_, lattice) = report.split_once(r#""native_lattice":"#).unwrap();
                    let (_, count) = lattice.split_once(r#""publications":"#).unwrap();
                    count.split(',').next().unwrap().parse().unwrap()
                };
                let previous = publications(&gpu);
                let mut shifted = camera;
                shifted.position.x += 2_048.;
                let start = std::time::Instant::now();
                while publications(&gpu) == previous {
                    gpu.update_rolling(&world, shifted).unwrap();
                    assert!(
                        start.elapsed() < std::time::Duration::from_secs(45),
                        "native lattice recenter did not publish"
                    );
                    std::thread::sleep(std::time::Duration::from_millis(25));
                }
                gpu.update_rolling(&world, camera).unwrap();
            } else {
                assert!(
                    differences > 20,
                    "live edits must expose subsequent visible cells"
                );
            }
        }
        for extension in [
            "png",
            "linear_rgb.f32",
            "coverage.f32",
            "depth.f32",
            "capture.json",
        ] {
            let _ = std::fs::remove_file(path.with_extension(extension));
        }
    }
}
