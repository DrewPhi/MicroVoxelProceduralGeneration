//! Sliding GPU window over the world's fixed native-column generator.
use crate::{Camera, Result};
use bytemuck::{Pod, Zeroable};
use frontier_world::{
    native_lattice::{self, detail, PITCH_CELLS, RELIEF_MAX},
    FbmTerrain, Material, World, VOXEL_SIZE,
};
use glam::Vec3Swizzles;
use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    ops::Range,
    sync::Arc,
    thread::JoinHandle,
};
use wgpu::util::DeviceExt;

pub(crate) const SHADER: &str = concat!(
    include_str!("native_lattice.wgsl"),
    include_str!("ocean_field.wgsl"),
    include_str!("karst.wgsl"),
    include_str!("native_flow.wgsl"),
    include_str!("native_water.wgsl"),
    include_str!("native_column_cache.wgsl"),
    include_str!("native_ray_queue.wgsl")
);
pub(crate) const MAX_FAR: f32 = 7000.;
pub(crate) const SIDE: usize = 2048;
const PITCH_M: f64 = PITCH_CELLS as f64 * VOXEL_SIZE;
const RECENTER_CELLS: i64 = 128 * PITCH_CELLS;
const SUPPORT_PADDING_M: f64 = 128.;

// One process-wide size keeps the uploaded directory and shader indexing
// consistent, including windows built on background threads.
fn edit_block_shift() -> u32 {
    static SHIFT: std::sync::OnceLock<u32> = std::sync::OnceLock::new();
    *SHIFT.get_or_init(|| std::env::var("FRONTIER_EDIT_BLOCK_SHIFT").ok()
        .and_then(|v| v.parse().ok()).filter(|v| (2..=5).contains(v)).unwrap_or(3))
}


fn window_support(far: f64) -> Range<usize> {
    // The camera and plant rays are bounded by far. Include neighboring
    // terrain shading controls, woody root jitter and canopy footprints.
    // Local shadow casters can extend past very short view distances.
    let support = support_radius(far) + RECENTER_CELLS as f64 * VOXEL_SIZE;
    let half = ((support / PITCH_M).ceil() as usize)
        .next_multiple_of((RECENTER_CELLS / PITCH_CELLS) as usize)
        .min(SIDE / 2);
    SIDE / 2 - half..SIDE / 2 + half
}

fn support_radius(far: f64) -> f64 {
    (far + SUPPORT_PADDING_M).max(256.)
}

pub(super) fn capture_hits_enabled() -> bool {
    std::env::var("FRONTIER_CAPTURE_HITS").as_deref() == Ok("1")
}

fn screen_hits(device: &wgpu::Device, pixels: u32) -> wgpu::Buffer {
    device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("native lattice full-resolution hit buffer"),
        size: 8 * u64::from(pixels),
        usage: if cfg!(test) || capture_hits_enabled() {
            wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC
        } else {
            wgpu::BufferUsages::STORAGE
        },
        mapped_at_creation: false,
    })
}

const ROOT: u32 = SIDE.ilog2();
const WET: i32 = 1 << 30;
const RELIEF: i32 = i32::MIN;
const COVER_SHIFT: u32 = 24;
const COVER_MASK: i32 = 15 << COVER_SHIFT;
// These flags live only in the 8 m leaf roof words. Ancestors store
// signed height maxima without any classification bits.
const DRY_HOMOGENEOUS: i32 = 1 << 28;
// Dry-class flags are irrelevant for wet patches. Reserve the next shared
// bit for the sparse spillway directory on wet roofs.
const FALL_ROOF: i32 = 1 << 28;
const DRY_UNIFORM_HABITAT: i32 = 1 << 29;
const EDITED_ROOF: i32 = 1 << 30;
const WET_ROOF: i32 = i32::MIN;
const HEIGHT_MASK: i32 = 0x00ff_ffff;
const HEAD_MASK: i32 = 0x003f_ffff;
const MAX_BEAM_EXTENT: u32 = 4096;
pub(crate) const MAX_COMPUTE_PIXELS: u32 = 2_097_152;
const NATIVE_SCREEN_LIMIT: u32 = 4_194_304;

// Capacity units only round storage allocations. Every output pixel still
// has its own full precision hit, and the pipeline limits are independent.
pub(super) fn screen_allocation(extent: [u32; 2], limit: u32) -> u32 {
    // Offscreen and reference callers can create the renderer before a target exists.
    if extent.contains(&0) {
        return limit;
    }
    extent[0].saturating_mul(extent[1]).clamp(1, limit)
        .next_multiple_of(65_536).min(limit)
}

fn prefix_entries(extent: [u32; 2], beam_width: u32) -> u32 {
    if extent.contains(&0) {
        return (MAX_BEAM_EXTENT / beam_width).pow(2);
    }
    if extent[0].max(extent[1]) > MAX_BEAM_EXTENT {
        return 1;
    }
    (extent[0].div_ceil(beam_width) * extent[1].div_ceil(beam_width)).max(1)
}

fn screen_prefix(device: &wgpu::Device, entries: u32) -> wgpu::Buffer {
    device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("native lattice shared ray intervals"),
        size: 4 * u64::from(entries),
        usage: wgpu::BufferUsages::STORAGE,
        mapped_at_creation: false,
    })
}

pub(super) fn max_patch_scratch_bytes(device: &wgpu::Device) -> u64 {
    4 * u64::from(screen_reserve(device, [NATIVE_SCREEN_LIMIT, 1]))
}

pub(super) fn screen_reserve(device: &wgpu::Device, extent: [u32; 2]) -> u32 {
    let requested = extent[0].saturating_mul(extent[1]);
    if requested <= MAX_COMPUTE_PIXELS || requested > NATIVE_SCREEN_LIMIT {
        return MAX_COMPUTE_PIXELS;
    }
    let reserved = requested.next_multiple_of(65_536);
    let limits = device.limits();
    let bytes = u64::from(reserved) * 8;
    if bytes > limits.max_buffer_size || bytes > u64::from(limits.max_storage_buffer_binding_size) {
        return MAX_COMPUTE_PIXELS;
    }
    reserved
}

#[repr(C)]
#[derive(Clone, Copy, Zeroable, Pod)]
struct View {
    eye: [f32; 4],
    origin: [i32; 4],
    config: [u32; 4],
    eye_cell: [i32; 4],
    eye_fraction: [f32; 4],
    plant_planes: [f32; 4],
    waves: [f32; 4],
    wave_grade: [f32; 4],
    water_bounds: [i32; 4],
    water_origin: [i32; 4],
    dirty_local: [i32; 4],
    wet_tiles: [[u32;4];2],
    visibility_rect: [u32; 4],
    visibility_edits: [u32; 4],
    visibility_water_min: [f32; 4],
    visibility_water_max: [f32; 4],
    flowing_water: [FlowView; crate::water_voxels::MAX_SOURCES],
    ocean: crate::ocean::Field,
    boat: crate::rowboat::HullMask,
    other_wakes: [[i32;4]; crate::voxel_waves::REGIONS-1],
}

#[repr(C)]
#[derive(Clone, Copy, Zeroable, Pod)]
struct FlowView {
    bounds: [i32; 4],
    layout: [u32; 4],
}

pub(super) struct Window {
    source: FbmTerrain,
    origin: [i64; 2],
    support: Range<usize>,
    detailed: bool,
    elide_air: bool,
    controls: Vec<[i32; 2]>,
    roofs: Vec<i32>,
    generated: usize,
}

pub(super) struct PreparedInitialWindow {
    window: Arc<Window>,
    overlay: Arc<WindowOverlay>,
}

#[derive(Clone)]
pub(super) struct EditBuilder {
    window: Arc<Window>,
    previous: Option<Arc<WindowOverlay>>,
}

impl crate::edit_cache::Builder for EditBuilder {
    type Edit = PreparedInitialWindow;
    fn build(self, world: &World) -> PreparedInitialWindow {
        let overlay = Arc::new(self.window.build_overlay(world, self.previous.as_deref()));
        PreparedInitialWindow { window: self.window, overlay }
    }
}

struct PreparedWindow {
    window: Arc<Window>,
    gpu: Option<PreparedBuffers>,
}

#[derive(Debug, PartialEq, Eq)]
struct OverlayPatch {
    columns: usize,
    dense_index: usize,
    // Column headers store run offsets local to this patch.
    rows: Vec<[i32; 4]>,
    roof: i32,
}

impl OverlayPatch {
    // Mirror lattice_edit_hit, including signed 24-bit packed heights.
    fn run(&self, [_, start, _, flags]: [i32; 4], i: usize) -> [i32; 3] {
        if flags & 1 != 0 {
            let row = self.rows[start as usize + i / 2];
            let j = (i % 2) * 2;
            let word = row[j + 1];
            [row[j], (word << 8) >> 8, (word as u32 >> 24) as i32]
        } else {
            let [lo, hi, mat, _] = self.rows[start as usize + i];
            [lo, hi, mat]
        }
    }
}

struct WindowOverlay {
    origin: [i64; 2],
    support: Range<usize>,
    source: World,
    patches: BTreeMap<i32, Arc<OverlayPatch>>,
}

impl WindowOverlay {
    fn compatible(&self, world: &World) -> bool {
        self.source.shares_terrain_source_lineage(world)
            && self.source.module_flora_enabled() == world.module_flora_enabled()
    }

    // A fluid journal entry may change the optical depth of a hit many
    // cells above it. Bound the complete wet runs in BOTH GPU snapshots.
    // Require the same edited-column ownership, since switching between
    // generated and edited columns can also change dry face attributes.
    fn fluid_bounds(&self, prior: &Self) -> Option<crate::voxel_waves::Bounds> {
        if self.origin != prior.origin
            || self.support != prior.support
            || !self.source.shares_source_lineage(&prior.source)
            || !self.source.shares_terrain_edits(&prior.source)
        {
            return None;
        }
        let cells = self.source.edit_candidates(&prior.source.edit_cursor())?;
        let mut columns = BTreeSet::new();
        let mut min = [i32::MAX; 3];
        let mut max = [i32::MIN; 3];
        for cell in cells {
            if !columns.insert((cell.x, cell.z)) {
                continue;
            }
            let x = cell.x.checked_sub(self.origin[0])?;
            let z = cell.z.checked_sub(self.origin[1])?;
            let span = 0..SIDE as i64 * PITCH_CELLS;
            if columns.len() > 1024 || !span.contains(&x) || !span.contains(&z) {
                return None;
            }
            let key = (x / PITCH_CELLS + z / PITCH_CELLS * SIDE as i64) as i32;
            let local = (x % PITCH_CELLS + z % PITCH_CELLS * PITCH_CELLS) as i32;
            min[0] = min[0].min(x as i32);
            min[2] = min[2].min(z as i32);
            max[0] = max[0].max(x as i32 + 1);
            max[2] = max[2].max(z as i32 + 1);
            for overlay in [prior, self] {
                let patch = overlay.patches.get(&key)?;
                let idx = patch.rows[..patch.columns]
                    .binary_search_by_key(&local, |row| row[0])
                    .ok()?;
                let header = patch.rows[idx];
                let mut wet_top = None;
                for i in 0..header[2] as usize {
                    let [lo, hi, mat] = patch.run(header, i);
                    let wet = mat == Material::Water as i32;
                    // A directly overlying run also stores the water as its bed.
                    if wet || wet_top == Some(lo) {
                        min[1] = min[1].min(lo);
                        max[1] = max[1].max(hi);
                    }
                    wet_top = wet.then_some(hi);
                }
            }
        }
        if min[1] >= max[1] || min[1] == i32::MIN || max[1] == i32::MAX {
            return None;
        }
        Some(crate::voxel_waves::Bounds {
            origin: self.origin,
            min,
            max,
            rise: 0,
            fall: 0,
        })
    }

    // A large release can exhaust the cell journal. Compare the actual
    // packed GPU columns instead. Require unchanged patch and column ownership
    // so generated and edited traversal never change places outside the crop.
    fn solid_bounds(&self, prior: &Self) -> Option<crate::voxel_waves::Bounds> {
        if self.origin != prior.origin || self.support != prior.support
            || !self.source.shares_source_lineage(&prior.source)
            || self.patches.len() != prior.patches.len()
        {
            return None;
        }
        let mut min = [i32::MAX; 3];
        let mut max = [i32::MIN; 3];
        let mut remaining = 65_536usize;
        for (&key, patch) in &self.patches {
            let old = prior.patches.get(&key)?;
            if Arc::ptr_eq(old, patch) {
                continue;
            }
            if patch.columns != old.columns {
                return None;
            }
            remaining = remaining.checked_sub(patch.rows.len().max(old.rows.len()))?;
            let pitch = PITCH_CELLS as i32;
            for i in 0..patch.columns {
                let a = old.rows[i];
                let b = patch.rows[i];
                if a[0] != b[0] || a[3] & !1 != b[3] & !1 {
                    return None;
                }
                let common = (0..a[2].min(b[2]) as usize)
                    .take_while(|&j| old.run(a, j) == patch.run(b, j))
                    .count();
                if common == a[2] as usize && common == b[2] as usize {
                    continue;
                }
                let x = key % SIDE as i32 * pitch + a[0] % pitch;
                let z = key / SIDE as i32 * pitch + a[0] / pitch;
                min[0] = min[0].min(x);
                min[2] = min[2].min(z);
                max[0] = max[0].max(x + 1);
                max[2] = max[2].max(z + 1);
                // Include every run from the first difference upward. Even
                // identical upper runs may have acquired a different bed.
                for (data, header) in [(old, a), (patch, b)] {
                    let n = header[2] as usize;
                    if common < n {
                        min[1] = min[1].min(data.run(header, common)[0]);
                        max[1] = max[1].max(data.run(header, n - 1)[1]);
                    }
                }
            }
        }
        if min[1] >= max[1] || min[1] == i32::MIN || max[1] == i32::MAX {
            return None;
        }
        Some(crate::voxel_waves::Bounds { origin: self.origin, min, max, rise: 0, fall: 0 })
    }

    fn can_retain_ground(&self, next: &Self) -> bool {
        // A high air override can move an entire column from generated
        // waves and grass to explicit runs even if the cut itself is empty.
        self.origin == next.origin
            && self.support == next.support
            && self.unchanged_ground(&next.source)
            && self.patches == next.patches
    }

    // The woody layer owns standing trees. Cuts well above ground cover
    // can change its masks without changing a single terrain or water hit.
    // Require identical empty space in both snapshots, including fluid.
    fn unchanged_ground(&self, world: &World) -> bool {
        if !self.compatible(world) {
            return false;
        }
        let Some(cells) = world.bounded_override_candidates(&self.source, 4096) else {
            return false;
        };
        cells.into_iter().all(|c| {
                let old = self.source.column(c.x, c.z);
                old.terrain_column().is_some_and(|base| {
                    c.y >= base.visible_top + frontier_world::module_flora::GRASS_HEIGHT
                }) && old.terrain_and_fluid(c.y) == Material::Air
                    && world.column(c.x, c.z).terrain_and_fluid(c.y) == Material::Air
            })
    }

    // Explicit columns use the general solver. Refresh retained slots when
    // their ownership changes, including within an existing patch.
    fn changed_local_coverage(&self, previous: &Self, center: [i32;2], side: u32) -> Option<[i32;4]> {
        let half = side as i32 / (2 * PITCH_CELLS as i32);
        let mut rect = [i32::MAX, i32::MAX, i32::MIN, i32::MIN];
        for z in center[1]-half..center[1]+half {
            for x in center[0]-half..center[0]+half {
                let key = x + z * SIDE as i32;
                // The local cache now retains generated columns within edited
                // patches. A second cut can change which columns it owns.
                let changed = match (self.patches.get(&key), previous.patches.get(&key)) {
                    (Some(a), Some(b)) => !Arc::ptr_eq(a, b) && (a.columns != b.columns ||
                        a.rows[..a.columns].iter().zip(&b.rows[..b.columns]).any(|(a,b)| a[0] != b[0])),
                    (None, None) => false,
                    _ => true,
                };
                if changed {
                    rect[0] = rect[0].min(x);
                    rect[1] = rect[1].min(z);
                    rect[2] = rect[2].max(x+1);
                    rect[3] = rect[3].max(z+1);
                }
            }
        }
        (rect[0] < rect[2]).then_some(rect)
    }
}

struct PreparedBuffers {
    overlay: Arc<WindowOverlay>,
    controls: wgpu::Buffer,
    roofs: wgpu::Buffer,
    edits: wgpu::Buffer,
    edited_patches: usize,
    arena: Option<arena::EditArena>,
}

#[path = "native_edit_arena.rs"]
mod arena;

impl PreparedBuffers {
    fn matches(&self, world: &World) -> bool {
        self.overlay.compatible(world) && self.overlay.source.revision() == world.revision()
    }
}

fn storage(device: &wgpu::Device, label: &str, data: &[u8]) -> wgpu::Buffer {
    device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
        label: Some(label),
        contents: data,
        usage: wgpu::BufferUsages::STORAGE,
    })
}

fn window_target(camera: Camera, flora: bool) -> Result<([i64; 2], Range<usize>, f64)> {
    if camera.far > MAX_FAR {
        return Err(format!("native lattice view distance exceeds {MAX_FAR:.0} m").into());
    }
    let far = f64::from(camera.far) + if flora { 12. } else { 0. };
    let support = window_support(far);
    let origin = camera.position.xz().to_array().map(|p| {
        (((p / VOXEL_SIZE).floor() as i64) + RECENTER_CELLS / 2)
            .div_euclid(RECENTER_CELLS) * RECENTER_CELLS
            - SIDE as i64 / 2 * PITCH_CELLS
    });
    for cell in origin { i32::try_from(cell)?; }
    Ok((origin, support, far))
}

pub(super) fn start_initial_window(
    world: &World,
    camera: Camera,
    settings: &crate::settings::VisualSettings,
) -> Option<JoinHandle<PreparedInitialWindow>> {
    if std::env::var_os("FRONTIER_NATIVE_STARTUP_WORKER").is_some_and(|v| v == "0") {
        return None;
    }
    let terrain = world.fbm_terrain()?;
    if !terrain.native_lattice_enabled() { return None; }
    let (origin, support, _) = window_target(camera, settings.module_flora).ok()?;
    let config = NativeLatticeConfig::for_source(
        terrain.native_detail_enabled(), settings.msaa, settings.module_flora,
    );
    let source = world.clone();
    std::thread::Builder::new().name("native-terrain-startup".into()).spawn(move || {
        let terrain = source.fbm_terrain().expect("canonical first terrain source");
        let window = Arc::new(Window::sample(
            terrain, origin, None, config.flora, config.habitat_roofs,
            (config.dry_tuning | config.far_dry_tuning) & 8 != 0, support,
        ));
        let overlay = Arc::new(window.build_overlay(&source, None));
        PreparedInitialWindow { window, overlay }
    }).ok()
}

fn height_bits(height: i64) -> i32 {
    assert!((-(1 << 23)..1 << 23).contains(&height));
    height as i32 & HEIGHT_MASK
}

fn unpack_height(packed: i32) -> i32 {
    (packed << 8) >> 8
}

// Preserve the full lower endpoint, including the unbounded basal run.
// Pack a signed 24-bit top with an 8-bit material where the column fits.
fn compact_edit_runs(rows: &mut Vec<[i32; 4]>, first: usize) -> bool {
    let end = rows.len();
    let count = end - first;
    if count < 2 || !rows[first..].iter().all(|&[_, hi, material, _]| {
        (-(1 << 23)..(1 << 23)).contains(&hi) && (0..=255).contains(&material)
    }) {
        return false;
    }
    let pack = |[lo, hi, material, _]: [i32; 4]| {
        [lo, height_bits(i64::from(hi)) | (material << 24)]
    };
    for i in 0..count.div_ceil(2) {
        let source = first + i * 2;
        let [lo, top] = pack(rows[source]);
        let [lo2, top2] = if source + 1 < end { pack(rows[source + 1]) } else { [0; 2] };
        rows[first + i] = [lo, top, lo2, top2];
    }
    rows.truncate(first + count.div_ceil(2));
    true
}

fn pack_head(delta: i64) -> i32 {
    assert!((-(1 << 21)..1 << 21).contains(&delta));
    delta as i32 & HEAD_MASK
}

fn roof_offset(n: usize) -> usize {
    (n * n - 1) / 3
}

fn append_fall_masks(terrain: &FbmTerrain, origin: [i64; 2], support: Range<usize>, roofs: &mut Vec<i32>) {
    if !terrain.physical_waterfalls() {
        return;
    }
    let min = origin.map(|v| v + support.start as i64 * PITCH_CELLS);
    let max = origin.map(|v| v + support.end as i64 * PITCH_CELLS);
    let mut patches = BTreeMap::<usize, Vec<[i32; 9]>>::new();
    for mask in terrain.waterfall_masks(min, max) {
        let low: [i64; 2] = std::array::from_fn(|i| mask.min[i].max(min[i]));
        let high: [i64; 2] = std::array::from_fn(|i| mask.max[i].min(max[i]));
        let start: [usize; 2] = std::array::from_fn(|i| ((low[i] - origin[i]) / PITCH_CELLS) as usize);
        let end: [usize; 2] = std::array::from_fn(|i| ((high[i] - origin[i] - 1) / PITCH_CELLS) as usize);
        let [x, z] = std::array::from_fn(|i| (mask.origin[i] - origin[i]) as i32);
        let [u, v] = mask.axis;
        let [a, b] = mask.along;
        let [toe, lip] = mask.heads;
        for iz in start[1]..=end[1] {
            for ix in start[0]..=end[0] {
                let key = ix + iz * SIDE;
                let roof = &mut roofs[roof_offset(SIDE) + key];
                // The raw hydraulic controls remain conservative for solid
                // and water traversal. The sparse directory cuts only water.
                *roof = (*roof & !DRY_UNIFORM_HABITAT) | WET_ROOF | FALL_ROOF;
                patches.entry(key).or_default().push([x, z, u, v, a, b, mask.radius, toe, lip]);
            }
        }
    }
    let directory = roofs.len();
    roofs.resize(directory + 1 + 2 * patches.len(), 0);
    roofs[directory] = patches.len() as i32;
    for (i, (key, entries)) in patches.into_iter().enumerate() {
        let data = roofs.len() as i32;
        roofs[directory + 1 + 2 * i] = key as i32;
        roofs[directory + 2 + 2 * i] = data;
        roofs.push(entries.len() as i32);
        roofs.extend(entries.into_iter().flatten());
    }
}

fn dry_roof_class(tags: [i32; 4]) -> i32 {
    if tags.iter().any(|tag| tag & WET != 0) {
        return WET_ROOF;
    }
    let materials = tags.map(|tag| (tag >> 22) & 15);
    let material = materials[0];
    if materials != [material; 4] {
        return 0;
    }
    let cold = tags.map(|tag| ((tag >> 15) & 127) as i64 >= frontier_world::module_flora::HEATH_COLD);
    let litter = tags.map(|tag| (tag & 255) as i64 >= frontier_world::module_flora::WOODLAND_LITTER);
    let uniform_habitat = cold == [true; 4]
        || (cold == [false; 4] && litter == [litter[0]; 4]);
    let can_grow_cover = material == Material::Grass as i32 || material == Material::Soil as i32;
    let habitat = if !can_grow_cover || uniform_habitat {
        DRY_UNIFORM_HABITAT
    } else {
        0
    };
    DRY_HOMOGENEOUS | habitat
}

fn copy_overlapping_row<T: Copy>(
    previous: Option<(&[T], [i64; 2], Range<usize>)>,
    target: &mut [T],
    row: usize,
    valid: Range<usize>,
) -> Range<usize> {
    let empty = valid.start..valid.start;
    let Some((old, [dx, dz], old_valid)) = previous else {
        return empty;
    };
    let width = target.len();
    let old_row = row as i64 + dz;
    if !(old_valid.start as i64..old_valid.end as i64).contains(&old_row) {
        return empty;
    }
    let lo = (old_valid.start as i64 - dx).max(valid.start as i64);
    let hi = (old_valid.end as i64 - dx).min(valid.end as i64);
    if lo >= hi {
        return empty;
    }
    let overlap = lo as usize..hi as usize;
    if !overlap.is_empty() {
        let old_x = (overlap.start as i64 + dx) as usize;
        let offset = old_row as usize * width + old_x;
        target[overlap.clone()].copy_from_slice(&old[offset..offset + overlap.len()]);
    }
    overlap
}

impl Window {
    fn sample(
        terrain: &FbmTerrain,
        origin: [i64; 2],
        previous: Option<&Self>,
        flora: bool,
        habitat_roofs: bool,
        classify_dry: bool,
        support: Range<usize>,
    ) -> Self {
        use std::sync::atomic::{AtomicUsize, Ordering};
        let width = SIDE + 1;
        let generated = AtomicUsize::new(0);
        let control_support = support.start..support.end + 1;
        let mut controls = vec![[0; 2]; width * width];
        let previous = previous.filter(|old| old.source.shares_native_lattice_source(terrain)).map(|old| {
            let shift = std::array::from_fn(|i| (origin[i] - old.origin[i]) / PITCH_CELLS);
            (old, shift)
        });
        let detailed = terrain.native_detail_enabled();
        let seed = native_lattice::relief_seed(terrain.seed());
        let rows = width.div_ceil(8);
        std::thread::scope(|scope| {
            for (chunk, block) in controls.chunks_mut(rows * width).enumerate() {
                let valid = control_support.clone();
                let generated = &generated;
                scope.spawn(move || {
                    let mut count = 0;
                    let generate = |x: i64, z: i64| {
                        let point = [origin[0] + x * PITCH_CELLS, origin[1] + z * PITCH_CELLS];
                        let (c, woodland, [dry, cold]) = terrain.lattice_control_ecology(point);
                        let wet = c.visible_top > c.ground_top;
                        let tag = if wet {
                            pack_head(c.visible_top - c.ground_top)
                        } else if c.cover_depth > 0 {
                            i32::from(c.cover_depth) | ((cold as i32) << 15)
                        } else if detailed {
                            woodland as i32 | ((dry as i32) << 8) | ((cold as i32) << 15)
                        } else {
                            0
                        };
                        let flags = (if wet { WET } else { 0 })
                            | (if terrain.lattice_relief_at(point) {
                                RELIEF
                            } else {
                                0
                            });
                        let tile = if detailed {
                            detail::tile_index(point.map(|v| v / PITCH_CELLS), seed) as i32
                        } else {
                            0
                        };
                        [
                            height_bits(c.ground_top) | (tile << 24),
                            tag
                                | ((c.ground_surface as i32) << 22)
                                | ((c.ground_subsurface as i32) << 26)
                                | flags,
                        ]
                    };
                    for (row, target) in block.chunks_exact_mut(width).enumerate() {
                        let z = chunk * rows + row;
                        if !valid.contains(&z) {
                            continue;
                        }
                        let controls = previous.map(|(old, shift)| (
                            old.controls.as_slice(), shift, old.support.start..old.support.end + 1,
                        ));
                        let overlap = copy_overlapping_row(controls, target, z, valid.clone());
                        count += valid.len() - overlap.len();
                        for x in (valid.start..overlap.start).chain(overlap.end..valid.end) {
                            target[x] = generate(x as i64, z as i64);
                        }
                    }
                    generated.fetch_add(count, Ordering::Relaxed);
                });
            }
        });
        let empty = height_bits(-(1 << 23));
        let mut roofs = vec![empty; (4 * SIDE * SIDE - 1) / 3];
        let offset = roof_offset(SIDE);
        let relief_tops = if detailed {
            (0..detail::atlas().len() / detail::NODES).map(|tile| detail::roof(tile).max(0)).collect::<Vec<_>>()
        } else {
            Vec::new()
        };
        // Each patch reads its four immutable controls. Adjacent workers
        // write disjoint rows and can reuse the previous window independently.
        let fill_row = |z: usize, row: &mut [i32]| {
            let previous = previous.map(|(old, shift)| (&old.roofs[offset..], shift, old.support.clone()));
            let copied = copy_overlapping_row(previous, row, z, support.clone());
            for x in (support.start..copied.start).chain(copied.end..support.end) {
                let i = z * width + x;
                let corners = [
                    controls[i],
                    controls[i + 1],
                    controls[i + width],
                    controls[i + width + 1],
                ];
                let tile = (corners[0][0] as u32 >> 24) as usize;
                let has_ground = |m: Material| corners.iter().any(|c| (c[1] >> 22) & 15 == m as i32);
                let heath_here = corners.iter().any(|c| {
                    c[1] & WET == 0
                        && i64::from((c[1] >> 15) & 127) >= frontier_world::module_flora::HEATH_COLD
                });
                let has_cover = flora
                    && (has_ground(Material::Grass) || (has_ground(Material::Soil) && heath_here));
                let grass = if !has_cover {
                    0
                } else if habitat_roofs {
                    let ec = corners.map(|[_, tag]| if tag & WET == 0 { tag } else { 0 });
                    let woodland = ec.map(|tag| tag & 255);
                    let cold = ec.map(|tag| (tag >> 15) & 127);
                    frontier_world::module_flora::grass_patch_cap(
                        [origin[0] + x as i64 * PITCH_CELLS, origin[1] + z as i64 * PITCH_CELLS],
                        seed,
                        cold.into_iter().min().unwrap(),
                        [
                            woodland.into_iter().min().unwrap(),
                            woodland.into_iter().max().unwrap(),
                        ],
                        corners.iter().all(|[_, tag]| tag & WET == 0),
                    )
                } else {
                    frontier_world::module_flora::GRASS_HEIGHT
                };
                let margin = if corners[0][1] & RELIEF == 0 {
                    grass
                } else if detailed {
                    let weight = corners.map(|[_, tag]| {
                        native_lattice::relief_weight_from_tag(((tag >> 22) & 15) as u8, tag & WET != 0)
                    }).into_iter().max().unwrap();
                    native_lattice::scale_relief(relief_tops[tile], weight) + grass
                } else {
                    RELIEF_MAX + grass
                } as i32;
                let mut top = i32::MIN;
                for [control, packed] in corners {
                    let ground = unpack_height(control);
                    top = top.max(ground + margin);
                    if packed & WET != 0 {
                        top = top.max(ground + ((packed << 10) >> 10));
                    }
                }
                let class = if classify_dry {
                    dry_roof_class(corners.map(|[_, tag]| tag))
                } else {
                    0
                };
                row[x] = height_bits(i64::from(top)) | ((grass as i32) << COVER_SHIFT) | class;
            }
        };
        let rows_per_task = support.len().div_ceil(8).max(1);
        let leaves = &mut roofs[offset + support.start * SIDE..offset + support.end * SIDE];
        std::thread::scope(|scope| {
            for (group, block) in leaves.chunks_mut(rows_per_task * SIDE).enumerate() {
                let fill_row = &fill_row;
                let start = support.start + group * rows_per_task;
                scope.spawn(move || {
                    for (i, row) in block.chunks_exact_mut(SIDE).enumerate() {
                        fill_row(start + i, row);
                    }
                });
            }
        });
        let mut n = SIDE;
        while n > 1 {
            let p = n / 2;
            let child_level = roof_offset(n);
            let parent_level = roof_offset(p);
            let span = SIDE / p;
            // Copy only complete, aligned sets of children. Boundary
            // parents also include the signed empty sentinel outside support.
            let full = support.start.div_ceil(span)..support.end / span;
            let active = support.start / span..support.end.div_ceil(span);
            let (parents, children) = roofs.split_at_mut(child_level);
            let parents = &mut parents[parent_level..parent_level + p * p];
            let old_level = previous.and_then(|(old, shift)| {
                shift.iter().all(|d| d % span as i64 == 0).then(|| (
                    &old.roofs[parent_level..parent_level + p * p],
                    shift.map(|d| d / span as i64),
                    old.support.start.div_ceil(span)..old.support.end / span,
                ))
            });
            let empty_height = -(1 << 23);
            parents[..active.start * p].fill(empty_height);
            parents[active.end * p..].fill(empty_height);
            for z in active.clone() {
                let row = &mut parents[z * p..(z + 1) * p];
                row[..active.start].fill(empty_height);
                row[active.end..].fill(empty_height);
                let copied = copy_overlapping_row(
                    old_level.clone().filter(|_| full.contains(&z)), row, z, full.clone(),
                );
                let (north, south) = children[2 * z * n..(2 * z + 2) * n].split_at(n);
                for range in [active.start..copied.start, copied.end..active.end] {
                    let x = 2 * range.start..2 * range.end;
                    let quads = row[range].iter_mut()
                        .zip(north[x.clone()].chunks_exact(2))
                        .zip(south[x].chunks_exact(2));
                    for ((out, top), bottom) in quads {
                        let h = [top[0], top[1], bottom[0], bottom[1]];
                        let heights = if n == SIDE { h.map(unpack_height) } else { h };
                        *out = heights.into_iter().max().unwrap();
                    }
                }
            }
            n = p;
        }
        append_fall_masks(terrain, origin, support.clone(), &mut roofs);
        Self {
            source: terrain.clone(),
            origin,
            support,
            detailed,
            elide_air: crate::woodland_volume::render_option("FRONTIER_NATIVE_ELIDE_AIR", true),
            controls,
            roofs,
            generated: generated.into_inner(),
        }
    }

    fn covers(&self, xz: [f64; 2], radius: f64) -> bool {
        let radius = if self.support.len() == SIDE {
            radius
        } else {
            support_radius(radius)
        };
        xz.into_iter().zip(self.origin).all(|(point, base)| {
            let base = base as f64 * VOXEL_SIZE;
            point - radius >= base + self.support.start as f64 * PITCH_M
                && point + radius < base + self.support.end as f64 * PITCH_M
        })
    }

    // Recover the canonical water and ground top from this window's exact
    // controls. Lighting, rock overlays and flight charts share them.
    pub(super) fn tops(&self, cell: [i64; 2]) -> Option<[i64; 2]> {
        if !self.detailed {
            return None;
        }
        let x = cell[0].checked_sub(self.origin[0])?;
        let z = cell[1].checked_sub(self.origin[1])?;
        let interval = self.support.start as i64 * PITCH_CELLS..self.support.end as i64 * PITCH_CELLS;
        if !interval.contains(&x) || !interval.contains(&z) {
            return None;
        }
        let local = [x % PITCH_CELLS, z % PITCH_CELLS];
        let width = SIDE + 1;
        let index = (z / PITCH_CELLS) as usize * width + (x / PITCH_CELLS) as usize;
        let controls = [index, index + 1, index + width, index + width + 1]
            .map(|i| self.controls[i]);
        let heights = controls.map(|[value, _]| i64::from(unpack_height(value)));
        let base = native_lattice::interpolate(heights, local, PITCH_CELLS);
        let mut ground = base;
        if controls[0][1] & RELIEF != 0 {
            let weights = controls.map(|[_, tag]| {
                native_lattice::relief_weight_from_tag(((tag >> 22) & 15) as u8, tag & WET != 0)
            });
            let weight = native_lattice::interpolate(weights, local, PITCH_CELLS);
            let tile = (controls[0][0] as u32 >> 24) as usize;
            let relief = detail::column(tile, local[0] as usize, local[1] as usize);
            ground += native_lattice::scale_relief(relief, weight);
        }
        let stages = controls.map(|[height, tag]| (tag & WET != 0).then(|| {
            i64::from(unpack_height(height)) + i64::from((tag << 10) >> 10)
        }));
        if stages.iter().all(Option::is_none) {
            return Some([ground, ground]);
        }
        let heads = native_lattice::patch_water_heads(heights, stages);
        let water = native_lattice::interpolate(heads, local, PITCH_CELLS);
        if water > base {
            ground = ground.min(water - 1);
        }
        let water = if water > ground && !self.source.waterfall_open_at(cell, water) {
            water
        } else {
            ground
        };
        Some([ground, water])
    }

    fn upload_controls(&self, device: &wgpu::Device) -> wgpu::Buffer {
        storage(device, "native lattice controls", bytemuck::cast_slice(&self.controls))
    }

    fn build_overlay(&self, world: &World, previous: Option<&WindowOverlay>) -> WindowOverlay {
        let start = self.origin.map(|v| v + self.support.start as i64 * PITCH_CELLS);
        let limit = self.origin.map(|v| v + self.support.end as i64 * PITCH_CELLS);
        let terrain = world.fbm_terrain().expect("native lattice source");
        let previous = previous.filter(|cache| cache.compatible(world));
        let overlap = previous.and_then(|prior| {
            let lo: [i64; 2] = std::array::from_fn(|axis| {
                start[axis].max(prior.origin[axis] + prior.support.start as i64 * PITCH_CELLS)
            });
            let hi: [i64; 2] = std::array::from_fn(|axis| {
                limit[axis].min(prior.origin[axis] + prior.support.end as i64 * PITCH_CELLS)
            });
            (lo[0] < hi[0] && lo[1] < hi[1]).then_some((prior, lo, hi))
        });

        let mut dirty = BTreeSet::new();
        let mut regions = Vec::new();
        if let Some((prior, lo, hi)) = overlap {
            // Disjoint strips, followed by complete 8 m patches for edits
            // in the overlap. Window origins align with patch boundaries.
            regions.extend([
                (start, [lo[0], limit[1]]),
                ([hi[0], start[1]], limit),
                ([lo[0], start[1]], [hi[0], lo[1]]),
                ([lo[0], hi[1]], [hi[0], limit[1]]),
            ]);
            for cell in world.changed_override_cells(&prior.source) {
                if (lo[0]..hi[0]).contains(&cell.x) && (lo[1]..hi[1]).contains(&cell.z) {
                    let x = (cell.x - self.origin[0]) / PITCH_CELLS;
                    let z = (cell.z - self.origin[1]) / PITCH_CELLS;
                    dirty.insert((x + z * SIDE as i64) as i32);
                }
            }
            for &patch in &dirty {
                let x = i64::from(patch) % SIDE as i64;
                let z = i64::from(patch) / SIDE as i64;
                let min = [
                    self.origin[0] + x * PITCH_CELLS,
                    self.origin[1] + z * PITCH_CELLS,
                ];
                regions.push((min, min.map(|v| v + PITCH_CELLS)));
            }
        } else {
            regions.push((start, limit));
        }

        enum Patch<'a> {
            New {
                rows: Vec<(i32, i64, i64, bool)>,
                natural: bool,
            },
            Reused(&'a Arc<OverlayPatch>),
        }
        let mut patches = BTreeMap::new();
        let mut insert = |x: i64, z: i64, lo: i64, hi: i64, root_carved: bool, rock: bool| {
            let [x, z] = [x - self.origin[0], z - self.origin[1]];
            let patch = (x / PITCH_CELLS + z / PITCH_CELLS * SIDE as i64) as i32;
            let local = (x % PITCH_CELLS + z % PITCH_CELLS * PITCH_CELLS) as i32;
            let Patch::New { rows, natural } = patches.entry(patch).or_insert_with(|| Patch::New {
                rows: Vec::new(),
                natural: false,
            }) else {
                unreachable!("reused patches cannot overlap gathering regions")
            };
            *natural |= rock;
            rows.push((local, lo, hi, root_carved));
        };
        for (min, max) in regions {
            if min[0] >= max[0] || min[1] >= max[1] {
                continue;
            }
            for rock in terrain.natural_rocks_in_columns(min, max) {
                let (lo, hi) = rock.overlay_columns();
                for z in lo[1].max(min[1])..hi[1].min(max[1]) {
                    for x in lo[0].max(min[0])..hi[0].min(max[0]) {
                        let Some((span, material)) = rock.run(x, z) else { continue };
                        let ground = self.tops([x, z]).map_or_else(
                            || terrain.column_cells(x, z).ground_top,
                            |tops| tops[0],
                        );
                        let has_effect = if material == Material::Air {
                            span.start < span.end.min(ground)
                        } else {
                            span.start.max(ground) < span.end
                        };
                        if has_effect {
                            insert(
                                x,
                                z,
                                span.start,
                                span.end,
                                material == Material::Air && span.contains(&(ground - 1)),
                                true,
                            );
                        }
                    }
                }
            }
            for cell in world.edit_boundaries_in_columns(min, max) {
                insert(
                    cell.x,
                    cell.z,
                    cell.y,
                    cell.y.saturating_add(1),
                    false,
                    false,
                );
            }
        }

        if let Some((prior, _, _)) = overlap {
            let dx = (prior.origin[0] - self.origin[0]) / PITCH_CELLS;
            let dz = (prior.origin[1] - self.origin[1]) / PITCH_CELLS;
            for (&patch, data) in &prior.patches {
                let x = i64::from(patch) % SIDE as i64 + dx;
                let z = i64::from(patch) / SIDE as i64 + dz;
                let active = self.support.start as i64..self.support.end as i64;
                if !active.contains(&x) || !active.contains(&z) {
                    continue;
                }
                let mapped = (x + z * SIDE as i64) as i32;
                if !dirty.contains(&mapped) {
                    let replaced = patches.insert(mapped, Patch::Reused(data));
                    debug_assert!(replaced.is_none());
                }
            }
        }

        let mut output = BTreeMap::new();
        let mut edges = Vec::with_capacity(12);
        for (patch, rows) in patches {
            let (mut rows, natural) = match rows {
                Patch::New { rows, natural } => (rows, natural),
                Patch::Reused(cached) => {
                    output.insert(patch, Arc::clone(cached));
                    continue;
                }
            };
            rows.sort_unstable_by_key(|row| row.0);
            let groups = rows.chunk_by(|a, b| a.0 == b.0);
            let patch_x = i64::from(patch) % SIDE as i64;
            let patch_z = i64::from(patch) / SIDE as i64;
            let leaf = self.roofs[roof_offset(SIDE) + patch as usize];
            // Woody masks are drawn independently. A canopy cut leaves an
            // air override, but forcing an otherwise dry patch down the edit
            // solver charges every moving-camera ray through that patch.
            // Reject only entire patches with a proof for every boundary.
            // Reuse the rock scan above and native controls once per column.
            if self.elide_air
                && self.detailed
                && !natural
                && leaf & WET_ROOF == 0
                && groups.clone().all(|group| {
                    let local = i64::from(group[0].0);
                    let x = self.origin[0] + patch_x * PITCH_CELLS + local % PITCH_CELLS;
                    let z = self.origin[1] + patch_z * PITCH_CELLS + local / PITCH_CELLS;
                    if !group.iter().all(|&(_, y, _, _)| {
                        world.isolated_air_override(frontier_world::Cell { x, y, z })
                    }) {
                        return false;
                    }
                    self.tops([x, z]).is_some_and(|[ground, water]| {
                        let above = ground.max(water) + frontier_world::module_flora::GRASS_HEIGHT;
                        group.iter().all(|&(_, y, _, _)| y >= above)
                    })
                })
            {
                continue;
            }
            let columns = groups.clone().count();
            let mut data = vec![[0; 4]; columns];
            // One common air interval and one roof per block footprint. A
            // proof may reject only heights empty in every covered column.
            let block_side = 1usize << edit_block_shift();
            let stride = PITCH_CELLS as usize / block_side;
            let mut clearance = if columns >= 1024 {
                vec![[i32::MIN, i32::MIN, i32::MAX, 0]; stride * stride]
            } else { Vec::new() };

            // Intersect one known liquid interval from each covered column.
            // Dense edited footprints can then skip through water just as
            // confidently as they skip through an open rock cavity.
            let mut wet_interior = vec![[i32::MIN, i32::MAX]; clearance.len()];
            let mut lookup = if clearance.is_empty() { Vec::new() } else {
                vec![[0i32; 4]; (PITCH_CELLS * PITCH_CELLS / 8) as usize]
            };
            let mut roof = unpack_height(leaf);
            for (column_index, group) in groups.enumerate() {
                let local = group[0].0;
                let x = self.origin[0] + patch_x * PITCH_CELLS + i64::from(local) % PITCH_CELLS;
                let z = self.origin[1] + patch_z * PITCH_CELLS + i64::from(local) / PITCH_CELLS;
                let column = world.column(x, z);
                let base = column.terrain_column().expect("native lattice heightfield sample");
                edges.clear();
                let mut root_carved = false;
                if let Some(span) = terrain.gallery(x,z).filter(|_|base.visible_top==base.ground_top) {
                    root_carved = span.contains(&(base.ground_top-1));
                    edges.extend([span.start,span.end]);
                }
                for &(_, lo, hi, carved) in group {
                    root_carved |= carved;
                    edges.extend([lo, hi]);
                }
                edges.extend([
                    i64::from(i32::MIN),
                    base.ground_top - i64::from(base.cover_depth) - 12,
                    base.ground_top - i64::from(base.cover_depth.max(1)),
                    base.ground_top,
                    base.visible_top,
                ]);
                if world.module_flora_enabled() {
                    let (grass, flower) = frontier_world::module_flora::grass(terrain, x, z, base);
                    if flower {
                        edges.push(base.ground_top + grass - 1);
                    }
                    if grass != 0 {
                        edges.push(base.ground_top + grass);
                    }
                }
                edges.sort_unstable();
                edges.dedup();
                let start = data.len();
                for span in edges.windows(2) {
                    let material = column.terrain_and_fluid(span[0]);
                    if material != Material::Air {
                        let top = i32::try_from(span[1]).unwrap();
                        let bottom = i32::try_from(span[0]).unwrap();
                        if data.len() > start && data.last().is_some_and(|run| {
                            run[1] == bottom && run[2] == material as i32
                        }) {
                            data.last_mut().unwrap()[1] = top;
                        } else {
                            data.push([bottom, top, material as i32, 0]);
                        }
                        roof = roof.max(top);
                    }
                }
                if !clearance.is_empty() {
                    let cell = local as usize;
                    lookup[cell / 8][(cell / 2) % 4] |= ((column_index + 1) << ((cell % 2) * 16)) as i32;
                    let block = (local as usize % PITCH_CELLS as usize) / block_side
                        + stride * (local as usize / PITCH_CELLS as usize / block_side);
                    let bounds = &mut clearance[block];
                    let runs = &data[start..];
                    let common = &mut wet_interior[block];
                    if common[0] < common[1] {
                        let interval = runs.iter().filter(|r| r[2] == Material::Water as i32)
                            .max_by_key(|r| i64::from(r[1]) - i64::from(r[0]));
                        if let Some(run) = interval {
                            common[0] = common[0].max(run[0]);
                            common[1] = common[1].min(run[1]);
                        } else {
                            *common = [0, 0];
                        }
                    }
                    let roof = runs.last().map_or(i32::MIN, |r| r[1]);
                    let gap = runs.windows(2)
                        .map(|r| (r[0][1], r[1][0]))
                        .filter(|&(lo, hi)| hi > lo)
                        .max_by_key(|&(lo, hi)| i64::from(hi) - i64::from(lo))
                        .unwrap_or((roof, i32::MAX));
                    bounds[0] = bounds[0].max(roof);
                    bounds[1] = bounds[1].max(gap.0);
                    bounds[2] = bounds[2].min(gap.1);
                    bounds[3] += 1;
                }
                let count = data.len() - start;
                let packed = compact_edit_runs(&mut data, start);
                // Reserve the sign bit for a naturally excavated plant root.
                let flags = i32::from(packed) | (i32::from(root_carved) << 31);
                data[column_index] = [local, start as i32, count as i32, flags];
            }
            // Large formations revisit thousands of columns per screen tile. Store
            // one 16-bit header index per cell. Small edits keep the sparse table.
            let dense_index = if columns >= 1024 {
                let start = data.len();
                data.append(&mut lookup);
                // A partially edited block also contains ordinary columns.
                // Bound their bilinear carrier on this footprint, including
                // maximum possible water, relief and rooted ground cover.
                let width = SIDE + 1;
                let i = patch_z as usize * width + patch_x as usize;
                let controls = [i, i + 1, i + width, i + width + 1].map(|i| self.controls[i]);
                let beds = controls.map(|[height, _]| i64::from(unpack_height(height)));
                let stages = controls.map(|[height, tag]| (tag & WET != 0).then(|| {
                    i64::from(unpack_height(height)) + i64::from((tag << 10) >> 10)
                }));
                let water = native_lattice::patch_water_heads(beds, stages);
                let heads = std::array::from_fn(|i| beds[i].max(water[i]));
                let grass = i64::from((leaf & COVER_MASK) >> COVER_SHIFT);
                let relief = if self.detailed {
                    detail::roof((controls[0][0] as u32 >> 24) as usize).max(0)
                } else { RELIEF_MAX };
                for (index, bounds) in clearance.iter_mut().enumerate() {
                    let mut wet = wet_interior[index];
                    if bounds[3] < (block_side * block_side) as i32 {
                        let x = ((index % stride) * block_side) as i64;
                        let z = ((index / stride) * block_side) as i64;
                        let w = block_side as i64 - 1;
                        let carrier = [[x,z], [x+w,z], [x,z+w], [x+w,z+w]].map(|cell|
                            native_lattice::interpolate(heads, cell, PITCH_CELLS)).into_iter().max().unwrap();
                        let original_roof = unpack_height(leaf).min((carrier + relief + grass) as i32);
                        bounds[0] = bounds[0].max(original_roof);
                        bounds[1] = bounds[1].max(original_roof);
                        if wet[0] < wet[1] {
                            let corners = [[x,z], [x+w,z], [x,z+w], [x+w,z+w]];
                            let bed = corners.map(|cell| native_lattice::interpolate(beds, cell, PITCH_CELLS))
                                .into_iter().max().unwrap() + relief;
                            let head = corners.map(|cell| native_lattice::interpolate(water, cell, PITCH_CELLS))
                                .into_iter().min().unwrap();
                            wet[0] = wet[0].max(bed as i32);
                            wet[1] = wet[1].min(head as i32);
                        }
                    }
                    // The fourth directory word is free after counting columns.
                    // Keep both boundaries exact relative to the block roof.
                    let lower = i64::from(bounds[0]) - i64::from(wet[0]);
                    let upper = i64::from(bounds[0]) - i64::from(wet[1]);
                    bounds[3] = if 0 <= upper && upper < lower && lower <= 65535 {
                        ((lower as u32) << 16 | upper as u32) as i32
                    } else { 0 };
                }
                data.extend(clearance);
                start
            } else { 0 };
            let fall = if leaf & (WET_ROOF | FALL_ROOF) == WET_ROOF | FALL_ROOF {
                WET_ROOF | FALL_ROOF
            } else { 0 };
            let roof = height_bits(i64::from(roof)) | EDITED_ROOF | (leaf & COVER_MASK) | fall;
            output.insert(patch, Arc::new(OverlayPatch { columns, dense_index, rows: data, roof }));
        }
        WindowOverlay {
            origin: self.origin, support: self.support.clone(), source: world.clone(), patches: output,
        }
    }

    fn upload_overlay(&self, device: &wgpu::Device, overlay: &WindowOverlay)
        -> (wgpu::Buffer, wgpu::Buffer, usize, Option<arena::EditArena>)
    {
        arena::upload(self, device, overlay)
    }

}

#[derive(Clone, Copy)]
pub(crate) struct NativeLatticeConfig {
    beams: bool,
    pub compute: bool,
    relief_bounds: bool,
    detailed: bool,
    flora: bool,
    tight_cover: bool,
    habitat_roofs: bool,
    split: bool,
    detail_step: u32,
    beam_width: u32,
    flora_leap: bool,
    tile_width: u32,
    far_tile_width: u32,
    group_threads: u32,
    dry_tuning: u32,
    far_dry_tuning: u32,
}

impl NativeLatticeConfig {
    pub fn for_source(detailed: bool, msaa: u32, flora: bool) -> Self {
        let flag = |name, default| std::env::var_os(name).map_or(default, |value| value != "0");
        let number = |name| {
            std::env::var(name)
                .ok()
                .and_then(|value| value.parse::<u32>().ok())
        };
        let group_threads = number("FRONTIER_NATIVE_DETAIL_GROUP_THREADS")
            .filter(|n| [32, 64].contains(n))
            .unwrap_or(if flora { 32 } else { 64 });
        let cover_bounds = number("FRONTIER_NATIVE_TIGHT_COVER").unwrap_or(1);
        let group = |name| {
            number(name).filter(|&n| [8, 16, 32, 64].contains(&n) && n <= group_threads)
        };
        let group_override = group("FRONTIER_NATIVE_DETAIL_GROUP");
        let tile_width = group_override.unwrap_or(if flora { 16 } else { 8 });
        let far_tile_width = group("FRONTIER_NATIVE_FAR_GROUP").or(group_override).unwrap_or(8);
        let dry_override = number("FRONTIER_NATIVE_DRY_TUNING").map(|n| n & 47);
        // Use the sheltered-cover bounds when the local column cache is
        // active. The airborne shader benefits from the smaller dry path.
        let dry_tuning = if detailed {
            dry_override.unwrap_or(if flora { 47 } else { 15 })
        } else {
            0
        };
        let far_dry_tuning = if detailed { dry_override.unwrap_or(15) } else { 0 };
        Self {
            beams: flag("FRONTIER_NATIVE_LATTICE_BEAMS", detailed),
            compute: msaa == 1 && flag("FRONTIER_NATIVE_LATTICE_COMPUTE", detailed),
            relief_bounds: flag("FRONTIER_NATIVE_LATTICE_RELIEF_BOUNDS", false),
            detailed,
            flora,
            tight_cover: flora && cover_bounds >= 1,
            habitat_roofs: flora && cover_bounds >= 2,
            split: flag("FRONTIER_NATIVE_DETAIL_SPLIT", detailed),
            detail_step: number("FRONTIER_NATIVE_DETAIL_STEP")
                .filter(|n| *n <= 3)
                .unwrap_or(if flora { 2 } else { 1 }),
            beam_width: number("FRONTIER_NATIVE_DETAIL_BEAM_WIDTH")
                .filter(|n| [4, 8, 16].contains(n))
                .unwrap_or(if flora { 4 } else { 8 }),
            flora_leap: flag("FRONTIER_NATIVE_DETAIL_LOCAL_LEAP", flora),
            group_threads,
            dry_tuning,
            far_dry_tuning,
            tile_width,
            far_tile_width,
        }
    }

    pub fn shader_constants(self) -> HashMap<String, f64> {
        [
            ("LATTICE_BEAMS", u32::from(self.beams)),
            ("LATTICE_COMPUTE", u32::from(self.compute)),
            ("LATTICE_RELIEF_BOUNDS", u32::from(self.relief_bounds)),
            ("LATTICE_DETAIL", u32::from(self.detailed)),
            ("LATTICE_FLORA", u32::from(self.flora)),
            ("LATTICE_TIGHT_COVER", u32::from(self.tight_cover)),
            ("LATTICE_HABITAT_ROOFS", u32::from(self.habitat_roofs)),
            ("LATTICE_SPLIT", u32::from(self.split)),
            ("LATTICE_DETAIL_STEP", self.detail_step),
            ("LATTICE_BEAM_WIDTH", self.beam_width),
            ("LATTICE_LOCAL_LEAP", u32::from(self.flora_leap)),
            ("LATTICE_EDIT_BLOCK_SHIFT", edit_block_shift()),
            ("LATTICE_EDIT_CLEARANCE", u32::from(std::env::var_os("FRONTIER_EDIT_CLEARANCE").is_none_or(|v| v != "0"))),
            ("LATTICE_DRY_TUNING", self.dry_tuning),
            ("LATTICE_DETAIL_TILE_X", self.tile_width),
            ("LATTICE_GROUP_THREADS", self.group_threads),
        ]
        .map(|(key, value)| (key.to_owned(), f64::from(value)))
        .into()
    }
}

fn detail_binding() -> wgpu::BindingType {
    wgpu::BindingType::Texture {
        sample_type: wgpu::TextureSampleType::Uint,
        view_dimension: wgpu::TextureViewDimension::D2Array,
        multisampled: false,
    }
}

fn write_detail_layers<T: bytemuck::Pod>(
    queue: &wgpu::Queue, texture: &wgpu::Texture, first_layer: u32, layers: u32,
    side: u32, nodes: &[T],
) {
    let per_layer = nodes.len() / layers as usize;
    let mut plane = Vec::with_capacity((side * side * layers) as usize);
    for mip in 0..=side.ilog2() {
        let width = side >> mip;
        let len = (width * width) as usize;
        let offset = roof_offset(width as usize);
        plane.clear();
        for tile in nodes.chunks_exact(per_layer) {
            plane.extend_from_slice(&tile[offset..offset + len]);
        }
        queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture, mip_level: mip, origin: wgpu::Origin3d { x: 0, y: 0, z: first_layer },
                aspect: wgpu::TextureAspect::All,
            },
            bytemuck::cast_slice(&plane),
            wgpu::TexelCopyBufferLayout {
                offset: 0, bytes_per_row: Some(width * std::mem::size_of::<T>() as u32),
                rows_per_image: Some(width),
            },
            wgpu::Extent3d { width, height: width, depth_or_array_layers: layers },
        );
    }
}

fn detail_texture(
    device: &wgpu::Device, queue: &wgpu::Queue, detailed: bool, flora: bool,
) -> (wgpu::TextureView, usize) {
    let side = if detailed { PITCH_CELLS as u32 } else { 1 };
    let layers = if detailed { (detail::atlas().len() / detail::NODES) as u32 } else { 1 };
    let format = if flora { wgpu::TextureFormat::R32Uint } else { wgpu::TextureFormat::R16Uint };
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("native relief atlas"),
        size: wgpu::Extent3d { width: side, height: side, depth_or_array_layers: layers },
        mip_level_count: side.ilog2() + 1, sample_count: 1,
        dimension: wgpu::TextureDimension::D2, format,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });
    // Upload a complete mip across contiguous array layers in a single write.
    // The generated cover words can be dropped as soon as the batch is staged.
    let batch: u32 = 32;
    for first in (0..layers).step_by(batch as usize) {
        let count = (layers - first).min(batch);
        let tiles = first as usize..(first + count) as usize;
        if flora {
            let cover = frontier_world::module_flora::cover_tiles(tiles);
            write_detail_layers(queue, &texture, first, count, side, &cover);
        } else if detailed {
            let nodes = &detail::atlas()[tiles.start * detail::NODES..tiles.end * detail::NODES];
            write_detail_layers(queue, &texture, first, count, side, nodes);
        } else {
            write_detail_layers(queue, &texture, 0, 1, 1, &[0u16]);
        }
    }
    let view = texture.create_view(&wgpu::TextureViewDescriptor {
        dimension: Some(wgpu::TextureViewDimension::D2Array), ..Default::default()
    });
    let texels = (4 * side * side - 1) / 3 * layers;
    (view, texels as usize * if flora { 4 } else { 2 })
}

#[derive(Clone, Copy, PartialEq)]
struct NativeFrame {
    camera: Camera,
    size: [u32; 2],
    plant_planes: [f32; 4],
    vegetation: bool,
}

// A changed water cell can only change a primary hit whose ray crosses it.
// Project both the previous and current occupancy, since troughs can reveal
// a different hit. A bounds box crossing the near plane uses a full refresh.
fn water_visibility_rect(
    camera: Camera,
    [width, height]: [u32; 2],
    bounds: [Option<crate::voxel_waves::Bounds>; 3],
    [align_x, align_y]: [u32; 2],
) -> [u32; 4] {
    let forward = camera.direction().as_dvec3();
    let right = forward.cross(camera.view_up().as_dvec3()).normalize();
    let up = right.cross(forward).normalize();
    let focal = f64::from(height) / (2. * f64::from((camera.fov_y.to_radians() * 0.5).tan()));
    let center = glam::DVec2::new(f64::from(width), f64::from(height)) * 0.5;
    let mut lo = center * 2.;
    let mut hi = glam::DVec2::ZERO;
    for b in bounds.into_iter().flatten() {
        for x in [b.min[0] - 1, b.max[0] + 1] {
            for y in [b.min[1] - 1, b.max[1] + 1] {
                for z in [b.min[2] - 1, b.max[2] + 1] {
                    let corner = glam::DVec3::new((b.origin[0] + i64::from(x)) as f64,
                        f64::from(y), (b.origin[1] + i64::from(z)) as f64) * VOXEL_SIZE;
                    let relative = corner - camera.position;
                    let depth = forward.dot(relative);
                    if depth <= 0.05 {
                        return [0, 0, width, height];
                    }
                    let screen = center + glam::DVec2::new(right.dot(relative), -up.dot(relative))
                        * (focal / depth);
                    lo = lo.min(screen - 2.);
                    hi = hi.max(screen + 2.);
                }
            }
        }
    }
    // Keep the same pixel groups, and thus the same local clearance proofs,
    // as the uncropped dispatch.
    let align = glam::DVec2::new(f64::from(align_x), f64::from(align_y));
    let lo = ((lo / align).floor() * align).max(glam::DVec2::ZERO).min(center * 2.);
    let hi = ((hi / align).ceil() * align).max(lo).min(center * 2.);
    [lo.x as u32, lo.y as u32, hi.x as u32, hi.y as u32]
}

struct NativeBroadSweep {
    scan: wgpu::ComputePipeline,
    refine: wgpu::ComputePipeline,
    bindings: Option<[wgpu::BindGroup; 2]>,
    tests: Option<NativePatchTests>,
}

struct NativePatchTests {
    second_patch: wgpu::Buffer,
    pipeline: wgpu::ComputePipeline,
    bind: Option<wgpu::BindGroup>,
}

struct NativeRayQueue {
    budget: u32,
    entries: wgpu::Buffer,
    indirect: wgpu::Buffer,
    primary: wgpu::ComputePipeline,
    local_primary: Option<wgpu::ComputePipeline>,
    prepare: wgpu::ComputePipeline,
    resume: wgpu::ComputePipeline,
    resume_local: wgpu::ComputePipeline,
    prepare_bind: wgpu::BindGroup,
    primary_bind: Option<wgpu::BindGroup>,
    local_bind: Option<wgpu::BindGroup>,
    resume_bind: Option<wgpu::BindGroup>,
    resume_local_bind: Option<wgpu::BindGroup>,
}

pub(crate) struct NativeLattice {
    window: Option<Arc<Window>>,
    pub(super) initial_window: Option<PreparedInitialWindow>,
    staged_edit: Option<PreparedInitialWindow>,
    overlay: Option<Arc<WindowOverlay>>,
    edit_arena: Option<arena::EditArena>,
    pending: Option<JoinHandle<PreparedWindow>>,
    async_window_upload: bool,
    view: wgpu::Buffer,
    wave_buffer: wgpu::Buffer,
    flow_buffer: wgpu::Buffer,
    surf: std::cell::Cell<bool>,
    flow_frame: std::cell::Cell<Option<(u64, [crate::spillway::FlowMap; crate::water_voxels::MAX_SOURCES])>>,
    wave_frame: std::cell::Cell<Option<(u64, [f64; 2], f64, [f64; 2])>>,
    water_frame: std::cell::Cell<Option<(u64, crate::voxel_waves::Bounds)>>,
    wake_keys:std::cell::Cell<[Option<(u64,crate::voxel_waves::Bounds)>; crate::voxel_waves::REGIONS]>,
    wake_version:std::cell::Cell<u64>,
    pub(crate) ocean: std::cell::Cell<crate::ocean::Field>,
    pub(crate) boat: std::cell::Cell<crate::rowboat::HullMask>,
    encoded_ocean_limit: std::cell::Cell<i32>,
    encoded_water: std::cell::Cell<Option<(u64, crate::voxel_waves::Bounds)>>,
    visibility_rect: std::cell::Cell<[u32; 4]>,
    wet_cache: bool,
    water_local_repair: bool,
    fluid_local_repair: bool,
    solid_local_repair: bool,
    pending_edits: std::cell::Cell<Option<crate::voxel_waves::Bounds>>,
    edit_repair_frames: std::cell::Cell<u64>,
    water_only: std::cell::Cell<bool>,
    prefix: wgpu::Buffer,
    beam_pipeline: Option<wgpu::ComputePipeline>,
    beam_bind: Option<wgpu::BindGroup>,
    results: wgpu::Buffer,
    compute_pixels: u32,
    ray_queue: Option<NativeRayQueue>,
    airframe_copy: Option<wgpu::ComputePipeline>,
    airframe_trace: Option<wgpu::ComputePipeline>,
    airframe_local_trace: Option<wgpu::ComputePipeline>,
    airframe_active: std::cell::Cell<bool>,
    airframe_frames: std::cell::Cell<u64>,
    encoded_with_airframe: std::cell::Cell<bool>,
    detail: wgpu::TextureView,
    detail_bytes: usize,
    config: NativeLatticeConfig,
    broad_sweep: Option<NativeBroadSweep>,
    visibility: Option<wgpu::ComputePipeline>,
    resolve: Option<wgpu::ComputePipeline>,
    local_side: u32,
    local_columns: Option<wgpu::Buffer>,
    local_build: Option<wgpu::ComputePipeline>,
    local_reduce: Option<wgpu::ComputePipeline>,
    local_trace: Option<wgpu::ComputePipeline>,
    local_build_bind: Option<wgpu::BindGroup>,
    local_reduce_bind: Option<wgpu::BindGroup>,
    local_trace_bind: Option<wgpu::BindGroup>,
    local_key: std::cell::Cell<Option<([i32; 2], bool)>>,
    prepared_local: std::cell::Cell<Option<([i32; 2], bool)>>,
    wet_local: std::cell::Cell<bool>,
    dirty_local: std::cell::Cell<Option<[i32;4]>>,
    visibility_bind: Option<wgpu::BindGroup>,
    resolve_bind: Option<wgpu::BindGroup>,
    buffers: Option<[wgpu::Buffer; 3]>,
    revision: Option<u64>,
    seed: u32,
    wind_strike: i32,
    publications: u64,
    generated: usize,
    edited: usize,
    cover_enabled: bool,
    frame: std::cell::Cell<Option<NativeFrame>>,
    encoded: std::cell::Cell<Option<NativeFrame>>,
    frame_reuse: bool,
    flora_dirty: std::cell::Cell<bool>,
    audit_hits: bool,
    reused_frames: std::cell::Cell<u64>,
    pub(crate) flora: Option<crate::module_flora::ModuleFlora>,
}

impl crate::edit_cache::EditStage for &mut NativeLattice {
    type Edit = PreparedInitialWindow;

    fn prepare_edit(&self) -> Option<impl crate::edit_cache::Builder<Edit = Self::Edit>> {
        self.edit_builder()
    }

    fn stage_edit(&mut self, edit: Self::Edit) {
        NativeLattice::stage_edit(self, edit);
    }
}

impl NativeLattice {
    // Large structural changes already own an immutable snapshot on a worker.
    // Only prepare CPU rows there. GPU buffer publication stays on this thread.
    pub(super) fn edit_builder(&self) -> Option<EditBuilder> {
        Some(EditBuilder {
            window: self.window.clone()?,
            previous: self.overlay.clone(),
        })
    }

    pub(super) fn stage_edit(&mut self, edit: PreparedInitialWindow) {
        self.staged_edit = Some(edit);
    }

    pub fn new(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        module: &wgpu::ShaderModule,
        seed: u64,
        karst: bool,
        config: NativeLatticeConfig,
        extent: [u32; 2],
        flora: Option<crate::module_flora::ModuleFlora>,
    ) -> Self {
        let compute_pixels = screen_reserve(device, extent);
        let NativeLatticeConfig {
            beams,
            compute,
            detailed,
            ..
        } = config;
        let pipeline =
            |entry: &str, constants: &std::collections::HashMap<String, f64>, bindings: &[u32]| {
                let entries = bindings
                    .iter()
                    .map(|&binding| wgpu::BindGroupLayoutEntry {
                        binding,
                        visibility: wgpu::ShaderStages::COMPUTE,
                        ty: if binding == 40 {
                            detail_binding()
                        } else {
                            wgpu::BindingType::Buffer {
                                ty: if matches!(binding, 0 | 32 | 59) {
                                    wgpu::BufferBindingType::Uniform
                                } else {
                                    wgpu::BufferBindingType::Storage {
                                        read_only: !matches!(binding, 37 | 39 | 51 | 57 | 58 | 70),
                                    }
                                },
                                has_dynamic_offset: false,
                                min_binding_size: None,
                            }
                        },
                        count: None,
                    })
                    .collect::<Vec<_>>();
                let resources = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                    label: Some(entry),
                    entries: &entries,
                });
                let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                    label: Some(entry),
                    bind_group_layouts: &[&resources],
                    push_constant_ranges: &[],
                });
                device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                    label: Some(entry),
                    layout: Some(&layout),
                    module,
                    entry_point: Some(entry),
                    compilation_options: wgpu::PipelineCompilationOptions {
                        constants,
                        ..Default::default()
                    },
                    cache: None,
                })
            };
        let (detail, detail_bytes) = detail_texture(device, queue, detailed, config.flora);
        let local = detailed
            && compute
            && std::env::var_os("FRONTIER_NATIVE_COLUMN_CACHE").is_none_or(|v| v != "0");
        // Both supported sizes fit a single storage binding on our target adapter.
        let local_side = match std::env::var("FRONTIER_NATIVE_COLUMN_SIDE").as_deref() {
            Ok("1024") => 1024u32,
            Ok("2048") => 2048u32,
            _ if karst => 2048u32,
            _ => 1024u32,
        };
        let local_hierarchy = local
            && std::env::var_os("FRONTIER_NATIVE_COLUMN_HIERARCHY").is_none_or(|v| v != "0");
        let mut local_constants = config.shader_constants();
        let wet_cache = std::env::var_os("FRONTIER_NATIVE_WET_CACHE").is_none_or(|v| v != "0");
        local_constants.insert("LOCAL_SPARSE".to_owned(), f64::from(u32::from(
            crate::woodland_volume::render_option("FRONTIER_LOCAL_SPARSE", true))));
        local_constants.insert("LOCAL_STAY".to_owned(), f64::from(u32::from(
            crate::woodland_volume::render_option("FRONTIER_LOCAL_STAY", true))));
        local_constants.insert("LOCAL_WET".to_owned(), f64::from(u32::from(wet_cache)));
        local_constants.insert("LOCAL_SIDE".to_owned(), f64::from(local_side));
        local_constants.insert("LOCAL_HIERARCHY".to_owned(), f64::from(u32::from(local_hierarchy)));
        let airframe = compute && std::env::var_os("FRONTIER_COCKPIT_OCCLUSION").is_none_or(|v| v != "0");
        let mut far_constants = config.shader_constants();
        far_constants.insert("LATTICE_DETAIL_TILE_X".to_owned(), f64::from(config.far_tile_width));
        far_constants.insert("LATTICE_DRY_TUNING".to_owned(), f64::from(config.far_dry_tuning));
        let mut airframe_constants = far_constants.clone();
        airframe_constants.insert("LATTICE_AIRFRAME".to_owned(), 1.);
        let mut airframe_local_constants = local_constants.clone();
        airframe_local_constants.insert("LATTICE_AIRFRAME".to_owned(), 1.);
        let ray_queue_budget = std::env::var("FRONTIER_NATIVE_RAY_QUEUE")
            .ok()
            .and_then(|value| value.parse::<u32>().ok())
            .unwrap_or_default()
            .min(8192);
        let queue_bytes = 8 + u64::from(compute_pixels) * 48;
        let queue_fits = queue_bytes <= device.limits().max_buffer_size
            && queue_bytes <= u64::from(device.limits().max_storage_buffer_binding_size);
        let ray_queue = (compute && detailed && config.split && ray_queue_budget != 0 && queue_fits).then(|| {
            // WGSL aligns the records to 8 bytes. Allow for count and padding.
            let entries = device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("native ray continuation queue"),
                size: queue_bytes,
                usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            let indirect = device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("native ray continuation dispatch"),
                size: 12,
                usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::INDIRECT,
                mapped_at_creation: false,
            });
            let prepare = pipeline("lattice_queue_prepare_dispatch", &HashMap::new(), &[57, 58]);
            let prepare_bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("native ray queue dispatch resources"),
                layout: &prepare.get_bind_group_layout(0),
                entries: &[
                    wgpu::BindGroupEntry { binding: 57, resource: entries.as_entire_binding() },
                    wgpu::BindGroupEntry { binding: 58, resource: indirect.as_entire_binding() },
                ],
            });
            let mut constants = local_constants.clone();
            constants.insert("LATTICE_QUEUE_BUDGET".to_owned(), f64::from(ray_queue_budget));
            let mut queue_far = far_constants.clone();
            queue_far.insert("LATTICE_QUEUE_BUDGET".to_owned(), f64::from(ray_queue_budget));
            let primary = pipeline("lattice_queue_primary", &queue_far, &[0, 32, 33, 34, 35, 36, 39, 40, 59, 57]);
            let local_primary = local.then(|| {
                pipeline("lattice_queue_local_primary", &constants, &[0, 32, 33, 34, 35, 36, 39, 40, 59, 50, 57])
            });
            let mut resume_constants = far_constants.clone();
            resume_constants.insert("LATTICE_RESUME".to_owned(), 1.);
            let resume = pipeline("lattice_queue_resume", &resume_constants, &[0, 32, 33, 34, 35, 36, 39, 40, 59, 57]);
            resume_constants.insert("LATTICE_DRY_TUNING".to_owned(), f64::from(config.dry_tuning));
            let resume_local = pipeline("lattice_queue_resume", &resume_constants, &[0, 32, 33, 34, 35, 36, 39, 40, 59, 57]);
            NativeRayQueue {
                budget: ray_queue_budget, entries, indirect, primary, local_primary, prepare, resume, resume_local,
                prepare_bind, primary_bind: None, local_bind: None, resume_bind: None, resume_local_bind: None,
            }
        });
        let broad_sweep = (compute && detailed && SIDE <= 2048
            && std::env::var_os("FRONTIER_NATIVE_BROAD_SWEEP").is_none_or(|v| v != "0"))
            .then(|| {
                let shared = flora.as_ref()
                    .map(crate::module_flora::ModuleFlora::placement_scratch)
                    .filter(|buffer| buffer.size() >= 4 * u64::from(compute_pixels))
                    .filter(|_| config.split
                        && std::env::var_os("FRONTIER_NATIVE_PATCH_SWEEP").is_none_or(|v| v != "0"));
                let layout = [0, 32, 33, 34, 35, 36, 39, 40, 59];
                let test_layout = [0, 32, 33, 34, 35, 36, 39, 40, 59, 70];
                let mut scan_constants = far_constants.clone();
                let scan_proof = shared.is_some()
                    && std::env::var_os("FRONTIER_NATIVE_SCAN_PROOF").is_none_or(|v| v != "0");
                if scan_proof {
                    scan_constants.insert("LATTICE_SCAN_PROOF".to_owned(), 1.);
                }
                let scan = if shared.is_some() {
                    scan_constants.insert("LATTICE_SCAN_PATCHES".to_owned(), 1.);
                    pipeline("lattice_scan_patches", &scan_constants, &test_layout)
                } else {
                    scan_constants.insert("LATTICE_BROAD_ONLY".to_owned(), 1.);
                    pipeline("lattice_visibility", &scan_constants, &layout)
                };
                let mut refine_constants = far_constants.clone();
                refine_constants.insert("LATTICE_BROAD_RESUME".to_owned(), 1.);
                refine_constants.insert("LATTICE_CONTINUE_PATCHES".to_owned(), f64::from(shared.is_some()));
                if scan_proof {
                    refine_constants.insert("LATTICE_LONG_SCAN_RESUME".to_owned(), 1.);
                }
                let tests = shared.map(|scratch| NativePatchTests {
                    second_patch: scratch.clone(),
                    pipeline: pipeline("lattice_test_patches", &far_constants, &test_layout),
                    bind: None,
                });
                NativeBroadSweep {
                    scan,
                    refine: pipeline("lattice_visibility", &refine_constants, &layout),
                    bindings: None,
                    tests,
                }
            });
        // Keep scheduling and binding eligibility based on the original
        // device limits. Only the physical storage starts at the current size.
        // A continuation queue keeps its matching fixed-capacity hit buffer.
        let compute_pixels = if compute && ray_queue.is_none() {
            screen_allocation(extent, compute_pixels)
        } else {
            compute_pixels
        };
        let wave_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("local native water surface"),
            size: (crate::voxel_waves::REGIONS * crate::voxel_waves::SIDE.pow(2)).max(crate::play_water::WAVE_SIDE.pow(2) * std::mem::size_of::<f32>()) as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let flow_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("flowing native water columns and bounds"),
            size: (crate::spillway::MAX_FLOW_WORDS * size_of::<u32>()) as u64,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        Self {
            broad_sweep,
            window: None,
            initial_window: None,
            staged_edit: None,
            overlay: None,
            edit_arena: None,
            ray_queue,
            wave_buffer,
            flow_buffer,
            surf: Default::default(),
            flow_frame: Default::default(),
            wave_frame: Default::default(),
            water_frame: Default::default(),
            wake_keys:Default::default(),
            wake_version:Default::default(),
            ocean: Default::default(),
            boat: Default::default(),
            encoded_ocean_limit: Default::default(),
            encoded_water: Default::default(),
            visibility_rect: Default::default(),
            wet_cache,
            water_only: Default::default(),
            fluid_local_repair: crate::woodland_volume::render_option(
                "FRONTIER_NATIVE_FLUID_REPAIR",
                true,
            ),
            solid_local_repair: crate::woodland_volume::render_option("FRONTIER_NATIVE_SOLID_REPAIR", true),
            pending_edits: Default::default(),
            edit_repair_frames: Default::default(),
            water_local_repair: std::env::var_os("FRONTIER_WATER_LOCAL_REPAIR")
                .is_none_or(|v| v != "0"),
            pending: None,
            async_window_upload: std::env::var_os("FRONTIER_NATIVE_ASYNC_WINDOW").is_none_or(|v| v != "0"),
            view: device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("native lattice view"),
                size: std::mem::size_of::<View>() as u64,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }),
            prefix: screen_prefix(device, if beams { prefix_entries(extent, config.beam_width) } else { 1 }),
            beam_pipeline: beams.then(|| {
                pipeline(
                    "lattice_find_prefix",
                    &HashMap::from([
                        ("LATTICE_BEAM_WIDTH".to_owned(), f64::from(config.beam_width)),
                        ("LATTICE_BEAM_TAIL".to_owned(), f64::from(u32::from(
                            local && ray_queue_budget == 0
                                && crate::woodland_volume::render_option("FRONTIER_NATIVE_BEAM_TAIL", true)
                        ))),
                    ]),
                    &[0, 32, 34, 35, 37],
                )
            }),
            airframe_copy: airframe.then(|| {
                device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                    label: Some("native opaque airframe limits"), layout: None, module,
                    entry_point: Some("lattice_copy_airframe"), compilation_options: Default::default(), cache: None,
                })
            }),
            airframe_trace: airframe.then(|| pipeline("lattice_visibility", &airframe_constants, &[0,32,33,34,35,36,39,40,59])),
            airframe_local_trace: (airframe && local).then(|| pipeline("local_visibility", &airframe_local_constants, &[0,32,33,34,35,36,39,40,59,50])),
            airframe_active: Default::default(),
            airframe_frames: Default::default(),
            encoded_with_airframe: Default::default(),
            results: screen_hits(device, if compute { compute_pixels } else { 1 }),
            compute_pixels,
            detail,
            detail_bytes,
            config,
            beam_bind: None,
            visibility: compute.then(|| {
                pipeline(
                    "lattice_visibility",
                    &far_constants,
                    &[0, 32, 33, 34, 35, 36, 39, 40, 59],
                )
            }),
            resolve: (compute && config.split).then(|| {
                pipeline(
                    "lattice_resolve",
                    &config.shader_constants(),
                    &[0, 32, 33, 34, 35, 36, 39, 40, 59],
                )
            }),
            visibility_bind: None,
            local_side,
            local_columns: local.then(|| {
                device.create_buffer(&wgpu::BufferDescriptor {
                    label: Some("local exact columns and block roofs"),
                    size: (if karst {8} else {4}) * u64::from(local_side.pow(2) + (local_side / 8).pow(2)
                        + if local_hierarchy {(local_side / 32).pow(2)+(local_side / 128).pow(2)} else {0}),
                    usage: wgpu::BufferUsages::STORAGE,
                    mapped_at_creation: false,
                })
            }),
            local_build: local
                .then(|| pipeline("local_build", &local_constants, &[32, 33, 34, 35, 40, 51, 59])),
            local_reduce: local_hierarchy.then(|| pipeline(
                "local_reduce_roofs", &HashMap::from([("LOCAL_SIDE".to_owned(), f64::from(local_side))]), &[32,51])),
            local_trace: local.then(|| {
                pipeline(
                    "local_visibility",
                    &local_constants,
                    &[0, 32, 33, 34, 35, 36, 39, 40, 59, 50],
                )
            }),
            local_build_bind: None,
            local_reduce_bind: None,
            local_trace_bind: None,
            local_key: std::cell::Cell::new(None),
            prepared_local: std::cell::Cell::new(None),
            wet_local: std::cell::Cell::new(false),
            dirty_local: std::cell::Cell::new(None),
            resolve_bind: None,
            buffers: None,
            revision: None,
            seed: native_lattice::relief_seed(seed),
            wind_strike: (seed & 2) as i32,
            publications: 0,
            generated: 0,
            edited: 0,
            cover_enabled: false,
            frame: std::cell::Cell::new(None),
            encoded: std::cell::Cell::new(None),
            audit_hits: std::env::var_os("FRONTIER_NATIVE_AUDIT_HITS").is_some_and(|v| v != "0"),
            flora_dirty: Default::default(),
            frame_reuse: std::env::var_os("FRONTIER_NATIVE_FRAME_REUSE").is_none_or(|v| v != "0"),
            reused_frames: std::cell::Cell::new(0),
            flora,
        }
    }

    pub(super) fn reserve_screen(&mut self, device: &wgpu::Device, extent: [u32; 2]) -> bool {
        if extent.contains(&0) { return false; }
        let mut grew = false;
        if self.config.beams {
            let entries = prefix_entries(extent, self.config.beam_width);
            if 4 * u64::from(entries) > self.prefix.size() {
                let capacity = entries.next_power_of_two();
                self.prefix = screen_prefix(device, capacity);
                grew = true;
                self.revision = None;
            }
        }
        if self.flora.as_mut().is_some_and(|flora| flora.reserve_screen(device, extent)) {
            grew = true;
            self.revision = None;
        }
        let requested = extent[0].saturating_mul(extent[1]);
        if !self.config.compute || requested <= self.compute_pixels
            || requested > NATIVE_SCREEN_LIMIT || self.ray_queue.is_some()
        {
            return grew;
        }
        // Grow once during a window resize. Publication will rebind the
        // current immutable world buffers alongside the new screen storage.
        let capacity = if requested <= MAX_COMPUTE_PIXELS {
            MAX_COMPUTE_PIXELS
        } else {
            screen_reserve(device, [NATIVE_SCREEN_LIMIT, 1])
        };
        if capacity < requested || self.broad_sweep.as_ref()
            .and_then(|sweep| sweep.tests.as_ref())
            .is_some_and(|tests| tests.second_patch.size() < 4 * u64::from(capacity))
        {
            return grew;
        }
        self.results = screen_hits(device, capacity);
        self.compute_pixels = capacity;
        self.revision = None;
        true
    }

    pub(super) fn controls_for_chart(&self, world: &World) -> Option<&Window> {
        self.overlay.as_ref()
            .filter(|overlay| overlay.source.shares_terrain_source_lineage(world))
            .and(self.window.as_deref())
    }

    pub(super) fn controls_for_horizon(&self) -> Option<Arc<Window>> {
        if self.config.detailed { self.window.clone() } else { None }
    }

    pub fn update(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        world: &World,
        camera: Camera,
        rolling_view: &wgpu::Buffer,
        native_view: &wgpu::Buffer,
        woodland_shadow: &crate::aircraft_shadow::AircraftShadow,
    ) -> Result<bool> {
        let xz = camera.position.xz().to_array();
        let (origin, support, far) = window_target(camera, self.flora.is_some())?;
        if let Some(flora) = &mut self.flora {
            if flora.reserve_distance(device, camera.far) {
                if let Some(tests) = self.broad_sweep.as_mut().and_then(|s| s.tests.as_mut()) {
                    tests.second_patch = flora.placement_scratch().clone();
                }
                self.revision = None;
            }
        }
        let terrain = world.fbm_terrain().unwrap();
        let mut ready = None;
        let mut initial_overlay = None;
        if let Some(initial) = self.initial_window.take().filter(|initial| {
            initial.window.origin == origin && initial.window.support == support
                && initial.overlay.compatible(world)
                && initial.overlay.source.revision() == world.revision()
        }) {
            ready = Some(initial.window);
            initial_overlay = Some(initial.overlay);
        }
        let mut prepared = None;
        let mut stale = None;
        if self.pending.as_ref().is_some_and(JoinHandle::is_finished) {
            let next = self
                .pending
                .take()
                .unwrap()
                .join()
                .map_err(|_| "native lattice worker panicked")?;
            if next.window.covers(xz, far) {
                if let Some(gpu) = next.gpu {
                    if gpu.matches(world) {
                        prepared = Some(gpu);
                    } else if gpu.overlay.compatible(world) {
                        stale = Some((gpu.controls, gpu.overlay));
                    }
                }
                ready = Some(next.window);
            }
        }
        if ready.is_none() && self.window.as_ref().is_none_or(|w| !w.covers(xz, far)) {
            ready = Some(Arc::new(Window::sample(
                terrain,
                origin,
                self.window.as_deref(),
                self.config.flora,
                self.config.habitat_roofs,
                (self.config.dry_tuning | self.config.far_dry_tuning) & 8 != 0,
                support.clone(),
            )));
        }
        let fresh = ready.is_some();
        if let Some(ready) = ready {
            self.publications += 1;
            self.generated += ready.generated;
            self.window = Some(ready);
        }
        let window = self.window.as_ref().unwrap();
        if self.pending.is_none() && window.origin != origin {
            let terrain = terrain.clone();
            let previous = Arc::clone(window);
            let previous_overlay = self.overlay.clone();
            let config = self.config;
            let staging = self.async_window_upload.then(|| (device.clone(), world.clone()));
            self.pending = Some(std::thread::spawn(move || {
                let window = Arc::new(Window::sample(
                    &terrain,
                    origin,
                    Some(&previous),
                    config.flora,
                    config.habitat_roofs,
                    (config.dry_tuning | config.far_dry_tuning) & 8 != 0,
                    support,
                ));
                // Natural rock columns are deterministic and expensive to expand.
                // Prepare the GPU buffers from the same immutable source snapshot
                // while the active window still covers the camera.
                let gpu = staging.map(|(device, source)| {
                    let overlay = Arc::new(window.build_overlay(&source, previous_overlay.as_deref()));
                    let (roofs, edits, edited_patches, arena) = window.upload_overlay(&device, &overlay);
                    PreparedBuffers {
                        overlay,
                        arena,
                        controls: window.upload_controls(&device),
                        roofs,
                        edits,
                        edited_patches,
                    }
                });
                PreparedWindow { window, gpu }
            }));
        }
        // A recenter, another physics edit or a change to the source invalidates
        // the worker result. Never upload rows in the wrong coordinate frame.
        if let Some(edit) = self.staged_edit.take().filter(|edit| {
            !fresh
                && Arc::ptr_eq(window, &edit.window)
                && edit.overlay.compatible(world)
                && edit.overlay.source.revision() == world.revision()
        }) {
            initial_overlay = Some(edit.overlay);
        }
        let cover_enabled = world.module_flora_enabled();
        if fresh || self.revision != Some(world.revision()) || self.cover_enabled != cover_enabled {
            let (controls, roofs, edits, edited, overlay, arena) = if let Some(prepared) = prepared {
                (
                    prepared.controls,
                    prepared.roofs,
                    prepared.edits,
                    prepared.edited_patches,
                    prepared.overlay,
                    prepared.arena,
                )
            } else {
                // A racing edit invalidates the prepared GPU overlay. Its
                // controls and unchanged patches still belong to this window.
                let previous = stale
                    .as_ref()
                    .map(|(_, data)| data.as_ref())
                    .or(self.overlay.as_deref());
                let overlay = initial_overlay
                    .unwrap_or_else(|| Arc::new(window.build_overlay(world, previous)));
                let updated = match (&self.edit_arena, &self.overlay, &self.buffers) {
                    (Some(arena), Some(previous), Some(buffers))
                        if !fresh && previous.compatible(world) =>
                    {
                        arena.update(window, queue, buffers, previous, &overlay)
                    }
                    _ => None,
                };
                let (roofs, edits, count, arena) = if let Some(arena) = updated {
                    let [_, roofs, edits] = self.buffers.as_ref().unwrap();
                    (roofs.clone(), edits.clone(), overlay.patches.len(), Some(arena))
                } else {
                    window.upload_overlay(device, &overlay)
                };
                let controls = if let Some((old_controls, _)) = stale {
                    old_controls
                } else if fresh {
                    window.upload_controls(device)
                } else {
                    self.buffers.as_ref().unwrap()[0].clone()
                };
                (controls, roofs, edits, count, overlay, arena)
            };
            let previous = self.overlay.as_deref();
            let reuse_caches = crate::woodland_volume::render_option("FRONTIER_REUSE_NATIVE_EDITS", true);
            let retain_sites = reuse_caches && !fresh && self.revision.is_some()
                && previous.is_some_and(|prior| prior.compatible(world));
            let reuse_edits = reuse_caches && self.revision.is_some() && previous.is_some_and(|prior|
                prior.source.shares_source_lineage(world) && prior.source.shares_terrain_edits(world));
            if !retain_sites {
                self.local_key.set(None);
                self.dirty_local.set(None);
            } else if let (Some((center,_)),Some(prior))=(self.local_key.get(), previous) {
                if let Some(mut rect) = overlay.changed_local_coverage(prior,center,self.local_side) {
                    if let Some(old)=self.dirty_local.get() {
                        rect=[rect[0].min(old[0]),rect[1].min(old[1]),rect[2].max(old[2]),rect[3].max(old[3])];
                    }
                    self.dirty_local.set(Some(rect));
                }
            }
            let retain_view = retain_sites
                && self.frame_reuse
                && !self.audit_hits
                && self.encoded.get().is_some();
            let repair = if retain_view && self.water_local_repair && self.ray_queue.is_none() {
                previous.and_then(|prior| {
                    if reuse_edits && self.fluid_local_repair {
                        overlay.fluid_bounds(prior)
                    } else if !reuse_edits && self.solid_local_repair {
                        overlay.solid_bounds(prior)
                    } else {
                        None
                    }
                })
            } else {
                None
            };
            let retain_ground = repair.is_none()
                && retain_view
                && previous.is_some_and(|prior| prior.can_retain_ground(&overlay));
            self.overlay = Some(overlay);
            self.edit_arena = arena;
            let buffers = [controls, roofs, edits];
            // Resizing the screen or replacing placement scratch resets revision.
            // In-place queue writes preserve every bind group's backing buffer.
            let rebind = !retain_sites || self.buffers.as_ref() != Some(&buffers);
            if rebind {
                self.bind_visibility(device, rolling_view, &buffers);
            }
            if let Some(flora) = &mut self.flora {
                flora.publish(
                    device,
                    queue,
                    world,
                    rolling_view,
                    &self.view,
                    &buffers[0],
                    &buffers[1],
                    &buffers[2],
                    &self.detail,
                    &self.results,
                    native_view,
                    woodland_shadow,
                    reuse_edits,
                    retain_sites,
                    rebind,
                )?;
            }
            self.buffers = Some(buffers);
            self.revision = Some(world.revision());
            self.cover_enabled = cover_enabled;
            self.edited = edited;
            if let Some(bounds) = repair {
                if !reuse_edits {
                    self.flora_dirty.set(true);
                }
                // Multiple publications can precede a single encoded frame.
                let union = self
                    .pending_edits
                    .get()
                    .map_or(bounds, |old| bounds.include(old));
                self.pending_edits.set(Some(union));
            } else if retain_ground {
                self.flora_dirty.set(true);
            } else {
                self.pending_edits.set(None);
                self.encoded.set(None);
            }
            return Ok(rebind);
        }
        Ok(false)
    }

    fn bind_visibility(
        &mut self,
        device: &wgpu::Device,
        rolling_view: &wgpu::Buffer,
        buffers: &[wgpu::Buffer; 3],
    ) {
        let [controls, roofs, edits] = buffers;
        self.beam_bind = self.beam_pipeline.as_ref().map(|pipeline| {
            device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("native lattice beam resources"),
                layout: &pipeline.get_bind_group_layout(0),
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: rolling_view.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 32,
                        resource: self.view.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 34,
                        resource: roofs.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 35,
                        resource: edits.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 37,
                        resource: self.prefix.as_entire_binding(),
                    },
                ],
            })
        });
        let visibility_resources = |pipeline: &wgpu::ComputePipeline, local: bool, queue_buffer: Option<&wgpu::Buffer>, next_patch: Option<&wgpu::Buffer>| {
            let layout = pipeline.get_bind_group_layout(0);
            let buffers = [
                (0, rolling_view),
                (32, &self.view),
                (33, controls),
                (34, roofs),
                (35, edits),
                (36, &self.prefix),
                (39, &self.results),
                (59, &self.wave_buffer),
            ];
            let mut resources = buffers
                .into_iter()
                .map(|(binding, buffer)| wgpu::BindGroupEntry {
                    binding,
                    resource: buffer.as_entire_binding(),
                })
                .collect::<Vec<_>>();
            if local {
                resources.push(wgpu::BindGroupEntry {
                    binding: 50,
                    resource: self.local_columns.as_ref().unwrap().as_entire_binding(),
                });
            }
            if let Some(queue_buffer) = queue_buffer {
                resources.push(wgpu::BindGroupEntry {
                    binding: 57,
                    resource: queue_buffer.as_entire_binding(),
                });
            }
            if let Some(next_patch) = next_patch {
                resources.push(wgpu::BindGroupEntry { binding: 70, resource: next_patch.as_entire_binding() });
            }
            resources.push(wgpu::BindGroupEntry {
                binding: 40,
                resource: wgpu::BindingResource::TextureView(&self.detail),
            });
            device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("native lattice visibility resources"),
                layout: &layout,
                entries: &resources,
            })
        };
        if let Some(sweep) = &mut self.broad_sweep {
            let patch = sweep.tests.as_ref().map(|tests| &tests.second_patch);
            sweep.bindings = Some([
                visibility_resources(&sweep.scan, false, None, patch),
                visibility_resources(&sweep.refine, false, None, None),
            ]);
            if let Some(tests) = &mut sweep.tests {
                tests.bind = Some(visibility_resources(&tests.pipeline, false, None, Some(&tests.second_patch)));
            }
        }
        self.visibility_bind = self
            .visibility
            .as_ref()
            .map(|p| visibility_resources(p, false, None, None));
        self.resolve_bind = self
            .resolve
            .as_ref()
            .map(|p| visibility_resources(p, false, None, None));
        self.local_trace_bind = self
            .local_trace
            .as_ref()
            .map(|p| visibility_resources(p, true, None, None));
        if let Some(queue) = &mut self.ray_queue {
            queue.primary_bind = Some(visibility_resources(&queue.primary, false, Some(&queue.entries), None));
            queue.local_bind = queue.local_primary.as_ref()
                .map(|p| visibility_resources(p, true, Some(&queue.entries), None));
            queue.resume_bind = Some(visibility_resources(&queue.resume, false, Some(&queue.entries), None));
            queue.resume_local_bind = Some(visibility_resources(&queue.resume_local, false, Some(&queue.entries), None));
        }
        self.local_build_bind = self.local_build.as_ref().map(|p| {
            device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("build exact near columns"),
                layout: &p.get_bind_group_layout(0),
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 32,
                        resource: self.view.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 33,
                        resource: controls.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 34,
                        resource: roofs.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 35,
                        resource: edits.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 40,
                        resource: wgpu::BindingResource::TextureView(&self.detail),
                    },
                    wgpu::BindGroupEntry {
                        binding: 51,
                        resource: self.local_columns.as_ref().unwrap().as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 59,
                        resource: self.wave_buffer.as_entire_binding(),
                    },
                ],
            })
        });
        self.local_reduce_bind = self.local_reduce.as_ref().map(|p| {
            device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("local exact cache parent bounds"),
                layout: &p.get_bind_group_layout(0),
                entries: &[
                    wgpu::BindGroupEntry { binding: 32, resource: self.view.as_entire_binding() },
                    wgpu::BindGroupEntry {
                        binding: 51,
                        resource: self.local_columns.as_ref().unwrap().as_entire_binding(),
                    },
                ],
            })
        });
    }

    // Project the frustum onto the horizontal plane. A camera looking
    // vertically can cover every azimuth, in which case the planes are zero.
    fn plant_planes(camera: Camera, size: [u32; 2]) -> [f32; 4] {
        let forward = camera.direction();
        let right = forward.cross(camera.view_up()).normalize();
        let up = right.cross(forward).normalize();
        let scale = (camera.fov_y.to_radians() * 0.5).tan();
        let dx = right.xz() * (scale * size[0] as f32 / size[1].max(1) as f32);
        let dy = up.xz() * scale;
        let axis = forward.xz().normalize_or_zero();
        let lateral = axis.perp();
        let mut min = f32::INFINITY;
        let mut max = f32::NEG_INFINITY;
        for v in [
            forward.xz() - dx - dy,
            forward.xz() - dx + dy,
            forward.xz() + dx - dy,
            forward.xz() + dx + dy,
        ] {
            let along = v.dot(axis);
            if along <= 0.001 {
                return [0.; 4];
            }
            let slope = v.dot(lateral) / along;
            min = min.min(slope);
            max = max.max(slope);
        }
        let left = (lateral - min * axis).normalize();
        let right = (max * axis - lateral).normalize();
        [left.x, left.y, right.x, right.y]
    }

    pub fn update_waves(&self, queue: &wgpu::Queue, waves: Option<&crate::play_water::Waves>) {
        let next = waves.filter(|w| w.active());
        let frame = next.map(|w| (w.frame(), w.meters(), w.stage(), w.grade()));
        if self.wave_frame.replace(frame) == frame { return; }
        if let Some(waves) = next {
            queue.write_buffer(&self.wave_buffer, 0, bytemuck::cast_slice(waves.values()));
        }
    }

    pub(crate) fn update_voxel_water(&self, queue: &wgpu::Queue, surface: Option<&crate::voxel_waves::Surface>) {
        let mut active=surface.into_iter().flat_map(|s|s.regions());
        let slots: [_; crate::voxel_waves::REGIONS] = std::array::from_fn(|_| active.next());
        let keys=slots.map(|s|s.and_then(|r|r.frame()).map(|(g,b,_)|(g,b)));
        let previous=self.wake_keys.replace(keys);
        if previous==keys {return;}
        let version=self.wake_version.get().wrapping_add(1);
        self.wake_version.set(version);
        let envelope=keys.into_iter().flatten().map(|(_,b)|b)
            .reduce(crate::voxel_waves::Bounds::include);
        self.water_frame.set(envelope.map(|bounds|(version,bounds)));
        for (i,slot) in slots.into_iter().enumerate(){
            let Some(s)=slot else{continue};
            if previous[i]==keys[i] {continue}
            let mut bytes = [0u8; crate::voxel_waves::SIDE.pow(2)];
            s.pack_surface(&mut bytes);
            queue.write_buffer(&self.wave_buffer, (i*bytes.len())as u64, &bytes);
        }
    }

    pub(crate) fn update_flow_water(&self, queue: &wgpu::Queue, water: Option<&crate::water_voxels::WaterVoxels>, shore: Option<&crate::shore::Shore>) {
        self.surf.set(shore.is_some());
        let frame = shore.map(crate::shore::Shore::flow_columns).or_else(|| water.map(crate::water_voxels::WaterVoxels::flow_columns)).filter(|(_, _, words)| !words.is_empty());
        let key = frame.map(|(version, maps, _)| (version, maps));
        if self.flow_frame.replace(key) != key {
            if let Some((_, _, words)) = frame {
                queue.write_buffer(&self.flow_buffer, 0, bytemuck::cast_slice(words));
            }
        }
    }

    pub fn prepare(&self, queue: &wgpu::Queue, camera: Camera, size: [u32; 2], vegetation: bool, submerged: bool) {
        let plant_planes = Self::plant_planes(camera, size);
        let frame = NativeFrame {
            camera,
            size,
            plant_planes,
            vegetation,
        };
        self.frame.set(Some(frame));
        let previous_water = self.encoded_water.get();
        let water = self.water_frame.get();
        let [width, height] = size;
        let edits = self.pending_edits.get();
        let bounds = [previous_water.map(|v| v.1), water.map(|v| v.1)];
        let ocean = self.ocean.get();
        // Include old crests in the repair bounds during wind decay.
        let sea_limit = ocean.limit().max(self.encoded_ocean_limit.get());
        let moving_sea = sea_limit > 0;
        let water_only = self.water_local_repair
            && self.frame_reuse
            && self.ray_queue.is_none()
            && !self.encoded_with_airframe.get()
            && Some(frame) == self.encoded.get()
            && !self.airframe_active.get()
            && !self.audit_hits
            && (moving_sea || previous_water != water || edits.is_some())
            && width.saturating_mul(height) <= self.compute_pixels;
        self.water_only.set(water_only);
        let widths = [self.config.tile_width, self.config.far_tile_width];
        let alignment = [widths[0].max(widths[1]), self.config.group_threads / widths[0].min(widths[1])];
        let visibility_edits = if water_only && edits.is_some() {
            water_visibility_rect(camera, size, [None, None, edits], alignment)
        } else {
            [0; 4]
        };
        let rect = if water_only && !moving_sea {
            water_visibility_rect(camera, size, [bounds[0], bounds[1], edits], alignment)
        } else {
            [0, 0, width, height]
        };
        self.visibility_rect.set(rect);
        let (mut wave_min, mut wave_max) = (glam::DVec3::splat(f64::INFINITY), glam::DVec3::splat(f64::NEG_INFINITY));
        if water_only {
            if moving_sea {
                // A local splash rides on the crest, so its reach adds to
                // the ocean envelope in both the old and new frames.
                let local = bounds.into_iter().flatten()
                    .filter(|b| b.min[1] <= 0 && b.max[1] >= 0)
                    .map(|b| b.rise.max(b.fall)).max().unwrap_or(0);
                let r = f64::from(sea_limit + local) * VOXEL_SIZE;
                wave_min = glam::DVec3::new(-1e8, -r-camera.position.y, -1e8);
                wave_max = glam::DVec3::new(1e8, r-camera.position.y, 1e8);
            }
            for b in bounds.into_iter().flatten() {
                let origin = glam::DVec3::new(b.origin[0] as f64, 0., b.origin[1] as f64);
                let world_delta = origin * VOXEL_SIZE - camera.position;
                wave_min = wave_min.min(world_delta + glam::DVec3::from_array(b.min.map(f64::from)) * VOXEL_SIZE);
                wave_max = wave_max.max(world_delta + glam::DVec3::from_array(b.max.map(f64::from)) * VOXEL_SIZE);
            }
        }
        let [x, z] = self.window.as_ref().unwrap().origin;
        let eye = [
            camera.position.x / VOXEL_SIZE - x as f64,
            camera.position.z / VOXEL_SIZE - z as f64,
        ];
        let cell = eye.map(f64::floor);
        let patch = cell.map(|v| (v as i32).div_euclid(128));
        // Wider views use the general solver that previously drew them
        // directly. The local cache can differ at grazing grass contacts.
        let key = self.local_columns.as_ref().filter(|_| {
            size[0].saturating_mul(size[1]) <= MAX_COMPUTE_PIXELS
        }).and_then(|_| {
            let window = self.window.as_ref()?;
            // At most four aligned hierarchy nodes cover the entire local window.
            let span = self.local_side as usize / 128;
            let half = span as i32 / 2;
            let width = SIDE / span;
            let base = roof_offset(width);
            let mut roof = i32::MIN;
            for z in [patch[1] - half, patch[1] + half - 1] {
                for x in [patch[0] - half, patch[0] + half - 1] {
                    if !(0..SIDE as i32).contains(&x) || !(0..SIDE as i32).contains(&z) {
                        return None;
                    }
                    roof = roof
                        .max(window.roofs[base + (z as usize / span) * width + x as usize / span]);
                }
            }
            (camera.position.y < f64::from(roof) * VOXEL_SIZE + 32.).then_some((patch, vegetation))
        });
        // Retain dry toroidal slots. Include all local wet tiles even on
        // the last still frame after a ripple or distant crest disappears.
        let mut wet_tiles = [[0u32;4];2];
        if let Some(([cx, cz], _)) = key.filter(|_| self.wet_cache) {
            let window = self.window.as_ref().unwrap();
            let half = self.local_side as i32 / 256;
            // Read the source tags, since packed roof classification can be
            // disabled independently. The key above guarantees all corners
            // of this cache window are inside the terrain controls.
            let stride = SIDE + 1;
            for z in cz - half..cz + half {
                for x in cx - half..cx + half {
                    let i = z as usize * stride + x as usize;
                    let tags = &window.controls[i..=i + stride + 1];
                    if (tags[0][1] | tags[1][1] | tags[stride][1] | tags[stride + 1][1]) & WET != 0 {
                        // Fixed row stride covers both the 8² and 16² windows.
                        let k = ((x - cx + half) + 16 * (z - cz + half)) as usize;
                        wet_tiles[k / 128][k / 32 % 4] |= 1 << (k % 32);
                    }
                }
            }
        }
        self.wet_local.set(wet_tiles != [[0;4];2]);
        self.prepared_local.set(key);
        let previous_origin = self
            .local_key
            .get()
            .filter(|(_, previous_flora)| *previous_flora == vegetation)
            .map_or([i32::MIN / 2; 2], |(p, _)| {
                p.map(|v| v * 128 - self.local_side as i32 / 2)
            });
        let data = View {
            ocean,
            boat: self.boat.get(),
            eye: [
                (camera.position.x - x as f64 * VOXEL_SIZE) as f32,
                camera.position.y as f32,
                (camera.position.z - z as f64 * VOXEL_SIZE) as f32,
                camera.far,
            ],
            origin: [x as i32, z as i32, self.seed as i32, self.wind_strike],
            // Low bit requests the audit. Remaining bits give optical rays
            // the side of the exact cache built for this frame, or zero.
            config: [SIDE as u32, ROOT, u32::from(vegetation), u32::from(self.audit_hits) |
                if key.is_some() && self.wet_cache && width.saturating_mul(height) <= self.compute_pixels {
                    self.local_side << 1
                } else { 0 }],
            eye_cell: [
                cell[0] as i32,
                cell[1] as i32,
                previous_origin[0],
                previous_origin[1],
            ],
            eye_fraction: [
                (eye[0] - cell[0]) as f32,
                (eye[1] - cell[1]) as f32,
                self.compute_pixels as f32,
                f32::from(submerged),
            ],
            plant_planes,
            waves: self.wave_frame.get().map_or([0.; 4], |(_, [x, z], stage, _)| [
                (x - camera.position.x) as f32, (z - camera.position.z) as f32, stage as f32, 1.,
            ]),
            wet_tiles,
            dirty_local: self.dirty_local.get().unwrap_or([0;4]),
            other_wakes:std::array::from_fn(|i| self.wake_keys.get()[i+1].map_or([0;4],|(_,b)|
                [(b.origin[0]-x)as i32,(b.origin[1]-z)as i32,1,0])),
            water_bounds: self.water_frame.get().map_or([0;4], |(_, b)| {
                let px=(b.origin[0]-x) as i32;
                let pz=(b.origin[1]-z) as i32;
                [px+b.min[0],pz+b.min[2],px+b.max[0],pz+b.max[2]]
            }),
            water_origin: self.water_frame.get().map_or([0;4], |(_,b)| [
                (b.origin[0]-x) as i32,(b.origin[1]-z) as i32,b.min[1],b.max[1],
            ]),
            visibility_rect: rect,
            // Inside this crop use only fresh beam proofs, even during ocean
            // animation. Outside it the usual stationary wave proof applies.
            visibility_edits,
            visibility_water_min: (wave_min - VOXEL_SIZE).as_vec3()
                .extend(f32::from(water_only && (moving_sea || previous_water != water))).to_array(),
            visibility_water_max: (wave_max + VOXEL_SIZE).as_vec3().extend(
                if self.surf.get() { 1. } else if crate::ocean::coastal() && ocean.limit() > 0 { 2. } else { 0. }
            ).to_array(),
            flowing_water: self.flow_frame.get().map_or([FlowView::zeroed(); crate::water_voxels::MAX_SOURCES], |(_, maps)| {
                maps.map(|map| FlowView {
                    bounds: [(map.origin[0]-x) as i32, (map.origin[1]-z) as i32, map.vertical[0], map.vertical[1]],
                    layout: map.layout,
                })
            }),
            wave_grade: self.water_frame.get().map_or_else(
                ||self.wave_frame.get().map_or([0.; 4], |(_, _, _, [x,z])| [x as f32,z as f32,0.,0.]),
                |(_,b)|[0.,0.,b.rise as f32 * 0.0625,b.fall as f32 * 0.0625],
            ),
        };
        queue.write_buffer(&self.view, 0, bytemuck::bytes_of(&data));
    }

    pub fn layout() -> [wgpu::BindGroupLayoutEntry; 10] {
        [32, 33, 34, 35, 36, 38, 40, 59, 73, 50].map(|binding| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: if binding == 40 {
                detail_binding()
            } else {
                wgpu::BindingType::Buffer {
                    ty: if binding == 32 || binding == 59 {
                        wgpu::BufferBindingType::Uniform
                    } else {
                        wgpu::BufferBindingType::Storage { read_only: true }
                    },
                    has_dynamic_offset: false,
                    min_binding_size: None,
                }
            },
            count: None,
        })
    }

    pub fn bindings(&self) -> [wgpu::BindGroupEntry<'_>; 10] {
        let [controls, roofs, edits] = self.buffers.as_ref().unwrap();
        let buffers = [
            &self.view,
            controls,
            roofs,
            edits,
            &self.prefix,
            &self.results,
        ];
        std::array::from_fn(|i| wgpu::BindGroupEntry {
            binding: [32, 33, 34, 35, 36, 38, 40, 59, 73, 50][i],
            resource: if i == 6 {
                wgpu::BindingResource::TextureView(&self.detail)
            } else if i == 7 {
                self.wave_buffer.as_entire_binding()
            } else if i == 8 {
                self.flow_buffer.as_entire_binding()
            } else if i == 9 {
                self.local_columns.as_ref().unwrap_or(&self.flow_buffer).as_entire_binding()
            } else {
                buffers[i].as_entire_binding()
            },
        })
    }

    pub fn select_airframe(&self, requested: bool, camera: Camera, size: [u32; 2]) -> bool {
        // Once the camera stops, assemble an unrestricted frame. It stays
        // reusable when a switch, door or the propeller moves independently.
        let moving = self.encoded.get().is_none_or(|v| v.camera != camera || v.size != size);
        let active = requested && moving && self.airframe_copy.is_some()
            && size[0].saturating_mul(size[1]) <= self.compute_pixels;
        self.airframe_active.set(active);
        active
    }

    pub fn copy_airframe(&self, device: &wgpu::Device, encoder: &mut wgpu::CommandEncoder,
                         depth: &wgpu::TextureView, size: [u32; 2]) {
        self.airframe_frames.set(self.airframe_frames.get() + 1);
        let pipeline = self.airframe_copy.as_ref().unwrap();
        let bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("opaque airframe depth"), layout: &pipeline.get_bind_group_layout(0),
            entries: &[
                wgpu::BindGroupEntry { binding: 39, resource: self.results.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 54, resource: wgpu::BindingResource::TextureView(depth) },
            ],
        });
        let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
            label: Some("limit native rays behind cockpit"), ..Default::default()
        });
        pass.set_pipeline(pipeline);
        pass.set_bind_group(0, &bind, &[]);
        pass.dispatch_workgroups(size[0].div_ceil(8), size[1].div_ceil(8), 1);
    }

    pub fn encode_frame(&self, encoder: &mut wgpu::CommandEncoder, width: u32, height: u32, timing: Option<&crate::gpu_probe::VegetationTiming>) {
        let frame = self.frame.get();
        let old_limit = self.encoded_ocean_limit.replace(self.ocean.get().limit());
        let same_water = self.encoded_water.replace(self.water_frame.get()) == self.water_frame.get();
        let [x, y, end_x, end_y] = self.visibility_rect.get();
        let flora_dirty = self.flora_dirty.replace(false);
        let edits_dirty = self.pending_edits.take().is_some();
        if edits_dirty && self.water_only.get() {
            self.edit_repair_frames.set(self.edit_repair_frames.get() + 1);
        }
        let reuse = !self
            .encoded_with_airframe
            .replace(self.airframe_active.get())
            && !self.airframe_active.get()
            && frame.is_some()
            && self.frame_reuse
            && frame == self.encoded.get()
            && ((!edits_dirty && same_water && old_limit == 0 && self.ocean.get().limit() == 0)
                || x == end_x
                || y == end_y);
        if reuse {
            // Offscreen changes can still lie on a refracted water ray.
            if self.wet_cache && (edits_dirty || !same_water || old_limit != 0 || self.ocean.get().limit() != 0)
                && width.saturating_mul(height) <= self.compute_pixels
            {
                if let Some(key) = self.prepared_local.get() {
                    self.refresh_local(encoder, key);
                }
            }
            if !flora_dirty {
                self.reused_frames.set(self.reused_frames.get() + 1);
                return;
            }
        } else {
            self.encode_visibility(encoder, width, height, timing);
        }
        if let (Some(flora), Some(frame)) = (&self.flora, frame) {
            // Water is not a flora culling plane in the play renderer.
            // The static plant hit remains valid, including where a trough
            // exposes it. Depth testing against fresh water still happens.
            if flora_dirty
                || !self.water_only.get()
                || self.airframe_active.get()
                || flora.capture_distance
            {
                flora.encode(
                    encoder,
                    frame.camera.far,
                    frame.size,
                    frame.plant_planes,
                    timing,
                );
            }
        }
        self.encoded.set(frame);
    }

    fn refresh_local(&self, encoder: &mut wgpu::CommandEncoder, key: ([i32; 2], bool)) {
        if self.local_key.get() != Some(key) || self.dirty_local.get().is_some() || self.wet_local.get() {
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some("cache exact near terrain"),
                ..Default::default()
            });
            pass.set_pipeline(self.local_build.as_ref().unwrap());
            pass.set_bind_group(0, self.local_build_bind.as_ref().unwrap(), &[]);
            pass.dispatch_workgroups(self.local_side / 8, self.local_side / 8, 1);
            drop(pass);
            if let Some((pipeline, bind)) = self.local_reduce.as_ref().zip(self.local_reduce_bind.as_ref()) {
                let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                    label: Some("reduce native column cache roofs"),
                    ..Default::default()
                });
                pass.set_pipeline(pipeline);
                pass.set_bind_group(0, bind, &[]);
                pass.dispatch_workgroups(self.local_side / 128, self.local_side / 128, 1);
            }
            self.local_key.set(Some(key));
            self.dirty_local.set(None);
        }
    }

    fn encode_visibility(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        width: u32,
        height: u32,
        timing: Option<&crate::gpu_probe::VegetationTiming>,
    ) {
        if let Some((pipeline, bind)) = self.beam_pipeline.as_ref().zip(self.beam_bind.as_ref()) {
            if width.max(height) <= MAX_BEAM_EXTENT {
                let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                    label: Some("native lattice beam prefix"),
                    ..Default::default()
                });
                pass.set_pipeline(pipeline);
                pass.set_bind_group(0, bind, &[]);
                let batch = 8 * self.config.beam_width;
                pass.dispatch_workgroups(width.div_ceil(batch), height.div_ceil(batch), 1);
            }
        }
        if let Some(t) = timing {
            encoder.write_timestamp(t.query, t.first + 8);
        }
        if width.saturating_mul(height) > self.compute_pixels {
            return;
        }
        let [x, y, end_x, end_y] = self.visibility_rect.get();
        let region_width = end_x - x;
        let region_height = end_y - y;
        let cockpit = self.airframe_active.get();
        let mut primary = (if cockpit { &self.airframe_trace } else { &self.visibility })
            .as_ref().zip(self.visibility_bind.as_ref());
        if let Some(key) = self.prepared_local.get() {
            self.refresh_local(encoder, key);
            primary = (if cockpit { &self.airframe_local_trace } else { &self.local_trace })
                .as_ref().zip(self.local_trace_bind.as_ref());
        }
        let ray_queue = self.ray_queue.as_ref().filter(|_| !cockpit);
        if let Some(queue) = ray_queue {
            primary = if self.prepared_local.get().is_some() {
                queue.local_primary.as_ref().zip(queue.local_bind.as_ref())
            } else {
                Some(&queue.primary).zip(queue.primary_bind.as_ref())
            };
            encoder.clear_buffer(&queue.entries, 0, Some(4));
        }
        // The patch scan uses the exact hit buffer as scratch. Keep the
        // previous distances intact for stationary wave-only updates.
        if !cockpit
            && !self.water_only.get()
            && self.prepared_local.get().is_none()
            && ray_queue.is_none()
        {
            if let Some((sweep, [scan, refine])) = self
                .broad_sweep
                .as_ref()
                .and_then(|sweep| sweep.bindings.as_ref().map(|binds| (sweep, binds)))
            {
                let tile_width = self.config.far_tile_width;
                let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                    label: Some("native terrain broad sweep"),
                    ..Default::default()
                });
                pass.set_pipeline(&sweep.scan);
                pass.set_bind_group(0, scan, &[]);
                pass.dispatch_workgroups(
                    region_width.div_ceil(tile_width),
                    region_height.div_ceil(self.config.group_threads / tile_width),
                    1,
                );
                drop(pass);
                if let Some(tests) = &sweep.tests {
                    let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                        label: Some("test the nearest exact terrain intervals"),
                        ..Default::default()
                    });
                    pass.set_pipeline(&tests.pipeline);
                    pass.set_bind_group(0, tests.bind.as_ref().unwrap(), &[]);
                    pass.dispatch_workgroups(
                        region_width.div_ceil(tile_width),
                        region_height.div_ceil(self.config.group_threads / tile_width),
                        1,
                    );
                }
                primary = Some((&sweep.refine, refine));
            }
        }
        for (index, resources) in [
            primary,
            self.resolve.as_ref().zip(self.resolve_bind.as_ref()),
        ]
        .into_iter()
        .enumerate()
        {
            if let Some((pipeline, bind)) = resources {
                let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                    label: Some("native lattice visibility"),
                    ..Default::default()
                });
                pass.set_pipeline(pipeline);
                pass.set_bind_group(0, bind, &[]);
                let tile_width = if index == 0 && self.prepared_local.get().is_none() {
                    self.config.far_tile_width
                } else {
                    self.config.tile_width
                };
                pass.dispatch_workgroups(
                    region_width.div_ceil(tile_width),
                    region_height.div_ceil(self.config.group_threads / tile_width),
                    1,
                );
            }
            if index == 0 && resources.is_some() {
                if let Some(queue) = ray_queue {
                    let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                        label: Some("resume native terrain rays"),
                        ..Default::default()
                    });
                    pass.set_pipeline(&queue.prepare);
                    pass.set_bind_group(0, &queue.prepare_bind, &[]);
                    pass.dispatch_workgroups(1, 1, 1);
                    drop(pass);
                    let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                        label: Some("finish native terrain rays"),
                        ..Default::default()
                    });
                    let (pipeline, bind) = if self.prepared_local.get().is_some() {
                        (&queue.resume_local, &queue.resume_local_bind)
                    } else {
                        (&queue.resume, &queue.resume_bind)
                    };
                    pass.set_pipeline(pipeline);
                    pass.set_bind_group(0, bind.as_ref().unwrap(), &[]);
                    pass.dispatch_workgroups_indirect(&queue.indirect, 0);
                }
            }
            if let Some(t) = timing {
                encoder.write_timestamp(t.query, t.first + 9 + index as u32);
            }
        }
    }

    pub(super) fn using_center_hits(&self) -> bool {
        self.frame.get().is_some_and(|f| self.center_hits(f.size[0], f.size[1]).is_some())
    }

    // Packed center-sample hits written by encode_visibility in this frame.
    pub fn center_hits(&self, width: u32, height: u32) -> Option<&wgpu::Buffer> {
        (self.visibility_bind.is_some() && width.saturating_mul(height) <= self.compute_pixels)
            .then_some(&self.results)
    }

    pub fn bytes(&self) -> usize {
        (self.prefix.size()
            + self.results.size()
            + self.flow_buffer.size()
            + self.local_columns.as_ref().map_or(0, |b| b.size())
            + self.ray_queue.as_ref().map_or(0, |q| q.entries.size() + q.indirect.size())) as usize
            + self.detail_bytes
            + self
                .buffers
                .as_ref()
                .map_or(0, |b| b.iter().map(|v| v.size() as usize).sum())
    }

    pub fn report(&self) -> String {
        format!(
            r#"{{"pitch_m":{PITCH_M},"side":{SIDE},"publications":{},"generated_controls":{},"edited_patches":{},"gpu_bytes":{},"beams":{},"compute":{},"compute_pixels":{},"relief_atlas_bytes":{},"detail_step":{},"visibility_group_width":{},"far_visibility_group_width":{},"visibility_group_threads":{},"beam_width":{},"local_interval_leap":{},"split_wet_and_edits":{},"tight_cover":{},"habitat_roofs":{},"reused_frames":{},"edit_repair_frames":{},"opaque_airframe_frames":{},"local_column_cache_bytes":{},"ray_queue_budget":{},"dry_tuning":{},"far_dry_tuning":{}}}"#,
            self.publications,
            self.generated,
            self.edited,
            self.bytes(),
            self.beam_pipeline.is_some(),
            self.visibility.is_some(),
            if self.config.compute { self.compute_pixels } else { 0 },
            if self.config.detailed {
                self.detail_bytes
            } else {
                0
            },
            self.config.detail_step,
            self.config.tile_width,
            self.config.far_tile_width,
            self.config.group_threads,
            self.config.beam_width,
            self.config.flora_leap,
            self.resolve.is_some(),
            self.config.tight_cover,
            self.config.habitat_roofs,
            self.reused_frames.get(),
            self.edit_repair_frames.get(),
            self.airframe_frames.get(),
            self.local_columns.as_ref().map_or(0, wgpu::Buffer::size),
            self.ray_queue.as_ref().map_or(0, |q| q.budget),
            self.config.dry_tuning,
            self.config.far_dry_tuning
        )
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn screen_storage_covers_odd_extents_and_device_limits() {
        for [w, h] in [[1, 1], [31, 17], [961, 541], [1280, 720], [1920, 1080], [2560, 1440]] {
            let pixels = screen_allocation([w, h], NATIVE_SCREEN_LIMIT);
            assert!(pixels >= w * h && pixels - w * h < 65_536);
            for beam in [4, 8, 16] {
                assert_eq!(prefix_entries([w, h], beam), w.div_ceil(beam) * h.div_ceil(beam));
            }
        }
        assert_eq!(screen_allocation([u32::MAX; 2], MAX_COMPUTE_PIXELS), MAX_COMPUTE_PIXELS);
        assert_eq!(prefix_entries([4097, 1], 4), 1);
        assert_eq!(prefix_entries([0, 0], 4), (MAX_BEAM_EXTENT / 4).pow(2));
        assert_eq!(screen_allocation([0, 0], MAX_COMPUTE_PIXELS), MAX_COMPUTE_PIXELS);
    }

    #[test]
    #[ignore = "CPU six-kilometre flight window and complete native overlay equality"]
    fn flight_rock_overlay_matches_fresh_world_after_a_shift() {
        use frontier_world::{FbmParams, FbmRecipe};
        let source = || FbmTerrain::new(5000165341421166568, FbmParams {
            recipe: FbmRecipe::Eroded, ..Default::default()
        }).unwrap().with_native_detail();
        let terrain = source();
        let world = World::from_fbm_terrain(terrain.clone()).with_vegetation().with_module_flora(true);
        let support = window_support(6000.);
        let origin = [-95966i64, 500612].map(|v| (v.div_euclid(PITCH_CELLS) - SIDE as i64 / 2) * PITCH_CELLS);
        let mut previous = None;
        let mut last_overlay = None;
        for offset in [0, RECENTER_CELLS] {
            let origin = [origin[0] + offset, origin[1] - offset];
            let window = Window::sample(&terrain, origin, previous.as_ref(), true, true, true, support.clone());
            let overlay = window.build_overlay(&world, last_overlay.as_ref());
            let reference = source();
            let reference_world = World::from_fbm_terrain(reference.clone()).with_vegetation().with_module_flora(true);
            // Even when supplied, a window from a different immutable source
            // must regenerate the complete set of native controls.
            let fresh = Window::sample(&reference, origin, previous.as_ref(), true, true, true, support.clone());
            let expected = fresh.build_overlay(&reference_world, None);
            assert_eq!(fresh.generated, (support.len() + 1).pow(2));
            assert_eq!(window.controls, fresh.controls);
            assert_eq!(window.roofs, fresh.roofs);
            assert_eq!(overlay.patches, expected.patches);
            let words: usize = overlay.patches.values().map(|p| p.rows.len() * 4).sum();
            eprintln!("6 km shift {offset}: {words} identical native overlay words");
            assert!(words > 1_000_000);
            previous = Some(window);
            last_overlay = Some(overlay);
        }
    }

    #[test]
    fn partially_covered_parents_match_dense_reduction_after_a_shift() {
        use frontier_world::{FbmParams, FbmRecipe};

        let terrain = FbmTerrain::new(83, FbmParams {
            recipe: FbmRecipe::Eroded, ..Default::default()
        }).unwrap().with_native_detail();
        let origin = [-212_992, -393_216];
        let original = Window::sample(&terrain, origin, None, true, true, true, 997..1043);
        let shifted = [origin[0] + 5 * PITCH_CELLS, origin[1] - 3 * PITCH_CELLS];
        let current = Window::sample(&terrain, shifted, Some(&original), true, true, true, 999..1046);
        let mut width = SIDE;
        while width > 1 {
            let parent_width = width / 2;
            let children = &current.roofs[roof_offset(width)..];
            let parents = &current.roofs[roof_offset(parent_width)..];
            for z in 0..parent_width {
                for x in 0..parent_width {
                    let i = 2 * (z * width + x);
                    let values = [i, i + 1, i + width, i + width + 1].map(|j| {
                        if width == SIDE { unpack_height(children[j]) } else { children[j] }
                    });
                    assert_eq!(parents[z * parent_width + x], values.into_iter().max().unwrap());
                }
            }
            width = parent_width;
        }
    }

    #[test]
    fn compact_column_roundtrips_signed_and_wide_height_runs() {
        let input = [
            [0, 0, 0, 0], [i32::MIN, -8_388_608, 3, 0],
            [-8_388_608, -2094, 1, 0], [48, 8_388_607, 7, 0],
        ];
        let mut packed = input.to_vec();
        assert!(compact_edit_runs(&mut packed, 1));
        assert_eq!(packed.len(), 3);
        for (i, &raw) in input[1..].iter().enumerate() {
            let row = packed[1 + i / 2];
            let lane = 2 * (i % 2);
            assert_eq!([row[lane], unpack_height(row[lane + 1]), (row[lane + 1] as u32 >> 24) as i32, 0], raw);
        }
        let mut wide = input;
        wide[2][1] = 8_388_608;
        let mut unchanged = wide.to_vec();
        assert!(!compact_edit_runs(&mut unchanged, 1));
        assert_eq!(unchanged, wide);
    }

    #[test]
    fn bounded_window_reuses_only_valid_controls_roofs_and_edits() {
        use frontier_world::{Cell, FbmParams, FbmRecipe};

        let terrain = FbmTerrain::new(19, FbmParams {
            recipe: FbmRecipe::Eroded,
            ..Default::default()
        }).unwrap().with_native_detail();
        let origin = [-212_992, -393_216];
        let support = window_support(1600.);
        let original = Window::sample(&terrain, origin, None, true, true, true, support.clone());
        let center = origin.map(|v| (v + (SIDE as i64 / 2) * PITCH_CELLS) as f64 * VOXEL_SIZE);
        assert!(original.covers(center, 1600.));
        assert!(!original.covers([center[0] + 2000., center[1]], 1600.));

        let bumped = [origin[0] + RECENTER_CELLS, origin[1] - RECENTER_CELLS];
        let shifted = Window::sample(
            &terrain, bumped, Some(&original), true, true, true, support.clone(),
        );
        let full = Window::sample(&terrain, bumped, None, true, true, true, 0..SIDE);
        assert!(shifted.generated < (support.len() + 1).pow(2));
        let width = SIDE + 1;
        let step = 9983;
        let range = support.start as i64 * PITCH_CELLS..support.end as i64 * PITCH_CELLS;
        for x in range.clone().step_by(step) {
            for z in range.clone().step_by(step) {
                let cell = [bumped[0] + x, bumped[1] + z];
                assert_eq!(shifted.tops(cell).map(|t| t[1]), Some(terrain.column_cells(cell[0], cell[1]).visible_top));
            }
        }
        assert_eq!(shifted.tops(bumped), None);
        for z in support.start..=support.end {
            let a = z * width + support.start;
            let b = z * width + support.end + 1;
            assert_eq!(shifted.controls[a..b], full.controls[a..b]);
        }
        for mip in 0..=7 {
            let side = SIDE >> mip;
            let base = roof_offset(side);
            let lo = support.start >> mip;
            let hi = support.end >> mip;
            for z in lo..hi {
                let a = base + z * side + lo;
                let b = base + z * side + hi;
                assert_eq!(shifted.roofs[a..b], full.roofs[a..b]);
            }
        }

        let source = World::from_fbm_terrain(terrain);
        let before = original.build_overlay(&source, None);
        let mut world = source.clone();
        let cell = Cell {
            x: bumped[0] + (support.end as i64 - 2) * PITCH_CELLS,
            y: 30000,
            z: bumped[1] + (SIDE as i64 / 2) * PITCH_CELLS,
        };
        world.set(cell, Material::Stone);
        let updated = shifted.build_overlay(&world, Some(&before));
        let expected = full.build_overlay(&world, None);
        let inside = |key: i32| {
            support.contains(&(key as usize % SIDE)) && support.contains(&(key as usize / SIDE))
        };
        let expected = expected.patches.into_iter().filter(|(key, _)| inside(*key))
            .collect::<BTreeMap<_, _>>();
        assert_eq!(updated.patches, expected);
    }

    #[test]
    fn cached_dry_columns_only_invalidate_when_ownership_changes() {
        let mut prior = WindowOverlay {
            origin: [0,0], support: 0..SIDE, source: World::new(7), patches: BTreeMap::new(),
        };
        let p = Arc::new(OverlayPatch { columns: 1, dense_index: 0, rows: vec![[3, 0, 0, 0]], roof: 0 });
        let cell = |x,z| x + z*SIDE as i32;
        prior.patches.insert(cell(32,32), p.clone());
        let mut next = WindowOverlay { origin:prior.origin, support:prior.support.clone(),
            source:prior.source.clone(), patches:prior.patches.clone() };
        next.patches.insert(cell(40,40),p.clone());
        next.patches.insert(cell(32,32),Arc::new(OverlayPatch { roof:20, columns:1, dense_index:0, rows:vec![[3, 1, 0, 0]] }));
        assert_eq!(next.changed_local_coverage(&prior,[32,32],1024),None);
        Arc::get_mut(next.patches.get_mut(&cell(32,32)).unwrap()).unwrap().rows[0][0] = 4;
        assert_eq!(next.changed_local_coverage(&prior,[32,32],1024),Some([32,32,33,33]));
        next.patches.remove(&cell(32,32));
        next.patches.insert(cell(29,35),p);
        assert_eq!(next.changed_local_coverage(&prior,[32,32],1024),Some([29,32,33,36]));
    }
    #[test]
    fn overlay_reuses_unaffected_patches_across_edits_and_reverts() {
        use frontier_world::{Cell, FbmParams, FbmRecipe, FbmTerrain};

        let terrain = FbmTerrain::new(19, FbmParams {
            recipe: FbmRecipe::Eroded,
            ..Default::default()
        }).unwrap().with_native_detail();
        let origin = [-212992, -393216];
        let source = World::from_fbm_terrain(terrain.clone());
        let mut window = Window::sample(&terrain, origin, None, false, false, true, 0..SIDE);
        window.elide_air = true;
        let initial = window.build_overlay(&source, None);

        let mut edited = source.clone();
        let a = Cell { x: origin[0] + 155, y: 24000, z: origin[1] + 20 };
        let b = Cell { x: origin[0] + 674, y: 17000, z: origin[1] + 470 };
        let mut cut = source.clone();
        cut.set(a, Material::Air);
        assert!(initial.unchanged_ground(&cut));
        cut.set(a, Material::Water);
        assert!(!initial.unchanged_ground(&cut));
        edited.set_batch([(a, Material::Stone), (b, Material::Wood)]);
        assert!(!initial.unchanged_ground(&edited));
        let reused = window.build_overlay(&edited, Some(&initial));
        let rebuilt = window.build_overlay(&edited, None);
        assert!(reused.patches == rebuilt.patches);
        assert!(reused.patches != initial.patches);

        let reverted = window.build_overlay(&source, Some(&reused));
        assert!(reverted.patches == initial.patches);

        // A high cut on an otherwise dry patch leaves the native terrain
        // untouched, both on a fresh build and across a live publication.
        let key = (0..(SIDE * SIDE) as i32)
            .find(|&key| window.roofs[roof_offset(SIDE) + key as usize] & WET_ROOF == 0
                && !initial.patches.contains_key(&key))
            .unwrap();
        let x = origin[0] + i64::from(key % SIDE as i32) * PITCH_CELLS;
        let z = origin[1] + i64::from(key / SIDE as i32) * PITCH_CELLS;
        let ground = source.column(x, z).ground_height_cells();
        let high = Cell {
            x,
            y: ground + 38,
            z,
        };
        let mut canopy = source.clone();
        canopy.replay_terrain_edits([(high, Material::Air)]);
        let live = window.build_overlay(&canopy, Some(&initial));
        assert_eq!(live.patches, initial.patches);
        assert!(initial.can_retain_ground(&live));
        assert_eq!(live.patches, window.build_overlay(&canopy, None).patches);
        assert_eq!(canopy.edit_cells().collect::<Vec<_>>(), vec![high]);

        // A vanished bearing changes the bed of the run immediately
        // above it. Both heights must be in the visibility repair.
        let mut supported = canopy.clone();
        let cap = Cell { y: high.y + 1, ..high };
        supported.replay_terrain_edits([(high, Material::Stone), (cap, Material::Wood)]);
        let intact = window.build_overlay(&supported, Some(&live));
        assert!(intact.solid_bounds(&live).is_none());
        supported.replay_terrain_edits([(high, Material::Air)]);
        let removed = window.build_overlay(&supported, Some(&intact));
        // A second high air cut in this occupied patch now requires a
        // new explicit column, despite unchanged terrain at the cut.
        let mut adjacent = supported.clone();
        adjacent.replay_terrain_edits([(Cell { x: high.x + 1, ..high }, Material::Air)]);
        let expanded = window.build_overlay(&adjacent, Some(&removed));
        assert_ne!(removed.patches, expanded.patches);
        assert!(!removed.can_retain_ground(&expanded));
        let crop = removed.solid_bounds(&intact).unwrap();
        assert_eq!([crop.min[1], crop.max[1]], [high.y as i32, cap.y as i32 + 1]);
        assert_eq!(intact.solid_bounds(&removed), Some(crop));

        let mut wet = canopy.clone();
        wet.set_fluid_occupancy([(high, true)]);
        let shallow = window.build_overlay(&wet, Some(&live));
        assert!(shallow.patches.contains_key(&key));
        assert!(shallow.fluid_bounds(&live).is_none());
        let mut pond = wet.clone();
        pond.set_fluid_occupancy((1..=6).map(|dy| (Cell { y: high.y + dy, ..high }, true)));
        let deep = window.build_overlay(&pond, Some(&shallow));
        let bounds = deep.fluid_bounds(&shallow).unwrap();
        assert_eq!(
            [bounds.min[1], bounds.max[1]],
            [high.y as i32, high.y as i32 + 7]
        );
        pond.set_fluid_occupancy([(
            Cell {
                y: high.y + 2,
                ..high
            },
            false,
        )]);
        let split = window.build_overlay(&pond, Some(&deep));
        assert_eq!(split.fluid_bounds(&deep), Some(bounds));
        let mut cover = canopy.clone();
        cover.replay_terrain_edits([(Cell { y: ground, ..high }, Material::Air)]);
        assert!(window
            .build_overlay(&cover, Some(&live))
            .patches
            .contains_key(&key));
        let mut cavity = canopy.clone();
        let base = Cell {
            y: ground - 2000,
            ..high
        };
        cavity.cut_stone_columns(&[(base, base.y + 15)]).unwrap();
        assert!(!cavity.isolated_air_override(base));
        assert!(window
            .build_overlay(&cavity, Some(&live))
            .patches
            .contains_key(&key));
        window.elide_air = false;
        assert!(window
            .build_overlay(&canopy, None)
            .patches
            .contains_key(&key));
    }

    use super::*;
    use crate::{mesh, settings::VisualSettings, Gpu};
    use frontier_world::{raycast, Cell, FbmParams, FbmRecipe};
    use glam::{DVec3, Vec3};

    #[test]
    #[ignore = "requires a Vulkan GPU; captures production depth and compares with CPU voxel DDA"]
    fn production_depth_matches_native_world_and_sparse_edits() {
        capture_native_fixture(false, None);
    }

    #[test]
    #[ignore = "requires a Vulkan GPU; compares all-scale terrain with the native voxel DDA"]
    fn production_depth_matches_native_detail_and_sparse_edits() {
        capture_native_fixture(true, None);
    }

    #[test]
    #[ignore = "requires a Vulkan GPU; races a native window upload with a sparse edit"]
    fn recenter_does_not_publish_an_obsolete_edit_snapshot() {
        let terrain = FbmTerrain::new(19, FbmParams {
            recipe: FbmRecipe::Eroded,
            ..Default::default()
        }).unwrap().with_native_detail();
        let mut world = World::from_fbm_terrain(terrain);
        let mut camera = Camera {
            position: DVec3::new(-4680., 2000., -16325.),
            yaw: 0.,
            pitch: -0.25,
            roll: 0.,
            far: 6000.,
            fov_y: 60.,
        };
        let settings = VisualSettings {
            view_distance: camera.far,
            native_lattice: true,
            native_detail: true,
            capture_terrain_distance: true,
            msaa: 1,
            naadf_enabled: false,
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
            &instance, None, Some(wgpu::TextureFormat::Rgba32Float),
            &mesh, 1, false, false,
        )).unwrap();
        gpu.configure_visuals(&world, &settings);
        gpu.init_rolling(&world, camera).unwrap();
        camera.position.x = -4530.;
        let block = Cell::from_meters((camera.position+DVec3::new(12.,-2.1,4.)).to_array());
        let top = world.ground_height_m(camera.position.x, camera.position.z);
        assert!(camera.position.y > top+10.);
        camera.set_explicit_pose(
            Some(camera.position.to_array()),
            Some(block.center_m()),
        );
        gpu.update_rolling(&world, camera).unwrap();
        assert!(gpu.rolling.as_ref().unwrap().lattice.as_ref().unwrap().pending.is_some());
        let obsolete_revision = world.revision();
        world.set(block, Material::Stone);
        assert_ne!(obsolete_revision, world.revision());
        let start = std::time::Instant::now();
        let lattice = gpu.rolling.as_ref().unwrap().lattice.as_ref().unwrap();
        while !lattice.pending.as_ref().unwrap().is_finished() {
            assert!(start.elapsed() < std::time::Duration::from_secs(20));
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        gpu.update_rolling(&world, camera).unwrap();
        let lattice = gpu.rolling.as_ref().unwrap().lattice.as_ref().unwrap();
        assert_eq!(lattice.publications, 2);
        assert_eq!(lattice.revision, Some(world.revision()));
        let cpu = raycast(&world,camera.position.to_array(),
            camera.direction().as_dvec3().to_array(),f64::from(camera.far)).unwrap();
        assert_eq!(cpu.cell, block);
        let directory = std::env::temp_dir().join(format!("frontier-window-race-{}",std::process::id()));
        std::fs::create_dir_all(&directory).unwrap();
        let path = directory.join("new-revision.png");
        gpu.capture(&world, &camera, &path, 65, 37).unwrap();
        let bytes = std::fs::read(path.with_extension("linear_rgb.f32")).unwrap();
        let center = (18*65+32)*12;
        let gpu_distance = f32::from_le_bytes(bytes[center..center+4].try_into().unwrap());
        assert!((f64::from(gpu_distance)-cpu.distance).abs()<0.025);
        std::fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    #[ignore = "requires a Vulkan GPU and FRONTIER_FLORA_WORK_GATE=0"]
    fn tiled_flora_matches_raster_from_the_same_instance_list() {
        let source = FbmTerrain::new(7, FbmParams {
            recipe: FbmRecipe::Eroded,
            ..Default::default()
        }).unwrap().with_native_detail();
        let world = World::from_fbm_terrain(source).with_module_flora(true);
        let mut camera = Camera {
            position: DVec3::new(29980.4125, 28.5125, -12747.8625),
            yaw: 0., pitch: 0., roll: 0., far: 1600., fov_y: 60.,
        };
        camera.set_explicit_pose(
            Some(camera.position.to_array()),
            Some([29988.8125, 27.7, -12717.5625]),
        );
        let settings = VisualSettings {
            view_distance: camera.far,
            native_lattice: true,
            native_detail: true,
            module_flora: true,
            vegetation: true,
            terrain_depth_occlusion: true,
            naadf_enabled: false,
            msaa: 1,
            ..Default::default()
        };
        let empty = mesh::Mesh {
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
            &instance, None, Some(wgpu::TextureFormat::Rgba32Float),
            &empty, 1, false, false,
        )).unwrap();
        gpu.configure_visuals(&world, &settings);
        crate::module_flora::REFERENCE_BRICKS.set(true);
        let init = gpu.init_rolling(&world, camera);
        crate::module_flora::REFERENCE_BRICKS.set(false);
        init.unwrap();
        let lattice = gpu.rolling.as_ref().unwrap().lattice.as_ref().unwrap();
        let flora = lattice.flora.as_ref().unwrap();
        let out = std::env::temp_dir().join(format!("frontier-tile-parity-{}", std::process::id()));
        std::fs::create_dir_all(&out).unwrap();
        for (n, (bank, yaw)) in [(0., 0.), (0.36, -0.17), (-0.22, 0.31)].into_iter().enumerate() {
            let mut view = camera;
            view.roll = bank;
            view.yaw += yaw;
            let tiled = out.join(format!("{n}-tiled.png"));
            let raster = out.join(format!("{n}-raster.png"));
            flora.use_original_draw_for_test(false);
            gpu.capture(&world, &view, &tiled, 641, 361).unwrap();
            let reused = lattice.reused_frames.get();
            flora.use_original_draw_for_test(true);
            gpu.capture(&world, &view, &raster, 641, 361).unwrap();
            // Same terrain hits and atomic placement order in both draws.
            assert_eq!(lattice.reused_frames.get(), reused + 1);
            for extension in ["linear_rgb.f32", "depth.f32"] {
                let a = std::fs::read(tiled.with_extension(extension)).unwrap();
                let b = std::fs::read(raster.with_extension(extension)).unwrap();
                let changed = a.chunks_exact(4).zip(b.chunks_exact(4)).filter(|(a, b)| a != b).count();
                assert_eq!(changed, 0, "pose {n} changed words in {extension} at {out:?}");
            }
        }
        // A farther camera needs additional plant roots. The second patch
        // pass and the raster/tiled plant paths must all see the new buffer.
        let near_bytes = flora.placement_scratch().size();
        camera.far = 6500.;
        gpu.update_rolling(&world, camera).unwrap();
        let lattice = gpu.rolling.as_ref().unwrap().lattice.as_ref().unwrap();
        let flora = lattice.flora.as_ref().unwrap();
        let enlarged = flora.placement_scratch().size();
        assert!(enlarged > near_bytes);
        let tests = lattice.broad_sweep.as_ref().unwrap().tests.as_ref().unwrap();
        assert_eq!(tests.second_patch.size(), enlarged);
        let paths = [out.join("far-tiled.png"), out.join("far-raster.png")];
        for (i, path) in paths.iter().enumerate() {
            flora.use_original_draw_for_test(i == 1);
            gpu.capture(&world, &camera, path, 641, 361).unwrap();
        }
        for ext in ["linear_rgb.f32", "depth.f32"] {
            let [a, b] = paths.each_ref().map(|p| std::fs::read(p.with_extension(ext)).unwrap());
            assert!(a == b, "resized instance list differs in {ext}");
        }
        std::fs::remove_dir_all(out).unwrap();
    }

    #[test]
    #[ignore = "requires a Vulkan GPU; traces a six-kilometre horizon and a river"]
    fn production_depth_matches_native_detail_on_ridges_and_water() {
        capture_native_fixture(
            true,
            Some((
                DVec3::new(-6688., 1450., 6080.),
                DVec3::new(-5350., 900., 8360.),
                6000.,
                false,
            )),
        );
        capture_native_fixture(
            true,
            Some((
                // The former river at (-7448.28, 6912.18) is now dry.
                // Aim at a verified 27-cell water column in the same seed.
                DVec3::new(-7289.37, 455., 7067.07),
                DVec3::new(-7285.96875, 432.125, 7074.03125),
                256.,
                true,
            )),
        );
    }

    fn capture_native_fixture(detailed: bool, pose: Option<(DVec3, DVec3, f32, bool)>) {
        capture_native_fixture_at(1685576058315138427, detailed, pose, false, false);
    }

    #[test]
    #[ignore = "requires a Vulkan GPU; compares native riverbed material IDs with actual hits"]
    fn gpu_native_gravel_bar_matches_cpu_voxel_materials() {
        let center = Cell { x: -7831704, y: 595, z: 6042044 }.center_m();
        let target = DVec3::from_array(center);
        let eye = target + DVec3::new(-0.15, 1.8, -0.35);
        capture_native_fixture_at(4772618314329946228, true, Some((eye, target, 64., true)), true, false);
    }

    #[test]
    #[ignore = "requires Vulkan, compares the procedural gallery with CPU DDA"]
    fn karst_native_gallery_depth() {
        let outside = DVec3::new(-483.03,610.125,960.02);
        let inside = DVec3::new(-442.375,610.125,960.02);
        for (eye, target) in [(outside, inside), (inside, inside + DVec3::new(0.3,1.,0.1))] {
            capture_native_fixture_at(19, true, Some((eye, target, 6000., false)), false, true);
        }
    }

    fn capture_native_fixture_at(seed: u64, detailed: bool, pose: Option<(DVec3, DVec3, f32, bool)>, gravel: bool, karst: bool) {
        let source = FbmTerrain::new(
            seed,
            FbmParams {
                recipe: FbmRecipe::Eroded,
                ..Default::default()
            },
        )
        .unwrap();
        let source = if detailed {
            source.with_native_detail()
        } else {
            source.with_native_lattice()
        };
        let source = if karst { source.with_physical_waterfalls().with_karst() } else { source };
        let mut world = World::from_fbm_terrain(source.clone());
        let xz = [-6688.03, 6080.02];
        let z = xz[1] + 34.16;
        let top = source.ground_height_m(xz[0], z);
        let (mut eye, mut target, far, water) = pose.unwrap_or((
            DVec3::new(xz[0] - 0.37, top + 22.4, xz[1]),
            DVec3::new(xz[0], top, z),
            256.,
            false,
        ));
        // The recipe evolves; anchor ground and river fixtures to the current
        // columns so that the CPU and the GPU both start in air.
        if water {
            let wet = source.column_cells((target.x / VOXEL_SIZE).floor() as i64,
                (target.z / VOXEL_SIZE).floor() as i64);
            assert!(wet.visible_top > wet.ground_top, "the river fixture must contain water");
            target.y = wet.visible_top as f64 * VOXEL_SIZE;
        }
        if pose.is_none() || water && !gravel {
            eye.y = source.ground_height_m(eye.x, eye.z).max(target.y) + 22.4;
        }
        let direction = (target - eye).normalize();
        let camera = Camera {
            position: eye,
            yaw: direction.x.atan2(direction.z) as f32,
            pitch: direction.y.asin() as f32,
            roll: 0.15,
            far,
            fov_y: 43.,
        };
        let settings = VisualSettings {
            view_distance: camera.far,
            native_lattice: true,
            native_detail: detailed,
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

        let width = 65u32;
        let height = 37u32;
        let directory = std::env::temp_dir().join(format!(
            "frontier-lattice-audit-{}-{detailed}",
            std::process::id()
        ));
        std::fs::create_dir_all(&directory).unwrap();
        let forward = camera.direction();
        let right = forward.cross(camera.view_up()).normalize();
        let up = right.cross(forward).normalize();
        let fov_scale = (camera.fov_y.to_radians() * 0.5).tan();
        let right = right * fov_scale * width as f32 / height as f32;
        let up = up * fov_scale;
        let ray = |x: u32, y: u32| -> Vec3 {
            let u = (x as f32 + 0.5) * 2. / width as f32 - 1.;
            let v = (y as f32 + 0.5) * 2. / height as f32 - 1.;
            forward + right * u - up * v
        };

        let check = |gpu: &Gpu, world: &World, label: &str| -> f32 {
            let path = directory.join(format!("{label}.png"));
            gpu.capture(world, &camera, &path, width, height).unwrap();
            let bytes = std::fs::read(path.with_extension("linear_rgb.f32")).unwrap();
            let coverage = std::fs::read(path.with_extension("coverage.f32")).unwrap();
            let mut hits = 0;
            let mut wet_hits = 0;
            let mut gravel_materials = [0; 2];
            let packed = gravel.then(|| {
                let lattice = gpu.rolling.as_ref().unwrap().lattice.as_ref().unwrap();
                let results = lattice.center_hits(width, height).expect("native compute hits");
                let bytes = 8 * u64::from(width * height);
                let buffer = gpu.device.create_buffer(&wgpu::BufferDescriptor {
                    label: Some("native gravel material readback"), size: bytes,
                    usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
                    mapped_at_creation: false,
                });
                let mut commands = gpu.device.create_command_encoder(&Default::default());
                commands.copy_buffer_to_buffer(results, 0, &buffer, 0, bytes);
                gpu.queue.submit([commands.finish()]);
                let (tx, rx) = std::sync::mpsc::channel();
                buffer.slice(..).map_async(wgpu::MapMode::Read, move |r| tx.send(r).unwrap());
                gpu.device.poll(wgpu::Maintain::Wait);
                rx.recv().unwrap().unwrap();
                let hits = bytemuck::cast_slice::<_, [u32; 2]>(&buffer.slice(..).get_mapped_range()).to_vec();
                buffer.unmap();
                hits
            });
            let mut worst = 0.0f64;
            let pixel_distance = |x: u32, y: u32| {
                let start = (y * width + x) as usize;
                f32::from_le_bytes(bytes[start * 12..start * 12 + 4].try_into().unwrap())
            };
            for y in (0..height).step_by(3).chain([height / 2]) {
                for x in (0..width).step_by(3).chain([width / 2]) {
                    let i = (y * width + x) as usize;
                    let present =
                        f32::from_le_bytes(coverage[i * 4..i * 4 + 4].try_into().unwrap()) == 1.;
                    let cpu = raycast(
                        world,
                        eye.to_array(),
                        ray(x, y).as_dvec3().to_array(),
                        f64::from(far),
                    );
                    assert_eq!(present, cpu.is_some(), "{label} coverage at ({x},{y})");
                    if let Some(hit) = cpu {
                        let error = (f64::from(pixel_distance(x, y)) - hit.distance).abs();
                        worst = worst.max(error);
                        hits += 1;
                        wet_hits += usize::from(hit.material == Material::Water);
                        if let Some(packed) = packed.as_ref().filter(|_| hit.material == Material::Water) {
                            let point = eye + ray(x, y).as_dvec3().normalize() * hit.distance;
                            let native = point / VOXEL_SIZE;
                            // A ray within 2.5 mm of a boundary can select
                            // either adjacent cell after float ray setup.
                            if (native.x - native.x.round()).abs() > 0.04
                                && (native.z - native.z.round()).abs() > 0.04
                            {
                                let cpu = source.column_cells(hit.cell.x, hit.cell.z).ground_surface;
                                assert_eq!((packed[i][1] >> 4) & 15, Material::Water as u32);
                                assert_eq!((packed[i][1] >> 8) & 15, cpu as u32, "bed at {:?}", hit.cell);
                                if cpu == Material::Sand { gravel_materials[0] += 1; }
                                if cpu == Material::Stone { gravel_materials[1] += 1; }
                            }
                        }
                        assert!(
                            error < 0.025,
                            "{label} depth at ({x},{y}) differs by {error:.5} m"
                        );
                    }
                }
            }
            eprintln!(
                "{label}: {hits} CPU DDA hits ({wet_hits} wet), maximum depth error {worst:.5} m"
            );
            assert!(hits > 100);
            if water {
                assert!(wet_hits > 0);
            }
            if gravel {
                assert!(gravel_materials.iter().all(|count| *count > 8), "{gravel_materials:?}");
                eprintln!("native wet top material witnesses [sand, stone] {gravel_materials:?}");
            }
            pixel_distance(width / 2, height / 2)
        };

        let original = check(&gpu, &world, "unedited");
        if karst {
            let c = Cell::from_meters(eye.to_array());
            assert_eq!(world.material(c), Material::Air);
            if target.y>eye.y {
                assert!(c.y<source.column_cells(c.x,c.z).ground_top);
                let p=Cell::from_meters((eye+camera.direction().as_dvec3()*1.5).to_array());
                world.set(p,Material::Stone);
                gpu.update_rolling(&world,camera).unwrap();
                assert!(check(&gpu,&world,"gallery-edited") < 1.6);
            }
        }
        if (water || karst) && detailed && !gravel {
            // Cross the 8 m boundary in both directions. Force a cold render
            // at each new pose, bypassing both frame and column reuse.
            let lattice = gpu.rolling.as_ref().unwrap().lattice.as_ref().unwrap();
            assert!(lattice.local_key.get().is_some());
            for (dx,dz) in [(8.3,-8.1), (-0.2,0.3)] {
                let mut moved = camera;
                moved.position += DVec3::new(dx,0.,dz);
                let capture = |label:&str| {
                    let path = directory.join(format!("{label}.png"));
                    gpu.capture(&world, &moved, &path, width, height).unwrap();
                    std::fs::read(path.with_extension("linear_rgb.f32")).unwrap()
                };
                let warm = capture("shift");
                assert!(lattice.local_key.get().is_some());
                lattice.encoded.set(None);
                lattice.local_key.set(None);
                let cold = capture("cold");
                assert!(warm == cold, "native hits differ at ({dx},{dz})");
            }
        }
        if pose.is_some() {
            std::fs::remove_dir_all(directory).unwrap();
            return;
        }
        let center = raycast(
            &world,
            eye.to_array(),
            camera.direction().as_dvec3().to_array(),
            f64::from(far),
        )
        .expect("CPU center ray hits ground");
        assert!(!gpu.rolling.as_ref().unwrap().owns_column(center.cell));
        let p = center.cell;
        let mut cuts = Vec::new();
        for dz in -10..=10 {
            for dx in -10..=10 {
                for dy in -12..=8 {
                    cuts.push((
                        Cell {
                            x: p.x + dx,
                            y: p.y + dy,
                            z: p.z + dz,
                        },
                        Material::Air,
                    ));
                }
            }
        }
        world.set_batch(cuts);
        gpu.update_rolling(&world, camera).unwrap();
        let carved = check(&gpu, &world, "carved");
        assert!(carved > original + 0.2);
        let hit = eye + camera.direction().as_dvec3().normalize() * (f64::from(original) - 3.);
        let p = Cell::from_meters(hit.to_array());
        let raised = (-3..=3).flat_map(|z| {
            (-3..=3).map(move |x| {
                (
                    Cell {
                        x: p.x + x,
                        y: p.y,
                        z: p.z + z,
                    },
                    Material::Stone,
                )
            })
        });
        world.set_batch(raised);
        gpu.update_rolling(&world, camera).unwrap();
        let placed = check(&gpu, &world, "placed");
        assert!(placed < original - 2.);
        // Cut just the cells crossed by the center ray through the one-layer
        // shelf. Oblique rays can touch more than one column in this layer.
        let mut aperture = Vec::new();
        for _ in 0..7 {
            let hit = raycast(&world, eye.to_array(), camera.direction().as_dvec3().to_array(),
                f64::from(far)).unwrap();
            if hit.cell.y != p.y {
                break;
            }
            assert!((hit.cell.x - p.x).abs() <= 3 && (hit.cell.z - p.z).abs() <= 3);
            aperture.push(hit.cell);
            world.set(hit.cell, Material::Air);
        }
        assert!(!aperture.is_empty());
        gpu.update_rolling(&world, camera).unwrap();
        assert_eq!(check(&gpu, &world, "open").to_bits(), carved.to_bits());
        world.set_batch(aperture.into_iter().map(|cell| (cell, Material::Stone)));
        gpu.update_rolling(&world, camera).unwrap();
        assert_eq!(check(&gpu, &world, "restored").to_bits(), placed.to_bits());
        for extension in ["linear_rgb.f32", "coverage.f32"] {
            let read = |name: &str| std::fs::read(directory.join(format!("{name}.{extension}"))).unwrap();
            assert!(read("placed") == read("restored"), "restoration changed {extension}");
        }
        std::fs::remove_dir_all(directory).unwrap();
    }
}
