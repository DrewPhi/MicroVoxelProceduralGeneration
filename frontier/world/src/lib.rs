//! Greenfield canonical native-cell world. A bounded integer fixture and a
//! CPU-f64 procedural heightfield share material, edit and reference-ray semantics.
//! These are test sources, not the production geology or persistence system.
use std::{
    collections::BTreeMap,
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc, Mutex,
    },
};

pub mod affine_bounds;
mod alpine;
mod karst;
pub mod discrete_water;
pub mod construction;
pub mod dam;
pub mod edit;
mod excavation;
mod cut_mask;
pub use cut_mask::CutMask;
mod edit_index;
pub use edit_index::EditQueryStats;
pub mod fluid;
mod grid;
pub use grid::{
    configure_voxel_grid, voxel_grid, voxel_grid_args, voxel_size, InvalidVoxelSize, VoxelGrid,
    VOXEL_SIZE,
};
pub mod moving_water;
pub mod native_lattice;
pub mod module_flora;
pub mod tree_felling;
mod structural_support;
pub mod mechanics;
pub use structural_support::{BeamAxis, BeamLoad, BeamStress, FailureMode, SupportCache, TerrainPiece};
mod terrain_edits;
mod stone_cuts;
pub mod physical_fluid;
pub mod procedural_water;
pub mod rock_formation;
#[cfg(test)]
mod seeded_bounds_tests;
pub mod summary;
pub mod terrain;
pub mod vegetation;
pub mod visual_source;
pub mod volume_summary;
pub mod volume;
pub mod volume_fbm;
pub mod highlands;
pub mod highlands_water;
pub mod highlands_caves;
pub use terrain::{
    DirtRunway, FbmError, FbmParams, FbmRecipe, FbmTerrain, ALPINE_APPEARANCE_VERSION,
    ALPINE_FBM_SOURCE_VERSION, FBM_SOURCE_VERSION, REGIONAL_APPEARANCE_VERSION,
    REGIONAL_FBM_SOURCE_VERSION,
};

pub const SOURCE_VERSION: u32 = 1;
pub const CAVE_CENTER_M: [f64; 3] = [-3.0, 3.0, 2.0];
pub const CAVE_RADIUS_M: f64 = 1.5;
pub const BRIDGE_MIN_M: [f64; 3] = [2.0, 4.0, -2.0];
pub const BRIDGE_MAX_M: [f64; 3] = [7.0, 4.25, -1.0];

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Ord, PartialOrd, Hash)]
pub struct Cell {
    pub x: i64,
    pub y: i64,
    pub z: i64,
}
impl Cell {
    /// Half-open cells: -0.001 m belongs to cell -1. Panics for nonfinite or
    /// unaddressable coordinates; raycast handles these inputs by returning None.
    pub fn from_meters(p: [f64; 3]) -> Self {
        checked_cell(p).expect("position must be finite and within the i64 cell lattice")
    }
    pub fn center_m(self) -> [f64; 3] {
        [self.x, self.y, self.z].map(|v| (v as f64 + 0.5) * voxel_size())
    }
}
fn checked_cell(p: [f64; 3]) -> Option<Cell> {
    voxel_grid().checked_cell(p)
}

/// Subtract integer cell origins before converting to f32 for a GPU/local scene.
/// Keep origins within 2^53 cells when roundtripping through world-meter f64.
#[derive(Clone, Copy, Debug)]
pub struct LocalOrigin(pub Cell);
impl LocalOrigin {
    pub fn center_relative_m(self, cell: Cell) -> [f32; 3] {
        let delta = [
            cell.x as i128 - self.0.x as i128,
            cell.y as i128 - self.0.y as i128,
            cell.z as i128 - self.0.z as i128,
        ];
        delta.map(|d| ((d as f64 + 0.5) * voxel_size()) as f32)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub enum Material {
    Air,
    Grass,
    Soil,
    Stone,
    Wood,
    Leaf,
    Flower,
    Water,
    Sand,
    Snow,
    Ice,
}
impl Material {
    pub const ALL: [Self; 11] = [
        Self::Air, Self::Grass, Self::Soil, Self::Stone, Self::Wood, Self::Leaf,
        Self::Flower, Self::Water, Self::Sand, Self::Snow, Self::Ice,
    ];
    pub fn is_blocking(self) -> bool {
        !matches!(self, Self::Air | Self::Leaf | Self::Flower | Self::Water)
    }
    pub fn color(self) -> [f32; 3] {
        match self {
            Self::Air => [0.0, 0.0, 0.0],
            Self::Grass => [0.18, 0.34, 0.10],
            Self::Soil => [0.32, 0.22, 0.13],
            Self::Stone => [0.35, 0.37, 0.39],
            Self::Wood => [0.41, 0.25, 0.13],
            Self::Leaf => [0.40, 0.53, 0.25],
            Self::Flower => [0.93, 0.92, 0.84],
            Self::Water => [0.035, 0.19, 0.29],
            Self::Sand => [0.62, 0.52, 0.32],
            Self::Snow => [0.88, 0.92, 0.96],
            Self::Ice => [0.36, 0.63, 0.75],
        }
    }
}

// Disposable lineage metadata: snapshots retain only a token, never a chain of
// parent snapshots. Eviction affects query cost, never authoritative edits.
const CHANGE_JOURNAL_CELLS: usize = 4096;
const CHANGE_JOURNAL_RECORDS: usize = 256;
// Retain at most one large edit (1.5 MiB). Ordinary collision and support
// caches still see the small journal's normal miss above 4096 candidates.
const DENSE_CHANGE_CELLS: usize = 65536;
#[derive(Debug, Default)]
struct ChangeJournal {
    next: u64,
    cells: usize,
    records: BTreeMap<u64, (u64, Vec<Cell>)>,
    dense: Option<(u64, u64, Arc<[Cell]>)>,
    // A point upsert cannot delete a key. A single sorted range in the
    // current map therefore covers every write, regardless of batch size.
    terrain: Option<TerrainWrites>,
}

#[derive(Debug, Clone, Copy)]
struct TerrainWrites {
    parent: u64,
    child: u64,
    first: Cell,
    last: Cell,
    count: usize,
}
impl ChangeJournal {
    fn record(&mut self, parent: u64, cells: std::borrow::Cow<'_, [Cell]>) -> u64 {
        self.next = self.next.checked_add(1).expect("change token exhausted");
        let token = self.next;
        if cells.len() <= CHANGE_JOURNAL_CELLS {
            while self.records.len() >= CHANGE_JOURNAL_RECORDS
                || self.cells + cells.len() > CHANGE_JOURNAL_CELLS
            {
                let (_, (_, old)) = self.records.pop_first().unwrap();
                self.cells -= old.len();
            }
            self.cells += cells.len();
            self.records.insert(token, (parent, cells.into_owned()));
        } else if cells.len() <= DENSE_CHANGE_CELLS {
            self.dense = Some((parent, token, cells.into_owned().into()));
        }
        token
    }
    fn candidates(&self, a: u64, b: u64) -> Option<Vec<Cell>> {
        self.bounded_candidates(a, b, usize::MAX)
    }

    fn bounded_candidates(&self, mut a: u64, mut b: u64, limit: usize) -> Option<Vec<Cell>> {
        let mut cells = Vec::new();
        // Tokens strictly increase across every branch, so walking the newer
        // side reaches the common ancestor without scanning unrelated records.
        while a != b {
            let newer = if a > b { &mut a } else { &mut b };
            let (parent, delta) = self.records.get(newer)?;
            if delta.len() > limit - cells.len() {
                return None;
            }
            cells.extend_from_slice(delta);
            *newer = *parent;
        }
        cells.sort_unstable();
        cells.dedup();
        Some(cells)
    }
}

type Anchors = std::collections::BTreeSet<(i64, i64, i64)>;

/// Lightweight cursor for consumers that can conservatively refresh on a
/// journal miss. Keeping this cursor does not force copy-on-write on edits.
#[derive(Clone, Debug)]
pub struct EditCursor {
    anchors: Option<std::sync::Weak<Anchors>>,
    cavities: std::sync::Weak<Vec<terrain_edits::Cavity>>,
    highlands_flora: Option<std::sync::Weak<dyn highlands::HighlandsFlora>>,
    vegetation: Option<std::sync::Weak<vegetation::TileCache>>,
    formation: std::sync::Weak<[rock_formation::RockFormation]>,
    module_flora: bool,
    topology: Option<i64>,
    journal: std::sync::Weak<Mutex<ChangeJournal>>,
    masks: std::sync::Weak<tree_felling::TreeMasks>,
    token: u64,
}

pub struct SolidSnapshot(EditCursor, std::sync::Weak<terrain_edits::TerrainEdits>);

/// Clones share an immutable edit map; the next mutation uses copy-on-write.
/// Revision changes only for effective material changes and is unique among
/// divergent clones of this source lineage. Independently constructed worlds
/// need a separate runtime identity in cache keys. No save journal yet.
#[derive(Clone, Debug)]
pub struct World {
    // An empty source has no implicit ground. Only occupied anchor locations
    // transmit support to the fixed frame, keyed in column-major order.
    anchors: Option<Arc<Anchors>>,
    highlands_flora: Option<Arc<dyn highlands::HighlandsFlora>>,
    /// World-space source, spill lip and receiving pool of a supplied channel.
    pub highlands_watershed: Option<Arc<highlands_water::Watershed>>,
    pub highlands_spring: Option<[Cell;3]>,
    seed: u64,
    terrain: Option<FbmTerrain>,
    vegetation: Option<Arc<vegetation::TileCache>>,
    module_flora: bool,
    tree_masks: Arc<tree_felling::TreeMasks>,
    topology_base: Option<i64>,
    rock_formations: Arc<[rock_formation::RockFormation]>,
    edits: Arc<terrain_edits::TerrainEdits>,
    fluid: Arc<BTreeMap<Cell, bool>>,
    revision: u64,
    change_token: u64,
    changes: Arc<Mutex<ChangeJournal>>,
    edit_index: Arc<Mutex<edit_index::EditIndex>>,
    counter: Arc<AtomicU64>,
}

/// Terrain-only column snapshot borrowing its world; excludes vegetation.
/// Reuses the canonical source
/// height for many native y queries; material overrides and fixture volumes still
/// apply. Useful for bounded native reference extraction, not a display LOD.
pub struct WorldColumn<'a> {
    world: &'a World,
    x: i64,
    z: i64,
    height: i64,
    terrain_column: Option<terrain::TerrainColumn>,
    natural_span: std::sync::OnceLock<Option<(std::ops::Range<i64>, Material)>>,
}
impl WorldColumn<'_> {
    /// Top envelope only. Volumetric point queries do not require a vertical scan.
    pub fn terrain_column(&self) -> Option<terrain::TerrainColumn> {
        self.terrain_column.or_else(|| {
            self.world.fbm_terrain().filter(|t| t.is_highlands()).map(|t| t.column_cells(self.x, self.z))
        })
    }

    pub fn height_cells(&self) -> i64 {
        self.terrain_column().map_or(self.height, |column| column.visible_top)
    }
    pub fn ground_height_cells(&self) -> i64 {
        self.terrain_column()
            .map_or(self.height, |column| column.ground_top)
    }
    pub fn height_m(&self) -> f64 {
        self.height_cells() as f64 * voxel_size()
    }
    pub fn ground_height_m(&self) -> f64 {
        self.ground_height_cells() as f64 * voxel_size()
    }
    /// Edited terrain before live fluid; excludes separately owned vegetation.
    pub fn material_without_fluid(&self, y: i64) -> Material {
        let c = Cell {
            x: self.x,
            y,
            z: self.z,
        };
        self.world.edits.get(&c).copied().unwrap_or_else(|| {
            self.world.source_with_span(c, self.height, self.terrain_column, || {
                self.natural_span
                    .get_or_init(|| self.world.natural_span(c.x, c.z))
                    .clone()
            })
        })
    }
    /// First dry cell above a wet native terrain cell. A cave, a rock shelf
    /// or a single dry fluid override can divide one column into several runs.
    pub fn water_top(&self, wet: i64) -> Option<i64> {
        if self.material(wet) != Material::Water { return None; }
        // Shallow ocean queries usually hit air in a few probes. For a
        // deep dive, use the exact run boundaries including buried roofs.
        let deep = self.world.is_highlands() && wet < -256;
        let envelope = if deep { self.terrain_column() } else { self.terrain_column };
        if let Some(base) = envelope.filter(|_| {
            self.world.topology_base.is_none() && self.world.rock_formations.is_empty()
        }) {
            let mut top = i64::MAX;
            let mut boundary = |y: i64| {
                if y > wet && y < top && self.material(y) != Material::Water { top = y; }
            };
            boundary(base.ground_top);
            boundary(base.visible_top);
            if deep {
                boundary(0);
                let mut edges = Vec::new();
                highlands::extend_edges(self.world.seed, self.x, self.z, &mut edges);
                for y in edges {
                    boundary(y as i64);
                }
            }
            if let Some((range,_)) = self.natural_span.get_or_init(|| self.world.natural_span(self.x,self.z)) {
                boundary(range.start);
                boundary(range.end);
            }
            if !self.world.edits.is_empty() || !self.world.fluid.is_empty() {
                for cell in self.world.edit_boundaries_in_columns(
                    [self.x,self.z], [self.x.saturating_add(1),self.z.saturating_add(1)],
                ) {
                    boundary(cell.y);
                    boundary(cell.y.saturating_add(1));
                }
            }
            return (top != i64::MAX).then_some(top);
        }
        let mut y = wet;
        loop {
            y = y.checked_add(1)?;
            if self.material(y) != Material::Water { return Some(y); }
        }
    }

    /// Terrain plus the module flora ground band. Woody models are queried separately.
    pub fn terrain_and_ground_cover(&self, y: i64) -> Material {
        let base = self.material_without_fluid(y);
        let c = Cell { x: self.x, y, z: self.z };
        if base != Material::Air || !self.world.module_flora_enabled() || self.world.edits.contains_key(&c) {
            return base;
        }
        self.terrain_column
            .zip(self.world.fbm_terrain())
            .and_then(|(column, terrain)| self.world.rooted_grass(c, terrain, column))
            .unwrap_or(base)
    }

    pub fn material(&self, y: i64) -> Material {
        let c = Cell {
            x: self.x,
            y,
            z: self.z,
        };
        self.world.compose_fluid(c, self.material_without_fluid(y))
    }
    pub fn terrain_and_fluid(&self, y: i64) -> Material {
        self.world.compose_fluid(
            Cell { x: self.x, y, z: self.z },
            self.terrain_and_ground_cover(y),
        )
    }
    /// Canonical edited terrain plus vegetation before fluid composition.
    pub fn canonical_material_without_fluid(&self, y: i64) -> Material {
        let c = Cell {
            x: self.x,
            y,
            z: self.z,
        };
        let base = self.material_without_fluid(y);
        if (base == Material::Air || (base == Material::Water && self.world.highlands_flora.is_some()))
            && !self.world.edits.contains_key(&c)
        {
            self.world.vegetation_voxel(c).map_or(base, |v| v.material)
        } else {
            base
        }
    }
    fn canonical_material(&self, y: i64) -> Material {
        self.world.compose_fluid(
            Cell {
                x: self.x,
                y,
                z: self.z,
            },
            self.canonical_material_without_fluid(y),
        )
    }
}
impl World {
    pub fn new(seed: u64) -> Self {
        Self {
            seed,
            terrain: None,
            anchors: None,
            vegetation: None,
            highlands_flora: None,
            highlands_watershed: None,
            highlands_spring: None,
            module_flora: false,
            tree_masks: Arc::default(),
            topology_base: None,
            rock_formations: Arc::default(),
            edits: Arc::default(),
            fluid: Arc::default(),
            revision: 0,
            change_token: 0,
            changes: Arc::default(),
            edit_index: Arc::default(),
            counter: Arc::new(AtomicU64::new(0)),
        }
    }
    /// Infinite air, without fixture geometry, flora, ocean or a hidden floor.
    /// The height helpers return the coordinate datum. For occupancy use
    /// material() or Volume, including below the datum.
    pub fn empty(seed: u64) -> Self {
        Self { anchors: Some(Arc::default()), ..Self::new(seed) }
    }

    pub fn is_empty_source(&self) -> bool {
        self.anchors.is_some()
    }

    /// Pin occupied cells at fixed sites in an authored world. Excavating a
    /// site breaks that connection until a solid occupies it again.
    pub fn with_anchors(mut self, cells: impl IntoIterator<Item = Cell>) -> Result<Self, &'static str> {
        let anchors = self.anchors.as_mut().ok_or("anchors require an empty source")?;
        Arc::make_mut(anchors).extend(cells.into_iter().map(|c| (c.x, c.z, c.y)));
        Ok(self)
    }

    pub fn has_cell_override(&self, c: Cell) -> bool {
        self.edits.contains_key(&c) || self.fluid.contains_key(&c)
    }

    pub fn with_highlands_flora(mut self, flora: Arc<dyn highlands::HighlandsFlora>) -> Self {
        if self.is_highlands() {
            self.highlands_flora = Some(flora);
        }
        self
    }

    /// Native Highlands foliage is supplied separately from the legacy
    /// vegetation toggle. A bare field with the same seed has no crowns.
    pub fn has_highlands_flora(&self) -> bool {
        self.highlands_flora.is_some()
    }

    /// Fully volumetric terrain, with the field's sea plane at game y = 0.
    /// For playable worlds with native vegetation use `frontier_habitat::world`
    /// or `frontier_habitat::airfield`.
    pub fn highlands(seed: u64) -> Self {
        let params = FbmParams { recipe: FbmRecipe::Highlands, ..Default::default() };
        Self::from_fbm_terrain(FbmTerrain::new(seed, params).unwrap().with_native_detail())
    }
    pub fn is_highlands(&self) -> bool {
        self.terrain.as_ref().is_some_and(FbmTerrain::is_highlands)
    }

    /// Procedural heightfield source. No fixture cave or bridge is added.
    pub fn fbm(seed: u64, params: FbmParams) -> Result<Self, FbmError> {
        Ok(Self::from_fbm_terrain(FbmTerrain::new(seed, params)?))
    }

    /// Construct the world from an immutable source, including any authored grade.
    pub fn from_fbm_terrain(terrain: FbmTerrain) -> Self {
        let seed = terrain.seed();
        Self {
            terrain: Some(terrain),
            ..Self::new(seed)
        }
    }
    /// Bounded ownership smoke fixture on the same FBM landscape. The source
    /// height remains the unedited page generator; this explicit volume owns
    /// x/z=[-8,8)m at every display distance.
    pub fn fbm_topology(seed: u64, params: FbmParams) -> Result<Self, FbmError> {
        let mut world = Self::fbm(seed, params)?;
        world.topology_base = Some(world.height_cells(-48, 0));
        Ok(world)
    }
    pub fn with_formation_site(mut self, site: [f64; 2]) -> Self {
        if let Some(terrain) = self.fbm_terrain().filter(|t| !t.is_highlands()) {
            self.rock_formations = Arc::from(rock_formation::RockFormation::site(terrain, site));
        }
        self
    }

    /// Snapshot for consumers with a separate, exact formation surface owner.
    /// Canonical collision and edits still use the full world.
    pub fn terrain_render_snapshot(&self) -> Self {
        Self {
            rock_formations: Arc::default(),
            ..self.clone()
        }
    }

    pub fn rock_formations(&self) -> &[rock_formation::RockFormation] {
        &self.rock_formations
    }

    pub fn formations_intersect_columns(&self, min: [i64; 2], max: [i64; 2]) -> bool {
        self.is_highlands() || self.terrain.as_ref().is_some_and(|t| t.karst_enabled())
            || self.raised_formations_intersect_columns(min, max)
    }

    /// Subtractive galleries cannot raise the conservative collision roof.
    pub fn raised_formations_intersect_columns(&self, min: [i64; 2], max: [i64; 2]) -> bool {
        self.rock_formations.iter().any(|f| f.intersects_columns(min, max))
            || self.terrain.as_ref().is_some_and(|t| !t.natural_rocks_in_columns(min, max).is_empty())
    }

    pub fn topology_base_cells(&self) -> Option<i64> {
        self.topology_base
    }
    pub fn volume_owned(&self, c: Cell) -> bool {
        self.topology_base.is_some() && (-128..128).contains(&c.x) && (-128..128).contains(&c.z)
    }
    /// Effective edit bounds are exposed for bounded exact extraction, never for LOD.
    pub fn edit_cells(&self) -> impl Iterator<Item = Cell> + '_ {
        self.edits.keys().chain(self.fluid.keys()).copied()
    }
    /// Cavities and fluid overrides never introduce a new solid.
    pub fn has_blocking_overrides(&self) -> bool {
        self.edits.has_blockers()
    }
    /// Allocation-free conservative query over a half-open native box.
    /// An inconclusive bounded scan leaves exact collision work enabled.
    pub fn may_have_blocking_overrides(&self, min: Cell, max: Cell) -> bool {
        min.x < max.x && min.y < max.y && min.z < max.z
            && self.edits.may_touch_blocker(
                min, Cell { x: max.x - 1, y: max.y - 1, z: max.z - 1 },
            )
    }
    /// Point-owned solids in a half-open native volume. Keep canonical
    /// cell order for deterministic equal-time contact resolution.
    pub fn blocking_overrides_in_bounds(&self, min: Cell, max: Cell) -> Vec<(Cell, Material)> {
        if !self.may_have_blocking_overrides(min, max) {
            return Vec::new();
        }
        self.indexed_edit_cells(
            [min.x, min.y, min.z].map(i128::from),
            [max.x, max.y, max.z].map(i128::from),
            false,
        ).0.into_iter().filter_map(|c| {
            let &m = self.edits.point(&c)?;
            m.is_blocking().then_some((c, m))
        }).collect()
    }
    /// Exact sorted unique override addresses inside half-open native bounds.
    /// The shared lineage index is disposable; candidates are checked against
    /// this snapshot's canonical maps. On index exhaustion the ordered maps
    /// still exclude all addresses outside the requested coordinate interval.
    pub fn edit_cells_in_bounds(&self, min: Cell, max: Cell) -> Vec<Cell> {
        self.edit_cells_in_bounds_with_stats(min, max).0
    }
    pub fn edit_cells_in_bounds_with_stats(
        &self,
        min: Cell,
        max: Cell,
    ) -> (Vec<Cell>, EditQueryStats) {
        let (mut cells, stats) = self.indexed_edit_cells(
            [min.x, min.y, min.z].map(i128::from),
            [max.x, max.y, max.z].map(i128::from),
            true,
        );
        self.expand_cavities(&mut cells, min, max);
        (cells, stats)
    }
    /// Metre-column consumers need every height, including the i64::MAX cell.
    /// X/Z bounds remain half open; no unrepresentable MAX+1 native Cell is needed.
    pub fn edit_cells_in_columns(&self, min: [i64; 2], max: [i64; 2]) -> Vec<Cell> {
        let mut cells = self.edit_boundaries_in_columns(min, max);
        self.expand_cavities(&mut cells, Cell{x:min[0],y:i64::MIN,z:min[1]}, Cell{x:max[0],y:i64::MAX,z:max[1]});
        cells
    }

    /// True only for a point-owned air edit with no competing volume owner.
    /// Renderer clients must separately prove the generated terrain, rocks
    /// and ground cover at this coordinate are empty. Tree masks still apply.
    pub fn isolated_air_override(&self, cell: Cell) -> bool {
        self.topology_base.is_none()
            && self.rock_formations.is_empty()
            && self.edits.point(&cell) == Some(&Material::Air)
            && !self.fluid.contains_key(&cell)
            && !self.edits.overlaps_void(cell.x, cell.z, cell.y, cell.y)
    }

    /// All point writes and both ends of every compact air interval. Consumers
    /// must resample the canonical material between adjacent vertical edges.
    pub fn edit_boundaries_in_columns(&self, min: [i64; 2], max: [i64; 2]) -> Vec<Cell> {
        self.indexed_edit_cells(
            [min[0] as i128, i64::MIN as i128, min[1] as i128],
            [max[0] as i128, i64::MAX as i128 + 1, max[1] as i128],
            true,
        )
        .0
    }
    fn indexed_edit_cells(&self, min: [i128; 3], max: [i128; 3], include_fluid: bool) -> (Vec<Cell>, EditQueryStats) {
        let (candidates, mut stats) = self.edit_index.lock().unwrap().query(min, max, |c| {
            self.edits.contains_key(&c) || (include_fluid && self.fluid.contains_key(&c))
        });
        let mut cells = if let Some(candidates) = candidates {
            candidates
        } else {
            let cell_at = |p: [i128; 3]| {
                let [x, y, z] = p.map(|v| v.clamp(i128::from(i64::MIN), i128::from(i64::MAX)) as i64);
                Cell { x, y, z }
            };
            let first = cell_at(min);
            let last = cell_at(max.map(|n| n - 1));
            let fluid = include_fluid.then(|| self.fluid.range(first..=last));
            self.edits.keys_between(first, last)
                .chain(fluid.into_iter().flatten().map(|(cell, _)| cell))
                .copied()
                .filter(|c| {
                    stats.full_scan_cells += 1;
                    [c.x, c.y, c.z]
                        .into_iter()
                        .enumerate()
                        .all(|(a, v)| v as i128 >= min[a] && (v as i128) < max[a])
                })
                .collect::<Vec<_>>()
        };
        cells.sort_unstable();
        cells.dedup();
        (cells, stats)
    }
    /// True only for snapshots of one immutable source lineage. Reconstructed
    /// worlds conservatively require source-wide invalidation, even if their
    /// edit revision numbers happen to match. Vegetation toggles/replacements
    /// are source changes; material edits preserve these identities.
    pub fn shares_source_lineage(&self, other: &Self) -> bool {
        self.shares_terrain_source_lineage(other)
            && (!self.vegetation_enabled() || Arc::ptr_eq(&self.tree_masks, &other.tree_masks))
    }

    /// Terrain and ground-cover caches exclude the independently owned woody models.
    pub fn shares_terrain_source_lineage(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.counter, &other.counter)
            && match (&self.anchors, &other.anchors) {
                (Some(a), Some(b)) => Arc::ptr_eq(a, b),
                (None, None) => true,
                _ => false,
            }
            && match (&self.highlands_flora, &other.highlands_flora) {
                (Some(a), Some(b)) => Arc::ptr_eq(a, b),
                (None, None) => true,
                _ => false,
            }
            && self.module_flora == other.module_flora
            && self.topology_base == other.topology_base
            && (Arc::ptr_eq(&self.rock_formations, &other.rock_formations)
                || (self.rock_formations.is_empty() && other.rock_formations.is_empty()))
            && match (&self.vegetation, &other.vegetation) {
                (None, None) => true,
                (Some(a), Some(b)) => Arc::ptr_eq(a, b),
                _ => false,
            }
    }
    /// Equal when both snapshots own precisely the same solid edit map.
    pub fn shares_terrain_edits(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.edits, &other.edits)
    }

    /// Stored terrain or fluid overrides that differ between two snapshots.
    /// The bounded journal handles recent changes, including reverts. An
    /// evicted journal entry falls back to the complete override maps.
    pub fn changed_override_cells(&self, other: &Self) -> Vec<Cell> {
        if Arc::ptr_eq(&self.edits, &other.edits) && Arc::ptr_eq(&self.fluid, &other.fluid) {
            return Vec::new();
        }
        self.override_differences(other, true)
    }

    pub fn edit_cursor(&self) -> EditCursor {
        EditCursor {
            anchors: self.anchors.as_ref().map(Arc::downgrade),
            cavities: Arc::downgrade(&self.edits.cavities),
            vegetation: self.vegetation.as_ref().map(Arc::downgrade),
            highlands_flora: self.highlands_flora.as_ref().map(Arc::downgrade),
            formation: Arc::downgrade(&self.rock_formations),
            module_flora: self.module_flora,
            topology: self.topology_base,
            journal: Arc::downgrade(&self.changes),
            masks: Arc::downgrade(&self.tree_masks),
            token: self.change_token,
        }
    }

    /// A non-owning identity for caches derived from solid edits only.
    /// Weak references cannot match a newly allocated map at a recycled address.
    pub fn solid_snapshot(&self) -> SolidSnapshot {
        SolidSnapshot(self.edit_cursor(), Arc::downgrade(&self.edits))
    }

    pub fn matches_solid_snapshot(&self, cursor: &SolidSnapshot) -> bool {
        cursor.1.ptr_eq(&Arc::downgrade(&self.edits)) && self.matches_edit_source(&cursor.0)
    }

    pub fn matches_edit_source(&self, cursor: &EditCursor) -> bool {
        cursor.cavities.ptr_eq(&Arc::downgrade(&self.edits.cavities))
            && cursor.journal.ptr_eq(&Arc::downgrade(&self.changes))
            && cursor.masks.ptr_eq(&Arc::downgrade(&self.tree_masks))
            && cursor.formation.ptr_eq(&Arc::downgrade(&self.rock_formations))
            && match (&cursor.anchors, &self.anchors) {
                (Some(a), Some(b)) => a.ptr_eq(&Arc::downgrade(b)),
                (None, None) => true,
                _ => false,
            }
            && match (&cursor.highlands_flora, &self.highlands_flora) {
                (Some(a), Some(b)) => a.ptr_eq(&Arc::downgrade(b)),
                (None, None) => true,
                _ => false,
            }
            && cursor.module_flora == self.module_flora
            && cursor.topology == self.topology_base
            && match (&cursor.vegetation, &self.vegetation) {
                (Some(a), Some(b)) => a.ptr_eq(&Arc::downgrade(b)),
                (None, None) => true,
                _ => false,
            }
    }

    /// May include reverted and fluid changes. None requires a full refresh.
    pub fn edit_candidates(&self, cursor: &EditCursor) -> Option<Vec<Cell>> {
        if !self.matches_edit_source(cursor) {
            return None;
        }
        self.changes.lock().unwrap().candidates(self.change_token, cursor.token)
    }

    /// A single large batch between two exact snapshots of the same source.
    /// This shortcut never spans a skipped revision, rollback or branch.
    pub fn dense_edit_candidates(&self, cursor: &EditCursor) -> Option<Arc<[Cell]>> {
        if !self.matches_edit_source(cursor) {
            return None;
        }
        let journal = self.changes.lock().unwrap();
        let (parent, child, cells) = journal.dense.as_ref()?;
        (*parent == cursor.token && *child == self.change_token).then(|| Arc::clone(cells))
    }

    /// Sorted point overrides covering one large terrain write, paired with
    /// any current fluid overrides. May include unchanged points between
    /// writes. A rollback, skipped revision, fluid change or sparse interval
    /// requires an ordinary journal lookup or a full refresh.
    pub fn terrain_write_span(
        &self,
        cursor: &EditCursor,
    ) -> Option<impl Iterator<Item = (Cell, Material, Option<bool>)> + '_> {
        if !self.matches_edit_source(cursor) {
            return None;
        }
        let writes = self.changes.lock().unwrap().terrain?;
        if writes.parent != cursor.token || writes.child != self.change_token {
            return None;
        }
        let entries = self.edits.bounded_span(writes.first, writes.last, writes.count)?;
        Some(entries.map(move |&(c, m)| (c, m, self.fluid.get(&c).copied())))
    }

    pub fn changed_terrain_overrides(&self, other: &Self) -> Vec<Cell> {
        if self.shares_terrain_edits(other) {
            return Vec::new();
        }
        self.override_differences(other, false)
    }

    /// Conservative terrain and fluid journal, excluding separate tree masks.
    /// Abandon speculative reuse without scanning the full edit maps when
    /// history has expired or the unsorted candidate budget is exhausted.
    pub fn bounded_override_candidates(&self, other: &Self, limit: usize) -> Option<Vec<Cell>> {
        if !self.shares_terrain_source_lineage(other) {
            return None;
        }
        self.changes.lock().unwrap().bounded_candidates(self.change_token, other.change_token, limit)
    }

    fn override_differences(&self, other: &Self, include_fluid: bool) -> Vec<Cell> {
        let recent = self.shares_terrain_source_lineage(other).then(|| {
            self.changes.lock().unwrap().candidates(self.change_token, other.change_token)
        }).flatten();
        if let Some(mut cells) = recent {
            cells.retain(|c| self.edits.get(c) != other.edits.get(c)
                || (include_fluid && self.fluid.get(c) != other.fluid.get(c)));
            return cells;
        }

        // A large collapse can overflow the journal. Both snapshot streams
        // are already in Cell order. Merge them once instead of sorting both
        // maps and doing random point queries for every cell, unchanged or not.
        fn diff<T: Eq>(
            left: impl Iterator<Item = (Cell, T)>,
            right: impl Iterator<Item = (Cell, T)>,
        ) -> Vec<Cell> {
            let mut out = Vec::new();
            let mut a = left.peekable();
            let mut b = right.peekable();
            while let (Some((x, u)), Some((y, v))) = (a.peek(), b.peek()) {
                match x.cmp(y) {
                    std::cmp::Ordering::Less => out.push(a.next().unwrap().0),
                    std::cmp::Ordering::Greater => out.push(b.next().unwrap().0),
                    std::cmp::Ordering::Equal => {
                        if u != v {
                            out.push(*x);
                        }
                        a.next();
                        b.next();
                    }
                }
            }
            out.extend(a.chain(b).map(|(c, _)| c));
            out
        }
        let mut cells = if self.shares_terrain_edits(other) {
            Vec::new()
        } else {
            diff(self.terrain_edits(), other.terrain_edits())
        };
        if include_fluid && !Arc::ptr_eq(&self.fluid, &other.fluid) {
            let wet = diff(self.fluid_edits(), other.fluid_edits());
            if cells.is_empty() {
                return wet;
            }
            if !wet.is_empty() {
                cells.extend(wet);
                cells.sort_unstable();
                cells.dedup();
            }
        }
        cells
    }

    /// Exact composed material difference for stored overrides.
    pub fn changed_edit_cells(&self, other: &Self) -> Vec<Cell> {
        let mut left = BTreeMap::new();
        let mut right = BTreeMap::new();
        self.changed_override_cells(other)
            .into_iter()
            .filter(|&c| {
                left.entry((c.x, c.z))
                    .or_insert_with(|| self.column(c.x, c.z))
                    .canonical_material(c.y)
                    != right
                        .entry((c.x, c.z))
                        .or_insert_with(|| other.column(c.x, c.z))
                        .canonical_material(c.y)
            })
            .collect()
    }

    /// Inclusive endpoints of archived excavations, before point overrides.
    pub fn stone_cuts(&self) -> impl ExactSizeIterator<Item = (Cell, i64)> + '_ {
        self.edits.cavities.iter().map(|r| (r.endpoints()[0], r.high))
    }

    /// Journal values only. Avoid a procedural sample for sparse GPU updates.
    pub fn cell_overrides(&self, c: Cell) -> (Option<Material>, Option<bool>) {
        (self.edits.get(&c).copied(), self.fluid.get(&c).copied())
    }

    /// Point overrides for a save transaction. Pair with write_tree_history,
    /// which also stores the interiors of excavated rock intervals.
    pub fn terrain_edits(&self) -> impl ExactSizeIterator<Item = (Cell, Material)> + '_ {
        self.edits.iter().map(|(&c, &m)| (c, m))
    }

    /// Stored wet and dry overrides, including drained generated water.
    pub fn fluid_edits(&self) -> impl ExactSizeIterator<Item = (Cell, bool)> + '_ {
        self.fluid.iter().map(|(&c, &wet)| (c, wet))
    }

    /// Conservative broad phase for a swept body crossing live or placed water.
    /// Bounds are inclusive. Skip unrelated X planes and cap work in dense
    /// channels. True still requires narrow-phase occupancy and solid checks.
    pub fn may_touch_live_water(&self, lo: Cell, hi: Cell) -> bool {
        if lo.x > hi.x || lo.y > hi.y || lo.z > hi.z {
            return false;
        }
        if self.edits.may_touch_water(lo, hi) {
            return true;
        }
        if self.fluid.is_empty() { return false; }
        let mut cursor = lo;
        let mut remaining = 128;
        while let Some((&first, _)) = self.fluid.range(cursor..=hi).next() {
            let x = first.x;
            let start = Cell { x, ..lo };
            let end = Cell { x, ..hi };
            for (c, &wet) in self.fluid.range(start..=end) {
                if remaining == 0 || (wet && (lo.z..=hi.z).contains(&c.z)) {
                    return true;
                }
                remaining -= 1;
            }
            if x == hi.x { break; }
            if remaining == 0 { return true; }
            remaining -= 1;
            cursor.x = x + 1;
        }
        false
    }

    /// Globally sorted, nonempty leaves of at most 512 consecutive overrides.
    /// Retain a previous world snapshot to compare slice addresses and lengths:
    /// unchanged leaves share storage, while mutations of a shared leaf copy it.
    pub fn terrain_edit_leaves(&self) -> impl ExactSizeIterator<Item = &[(Cell, Material)]> + '_ {
        self.edits.leaves()
    }
    /// Physical terrain/vegetation before live water composition. Air edits open
    /// a cell to fluid; solid edits always take precedence over fluid occupancy.
    pub fn material_without_fluid(&self, c: Cell) -> Material {
        self.edits.get(&c).copied().unwrap_or_else(|| {
            let m = self.source(c);
            if m == Material::Air || (m == Material::Water && self.highlands_flora.is_some()) {
                self.vegetation_voxel(c).map_or(m, |v| v.material)
            } else {
                m
            }
        })
    }
    /// Point occupancy used by optics and immersion. Plants can displace
    /// live water, so only an explicit wet fluid override needs a flora query.
    pub fn contains_water(&self, c: Cell) -> bool {
        if self.is_highlands() { return self.material(c) == Material::Water; }
        match self.fluid.get(&c) {
            Some(false) => return false,
            Some(true) => return matches!(self.material_without_fluid(c), Material::Air | Material::Water),
            None => {}
        }
        if let Some(&material) = self.edits.get(&c) {
            return material == Material::Water;
        }
        let Some(terrain) = self.terrain.as_ref().filter(|t| t.params().recipe.has_static_water()) else {
            return false;
        };
        let column = terrain.column_cells(c.x, c.z);
        column.material(c.y) == Material::Water
            && self.source_with_column(c, column.visible_top, Some(column)) == Material::Water
    }

    fn compose_fluid(&self, c: Cell, base: Material) -> Material {
        if base != Material::Air && base != Material::Water {
            return base;
        }
        self.fluid.get(&c).map_or(
            base,
            |&wet| if wet { Material::Water } else { Material::Air },
        )
    }
    /// Immutable static-render input retaining terrain edits and vegetation.
    /// Cache this snapshot until solids change: creating it each fluid tick
    /// would unnecessarily give static extraction a new revision.
    pub fn without_fluid_snapshot(&self) -> Self {
        let mut snapshot = self.clone();
        if !snapshot.fluid.is_empty() {
            let changed = snapshot.fluid.keys().copied().collect();
            snapshot.fluid = Arc::new(BTreeMap::new());
            snapshot.record_changes(changed);
            snapshot.bump_revision();
        }
        snapshot
    }
    /// Static-render snapshot without fluid overrides inside this half-open box.
    /// Wet cells and dry source-water tombstones outside the box remain owned by
    /// this snapshot. Terrain, vegetation and edits are shared unchanged. Empty
    /// or reversed bounds return an unchanged clone with the same revision.
    pub fn without_fluid_in_bounds(&self, min: Cell, max_exclusive: Cell) -> Self {
        let mut snapshot = self.clone();
        if min.x >= max_exclusive.x || min.y >= max_exclusive.y || min.z >= max_exclusive.z {
            return snapshot;
        }
        // Cell order is x/y/z. Restrict the ordered scan to the requested x
        // slab, then select exact y/z bounds without integer boundary arithmetic.
        let slab_min = Cell {
            x: min.x,
            y: i64::MIN,
            z: i64::MIN,
        };
        let slab_max = Cell {
            x: max_exclusive.x,
            y: i64::MIN,
            z: i64::MIN,
        };
        let removed: Vec<_> = self
            .fluid
            .range(slab_min..slab_max)
            .filter_map(|(&c, _)| {
                (c.y >= min.y && c.y < max_exclusive.y && c.z >= min.z && c.z < max_exclusive.z)
                    .then_some(c)
            })
            .collect();
        if removed.is_empty() {
            return snapshot;
        }
        let fluid = Arc::make_mut(&mut snapshot.fluid);
        for c in &removed {
            fluid.remove(c);
        }
        snapshot.record_changes(removed);
        snapshot.bump_revision();
        snapshot
    }
    /// Replace all stored wet and dry overrides from a checkpoint. Live
    /// occupancy updates skip dry cells over air and water hidden under
    /// solids, but these overrides still own the cell after later edits.
    pub fn restore_fluid_edits(&mut self, saved: BTreeMap<Cell, bool>) {
        if *self.fluid == saved {
            return;
        }
        let mut changed: Vec<_> = self
            .fluid
            .iter()
            .filter(|(c, wet)| saved.get(*c) != Some(*wet))
            .map(|(&c, _)| c)
            .collect();
        changed.extend(
            saved
                .keys()
                .filter(|c| !self.fluid.contains_key(*c))
                .copied(),
        );
        self.record_changes(changed);
        self.fluid = Arc::new(saved);
        self.bump_revision();
    }

    /// Batch only changed visible occupancies. Fractional mass remains in the
    /// simulator, while each occupied cell renders on the native voxel lattice.
    pub fn set_fluid_occupancy(&mut self, values: impl IntoIterator<Item = (Cell, bool)>) {
        let mut columns = BTreeMap::new();
        let mut updates = Vec::new();
        let mut visible_changed = false;
        for (c, wet) in values {
            if self.fluid.get(&c) == Some(&wet) {
                continue;
            }
            // Explicit edits already determine canonical terrain/vegetation.
            // A live edited basin must not regenerate its procedural column
            // every time one of its water cells moves.
            let base = self.edits.get(&c).copied().unwrap_or_else(|| {
                columns
                    .entry((c.x, c.z))
                    .or_insert_with(|| self.column(c.x, c.z))
                    .canonical_material_without_fluid(c.y)
            });
            if !matches!(base, Material::Air | Material::Water) {
                // A solid edit hides the cell, but its fluid tombstone must
                // replace any old wet override before the solid is removed.
                if self.fluid.contains_key(&c) {
                    updates.push((c, wet));
                }
                continue;
            }
            let before = self.compose_fluid(c, base);
            let after = if wet { Material::Water } else { Material::Air };
            if before == after && !self.fluid.contains_key(&c) {
                continue;
            }
            visible_changed |= before != after;
            updates.push((c, wet));
        }
        drop(columns);
        if updates.is_empty() {
            return;
        }
        self.record_changes(updates.iter().map(|(c, _)| *c).collect());
        let map = Arc::make_mut(&mut self.fluid);
        map.extend(updates);
        if visible_changed {
            self.bump_revision();
        }
    }

    fn record_changes(&mut self, cells: Vec<Cell>) {
        self.edit_index.lock().unwrap().record(&cells);
        self.change_token = self.changes.lock().unwrap().record(self.change_token, cells.into());
    }

    fn record_terrain_writes(&mut self, cells: Vec<Cell>) {
        self.edit_index.lock().unwrap().record(&cells);
        self.record_indexed_terrain_writes(cells.into());
    }

    // The spatial index accumulates addresses across the entire lineage.
    // Replacing an existing point only needs a journal entry. Borrow large
    // transfers so a journal miss never requires copying every address.
    fn record_indexed_terrain_writes(&mut self, cells: std::borrow::Cow<'_, [Cell]>) {
        let count = cells.len();
        let bounds = (count > CHANGE_JOURNAL_CELLS).then(|| {
            cells.iter().fold((cells[0], cells[0]), |(lo, hi), &p| (lo.min(p), hi.max(p)))
        });
        let mut journal = self.changes.lock().unwrap();
        let parent = self.change_token;
        self.change_token = journal.record(parent, cells);
        if let Some((first, last)) = bounds {
            journal.terrain = Some(TerrainWrites {
                parent,
                child: self.change_token,
                first,
                last,
                count,
            });
        }
    }

    fn bump_revision(&mut self) {
        self.revision = self
            .counter
            .try_update(Ordering::Relaxed, Ordering::Relaxed, |v| v.checked_add(1))
            .expect("world revision exhausted")
            + 1;
    }

    /// Immutable unedited surface source for CPU display-page generation.
    /// Edits remain authoritative through `material`; these pages exclude edits.
    pub fn fbm_terrain(&self) -> Option<&FbmTerrain> {
        self.terrain.as_ref()
    }
    /// Terrain and edits only. Vegetation has separate volume ownership.
    pub fn column(&self, x: i64, z: i64) -> WorldColumn<'_> {
        // In Highlands only explicit requests for the top envelope need a
        // profile. Local cell queries go straight to the density sampler.
        let (terrain_column, height) = match &self.terrain {
            Some(t) if t.is_highlands() => (None, 0),
            Some(t) => {
                let column = t.column_cells(x, z);
                (Some(column), column.visible_top)
            }
            None => (None, self.height_cells(x, z)),
        };
        WorldColumn {
            world: self,
            x,
            z,
            height,
            terrain_column,
            natural_span: std::sync::OnceLock::new(),
        }
    }
    pub fn revision(&self) -> u64 {
        self.revision
    }
    pub fn seed(&self) -> u64 {
        self.seed
    }
    pub fn set(&mut self, c: Cell, m: Material) {
        self.set_batch([(c, m)]);
    }
    /// Apply last-write-wins terrain edits atomically in one world revision.
    /// Entries whose final material already matches the snapshot are omitted.
    pub fn set_batch(&mut self, values: impl IntoIterator<Item = (Cell, Material)>) {
        let mut entries: Vec<_> = values.into_iter().collect();
        if let [(c, m)] = entries.as_slice() {
            if self.material(*c) != *m {
                self.apply_terrain_overrides(entries);
            }
            return;
        }
        // Stable sorting retains the last requested material at each address.
        // A fracture or excavation usually touches many heights in one column.
        entries.sort_by_key(|(c, _)| (c.x, c.z, c.y));
        let mut updates = Vec::new();
        for group in entries.chunk_by(|(a, _), (b, _)| (a.x, a.z) == (b.x, b.z)) {
            let first = group[0].0;
            let mut column = None;
            for writes in group.chunk_by(|(a, _), (b, _)| a.y == b.y) {
                let &(c, m) = writes.last().unwrap();
                let current = if let Some(&edited) = self.edits.get(&c) {
                    self.compose_fluid(c, edited)
                } else {
                    column.get_or_insert_with(|| self.column(first.x, first.z)).canonical_material(c.y)
                };
                if current != m { updates.push((c, m)); }
            }
        }
        self.apply_terrain_overrides(updates);
    }

    /// Excavate solids in one revision. The hit list preserves sample order
    /// (including repeats). The journal receives each changed cell only once.
    pub fn excavate_batch(&mut self, cells: impl IntoIterator<Item = Cell>) -> Vec<Cell> {
        let hits: Vec<_> = cells.into_iter().filter(|&c| {
            !matches!(self.material_without_fluid(c), Material::Air | Material::Water)
        }).collect();
        self.commit_excavation(&hits);
        hits
    }

    fn commit_excavation(&mut self, hits: &[Cell]) {
        // Fluid cannot mask a solid in this snapshot. Avoid set_batch's
        // second query and column sort. Every write is the same material.
        let mut edits: Vec<_> = hits.iter().map(|&c| (c, Material::Air)).collect();
        edits.sort_unstable_by_key(|e| e.0);
        edits.dedup_by_key(|e| e.0);
        self.apply_terrain_overrides(edits);
    }

    /// Replay the stored ownership of a checkpoint. A placed block may look
    /// identical to a generated one while remaining independently owned.
    pub fn replay_terrain_edits(&mut self, values: impl IntoIterator<Item = (Cell, Material)>) {
        let mut updates: Vec<_> = values.into_iter().collect();
        terrain_edits::TerrainEdits::sort_updates(&mut updates);
        updates.retain(|(c, m)| self.edits.point(c) != Some(m));
        self.apply_terrain_overrides(updates);
    }
    fn apply_terrain_overrides(&mut self, updates: Vec<(Cell, Material)>) {
        if updates.is_empty() {
            return;
        }
        self.record_terrain_writes(updates.iter().map(|(c, _)| *c).collect());
        Arc::make_mut(&mut self.edits).extend(updates);
        self.bump_revision();
    }

    /// Visible terrain/water top in meters, excluding caves, bridge and edits. Quantized
    /// to canonical columns, so consumers cannot mistake a smooth H for voxels.
    pub fn height_m(&self, x: f64, z: f64) -> f64 {
        let c = Cell::from_meters([x, 0.0, z]);
        self.height_cells(c.x, c.z) as f64 * voxel_size()
    }
    /// Physical ground top, excluding static water and edits.
    pub fn ground_height_m(&self, x: f64, z: f64) -> f64 {
        self.terrain
            .as_ref()
            .map_or_else(|| self.height_m(x, z), |t| t.ground_height_m(x, z))
    }
    pub fn material(&self, c: Cell) -> Material {
        self.compose_fluid(c, self.material_without_fluid(c))
    }

    /// Hit sampler shared by solid rays and rigid-body sweeps. Highlands
    /// can skip understorey and fluid that cannot change a blocking hit.
    pub fn blocking_hit(&self, c: Cell) -> Option<Material> {
        let m = if self.is_highlands() && !self.vegetation_enabled() {
            self.blocking_material(c)
        } else {
            self.material(c)
        };
        m.is_blocking().then_some(m)
    }

    fn height_cells(&self, x: i64, z: i64) -> i64 {
        if let Some(terrain) = &self.terrain {
            return terrain.height_cells(x, z);
        }
        if self.is_empty_source() { return 0; }
        // Bounded quadratic mountain/ridge, with deterministic broad rolling hills.
        let dx = (x as i128 + 48).abs().min(128) as i64;
        let dz = (z as i128 - 32).abs().min(160) as i64;
        let mountain =
            (16_384 - dx * dx).max(0) * (25_600 - dz * dz).max(0) * 128 / 16_384 / 25_600;
        let rolling = smooth_noise(x, z, self.seed);
        let mut h = 16 + mountain + rolling / 4;
        // A trench across the bridge span; sharp sides deliberately exercise 3D ownership.
        if (48..96).contains(&x) && (-64..0).contains(&z) {
            h = -16;
        }
        h
    }
    fn source(&self, c: Cell) -> Material {
        if let Some(t) = self.fbm_terrain().filter(|t| t.is_highlands()) { return t.highlands_material(c); }
        let column = self
            .terrain
            .as_ref()
            .filter(|t| t.params().recipe.has_static_water())
            .map(|t| t.column_cells(c.x, c.z));
        let h = column.map_or_else(|| self.height_cells(c.x, c.z), |v| v.visible_top);
        self.source_with_column(c, h, column)
    }
    fn natural_span(&self, x: i64, z: i64) -> Option<(std::ops::Range<i64>, Material)> {
        self.terrain.as_ref()
            .and_then(|terrain| terrain.natural_rock_at(x, z))
            .and_then(|rock| rock.run(x, z))
    }

    fn source_with_column(
        &self,
        c: Cell,
        h: i64,
        column: Option<terrain::TerrainColumn>,
    ) -> Material {
        self.source_with_span(c, h, column, || self.natural_span(c.x, c.z))
    }

    fn source_with_span(
        &self,
        c: Cell,
        h: i64,
        column: Option<terrain::TerrainColumn>,
        natural_span: impl FnOnce() -> Option<(std::ops::Range<i64>, Material)>,
    ) -> Material {
        if self.is_empty_source() { return Material::Air; }
        if self
            .rock_formations
            .iter()
            .any(|formation| formation.contains(c))
        {
            return Material::Stone;
        }
        if let Some(t) = self.fbm_terrain().filter(|t| t.is_highlands()) { return t.highlands_material(c); }
        let mut h = h;
        if let Some(base) = self.topology_base.filter(|_| self.volume_owned(c)) {
            // An open excavation reveals a tunnel mouth; a second trench runs
            // under an elevated bridge. Every change stays strictly inside owner.
            if (-80..-16).contains(&c.x) && (-112..-80).contains(&c.z) {
                h = h.min(base - 64);
            }
            if (32..96).contains(&c.x) && (-48..0).contains(&c.z) {
                h = h.min(base - 64);
            }
            if (16..112).contains(&c.x) && (-32..-16).contains(&c.z) {
                if (base + 16..base + 20).contains(&c.y) {
                    return Material::Wood;
                }
                if (base - 64..base + 16).contains(&c.y)
                    && ((16..20).contains(&c.x) || (108..112).contains(&c.x))
                {
                    return Material::Stone;
                }
            }
            let dx = c.x + 48;
            let dy = c.y.saturating_sub(base - 32);
            if (-80..80).contains(&c.z)
                && dx.abs() <= 24
                && dy.unsigned_abs() <= 24
                && dx * dx + dy * dy < 24 * 24
            {
                return Material::Air;
            }
        }
        if let Some(terrain) = &self.terrain {
            if terrain.params().recipe.has_static_water() {
                let column = column.expect("FBM source column");
                if c.y < column.ground_top && column.visible_top == column.ground_top
                    && terrain.gallery(c.x,c.z).is_some_and(|r|r.contains(&c.y)) {
                    return Material::Air;
                }
                if let Some((span, material)) = natural_span() {
                    if span.contains(&c.y) && (material == Material::Air) == (c.y < column.ground_top) {
                        return material;
                    }
                }
                return column.material(c.y);
            }
            return if c.y >= h {
                Material::Air
            } else if c.y == h - 1 {
                let [x, _, z] = c.center_m();
                terrain.surface_material(x, z, h as f64 * voxel_size())
            } else if c.y >= h - 12 {
                if terrain.params().recipe == FbmRecipe::Alpine {
                    let [x, _, z] = c.center_m();
                    if terrain.surface_material(x, z, h as f64 * voxel_size()) == Material::Stone {
                        return Material::Stone;
                    }
                }
                Material::Soil
            } else {
                Material::Stone
            };
        }
        // Bridge deck and posts. Deck bounds [2,7)x[4,4.25)x[-2,-1)m.
        if (32..112).contains(&c.x) && (-32..-16).contains(&c.z) {
            if (64..68).contains(&c.y) {
                return Material::Wood;
            }
            if (0..64).contains(&c.y) && ((32..36).contains(&c.x) || (108..112).contains(&c.x)) {
                return Material::Stone;
            }
        }
        if c.y >= h {
            return Material::Air;
        }
        // Through-tunnel: x=-3m, center y=3m, radius1.5m, z=-12..16m.
        let dx = c.x as i128 + 48;
        let dy = c.y as i128 - 48;
        if (-192..256).contains(&c.z)
            && dx.abs() <= 24
            && dy.unsigned_abs() <= 24
            && dx * dx + dy * dy < 24 * 24
        {
            return Material::Air;
        }
        if c.y == h - 1 {
            Material::Grass
        } else if c.y >= h - 12 {
            Material::Soil
        } else {
            Material::Stone
        }
    }
}
fn smooth_noise(x: i64, z: i64, seed: u64) -> i64 {
    fn sample(x: i64, z: i64, s: u64) -> i64 {
        let mut h = (x as u64).wrapping_mul(0x9e3779b97f4a7c15)
            ^ (z as u64).wrapping_mul(0xbf58476d1ce4e5b9)
            ^ s;
        h = (h ^ (h >> 30)).wrapping_mul(0xbf58476d1ce4e5b9);
        h = (h ^ (h >> 27)).wrapping_mul(0x94d049bb133111eb);
        ((h ^ (h >> 31)) % 49) as i64
    }
    let gx = x.div_euclid(256);
    let gz = z.div_euclid(256);
    let u = x.rem_euclid(256);
    let v = z.rem_euclid(256);
    let a = sample(gx, gz, seed) * (256 - u) + sample(gx + 1, gz, seed) * u;
    let b = sample(gx, gz + 1, seed) * (256 - u) + sample(gx + 1, gz + 1, seed) * u;
    (a * (256 - v) + b * v) / 65536
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RayHit {
    pub cell: Cell,
    pub material: Material,
    pub distance: f64,
    pub normal: [i32; 3],
}

/// Exact native-cell reference DDA; direction magnitude has no effect on distances.
/// On a grid plane, the forward cell owns t=0 (negative directions use the lower
/// cell). Interior starts return distance0/normal0. Tied axes advance together,
/// skipping cells touched only at an edge/corner; normal uses the lowest tied axis.
/// max_distance is inclusive. Invalid/nonfinite/zero rays return None.
pub fn raycast(
    world: &World,
    origin: [f64; 3],
    direction: [f64; 3],
    max_distance: f64,
) -> Option<RayHit> {
    raycast_cells(origin, direction, max_distance, |c| {
        let m = world.material(c);
        (m != Material::Air).then_some(m)
    })
}
/// Canonical solid-target policy: water and nonblocking foliage do not occlude
/// terrain pickup. The first solid still prevents through-wall selection.
pub fn raycast_solid(
    world: &World,
    origin: [f64; 3],
    direction: [f64; 3],
    max_distance: f64,
) -> Option<RayHit> {
    raycast_cells(origin, direction, max_distance, |c| world.blocking_hit(c))
}

/// Native DDA with a caller-provided occupancy lookup. Repeated sweeps can
/// memoize cells from the same world revision while sharing the exact tie,
/// boundary, and distance rules used by picking.
pub fn raycast_cells(
    origin: [f64; 3],
    direction: [f64; 3],
    max_distance: f64,
    mut sample: impl FnMut(Cell) -> Option<Material>,
) -> Option<RayHit> {
    if !max_distance.is_finite() || max_distance < 0.0 || !direction.iter().all(|x| x.is_finite()) {
        return None;
    }
    let scale = direction.iter().fold(0.0_f64, |a, b| a.max(b.abs()));
    if scale == 0.0 {
        return None;
    }
    // Remove only a power of two, so exact component ratios survive
    // normalization. Measure distance in metres after ordering crossings.
    let scale = f64::from_bits(scale.to_bits() & f64::INFINITY.to_bits()).max(f64::MIN_POSITIVE);
    let d = direction.map(|v| v / scale);
    let len = d.iter().map(|v| v * v).sum::<f64>().sqrt();
    let edge = voxel_size();
    let initial = checked_cell(origin)?;
    let mut c = [initial.x, initial.y, initial.z];
    let step = direction.map(|v| {
        if v > 0.0 {
            1_i64
        } else if v < 0.0 {
            -1
        } else {
            0
        }
    });
    let mut next = [f64::INFINITY; 3];
    let mut first = [0.; 3];
    let mut count = [0.; 3];
    for i in 0..3 {
        if step[i] < 0 && origin[i] == c[i] as f64 * edge {
            c[i] = c[i].checked_sub(1)?;
        }
        if d[i] != 0. {
            let plane = if step[i] > 0 {
                c[i].checked_add(1)?
            } else {
                c[i]
            };
            first[i] = (plane as f64 * edge - origin[i]).abs();
            next[i] = first[i] / d[i].abs();
        }
    }
    let mut distance = 0.0;
    let mut normal = [0; 3];
    loop {
        let cell = Cell {
            x: c[0],
            y: c[1],
            z: c[2],
        };
        if let Some(material) = sample(cell) {
            return Some(RayHit {
                cell,
                material,
                distance,
                normal,
            });
        }
        let t = next.iter().copied().fold(f64::INFINITY, f64::min);
        distance = t * len;
        if distance > max_distance || !distance.is_finite() {
            return None;
        }
        normal = [0; 3];
        // Exact ties only: near-corner slivers remain canonical ray intersections.
        for i in 0..3 {
            if next[i] == t {
                if normal == [0; 3] {
                    normal[i] = -(step[i] as i32);
                }
                c[i] = c[i].checked_add(step[i])?;
                // Adding a rounded time step can turn an exact corner
                // into two distinct events and sample a zero-width cell.
                count[i] += 1.;
                next[i] = (first[i] + count[i] * edge) / d[i].abs();
            }
        }
    }
}

#[cfg(test)]
mod live_water_overlay_tests {
    use super::*;
    #[test]
    fn immersion_matches_composed_occupancy_on_banks_and_live_edits() {
        let params = FbmParams { recipe: FbmRecipe::Eroded, ..Default::default() };
        let mut world = World::fbm(19, params).unwrap();
        let mut wet = 0;
        let mut dry = 0;
        for x in (1820..1900).step_by(2) {
            for z in (3600..3700).step_by(2) {
                let c = Cell::from_meters([x as f64, 0., z as f64]);
                let col = world.column(c.x, c.z);
                for y in [col.ground_height_cells()-1, col.ground_height_cells(), col.height_cells()-1, col.height_cells()] {
                    let cell = Cell { y, ..c };
                    let expected = world.material(cell) == Material::Water;
                    assert_eq!(world.contains_water(cell), expected);
                    if expected { wet += 1; } else { dry += 1; }
                }
            }
        }
        assert!(wet > 0 && dry > 0);
        let cell = Cell::from_meters([1840., 400., 3660.]);
        for material in [Material::Water, Material::Wood, Material::Air] {
            world.set(cell, material);
            for flag in [true, false] {
                world.set_fluid_occupancy([(cell, flag)]);
                assert_eq!(world.contains_water(cell), world.material(cell) == Material::Water);
            }
        }
    }

    #[test]
    fn static_snapshot_retains_edits_without_mutating_live_water() {
        let mut world = World::fbm(7, Default::default()).unwrap();
        let c = Cell {
            x: 0,
            y: world.height_cells(0, 0) + 30,
            z: 0,
        };
        let stone = Cell { x: 1, ..c };
        world.set(stone, Material::Stone);
        world.set_fluid_occupancy([(c, true)]);
        let frozen = world.without_fluid_snapshot();
        assert_eq!(frozen.material(c), Material::Air);
        assert_eq!(frozen.material(stone), Material::Stone);
        assert_eq!(world.material(c), Material::Water);
        assert_ne!(frozen.revision(), world.revision());
        assert_eq!(frozen.changed_edit_cells(&world), vec![c]);
        world.set_fluid_occupancy([(c, false)]);
        assert_eq!(frozen.material(c), Material::Air);
        assert_eq!(
            frozen.without_fluid_snapshot().revision(),
            frozen.revision()
        );
    }
    #[test]
    fn bounded_static_snapshots_preserve_dormant_wet_cells_and_dry_tombstones() {
        let mut world = World::fbm(7, Default::default()).unwrap().with_vegetation();
        let y = 16000;
        let a_wet = Cell { x: -2, y, z: -2 };
        let a_dry = Cell { x: -1, y, z: -2 };
        let a_hidden = Cell {
            x: -2,
            y: y + 1,
            z: -2,
        };
        let b_wet = Cell { x: 2, y, z: 2 };
        let b_dry = Cell { x: 3, y, z: 2 };
        let on_x_max = Cell { x: 0, y, z: -2 };
        let on_y_max = Cell {
            x: -2,
            y: y + 2,
            z: -2,
        };
        let on_z_max = Cell { x: -2, y, z: 0 };
        world.set_batch([(a_dry, Material::Water), (b_dry, Material::Water)]);
        world.set_fluid_occupancy([
            (a_wet, true),
            (a_dry, false),
            (a_hidden, true),
            (b_wet, true),
            (b_dry, false),
            (on_x_max, true),
            (on_y_max, true),
            (on_z_max, true),
        ]);
        world.set(a_hidden, Material::Stone);
        let original = world.clone();
        let a = world.without_fluid_in_bounds(
            Cell { x: -3, y, z: -3 },
            Cell {
                x: 0,
                y: y + 2,
                z: 0,
            },
        );
        let b = world.without_fluid_in_bounds(
            Cell { x: 2, y, z: 2 },
            Cell {
                x: 4,
                y: y + 1,
                z: 3,
            },
        );
        assert_eq!(a.material(a_wet), Material::Air);
        assert_eq!(a.material(a_dry), Material::Water);
        assert_eq!(a.material(a_hidden), Material::Stone);
        assert_eq!(a.material(b_wet), Material::Water);
        assert_eq!(a.material(b_dry), Material::Air);
        assert_eq!(b.material(a_wet), Material::Water);
        assert_eq!(b.material(a_dry), Material::Air);
        assert_eq!(b.material(b_wet), Material::Air);
        assert_eq!(b.material(b_dry), Material::Water);
        for c in [on_x_max, on_y_max, on_z_max] {
            assert_eq!(a.material(c), Material::Water);
        }
        assert_eq!(*world.fluid, *original.fluid);
        assert_eq!(world.revision(), original.revision());
        assert_eq!(world.change_token, original.change_token);
        for snapshot in [&a, &b] {
            assert!(snapshot.shares_source_lineage(&world));
            assert!(Arc::ptr_eq(&snapshot.edits, &world.edits));
            assert_eq!(
                snapshot.terrain_edits().collect::<Vec<_>>(),
                world.terrain_edits().collect::<Vec<_>>()
            );
            for c in [a_wet, a_dry, a_hidden, b_wet, b_dry] {
                assert_eq!(
                    snapshot.material_without_fluid(c),
                    world.material_without_fluid(c)
                );
            }
        }
        let mut removed = vec![a_wet, a_dry, a_hidden];
        removed.sort_unstable();
        assert_eq!(
            world
                .changes
                .lock()
                .unwrap()
                .candidates(a.change_token, world.change_token),
            Some(removed)
        );
        assert_eq!(
            world
                .changes
                .lock()
                .unwrap()
                .candidates(b.change_token, world.change_token),
            Some(vec![b_wet, b_dry])
        );
    }
    #[test]
    fn empty_reversed_and_disjoint_fluid_bounds_do_not_change_snapshot_revision() {
        let mut world = World::new(7);
        let c = Cell {
            x: -4,
            y: 16000,
            z: -4,
        };
        world.set_fluid_occupancy([(c, true)]);
        let bounds = [
            (c, c),
            (Cell { x: c.x + 1, ..c }, c),
            (
                c,
                Cell {
                    x: c.x + 1,
                    y: c.y - 1,
                    z: c.z + 1,
                },
            ),
            (
                c,
                Cell {
                    x: c.x + 1,
                    y: c.y + 1,
                    z: c.z - 1,
                },
            ),
            (
                Cell {
                    x: i64::MAX - 1,
                    y: i64::MIN,
                    z: i64::MIN,
                },
                Cell {
                    x: i64::MAX,
                    y: i64::MAX,
                    z: i64::MAX,
                },
            ),
        ];
        for (min, max) in bounds {
            let snapshot = world.without_fluid_in_bounds(min, max);
            assert_eq!(snapshot.revision(), world.revision());
            assert_eq!(snapshot.change_token, world.change_token);
            assert!(Arc::ptr_eq(&snapshot.fluid, &world.fluid));
            assert_eq!(snapshot.material(c), Material::Water);
        }
    }
    #[test]
    fn native_column_overlay_snapshots_diff_and_solidity_agree() {
        let mut world = World::fbm(7, Default::default()).unwrap();
        let c = Cell {
            x: 0,
            y: world.height_cells(0, 0) + 4,
            z: 0,
        };
        let initial = world.clone();
        world.set_fluid_occupancy([(c, false)]);
        assert_eq!(world.revision(), initial.revision());
        assert_eq!(world.edit_cells().count(), 0);
        world.set_fluid_occupancy([(c, true)]);
        assert_eq!(world.material(c), Material::Water);
        assert_eq!(world.column(c.x, c.z).material(c.y), Material::Water);
        assert_eq!(initial.material(c), Material::Air);
        assert_eq!(world.changed_edit_cells(&initial), vec![c]);
        let wet = world.clone();
        let revision = world.revision();
        world.set_fluid_occupancy([(c, true)]);
        assert_eq!(revision, world.revision());
        world.set_fluid_occupancy([(c, false)]);
        assert_eq!(world.changed_edit_cells(&wet), vec![c]);
        assert_eq!(world.material(c), Material::Air);
        world.set(c, Material::Stone);
        world.set_fluid_occupancy([(c, true)]);
        assert_eq!(world.material(c), Material::Stone);
        assert_eq!(world.column(c.x, c.z).material(c.y), Material::Stone);
        world.set_fluid_occupancy([(c, false)]);
        world.set(c, Material::Air);
        assert_eq!(world.material(c), Material::Air);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn full_edit_diff(a: &World, b: &World) -> Vec<Cell> {
        a.edit_cells()
            .chain(b.edit_cells())
            .collect::<std::collections::BTreeSet<_>>()
            .into_iter()
            .filter(|&c| {
                (a.edits.get(&c) != b.edits.get(&c) || a.fluid.get(&c) != b.fluid.get(&c))
                    && a.column(c.x, c.z).canonical_material(c.y)
                        != b.column(c.x, c.z).canonical_material(c.y)
            })
            .collect()
    }
    #[test]
    fn bounded_journal_matches_scan_across_branches_reverts_and_eviction() {
        let mut world = World::new(9);
        let oldest = world.clone();
        for x in 0..2000 {
            world.set(Cell { x, y: 10000, z: 0 }, Material::Stone);
        }
        assert!(world
            .changes
            .lock()
            .unwrap()
            .candidates(world.change_token, oldest.change_token)
            .is_none());
        assert_eq!(
            world.changed_edit_cells(&oldest),
            full_edit_diff(&world, &oldest)
        );
        let base = world.clone();
        let mut snapshots = vec![base.clone()];
        let mut random = 7349u64;
        for tick in 0..600 {
            random = random.wrapping_mul(6364136223846793005).wrapping_add(1);
            if tick % 7 == 0 {
                world = snapshots[(random as usize) % snapshots.len()].clone();
            }
            let c = Cell {
                x: (random % 31) as i64,
                y: 10000,
                z: 0,
            };
            if tick % 3 == 0 {
                world.set_fluid_occupancy([(c, random & 32 != 0)]);
            } else {
                world.set(
                    c,
                    if random & 64 == 0 {
                        Material::Air
                    } else {
                        Material::Stone
                    },
                );
            }
            let other = &snapshots[(random as usize / 32) % snapshots.len()];
            assert_eq!(
                world.changed_edit_cells(other),
                full_edit_diff(&world, other)
            );
            assert_eq!(
                other.changed_edit_cells(&world),
                full_edit_diff(other, &world)
            );
            if tick % 11 == 0 {
                snapshots.push(world.clone());
            }
            let journal = world.changes.lock().unwrap();
            assert!(journal.cells <= CHANGE_JOURNAL_CELLS);
            assert!(journal.records.len() <= CHANGE_JOURNAL_RECORDS);
        }
        // An immediate delta costs one candidate even with thousands of stored edits.
        let before = world.clone();
        world.set(
            Cell {
                x: -1,
                y: 10000,
                z: 0,
            },
            Material::Wood,
        );
        assert_eq!(
            world
                .changes
                .lock()
                .unwrap()
                .candidates(world.change_token, before.change_token)
                .unwrap()
                .len(),
            1
        );
        let replacement = World::new(44);
        assert_eq!(
            world.changed_edit_cells(&replacement),
            full_edit_diff(&world, &replacement)
        );
        let replacement = base.clone().with_vegetation();
        assert_eq!(
            world.changed_edit_cells(&replacement),
            full_edit_diff(&world, &replacement)
        );
        // An over-budget single batch is omitted, with exact scan fallback.
        let before = world.clone();
        world.set_fluid_occupancy((0..CHANGE_JOURNAL_CELLS + 1).map(|x| {
            (
                Cell {
                    x: x as i64,
                    y: 20000,
                    z: 0,
                },
                true,
            )
        }));
        assert!(world
            .changes
            .lock()
            .unwrap()
            .candidates(world.change_token, before.change_token)
            .is_none());
        assert_eq!(
            world.changed_edit_cells(&before),
            full_edit_diff(&world, &before)
        );
    }

    #[test]
    fn batch_edits_use_one_revision_and_last_write_wins() {
        let mut world = World::new(5);
        let a = Cell {
            x: 0,
            y: 10000,
            z: 0,
        };
        let b = Cell { x: 1, ..a };
        let initial = world.clone();
        world.set_batch([
            (a, Material::Wood),
            (b, Material::Stone),
            (a, Material::Air),
        ]);
        assert_eq!(world.revision(), 1);
        assert_eq!(world.material(a), Material::Air);
        assert_eq!(world.changed_edit_cells(&initial), vec![b]);
        let revision = world.revision();
        world.set_batch([(b, Material::Air), (b, Material::Stone)]);
        assert_eq!(world.revision(), revision);
    }

    #[test]
    fn excavate_batch_preserves_fluid_and_distinct_changes() {
        let mut world = World::empty(8);
        let a = Cell { x: -17, y: 21, z: 99 };
        let b = Cell { x: 1, ..a };
        let c = Cell { z: 7, ..a };
        let d = Cell { y: -32, ..a };
        world.set_fluid_occupancy([(a, true)]);
        world.set_batch([(a, Material::Stone), (b, Material::Water), (c, Material::Wood)]);
        let before = world.clone();
        assert_eq!(world.excavate_batch([d, c, b, a, c]), [c, a, c]);
        assert_eq!(world.revision(), before.revision() + 1);
        assert_eq!(world.changed_edit_cells(&before), [c, a]);
        assert_eq!(before.material(a), Material::Stone);
        assert_eq!(world.material(a), Material::Water);
        assert_eq!(world.material(b), Material::Water);
        assert_eq!(world.material(c), Material::Air);
        let rev = world.revision();
        assert!(world.excavate_batch([a, b, c, d]).is_empty());
        assert_eq!(world.revision(), rev);
    }

    #[test]
    fn ordered_override_diff_handles_independent_terrain_and_fluid() {
        // Independent sources deliberately bypass the shared edit journal.
        let mut a = World::new(7);
        let mut b = World::new(7);
        let c = |x| Cell { x, y: 12000, z: 0 };
        a.set_batch([(c(-1), Material::Stone), (c(1), Material::Wood), (c(2), Material::Wood)]);
        b.set_batch([(c(1), Material::Wood), (c(2), Material::Stone), (c(4), Material::Stone)]);
        a.set_fluid_occupancy([(c(0), true), (c(2), true), (c(3), true)]);
        b.set_fluid_occupancy([(c(3), true), (c(5), true)]);
        assert_eq!(a.changed_terrain_overrides(&b), [-1, 2, 4].map(c));
        let expected = [-1, 0, 2, 4, 5].map(c);
        assert_eq!(a.changed_override_cells(&b), expected);
        assert_eq!(b.changed_override_cells(&a), expected);
    }

    #[test]
    fn local_edit_diff_and_source_lineage_handle_divergence_and_reverts() {
        let source = World::new(7).with_vegetation();
        let mut edited = source.clone();
        let c = Cell {
            x: -1,
            y: 10000,
            z: -513,
        };
        edited.set(c, Material::Stone);
        assert!(source.shares_source_lineage(&edited));
        assert_eq!(source.changed_edit_cells(&edited), vec![c]);
        assert_eq!(edited.changed_edit_cells(&source), vec![c]);
        assert!(edited.changed_edit_cells(&edited.clone()).is_empty());
        let mut divergent = source.clone();
        divergent.set(c, Material::Air);
        assert_eq!(edited.changed_edit_cells(&divergent), vec![c]);
        assert!(!source.shares_source_lineage(&World::new(7).with_vegetation()));
        assert!(!source.shares_source_lineage(&source.clone().with_vegetation_enabled(false)));
    }
    #[test]
    fn topology_footprint_is_canonical_and_independent_of_camera() {
        let params = FbmParams {
            octaves: 1,
            ..Default::default()
        };
        let topology = World::fbm_topology(7, params).unwrap();
        let plain = World::fbm(7, params).unwrap();
        let base = topology.topology_base_cells().unwrap();
        for (x, z) in [
            (-129, 0),
            (-128, 0),
            (127, 0),
            (128, 0),
            (0, -129),
            (0, -128),
            (0, 127),
            (0, 128),
            (-1, -1),
        ] {
            assert_eq!(
                topology.height_m(x as f64 * voxel_size(), z as f64 * voxel_size()),
                plain.height_m(x as f64 * voxel_size(), z as f64 * voxel_size())
            );
            for y in base - 80..base + 24 {
                let c = Cell { x, y, z };
                if !topology.volume_owned(c) {
                    assert_eq!(topology.material(c), plain.material(c));
                }
            }
        }
        let cave = Cell {
            x: -48,
            y: base - 32,
            z: 0,
        };
        assert_eq!(topology.material(cave), Material::Air);
        let o = [-3.03125, (base as f64 - 31.5) * voxel_size(), -6.8];
        let hit = raycast(&topology, o, [0., 0., 1.], 20.).unwrap();
        assert_eq!(hit.cell.z, 80); // real tunnel back wall, never a mouth cap
        let deck = Cell {
            x: 64,
            y: base + 16,
            z: -24,
        };
        assert_eq!(topology.material(deck), Material::Wood);
        let below = [4.03125, (base as f64 - 20.) * voxel_size(), -1.46875];
        let underside = raycast(&topology, below, [0., 1., 0.], 5.).unwrap();
        assert_eq!(underside.cell.y, base + 16);
        assert_eq!(underside.normal, [0, -1, 0]);
    }
    #[test]
    fn negative_grid_and_local_precision() {
        assert_eq!(
            Cell::from_meters([-0.001, -0.0625, -0.062501]),
            Cell {
                x: -1,
                y: -1,
                z: -2
            }
        );
        for sign in [-1, 1] {
            let base = Cell {
                x: sign * 1_600_000,
                y: 0,
                z: -sign * 1_600_000,
            };
            for dx in -10..10 {
                let c = Cell {
                    x: base.x + dx,
                    y: 3,
                    z: base.z - 7,
                };
                assert_eq!(Cell::from_meters(c.center_m()), c);
                assert_eq!(
                    LocalOrigin(base).center_relative_m(c),
                    [(dx as f32 + 0.5) / 16.0, 3.5 / 16.0, -6.5 / 16.0]
                );
            }
        }
    }
    #[test]
    fn source_edits_and_snapshot_revisions() {
        let mut a = World::new(42);
        let mut b = a.clone();
        let cave = Cell::from_meters(CAVE_CENTER_M);
        assert_eq!(a.material(cave), Material::Air);
        assert_eq!(
            a.material(Cell::from_meters([4.0, 4.1, -1.5])),
            Material::Wood
        );
        let h = a.height_m(-3.0, 2.0);
        assert!((8.0..11.0).contains(&h));
        assert_eq!(
            a.material(Cell::from_meters([-3.0, h - voxel_size(), 2.0])),
            Material::Grass
        );
        a.set(cave, Material::Stone);
        b.set(cave, Material::Wood);
        assert_ne!(a.revision(), b.revision());
        assert_eq!(a.material(cave), Material::Stone);
        assert_eq!(b.material(cave), Material::Wood);
        let r = a.revision();
        a.set(cave, Material::Stone);
        assert_eq!(a.revision(), r);
        a.set(cave, Material::Air);
        assert_eq!(a.material(cave), Material::Air);
        for x in -50..50 {
            let c = Cell {
                x: x * 37,
                y: 40,
                z: x * 23,
            };
            assert_eq!(World::new(42).material(c), World::new(42).material(c));
        }
    }
    #[test]
    fn ray_boundary_ties_and_invalid_inputs() {
        let mut w = World::new(0);
        let p = Cell {
            x: 0,
            y: 1600,
            z: 0,
        };
        w.set(p, Material::Wood);
        let hit = raycast(
            &w,
            [-voxel_size(), 100.03125, 0.03125],
            [2.0, 0.0, 0.0],
            1.0,
        )
        .unwrap();
        assert_eq!(hit.cell, p);
        assert_eq!(hit.normal, [-1, 0, 0]);
        assert_eq!(hit.distance, voxel_size());
        assert!(raycast(
            &w,
            [-voxel_size(), 100.03125, 0.03125],
            [1.0, 0.0, 0.0],
            voxel_size()
        )
        .is_some());
        assert!(raycast(
            &w,
            [-voxel_size(), 100.03125, 0.03125],
            [1.0, 0.0, 0.0],
            voxel_size() / 2.0
        )
        .is_none());
        assert!(raycast(&w, [0.0, 100.03125, 0.03125], [-1.0, 0.0, 0.0], 0.0).is_none());
        assert_eq!(
            raycast(&w, [0.0, 100.03125, 0.03125], [1.0, 0.0, 0.0], 0.0)
                .unwrap()
                .cell,
            p
        );
        let mut corner = World::new(0);
        corner.set(
            Cell {
                x: 1,
                y: 1600,
                z: 0,
            },
            Material::Stone,
        );
        corner.set(
            Cell {
                x: 1,
                y: 1601,
                z: 0,
            },
            Material::Wood,
        );
        let h = raycast(&corner, [0.03125, 100.03125, 0.03125], [1.0, 1.0, 0.0], 1.0).unwrap();
        assert_eq!(h.material, Material::Wood);
        assert_eq!(h.normal, [-1, 0, 0]);
        for (o, d, m) in [
            ([f64::NAN, 0.0, 0.0], [1.0, 0.0, 0.0], 1.0),
            ([0.0; 3], [0.0; 3], 1.0),
            ([0.0; 3], [f64::INFINITY, 0.0, 0.0], 1.0),
            ([0.0; 3], [1.0, 0.0, 0.0], -1.0),
        ] {
            assert!(raycast(&w, o, d, m).is_none());
        }
    }
    #[test]
    fn cave_through_ray_and_far_edit() {
        let mut w = World::new(42);
        assert!(raycast(&w, [-3.0, 3.0, -10.0], [0.0, 0.0, 1.0], 24.0).is_none());
        let far = Cell::from_meters([100_000.0, 100.0, -100_000.0]);
        w.set(far, Material::Wood);
        let center = far.center_m();
        let start = [center[0] - 1.0, center[1], center[2]];
        let hit = raycast(&w, start, [1.0, 0.0, 0.0], 2.0).unwrap();
        assert_eq!(hit.cell, far);
        assert_eq!(hit.distance, 1.0 - voxel_size() / 2.0);
    }
    fn box_distance(o: [f64; 3], d: [f64; 3], lo: [f64; 3], hi: [f64; 3]) -> Option<f64> {
        let n = d.iter().map(|x| x * x).sum::<f64>().sqrt();
        let mut enter = 0.0_f64;
        let mut exit = 10.0_f64;
        for i in 0..3 {
            if d[i] == 0.0 {
                if o[i] < lo[i] || o[i] >= hi[i] {
                    return None;
                }
            } else {
                let a = (lo[i] - o[i]) * n / d[i];
                let b = (hi[i] - o[i]) * n / d[i];
                enter = enter.max(a.min(b));
                exit = exit.min(a.max(b));
            }
        }
        (enter < exit).then_some(enter)
    }
    #[test]
    fn dda_matches_independent_box_oracle() {
        let mut w = World::new(7);
        for x in -3..4 {
            for y in 1600..1605 {
                for z in -2..3 {
                    w.set(Cell { x, y, z }, Material::Wood);
                }
            }
        }
        let lo = [-3.0 / 16.0, 100.0, -2.0 / 16.0];
        let hi = [4.0 / 16.0, 100.0 + 5.0 / 16.0, 3.0 / 16.0];
        let mut state = 19_u64;
        for _ in 0..500 {
            let mut rnd = || {
                state = state.wrapping_mul(6364136223846793005).wrapping_add(1);
                ((state >> 32) as f64 / u32::MAX as f64) * 2.0 - 1.0
            };
            let o = [rnd(), 100.15 + rnd(), rnd()];
            let d = [rnd(), rnd(), rnd()];
            let expected = box_distance(o, d, lo, hi);
            let got = raycast(&w, o, d, 10.0);
            assert_eq!(
                got.is_some(),
                expected.is_some(),
                "origin={o:?} direction={d:?}"
            );
            if let (Some(g), Some(e)) = (got, expected) {
                assert!((g.distance - e).abs() < 1e-10, "{g:?} vs {e}");
            }
        }
    }
}
