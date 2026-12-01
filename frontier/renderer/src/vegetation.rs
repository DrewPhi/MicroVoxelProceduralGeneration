//! Bounded, camera-demand vegetation streaming. Canonical placement stays in world;
//! automatically derived display meshes never change gameplay voxel identity.
use frontier_world::{
    vegetation::{self, PlantRecord, Species},
    voxel_size, Cell, Material, World,
};
use std::{
    collections::{BTreeMap, BTreeSet, VecDeque},
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        mpsc::{self, Receiver, SyncSender},
        Arc, Mutex,
    },
    thread,
    time::Instant,
};
#[path = "distant_vegetation.rs"]
mod distant_vegetation;
#[path = "ground_detail.rs"]
pub(crate) mod ground_detail;
#[path = "shadow_lifecycle.rs"]
mod shadow_lifecycle;
use crate::woodland_volume::{render_option, CrownDisplay};
use distant_vegetation::{
    distant_tree_mesh, distant_tree_radius, matched_transition_requested, matched_tree_stride,
    recipe_tree_mesh, tree_baseline, WoodlandPresentation,
};
use shadow_lifecycle::ShadowLifecycle;
pub use shadow_lifecycle::{ShadowCoverage, ShadowInspection, ShadowReason, ShadowTransition};
#[cfg(test)]
#[path = "vegetation_edit_tests.rs"]
mod edit_tests;

#[repr(C)]
#[derive(Clone, Copy, Debug, bytemuck::Pod, bytemuck::Zeroable)]
pub struct VegetationVertex {
    pub position: [f32; 3],
    pub normal: [f32; 3],
    pub color: [f32; 3],
    /// Static display-only ambient visibility; never modifies canonical pigment.
    pub ao: f32,
    pub transmission: f32,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd, Hash)]
pub struct MeshKey {
    pub species: u8,
    pub variant: u8,
    pub seed: u64,
    /// Global native-grid ground-cover tile; zero for individual trees.
    pub tile: [i64; 2],
    /// Native-cell stride: 1,2,4,8; 16 is a recipe-derived distant tree.
    pub lod: u8,
    pub edit_id: u64,
}
#[derive(Clone, Debug, Default)]
pub struct VegetationMesh {
    pub vertices: Vec<VegetationVertex>,
    pub indices: Vec<u32>,
    pub(crate) woodland_volume: Option<crate::woodland_volume::WoodlandVolume>,
}
impl VegetationMesh {
    fn color_triangles(&self) -> usize {
        if self
            .woodland_volume
            .as_ref()
            .is_some_and(|volume| volume.atlas.is_some())
        {
            return CROWN_ATLAS_TRIANGLES;
        }
        self.indices.len() / 3
    }
}
#[derive(Clone, Copy, Debug)]
pub struct VegetationInstance {
    pub root_cell: [i64; 3],
    pub quarter_turn: u32,
    pub fade: f32,
}
#[derive(Clone)]
pub struct VegetationBatch {
    pub key: MeshKey,
    pub mesh: Arc<VegetationMesh>,
    pub instances: Vec<VegetationInstance>,
}
#[derive(Clone, Copy, Debug, Default)]
pub struct VegetationStats {
    pub resident_tiles: usize,
    pub tree_radius_m: f64,
    pub grass_radius_m: f64,
    pub flower_radius_m: f64,
    pub resident_meshes: usize,
    pub pending_jobs: usize,
    pub cached_exact_view: bool,
    pub selected_instances: usize,
    pub triangles: usize,
    pub budget_rejected: usize,
    pub missing_tiles: usize,
    pub missing_meshes: usize,
    /// Grass, edelweiss, rowan, in that order.
    pub selected_by_species: [usize; 3],
    pub triangles_by_species: [usize; 3],
    pub rejected_by_species: [usize; 3],
    pub culled_instances: usize,
    pub culled_tree_tiles: usize,
    pub coverage_fallbacks: usize,
    pub coverage_unresolved: usize,
    pub requested_native_unresolved: usize,
    pub naadf_retire_unresolved: usize,
    /// Offline native reference is incomplete if the global budget rejected a plant.
    pub reference_budget_exceeded: bool,
    pub reference: bool,
    pub mesh_budget_bytes: usize,
    pub gpu_budget_bytes: usize,
    pub shadow_only_instances: usize,
    pub shadow_only_triangles: usize,
    /// Resident ground detail kept while unrelated coverage is being prepared.
    pub retained_ground_detail: usize,
    /// Cumulative worker telemetry; order is placement, tree mesh, ground mesh.
    pub jobs: VegetationJobStats,
    pub retained_tree_detail: usize,
    /// Unique geometry referenced by this frame, excluding Arc metadata.
    pub selected_cpu_geometry_bytes: usize,
    /// Cache plus selected payload retained by the frame after eviction.
    /// Excludes worker models, queued results and external retained frame Arcs.
    pub total_cpu_geometry_bytes: usize,
    pub cpu_cache_geometry_bytes: usize,
    pub selected_cpu_meshes: usize,
    pub selected_mesh_evictions: usize,
    pub selected_mesh_evicted_bytes: usize,
    pub tree_lod_changes: usize,
    pub tree_refinements: usize,
    pub tree_coarsenings: usize,
    /// Selected color trees, strides 1, 2, 4, 8, 16.
    pub tree_lod_histogram: [usize; 5],
    pub shadow_lod_histogram: [usize; 5],
    pub shadow_lod_changes: usize,
    pub explicit_shadow_instances: usize,
    pub explicit_shadow_triangles: usize,
    pub shadow_budget_rejected: usize,
    pub shadow_transition_pairs: usize,
    pub shadow_transition_triangles: usize,
    pub shadow_fading_casters: usize,
    /// The CPU lifecycle exclusively owns tree admission/range in this mode.
    pub shadow_lifecycle_enabled: bool,
    /// Color demand and resident render candidates before budget admission.
    pub demanded_by_species: [usize; 3],
    pub ready_by_species: [usize; 3],
    pub prediction_horizon_ms: f64,
    pub prediction_lead_m: f64,
    pub predicted_tiles: usize,
    /// Ground patches: selected, missing mesh, budget rejected, retained, coarse fallback.
    pub ground_decisions: [usize; 5],
}
#[derive(Clone, Copy, Debug, Default)]
pub struct VegetationJobStats {
    pub workers: usize,
    pub started: [u64; 3],
    pub completed: [u64; 3],
    pub cancelled: [u64; 3],
    pub cpu_nanos: [u64; 3],
    pub max_job_nanos: [u64; 3],
    pub assembly_nanos: [u64; 3],
    pub mesh_nanos: [u64; 3],
}
#[derive(Default)]
struct JobCounters {
    started: [AtomicU64; 3],
    completed: [AtomicU64; 3],
    cancelled: [AtomicU64; 3],
    cpu_nanos: [AtomicU64; 3],
    max_job_nanos: [AtomicU64; 3],
    assembly_nanos: [AtomicU64; 3],
    mesh_nanos: [AtomicU64; 3],
}
impl JobCounters {
    fn snapshot(&self, workers: usize) -> VegetationJobStats {
        let read =
            |values: &[AtomicU64; 3]| std::array::from_fn(|i| values[i].load(Ordering::Relaxed));
        VegetationJobStats {
            workers,
            started: read(&self.started),
            completed: read(&self.completed),
            cancelled: read(&self.cancelled),
            cpu_nanos: read(&self.cpu_nanos),
            max_job_nanos: read(&self.max_job_nanos),
            assembly_nanos: read(&self.assembly_nanos),
            mesh_nanos: read(&self.mesh_nanos),
        }
    }
}
// RAII also accounts for jobs cancelled midway through canonical generation.
struct JobTimer<'a> {
    counters: &'a JobCounters,
    kind: usize,
    start: Instant,
    completed: bool,
}
impl<'a> JobTimer<'a> {
    fn new(counters: &'a JobCounters, kind: usize) -> Self {
        counters.started[kind].fetch_add(1, Ordering::Relaxed);
        Self {
            counters,
            kind,
            start: Instant::now(),
            completed: false,
        }
    }
}
impl Drop for JobTimer<'_> {
    fn drop(&mut self) {
        let nanos = self.start.elapsed().as_nanos().min(u64::MAX as u128) as u64;
        self.counters.cpu_nanos[self.kind].fetch_add(nanos, Ordering::Relaxed);
        self.counters.max_job_nanos[self.kind].fetch_max(nanos, Ordering::Relaxed);
        let terminal = if self.completed {
            &self.counters.completed
        } else {
            &self.counters.cancelled
        };
        terminal[self.kind].fetch_add(1, Ordering::Relaxed);
    }
}
#[derive(Clone)]
pub struct VegetationFrame {
    pub origin: [i64; 3],
    pub batches: Vec<VegetationBatch>,
    /// Independent tree shadow geometry; GPU selection prefers these per root.
    pub shadow_batches: Vec<VegetationBatch>,
    pub shadow_transitions: Vec<ShadowTransition>,
    pub shadow_coverage: Vec<ShadowCoverage>,
    /// Bounded per-tree admission/replacement decisions, independent of eye visibility.
    pub shadow_inspection: Vec<ShadowInspection>,
    pub stats: VegetationStats,
}
#[derive(Clone, Debug)]
pub struct VegetationConfig {
    pub grass_radius_m: f64,
    pub flower_radius_m: f64,
    pub tree_radius_m: f64,
    pub pixel_error: f32,
    pub max_tiles: usize,
    pub max_meshes: usize,
    pub max_instances: usize,
    pub max_triangles: usize,
    /// Screenshot-only native meshes; retains runtime placement, density and fades.
    pub reference: bool,
}
impl Default for VegetationConfig {
    fn default() -> Self {
        let tree_radius_m = distant_tree_radius(768.);
        Self {
            grass_radius_m: 28.,
            flower_radius_m: 56.,
            tree_radius_m,
            pixel_error: 1.25,
            max_tiles: tree_placement_budget(tree_radius_m),
            max_meshes: 2048,
            max_instances: 12_000,
            max_triangles: 1_000_000,
            reference: false,
        }
    }
}
fn tree_placement_budget(radius: f64) -> usize {
    let tile_radius = radius / (TILE_CELLS as f64 * voxel_size()) + 1.5;
    let all_headings = (std::f64::consts::PI * tile_radius.powi(2)).ceil() as usize;
    (all_headings + 80).clamp(2304, 38_000)
}
impl VegetationConfig {
    fn with_reference_flag(mut self, flag: Option<&str>) -> Self {
        self.reference |= flag == Some("1");
        if self.reference {
            self.max_triangles = self.max_triangles.max(32_000_000);
            self.max_instances = self.max_instances.max(20_000);
            self.max_meshes = self.max_meshes.max(128);
        }
        self
    }
}
fn ground_key(p: &PlantRecord, lod: u8, edit_id: u64) -> MeshKey {
    MeshKey {
        species: species_id(p.species),
        variant: p.variant,
        seed: p.seed,
        tile: [p.root.x.div_euclid(128), p.root.z.div_euclid(128)],
        lod,
        edit_id,
    }
}
fn selected_stride(distance: f64, projection: f64, config: &VegetationConfig) -> u8 {
    let pixel = voxel_size() * projection / distance.max(1.);
    let mut lod = 1;
    while !config.reference && lod < 8 && pixel * (lod * 2) as f64 <= config.pixel_error as f64 {
        lod *= 2;
    }
    lod
}
fn tree_target_stride(
    distance: f64,
    projection: f64,
    config: &VegetationConfig,
    matched: bool,
) -> u8 {
    let near = selected_stride(distance, projection, config).min(4);
    if config.reference {
        return near;
    }
    if matched {
        match matched_tree_stride(distance, projection, config.pixel_error as f64) {
            4 => near,
            coarse => coarse,
        }
    } else if distance > 220. {
        16
    } else {
        near
    }
}
// Keep the existing horizontal footprint policy while charging altitude from
// canonical source bounds. An eye above/below a plant cannot demand near LOD
// merely because its XZ projection lies over the root or ground patch.
fn distance_with_vertical_bounds(horizontal: f64, eye_y: f64, low_y: f64, high_y: f64) -> f64 {
    let vertical = (low_y - eye_y).max(eye_y - high_y).max(0.);
    horizontal.hypot(vertical)
}
fn ground_stride(distance: f64, projection: f64, config: &VegetationConfig) -> u8 {
    selected_stride(distance, projection, config).max(if distance <= 8. {
        1
    } else if distance <= 16. {
        2
    } else {
        4
    })
}
fn within_native_plant_radius(distance: f64, radius: f64) -> bool {
    radius > 0. && distance <= radius
}

const PLANT_LOD_EXIT_SCALE: f64 = 0.9;

fn lod_pixels(distance: f64, projection: f64) -> f64 {
    voxel_size() * projection / distance.max(1.)
}

fn hysteretic_stride(target: u8, relaxed: u8, previous: Option<u8>) -> u8 {
    match previous {
        Some(old) if old < target => target.min(old.max(relaxed)),
        _ => target,
    }
}
fn budget_allows(
    config: &VegetationConfig,
    stats: &VegetationStats,
    species: usize,
    triangles: usize,
) -> bool {
    if stats.selected_instances >= config.max_instances
        || triangles > config.max_triangles.saturating_sub(stats.triangles)
    {
        return false;
    }
    if config.reference {
        return true;
    }
    // Trees are considered first for their silhouettes, but cannot consume
    // the 35% reserved for small ground cover. Ground cover may borrow any
    // unused tree allocation while the global budget remains authoritative.
    match species {
        2 => {
            triangles
                <= (config.max_triangles.saturating_mul(65) / 100)
                    .saturating_sub(stats.triangles_by_species[2])
        }
        _ => true,
    }
}
fn edit_touches_plant(p: &PlantRecord, e: &Cell) -> bool {
    if p.species != Species::Rowan && p.variant == u8::MAX {
        // Ground jobs own exactly these native cells. Neighboring roots are
        // queried during assembly, but their out-of-tile cells are discarded.
        return e.x >= p.root.x && e.x < p.root.x + 128 && e.z >= p.root.z && e.z < p.root.z + 128;
    }
    let (radius, height) = p.extent_cells();
    e.x.abs_diff(p.root.x) <= radius as u64
        && e.z.abs_diff(p.root.z) <= radius as u64
        && e.y >= p.root.y - 1
        && e.y <= p.root.y + height
}
// Eight-metre buckets bound edit lookups to at most nine neighboring buckets
// for a tree, one for a grouped ground mesh. No full edit scan per visible plant.
#[derive(Default)]
struct PlantEdits {
    buckets: BTreeMap<(i64, i64), Vec<Cell>>,
    world: Option<World>,
}
impl PlantEdits {
    #[cfg(test)]
    fn new(edits: impl Iterator<Item = Cell>) -> Self {
        let mut value = Self::default();
        for cell in edits {
            value
                .buckets
                .entry((cell.x.div_euclid(128), cell.z.div_euclid(128)))
                .or_default()
                .push(cell);
        }
        value
    }
    fn from_world(world: &World) -> Self {
        Self {
            world: (world.terrain_edits().len() != 0 || world.edit_cells().next().is_some()
                || world.legacy_plant_masks().next().is_some()).then(|| world.clone()),
            ..Default::default()
        }
    }
    fn id(&self, p: &PlantRecord) -> u64 {
        if let Some(world) = &self.world {
            let (lo, hi) = if p.species != Species::Rowan && p.variant == u8::MAX {
                (
                    [p.root.x, p.root.z],
                    [p.root.x.saturating_add(128), p.root.z.saturating_add(128)],
                )
            } else {
                let r = if p.species == Species::Rowan {
                    vegetation::MAX_PLANT_RADIUS_CELLS
                } else {
                    8
                };
                (
                    [p.root.x.saturating_sub(r), p.root.z.saturating_sub(r)],
                    [
                        p.root.x.saturating_add(r).saturating_add(1),
                        p.root.z.saturating_add(r).saturating_add(1),
                    ],
                )
            };
            let cells = world.edit_cells_in_columns(lo, hi);
            let edits = edit_id_from(p, cells.iter());
            let mask_id = if p.species != Species::Rowan && p.variant == u8::MAX {
                world.legacy_ground_mask_id(lo, hi)
            } else if let Some(mask) = world.legacy_plant_mask(p) {
                use std::hash::{Hash, Hasher};
                let mut h = std::collections::hash_map::DefaultHasher::new();
                (p.root, p.species, p.rotation, mask).hash(&mut h);
                h.finish().max(1)
            } else {
                0
            };
            return if mask_id == 0 {
                edits
            } else {
                mix(mask_id ^ edits).max(1)
            };
        }
        if self.buckets.is_empty() {
            return 0;
        }
        let (lo, hi) = if p.species != Species::Rowan && p.variant == u8::MAX {
            ([p.root.x, p.root.z], [p.root.x + 127, p.root.z + 127])
        } else {
            let r = if p.species == Species::Rowan {
                vegetation::MAX_PLANT_RADIUS_CELLS
            } else {
                8
            };
            ([p.root.x - r, p.root.z - r], [p.root.x + r, p.root.z + r])
        };
        // Bucket traversal has a fixed deterministic order. Sort within each
        // bucket at construction through World's canonical Cell ordering.
        edit_id_from(
            p,
            (lo[0].div_euclid(128)..=hi[0].div_euclid(128)).flat_map(|x| {
                (lo[1].div_euclid(128)..=hi[1].div_euclid(128))
                    .filter_map(move |z| self.buckets.get(&(x, z)))
                    .flatten()
            }),
        )
    }
}
fn edit_id_from<'a>(p: &PlantRecord, edits: impl Iterator<Item = &'a Cell>) -> u64 {
    // Mesh assembly masks overrides independent of material. An order-independent
    // local fingerprint keeps flat/original and indexed lookup identities equal.
    let mut sum = 0u64;
    let mut xor = 0u64;
    let mut count = 0u64;
    for e in edits.filter(|e| edit_touches_plant(p, e)) {
        let cell =
            mix(e.x as u64 ^ mix(e.y as u64).rotate_left(21) ^ mix(e.z as u64).rotate_left(42));
        sum = sum.wrapping_add(cell);
        xor ^= cell.rotate_left((cell & 63) as u32);
        count += 1;
    }
    if count == 0 {
        return 0;
    }
    mix(sum
        ^ mix(xor)
        ^ mix(count)
        ^ mix(p.root.x as u64)
        ^ mix(p.root.y as u64).rotate_left(21)
        ^ mix(p.root.z as u64).rotate_left(42))
    .max(1)
}
#[cfg(test)]
fn plant_edit_id(p: &PlantRecord, edits: &[Cell], _revision: u64) -> u64 {
    edit_id_from(p, edits.iter())
}
fn tree_refinement_headroom(total: usize, used: usize, remaining_baseline: usize) -> usize {
    (total.saturating_mul(65) / 100)
        .saturating_sub(used)
        .saturating_sub(remaining_baseline)
}

// Retaining valid detail has no admission penalty. Refinement needs 10% spare
// capacity, so a budget fluctuating at the measured mesh cost cannot toggle LOD.
fn tree_lod_admitted(lod: u8, previous: Option<u8>, cost: usize, room: usize) -> bool {
    let margin = if previous.is_some_and(|old| lod < old) {
        cost / 10
    } else {
        0
    };
    cost.saturating_add(margin) <= room
}
// A resident baseline is coverage, not a ready distance replacement. Keep
// finer current geometry until the requested coarser level can replace it.
fn retain_current_mesh(
    candidate: Option<MeshKey>,
    current: Option<MeshKey>,
    target: u8,
) -> Option<MeshKey> {
    if current.is_some_and(|old| old.lod < target) && candidate.is_none_or(|next| next.lod > target)
    {
        current
    } else {
        candidate.or(current)
    }
}
// Match GPU admission: reserve its remaining 50k triangles for ground cover.
const TREE_SHADOW_TRIANGLE_BUDGET: usize = 150_000;
fn resident_coverage_key(
    meshes: &BTreeMap<MeshKey, (Arc<VegetationMesh>, u64)>,
    key: MeshKey,
    previous: Option<u8>,
) -> Option<MeshKey> {
    previous
        .map(|lod| MeshKey { lod, ..key })
        .filter(|k| meshes.contains_key(k))
        .or_else(|| {
            [1, 2, 4, 8, 16]
                .into_iter()
                .map(|lod| MeshKey { lod, ..key })
                .find(|key| meshes.contains_key(key))
        })
}
fn shadow_stride(distance: f64, previous: Option<u8>, reference: bool) -> u8 {
    if reference {
        return 1;
    }
    let target = if distance <= 16. { 2 } else { 4 };
    let relaxed = if distance * 0.9 <= 16. { 2 } else { 4 };
    hysteretic_stride(target, relaxed, previous).max(2)
}
fn tree_identity(key: MeshKey) -> MeshKey {
    MeshKey { lod: 0, ..key }
}

const CROWN_LIBRARY_TILE: [i64; 2] = [i64::MIN; 2];
const CROWN_ATLAS_TRIANGLES: usize = 2;

fn plant_instance(plant: &PlantRecord, key: MeshKey, fade: f32) -> VegetationInstance {
    let mut quarter_turn = u32::from(plant.rotation);
    if key.tile == CROWN_LIBRARY_TILE {
        let scale = vegetation::living_flora::shared_crown_height_scale(
            plant.seed,
            key.seed,
            plant.variant,
        );
        quarter_turn |= ((scale * 16384.).round() as u32) << 8;
    }
    VegetationInstance {
        root_cell: [plant.root.x, plant.root.y, plant.root.z],
        quarter_turn,
        fade,
    }
}

fn tree_display_key(identity: MeshKey, lod: u8, woodland: bool) -> MeshKey {
    if woodland && lod == 16 && identity.edit_id == 0 {
        // Root, maturity, rotation and placement remain per tree. Branch
        // silhouettes at this distance reuse a deterministic small library.
        let families = if identity.variant >= vegetation::living_flora::CONIFER {
            3
        } else {
            15
        };
        let family = mix(identity.seed ^ 0x666f72657374) & families;
        MeshKey {
            seed: mix(family ^ 0x63616e6f7079),
            tile: CROWN_LIBRARY_TILE,
            lod,
            ..identity
        }
    } else {
        MeshKey { lod, ..identity }
    }
}

fn resident_tree_coverage(
    meshes: &BTreeMap<MeshKey, (Arc<VegetationMesh>, u64)>,
    identity: MeshKey,
    previous: Option<u8>,
    woodland: bool,
) -> Option<MeshKey> {
    previous
        .into_iter()
        .chain([1, 2, 4, 8, 16])
        .map(|lod| tree_display_key(identity, lod, woodland))
        .find(|key| meshes.contains_key(key))
}

#[derive(Clone, Copy)]
struct CullView {
    eye: glam::DVec3,
    forward: glam::DVec3,
    right: glam::DVec3,
    up: glam::DVec3,
    tan_y: f64,
    tan_x: f64,
    sphere_scale: [f64; 2],
}
impl CullView {
    fn new(eye: [f64; 3], forward: [f64; 3], fov_y: f32, aspect: f32) -> Option<Self> {
        let forward = glam::DVec3::from_array(forward).try_normalize()?;
        let world_up = if forward.y.abs() > 0.999 {
            glam::DVec3::Z
        } else {
            glam::DVec3::Y
        };
        Self::with_up(eye, forward, world_up, fov_y, aspect)
    }
    fn with_up(
        eye: [f64; 3],
        forward: glam::DVec3,
        supplied_up: glam::DVec3,
        fov_y: f32,
        aspect: f32,
    ) -> Option<Self> {
        let forward = forward.try_normalize()?;
        let right = forward.cross(supplied_up).try_normalize()?;
        let up = right.cross(forward).normalize();
        let tan_y = (fov_y as f64 * 0.5).tan();
        let tan_x = tan_y * aspect as f64;
        if !tan_x.is_finite() || !tan_y.is_finite() || tan_x <= 0. || tan_y <= 0. {
            return None;
        }
        Some(Self {
            eye: glam::DVec3::from_array(eye),
            forward,
            right,
            up,
            tan_y,
            tan_x,
            sphere_scale: [(1. + tan_x * tan_x).sqrt(), (1. + tan_y * tan_y).sqrt()],
        })
    }
    fn intersects_sphere(&self, center: glam::DVec3, radius: f64) -> bool {
        let delta = center - self.eye;
        let z = delta.dot(self.forward);
        z + radius >= 0.025
            && delta.dot(self.right).abs() - z * self.tan_x <= radius * self.sphere_scale[0]
            && delta.dot(self.up).abs() - z * self.tan_y <= radius * self.sphere_scale[1]
    }
    fn plant_visible(&self, p: &PlantRecord) -> bool {
        let (center, radius) = plant_cull_sphere(p);
        self.intersects_sphere(center, radius)
    }
}

fn plant_cull_sphere(plant: &PlantRecord) -> (glam::DVec3, f64) {
    // Round out the envelope of every native and coarse crown.
    let (radius, height) = plant.extent_cells();
    let (radius, height) = (radius as f64, height as f64);
    let center = glam::DVec3::new(
        plant.root.x as f64,
        plant.root.y as f64 + height * 0.5,
        plant.root.z as f64,
    ) * voxel_size();
    let bound = (2. * radius * radius + height * height * 0.25).sqrt();
    (
        center,
        bound * voxel_size() + 7. * voxel_size() * 3f64.sqrt(),
    )
}

struct PlacedPlants {
    records: Vec<PlantRecord>,
    used: u64,
    tree_envelope: Option<(glam::DVec3, f64)>,
}

impl PlacedPlants {
    fn new(records: Vec<PlantRecord>, used: u64, tree_tile: bool) -> Self {
        let tree_envelope = if tree_tile && !records.is_empty() {
            let first = plant_cull_sphere(&records[0]).0;
            let (lo, hi) = records
                .iter()
                .map(plant_cull_sphere)
                .fold((first, first), |(lo, hi), (center, rad)| {
                    (lo.min(center - rad), hi.max(center + rad))
                });
            let midpoint = (lo + hi) * 0.5;
            let radius = (hi - lo).length() * 0.5 + 1.0e-4;
            Some((midpoint, radius))
        } else {
            None
        };
        Self {
            records,
            used,
            tree_envelope,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd)]
struct Tile {
    species: u8,
    x: i64,
    z: i64,
}
enum Job {
    Tile(Tile, World, u64),
    FarTreeTiles(Vec<Tile>, World, u64),
    Mesh(MeshKey, PlantRecord, World, u64),
    Ground(MeshKey, PlantRecord, World, u64),
}
enum Done {
    Tile(Tile, u64, Vec<PlantRecord>),
    FarTreeTiles(Vec<(Tile, Vec<PlantRecord>)>),
    Mesh(MeshKey, u64, Arc<VegetationMesh>),
}
type MeshCancellation = Arc<Mutex<BTreeMap<(u64, MeshKey), Arc<AtomicBool>>>>;
struct MeshCancellationGuard {
    registry: MeshCancellation,
    key: Option<(u64, MeshKey)>,
    token: Option<Arc<AtomicBool>>,
}
impl Drop for MeshCancellationGuard {
    fn drop(&mut self) {
        if let (Some(key), Some(token)) = (self.key, self.token.as_ref()) {
            let mut registry = self.registry.lock().unwrap();
            if registry
                .get(&key)
                .is_some_and(|current| Arc::ptr_eq(current, token))
            {
                registry.remove(&key);
            }
        }
    }
}
fn species(s: u8) -> Species {
    match s {
        0 => Species::Grass,
        1 => Species::Edelweiss,
        _ => Species::Rowan,
    }
}
fn species_id(s: Species) -> u8 {
    match s {
        Species::Grass => 0,
        Species::Edelweiss => 1,
        Species::Rowan => 2,
    }
}
fn tree_draw_radius(plant: &PlantRecord, radius: f64) -> f64 {
    if plant.is_shrub() {
        radius.min(88.)
    } else if plant.is_sapling() {
        radius.min(175.)
    } else {
        radius
    }
}
fn mix(mut x: u64) -> u64 {
    x ^= x >> 30;
    x = x.wrapping_mul(0xbf58476d1ce4e5b9);
    x ^= x >> 27;
    x = x.wrapping_mul(0x94d049bb133111eb);
    x ^ (x >> 31)
}
const TILE_CELLS: i64 = 512;

#[derive(Clone, Debug, PartialEq, Eq)]
struct StableFrameKey {
    camera: [u64; 3],
    viewport_height: u32,
    fov_y: u32,
    world_revision: u64,
    config: [u64; 9],
    view: Option<[u64; 14]>,
}
impl StableFrameKey {
    fn new(
        camera: [f64; 3],
        viewport_height: u32,
        fov_y: f32,
        world_revision: u64,
        config: &VegetationConfig,
        view: Option<CullView>,
    ) -> Self {
        Self {
            camera: camera.map(f64::to_bits),
            viewport_height,
            fov_y: fov_y.to_bits(),
            world_revision,
            config: [
                config.grass_radius_m.to_bits(),
                config.flower_radius_m.to_bits(),
                config.tree_radius_m.to_bits(),
                u64::from(config.pixel_error.to_bits()),
                config.max_tiles as u64,
                config.max_meshes as u64,
                config.max_instances as u64,
                config.max_triangles as u64,
                u64::from(config.reference),
            ],
            view: view.map(|v| {
                [
                    v.eye.x,
                    v.eye.y,
                    v.eye.z,
                    v.forward.x,
                    v.forward.y,
                    v.forward.z,
                    v.right.x,
                    v.right.y,
                    v.right.z,
                    v.up.x,
                    v.up.y,
                    v.up.z,
                    v.tan_x,
                    v.tan_y,
                ]
                .map(f64::to_bits)
            }),
        }
    }
}

type GroundGroups = BTreeMap<(u8, i64, i64), Vec<PlantRecord>>;
#[derive(Default)]
struct StreamingPrediction {
    previous: Option<([f64; 3], Instant)>,
    velocity: [f64; 2],
    latencies: VecDeque<f64>,
}
impl StreamingPrediction {
    fn observe_latency(&mut self, start: Instant, now: Instant) {
        self.latencies
            .push_back(now.saturating_duration_since(start).as_secs_f64());
        if self.latencies.len() > 64 {
            self.latencies.pop_front();
        }
    }
    fn horizon(&self) -> f64 {
        let mut sorted: Vec<_> = self.latencies.iter().copied().collect();
        sorted.sort_by(f64::total_cmp);
        // Includes queue, canonical work and result publication, plus one
        // conservative scheduling margin. Upload is budgeted separately by GPU.
        sorted
            .get((sorted.len().saturating_sub(1) * 95).div_ceil(100))
            .copied()
            .unwrap_or(0.25)
            + 0.1
    }
    fn update(&mut self, camera: [f64; 3], now: Instant) -> [f64; 2] {
        if let Some((previous, time)) = self.previous {
            let dt = now.saturating_duration_since(time).as_secs_f64();
            let delta = [camera[0] - previous[0], camera[2] - previous[2]];
            if dt > 0.00001 && dt < 2. && delta[0].hypot(delta[1]) < 256. {
                self.velocity = delta.map(|d| d / dt);
            } else {
                self.velocity = [0.; 2];
            }
        }
        self.previous = Some((camera, now));
        self.velocity.map(|v| v * self.horizon())
    }
    fn time_to_need(&self, delta: [f64; 2], radius: f64) -> f64 {
        let speed = self.velocity[0].hypot(self.velocity[1]);
        if speed < 0.01 {
            return f64::INFINITY;
        }
        let along = (delta[0] * self.velocity[0] + delta[1] * self.velocity[1]) / speed;
        let across2 = (delta[0] * delta[0] + delta[1] * delta[1] - along * along).max(0.);
        if across2 > radius * radius {
            return f64::INFINITY;
        }
        ((along - (radius * radius - across2).sqrt()) / speed).max(0.)
    }
}
/// Bounded snapshot of ground admission decisions; no per-frame logging needed.
#[derive(Clone, Copy, Debug)]
pub struct GroundInspection {
    pub key: MeshKey,
    pub distance_m: f64,
    pub target_lod: u8,
    pub selected_lod: Option<u8>,
    pub triangles: usize,
    pub headroom: usize,
    pub reason: &'static str,
}
pub struct VegetationStream {
    pub visibility_benchmark: bool,
    benchmark_radius: f64,
    benchmark_cube: Option<[[f64; 3]; 2]>,
    benchmark_base_radii: [f64; 3],
    shadows_enabled: bool,
    naadf_owner: Option<Arc<crate::naadf::ownership::Ownership>>,
    naadf_retirement: Option<crate::naadf::ownership::Retirement>,
    pub naadf_omitted: usize,
    pub naadf_omitted_keys: BTreeSet<MeshKey>,
    world: World,
    edits: PlantEdits,
    pub config: VegetationConfig,
    tx: Option<SyncSender<Job>>,
    rx: Receiver<(u64, Done)>,
    workers: Vec<thread::JoinHandle<()>>,
    job_counters: Arc<JobCounters>,
    epoch: Arc<AtomicU64>,
    content_epoch: u64,
    tiles: BTreeMap<Tile, PlacedPlants>,
    meshes: BTreeMap<MeshKey, (Arc<VegetationMesh>, u64)>,
    mesh_costs: BTreeMap<MeshKey, (usize, u64)>,
    pending_tiles: BTreeSet<Tile>,
    pending_meshes: BTreeSet<MeshKey>,
    mesh_sources: BTreeMap<MeshKey, PlantRecord>,
    mesh_cancellation: MeshCancellation,
    local_edit_updates: u64,
    local_edit_cancelled_jobs: u64,
    local_edit_reused_tiles: u64,
    tile_started: BTreeMap<Tile, Instant>,
    mesh_started: BTreeMap<MeshKey, Instant>,
    prediction: StreamingPrediction,
    prediction_enabled: bool,
    batch_far_placement: bool,
    tick: u64,
    center: Option<[i64; 2]>,
    stable_frame: Option<(StableFrameKey, VegetationFrame)>,
    previous_lods: BTreeMap<MeshKey, u8>,
    shadow_lods: BTreeMap<MeshKey, u8>,
    shadow_lifecycle: ShadowLifecycle,
    shadow_transitions_enabled: bool,
    matched_tree_lods: bool,
    woodland_crowns: bool,
    crown_display: CrownDisplay,
    branch_floor: bool,
    direct_far_crowns: bool,
    radial_ground_fade: bool,
    grouped_ground: Option<(Vec<Tile>, GroundGroups)>,
    cpu_cache_bytes: usize,
    gpu_cache_bytes: usize,
    native_detail_distance_m: f64,
    lod_curve: Option<crate::lod_curve::LodCurve>,
    background_paused: bool,
    ground_inspection: Vec<GroundInspection>,
    #[cfg(test)]
    regroup_builds: usize,
}
impl VegetationStream {
    #[cfg(test)]
    pub fn new(world: World, config: VegetationConfig) -> Self {
        Self::for_renderer(world, config, false)
    }

    pub(crate) fn for_renderer(world: World, config: VegetationConfig, rolling: bool) -> Self {
        // Read once when the stream is created, never inside frame selection.
        let matched_tree_lods = matched_transition_requested();
        let woodland = world
            .fbm_terrain()
            .is_some_and(|terrain| terrain.params().recipe == frontier_world::FbmRecipe::Eroded);
        let reference_flag = std::env::var("FRONTIER_VEGETATION_REFERENCE").ok();
        let mut config = config.with_reference_flag(reference_flag.as_deref());
        let living_woods = rolling && !config.reference && vegetation::uses_living_woodland(&world);
        if living_woods {
            config.tree_radius_m = distant_tree_radius(1152.);
            config.grass_radius_m = std::env::var("FRONTIER_WOODLAND_GRASS_RADIUS_M")
                .ok()
                .and_then(|value| value.parse::<f64>().ok())
                .filter(|radius| radius.is_finite())
                .map_or(36., |radius| radius.clamp(28., 56.));
            config.max_tiles = tree_placement_budget(config.tree_radius_m);
        }
        let presentation = WoodlandPresentation::choose(living_woods);
        let merge_woodland_pigments = woodland
            && !config.reference
            && render_option("FRONTIER_WOODLAND_MERGED_COLOR", living_woods);
        // Leave CPU capacity for terrain and the render thread; memory remains
        // bounded by queue depth plus at most four active canonical models.
        let default_workers =
            thread::available_parallelism().map_or(2, |n| n.get().saturating_sub(2).clamp(1, 4));
        let worker_count = std::env::var("FRONTIER_VEGETATION_WORKERS")
            .ok()
            .and_then(|v| v.parse::<usize>().ok())
            .filter(|n| (1..=4).contains(n))
            .unwrap_or(default_workers);
        let (tx, jobs) = mpsc::sync_channel::<Job>(worker_count * 2);
        let jobs = Arc::new(Mutex::new(jobs));
        let (results, rx) = mpsc::sync_channel(worker_count * 2);
        let job_counters = Arc::new(JobCounters::default());
        let epoch = Arc::new(AtomicU64::new(1));
        let mesh_cancellation: MeshCancellation = Arc::new(Mutex::new(BTreeMap::new()));
        let workers = (0..worker_count)
            .map(|index| {
                let cancel = epoch.clone();
                let jobs = jobs.clone();
                let results = results.clone();
                let counters = job_counters.clone();
                let mesh_cancellation = mesh_cancellation.clone();
                thread::Builder::new()
                    .name(format!("vegetation-stream-{index}"))
                    .spawn(move || {
                        loop {
                            // Only dequeue is serialized. No model/mesh generation owns
                            // the receiver lock, so independent jobs run concurrently.
                            let job = { jobs.lock().expect("vegetation queue").recv() };
                            let Ok(job) = job else { break };
                            let kind = match &job {
                                Job::Tile(..) | Job::FarTreeTiles(..) => 0,
                                Job::Mesh(..) => 1,
                                Job::Ground(..) => 2,
                            };
                            let mut timing = JobTimer::new(&counters, kind);
                            let generation = match &job {
                                Job::Tile(_, _, e)
                                | Job::FarTreeTiles(_, _, e)
                                | Job::Mesh(_, _, _, e)
                                | Job::Ground(_, _, _, e) => *e,
                            };
                            let cancellation_key = match &job {
                                Job::Tile(..) | Job::FarTreeTiles(..) => None,
                                Job::Mesh(key, ..) | Job::Ground(key, ..) => {
                                    Some((generation, *key))
                                }
                            };
                            let local_cancel = cancellation_key.and_then(|key| {
                                mesh_cancellation.lock().unwrap().get(&key).cloned()
                            });
                            let _cancellation_guard = MeshCancellationGuard {
                                registry: mesh_cancellation.clone(),
                                key: cancellation_key,
                                token: local_cancel.clone(),
                            };
                            let cancelled = || {
                                generation != cancel.load(Ordering::Relaxed)
                                    || local_cancel
                                        .as_ref()
                                        .is_some_and(|v| v.load(Ordering::Relaxed))
                            };
                            if cancelled() {
                                continue;
                            }
                            let done = match job {
                                Job::FarTreeTiles(tiles, w, _) => {
                                    let mut pages = Vec::with_capacity(tiles.len());
                                    for tile in tiles {
                                        if cancelled() {
                                            break;
                                        }
                                        let min = [tile.x * TILE_CELLS, tile.z * TILE_CELLS];
                                        let max = min.map(|axis| axis + TILE_CELLS);
                                        pages.push((
                                            tile,
                                            w.vegetation_records_species(min, max, Species::Rowan),
                                        ));
                                    }
                                    Done::FarTreeTiles(pages)
                                }
                                Job::Tile(t, w, _) => {
                                    let records = if t.species == ground_detail::TILE_SPECIES {
                                        ground_detail::records(&w, t.x, t.z, &cancelled)
                                    } else {
                                        let min = [t.x * TILE_CELLS, t.z * TILE_CELLS];
                                        let max = [min[0] + TILE_CELLS, min[1] + TILE_CELLS];
                                        w.vegetation_records_species(min, max, species(t.species))
                                    };
                                    Done::Tile(t, w.revision(), records)
                                }
                                Job::Mesh(key, p, w, _)
                                    if key.edit_id == 0
                                        && (key.lod == 16
                                            || (matched_tree_lods && key.lod == 8)
                                            || (key.species == 2
                                                && key.variant
                                                    >= vegetation::living_flora::CONIFER
                                                && key.lod >= 4)) =>
                                {
                                    let start = Instant::now();
                                    let mesh = if key.lod == 16 {
                                        if woodland {
                                            // The forest canopy shares its native growth
                                            // envelope, with a coarser sampled proxy once
                                            // individual branches become small on screen.
                                            recipe_tree_mesh(
                                                key.seed,
                                                key.variant,
                                                32,
                                                presentation,
                                                &cancelled,
                                            )
                                        } else {
                                            distant_tree_mesh(p.seed, p.variant, &cancelled)
                                        }
                                    } else {
                                        recipe_tree_mesh(
                                            p.seed,
                                            p.variant,
                                            key.lod,
                                            presentation,
                                            || cancelled(),
                                        )
                                    };
                                    counters.mesh_nanos[kind].fetch_add(
                                        start.elapsed().as_nanos() as u64,
                                        Ordering::Relaxed,
                                    );
                                    Done::Mesh(key, w.revision(), Arc::new(mesh))
                                }
                                Job::Mesh(key, p, w, _) => {
                                    let assembly_start = Instant::now();
                                    let Some(model) =
                                        vegetation::model_for_cancellable(&p, || cancelled())
                                    else {
                                        continue;
                                    };
                                    let edited: BTreeSet<Cell> = if key.edit_id == 0 {
                                        BTreeSet::new()
                                    } else {
                                        w.edit_cells_in_columns(
                                            [
                                                p.root.x.saturating_sub(
                                                    vegetation::MAX_PLANT_RADIUS_CELLS,
                                                ),
                                                p.root.z.saturating_sub(
                                                    vegetation::MAX_PLANT_RADIUS_CELLS,
                                                ),
                                            ],
                                            [
                                                p.root
                                                    .x
                                                    .saturating_add(
                                                        vegetation::MAX_PLANT_RADIUS_CELLS,
                                                    )
                                                    .saturating_add(1),
                                                p.root
                                                    .z
                                                    .saturating_add(
                                                        vegetation::MAX_PLANT_RADIUS_CELLS,
                                                    )
                                                    .saturating_add(1),
                                            ],
                                        )
                                        .into_iter()
                                        .collect()
                                    };
                                    let mask = w.legacy_plant_mask(&p);
                                    let cells = model
                                        .voxels
                                        .iter()
                                        .filter(|v| !edited.contains(&p.world_cell(v.cell))
                                            && !mask.is_some_and(|m| m.removes(v.cell)))
                                        .map(|v| {
                                            let color = if merge_woodland_pigments
                                                && p.variant >= vegetation::living_flora::CONIFER
                                            {
                                                // Keep exact native surfaces and limit
                                                // low-contrast per-cell paint variants
                                                // in display quads only.
                                                v.color.map(|c| (c * 160.).round() / 160.)
                                            } else {
                                                v.color
                                            };
                                            (v.cell, v.material as u8, color)
                                        });
                                    counters.assembly_nanos[kind].fetch_add(
                                        assembly_start.elapsed().as_nanos() as u64,
                                        Ordering::Relaxed,
                                    );
                                    let mesh_start = Instant::now();
                                    let mut mesh =
                                        mesh_plant_cells(p.species, cells, key.lod, || cancelled());
                                    // Bound resident payload by content size, not Vec's
                                    // geometric growth slack left during face extraction.
                                    mesh.vertices.shrink_to_fit();
                                    mesh.indices.shrink_to_fit();
                                    counters.mesh_nanos[kind].fetch_add(
                                        mesh_start.elapsed().as_nanos() as u64,
                                        Ordering::Relaxed,
                                    );
                                    Done::Mesh(key, w.revision(), Arc::new(mesh))
                                }
                                Job::Ground(key, p, w, _) => {
                                    let assembly_start = Instant::now();
                                    // Include neighboring roots, then assign every native
                                    // cell to exactly one tile. Source query is independent
                                    // of which placement neighbors are currently resident.
                                    let records = w.vegetation_records_species(
                                        [p.root.x - 8, p.root.z - 8],
                                        [p.root.x + 136, p.root.z + 136],
                                        p.species,
                                    );
                                    let edited: BTreeSet<Cell> = w
                                        .edit_cells_in_columns(
                                            [p.root.x, p.root.z],
                                            [
                                                p.root.x.saturating_add(128),
                                                p.root.z.saturating_add(128),
                                            ],
                                        )
                                        .into_iter()
                                        .collect();
                                    let Some(cells) =
                                        standing_ground_cells(&w, &records, p.root, &edited, || {
                                            cancelled()
                                        })
                                    else {
                                        continue;
                                    };
                                    counters.assembly_nanos[kind].fetch_add(
                                        assembly_start.elapsed().as_nanos() as u64,
                                        Ordering::Relaxed,
                                    );
                                    let mesh_start = Instant::now();
                                    let mut mesh = mesh_ground_cells(
                                        cells.iter().map(|(c, (m, rgb))| (*c, *m, *rgb)),
                                        key.lod,
                                        || cancelled(),
                                    );
                                    // Bound resident payload by content size, not Vec's
                                    // geometric growth slack left during face extraction.
                                    mesh.vertices.shrink_to_fit();
                                    mesh.indices.shrink_to_fit();
                                    counters.mesh_nanos[kind].fetch_add(
                                        mesh_start.elapsed().as_nanos() as u64,
                                        Ordering::Relaxed,
                                    );
                                    Done::Mesh(key, w.revision(), Arc::new(mesh))
                                }
                            };
                            if cancelled() {
                                continue;
                            }
                            // Never block cancellation behind a stalled renderer/full result queue.
                            timing.completed = true;
                            // This timer measures CPU generation, excluding backpressure.
                            drop(timing);
                            let mut output = (generation, done);
                            loop {
                                match results.try_send(output) {
                                    Ok(()) => break,
                                    Err(mpsc::TrySendError::Full(v)) => {
                                        output = v;
                                        if cancelled() {
                                            break;
                                        }
                                        thread::park_timeout(std::time::Duration::from_millis(1));
                                    }
                                    Err(_) => return,
                                }
                            }
                        }
                    })
                    .expect("vegetation worker")
            })
            .collect();
        let reference = config.reference;
        Self {
            visibility_benchmark: false,
            benchmark_radius: 0.,
            benchmark_cube: None,
            benchmark_base_radii: [
                config.grass_radius_m,
                config.flower_radius_m,
                config.tree_radius_m,
            ],
            shadows_enabled: true,
            matched_tree_lods,
            naadf_owner: None,
            naadf_retirement: None,
            naadf_omitted: 0,
            naadf_omitted_keys: BTreeSet::new(),
            edits: PlantEdits::from_world(&world),
            world,
            config,
            tx: Some(tx),
            rx,
            workers,
            job_counters,
            epoch,
            content_epoch: 1,
            tiles: BTreeMap::new(),
            meshes: BTreeMap::new(),
            mesh_costs: BTreeMap::new(),
            pending_tiles: BTreeSet::new(),
            pending_meshes: BTreeSet::new(),
            mesh_sources: BTreeMap::new(),
            mesh_cancellation,
            local_edit_updates: 0,
            local_edit_cancelled_jobs: 0,
            local_edit_reused_tiles: 0,
            tile_started: BTreeMap::new(),
            mesh_started: BTreeMap::new(),
            prediction: StreamingPrediction::default(),
            prediction_enabled: std::env::var("FRONTIER_VEGETATION_PREDICTION").as_deref()
                != Ok("off"),
            tick: 0,
            center: None,
            stable_frame: None,
            previous_lods: BTreeMap::new(),
            shadow_lods: BTreeMap::new(),
            shadow_lifecycle: ShadowLifecycle::default(),
            shadow_transitions_enabled: !matches!(
                std::env::var("FRONTIER_SHADOW_TRANSITIONS").as_deref(),
                Ok("off" | "0")
            ),
            grouped_ground: None,
            woodland_crowns: woodland,
            crown_display: presentation.crowns,
            branch_floor: render_option("FRONTIER_WOODLAND_BRANCH_FLOOR", living_woods),
            direct_far_crowns: render_option("FRONTIER_WOODLAND_DIRECT_FAR", living_woods),
            radial_ground_fade: living_woods
                && render_option("FRONTIER_WOODLAND_RADIAL_GROUND_FADE", true),
            batch_far_placement: render_option("FRONTIER_WOODLAND_BATCH_PLACEMENT", living_woods),
            cpu_cache_bytes: if reference { 768 } else { 160 } * 1024 * 1024,
            gpu_cache_bytes: if reference { 1024 } else { 256 } * 1024 * 1024,
            native_detail_distance_m: 0.,
            lod_curve: None,
            background_paused: false,
            ground_inspection: Vec::new(),
            #[cfg(test)]
            regroup_builds: 0,
        }
    }
    pub(crate) fn crown_display(&self) -> CrownDisplay {
        self.crown_display
    }

    /// Memory pressure suppresses new speculative work without cancelling valid
    /// completions or changing existing display/cache ownership.
    pub(crate) fn set_naadf_owner(
        &mut self,
        owner: Option<Arc<crate::naadf::ownership::Ownership>>,
    ) {
        if self.naadf_owner.as_ref().map(|o| o.id) == owner.as_ref().map(|o| o.id) {
            return;
        }
        if let Some(o) = &owner {
            self.shadow_lifecycle.exclude_naadf(o);
        }
        self.naadf_omitted_keys.clear();
        self.naadf_owner = owner;
        self.stable_frame = None;
        self.grouped_ground = None;
        if self.woodland_crowns {
            // Box ownership changes masking and admission. Already requested
            // plants and meshes still represent the same source revision and
            // can become the raster fallback when the moving box departs.
            return;
        }
        self.epoch.fetch_add(1, Ordering::Relaxed);
        // Placement jobs share the cancellation epoch. Their old completions
        // may never arrive, so both demand sets must become eligible to retry.
        self.pending_tiles.clear();
        self.tile_started.clear();
        self.pending_meshes.clear();
        self.mesh_sources.clear();
        self.mesh_started.clear();
    }
    pub(crate) fn set_naadf_retirement(&mut self, r: Option<crate::naadf::ownership::Retirement>) {
        if self.naadf_retirement != r {
            self.naadf_retirement = r;
            self.stable_frame = None;
        }
    }
    pub(crate) fn set_visibility_benchmark(&mut self, enabled: bool, radius: f64, eye: [f64; 3]) {
        if self.visibility_benchmark == enabled && self.benchmark_radius == radius {
            return;
        }
        self.visibility_benchmark = enabled;
        self.benchmark_radius = radius;
        self.config.grass_radius_m = self.benchmark_base_radii[0];
        self.config.flower_radius_m = self.benchmark_base_radii[1];
        self.benchmark_cube = enabled.then(|| {
            let root_m = crate::naadf::stream::root_size_m();
            let c = eye.map(|v| (v / root_m).floor() * root_m);
            [c.map(|v| v - radius), c.map(|v| v + radius)]
        });
        if enabled {
            // Enumerate enough placement records for the whole comparison cube.
            // Outside it retain the ordinary species-specific draw distances.
            self.config.grass_radius_m = self.config.grass_radius_m.max(radius * 2. + 8.);
            self.config.flower_radius_m = self.config.flower_radius_m.max(radius * 2. + 8.);
        }
        self.stable_frame = None;
        self.grouped_ground = None;
    }
    pub(crate) fn set_shadows_enabled(&mut self, enabled: bool) {
        if self.shadows_enabled != enabled {
            self.shadows_enabled = enabled;
            self.stable_frame = None;
            if !enabled {
                self.shadow_lifecycle.clear();
            }
        }
    }
    pub fn set_background_paused(&mut self, paused: bool) {
        self.background_paused = paused;
    }
    pub fn ground_inspection(&self) -> &[GroundInspection] {
        &self.ground_inspection
    }
    pub(crate) fn set_lod_curve(&mut self, curve: &crate::lod_curve::LodCurve) {
        if self.lod_curve.as_ref() != Some(curve) {
            self.lod_curve = Some(curve.clone());
            self.stable_frame = None;
        }
    }
    /// Set bounded development resources without changing canonical plants.
    pub fn configure_resources(
        &mut self,
        cpu_cache_bytes: usize,
        gpu_cache_bytes: usize,
        max_triangles: usize,
        native_detail_distance_m: f64,
    ) {
        let detail = if native_detail_distance_m.is_finite() {
            native_detail_distance_m.clamp(0., 512.)
        } else {
            8.
        };
        if (
            self.cpu_cache_bytes,
            self.gpu_cache_bytes,
            self.config.max_triangles,
            self.native_detail_distance_m,
        ) != (cpu_cache_bytes, gpu_cache_bytes, max_triangles, detail)
        {
            self.cpu_cache_bytes = cpu_cache_bytes;
            self.gpu_cache_bytes = gpu_cache_bytes;
            self.config.max_triangles = max_triangles;
            self.native_detail_distance_m = detail;
            self.stable_frame = None;
        }
    }
    pub fn local_edit_stats_json(&self) -> String {
        format!("{{\"local_updates\":{},\"retained_placement_tiles\":{},\"cancelled_mesh_jobs\":{},\"live_cancel_tokens\":{},\"placement_depends_on_edits\":false}}",
            self.local_edit_updates, self.local_edit_reused_tiles, self.local_edit_cancelled_jobs,
            self.mesh_cancellation.lock().unwrap().len())
    }
    /// Replace an immutable snapshot. Local overrides preserve source-derived
    /// placement and valid content jobs; changed mesh identities cannot draw.
    pub fn set_world(&mut self, world: World) {
        self.stable_frame = None;
        if self.world.shares_terrain_source_lineage(&world) {
            let mut changed = self.world.changed_edit_cells(&world);
            for (root, species) in self.world.changed_legacy_plant_roots(&world) {
                changed.push(root);
                if species != Species::Rowan {
                    // A clipped floor plant may contribute to all four adjacent
                    // tile meshes after crossing a 128-cell tile corner.
                    for dx in [-8, 8] {
                        for dz in [-8, 8] {
                            changed.push(Cell { x: root.x + dx, z: root.z + dz, ..root });
                        }
                    }
                }
            }
            let next_edits = PlantEdits::from_world(&world);
            self.local_edit_updates += 1;
            if vegetation::uses_decorative_ground_cover() {
                // Ground details depend on the terrain and fluid in their own
                // columns. Keep ready tiles that the edit did not touch.
                let edge = ground_detail::tile_cells();
                let dirty: BTreeSet<_> = changed
                    .iter()
                    .map(|cell| [cell.x.div_euclid(edge), cell.z.div_euclid(edge)])
                    .collect();
                self.tiles.retain(|tile, _| {
                    tile.species != ground_detail::TILE_SPECIES
                        || !dirty.contains(&[tile.x, tile.z])
                });
                // In-flight decorative tiles carry their source revision.
                self.pending_tiles
                    .retain(|tile| tile.species != ground_detail::TILE_SPECIES);
                self.tile_started
                    .retain(|tile, _| tile.species != ground_detail::TILE_SPECIES);
            }
            self.local_edit_reused_tiles += self.tiles.len() as u64;
            // Canonical placement and ecological shade are defined by the immutable
            // source, independently of overrides. Their tiles/groups remain
            // valid, including unfinished placement jobs and camera history.
            self.shadow_lifecycle.invalidate_cells(&changed);
            let invalid: Vec<_> = self
                .mesh_sources
                .iter()
                .filter_map(|(&key, p)| {
                    let affected = changed.iter().any(|e| edit_touches_plant(p, e));
                    // Unedited tree templates are reusable at other placements.
                    (affected
                        && (key.species != 2 || key.edit_id != 0)
                        && next_edits.id(p) != key.edit_id)
                        .then_some(key)
                })
                .collect();
            let cancellation = self.mesh_cancellation.lock().unwrap();
            for key in invalid {
                for ((_, candidate), token) in cancellation.iter() {
                    if *candidate == key {
                        token.store(true, Ordering::Relaxed);
                    }
                }
                self.local_edit_cancelled_jobs += u64::from(self.pending_meshes.remove(&key));
                self.mesh_sources.remove(&key);
                self.mesh_started.remove(&key);
            }
            self.edits = next_edits;
            self.world = world;
            return;
        }
        self.previous_lods.clear();
        self.shadow_lods.clear();
        self.shadow_lifecycle.clear();
        self.grouped_ground = None;
        self.edits = PlantEdits::from_world(&world);
        self.world = world;
        self.content_epoch = self.epoch.fetch_add(1, Ordering::Relaxed).wrapping_add(1);
        self.tiles.clear();
        // Unedited individual models are independent of terrain/root height.
        // Ground tiles also depend on source placement/height, so invalidate
        // them even when a replacement source happens to share its revision.
        self.meshes.retain(|k, _| k.species == 2 && k.edit_id == 0);
        self.mesh_costs
            .retain(|k, _| k.species == 2 && k.edit_id == 0);
        self.pending_tiles.clear();
        self.pending_meshes.clear();
        self.mesh_sources.clear();
        self.mesh_cancellation.lock().unwrap().clear();
        self.center = None;
        self.tile_started.clear();
        self.mesh_started.clear();
        self.prediction = StreamingPrediction::default();
    }
    pub fn update(
        &mut self,
        camera: [f64; 3],
        viewport_height: u32,
        fov_y: f32,
        world_revision: u64,
    ) -> VegetationFrame {
        self.update_inner(camera, viewport_height, fov_y, world_revision, None)
    }
    /// Frustum culling affects display selection only; all-heading placement
    /// demand remains warm for camera turns. FOV is vertical radians.
    pub fn update_view(
        &mut self,
        camera: [f64; 3],
        viewport_height: u32,
        fov_y: f32,
        world_revision: u64,
        forward: [f64; 3],
        aspect: f32,
    ) -> VegetationFrame {
        self.update_inner(
            camera,
            viewport_height,
            fov_y,
            world_revision,
            CullView::new(camera, forward, fov_y, aspect),
        )
    }
    pub(crate) fn update_camera_view(
        &mut self,
        camera: crate::Camera,
        viewport_height: u32,
        world_revision: u64,
        aspect: f32,
    ) -> VegetationFrame {
        let fov_y = camera.fov_y.to_radians();
        let eye = camera.position.to_array();
        let view = CullView::with_up(
            eye,
            camera.direction().as_dvec3(),
            camera.view_up().as_dvec3(),
            fov_y,
            aspect,
        );
        self.update_inner(eye, viewport_height, fov_y, world_revision, view)
    }
    fn update_inner(
        &mut self,
        camera: [f64; 3],
        viewport_height: u32,
        fov_y: f32,
        world_revision: u64,
        view: Option<CullView>,
    ) -> VegetationFrame {
        let now = Instant::now();
        let mut working = vegetation_cpu_profile().then_some(now);
        let mut stage_ms = [0.; 7];
        let mut lap = |stage: usize| {
            if let Some(last) = working.as_mut() {
                let end = Instant::now();
                stage_ms[stage] = (end - *last).as_secs_f64() * 1000.;
                *last = end;
            }
        };
        let mut lead = self.prediction.update(camera, now);
        if !self.prediction_enabled {
            lead = [0.; 2];
            self.prediction.velocity = [0.; 2];
        }
        let key = StableFrameKey::new(
            camera,
            viewport_height,
            fov_y,
            world_revision,
            &self.config,
            view,
        );
        // Release retained frame Arcs before changed demand can evict geometry.
        if self
            .stable_frame
            .as_ref()
            .is_some_and(|(old, _)| old != &key)
        {
            self.stable_frame = None;
        }
        let c = Cell::from_meters(camera);
        let center = [c.x.div_euclid(TILE_CELLS), c.z.div_euclid(TILE_CELLS)];
        if self.center != Some(center) {
            let neighbor = self.center.is_some_and(|old| {
                old[0].abs_diff(center[0]) <= 1 && old[1].abs_diff(center[1]) <= 1
            });
            self.center = Some(center);
            if !self.woodland_crowns || !neighbor || !retain_neighbor_tree_work() {
                self.epoch.fetch_add(1, Ordering::Relaxed);
                self.pending_tiles.clear();
                self.pending_meshes.clear();
                self.mesh_sources.clear();
                self.tile_started.clear();
                self.mesh_started.clear();
            }
        }
        let mut drained = false;
        while let Ok((generation, done)) = self.rx.try_recv() {
            // Camera epochs can reuse content. A new immutable source snapshot
            // cannot consume completions from the preceding snapshot, even if
            // their externally supplied revision numbers happen to match.
            if generation < self.content_epoch {
                continue;
            }
            let current_generation = generation == self.epoch.load(Ordering::Relaxed);
            drained = true;
            self.stable_frame = None;
            match done {
                Done::FarTreeTiles(pages) => {
                    for (tile, records) in pages {
                        self.accept_placement(tile, records, current_generation, now);
                    }
                }
                Done::Tile(t, revision, p) => {
                    if t.species == ground_detail::TILE_SPECIES && revision != self.world.revision()
                    {
                        continue;
                    }
                    self.accept_placement(t, p, current_generation, now);
                }
                Done::Mesh(k, r, m) => {
                    let valid = r == self.world.revision()
                        || (k.species == 2 && k.edit_id == 0)
                        || self
                            .mesh_sources
                            .get(&k)
                            .is_some_and(|p| self.edits.id(p) == k.edit_id);
                    if current_generation {
                        self.pending_meshes.remove(&k);
                        self.mesh_sources.remove(&k);
                        if let Some(start) = self.mesh_started.remove(&k) {
                            self.prediction.observe_latency(start, now);
                        }
                    }
                    if valid {
                        self.mesh_costs
                            .insert(k, (m.color_triangles(), self.tick.wrapping_add(1)));
                        self.meshes.insert(k, (m, self.tick.wrapping_add(1)));
                    }
                }
            }
        }
        if !drained && self.pending_tiles.is_empty() && self.pending_meshes.is_empty() {
            if let Some((old, frame)) = &self.stable_frame {
                if old == &key {
                    let mut cached = frame.clone();
                    cached.stats.cached_exact_view = true;
                    cached.stats.jobs = self.job_counters.snapshot(self.workers.len());
                    cached.stats.tree_lod_changes = 0;
                    cached.stats.selected_mesh_evictions = 0;
                    cached.stats.selected_mesh_evicted_bytes = 0;
                    cached.stats.shadow_lod_changes = 0;
                    cached.stats.tree_refinements = 0;
                    cached.stats.tree_coarsenings = 0;
                    cached.stats.prediction_horizon_ms = self.prediction.horizon() * 1000.;
                    cached.stats.prediction_lead_m = lead[0].hypot(lead[1]);
                    return cached;
                }
            }
        }
        // LRU age is a selection-build epoch. Idle cache hits neither age
        // demanded geometry nor make unused content artificially recent.
        self.tick = self.tick.wrapping_add(1);
        #[cfg(test)]
        {
            self.regroup_builds += 1;
        }
        self.ground_inspection.clear();
        let mut stats = VegetationStats {
            tree_radius_m: self.config.tree_radius_m,
            grass_radius_m: self.config.grass_radius_m,
            flower_radius_m: self.config.flower_radius_m,
            shadow_lifecycle_enabled: self.shadow_transitions_enabled,
            prediction_horizon_ms: self.prediction.horizon() * 1000.,
            prediction_lead_m: lead[0].hypot(lead[1]),
            reference: self.config.reference,
            jobs: self.job_counters.snapshot(self.workers.len()),
            mesh_budget_bytes: self.cpu_cache_bytes,
            gpu_budget_bytes: self.gpu_cache_bytes,
            ..Default::default()
        };
        let mut batches: BTreeMap<MeshKey, VegetationBatch> = BTreeMap::new();
        // A revision without its new immutable snapshot must never resurrect edits.
        if world_revision != self.world.revision() {
            stats.pending_jobs = 1;
            return VegetationFrame {
                origin: [c.x, c.y, c.z],
                batches: Vec::new(),
                shadow_batches: Vec::new(),
                shadow_transitions: Vec::new(),
                shadow_coverage: Vec::new(),
                shadow_inspection: Vec::new(),
                stats,
            };
        }
        let radii = [
            self.config.grass_radius_m,
            self.config.flower_radius_m,
            self.config.tree_radius_m,
        ];
        let mut demand = Vec::new();
        let decorative = vegetation::uses_decorative_ground_cover();
        let species_range = if decorative { 2..4u8 } else { 0..3u8 };
        let cell_m = voxel_size();
        let eye_offset_x = camera[0] - c.x as f64 * cell_m;
        let eye_offset_z = camera[2] - c.z as f64 * cell_m;
        let native_radius = self.native_detail_distance_m;
        let native_tile_m = TILE_CELLS as f64 * cell_m;
        for s in species_range {
            let (radius, span, tile_center) = if s == ground_detail::TILE_SPECIES {
                let edge = ground_detail::tile_cells();
                (
                    radii[0].max(radii[1]).min(56.),
                    edge as f64 * voxel_size(),
                    [c.x.div_euclid(edge), c.z.div_euclid(edge)],
                )
            } else {
                (radii[s as usize].clamp(0., 1536.), native_tile_m, center)
            };
            let padding = span * (23. / 32.);
            let detail = s == ground_detail::TILE_SPECIES;
            // Predict placement only. Mesh generation still follows final
            // budget admission below, preventing speculative variant churn.
            // Bound enumeration by the existing tile budget even at aircraft speed.
            let bounded_lead = lead.map(|v| {
                v.clamp(
                    -(self.config.max_tiles as f64).sqrt() * 32.,
                    (self.config.max_tiles as f64).sqrt() * 32.,
                )
            });
            // Fine details only need the walk-sized window. Trees continue
            // to use the existing movement prediction.
            let bounded_lead = if detail { [0.; 2] } else { bounded_lead };
            let lead2 = bounded_lead[0].powi(2) + bounded_lead[1].powi(2);
            let search_radius = radius + padding;
            let search_radius2 = search_radius * search_radius;
            let n = ((radius + lead2.sqrt()) / span).ceil() as i64 + 1;
            for dz in -n..=n {
                for dx in -n..=n {
                    let t = Tile {
                        species: s,
                        x: tile_center[0] + dx,
                        z: tile_center[1] + dz,
                    };
                    let x = (t.x as f64 + 0.5) * span;
                    let z = (t.z as f64 + 0.5) * span;
                    let delta = [x - camera[0], z - camera[2]];
                    let along = if lead2 > 0. {
                        ((delta[0] * bounded_lead[0] + delta[1] * bounded_lead[1]) / lead2)
                            .clamp(0., 1.)
                    } else {
                        0.
                    };
                    let swept_x = delta[0] - bounded_lead[0] * along;
                    let swept_z = delta[1] - bounded_lead[1] * along;
                    if swept_x * swept_x + swept_z * swept_z <= search_radius2 {
                        let d = (delta[0] * delta[0] + delta[1] * delta[1]).sqrt();
                        let deadline = if d <= search_radius {
                            0.
                        } else {
                            self.prediction.time_to_need(delta, search_radius)
                        };
                        demand.push((deadline, d, t));
                    }
                }
            }
        }
        demand.sort_unstable_by(|a, b| {
            a.0.total_cmp(&b.0)
                .then(a.1.total_cmp(&b.1))
                .then(a.2.cmp(&b.2))
        });
        demand.truncate(self.config.max_tiles);
        lap(0);
        stats.predicted_tiles = demand
            .iter()
            .filter(|(deadline, _, _)| *deadline > 0.)
            .count();
        let epoch = self.epoch.load(Ordering::Relaxed);
        let mut submitted = 0;
        // (coverage/refinement, fair class, distance, key, source, ground).
        let mut mesh_requests = Vec::new();
        self.naadf_omitted = 0;
        let mut omitted_keys = BTreeSet::new();
        let mut nondelegated_templates = BTreeSet::new();
        let mut plants = Vec::new();
        let mut offscreen = Vec::new();
        let mut group_key: Vec<_> = demand
            .iter()
            .map(|(_, _, t)| *t)
            .filter(|t| t.species < 2 && self.tiles.contains_key(t))
            .collect();
        group_key.sort_unstable();
        let previous = self
            .grouped_ground
            .take()
            .filter(|(key, _)| key == &group_key);
        let ground_reused = previous.is_some();
        let mut ground = previous.map_or_else(BTreeMap::new, |(_, groups)| groups);
        let retirement = self.naadf_retirement;
        let retiring_padding = 256. * cell_m;
        let mut details = Vec::new();
        let batch_far_placement = self.woodland_crowns && self.batch_far_placement;
        let mut far_tree_tiles = Vec::new();
        // In dense woods allow the existing LRU to retain briefly covered
        // meshes. A shrub leaving the moving box already has its raster
        // fallback, and we can skip tracking every unrelated tree identity.
        let evict_delegated_meshes = !self.woodland_crowns;
        for (deadline, tile_distance, t) in demand {
            if let Some(tile) = self.tiles.get_mut(&t) {
                tile.used = self.tick;
                if self.woodland_crowns
                    && t.species == 2
                    && !self.visibility_benchmark
                    && tile_distance > 104. + native_tile_m
                    && tile.tree_envelope.zip(view.as_ref()).is_some_and(
                        |((center, radius), view)| !view.intersects_sphere(center, radius),
                    )
                {
                    stats.culled_tree_tiles += 1;
                    continue;
                }
                let records = &tile.records;
                if t.species == ground_detail::TILE_SPECIES {
                    details.extend_from_slice(records);
                    continue;
                }
                let nearby_shrubs = tile_distance <= 88. + native_tile_m * (23. / 32.);
                let nearby_saplings = tile_distance <= 175. + native_tile_m * (23. / 32.);
                let owner = self.naadf_owner.as_ref().filter(|o| {
                    let x = t.x as f64 * native_tile_m;
                    let z = t.z as f64 * native_tile_m;
                    x < o.bounds[1][0]
                        && x + native_tile_m >= o.bounds[0][0]
                        && z < o.bounds[1][2]
                        && z + native_tile_m >= o.bounds[0][2]
                });
                for p in records.iter() {
                    if p.species != Species::Rowan {
                        if ground_reused {
                            continue;
                        }
                        for x in (p.root.x - 8).div_euclid(128)..=(p.root.x + 8).div_euclid(128) {
                            for z in (p.root.z - 8).div_euclid(128)..=(p.root.z + 8).div_euclid(128)
                            {
                                ground.entry((t.species, x, z)).or_default().push(*p);
                            }
                        }
                        continue;
                    }
                    let shrub = p.is_shrub();
                    if shrub && !nearby_shrubs || p.is_sapling() && !nearby_saplings {
                        continue;
                    }
                    if owner.is_some_and(|o| o.plant(p)) {
                        self.naadf_omitted += 1;
                        if evict_delegated_meshes {
                            omitted_keys.insert(MeshKey {
                                species: 2,
                                variant: p.variant,
                                seed: p.seed,
                                tile: [0; 2],
                                lod: 0,
                                edit_id: 0,
                            });
                        }
                        continue;
                    }
                    // Ownership belongs to an instance. Geometry keys can be
                    // shared by independently placed trees (including source
                    // hash collisions), so an owned instance cannot evict a
                    // template still needed by a non-owned instance. Collect
                    // before frustum culling to keep heading changes reusable.
                    if evict_delegated_meshes {
                        nondelegated_templates.insert(MeshKey {
                            species: 2,
                            variant: p.variant,
                            seed: p.seed,
                            tile: [0; 2],
                            lod: 0,
                            edit_id: 0,
                        });
                    }
                    let dx = (p.root.x - c.x) as f64 * cell_m - eye_offset_x;
                    let dz = (p.root.z - c.z) as f64 * cell_m - eye_offset_z;
                    let root_y = p.root.y as f64 * cell_m;
                    let height = p.extent_cells().1;
                    let vertical = (root_y - camera[1])
                        .max(camera[1] - root_y - (height + 8) as f64 * cell_m)
                        .max(0.);
                    let distance2 = dx * dx + dz * dz + vertical * vertical;
                    let radius = tree_draw_radius(p, radii[2]);
                    if distance2 < radius * radius {
                        let distance = distance2.sqrt();
                        if view.as_ref().is_none_or(|v| v.plant_visible(p))
                            || within_native_plant_radius(distance, native_radius)
                        {
                            plants.push((distance, *p));
                        } else {
                            stats.culled_instances += 1;
                            if distance < 96. {
                                offscreen.push((distance, *p));
                            }
                        }
                    }
                }
            } else {
                stats.missing_tiles += 1;
                // A not-yet-enumerated tile may contain outgoing objects.
                // Ignore speculative tiles and conservatively cover the roots
                // plus their maximum horizontal extent; height is unknown.
                if t.species != ground_detail::TILE_SPECIES
                    && deadline == 0.
                    && retirement.is_some_and(|r| {
                        r.touches([
                            [
                                t.x as f64 * native_tile_m - retiring_padding,
                                f64::NEG_INFINITY,
                                t.z as f64 * native_tile_m - retiring_padding,
                            ],
                            [
                                (t.x + 1) as f64 * native_tile_m + retiring_padding,
                                f64::INFINITY,
                                (t.z + 1) as f64 * native_tile_m + retiring_padding,
                            ],
                        ])
                    })
                {
                    stats.naadf_retire_unresolved += 1;
                }
                if !self.background_paused
                    && submitted < self.workers.len()
                    && !self.pending_tiles.contains(&t)
                {
                    if batch_far_placement && t.species == 2 && tile_distance > 160. {
                        far_tree_tiles.push(t);
                        if far_tree_tiles.len() == 4 {
                            submitted +=
                                usize::from(self.submit_far_trees(&mut far_tree_tiles, epoch, now));
                        }
                    } else if self
                        .tx
                        .as_ref()
                        .unwrap()
                        .try_send(Job::Tile(t, self.world.clone(), epoch))
                        .is_ok()
                    {
                        self.pending_tiles.insert(t);
                        self.tile_started.insert(t, now);
                        submitted += 1;
                    }
                }
            }
        }
        if !far_tree_tiles.is_empty() && submitted < self.workers.len() {
            submitted += usize::from(self.submit_far_trees(&mut far_tree_tiles, epoch, now));
        }

        let mut retiring_ground = std::collections::HashSet::new();
        for (&(s, x, z), records) in &ground {
            let dx = (x as f64 + 0.5) * 8. - camera[0];
            let dz = (z as f64 + 0.5) * 8. - camera[2];
            // Placement records already contain canonical terrain height. Their
            // conservative vertical union needs no noise/model evaluation and
            // remains valid when a patch contains plants on different slopes.
            let (low, high) = records
                .iter()
                .fold((i64::MAX, i64::MIN), |(low, high), plant| {
                    (low.min(plant.root.y), high.max(plant.root.y))
                });
            if self
                .naadf_owner
                .as_ref()
                .is_some_and(|o| o.ground(x, z, low, high))
            {
                self.naadf_omitted += 1;
                if evict_delegated_meshes {
                    for key in self
                        .meshes
                        .keys()
                        .filter(|k| k.species == s && k.tile == [x, z])
                    {
                        omitted_keys.insert(MeshKey {
                            lod: 0,
                            edit_id: 0,
                            ..*key
                        });
                    }
                }
                continue;
            }
            let distance = distance_with_vertical_bounds(
                dx.hypot(dz),
                camera[1],
                low as f64 * voxel_size(),
                (high + vegetation::living_flora::GROUND_HEIGHT + 2) as f64 * voxel_size(),
            );
            let cube_overlap = self.benchmark_cube.is_some_and(|b| {
                (x + 1) as f64 * 8. > b[0][0]
                    && x as f64 * 8. < b[1][0]
                    && (z + 1) as f64 * 8. > b[0][2]
                    && z as f64 * 8. < b[1][2]
                    && (high + vegetation::living_flora::GROUND_HEIGHT + 2) as f64 * voxel_size()
                        >= b[0][1]
                    && low as f64 * voxel_size() <= b[1][1]
            });
            let ordinary_radius = if self.visibility_benchmark {
                self.benchmark_base_radii[s as usize]
            } else {
                radii[s as usize]
            };
            if distance > ordinary_radius + 5.7 && !cube_overlap {
                continue;
            }

            // Residency is all-heading. Exact GPU mesh bounds cull color draws;
            // turning must not change ground admission, LOD history or cache age.
            let p = PlantRecord {
                species: species(s),
                variant: u8::MAX,
                seed: mix(self.world.seed()
                    ^ mix(x as u64)
                    ^ (z as u64).rotate_left(31)
                    ^ s as u64),
                root: Cell {
                    x: x * 128,
                    y: 0,
                    z: z * 128,
                },
                rotation: 0,
            };
            if retirement.is_some_and(|r| {
                r.touches(crate::naadf::ownership::Ownership::ground_bounds(
                    x, z, low, high,
                ))
            }) {
                retiring_ground.insert((s, x, z));
            }
            plants.push((distance, p));
        }
        omitted_keys.retain(|key| !nondelegated_templates.contains(key));
        // An outside placement may arrive after this template was previously
        // classified as wholly delegated; retract that cumulative GPU eviction.
        self.naadf_omitted_keys
            .retain(|key| !nondelegated_templates.contains(key));
        self.naadf_omitted_keys.extend(omitted_keys.iter().copied());
        if !omitted_keys.is_empty() {
            let keep = |k: &MeshKey| {
                !omitted_keys.contains(&MeshKey {
                    lod: 0,
                    edit_id: 0,
                    ..*k
                })
            };
            self.meshes.retain(|k, _| keep(k));
            self.mesh_costs.retain(|k, _| keep(k));
        }
        self.grouped_ground = Some((group_key, ground));
        let edits = &self.edits;
        let projection = viewport_height as f64 / (2. * (fov_y as f64 * 0.5).tan().max(0.01));
        let curve = self
            .lod_curve
            .as_ref()
            .filter(|curve| **curve != Default::default());
        let curve_bias = |distance| curve.map_or(0., |curve| curve.at_distance(distance));
        let adjusted_lod = |automatic, distance, coarsest, bias| {
            if bias == 0. {
                automatic
            } else {
                crate::lod_curve::adjusted_stride(
                    automatic,
                    lod_pixels(distance, projection),
                    coarsest,
                    bias,
                )
            }
        };
        // Worker meshes contain four vertices and six u32 indices per quad,
        // with both vectors shrunk before publication. Charge the CPU payload
        // during admission, before any selected mesh can be evicted by the LRU.
        // Instance multiplicity is conservatively charged as distinct geometry.
        let cpu_bytes_per_triangle =
            2 * std::mem::size_of::<VegetationVertex>() + 3 * std::mem::size_of::<u32>();
        let cpu_triangle_capacity = self.cpu_cache_bytes / cpu_bytes_per_triangle;
        let needs_tree_shadows = self.shadows_enabled
            && (!offscreen.is_empty()
                || plants
                    .iter()
                    .any(|(distance, p)| p.species == Species::Rowan && *distance < 96.));
        let shadow_triangle_budget = if needs_tree_shadows {
            TREE_SHADOW_TRIANGLE_BUDGET.min(cpu_triangle_capacity / 4)
        } else {
            0
        };
        let mut selection_config = self.config.clone();
        selection_config.max_triangles =
            selection_config
                .max_triangles
                .min(cpu_triangle_capacity.saturating_sub(
                    shadow_triangle_budget.max(self.shadow_lifecycle.geometry_triangles()),
                ));
        // A ready distant crown already has its final display template. It
        // needs one analytic admission and can skip near-model LOD searches
        // and the distance sort. Missing geometry or special ownership uses
        // the regular path and preserves its normal priority.
        let mut far_crowns: BTreeMap<MeshKey, VegetationBatch> = BTreeMap::new();
        let mut far_count = 0usize;
        let tree_budget = selection_config.max_triangles.saturating_mul(65) / 100;
        if self.woodland_crowns
            && !self.config.reference
            && !self.visibility_benchmark
            && !self.matched_tree_lods
            && self.direct_far_crowns
            && plants.len() <= selection_config.max_instances
            && plants.len() <= tree_budget / CROWN_ATLAS_TRIANGLES
        {
            plants.retain(|(distance, plant)| {
                // Trees this far have completed the color hysteresis band.
                // They all use stride 16 until they reenter the regular
                // selector, so they need no individual LOD history here.
                if *distance <= 245.
                    || within_native_plant_radius(*distance * PLANT_LOD_EXIT_SCALE, native_radius)
                    || adjusted_lod(16, *distance, 16, curve_bias(*distance)) < 16
                    || plant.species != Species::Rowan
                    || plant.variant < vegetation::living_flora::CONIFER
                    || edits.id(plant) != 0
                    || retirement.is_some_and(|r| {
                        r.touches(crate::naadf::ownership::Ownership::plant_bounds(plant))
                    })
                {
                    return true;
                }
                let identity = MeshKey {
                    species: 2,
                    variant: plant.variant,
                    seed: plant.seed,
                    tile: [0; 2],
                    lod: 0,
                    edit_id: 0,
                };
                let key = tree_display_key(identity, 16, true);
                let radius = tree_draw_radius(plant, radii[2]);
                let fade = ((radius - distance) / (radius * 0.2).max(1.)).clamp(0., 1.) as f32;
                let batch = match far_crowns.entry(key) {
                    std::collections::btree_map::Entry::Occupied(batch) => batch.into_mut(),
                    std::collections::btree_map::Entry::Vacant(batch) => {
                        let Some((mesh, used)) = self.meshes.get_mut(&key) else {
                            return true;
                        };
                        if mesh
                            .woodland_volume
                            .as_ref()
                            .is_none_or(|v| v.atlas.is_none())
                        {
                            return true;
                        }
                        *used = self.tick;
                        batch.insert(VegetationBatch {
                            key,
                            mesh: mesh.clone(),
                            instances: Vec::new(),
                        })
                    }
                };
                batch.instances.push(plant_instance(plant, key, fade));
                far_count += 1;
                if self
                    .previous_lods
                    .remove(&identity)
                    .is_some_and(|old| old < 16)
                {
                    stats.tree_lod_changes += 1;
                    stats.tree_coarsenings += 1;
                }
                false
            });
        }
        // These resident crowns have already won admission. Charge their
        // instance and geometry budget before either nearby renderer spends it.
        stats.demanded_by_species[2] += far_count;
        stats.ready_by_species[2] += far_count;
        stats.selected_by_species[2] += far_count;
        stats.selected_instances += far_count;
        stats.tree_lod_histogram[4] += far_count;
        stats.triangles += far_count * CROWN_ATLAS_TRIANGLES;
        stats.triangles_by_species[2] += far_count * CROWN_ATLAS_TRIANGLES;
        let tree_budget = tree_budget.saturating_sub(stats.triangles_by_species[2]);
        // Preserve tall silhouettes before spending the remaining geometry
        // budget on small repeated ground cover. Within each class, nearest wins.
        plants.sort_by(|a, b| {
            let priority = |s| match s {
                Species::Rowan => 0,
                Species::Edelweiss | Species::Grass => 1,
            };
            priority(a.1.species)
                .cmp(&priority(b.1.species))
                .then(a.0.total_cmp(&b.0))
                .then(a.1.root.cmp(&b.1.root))
        });
        lap(1);
        let mut remaining_ground_coarse = 0usize;
        let mut ground_reservations = BTreeMap::new();
        let mut ground_coverage_ready = true;
        let mut ground_current_costs = Vec::new();
        if !self.config.reference {
            for (_, p) in plants.iter().filter(|(_, p)| p.species != Species::Rowan) {
                let key = ground_key(p, 8, edits.id(p));
                let identity = tree_identity(key);
                let previous = self.previous_lods.get(&identity).copied();
                let mut baseline = None;
                for lod in [1, 2, 4, 8] {
                    if let Some((mesh, _)) = self.meshes.get(&MeshKey { lod, ..key }) {
                        let cost = mesh.color_triangles();
                        baseline = Some(baseline.map_or(cost, |old: usize| old.min(cost)));
                        if previous == Some(lod) {
                            ground_current_costs.push((identity, cost));
                        }
                    }
                }
                if let Some(cost) = baseline {
                    // Admit feasible cheap cover first; an impossible far patch
                    // cannot reserve away all affordable near geometry.
                    let reserved = if cost
                        <= selection_config
                            .max_triangles
                            .saturating_sub(remaining_ground_coarse)
                    {
                        cost
                    } else {
                        0
                    };
                    ground_reservations.insert(identity, reserved);
                    remaining_ground_coarse = remaining_ground_coarse.saturating_add(reserved);
                } else {
                    // A known but evicted baseline still needs a reservation:
                    // otherwise trees can spend its budget before it is rebuilt.
                    // An unaffordable far patch must not freeze all near refinement.
                    let known = self.mesh_costs.get(&key).map(|(cost, _)| *cost);
                    let room = selection_config
                        .max_triangles
                        .saturating_sub(remaining_ground_coarse);
                    if let Some(cost) = known.filter(|cost| *cost <= room) {
                        ground_reservations.insert(identity, cost);
                        remaining_ground_coarse = remaining_ground_coarse.saturating_add(cost);
                        ground_coverage_ready = false;
                    } else if known.is_none() {
                        ground_coverage_ready = false;
                    }
                }
            }
        }
        // Reserve cheap geometry for every visible tree before any near tree
        // spends the refinement budget. Baseline templates have priority over
        // fine requests, and their actual costs replace speculative estimates.
        let mut remaining_tree_coarse = 0usize;
        // Each visible placement owns a reservation. A procedural seed is a
        // reusable shape identity and can occur at several different roots.
        let mut tree_reservations = vec![0usize; plants.len()];
        let mut tree_current_costs = Vec::new();
        let mut branch_costs = Vec::new();
        let mut tree_coverage_ready = true;
        let branch_distance = projection * 0.115;
        let branch_floor = self.woodland_crowns && self.branch_floor;
        let wants_branches = |p: &PlantRecord, distance: f64, edit_id: u64| {
            branch_floor
                && distance <= branch_distance
                && edit_id == 0
                && p.variant >= vegetation::living_flora::CONIFER
                && !p.is_shrub()
        };
        for (plant_index, (distance, p)) in plants
            .iter()
            .enumerate()
            .filter(|(_, (_, p))| !self.config.reference && p.species == Species::Rowan)
        {
            let key = MeshKey {
                species: 2,
                variant: p.variant,
                seed: p.seed,
                tile: [0; 2],
                lod: 0,
                edit_id: edits.id(p),
            };
            let key = MeshKey {
                lod: if self.woodland_crowns && key.edit_id == 0 {
                    16
                } else {
                    tree_baseline(*distance)
                },
                ..key
            };
            let current = resident_tree_coverage(
                &self.meshes,
                key,
                self.previous_lods.get(&tree_identity(key)).copied(),
                self.woodland_crowns,
            );
            if let Some(current) = current {
                let (mesh, used) = self.meshes.get_mut(&current).unwrap();
                *used = self.tick;
                let cost = mesh.color_triangles();
                // Only detail previously displayed by this stream owns
                // a retention reservation. A new candidate's finest cached
                // mesh must compete for residual room after retained owners.
                if (!self.woodland_crowns
                    || *distance <= 14.
                    || (current.lod == 1
                        && within_native_plant_radius(
                            *distance * PLANT_LOD_EXIT_SCALE,
                            native_radius,
                        )))
                    && self.previous_lods.get(&tree_identity(key)) == Some(&current.lod)
                {
                    tree_current_costs.push((plant_index, cost));
                }
                // First preserve the cheapest already resident representation
                // for every feasible tree. Five direct lookups avoid scanning
                // the cache or requiring historical LOD8 meshes to be rebuilt.
                let baseline = [1, 2, 4, 8, 16]
                    .into_iter()
                    .filter_map(|lod| {
                        self.meshes
                            .get(&tree_display_key(key, lod, self.woodland_crowns))
                            .map(|(m, _)| m.color_triangles())
                    })
                    .min()
                    .unwrap();
                let room = tree_budget.saturating_sub(remaining_tree_coarse);
                let reserved = if baseline <= room { baseline } else { 0 };
                tree_reservations[plant_index] = reserved;
                remaining_tree_coarse = remaining_tree_coarse.saturating_add(reserved);
                if wants_branches(p, *distance, key.edit_id) {
                    if let Some((mesh, _)) = self.meshes.get(&MeshKey { lod: 8, ..key }) {
                        branch_costs.push((plant_index, mesh.color_triangles()));
                    }
                }
            } else if *distance <= 220. {
                // Distant coverage must not freeze nearby refinement.
                tree_coverage_ready = false;
            }
        }
        // Reserve enough branch detail across the nearby stand before an
        // expensive native crown can consume the entire local detail budget.
        // Within each group neighbors have ascending camera distance.
        for (plant_index, current) in branch_costs.into_iter().chain(tree_current_costs) {
            let baseline = tree_reservations[plant_index];
            let extra = current.saturating_sub(baseline);
            if extra > 0 && extra <= tree_budget.saturating_sub(remaining_tree_coarse) {
                tree_reservations[plant_index] = current;
                remaining_tree_coarse = remaining_tree_coarse.saturating_add(extra);
            }
        }
        // Shadow quality is independent of color refinement: a native color
        // mesh must never multiply a tree's shadow-budget cost during a turn.
        let mut shadow_plants: Vec<_> = plants
            .iter()
            .filter(|(d, p)| p.species == Species::Rowan && *d < 96.)
            .map(|(d, p)| (*d, *p, false))
            .chain(offscreen.into_iter().map(|(d, p)| (d, p, true)))
            .collect();
        if !self.shadows_enabled {
            shadow_plants.clear();
        }
        // Heading changes only color visibility, never caster membership.
        // Retained casters share the GPU's 90m entry / 96m exit band.
        shadow_plants.retain(|(distance, p, _)| {
            *distance < 90.
                || self.shadow_lods.contains_key(&MeshKey {
                    species: 2,
                    variant: p.variant,
                    seed: p.seed,
                    tile: [0; 2],
                    lod: 0,
                    edit_id: edits.id(p),
                })
        });
        shadow_plants.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.root.cmp(&b.1.root)));
        shadow_plants.truncate(self.config.max_instances.min(256));
        // Retain affordable existing detail nearest first after cheap ground
        // coverage and tree reservations. Heading never enters this allocation.
        ground_current_costs.sort_by(|a, b| {
            let distance = |key: MeshKey| {
                ((key.tile[0] as f64 + 0.5) * 8. - camera[0])
                    .hypot((key.tile[1] as f64 + 0.5) * 8. - camera[2])
            };
            distance(a.0).total_cmp(&distance(b.0)).then(a.0.cmp(&b.0))
        });
        for (identity, current) in ground_current_costs {
            let baseline = ground_reservations[&identity];
            let extra = current.saturating_sub(baseline);
            if extra
                <= selection_config
                    .max_triangles
                    .saturating_sub(remaining_ground_coarse)
                    .saturating_sub(remaining_tree_coarse)
            {
                ground_reservations.insert(identity, current);
                remaining_ground_coarse = remaining_ground_coarse.saturating_add(extra);
            }
        }
        lap(2);
        let mut rendered_trees = BTreeMap::new();
        for (plant_index, (distance, p)) in plants.into_iter().enumerate() {
            let s = species_id(p.species);
            let radius = tree_draw_radius(&p, radii[s as usize]);
            let fade = ((radius + if s == 2 { 0. } else { 5.7 } - distance)
                / (radius * 0.2).max(1.))
            .clamp(0., 1.) as f32;
            if fade <= 0. {
                continue;
            }
            let needs_restore = if s == 2 {
                retirement.is_some_and(|r| {
                    r.touches(crate::naadf::ownership::Ownership::plant_bounds(&p))
                })
            } else {
                retiring_ground.contains(&(s, p.root.x.div_euclid(128), p.root.z.div_euclid(128)))
            };
            stats.naadf_retire_unresolved += usize::from(needs_restore);
            stats.demanded_by_species[s as usize] += 1;
            let mut lod = selected_stride(distance, projection, &self.config);
            // More conservative tree contour than ground cover.
            if s == 2 {
                lod =
                    tree_target_stride(distance, projection, &self.config, self.matched_tree_lods);
            }
            let edit_id = edits.id(&p);
            let mut key = MeshKey {
                species: s,
                variant: p.variant,
                seed: p.seed,
                tile: if s == 2 {
                    [0; 2]
                } else {
                    [p.root.x.div_euclid(128), p.root.z.div_euclid(128)]
                },
                lod,
                edit_id,
            };
            let previous = self.previous_lods.get(&MeshKey { lod: 0, ..key }).copied();
            let relaxed_distance = distance * PLANT_LOD_EXIT_SCALE;
            let bias = curve_bias(distance);
            let mut finer_tree = false;
            let wants_native = within_native_plant_radius(distance, native_radius);
            let native_exit_band = within_native_plant_radius(relaxed_distance, native_radius);
            if s == 2 && !self.config.reference {
                let target = adjusted_lod(key.lod, distance, 16, bias);
                finer_tree = target < key.lod;
                key.lod = hysteretic_stride(
                    if wants_native { 1 } else { target },
                    if native_exit_band {
                        1
                    } else {
                        adjusted_lod(
                            tree_target_stride(
                                relaxed_distance,
                                projection,
                                &self.config,
                                self.matched_tree_lods,
                            ),
                            relaxed_distance,
                            16,
                            bias,
                        )
                    },
                    previous,
                );
            }
            let force_native =
                self.visibility_benchmark && distance <= self.native_detail_distance_m;
            if force_native {
                key.lod = 1;
                stats.requested_native_unresolved += 1;
            }
            let coarse_key = MeshKey {
                lod: if s != 2 {
                    8
                } else if self.woodland_crowns && key.edit_id == 0 {
                    16
                } else {
                    tree_baseline(distance)
                },
                ..key
            };
            let ground_headroom = if s != 2 && !self.config.reference {
                remaining_ground_coarse = remaining_ground_coarse.saturating_sub(
                    ground_reservations
                        .get(&tree_identity(key))
                        .copied()
                        .unwrap_or(0),
                );
                selection_config
                    .max_triangles
                    .saturating_sub(stats.triangles)
                    .saturating_sub(remaining_ground_coarse)
            } else {
                usize::MAX
            };
            let tree_headroom = if s == 2 && !self.config.reference {
                remaining_tree_coarse =
                    remaining_tree_coarse.saturating_sub(tree_reservations[plant_index]);
                tree_refinement_headroom(
                    selection_config.max_triangles,
                    stats.triangles_by_species[2],
                    remaining_tree_coarse,
                )
                .min(
                    selection_config
                        .max_triangles
                        .saturating_sub(stats.triangles)
                        .saturating_sub(remaining_ground_coarse)
                        .saturating_sub(remaining_tree_coarse),
                )
            } else {
                usize::MAX
            };
            // If fine geometry costs too much, automatically request the next
            // coarser stride. Native desired LOD still drives the quality target.
            let ground_target = if self.config.reference || force_native || wants_native {
                1
            } else {
                let scale = if native_radius > 0. {
                    native_radius
                } else {
                    8.
                };
                hysteretic_stride(
                    adjusted_lod(
                        ground_stride(distance * 8. / scale, projection, &self.config),
                        distance,
                        8,
                        bias,
                    ),
                    adjusted_lod(
                        ground_stride(relaxed_distance * 8. / scale, projection, &self.config),
                        relaxed_distance,
                        8,
                        bias,
                    ),
                    previous,
                )
            };
            let mut request_key = key;
            let shared_baseline = (s == 2
                && self.woodland_crowns
                && !self.config.reference
                && !force_native
                && key.edit_id == 0)
                .then(|| tree_display_key(key, 16, true))
                .filter(|base| !self.meshes.contains_key(base));
            let missing_branch_floor = s == 2
                && key.lod < 8
                && !force_native
                && !wants_native
                && !finer_tree
                && wants_branches(&p, distance, key.edit_id)
                && !self.meshes.contains_key(&MeshKey { lod: 8, ..key });
            if s == 2 && !self.config.reference && !force_native {
                // A path through a dense forest must recover its native
                // trunks and crowns while the rest of the canopy streams.
                let close_tree = wants_native
                    || finer_tree
                    || (self.woodland_crowns && distance <= 14. && key.lod <= 2);
                if let Some(base) = shared_baseline {
                    request_key = base;
                } else if missing_branch_floor {
                    request_key.lod = 8;
                } else if !tree_coverage_ready && distance <= 220. && !close_tree {
                    request_key = resident_tree_coverage(
                        &self.meshes,
                        coarse_key,
                        previous,
                        self.woodland_crowns,
                    )
                    .unwrap_or(coarse_key);
                } else {
                    while request_key.lod < 8 {
                        match self.mesh_costs.get_mut(&request_key) {
                            Some((cost, used))
                                if !tree_lod_admitted(
                                    request_key.lod,
                                    previous,
                                    *cost,
                                    tree_headroom,
                                ) =>
                            {
                                *used = self.tick;
                                request_key.lod *= 2
                            }
                            _ => break,
                        }
                    }
                }
                if shared_baseline.is_none() {
                    request_key = tree_display_key(key, request_key.lod, self.woodland_crowns);
                }
            }
            if s != 2 && !self.config.reference {
                request_key =
                    resident_coverage_key(&self.meshes, coarse_key, previous).unwrap_or(coarse_key);
                if ground_coverage_ready && request_key.lod < ground_target {
                    request_key.lod = ground_target;
                }
                if ground_coverage_ready {
                    // Refine one automatically derived level at a time, and only
                    // if its measured/estimated cost leaves every later tile's
                    // actual baseline intact. Rejected native work is not queued.
                    while request_key.lod > ground_target {
                        let next = MeshKey {
                            lod: request_key.lod / 2,
                            ..key
                        };
                        if let Some((cost, used)) = self.mesh_costs.get_mut(&next) {
                            *used = self.tick;
                            if *cost > ground_headroom {
                                break;
                            }
                        }
                        if let Some((mesh, _)) = self.meshes.get(&next) {
                            if mesh.color_triangles() <= ground_headroom {
                                request_key = next;
                            } else {
                                break;
                            }
                        } else {
                            let current = self
                                .meshes
                                .get(&request_key)
                                .map_or(usize::MAX, |(m, _)| m.color_triangles());
                            if current.saturating_mul(4) <= ground_headroom {
                                request_key = next;
                            }
                            break;
                        }
                    }
                }
            }
            let headroom = if s == 2 {
                tree_headroom
            } else {
                ground_headroom
            };
            if !self.meshes.contains_key(&request_key)
                && (shared_baseline.is_some()
                    || self
                        .mesh_costs
                        .get(&request_key)
                        .is_none_or(|(cost, _)| *cost <= headroom))
            {
                stats.missing_meshes += 1;
                let coverage = if s == 2 {
                    resident_tree_coverage(&self.meshes, key, previous, self.woodland_crowns)
                        .is_none()
                } else {
                    resident_coverage_key(&self.meshes, key, previous).is_none()
                };
                mesh_requests.push((
                    // Once the local fallback exists, let requested native
                    // detail compete with branch and shadow coverage jobs.
                    // Otherwise a dense canopy can keep it queued indefinitely.
                    u8::from(
                        !coverage
                            && !wants_native
                            && !finer_tree
                            && !missing_branch_floor
                            && shared_baseline.is_none(),
                    ),
                    if s == 2 { 0 } else { 1 },
                    distance,
                    request_key,
                    p,
                    s != 2,
                ));
            }
            if force_native {
                request_key = key;
            }
            let render_key = if self.config.reference || force_native {
                // A missing native mesh stays pending; never substitute an LOD
                // proxy in the reference target.
                key
            } else if s == 2 {
                let candidate = [1, 2, 4, 8, 16]
                    .into_iter()
                    .filter(|&lod| lod >= key.lod)
                    .map(|lod| tree_display_key(key, lod, self.woodland_crowns))
                    .find(|k| {
                        self.meshes.get(k).is_some_and(|(mesh, _)| {
                            tree_lod_admitted(
                                k.lod,
                                previous,
                                mesh.color_triangles(),
                                tree_headroom,
                            )
                        })
                    });
                let current = previous.and_then(|lod| {
                    let old = tree_display_key(key, lod, self.woodland_crowns);
                    self.meshes
                        .get(&old)
                        .filter(|(m, _)| m.color_triangles() <= tree_headroom)
                        .map(|_| old)
                });
                retain_current_mesh(candidate, current, key.lod).unwrap_or_else(|| {
                    // A resident finer mesh can be the only affordable
                    // coverage, especially after a tree comes back into view
                    // with no LOD history. Honor its baseline reservation
                    // even when the requested coarser mesh isn't resident.
                    [16, 8, 4, 2, 1]
                        .into_iter()
                        .map(|lod| tree_display_key(key, lod, self.woodland_crowns))
                        .filter_map(|k| {
                            self.meshes
                                .get(&k)
                                .map(|(mesh, _)| (k, mesh.color_triangles()))
                        })
                        .min_by_key(|(_, indices)| *indices)
                        .map_or_else(
                            || tree_display_key(coarse_key, coarse_key.lod, self.woodland_crowns),
                            |(k, _)| k,
                        )
                })
            } else {
                // Ground geometry retains a single identity across its four
                // display strides. Look up affordable resident detail even
                // when neighboring patches still need coarse coverage.
                let candidate = [1, 2, 4, 8]
                    .into_iter()
                    .filter(|&lod| lod >= ground_target)
                    .map(|lod| MeshKey { lod, ..key })
                    .find(|k| {
                        self.meshes
                            .get(k)
                            .is_some_and(|(mesh, _)| mesh.color_triangles() <= ground_headroom)
                    });
                let current = previous.and_then(|lod| {
                    let old = MeshKey { lod, ..key };
                    self.meshes
                        .get(&old)
                        .filter(|(m, _)| m.color_triangles() <= ground_headroom)
                        .map(|_| old)
                });
                retain_current_mesh(candidate, current, ground_target).unwrap_or(coarse_key)
            };
            if s != 2 {
                let mesh = self.meshes.get(&render_key).map(|(mesh, _)| mesh);
                let triangles = mesh.map_or(0, |m| m.color_triangles());
                let admitted = mesh.is_some()
                    && triangles <= ground_headroom
                    && budget_allows(&selection_config, &stats, s as usize, triangles);
                let reason = if mesh.is_none() {
                    "missing_mesh"
                } else if !admitted {
                    "budget"
                } else if render_key.lod > ground_target {
                    "coarse_coverage"
                } else if previous == Some(render_key.lod) {
                    "retained_detail"
                } else {
                    "selected"
                };
                stats.ground_decisions[if mesh.is_none() {
                    1
                } else if !admitted {
                    2
                } else {
                    0
                }] += 1;
                if admitted && previous == Some(render_key.lod) {
                    stats.ground_decisions[3] += 1;
                }
                if admitted && render_key.lod > ground_target {
                    stats.ground_decisions[4] += 1;
                }
                if self.ground_inspection.len() < 256 {
                    self.ground_inspection.push(GroundInspection {
                        key,
                        distance_m: distance,
                        target_lod: ground_target,
                        selected_lod: admitted.then_some(render_key.lod),
                        triangles,
                        headroom: ground_headroom,
                        reason,
                    });
                }
            }
            if let Some((mesh, used)) = self.meshes.get_mut(&render_key) {
                stats.ready_by_species[s as usize] += 1;
                let tris = mesh.color_triangles();
                if !budget_allows(&selection_config, &stats, s as usize, tris)
                    || (s != 2 && tris > ground_headroom)
                {
                    if s == 2 {
                        if vegetation_cpu_profile()
                            && stats.coverage_unresolved < 4
                            && self.tick % 30 == 0
                        {
                            eprintln!("woodland_budget_reject variant={} depth_m={distance:.2} lod={} cost={tris} room={tree_headroom} reserved={} prior={} future={remaining_tree_coarse}",
                                p.variant, render_key.lod, tree_reservations[plant_index],
                                stats.triangles_by_species[2]);
                        }
                        stats.coverage_unresolved += 1;
                    }
                    stats.budget_rejected += 1;
                    stats.reference_budget_exceeded |= self.config.reference;
                    stats.rejected_by_species[s as usize] += 1;
                    continue;
                }
                *used = self.tick;
                if s != 2
                    && (render_key.lod < request_key.lod
                        || (!ground_coverage_ready
                            && previous == Some(render_key.lod)
                            && render_key.lod < 8))
                {
                    stats.retained_ground_detail += 1;
                }
                if s == 2 && previous == Some(render_key.lod) && render_key.lod < request_key.lod {
                    stats.retained_tree_detail += 1;
                }
                if s == 2 && render_key.lod > key.lod {
                    stats.coverage_fallbacks += 1;
                }
                if force_native {
                    stats.requested_native_unresolved -= 1;
                }
                stats.naadf_retire_unresolved -= usize::from(needs_restore);
                stats.selected_instances += 1;
                stats.triangles += tris;
                stats.selected_by_species[s as usize] += 1;
                stats.triangles_by_species[s as usize] += tris;
                if s == 2 {
                    rendered_trees.insert(tree_identity(key), render_key.lod);
                }
                let mut instance = plant_instance(&p, render_key, fade);
                if self.radial_ground_fade && s < 2 && distance + 5.7 > radius * 0.8 {
                    // Ground tiles use the high bits for a fade radius in
                    // eighths of a metre. Crowns use them for height scaling.
                    instance.quarter_turn |= 16 | ((radius * 8.).round() as u32) << 8;
                }
                batches
                    .entry(render_key)
                    .or_insert_with(|| VegetationBatch {
                        key: render_key,
                        mesh: mesh.clone(),
                        instances: Vec::new(),
                    })
                    .instances
                    .push(instance);
            }
        }
        for (key, far) in far_crowns {
            match batches.entry(key) {
                std::collections::btree_map::Entry::Occupied(mut near) => {
                    near.get_mut().instances.extend(far.instances);
                }
                std::collections::btree_map::Entry::Vacant(slot) => {
                    slot.insert(far);
                }
            }
        }
        lap(3);
        // Reserve current caster costs before admitting refinements. Both
        // heading directions share this history; color LOD never enters it.
        let mut shadow_remaining = 0usize;
        let mut shadow_coverage_ready = true;
        let mut shadow_reservations = BTreeMap::new();
        for (_, p, _) in &shadow_plants {
            let identity = MeshKey {
                species: 2,
                variant: p.variant,
                seed: p.seed,
                tile: [0; 2],
                lod: 0,
                edit_id: edits.id(p),
            };
            let current = self
                .shadow_lods
                .get(&identity)
                .copied()
                .map(|lod| MeshKey { lod, ..identity })
                .filter(|key| self.meshes.contains_key(key))
                .or_else(|| {
                    self.meshes
                        .contains_key(&MeshKey { lod: 8, ..identity })
                        .then_some(MeshKey { lod: 8, ..identity })
                });
            shadow_coverage_ready &= current.is_some();
            let cost = current
                .and_then(|key| self.meshes.get(&key))
                .map_or(0, |(m, _)| m.indices.len() / 3);
            // Candidates are nearest first. Reserve feasible coverage before
            // refinement, without allowing unadmitted far baselines to consume
            // the nearest tree's allocation. The lifecycle separately charges
            // real old/new overlap and defers a handoff when no room remains.
            let reserved = if cost <= shadow_triangle_budget.saturating_sub(shadow_remaining) {
                cost
            } else {
                0
            };
            shadow_reservations.insert(identity, reserved);
            shadow_remaining = shadow_remaining.saturating_add(reserved);
        }
        let mut shadow_batches = Vec::new();
        let mut shadow_inspection = Vec::new();
        let mut shadow_used = 0usize;
        for (distance, p, offscreen) in shadow_plants {
            let identity = MeshKey {
                species: 2,
                variant: p.variant,
                seed: p.seed,
                tile: [0; 2],
                lod: 0,
                edit_id: edits.id(&p),
            };
            let previous = self.shadow_lods.get(&identity).copied();
            let target = if self.matched_tree_lods && !self.config.reference {
                let color = batches
                    .keys()
                    .find(|k| tree_identity(**k) == identity)
                    .map(|k| k.lod);
                color
                    .unwrap_or_else(|| {
                        let target = matched_tree_stride(
                            distance,
                            projection,
                            self.config.pixel_error as f64,
                        );
                        let relaxed = matched_tree_stride(
                            distance * 0.9,
                            projection,
                            self.config.pixel_error as f64,
                        );
                        hysteretic_stride(target, relaxed, previous)
                    })
                    .max(2)
            } else {
                shadow_stride(distance, previous, self.config.reference)
            };
            shadow_remaining = shadow_remaining.saturating_sub(shadow_reservations[&identity]);
            let room = shadow_triangle_budget
                .saturating_sub(shadow_used)
                .saturating_sub(shadow_remaining);
            let mut request = MeshKey {
                lod: if shadow_coverage_ready {
                    target
                } else {
                    previous
                        .filter(|&lod| self.meshes.contains_key(&MeshKey { lod, ..identity }))
                        .unwrap_or(8)
                },
                ..identity
            };
            while request.lod < 8
                && self
                    .mesh_costs
                    .get(&request)
                    .is_some_and(|(cost, _)| !tree_lod_admitted(request.lod, previous, *cost, room))
            {
                request.lod *= 2;
            }
            let request_affordable = self
                .mesh_costs
                .get(&request)
                .is_none_or(|(cost, _)| tree_lod_admitted(request.lod, previous, *cost, room));
            if !self.meshes.contains_key(&request) && request_affordable {
                stats.missing_meshes += 1;
                mesh_requests.push((
                    u8::from(shadow_reservations[&identity] > 0),
                    2,
                    distance,
                    request,
                    p,
                    false,
                ));
            }
            if !request_affordable {
                stats.shadow_budget_rejected += 1;
            }
            let affordable = |k: &MeshKey, m: &VegetationMesh| {
                tree_lod_admitted(k.lod, previous, m.indices.len() / 3, room)
            };
            let candidate = self
                .meshes
                .iter()
                .filter(|(k, (m, _))| {
                    tree_identity(**k) == identity
                        && k.lod
                            >= if shadow_coverage_ready {
                                target
                            } else {
                                previous.unwrap_or(8)
                            }
                        && (self.config.reference || k.lod >= 2)
                        && affordable(k, m)
                })
                .min_by_key(|(k, _)| k.lod)
                .map(|(k, _)| *k);
            let current = previous.and_then(|lod| {
                let key = MeshKey { lod, ..identity };
                self.meshes
                    .get(&key)
                    .filter(|(m, _)| affordable(&key, m))
                    .map(|_| key)
            });
            let selected = retain_current_mesh(candidate, current, target);
            shadow_inspection.push(ShadowInspection {
                root_cell: [p.root.x, p.root.y, p.root.z],
                selected,
                requested: request,
                reason: if !request_affordable {
                    ShadowReason::BudgetRejected
                } else if selected.is_none_or(|k| k != request)
                    && !self.meshes.contains_key(&request)
                {
                    ShadowReason::ReplacementPending
                } else if previous.is_some_and(|lod| selected.is_some_and(|k| k.lod == lod)) {
                    ShadowReason::Retained
                } else {
                    ShadowReason::Admitted
                },
                triangles: selected
                    .and_then(|k| self.meshes.get(&k))
                    .map_or(0, |(m, _)| m.indices.len() / 3),
            });
            if let Some(selected) = selected {
                let (mesh, used) = self.meshes.get_mut(&selected).unwrap();
                *used = self.tick;
                let triangles = mesh.indices.len() / 3;
                shadow_used += triangles;
                stats.explicit_shadow_instances += 1;
                stats.explicit_shadow_triangles += triangles;
                stats.shadow_lod_histogram[selected.lod.ilog2() as usize] += 1;
                stats.shadow_lod_changes +=
                    usize::from(previous.is_some_and(|old| old != selected.lod));
                if offscreen {
                    stats.shadow_only_instances += 1;
                    stats.shadow_only_triangles += triangles;
                }
                shadow_batches.push(VegetationBatch {
                    key: selected,
                    mesh: mesh.clone(),
                    instances: vec![VegetationInstance {
                        root_cell: [p.root.x, p.root.y, p.root.z],
                        quarter_turn: p.rotation as u32,
                        fade: 1.,
                    }],
                });
            }
        }
        let (shadow_batches, shadow_transitions, shadow_coverage) =
            if self.shadow_transitions_enabled && !self.matched_tree_lods {
                self.shadow_lifecycle.apply(
                    shadow_batches,
                    shadow_triangle_budget,
                    Instant::now(),
                    &mut shadow_inspection,
                )
            } else {
                (shadow_batches, Vec::new(), Vec::new())
            };
        stats.shadow_transition_pairs = shadow_transitions.len();
        let shadow_total: usize = shadow_batches
            .iter()
            .map(|b| b.mesh.indices.len() / 3 * b.instances.len())
            .sum();
        stats.shadow_transition_triangles = shadow_transitions
            .iter()
            .filter_map(|t| {
                shadow_batches
                    .iter()
                    .find(|b| b.key == t.from && b.instances[0].root_cell == t.root_cell)
            })
            .map(|b| b.mesh.indices.len() / 3)
            .sum();
        stats.shadow_fading_casters = shadow_coverage
            .iter()
            .map(|c| c.root_cell)
            .collect::<BTreeSet<_>>()
            .len();
        stats.explicit_shadow_triangles = shadow_total;
        if self.shadow_transitions_enabled {
            let primary: BTreeMap<_, _> = shadow_batches
                .iter()
                .map(|b| (tree_identity(b.key), b.key.lod))
                .collect();
            stats.explicit_shadow_instances = primary.len();
            stats.shadow_lod_changes = primary
                .iter()
                .filter(|entry| {
                    self.shadow_lods
                        .get(entry.0)
                        .is_some_and(|old| old != entry.1)
                })
                .count();
            stats.shadow_lod_histogram = [0; 5];
            for lod in primary.values() {
                stats.shadow_lod_histogram[lod.ilog2() as usize] += 1;
            }
        }
        // Every outgoing mesh remains an admitted, cache-protected owner until
        // its complementary native-cell coverage has fully transferred.
        for batch in &shadow_batches {
            if let Some((_, used)) = self.meshes.get_mut(&batch.key) {
                *used = self.tick;
            }
        }
        lap(4);
        mesh_requests.sort_by(|a, b| {
            let deadline = |p: &PlantRecord| {
                self.prediction.time_to_need(
                    [
                        p.root.x as f64 * voxel_size() - camera[0],
                        p.root.z as f64 * voxel_size() - camera[2],
                    ],
                    8.,
                )
            };
            a.0.cmp(&b.0)
                .then(((a.1 + self.tick as u8 % 3) % 3).cmp(&((b.1 + self.tick as u8 % 3) % 3)))
                .then(deadline(&a.4).total_cmp(&deadline(&b.4)))
                .then(a.2.total_cmp(&b.2))
                .then(a.3.cmp(&b.3))
        });
        if vegetation_trace() && self.tick % 120 == 0 && !mesh_requests.is_empty() {
            eprintln!(
                "vegetation_unfulfilled tick={} requests={mesh_requests:?} inflight={:?}",
                self.tick, self.pending_meshes
            );
        }
        let mut requested = BTreeSet::new();
        for (_, _, _, key, p, ground) in mesh_requests {
            if self.background_paused || submitted >= self.workers.len() * 2 {
                break;
            }
            if !requested.insert(key) || self.pending_meshes.contains(&key) {
                continue;
            }
            let job = if ground {
                Job::Ground(key, p, self.world.clone(), epoch)
            } else {
                Job::Mesh(key, p, self.world.clone(), epoch)
            };
            self.mesh_cancellation
                .lock()
                .unwrap()
                .insert((epoch, key), Arc::new(AtomicBool::new(false)));
            if self.tx.as_ref().unwrap().try_send(job).is_err() {
                self.mesh_cancellation.lock().unwrap().remove(&(epoch, key));
                break;
            }
            if key.tile != CROWN_LIBRARY_TILE {
                self.mesh_sources.insert(key, p);
            }
            self.pending_meshes.insert(key);
            self.mesh_started.insert(key, now);
            submitted += 1;
        }
        ground_detail::admit(
            &details,
            camera,
            view.as_ref(),
            [radii[0].min(28.), radii[1].min(56.)],
            [
                selection_config.max_instances,
                selection_config.max_triangles,
            ],
            &mut batches,
            &mut stats,
        );
        lap(5);
        evict(&mut self.tiles, self.config.max_tiles, |tile| tile.used);
        evict(&mut self.mesh_costs, 2048, |v| v.1);
        // Equal-age baseline/selected meshes used to evict in key order, which
        // can evict a just-selected fine mesh before an unused cached variant.
        // Prefer unused geometry; hard limits still win if all entries are live.
        let selected: BTreeSet<_> = batches
            .keys()
            .chain(shadow_batches.iter().map(|b| &b.key))
            .copied()
            .collect();
        stats.selected_cpu_meshes = selected.len();
        let selected_geometry: BTreeMap<_, _> = batches
            .values()
            .chain(shadow_batches.iter())
            .map(|b| (b.key, &b.mesh))
            .collect();
        stats.selected_cpu_geometry_bytes = selected_geometry.values().map(|m| mesh_bytes(m)).sum();
        let retained_outside_cache: usize = selected_geometry
            .iter()
            .filter(|(key, _)| !self.meshes.contains_key(key))
            .map(|(_, m)| mesh_bytes(m))
            .sum();
        let mut bytes: usize = self.meshes.values().map(|(m, _)| mesh_bytes(m)).sum();
        while bytes > stats.mesh_budget_bytes || self.meshes.len() > self.config.max_meshes {
            let Some(key) = self
                .meshes
                .iter()
                .min_by_key(|(k, v)| (selected.contains(k), v.1))
                .map(|(k, _)| *k)
            else {
                break;
            };
            let removed_bytes = mesh_bytes(&self.meshes.remove(&key).unwrap().0);
            bytes -= removed_bytes;
            if selected.contains(&key) {
                stats.selected_mesh_evictions += 1;
                stats.selected_mesh_evicted_bytes += removed_bytes;
            }
        }
        stats.cpu_cache_geometry_bytes = bytes;
        stats.total_cpu_geometry_bytes =
            bytes + stats.selected_mesh_evicted_bytes + retained_outside_cache;
        stats.resident_tiles = self.tiles.len();
        stats.resident_meshes = self.meshes.len();
        stats.pending_jobs = stats.missing_tiles + stats.missing_meshes;
        for (identity, lod) in &rendered_trees {
            stats.tree_lod_histogram[lod.ilog2() as usize] += 1;
            if let Some(previous) = self.previous_lods.get(identity) {
                if lod != previous {
                    stats.tree_lod_changes += 1;
                    if lod < previous {
                        stats.tree_refinements += 1;
                    } else {
                        stats.tree_coarsenings += 1;
                    }
                }
            }
        }
        let frame = VegetationFrame {
            origin: [c.x, c.y, c.z],
            batches: batches.into_values().collect(),
            shadow_batches,
            shadow_transitions,
            shadow_coverage,
            shadow_inspection,
            stats,
        };
        let mut color_lods: BTreeMap<_, _> = frame
            .batches
            .iter()
            .filter(|b| b.key.species != 2)
            .take(self.config.max_meshes)
            .map(|b| (tree_identity(b.key), b.key.lod))
            .collect();
        color_lods.extend(rendered_trees);
        // A turn (or NAADF) may hide a tree without replacing its raster
        // model. Retain its LOD hysteresis while that individual model stays
        // cached, including when shadows are off. Shared far crowns need no
        // per-tree history.
        for (&identity, &lod) in &self.previous_lods {
            if identity.species == 2
                && lod < 16
                && !color_lods.contains_key(&identity)
                && self.meshes.contains_key(&MeshKey { lod, ..identity })
            {
                color_lods.insert(identity, lod);
            }
        }
        self.previous_lods = color_lods;
        self.shadow_lods = frame
            .shadow_batches
            .iter()
            .map(|b| (tree_identity(b.key), b.key.lod))
            .collect();
        lap(6);
        if vegetation_cpu_profile() && self.tick % 30 == 0 {
            eprintln!(
                "vegetation_cpu tick={} instances={} pending={} stages_ms={stage_ms:?}",
                self.tick, frame.stats.selected_instances, frame.stats.pending_jobs
            );
        }
        if vegetation_trace() {
            let mut ground_lods = [0usize; 4];
            for batch in &frame.batches {
                if batch.key.species != 2 && !ground_detail::is_detail(batch.key) {
                    ground_lods[batch.key.lod.ilog2() as usize] += 1;
                }
            }
            eprintln!("vegetation_selection tick={} camera={camera:?} ground_ready={} ground_lods={ground_lods:?} retained={} pending={} triangles={} cache_bytes={}",
                self.tick, ground_coverage_ready, stats.retained_ground_detail,
                stats.pending_jobs, stats.triangles, bytes);
        }
        if frame.stats.pending_jobs == 0
            && frame.shadow_transitions.is_empty()
            && frame.shadow_coverage.is_empty()
            && self.pending_tiles.is_empty()
            && self.pending_meshes.is_empty()
            && frame
                .batches
                .iter()
                .chain(&frame.shadow_batches)
                .all(|b| ground_detail::is_detail(b.key) || self.meshes.contains_key(&b.key))
        {
            self.stable_frame = Some((key, frame.clone()));
        }
        frame
    }

    fn accept_placement(
        &mut self,
        tile: Tile,
        records: Vec<PlantRecord>,
        current: bool,
        now: Instant,
    ) {
        if tile.species < 2 {
            self.grouped_ground = None;
        }
        if current {
            self.pending_tiles.remove(&tile);
            if let Some(start) = self.tile_started.remove(&tile) {
                self.prediction.observe_latency(start, now);
            }
        }
        // Placement depends on source identity, independent of material edits.
        self.tiles.insert(
            tile,
            PlacedPlants::new(
                records,
                self.tick.wrapping_add(1),
                self.woodland_crowns && tile.species == 2,
            ),
        );
    }

    fn submit_far_trees(&mut self, tiles: &mut Vec<Tile>, epoch: u64, now: Instant) -> bool {
        let accepted = self
            .tx
            .as_ref()
            .unwrap()
            .try_send(Job::FarTreeTiles(tiles.clone(), self.world.clone(), epoch))
            .is_ok();
        if accepted {
            for &tile in tiles.iter() {
                self.pending_tiles.insert(tile);
                self.tile_started.insert(tile, now);
            }
        }
        tiles.clear();
        accepted
    }
}
fn vegetation_trace() -> bool {
    static TRACE: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *TRACE.get_or_init(|| std::env::var("FRONTIER_VEGETATION_TRACE").as_deref() == Ok("1"))
}
fn vegetation_cpu_profile() -> bool {
    static ENABLED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ENABLED.get_or_init(|| std::env::var("FRONTIER_VEGETATION_CPU_PROFILE").as_deref() == Ok("1"))
}
fn retain_neighbor_tree_work() -> bool {
    static ENABLED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ENABLED.get_or_init(|| {
        std::env::var("FRONTIER_WOODLAND_RETAIN_NEIGHBOR_WORK").as_deref() == Ok("1")
    })
}
impl Drop for VegetationStream {
    fn drop(&mut self) {
        self.epoch.fetch_add(1, Ordering::Relaxed);
        self.tx.take();
        for worker in self.workers.drain(..) {
            let _ = worker.join();
        }
    }
}
#[cfg(test)]
mod streaming_stability_tests {
    use super::*;

    #[test]
    fn native_tree_radius_keeps_coverage_and_survives_a_turn_in_the_exit_band() {
        let world = World::new(7);
        let mut stream = VegetationStream::new(
            world.clone(),
            VegetationConfig {
                grass_radius_m: 0.,
                flower_radius_m: 0.,
                tree_radius_m: 96.,
                ..Default::default()
            },
        );
        stream.shadows_enabled = false;
        stream.background_paused = true;
        let tree = PlantRecord {
            species: Species::Rowan,
            root: Cell::from_meters([0., 0., 24.]),
            variant: 0,
            seed: 27,
            rotation: 0,
        };
        stream.tiles.insert(
            Tile {
                species: 2,
                x: 0,
                z: tree.root.z.div_euclid(TILE_CELLS),
            },
            PlacedPlants::new(vec![tree], 0, true),
        );
        let proxy = MeshKey {
            species: 2,
            variant: tree.variant,
            seed: tree.seed,
            tile: [0; 2],
            lod: 2,
            edit_id: 0,
        };
        let native = MeshKey { lod: 1, ..proxy };
        let mesh = Arc::new(VegetationMesh {
            indices: vec![0; 6],
            ..Default::default()
        });
        stream.meshes.insert(proxy, (mesh.clone(), 0));
        let view = |stream: &mut VegetationStream, z, heading| {
            stream.update_view(
                [0., 1., z],
                180,
                1.,
                world.revision(),
                [0., 0., heading],
                1.,
            )
        };
        assert_eq!(view(&mut stream, 0., 1.).batches[0].key, proxy);

        stream.configure_resources(32 << 20, 32 << 20, 1_000_000, 25.);
        assert_eq!(view(&mut stream, 0., 1.).batches[0].key, proxy);
        stream.meshes.insert(native, (mesh, 0));
        assert_eq!(view(&mut stream, 0.1, 1.).batches[0].key, native);

        assert!(view(&mut stream, -2., -1.).batches.is_empty());
        assert_eq!(view(&mut stream, -2., 1.).batches[0].key, native);
        assert_eq!(view(&mut stream, -5., 1.).batches[0].key, proxy);

        // With the proxy evicted and fresh LOD history, return the resident
        // finer tree while the preferred coarser replacement is rebuilt.
        stream.meshes.remove(&proxy);
        stream.previous_lods.clear();
        assert_eq!(view(&mut stream, -5.1, 1.).batches[0].key, native);
    }

    #[test]
    fn direct_far_crowns_are_charged_before_near_tree_fallback() {
        let world = World::new(7);
        let mut stream = VegetationStream::new(
            world.clone(),
            VegetationConfig {
                grass_radius_m: 0.,
                flower_radius_m: 0.,
                tree_radius_m: 400.,
                max_triangles: 100,
                ..Default::default()
            },
        );
        stream.woodland_crowns = true;
        stream.direct_far_crowns = true;
        stream.shadows_enabled = false;
        stream.background_paused = true;
        let make_plant = |z, variant, seed| PlantRecord {
            species: Species::Rowan,
            root: Cell { x: 0, y: 0, z },
            variant,
            seed,
            rotation: 0,
        };
        let near = make_plant(32, 0, 17);
        let far = make_plant(4800, vegetation::living_flora::CONIFER, 21);
        for plant in [near, far] {
            let tile = Tile {
                species: 2,
                x: 0,
                z: plant.root.z.div_euclid(TILE_CELLS),
            };
            stream
                .tiles
                .insert(tile, PlacedPlants::new(vec![plant], 0, true));
        }
        let mesh_key = |p: PlantRecord| MeshKey {
            species: 2,
            variant: p.variant,
            seed: p.seed,
            tile: [0; 2],
            lod: 0,
            edit_id: 0,
        };
        let near_key = MeshKey {
            lod: 8,
            ..mesh_key(near)
        };
        let far_key = tree_display_key(mesh_key(far), 16, true);
        stream.meshes.insert(
            near_key,
            (
                Arc::new(VegetationMesh {
                    indices: vec![0; 64 * 3],
                    ..Default::default()
                }),
                0,
            ),
        );
        stream.meshes.insert(
            far_key,
            (
                Arc::new(VegetationMesh {
                    indices: vec![0; 36],
                    woodland_volume: Some(crate::woodland_volume::WoodlandVolume {
                        words: Vec::new(),
                        low: [0; 3],
                        high: [1; 3],
                        atlas: Some(crate::woodland_impostor::CrownAtlas {
                            color: Vec::new(),
                            surface: Vec::new(),
                            mip_levels: 1,
                            layers: crate::woodland_impostor::VIEWS,
                        }),
                    }),
                    ..Default::default()
                }),
                0,
            ),
        );
        let frame = stream.update([0.; 3], 1080, 1., world.revision());
        assert_eq!(frame.stats.ready_by_species[2], 2);
        assert_eq!(frame.stats.tree_lod_histogram[4], 1);
        assert!(frame.stats.triangles_by_species[2] <= 65);
        assert!(frame.batches.iter().any(|b| b.key == far_key));
    }

    #[test]
    fn newly_visible_far_detail_cannot_reserve_away_the_nearest_color_tree() {
        // Exercise both retained far detail and newly visible cached detail.
        // Their combined cost exceeds the unchanged 65% tree allocation.
        for (retained_far, fine_costs) in [
            (false, [300, 250, 250]),
            (true, [300, 250, 250]),
            (true, [350, 300, 250]),
        ] {
            let mut stream = VegetationStream::new(
                World::new(7),
                VegetationConfig {
                    grass_radius_m: 0.,
                    flower_radius_m: 0.,
                    tree_radius_m: 100.,
                    max_triangles: 1_000,
                    ..Default::default()
                },
            );
            for species in 0..3 {
                for x in -5..=5 {
                    for z in -5..=5 {
                        stream
                            .tiles
                            .insert(Tile { species, x, z }, PlacedPlants::new(vec![], 0, false));
                    }
                }
            }
            for (i, z) in [16, 640, 1120].into_iter().enumerate() {
                let tree = PlantRecord {
                    species: Species::Rowan,
                    variant: 0,
                    seed: i as u64 + 1,
                    root: Cell { x: 0, y: 0, z },
                    rotation: 0,
                };
                stream
                    .tiles
                    .get_mut(&Tile {
                        species: 2,
                        x: 0,
                        z: 0,
                    })
                    .unwrap()
                    .records
                    .push(tree);
                let identity = MeshKey {
                    species: 2,
                    variant: 0,
                    seed: tree.seed,
                    tile: [0; 2],
                    lod: 0,
                    edit_id: 0,
                };
                for (lod, cost) in [(2, fine_costs[i]), (4, 2_000), (8, 30)] {
                    let key = MeshKey { lod, ..identity };
                    stream.meshes.insert(
                        key,
                        (
                            Arc::new(VegetationMesh {
                                woodland_volume: None,
                                vertices: vec![],
                                indices: vec![0; cost * 3],
                            }),
                            0,
                        ),
                    );
                    stream.mesh_costs.insert(key, (cost, 0));
                }
                // Exclude generation from this admission/representation test.
                for lod in [1] {
                    stream
                        .mesh_costs
                        .insert(MeshKey { lod, ..identity }, (2_000, 0));
                }
                if i == 0 || retained_far {
                    stream.previous_lods.insert(identity, 2);
                }
            }
            let frame = stream.update([0.; 3], 1080, 1., 0);
            let lods: BTreeMap<_, _> = frame
                .batches
                .iter()
                .map(|b| (b.key.seed, b.key.lod))
                .collect();
            if fine_costs[0] == 300 {
                assert_eq!(lods, BTreeMap::from([(1, 2), (2, 2), (3, 8)]));
                assert_eq!(frame.stats.triangles_by_species[2], 580);
            } else {
                assert_eq!(
                    lods.len(),
                    3,
                    "near detail must preserve every feasible far baseline"
                );
                assert_eq!(lods[&1], 2, "near resident detail remains protected");
                assert_eq!(frame.stats.coverage_unresolved, 0);
            }
            assert!(frame.stats.triangles_by_species[2] <= 650);
            assert_eq!(
                frame.stats.pending_jobs, 0,
                "unaffordable variants are not queued"
            );
        }
    }
    #[test]
    fn shadow_baselines_keep_nearest_coverage_without_a_fixed_overlap_reservation() {
        for count in [3, 4] {
            let mut stream = VegetationStream::new(
                World::new(7),
                VegetationConfig {
                    grass_radius_m: 0.,
                    flower_radius_m: 0.,
                    tree_radius_m: 100.,
                    ..Default::default()
                },
            );
            stream.shadow_transitions_enabled = true;
            for species in 0..3 {
                for x in -5..=5 {
                    for z in -5..=5 {
                        stream
                            .tiles
                            .insert(Tile { species, x, z }, PlacedPlants::new(vec![], 0, false));
                    }
                }
            }
            for (i, z) in [16, 640, 1120, 1280].into_iter().take(count).enumerate() {
                let tree = PlantRecord {
                    species: Species::Rowan,
                    variant: 0,
                    seed: i as u64 + 1,
                    root: Cell { x: 0, y: 0, z },
                    rotation: 0,
                };
                stream
                    .tiles
                    .get_mut(&Tile {
                        species: 2,
                        x: 0,
                        z: 0,
                    })
                    .unwrap()
                    .records
                    .push(tree);
                let identity = MeshKey {
                    species: 2,
                    variant: 0,
                    seed: tree.seed,
                    tile: [0; 2],
                    lod: 0,
                    edit_id: 0,
                };
                let baseline = MeshKey { lod: 8, ..identity };
                stream.meshes.insert(
                    baseline,
                    (
                        Arc::new(VegetationMesh {
                            woodland_volume: None,
                            vertices: vec![],
                            indices: vec![0; 49_000 * 3],
                        }),
                        0,
                    ),
                );
                stream.mesh_costs.insert(baseline, (49_000, 0));
                // Known unaffordable refinements isolate feasible baseline
                // admission from asynchronous generation and color refinement.
                for lod in [1, 2, 4] {
                    stream
                        .mesh_costs
                        .insert(MeshKey { lod, ..identity }, (2_000_000, 0));
                }
                stream.shadow_lods.insert(identity, 8);
                stream.previous_lods.insert(identity, 8);
            }
            let frame = stream.update([0.; 3], 1080, 1., 0);
            let admitted: BTreeSet<_> = frame.shadow_batches.iter().map(|b| b.key.seed).collect();
            assert_eq!(admitted,BTreeSet::from([1,2,3]),"all feasible baselines survive; excess far coverage cannot reserve against nearer roots");
            assert_eq!(frame.stats.explicit_shadow_triangles, 147_000);
            assert_eq!(
                frame.stats.pending_jobs, 0,
                "rejected refinements do not queue"
            );
        }
    }
    #[test]
    fn prediction_tracks_measured_latency_velocity_turns_and_stops() {
        use std::time::Duration;
        let now = Instant::now();
        let mut prediction = StreamingPrediction::default();
        for ms in 1..=64 {
            prediction.observe_latency(now, now + Duration::from_millis(ms));
        }
        assert!((prediction.horizon() - 0.161).abs() < 1e-9);
        assert_eq!(prediction.update([0.; 3], now), [0.; 2]);
        let lead = prediction.update([10., 0., 0.], now + Duration::from_secs(1));
        assert!((lead[0] - 1.61).abs() < 1e-9);
        assert!((prediction.time_to_need([20., 0.], 5.) - 1.5).abs() < 1e-9);
        assert!(prediction.time_to_need([0., 20.], 5.).is_infinite());
        let lead = prediction.update([10., 0., 10.], now + Duration::from_secs(2));
        assert_eq!(lead[0], 0.);
        assert!(lead[1] > 0.);
        assert_eq!(
            prediction.update([10., 0., 10.], now + Duration::from_secs(3)),
            [0.; 2]
        );
        assert_eq!(
            prediction.update([1e6, 0., 0.], now + Duration::from_secs(4)),
            [0.; 2]
        );
        assert_eq!(prediction.latencies.len(), 64);
    }
    #[test]
    fn budget_boundary_has_separate_refine_and_retain_thresholds() {
        assert!(!tree_lod_admitted(1, Some(4), 1_000, 1_099));
        assert!(tree_lod_admitted(1, Some(4), 1_000, 1_100));
        for room in 1_000..1_100 {
            assert!(tree_lod_admitted(1, Some(1), 1_000, room));
        }
        assert!(!tree_lod_admitted(1, Some(1), 1_000, 999));
    }
    #[test]
    fn nearby_refinement_preserves_another_resident_tree_across_reorders() {
        let world = World::new(7);
        let mut stream = VegetationStream::new(
            world,
            VegetationConfig {
                grass_radius_m: 0.,
                flower_radius_m: 0.,
                tree_radius_m: 32.,
                max_triangles: 2_000,
                ..Default::default()
            },
        );
        // Supply all placement tiles to keep this a scheduler/selection test.
        for species in 0..3 {
            for x in -3..=3 {
                for z in -3..=3 {
                    stream.tiles.insert(
                        Tile { species, x, z },
                        PlacedPlants::new(Vec::new(), 0, false),
                    );
                }
            }
        }
        let trees: Vec<_> = [32, 64]
            .into_iter()
            .enumerate()
            .map(|(i, x)| PlantRecord {
                species: Species::Rowan,
                variant: 0,
                seed: i as u64 + 1,
                root: Cell { x, y: 0, z: 32 },
                rotation: 0,
            })
            .collect();
        stream
            .tiles
            .get_mut(&Tile {
                species: 2,
                x: 0,
                z: 0,
            })
            .unwrap()
            .records = trees.clone();
        for tree in &trees {
            for (lod, cost) in [(1, 1_000), (2, 500), (4, 200), (8, 100)] {
                let key = MeshKey {
                    species: 2,
                    variant: 0,
                    seed: tree.seed,
                    tile: [0; 2],
                    lod,
                    edit_id: 0,
                };
                stream.meshes.insert(
                    key,
                    (
                        Arc::new(VegetationMesh {
                            woodland_volume: None,
                            vertices: vec![],
                            indices: vec![0; cost * 3],
                        }),
                        0,
                    ),
                );
                stream.mesh_costs.insert(key, (cost, 0));
            }
        }
        let identity = MeshKey {
            species: 2,
            variant: 0,
            seed: 2,
            tile: [0; 2],
            lod: 0,
            edit_id: 0,
        };
        stream.previous_lods.insert(identity, 1);
        for camera in [[0., 0., 0.], [5., 0., 0.], [0., 0., 0.], [5., 0., 0.]] {
            let frame = stream.update(camera, 1080, 1., 0);
            let retained = frame.batches.iter().find(|b| b.key.seed == 2).unwrap();
            assert_eq!(
                retained.key.lod, 1,
                "new detail must not steal current tree allocation"
            );
            assert_eq!(frame.stats.selected_by_species[2], 2);
            assert!(frame.stats.triangles_by_species[2] <= 1_300);
        }
    }
    #[test]
    fn heading_transfer_keeps_tree_mesh_and_shadow_identity() {
        let mut stream = VegetationStream::new(
            World::new(7),
            VegetationConfig {
                grass_radius_m: 0.,
                flower_radius_m: 0.,
                tree_radius_m: 32.,
                max_triangles: 2_000,
                ..Default::default()
            },
        );
        for species in 0..3 {
            for x in -3..=3 {
                for z in -3..=3 {
                    stream.tiles.insert(
                        Tile { species, x, z },
                        PlacedPlants::new(Vec::new(), 0, false),
                    );
                }
            }
        }
        let tree = PlantRecord {
            species: Species::Rowan,
            variant: 0,
            seed: 123,
            root: Cell { x: 0, y: 0, z: 320 },
            rotation: 0,
        };
        stream
            .tiles
            .get_mut(&Tile {
                species: 2,
                x: 0,
                z: 0,
            })
            .unwrap()
            .records
            .push(tree);
        for (lod, cost) in [(1, 1_000), (2, 500), (4, 200), (8, 100)] {
            let key = MeshKey {
                species: 2,
                variant: 0,
                seed: tree.seed,
                tile: [0; 2],
                lod,
                edit_id: 0,
            };
            stream.meshes.insert(
                key,
                (
                    Arc::new(VegetationMesh {
                        woodland_volume: None,
                        vertices: vec![],
                        indices: vec![0; cost * 3],
                    }),
                    0,
                ),
            );
            stream.mesh_costs.insert(key, (cost, 0));
        }
        let native_key = MeshKey {
            species: 2,
            variant: 0,
            seed: tree.seed,
            tile: [0; 2],
            lod: 1,
            edit_id: 0,
        };
        let native = stream.meshes.remove(&native_key).unwrap();
        stream.pending_meshes.insert(native_key); // Delay native completion deterministically.
        let initial = stream.update_view([0.; 3], 1080, 1., 0, [0., 0., 1.], 1.);
        assert_eq!(initial.batches[0].key.lod, 2);
        let shadow_key = initial.shadow_batches[0].key;
        assert_eq!(shadow_key.lod, 4);
        stream.meshes.insert(native_key, native);
        stream.pending_meshes.remove(&native_key);
        let refined = stream.update_view([0.; 3], 1080, 1., 0, [0., 0., 1.], 1.);
        assert_eq!(refined.batches[0].key, native_key);
        assert_eq!(refined.shadow_batches[0].key, shadow_key);
        assert_eq!(refined.stats.shadow_lod_changes, 0);
        for _ in 0..3 {
            let back = stream.update_view([0.; 3], 1080, 1., 0, [0., 0., -1.], 1.);
            assert!(back.batches.is_empty());
            assert_eq!(back.shadow_batches.len(), 1);
            assert_eq!(back.shadow_batches[0].key, shadow_key);
            assert_eq!(back.stats.shadow_lod_changes, 0);
            let front = stream.update_view([0.; 3], 1080, 1., 0, [0., 0., 1.], 1.);
            assert_eq!(front.batches[0].key, native_key);
            assert_eq!(front.shadow_batches[0].key, shadow_key);
            assert_eq!(front.stats.shadow_lod_changes, 0);
        }
    }
    #[test]
    fn heading_preserves_more_than_eight_forty_meter_casters() {
        let mut stream = VegetationStream::new(
            World::new(7),
            VegetationConfig {
                grass_radius_m: 0.,
                flower_radius_m: 0.,
                tree_radius_m: 100.,
                max_triangles: 100_000,
                ..Default::default()
            },
        );
        for species in 0..3 {
            for x in -4..=4 {
                for z in -4..=4 {
                    stream.tiles.insert(
                        Tile { species, x, z },
                        PlacedPlants::new(Vec::new(), 0, false),
                    );
                }
            }
        }
        for i in 0..12 {
            let tree = PlantRecord {
                species: Species::Rowan,
                variant: 0,
                seed: i + 1,
                root: Cell {
                    x: i as i64 * 8,
                    y: 0,
                    z: 640,
                },
                rotation: 0,
            };
            stream
                .tiles
                .get_mut(&Tile {
                    species: 2,
                    x: 0,
                    z: 1,
                })
                .unwrap()
                .records
                .push(tree);
            for (lod, cost) in [(1, 1_000), (2, 500), (4, 200), (8, 100)] {
                let key = MeshKey {
                    species: 2,
                    variant: 0,
                    seed: tree.seed,
                    tile: [0; 2],
                    lod,
                    edit_id: 0,
                };
                stream.meshes.insert(
                    key,
                    (
                        Arc::new(VegetationMesh {
                            woodland_volume: None,
                            vertices: vec![],
                            indices: vec![0; cost * 3],
                        }),
                        0,
                    ),
                );
                stream.mesh_costs.insert(key, (cost, 0));
            }
        }
        let front = stream.update_view([0.; 3], 1080, 1., 0, [0., 0., 1.], 1.);
        let expected: BTreeSet<_> = front.shadow_batches.iter().map(|b| b.key).collect();
        assert_eq!(expected.len(), 12);
        for forward in [[0., 0., -1.], [1., 0., 0.], [0., 0., 1.], [0., 0., -1.]] {
            let frame = stream.update_view([0.; 3], 1080, 1., 0, forward, 1.);
            assert_eq!(
                frame
                    .shadow_batches
                    .iter()
                    .map(|b| b.key)
                    .collect::<BTreeSet<_>>(),
                expected
            );
            assert_eq!(frame.stats.shadow_lod_changes, 0);
            assert!(frame.stats.explicit_shadow_triangles <= 200_000);
        }
    }
    #[test]
    fn coarsening_waits_for_replacement_without_a_baseline_flash() {
        let mut stream = VegetationStream::new(
            World::new(7),
            VegetationConfig {
                grass_radius_m: 0.,
                flower_radius_m: 0.,
                tree_radius_m: 32.,
                max_triangles: 2_000,
                ..Default::default()
            },
        );
        // This regression isolates request/readiness selection. Temporal
        // ownership handoff is covered independently by shadow_lifecycle tests.
        stream.shadow_transitions_enabled = false;
        for species in 0..3 {
            for x in -3..=3 {
                for z in -3..=3 {
                    stream.tiles.insert(
                        Tile { species, x, z },
                        PlacedPlants::new(Vec::new(), 0, false),
                    );
                }
            }
        }
        let tree = PlantRecord {
            species: Species::Rowan,
            variant: 0,
            seed: 123,
            root: Cell { x: 0, y: 0, z: 320 },
            rotation: 0,
        };
        stream
            .tiles
            .get_mut(&Tile {
                species: 2,
                x: 0,
                z: 0,
            })
            .unwrap()
            .records
            .push(tree);
        let identity = MeshKey {
            species: 2,
            variant: 0,
            seed: tree.seed,
            tile: [0; 2],
            lod: 0,
            edit_id: 0,
        };
        let mesh = |cost| {
            Arc::new(VegetationMesh {
                woodland_volume: None,
                vertices: vec![],
                indices: vec![0; cost * 3],
            })
        };
        for (lod, cost) in [(2, 500), (8, 100)] {
            let key = MeshKey { lod, ..identity };
            stream.meshes.insert(key, (mesh(cost), 0));
            stream.mesh_costs.insert(key, (cost, 0));
        }
        let replacement = MeshKey { lod: 4, ..identity };
        stream.mesh_costs.insert(replacement, (200, 0));
        stream.pending_meshes.insert(replacement);
        stream.previous_lods.insert(identity, 2);
        stream.shadow_lods.insert(identity, 2);
        for _ in 0..3 {
            let pending = stream.update([0.; 3], 32, 1., 0);
            assert_eq!(pending.batches[0].key.lod, 2);
            assert_eq!(pending.shadow_batches[0].key.lod, 2);
            assert_eq!(pending.stats.tree_lod_changes, 0);
            assert_eq!(pending.stats.shadow_lod_changes, 0);
        }
        stream.meshes.insert(replacement, (mesh(200), 0));
        stream.pending_meshes.remove(&replacement);
        let ready = stream.update([0.; 3], 32, 1., 0);
        assert_eq!(ready.batches[0].key.lod, 4);
        assert_eq!(ready.shadow_batches[0].key.lod, 4);
        assert_eq!(ready.stats.tree_lod_changes, 1);
        assert_eq!(ready.stats.shadow_lod_changes, 1);
        let stable = stream.update([0.; 3], 32, 1., 0);
        assert_eq!(stable.stats.tree_lod_changes, 0);
        assert_eq!(stable.stats.shadow_lod_changes, 0);
    }
    #[test]
    fn static_cache_pressure_keeps_current_coverage_without_regeneration() {
        let mut stream = VegetationStream::new(
            World::new(7),
            VegetationConfig {
                grass_radius_m: 2.,
                flower_radius_m: 0.,
                tree_radius_m: 32.,
                max_triangles: 2_000,
                max_meshes: 3,
                ..Default::default()
            },
        );
        for species in 0..3 {
            for x in -3..=3 {
                for z in -3..=3 {
                    stream.tiles.insert(
                        Tile { species, x, z },
                        PlacedPlants::new(Vec::new(), 0, false),
                    );
                }
            }
        }
        let tree = PlantRecord {
            species: Species::Rowan,
            variant: 0,
            seed: 123,
            root: Cell { x: 0, y: 0, z: 320 },
            rotation: 0,
        };
        let grass = PlantRecord {
            species: Species::Grass,
            variant: 0,
            seed: 456,
            root: Cell { x: 64, y: 0, z: 64 },
            rotation: 0,
        };
        stream
            .tiles
            .get_mut(&Tile {
                species: 2,
                x: 0,
                z: 0,
            })
            .unwrap()
            .records
            .push(tree);
        stream
            .tiles
            .get_mut(&Tile {
                species: 0,
                x: 0,
                z: 0,
            })
            .unwrap()
            .records
            .push(grass);
        let tree_identity = MeshKey {
            species: 2,
            variant: 0,
            seed: tree.seed,
            tile: [0; 2],
            lod: 0,
            edit_id: 0,
        };
        let grass_identity = MeshKey {
            species: 0,
            variant: u8::MAX,
            seed: mix(7),
            tile: [0; 2],
            lod: 0,
            edit_id: 0,
        };
        for (key, cost) in [
            (
                MeshKey {
                    lod: 2,
                    ..tree_identity
                },
                500,
            ),
            (
                MeshKey {
                    lod: 4,
                    ..tree_identity
                },
                200,
            ),
            (
                MeshKey {
                    lod: 8,
                    ..tree_identity
                },
                100,
            ),
            (
                MeshKey {
                    lod: 2,
                    ..grass_identity
                },
                200,
            ),
        ] {
            stream.meshes.insert(
                key,
                (
                    Arc::new(VegetationMesh {
                        woodland_volume: None,
                        vertices: vec![],
                        indices: vec![0; cost * 3],
                    }),
                    0,
                ),
            );
            stream.mesh_costs.insert(key, (cost, 0));
        }
        stream.mesh_costs.insert(
            MeshKey {
                lod: 1,
                ..tree_identity
            },
            (2_000, 0),
        );
        stream.mesh_costs.insert(
            MeshKey {
                lod: 1,
                ..grass_identity
            },
            (5_000, 0),
        );
        stream.previous_lods.insert(tree_identity, 2);
        stream.previous_lods.insert(grass_identity, 2);
        stream.shadow_lods.insert(tree_identity, 4);
        for _ in 0..12 {
            let frame = stream.update([0.; 3], 1080, 1., 0);
            assert_eq!(frame.stats.selected_by_species, [1, 0, 1]);
            assert_eq!(frame.stats.explicit_shadow_instances, 1);
            assert_eq!(
                frame.stats.pending_jobs, 0,
                "resident fine coverage must not require evicted baseline8"
            );
            assert_eq!(frame.stats.selected_mesh_evictions, 0);
            assert!(stream.pending_meshes.is_empty());
            assert_eq!(stream.meshes.len(), 3);
            assert_eq!(
                stream.job_counters.snapshot(stream.workers.len()).started,
                [0; 3]
            );
        }
        assert!(!stream.meshes.contains_key(&MeshKey {
            lod: 8,
            ..tree_identity
        }));
    }
    #[test]
    fn source_change_rejects_old_content_but_camera_result_preserves_new_pending() {
        let world = World::new(7);
        let mut stream = VegetationStream::new(
            world.clone(),
            VegetationConfig {
                max_tiles: 0,
                ..Default::default()
            },
        );
        let tile = Tile {
            species: 2,
            x: 0,
            z: 0,
        };
        let obsolete = stream.epoch.load(Ordering::Relaxed);
        stream.set_world(World::new(8)); // Same revision, different canonical source.
        let (send, receive) = mpsc::sync_channel(2);
        stream.rx = receive;
        send.send((obsolete, Done::Tile(tile, 0, Vec::new())))
            .unwrap();
        stream.update([0.; 3], 1080, 1., 0);
        assert!(!stream.tiles.contains_key(&tile));
        // Permit one resident tile so this assertion checks content validity,
        // rather than immediately evicting the valid completion at max_tiles=0.
        stream.config.max_tiles = 1;
        let camera_epoch = stream.epoch.fetch_add(1, Ordering::Relaxed);
        stream.pending_tiles.insert(tile); // New request with identical identity.
        send.send((camera_epoch, Done::Tile(tile, 0, Vec::new())))
            .unwrap();
        stream.update([0.; 3], 1080, 1., 0);
        assert!(
            stream.tiles.contains_key(&tile),
            "old camera content remains reusable"
        );
        assert!(
            stream.pending_tiles.contains(&tile),
            "old completion cannot clear newer work"
        );
    }
    #[test]
    fn pool_completes_each_bounded_job_once_and_discards_obsolete_generation() {
        let world = World::new(7);
        let stream = VegetationStream::new(world.clone(), VegetationConfig::default());
        let generation = stream.epoch.load(Ordering::Relaxed);
        let count = stream.workers.len() * 2;
        for x in 0..count {
            stream
                .tx
                .as_ref()
                .unwrap()
                .send(Job::Tile(
                    Tile {
                        species: 0,
                        x: x as i64,
                        z: 0,
                    },
                    world.clone(),
                    generation,
                ))
                .unwrap();
        }
        let mut seen = BTreeSet::new();
        for _ in 0..count {
            let (epoch, done) = stream
                .rx
                .recv_timeout(std::time::Duration::from_secs(5))
                .unwrap();
            assert_eq!(epoch, generation);
            let Done::Tile(tile, revision, _) = done else {
                panic!("expected placement")
            };
            assert_eq!(revision, world.revision());
            assert!(seen.insert(tile));
        }
        // No racing camera epoch is needed to exercise cancellation: this job
        // is unambiguously obsolete before any worker can start it.
        stream.epoch.fetch_add(1, Ordering::Relaxed);
        stream
            .tx
            .as_ref()
            .unwrap()
            .send(Job::Tile(
                Tile {
                    species: 0,
                    x: 999,
                    z: 0,
                },
                world,
                generation,
            ))
            .unwrap();
        let deadline = Instant::now() + std::time::Duration::from_secs(5);
        loop {
            let jobs = stream.job_counters.snapshot(stream.workers.len());
            if jobs.cancelled[0] == 1 {
                assert_eq!(jobs.completed[0], count as u64);
                assert_eq!(jobs.started[0], count as u64 + 1);
                assert!(stream.rx.try_recv().is_err());
                break;
            }
            assert!(
                Instant::now() < deadline,
                "worker did not cancel obsolete work"
            );
            thread::yield_now();
        }
    }
}

type GroundCells = BTreeMap<Cell, (u8, [f32; 3])>;
#[cfg(test)]
mod ground_assembly_cache_tests {
    use super::*;
    fn key(seed: u64) -> GroundCacheKey {
        GroundCacheKey {
            records: vec![PlantRecord {
                species: Species::Grass,
                seed,
                root: Cell::default(),
                variant: 2,
                rotation: 0,
            }],
            origin: Cell::default(),
            edits: BTreeSet::new(),
        }
    }
    #[test]
    fn native_assembly_reuse_has_exact_identity_and_a_hard_cache_budget() {
        let mut cache = GroundCache {
            entries: Default::default(),
            bytes: 0,
            hits: 0,
            misses: 0,
        };
        let cells = Arc::new(BTreeMap::from([(Cell::default(), (1, [0.3, 0.4, 0.5]))]));
        cache.insert(key(7), cells.clone(), 4096);
        assert!(Arc::ptr_eq(&cells, &cache.get(&key(7)).unwrap()));
        let mut edited = key(7);
        edited.edits.insert(Cell::default());
        assert!(cache.get(&edited).is_none());
        let mut moved = key(7);
        moved.origin.x = -128;
        assert!(cache.get(&moved).is_none());
        assert!(cache.get(&key(8)).is_none());
        for seed in 8..100 {
            cache.insert(key(seed), cells.clone(), 4096);
            assert!(cache.bytes <= 4096);
        }
        assert!(cache.get(&key(7)).is_none());
        assert_eq!(cells[&Cell::default()].1, [0.3, 0.4, 0.5]); // eviction doesn't invalidate a live job
    }
    #[test]
    fn cached_native_assembly_equals_source_and_applies_edits() {
        let record = key(0x913ab).records[0];
        let empty = BTreeSet::new();
        let origin = Cell::default();
        let reference = ground_cells(&[record], origin, &empty, || false).unwrap();
        assert!(!reference.is_empty());
        let first = ground_cells_cached(&[record], origin, &empty, || false).unwrap();
        let warm = ground_cells_cached(&[record], origin, &empty, || false).unwrap();
        assert!(Arc::ptr_eq(&first, &warm));
        assert_eq!(*first, reference);
        let cell = *reference.first_key_value().unwrap().0;
        let edits = BTreeSet::from([cell]);
        let edited = ground_cells_cached(&[record], origin, &edits, || false).unwrap();
        assert!(!edited.contains_key(&cell));
        assert_eq!(
            *edited,
            ground_cells(&[record], origin, &edits, || false).unwrap()
        );
        assert!(ground_cells_cached(&[record], origin, &empty, || true).is_none());
    }
}
#[derive(Clone, PartialEq, Eq)]
struct GroundCacheKey {
    records: Vec<PlantRecord>,
    origin: Cell,
    edits: BTreeSet<Cell>,
}
struct GroundCache {
    entries: std::collections::VecDeque<(GroundCacheKey, Arc<GroundCells>, usize)>,
    bytes: usize,
    hits: u64,
    misses: u64,
}
impl GroundCache {
    fn get(&mut self, key: &GroundCacheKey) -> Option<Arc<GroundCells>> {
        let Some(index) = self.entries.iter().position(|e| &e.0 == key) else {
            self.misses += 1;
            return None;
        };
        self.hits += 1;
        let entry = self.entries.remove(index).unwrap();
        let cells = entry.1.clone();
        self.entries.push_back(entry);
        Some(cells)
    }
    fn insert(&mut self, key: GroundCacheKey, cells: Arc<GroundCells>, budget: usize) {
        // Deliberately conservative accounting for tree-node allocations and
        // record/key storage. Outstanding worker Arcs are separately live data.
        let bytes = cells.len().saturating_mul(128)
            + key.records.capacity() * std::mem::size_of::<PlantRecord>()
            + key.edits.len() * 128
            + std::mem::size_of::<GroundCacheKey>();
        if bytes > budget || self.entries.iter().any(|e| e.0 == key) {
            return;
        }
        while self.bytes.saturating_add(bytes) > budget || self.entries.len() >= 256 {
            let Some((_, _, old)) = self.entries.pop_front() else {
                break;
            };
            self.bytes -= old;
        }
        self.bytes += bytes;
        self.entries.push_back((key, cells, bytes));
    }
}
fn ground_cache() -> &'static std::sync::Mutex<GroundCache> {
    static CACHE: std::sync::OnceLock<std::sync::Mutex<GroundCache>> = std::sync::OnceLock::new();
    CACHE.get_or_init(|| {
        std::sync::Mutex::new(GroundCache {
            entries: Default::default(),
            bytes: 0,
            hits: 0,
            misses: 0,
        })
    })
}
pub(crate) fn ground_cache_json() -> String {
    let cache = ground_cache().lock().unwrap();
    format!("{{\"hits\":{},\"misses\":{},\"accounted_bytes\":{},\"budget_bytes\":67108864,\"entries\":{},\"scope\":\"process-shared native ground assembly; conservative accounting excludes worker-held Arcs\"}}",
        cache.hits, cache.misses, cache.bytes, cache.entries.len())
}
fn ground_cells_cached(
    records: &[PlantRecord],
    origin: Cell,
    edited: &BTreeSet<Cell>,
    cancel: impl Fn() -> bool,
) -> Option<Arc<GroundCells>> {
    if cancel() {
        return None;
    }
    static ENABLED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    let enabled = *ENABLED
        .get_or_init(|| std::env::var("FRONTIER_VEGETATION_GROUND_CACHE").as_deref() != Ok("off"));
    if !enabled {
        return ground_cells(records, origin, edited, cancel).map(Arc::new);
    }
    // The records encode exact plant seeds/shapes; the complete local edit set
    // encodes overrides. No camera, LOD, world pointer or lossy hash is identity.
    let key = GroundCacheKey {
        records: records.to_vec(),
        origin,
        edits: edited
            .iter()
            .copied()
            .filter(|c| {
                c.x >= origin.x && c.x < origin.x + 128 && c.z >= origin.z && c.z < origin.z + 128
            })
            .collect(),
    };
    if let Some(cells) = ground_cache().lock().unwrap().get(&key) {
        return Some(cells);
    }
    let cells = Arc::new(ground_cells(records, origin, edited, &cancel)?);
    if cancel() {
        return None;
    }
    ground_cache()
        .lock()
        .unwrap()
        .insert(key, cells.clone(), 64 * 1024 * 1024);
    Some(cells)
}
/// Assemble a complete globally addressed tile. Never pass a camera-selected
/// subset here: identical content keys must always produce identical voxels.
fn ground_cells(
    records: &[PlantRecord],
    origin: Cell,
    edited: &BTreeSet<Cell>,
    cancel: impl Fn() -> bool,
) -> Option<GroundCells> {
    ground_cells_for_world(None, records, origin, edited, cancel)
}

fn standing_ground_cells(
    world: &World,
    records: &[PlantRecord],
    origin: Cell,
    edited: &BTreeSet<Cell>,
    cancel: impl Fn() -> bool,
) -> Option<Arc<GroundCells>> {
    if records.iter().any(|p| world.legacy_plant_mask(p).is_some()) {
        return ground_cells_for_world(Some(world), records, origin, edited, cancel).map(Arc::new);
    }
    ground_cells_cached(records, origin, edited, cancel)
}

fn ground_cells_for_world(
    world: Option<&World>,
    records: &[PlantRecord],
    origin: Cell,
    edited: &BTreeSet<Cell>,
    cancel: impl Fn() -> bool,
) -> Option<GroundCells> {
    let mut cells = BTreeMap::new();
    for record in records {
        let mask = world.and_then(|w| w.legacy_plant_mask(record));
        let model = vegetation::model_for_cancellable(record, &cancel)?;
        for v in &model.voxels {
            let cell = record.world_cell(v.cell);
            if cell.x >= origin.x
                && cell.x < origin.x + 128
                && cell.z >= origin.z
                && cell.z < origin.z + 128
                && !mask.is_some_and(|m| m.removes(v.cell))
                && !edited.contains(&cell)
            {
                cells
                    .entry(Cell {
                        x: cell.x - origin.x,
                        y: cell.y - origin.y,
                        z: cell.z - origin.z,
                    })
                    .or_insert((v.material as u8, v.color));
            }
        }
    }
    if cancel() {
        None
    } else {
        Some(cells)
    }
}
fn mesh_bytes(mesh: &VegetationMesh) -> usize {
    mesh.vertices.capacity() * std::mem::size_of::<VegetationVertex>()
        + mesh.indices.capacity() * 4
        + mesh.woodland_volume.as_ref().map_or(0, |v| v.bytes())
}
fn evict<K: Ord + Copy, V>(map: &mut BTreeMap<K, V>, limit: usize, age: impl Fn(&V) -> u64) {
    while map.len() > limit {
        if let Some(key) = map.iter().min_by_key(|(_, v)| age(v)).map(|(k, _)| *k) {
            map.remove(&key);
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd)]
struct Paint {
    material: u8,
    color: [u32; 3],
    ao: u8,
}
// Exterior face samples distinguish crevices from convex edges. All samples
// are in aggregate-grid coordinates, so this stays bounded at every LOD. Coarse
// occupancy exaggerates canopy density; reduce its strength with stride.
fn face_visibility(
    blocks: &BTreeMap<[i64; 3], Paint>,
    c: [i64; 3],
    d: usize,
    sign: i64,
    step: i64,
) -> u8 {
    let mut exterior = c;
    exterior[d] += sign;
    let u = (d + 1) % 3;
    let v = (d + 2) % 3;
    let mut contact = 0.;
    for (a, b) in [
        (1, 0),
        (-1, 0),
        (0, 1),
        (0, -1),
        (1, 1),
        (-1, -1),
        (1, -1),
        (-1, 1),
    ] {
        let mut q = exterior;
        q[u] += a;
        q[v] += b;
        if blocks.contains_key(&q) {
            contact += 1.;
        }
    }
    let mut canopy = 0.;
    if d != 1 || sign > 0 {
        for r in [2, 4, 8, 16] {
            let mut q = c;
            q[d] += sign * (r / 2).max(1);
            q[1] += r;
            if blocks.contains_key(&q) {
                canopy += 1.;
            }
        }
    }
    let strength = 1. / (step as f32).sqrt();
    let visibility = 1. - strength * (0.22 * contact / 8. + 0.12 * canopy / 4.);
    // Sixteen visibility levels keep greedy merging useful without moving color.
    ((visibility * 15.).round().clamp(0., 15.) as u8) * 17
}
/// Coarse foliage coverage must not replace the rooted woody scaffold. Keep a
/// separately derived structural mesh and trim only the automatic downward
/// expansion of the lowest foliage row. Native geometry is unchanged. The two
/// display meshes may overlap inside the crown; this bounded proxy trades exact
/// internal occlusion for retaining the external trunk and crown support.
fn mesh_plant_cells(
    species: Species,
    cells: impl Iterator<Item = (Cell, u8, [f32; 3])>,
    stride: u8,
    cancel: impl Fn() -> bool,
) -> VegetationMesh {
    if species != Species::Rowan || stride < 4 {
        return mesh_cells(cells, stride, cancel);
    }
    let mut wood = Vec::new();
    let mut foliage = Vec::new();
    let mut foliage_bottom = i64::MAX;
    for (i, cell) in cells.enumerate() {
        if i % 1024 == 0 && cancel() {
            return VegetationMesh::default();
        }
        if cell.1 == Material::Wood as u8 {
            wood.push(cell);
        } else {
            foliage_bottom = foliage_bottom.min(cell.0.y);
            foliage.push(cell);
        }
    }
    // One finer structural level preserves the bole without making every far
    // tree pay near-native branch costs (stride8 crown -> stride4 wood).
    let mut structural = mesh_cells(wood.into_iter(), stride / 2, &cancel);
    if cancel() {
        return VegetationMesh::default();
    }
    let mut crown = mesh_cells(foliage.into_iter(), stride, &cancel);
    if cancel() {
        return VegetationMesh::default();
    }
    if foliage_bottom != i64::MAX {
        let floor = foliage_bottom as f32 * voxel_size() as f32;
        for vertex in &mut crown.vertices {
            vertex.position[1] = vertex.position[1].max(floor);
        }
    }
    let base = structural.vertices.len() as u32;
    structural.vertices.extend(crown.vertices);
    structural
        .indices
        .extend(crown.indices.into_iter().map(|i| i + base));
    structural
}
/// Palette-aware aggregation anchored on the canonical local grid, followed by
/// exposed-face extraction and coplanar greedy merging. Thin occupied features
/// retain aggregate coverage; majority material and mean color retain palette.
fn mesh_cells(
    cells: impl Iterator<Item = (Cell, u8, [f32; 3])>,
    stride: u8,
    cancel: impl Fn() -> bool,
) -> VegetationMesh {
    mesh_cells_scaled(cells, stride, stride, cancel)
}
fn mesh_ground_cells(
    cells: impl Iterator<Item = (Cell, u8, [f32; 3])>,
    stride: u8,
    cancel: impl Fn() -> bool,
) -> VegetationMesh {
    // Horizontal coverage may coarsen under pressure, but a low carpet must
    // not turn into half-meter-high cubes or bury its roots by half a meter.
    mesh_cells_scaled(cells, stride, stride.min(2), cancel)
}
fn mesh_cells_scaled(
    cells: impl Iterator<Item = (Cell, u8, [f32; 3])>,
    stride: u8,
    vertical_stride: u8,
    cancel: impl Fn() -> bool,
) -> VegetationMesh {
    static REFERENCE: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    if *REFERENCE
        .get_or_init(|| std::env::var("FRONTIER_VEGETATION_MESHER").as_deref() == Ok("reference"))
    {
        mesh_cells_scaled_reference(cells, stride, vertical_stride, cancel)
    } else {
        crate::vegetation_mesher::mesh_cells_scaled(cells, stride, vertical_stride, cancel)
    }
}

pub(crate) fn mesh_cells_scaled_reference(
    cells: impl Iterator<Item = (Cell, u8, [f32; 3])>,
    stride: u8,
    vertical_stride: u8,
    cancel: impl Fn() -> bool,
) -> VegetationMesh {
    let step = i64::from(stride.max(1));
    let steps = [step, i64::from(vertical_stride.max(1)), step];
    let mut groups: BTreeMap<[i64; 3], BTreeMap<u8, (usize, [f64; 3])>> = BTreeMap::new();
    for (i, (c, mat, color)) in cells.enumerate() {
        if i % 1024 == 0 && cancel() {
            return VegetationMesh::default();
        }
        let key = [
            c.x.div_euclid(step),
            c.y.div_euclid(steps[1]),
            c.z.div_euclid(step),
        ];
        let entry = groups
            .entry(key)
            .or_default()
            .entry(mat)
            .or_insert((0, [0.; 3]));
        entry.0 += 1;
        for j in 0..3 {
            entry.1[j] += color[j] as f64;
        }
    }
    let blocks: BTreeMap<[i64; 3], Paint> = groups
        .into_iter()
        .map(|(c, palette)| {
            let material = *palette
                .iter()
                .max_by_key(|(m, (n, _))| (*n, std::cmp::Reverse(**m)))
                .unwrap()
                .0;
            let count: usize = palette.values().map(|p| p.0).sum();
            let mut color = [0.; 3];
            for (_, sum) in palette.values() {
                for j in 0..3 {
                    color[j] += sum[j];
                }
            }
            let color = color.map(|v| ((v / count as f64) as f32).to_bits());
            (
                c,
                Paint {
                    material,
                    ao: 255,
                    color,
                },
            )
        })
        .collect();
    let mut planes: BTreeMap<(usize, i64, i64), BTreeMap<[i64; 2], Paint>> = BTreeMap::new();
    for (i, (c, paint)) in blocks.iter().enumerate() {
        if i % 1024 == 0 && cancel() {
            return VegetationMesh::default();
        }
        for d in 0..3 {
            for sign in [-1, 1] {
                let mut neighbor = *c;
                neighbor[d] += sign;
                if !blocks.contains_key(&neighbor) {
                    let mut face_paint = *paint;
                    face_paint.ao = face_visibility(&blocks, *c, d, sign, step);
                    planes
                        .entry((d, sign, c[d] + i64::from(sign > 0)))
                        .or_default()
                        .insert([c[(d + 1) % 3], c[(d + 2) % 3]], face_paint);
                }
            }
        }
    }
    let mut mesh = VegetationMesh::default();
    for ((d, sign, plane), mut faces) in planes {
        if cancel() {
            return VegetationMesh::default();
        }
        while let Some((&start, &paint)) = faces.first_key_value() {
            let mut w = 1;
            while faces.get(&[start[0] + w, start[1]]) == Some(&paint) {
                w += 1;
            }
            let mut h = 1;
            'height: loop {
                for x in 0..w {
                    if faces.get(&[start[0] + x, start[1] + h]) != Some(&paint) {
                        break 'height;
                    }
                }
                h += 1;
            }
            for y in 0..h {
                for x in 0..w {
                    faces.remove(&[start[0] + x, start[1] + y]);
                }
            }
            let base = mesh.vertices.len() as u32;
            let u = (d + 1) % 3;
            let v = (d + 2) % 3;
            let mut normal = [0.; 3];
            normal[d] = sign as f32;
            for [a, b] in [[0, 0], [w, 0], [w, h], [0, h]] {
                let mut p = [0.; 3];
                p[d] = (plane * steps[d]) as f32 * voxel_size() as f32;
                p[u] = ((start[0] + a) * steps[u]) as f32 * voxel_size() as f32;
                p[v] = ((start[1] + b) * steps[v]) as f32 * voxel_size() as f32;
                mesh.vertices.push(VegetationVertex {
                    position: p,
                    normal,
                    color: paint.color.map(f32::from_bits),
                    ao: paint.ao as f32 / 255.,
                    transmission: if paint.material == Material::Leaf as u8 {
                        1.
                    } else if paint.material == Material::Flower as u8 {
                        0.35
                    } else {
                        0.
                    },
                });
            }
            let indices = if sign > 0 {
                [0, 1, 2, 0, 2, 3]
            } else {
                [0, 2, 1, 0, 3, 2]
            };
            mesh.indices.extend(indices.map(|i| base + i));
        }
    }
    mesh
}

#[cfg(test)]
mod tests {
    #[test]
    fn woodland_display_library_preserves_unique_native_and_edited_geometry() {
        use super::{tree_display_key, MeshKey};
        use std::collections::BTreeSet;

        let mut distant = BTreeSet::new();
        let mut native = BTreeSet::new();
        for seed in 0..512 {
            let tree = MeshKey {
                species: 2,
                variant: 3,
                seed,
                tile: [0; 2],
                lod: 0,
                edit_id: 0,
            };
            distant.insert(tree_display_key(tree, 16, true));
            native.insert(tree_display_key(tree, 1, true));
            let edit = MeshKey { edit_id: 1, ..tree };
            assert_eq!(tree_display_key(edit, 16, true).seed, seed);
            assert_eq!(tree_display_key(tree, 16, false).seed, seed);
        }
        assert_eq!(distant.len(), 16);
        assert_eq!(native.len(), 512);
    }

    #[test]
    fn matched_tree_transition_retains_current_until_intermediate_is_resident() {
        use super::*;
        let world = World::new(7);
        let mut stream = VegetationStream::new(
            world.clone(),
            VegetationConfig {
                grass_radius_m: 0.,
                flower_radius_m: 0.,
                tree_radius_m: 600.,
                max_triangles: 10_000,
                ..Default::default()
            },
        );
        stream.matched_tree_lods = true;
        stream.shadows_enabled = false;
        for x in -22..=22 {
            for z in -22..=22 {
                stream.tiles.insert(
                    Tile { species: 2, x, z },
                    PlacedPlants::new(Vec::new(), 0, false),
                );
            }
        }
        let p = PlantRecord {
            species: Species::Rowan,
            seed: 941,
            variant: 3,
            root: Cell {
                x: 0,
                y: 0,
                z: 4800,
            },
            rotation: 0,
        };
        stream
            .tiles
            .get_mut(&Tile {
                species: 2,
                x: 0,
                z: 9,
            })
            .unwrap()
            .records
            .push(p);
        let identity = MeshKey {
            species: 2,
            seed: p.seed,
            variant: p.variant,
            tile: [0; 2],
            lod: 0,
            edit_id: 0,
        };
        let mesh = |cost| {
            Arc::new(VegetationMesh {
                woodland_volume: None,
                vertices: vec![],
                indices: vec![0; cost * 3],
            })
        };
        for (lod, cost) in [(4, 300), (16, 40)] {
            let key = MeshKey { lod, ..identity };
            stream.meshes.insert(key, (mesh(cost), 0));
            stream.mesh_costs.insert(key, (cost, 0));
        }
        stream.previous_lods.insert(identity, 4);
        let intermediate = MeshKey { lod: 8, ..identity };
        stream.pending_meshes.insert(intermediate);
        let fov = 60f32.to_radians();
        let waiting = stream.update_view(
            [0., 1.7, 40.],
            1080,
            fov,
            world.revision(),
            [0., 0., 1.],
            16. / 9.,
        );
        assert_eq!(
            waiting.batches[0].key.lod, 4,
            "resident16 must not flash while8 is pending"
        );
        stream.meshes.insert(intermediate, (mesh(100), 0));
        stream.mesh_costs.insert(intermediate, (100, 0));
        stream.pending_meshes.remove(&intermediate);
        for distance in [260., 255., 250., 249., 260., 300.] {
            let frame = stream.update([0., 1.7, 300. - distance], 1080, fov, world.revision());
            assert_eq!(frame.batches[0].key.lod, 8, "distance={distance}");
            assert_eq!(frame.batches.len(), 1);
        }
        let projection = 1080. / (2. * (fov as f64 / 2.).tan());
        assert_eq!(
            tree_target_stride(260., projection, &stream.config, false),
            16,
            "old control retained"
        );
        assert_eq!(
            tree_target_stride(150., projection, &stream.config, true),
            selected_stride(150., projection, &stream.config).min(4)
        );
    }
    #[test]
    fn distant_tree_uses_cached_proxy_beyond_old_horizon_and_invalidates_for_edits() {
        use super::*;
        let world = World::new(7);
        let mut stream = VegetationStream::new(
            world.clone(),
            VegetationConfig {
                grass_radius_m: 0.,
                flower_radius_m: 0.,
                tree_radius_m: 400.,
                ..Default::default()
            },
        );
        for x in -15..=15 {
            for z in -15..=15 {
                stream.tiles.insert(
                    Tile { species: 2, x, z },
                    PlacedPlants::new(Vec::new(), 0, false),
                );
            }
        }
        let p = PlantRecord {
            species: Species::Rowan,
            seed: 941,
            variant: 3,
            root: Cell {
                x: 0,
                y: 0,
                z: 4800,
            },
            rotation: 0,
        };
        stream
            .tiles
            .get_mut(&Tile {
                species: 2,
                x: 0,
                z: 9,
            })
            .unwrap()
            .records
            .push(p);
        let key = MeshKey {
            species: 2,
            seed: p.seed,
            variant: p.variant,
            tile: [0; 2],
            lod: 16,
            edit_id: 0,
        };
        let mesh = Arc::new(distant_tree_mesh(p.seed, p.variant, || false));
        stream.mesh_costs.insert(key, (mesh.indices.len() / 3, 0));
        stream.meshes.insert(key, (mesh, 0));
        let frame = stream.update_view(
            [0., 1.7, 0.],
            1080,
            1.,
            world.revision(),
            [0., 0., 1.],
            16. / 9.,
        );
        assert!(frame.batches.iter().any(|b| b.key == key));
        assert_eq!(frame.stats.tree_lod_histogram[4], 1);
        assert!(
            !stream.pending_meshes.contains(&key),
            "cached proxy must not regenerate"
        );
        assert_ne!(plant_edit_id(&p, &[p.root], 9), 0);
        assert_eq!(plant_edit_id(&p, &[Cell { x: 0, y: 0, z: 0 }], 9), 0);
    }
    #[test]
    fn delegated_instance_cannot_evict_a_shared_outside_tree_template() {
        use super::*;
        let mut stream = VegetationStream::new(
            World::new(7),
            VegetationConfig {
                grass_radius_m: 0.,
                flower_radius_m: 0.,
                tree_radius_m: 64.,
                ..Default::default()
            },
        );
        for species in 0..3 {
            for x in -8..=8 {
                for z in -8..=8 {
                    stream.tiles.insert(
                        Tile { species, x, z },
                        PlacedPlants::new(Vec::new(), 0, false),
                    );
                }
            }
        }
        let inside = PlantRecord {
            species: Species::Rowan,
            variant: 3,
            seed: 1274974721108113005,
            root: Cell { x: 0, y: 0, z: 0 },
            rotation: 0,
        };
        let outside = PlantRecord {
            root: Cell { x: 320, y: 0, z: 0 },
            ..inside
        };
        stream
            .tiles
            .get_mut(&Tile {
                species: 2,
                x: 0,
                z: 0,
            })
            .unwrap()
            .records
            .push(inside);
        stream
            .tiles
            .get_mut(&Tile {
                species: 2,
                x: 1,
                z: 0,
            })
            .unwrap()
            .records
            .push(outside);
        let identity = MeshKey {
            species: 2,
            variant: inside.variant,
            seed: inside.seed,
            tile: [0; 2],
            lod: 0,
            edit_id: 0,
        };
        for lod in [1, 2, 4, 8] {
            let key = MeshKey { lod, ..identity };
            stream.meshes.insert(
                key,
                (
                    Arc::new(VegetationMesh {
                        woodland_volume: None,
                        vertices: vec![],
                        indices: vec![0; 30],
                    }),
                    0,
                ),
            );
            stream.mesh_costs.insert(key, (10, 0));
        }
        let owner = Arc::new(crate::naadf::ownership::Ownership::new(
            [[-8., -8., -8.], [8., 24., 8.]],
            16,
            &vec![true; 256],
        ));
        assert!(owner.plant(&inside));
        assert!(!owner.plant(&outside));
        stream.set_naadf_owner(Some(owner));
        // Reproduce an outside placement arriving after cumulative eviction.
        stream.naadf_omitted_keys.insert(identity);
        for _ in 0..3 {
            let frame = stream.update([10., 1.7, 0.], 1080, 1., 0);
            assert_eq!(frame.stats.pending_jobs, 0);
            let instances: Vec<_> = frame.batches.iter().flat_map(|b| &b.instances).collect();
            assert_eq!(instances.len(), 1);
            assert_eq!(instances[0].root_cell, [320, 0, 0]);
            assert!(!stream.naadf_omitted_keys.contains(&identity));
            assert!(stream.pending_meshes.is_empty());
        }
    }

    #[test]
    fn owner_change_cancels_placement_and_mesh_demand_but_keeps_source_records() {
        use super::*;
        let mut stream = VegetationStream::new(World::new(7), VegetationConfig::default());
        let tile = Tile {
            species: 0,
            x: 0,
            z: 0,
        };
        let key = MeshKey {
            species: 0,
            variant: 0,
            seed: 1,
            tile: [0; 2],
            lod: 1,
            edit_id: 0,
        };
        stream.pending_tiles.insert(tile);
        stream.tile_started.insert(tile, Instant::now());
        stream.pending_meshes.insert(key);
        stream.mesh_started.insert(key, Instant::now());
        stream
            .tiles
            .insert(tile, PlacedPlants::new(vec![], 0, false));
        let owner = Arc::new(crate::naadf::ownership::Ownership::new(
            [[-8.; 3], [8.; 3]],
            16,
            &vec![true; 256],
        ));
        stream.set_naadf_owner(Some(owner));
        assert!(stream.pending_tiles.is_empty() && stream.pending_meshes.is_empty());
        assert!(stream.tile_started.is_empty() && stream.mesh_started.is_empty());
        assert!(stream.tiles.contains_key(&tile));
    }

    use super::*;
    #[test]
    fn distance_hysteresis_preserves_detail_until_outside_exit_band() {
        let c = VegetationConfig::default();
        assert_eq!(
            hysteretic_stride(
                ground_stride(8.1, 100., &c),
                ground_stride(8.1 * 0.9, 100., &c),
                Some(1)
            ),
            1
        );
        assert_eq!(
            hysteretic_stride(
                ground_stride(9., 100., &c),
                ground_stride(9. * 0.9, 100., &c),
                Some(1)
            ),
            2
        );
        assert_eq!(
            hysteretic_stride(1, 1, Some(4)),
            1,
            "approach refines immediately"
        );
        assert_eq!(
            hysteretic_stride(4, 2, None),
            4,
            "new demand has no invented history"
        );
    }
    #[test]
    fn offline_reference_is_opt_in_native_budget_without_species_caps() {
        let default = VegetationConfig::default();
        assert!(!default.reference);
        for flag in [None, Some("0"), Some("true"), Some("")] {
            let config = default.clone().with_reference_flag(flag);
            assert!(!config.reference);
            assert_eq!(config.max_triangles, 1_000_000);
        }
        let reference = default.with_reference_flag(Some("1"));
        assert!(reference.reference);
        assert_eq!(reference.max_triangles, 32_000_000);
        assert_eq!(reference.max_instances, 20_000);
        assert!(budget_allows(
            &reference,
            &VegetationStats::default(),
            2,
            30_000_000
        ));
        assert!(budget_allows(
            &reference,
            &VegetationStats::default(),
            1,
            30_000_000
        ));
        assert!(!budget_allows(
            &reference,
            &VegetationStats::default(),
            0,
            32_000_001
        ));
        let full = VegetationStats {
            triangles: 32_000_000,
            ..Default::default()
        };
        assert!(!budget_allows(&reference, &full, 2, 1));
    }
    #[test]
    fn tree_reservation_keeps_far_coverage_while_refining_near_trees() {
        let total = 1_000_000;
        let count = 101;
        let baseline = 1_000;
        let native = 50_000;
        let mut remaining = count * baseline;
        let mut spent = 0;
        let mut refined = 0;
        let mut covered = 0;
        for _ in 0..count {
            remaining -= baseline;
            let room = tree_refinement_headroom(total, spent, remaining);
            let selected = if native <= room {
                refined += 1;
                native
            } else {
                baseline
            };
            assert!(selected <= room, "fine trees must not steal later coverage");
            spent += selected;
            covered += 1;
        }
        assert_eq!(covered, count);
        assert!(refined > 0 && refined < count);
        assert!(spent <= 650_000);
        assert_eq!(tree_refinement_headroom(total, 650_000, 1_000), 0);
    }
    #[test]
    fn frustum_rejects_behind_and_side_spheres_but_keeps_front() {
        let view = CullView::new([0.; 3], [0., 0., 1.], std::f32::consts::FRAC_PI_2, 1.).unwrap();
        assert!(view.intersects_sphere(glam::DVec3::new(0., 0., 10.), 1.));
        assert!(!view.intersects_sphere(glam::DVec3::new(0., 0., -10.), 1.));
        assert!(!view.intersects_sphere(glam::DVec3::new(20., 0., 10.), 1.));
        assert!(!view.intersects_sphere(glam::DVec3::new(0., 20., 10.), 1.));
        assert!(!view.intersects_sphere(glam::DVec3::new(-20., 0., 10.), 1.));
    }
    #[test]
    fn frustum_conservatively_retains_bounds_crossing_planes() {
        let view = CullView::new([0.; 3], [0., 0., 1.], std::f32::consts::FRAC_PI_2, 1.).unwrap();
        // Sphere centers lie outside, but their occupied bounds intersect.
        assert!(view.intersects_sphere(glam::DVec3::new(11., 0., 10.), 1.));
        assert!(view.intersects_sphere(glam::DVec3::new(0., 11., 10.), 1.));
        assert!(view.intersects_sphere(glam::DVec3::new(0., 0., -0.5), 1.));
        let wide = CullView::new([0.; 3], [0., 0., 1.], std::f32::consts::FRAC_PI_2, 2.).unwrap();
        assert!(wide.intersects_sphere(glam::DVec3::new(19., 0., 10.), 0.1));
        assert!(CullView::new([0.; 3], [0.; 3], 1., 1.).is_none());
    }
    #[test]
    fn ground_tiles_preserve_seeded_rotated_native_cells_and_edits() {
        let origin = Cell {
            x: -128,
            y: 0,
            z: 256,
        };
        let records = [
            PlantRecord {
                species: Species::Grass,
                variant: 2,
                seed: 17,
                root: Cell {
                    x: -90,
                    y: 64,
                    z: 290,
                },
                rotation: 3,
            },
            PlantRecord {
                species: Species::Grass,
                variant: 2,
                seed: 18,
                root: Cell {
                    x: -70,
                    y: 61,
                    z: 312,
                },
                rotation: 1,
            },
        ];
        let mut expected = BTreeMap::new();
        for p in &records {
            for v in &vegetation::model_for(p).voxels {
                let c = p.world_cell(v.cell);
                expected
                    .entry(Cell {
                        x: c.x - origin.x,
                        y: c.y,
                        z: c.z - origin.z,
                    })
                    .or_insert((v.material as u8, v.color));
            }
        }
        assert_eq!(
            ground_cells(&records, origin, &BTreeSet::new(), || false).unwrap(),
            expected
        );
        let edited = records[0].root;
        expected.remove(&Cell {
            x: edited.x - origin.x,
            y: edited.y,
            z: edited.z - origin.z,
        });
        assert_eq!(
            ground_cells(&records, origin, &BTreeSet::from([edited]), || false).unwrap(),
            expected
        );
        // A neighboring root may cross the tile edge, but each native voxel
        // belongs to one tile, preventing duplicate coplanar seeded colors.
        let boundary = PlantRecord {
            root: Cell {
                x: 0,
                y: 10,
                z: 290,
            },
            ..records[0]
        };
        let left = ground_cells(&[boundary], origin, &BTreeSet::new(), || false).unwrap();
        let right_origin = Cell { x: 0, ..origin };
        let right = ground_cells(&[boundary], right_origin, &BTreeSet::new(), || false).unwrap();
        assert!(!left.is_empty() && !right.is_empty());
        assert_eq!(
            left.len() + right.len(),
            vegetation::model_for(&boundary).voxels.len()
        );
        assert!(ground_cells(&records, origin, &BTreeSet::new(), || true).is_none());
    }
    #[test]
    fn rowans_reserve_ground_budget_and_ground_borrows_unused_tree_budget() {
        let config = VegetationConfig::default();
        let mut stats = VegetationStats::default();
        assert!(budget_allows(&config, &stats, 2, 650_000));
        stats.triangles = 650_000;
        stats.triangles_by_species[2] = 650_000;
        assert!(!budget_allows(&config, &stats, 2, 1));
        assert!(budget_allows(&config, &stats, 0, 250_000));
        stats.triangles += 250_000;
        stats.triangles_by_species[0] = 250_000;
        assert!(budget_allows(&config, &stats, 1, 100_000));
        assert!(!budget_allows(&config, &stats, 1, 100_001));
        let flower_full = VegetationStats {
            triangles: 100_000,
            triangles_by_species: [0, 100_000, 0],
            ..Default::default()
        };
        assert!(budget_allows(&config, &flower_full, 1, 900_000));
        assert!(!budget_allows(&config, &flower_full, 1, 900_001));
        assert!(budget_allows(&config, &flower_full, 0, 900_000));
        assert!(budget_allows(
            &config,
            &VegetationStats::default(),
            0,
            1_000_000
        ));
    }
    fn cell(x: i64, y: i64, z: i64) -> (Cell, u8, [f32; 3]) {
        (Cell { x, y, z }, 1, [0.2, 0.4, 0.1])
    }
    #[test]
    fn cuboid_merges_to_six_exposed_quads() {
        let mesh = mesh_cells(
            (0..4).flat_map(|x| (0..3).flat_map(move |y| (0..2).map(move |z| cell(x, y, z)))),
            1,
            || false,
        );
        assert_eq!(mesh.indices.len(), 36);
        assert_eq!(mesh.vertices.len(), 24);
        assert!(mesh.vertices.iter().all(|v| v.ao == 1.));
    }
    #[test]
    fn static_visibility_shades_crevices_without_changing_pigment() {
        let single = mesh_cells([cell(0, 0, 0)].into_iter(), 1, || false);
        assert!(single.vertices.iter().all(|v| v.ao == 1.));
        let cells = [cell(0, 0, 0), cell(1, 1, 0), cell(1, 0, 1)];
        let crevice = mesh_cells(cells.into_iter(), 1, || false);
        assert!(crevice.vertices.iter().any(|v| v.ao < 1.));
        assert!(crevice.vertices.iter().all(|v| v.ao >= 0.65 && v.ao <= 1.));
        assert!(crevice.vertices.iter().all(|v| v.color == [0.2, 0.4, 0.1]));
        // Filling a coarse block cannot amplify static occlusion strength.
        let blocks = BTreeMap::from([
            (
                [0, 0, 0],
                Paint {
                    material: 1,
                    color: [0; 3],
                    ao: 255,
                },
            ),
            (
                [1, 1, 0],
                Paint {
                    material: 1,
                    color: [0; 3],
                    ao: 255,
                },
            ),
        ]);
        assert!(
            face_visibility(&blocks, [0, 0, 0], 0, 1, 8)
                >= face_visibility(&blocks, [0, 0, 0], 0, 1, 1)
        );
        assert_eq!(std::mem::size_of::<VegetationVertex>(), 44);
    }
    #[test]
    fn face_winding_is_outward() {
        let m = mesh_cells([cell(0, 0, 0)].into_iter(), 1, || false);
        for t in m.indices.chunks_exact(3) {
            let a = m.vertices[t[0] as usize];
            let b = m.vertices[t[1] as usize];
            let c = m.vertices[t[2] as usize];
            let u = glam::Vec3::from(b.position) - glam::Vec3::from(a.position);
            let v = glam::Vec3::from(c.position) - glam::Vec3::from(a.position);
            assert!(u.cross(v).dot(glam::Vec3::from(a.normal)) > 0.);
        }
    }
    #[test]
    fn coarse_negative_grid_and_thin_coverage() {
        let m = mesh_cells([cell(-1, 0, 0), cell(0, 0, 0)].into_iter(), 4, || false);
        assert_eq!(m.indices.len(), 36);
        assert!(m.vertices.iter().any(|v| v.position[0] == -0.25));
        assert!(m.vertices.iter().any(|v| v.position[0] == 0.25));
    }
    #[test]
    fn palette_boundaries_do_not_merge() {
        let mut b = cell(1, 0, 0);
        b.1 = 2;
        let m = mesh_cells([cell(0, 0, 0), b].into_iter(), 1, || false);
        assert_eq!(m.indices.len(), 60);
    }
    #[test]
    fn cancellation_emits_no_partial_mesh() {
        assert!(mesh_cells([cell(0, 0, 0)].into_iter(), 1, || true)
            .indices
            .is_empty());
    }
    #[test]
    fn deterministic_eviction_is_bounded() {
        let mut cache = BTreeMap::from([(0, ("a", 2)), (1, ("b", 1)), (2, ("c", 3))]);
        evict(&mut cache, 2, |v| v.1);
        assert_eq!(cache.keys().copied().collect::<Vec<_>>(), vec![0, 2]);
    }
    #[test]
    fn coarse_tree_keeps_separate_wood_and_native_crown_floor() {
        let bark = [0.4, 0.2, 0.1];
        let leaf = [0.1, 0.5, 0.1];
        let mut cells = vec![(Cell::default(), Material::Wood as u8, bark)];
        for y in 1..14 {
            cells.push((Cell { x: 0, y, z: 0 }, Material::Wood as u8, bark));
        }
        for x in -2..3 {
            cells.push((Cell { x, y: 13, z: 0 }, Material::Leaf as u8, leaf));
        }
        let coarse = mesh_plant_cells(Species::Rowan, cells.clone().into_iter(), 8, || false);
        assert!(coarse
            .vertices
            .iter()
            .any(|v| v.color == bark && v.position[1] < 0.5));
        let crown = coarse
            .vertices
            .iter()
            .filter(|v| v.color == leaf)
            .collect::<Vec<_>>();
        assert!(!crown.is_empty());
        assert_eq!(
            crown
                .iter()
                .map(|v| v.position[1])
                .fold(f32::INFINITY, f32::min),
            13. / 16.
        );
        assert!(coarse
            .indices
            .iter()
            .all(|&i| (i as usize) < coarse.vertices.len()));
        assert!(
            mesh_plant_cells(Species::Rowan, cells.clone().into_iter(), 8, || true)
                .vertices
                .is_empty()
        );
        for stride in [1, 2] {
            let baseline = mesh_cells(cells.clone().into_iter(), stride, || false);
            let actual =
                mesh_plant_cells(Species::Rowan, cells.clone().into_iter(), stride, || false);
            assert_eq!(actual.indices, baseline.indices);
            assert_eq!(
                bytemuck::cast_slice::<VegetationVertex, u8>(&actual.vertices),
                bytemuck::cast_slice::<VegetationVertex, u8>(&baseline.vertices)
            );
        }
    }
    #[test]
    fn structural_tree_template_costs_remain_bounded() {
        let mut costs = Vec::new();
        for variant in 0..vegetation::variant_count(Species::Rowan) {
            let p = PlantRecord {
                species: Species::Rowan,
                variant,
                seed: 0,
                root: Cell::default(),
                rotation: 0,
            };
            let model = vegetation::model_for(&p);
            let cells = || {
                model
                    .voxels
                    .iter()
                    .map(|v| (v.cell, v.material as u8, v.color))
            };
            let coarse = mesh_plant_cells(Species::Rowan, cells(), 8, || false);
            let native = mesh_plant_cells(Species::Rowan, cells(), 1, || false);
            costs.push((variant, coarse.indices.len() / 3, native.indices.len() / 3));
            assert!(coarse.indices.len() < native.indices.len());
        }
        eprintln!("structural tree costs (variant, stride8, native): {costs:?}");
        assert!(costs.iter().map(|v| v.1).max().unwrap() * 64 <= 450_000);
    }
    #[test]
    fn coarse_ground_keeps_low_native_carpet_height() {
        let cells = [cell(1, 101, 1), cell(6, 102, 6), cell(2, 101, 6)];
        let mesh = mesh_ground_cells(cells.into_iter(), 8, || false);
        assert!(mesh
            .vertices
            .iter()
            .all(|v| v.position[1] >= 100. * voxel_size() as f32
                && v.position[1] <= 104. * voxel_size() as f32));
        assert!(!mesh.indices.is_empty());
        assert!(mesh_ground_cells(cells.into_iter(), 8, || true)
            .indices
            .is_empty());
    }
    #[test]
    fn coarse_palette_keeps_mean_coverage() {
        let a = (Cell { x: 0, y: 0, z: 0 }, 1, [1., 0., 0.]);
        let b = (Cell { x: 1, y: 0, z: 0 }, 2, [0., 0., 1.]);
        let mesh = mesh_cells([a, b].into_iter(), 2, || false);
        assert_eq!(mesh.indices.len(), 36);
        assert!(mesh.vertices.iter().all(|v| v.color == [0.5, 0., 0.5]));
    }
    #[test]
    fn settled_static_frames_reuse_mesh_arcs_and_invalidate_on_inputs() {
        let world = World::new(37).with_vegetation();
        let config = VegetationConfig {
            grass_radius_m: 2.,
            flower_radius_m: 0.,
            tree_radius_m: 0.,
            max_tiles: 16,
            ..Default::default()
        };
        let camera = [20., world.height_m(20., 0.) + 1.7, 0.];
        let mut stream = VegetationStream::new(world.clone(), config);
        let mut settled = None;
        for _ in 0..2000 {
            let frame = stream.update(camera, 900, 1., world.revision());
            if frame.stats.pending_jobs == 0 {
                settled = Some(frame);
                break;
            }
            thread::sleep(std::time::Duration::from_millis(1));
        }
        let first = settled.expect("small canonical grass demand settles");
        assert!(
            !first.batches.is_empty(),
            "fixture must exercise real mesh Arc reuse"
        );
        let builds = stream.regroup_builds;
        let tick = stream.tick;
        let second = stream.update(camera, 900, 1., world.revision());
        assert_eq!(
            stream.regroup_builds, builds,
            "settled hit must skip record grouping and jobs"
        );
        assert_eq!(stream.tick, tick, "idle reuse preserves relative LRU ages");
        assert_eq!(first.batches.len(), second.batches.len());
        for (a, b) in first.batches.iter().zip(&second.batches) {
            assert_eq!(a.key, b.key);
            assert!(Arc::ptr_eq(&a.mesh, &b.mesh));
            let instances = |b: &VegetationBatch| {
                b.instances
                    .iter()
                    .map(|i| (i.root_cell, i.quarter_turn, i.fade.to_bits()))
                    .collect::<Vec<_>>()
            };
            assert_eq!(instances(a), instances(b));
        }
        let moved = [camera[0] + 0.125, camera[1], camera[2]];
        stream.update(moved, 900, 1., world.revision());
        assert_eq!(stream.regroup_builds, builds + 1);
        stream.config.pixel_error += 0.125;
        stream.update(moved, 900, 1., world.revision());
        assert_eq!(stream.regroup_builds, builds + 2);
        stream.update_view(moved, 900, 1., world.revision(), [0., 0., 1.], 16. / 9.);
        assert_eq!(stream.regroup_builds, builds + 3);
        stream.set_world(World::new(38).with_vegetation());
        assert!(
            stream.stable_frame.is_none(),
            "new snapshot releases retained frame before eviction"
        );
        stream.update(moved, 900, 1., 0);
        assert_eq!(stream.regroup_builds, builds + 4);
    }
    #[test]
    fn missing_neighbor_coverage_does_not_demote_resident_ground_detail() {
        // Exercise the real selector with cheap, deterministic cached geometry.
        // A new tile's missing baseline must not reset every existing tile to 8.
        let world = World::new(7);
        let mut stream = VegetationStream::new(
            world.clone(),
            VegetationConfig {
                grass_radius_m: 20.,
                flower_radius_m: 0.,
                tree_radius_m: 0.,
                ..Default::default()
            },
        );
        let tile = Tile {
            species: 0,
            x: 0,
            z: 0,
        };
        let plant = PlantRecord {
            species: Species::Grass,
            variant: 0,
            seed: 123,
            root: Cell { x: 64, y: 0, z: 64 },
            rotation: 0,
        };
        stream
            .tiles
            .insert(tile, PlacedPlants::new(vec![plant], 0, false));
        let batch = PlantRecord {
            variant: u8::MAX,
            seed: mix(world.seed() ^ mix(0) ^ 0u64.rotate_left(31)),
            root: Cell { x: 0, y: 0, z: 0 },
            ..plant
        };
        let mesh = Arc::new(mesh_ground_cells(
            [(plant.root, Material::Grass as u8, [0.2, 0.5, 0.1])].into_iter(),
            1,
            || false,
        ));
        for lod in [1, 2, 4, 8] {
            let key = ground_key(&batch, lod, 0);
            stream.mesh_costs.insert(key, (mesh.indices.len() / 3, 0));
            stream.meshes.insert(key, (mesh.clone(), 0));
        }
        let camera = [4., 1.7, 4.];
        let before = stream.update(camera, 720, 1., world.revision());
        assert_eq!(
            before
                .batches
                .iter()
                .find(|b| b.key.tile == [0, 0])
                .unwrap()
                .key
                .lod,
            1
        );
        // Deliver the new placement through the real completion/invalidation
        // path, as opposed to mutating a cached source behind its revision key.
        let mut records = stream.tiles[&tile].records.clone();
        records.push(PlantRecord {
            root: Cell {
                x: 192,
                y: 0,
                z: 64,
            },
            seed: 456,
            ..plant
        });
        let (done, receive) = mpsc::sync_channel(1);
        stream.rx = receive;
        done.send((
            stream.epoch.load(Ordering::Relaxed),
            Done::Tile(tile, world.revision(), records),
        ))
        .unwrap();
        let during = stream.update(camera, 720, 1., world.revision());
        assert_eq!(
            during
                .batches
                .iter()
                .find(|b| b.key.tile == [0, 0])
                .unwrap()
                .key
                .lod,
            1,
            "unrelated missing coverage must not flash an already resident tile coarse"
        );
        assert!(during.stats.retained_ground_detail > 0);
        let farther = stream.update([25., 1.7, 4.], 720, 1., world.revision());
        assert_eq!(
            farther
                .batches
                .iter()
                .find(|b| b.key.tile == [0, 0])
                .unwrap()
                .key
                .lod,
            4,
            "retention must still respect distance-based quality"
        );
        stream.config.max_triangles = mesh.indices.len() / 3 - 1;
        let constrained = stream.update(camera, 720, 1., world.revision());
        assert!(
            constrained.stats.triangles <= stream.config.max_triangles,
            "retention must not bypass the hard geometry budget"
        );
    }
    #[test]
    fn static_frame_key_uses_exact_pose_projection_and_config_bits() {
        let config = VegetationConfig::default();
        let key = |camera, height, fov, revision, config: &VegetationConfig, view| {
            StableFrameKey::new(camera, height, fov, revision, config, view)
        };
        let baseline = key([0.; 3], 900, 1., 0, &config, None);
        assert_ne!(baseline, key([-0., 0., 0.], 900, 1., 0, &config, None));
        assert_ne!(baseline, key([0.; 3], 901, 1., 0, &config, None));
        assert_ne!(baseline, key([0.; 3], 900, 1.1, 0, &config, None));
        assert_ne!(baseline, key([0.; 3], 900, 1., 1, &config, None));
        let mut changed = config.clone();
        changed.max_meshes += 1;
        assert_ne!(baseline, key([0.; 3], 900, 1., 0, &changed, None));
        let view = CullView::new([0.; 3], [0., 0., 1.], 1., 16. / 9.);
        assert_ne!(baseline, key([0.; 3], 900, 1., 0, &config, view));
    }
    #[test]
    fn stream_settles_with_bounded_tiles_and_rejects_stale_revision() {
        // Disabled vegetation isolates scheduling/cancellation from model work.
        let world = World::new(7);
        let config = VegetationConfig {
            max_tiles: 8,
            ..Default::default()
        };
        let mut stream = VegetationStream::new(world, config);
        let mut settled = false;
        for _ in 0..1000 {
            let frame = stream.update([-0.1, 20., -0.1], 1080, 1., 0);
            assert!(frame.stats.resident_tiles <= 8);
            assert!(frame.batches.is_empty());
            if frame.stats.pending_jobs == 0 {
                settled = true;
                break;
            }
            thread::sleep(std::time::Duration::from_millis(1));
        }
        assert!(settled, "bounded empty-tile work should settle");
        let frame = stream.update([5000., 20., 5000.], 1080, 1., 1);
        assert!(frame.batches.is_empty());
        assert_ne!(frame.stats.pending_jobs, 0);
    }
}

#[cfg(test)]
mod flower_turn_tests {
    use super::*;

    fn flower_surround() -> (VegetationStream, World) {
        let world = World::new(7);
        let mut stream = VegetationStream::new(
            world.clone(),
            VegetationConfig {
                grass_radius_m: 0.,
                flower_radius_m: 8.,
                tree_radius_m: 0.,
                max_triangles: 100_000,
                ..Default::default()
            },
        );
        // Four exact source flowers surrounding a stationary eye. Include all
        // placement tiles so this tests admission rather than worker timing.
        for s in 0..3 {
            for x in -3..=3 {
                for z in -3..=3 {
                    stream.tiles.insert(
                        Tile { species: s, x, z },
                        PlacedPlants::new(Vec::new(), 0, false),
                    );
                }
            }
        }
        for (i, (x, z)) in [(-64, -64), (-64, 64), (64, -64), (64, 64)]
            .into_iter()
            .enumerate()
        {
            let record = PlantRecord {
                species: Species::Edelweiss,
                variant: i as u8,
                seed: 41 + i as u64,
                root: Cell { x, y: 0, z },
                rotation: i as u8,
            };
            stream
                .tiles
                .get_mut(&Tile {
                    species: 1,
                    x: x.div_euclid(512),
                    z: z.div_euclid(512),
                })
                .unwrap()
                .records
                .push(record);
            let tx = x.div_euclid(128);
            let tz = z.div_euclid(128);
            let patch = PlantRecord {
                variant: u8::MAX,
                root: Cell {
                    x: tx * 128,
                    y: 0,
                    z: tz * 128,
                },
                seed: mix(world.seed() ^ mix(tx as u64) ^ (tz as u64).rotate_left(31) ^ 1),
                ..record
            };
            let cells = ground_cells(&[record], patch.root, &BTreeSet::new(), || false).unwrap();
            assert_eq!(cells.len(), vegetation::model_for(&record).voxels.len());
            for lod in [1, 2, 4, 8] {
                let mut mesh = mesh_ground_cells(
                    cells.iter().map(|(c, (m, rgb))| (*c, *m, *rgb)),
                    lod,
                    || false,
                );
                // Match the immutable worker publication contract exactly.
                mesh.vertices.shrink_to_fit();
                mesh.indices.shrink_to_fit();
                let mesh = Arc::new(mesh);
                let key = ground_key(&patch, lod, 0);
                stream.mesh_costs.insert(key, (mesh.indices.len() / 3, 0));
                stream.meshes.insert(key, (mesh, 0));
            }
        }
        (stream, world)
    }
    #[test]
    fn unaffordable_missing_far_baseline_does_not_freeze_near_refinement() {
        let (mut stream, world) = flower_surround();
        stream.config.flower_radius_m = 20.;
        stream.meshes.retain(|key, _| key.lod >= 4);
        for key in stream.meshes.keys().filter(|key| key.lod == 4) {
            stream.previous_lods.insert(tree_identity(*key), 4);
        }
        let far = PlantRecord {
            species: Species::Edelweiss,
            variant: 0,
            seed: 7123,
            root: Cell {
                x: 192,
                y: 0,
                z: 64,
            },
            rotation: 0,
        };
        stream
            .tiles
            .get_mut(&Tile {
                species: 1,
                x: 0,
                z: 0,
            })
            .unwrap()
            .records
            .push(far);
        let patch = PlantRecord {
            variant: u8::MAX,
            seed: mix(world.seed() ^ mix(1) ^ 1),
            root: Cell { x: 128, y: 0, z: 0 },
            ..far
        };
        stream
            .mesh_costs
            .insert(ground_key(&patch, 8, 0), (200_000, 0));
        let frame = stream.update_view(
            [0., 1.7, 0.],
            1080,
            1.,
            world.revision(),
            [0., 0., 1.],
            16. / 9.,
        );
        assert!(
            stream.pending_meshes.iter().any(|key| key.lod == 2),
            "near refinement must progress despite an impossible distant baseline; {:?}",
            frame.stats.ground_decisions
        );
        assert!(frame.batches.iter().any(|b| b.key.species == 1));
    }
    #[test]
    fn turning_toward_cached_tree_cannot_spend_retained_native_flower_reservations() {
        let (mut stream, world) = flower_surround();
        stream.config.tree_radius_m = 64.;
        let native: usize = stream
            .meshes
            .iter()
            .filter(|(k, _)| k.lod == 1)
            .map(|(_, (m, _))| m.indices.len() / 3)
            .sum();
        let tree = PlantRecord {
            species: Species::Rowan,
            variant: 0,
            seed: 98271,
            root: Cell {
                x: 0,
                y: 0,
                z: -512,
            },
            rotation: 0,
        };
        stream
            .tiles
            .get_mut(&Tile {
                species: 2,
                x: 0,
                z: -1,
            })
            .unwrap()
            .records
            .push(tree);
        // Weighted selector fixture: expensive cached fine tree and cheap cover.
        // Actual canonical flower meshes surround the stationary camera.
        for lod in [1, 2, 4, 8] {
            let cost = if lod == 8 { 12 } else { native / 2 };
            let key = MeshKey {
                species: 2,
                variant: 0,
                seed: tree.seed,
                tile: [0; 2],
                lod,
                edit_id: 0,
            };
            let mesh = Arc::new(VegetationMesh {
                woodland_volume: None,
                vertices: Vec::new(),
                indices: vec![0; cost * 3],
            });
            stream.mesh_costs.insert(key, (cost, 0));
            stream.meshes.insert(key, (mesh, 0));
        }
        stream.config.max_triangles = native + 20;
        let first = stream.update_view(
            [0., 1.7, 0.],
            1080,
            1.,
            world.revision(),
            [0., 0., 1.],
            16. / 9.,
        );
        assert_eq!(
            first
                .batches
                .iter()
                .filter(|b| b.key.species == 1 && b.key.lod == 1)
                .count(),
            4
        );
        for degree in (0..=360).step_by(15) {
            let angle = (degree as f64).to_radians();
            let frame = stream.update_view(
                [0., 1.7, 0.],
                1080,
                1.,
                world.revision(),
                [angle.sin(), 0., angle.cos()],
                16. / 9.,
            );
            assert_eq!(
                frame
                    .batches
                    .iter()
                    .filter(|b| b.key.species == 1 && b.key.lod == 1)
                    .count(),
                4,
                "turn {degree} must keep already affordable native flowers; decisions {:?}",
                frame.stats.ground_decisions
            );
        }
    }
    #[test]
    fn exact_flowers_keep_native_residency_through_full_in_place_rotation() {
        let (mut stream, world) = flower_surround();
        let first = stream.update_view(
            [0., 1.7, 0.],
            1080,
            1.,
            world.revision(),
            [0., 0., 1.],
            16. / 9.,
        );
        assert_eq!(first.batches.len(), 4);
        assert!(first.batches.iter().all(|b| b.key.lod == 1));
        for degree in (0..360).step_by(5) {
            let yaw = (degree as f64).to_radians();
            let frame = stream.update_view(
                [0., 1.7, 0.],
                1080,
                1.,
                world.revision(),
                [yaw.sin(), 0., yaw.cos()],
                16. / 9.,
            );
            assert_eq!(frame.batches.len(), 4, "heading {degree}");
            for (a, b) in first.batches.iter().zip(&frame.batches) {
                assert_eq!(a.key, b.key, "heading {degree}");
                assert!(Arc::ptr_eq(&a.mesh, &b.mesh));
            }
            assert_eq!(frame.stats.rejected_by_species[1], 0);
            assert_eq!(frame.stats.selected_mesh_evictions, 0);
        }
    }
    #[test]
    fn configured_near_tree_color_residency_survives_a_full_turn() {
        let (mut stream, world) = flower_surround();
        stream.config.tree_radius_m = 40.;
        let tree = PlantRecord {
            species: Species::Rowan,
            variant: 0,
            seed: 941,
            root: Cell {
                x: 0,
                y: 0,
                z: -384,
            },
            rotation: 0,
        };
        stream
            .tiles
            .get_mut(&Tile {
                species: 2,
                x: 0,
                z: -1,
            })
            .unwrap()
            .records
            .push(tree);
        for lod in [1, 2, 4, 8] {
            let key = MeshKey {
                species: 2,
                variant: 0,
                seed: tree.seed,
                tile: [0; 2],
                lod,
                edit_id: 0,
            };
            let mesh = Arc::new(VegetationMesh {
                woodland_volume: None,
                vertices: Vec::new(),
                indices: vec![0; 36],
            });
            stream.mesh_costs.insert(key, (12, 0));
            stream.meshes.insert(key, (mesh, 0));
        }
        // Zero retains the frozen view-dependent tree admission profile.
        let old = stream.update_view(
            [0., 1.7, 0.],
            1080,
            1.,
            world.revision(),
            [0., 0., 1.],
            16. / 9.,
        );
        assert!(old.batches.iter().all(|b| b.key.species != 2));
        stream.configure_resources(160 * 1024 * 1024, 256 * 1024 * 1024, 100_000, 32.);
        for degree in (0..360).step_by(10) {
            let yaw = (degree as f64).to_radians();
            let frame = stream.update_view(
                [0., 1.7, 0.],
                1080,
                1.,
                world.revision(),
                [yaw.sin(), 0., yaw.cos()],
                16. / 9.,
            );
            assert!(
                frame
                    .batches
                    .iter()
                    .any(|b| b.key.species == 2 && b.key.seed == tree.seed && b.key.lod == 1),
                "heading {degree}"
            );
        }
    }
    #[test]
    fn high_altitude_camera_does_not_request_native_ground_below_its_xz_position() {
        let (mut stream, world) = flower_surround();
        // Preserve real canonical placement but remove every display mesh, so
        // any false near demand would submit expensive ground generation.
        stream.meshes.clear();
        stream.mesh_costs.clear();
        let frame = stream.update_view(
            [0., 500., 0.],
            1080,
            1.,
            world.revision(),
            [0., -1., 0.],
            16. / 9.,
        );
        assert_eq!(frame.stats.demanded_by_species[0], 0);
        assert_eq!(frame.stats.demanded_by_species[1], 0);
        assert_eq!(frame.stats.missing_meshes, 0);
        assert!(stream.pending_meshes.is_empty());
        assert!(frame.batches.is_empty());
        // XZ-aligned source coverage stays warm, and descending immediately
        // restores normal native-ground demand from those same source records.
        let grounded = stream.update_view(
            [0., 1.7, 0.],
            1080,
            1.,
            world.revision(),
            [0., 0., 1.],
            16. / 9.,
        );
        assert_eq!(grounded.stats.demanded_by_species[1], 4);
        assert!(grounded.stats.missing_meshes > 0);
    }
    #[test]
    fn cpu_cache_admission_settles_without_selected_flower_eviction_or_regeneration() {
        let (mut stream, world) = flower_surround();
        let native_bytes: usize = stream
            .meshes
            .iter()
            .filter(|(key, _)| key.lod == 1)
            .map(|(_, (mesh, _))| mesh_bytes(mesh))
            .sum();
        let baseline_bytes: usize = stream
            .meshes
            .iter()
            .filter(|(key, _)| key.lod == 8)
            .map(|(_, (mesh, _))| mesh_bytes(mesh))
            .sum();
        let cpu_budget = (native_bytes / 2).max(baseline_bytes);
        assert!(
            cpu_budget < native_bytes,
            "fixture must exert actual native-mesh pressure"
        );
        stream.configure_resources(cpu_budget, 256 * 1024 * 1024, 1_000_000, 8.);
        let mut selected = None;
        for tick in 0..80 {
            // Alternate headings to exercise the live selector rather than only
            // its settled-frame shortcut. Source geometry stays in all headings.
            let angle = (tick as f64 * 17.).to_radians();
            let frame = stream.update_view(
                [0., 1.7, 0.],
                1080,
                1.,
                world.revision(),
                [angle.sin(), 0., angle.cos()],
                16. / 9.,
            );
            assert_eq!(
                frame.batches.len(),
                4,
                "CPU admission preserves cheap flower cover"
            );
            assert!(frame.stats.selected_cpu_geometry_bytes <= cpu_budget);
            assert!(frame.stats.total_cpu_geometry_bytes <= cpu_budget);
            assert_eq!(frame.stats.selected_mesh_evictions, 0);
            assert_eq!(
                frame.stats.pending_jobs, 0,
                "unaffordable known refinement must not be resubmitted"
            );
            let keys: Vec<_> = frame.batches.iter().map(|batch| batch.key).collect();
            if let Some(previous) = &selected {
                assert_eq!(previous, &keys);
            }
            selected = Some(keys);
        }
        assert!(stream.pending_meshes.is_empty());
        assert_eq!(
            stream.job_counters.snapshot(stream.workers.len()).started[2],
            0
        );
    }
    #[test]
    fn flower_capacity_keeps_cheap_coverage_before_native_refinement() {
        let (mut stream, world) = flower_surround();
        let baseline: usize = stream
            .meshes
            .iter()
            .filter(|(k, _)| k.lod == 8)
            .map(|(_, (m, _))| m.indices.len() / 3)
            .sum();
        stream.config.max_triangles = baseline;
        for degree in (0..360).step_by(30) {
            let yaw = (degree as f64).to_radians();
            let frame = stream.update_view(
                [0., 1.7, 0.],
                1080,
                1.,
                world.revision(),
                [yaw.sin(), 0., yaw.cos()],
                16. / 9.,
            );
            assert_eq!(
                frame.batches.len(),
                4,
                "cheap source coverage survives capacity pressure"
            );
            assert!(frame.stats.triangles <= baseline);
            assert_eq!(frame.stats.rejected_by_species[1], 0);
        }
    }
}
