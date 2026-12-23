//! Structural support and persistent ownership of cut native flora instances.
use crate::{
    module_flora::{self, templates},
    vegetation::{self, PlantModel, PlantRecord, PlantVoxel, Species},
    Cell, Material, World,
};
use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::sync::{Arc, OnceLock};

#[derive(Debug)]
pub struct DetachedVoxelBody {
    /// Cell on the freed body nearest the new fracture.
    pub pivot: Cell,
    /// World-space native geometry with the original model pigments.
    pub voxels: Vec<PlantVoxel>,
    /// Standing root, native template and quarter-turn, for renderer pigments.
    pub module: Option<(Cell, usize, u8)>,
}

pub type DetachedTree = DetachedVoxelBody;

pub(crate) type Key = (Cell, usize, u8);
pub(crate) type TreeMasks = BTreeMap<Key, TreeMask>;

/// Only applies to occupied cells of the identified template. A level cut is
/// one integer, while irregular splinters and branch cuts carry exceptions.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct TreeMask {
    pub from_y: i32,
    pub exceptions: Vec<u32>,
}

fn pack(c: Cell) -> u32 {
    debug_assert!([c.x, c.y, c.z]
        .into_iter()
        .all(|v| (-512..512).contains(&v)));
    (((c.x + 512) << 20) | ((c.y + 512) << 10) | (c.z + 512)) as u32
}

impl TreeMask {
    /// Test an occupied, model-local voxel against the standing geometry.
    pub fn removes(&self, c: Cell) -> bool {
        (c.y >= i64::from(self.from_y)) ^ self.exceptions.binary_search(&pack(c)).is_ok()
    }

    fn from_cells(model: &PlantModel, removed: &[bool]) -> Self {
        // Moving the dividing plane up one layer reverses the default for
        // exactly that layer. Choose the plane with the fewest exceptions.
        let mut layers = vec![0i32; (model.max.y - model.min.y) as usize];
        let mut mismatches = 0;
        for (v, &gone) in model.voxels.iter().zip(removed) {
            layers[(v.cell.y - model.min.y) as usize] += if gone { 1 } else { -1 };
            mismatches += i32::from(!gone);
        }
        let mut best = (mismatches, model.min.y);
        for (i, change) in layers.into_iter().enumerate() {
            mismatches += change;
            if mismatches < best.0 {
                best = (mismatches, model.min.y + i as i64 + 1);
            }
        }
        let exceptions = model
            .voxels
            .iter()
            .zip(removed)
            .filter_map(|(v, &gone)| ((v.cell.y >= best.1) != gone).then(|| pack(v.cell)))
            .collect();
        Self {
            from_y: best.1 as i32,
            exceptions,
        }
    }
}

// Stable save tags for the separately generated, per-seed legacy flora.
const LEGACY_GRASS: usize = 240;
const LEGACY_FLOWER: usize = 241;
const LEGACY_TREE: usize = 242;

fn legacy_tag(species: Species) -> usize {
    match species {
        Species::Grass => LEGACY_GRASS,
        Species::Edelweiss => LEGACY_FLOWER,
        Species::Rowan => LEGACY_TREE,
    }
}

fn plant_model(kind: usize, record: &PlantRecord) -> Cow<'static, Arc<PlantModel>> {
    if kind < module_flora::TEMPLATE_COUNT {
        Cow::Borrowed(&templates()[kind])
    } else {
        Cow::Owned(vegetation::model_for(record))
    }
}

fn plant_cell(kind: usize, model: &PlantModel, cell: Cell) -> Option<PlantVoxel> {
    if kind < module_flora::TEMPLATE_COUNT {
        module_flora::template_voxel(kind, cell)
    } else {
        model.voxel(cell)
    }
}

// Stone and wood carry the load in mixed templates. Meadows without woody
// stems grow as individual face-connected leaf/flower clumps on the substrate.
fn carries_load(kind: usize, material: Material) -> bool {
    static SOFT: [OnceLock<bool>; module_flora::TEMPLATE_COUNT] =
        [const { OnceLock::new() }; module_flora::TEMPLATE_COUNT];
    if kind >= LEGACY_GRASS {
        return kind != LEGACY_TREE || material.is_blocking();
    }
    material.is_blocking()
        || *SOFT[kind].get_or_init(|| {
            templates()[kind]
                .voxels
                .iter()
                .all(|v| !v.material.is_blocking())
        })
}

fn adjacent(c: Cell) -> [Cell; 6] {
    [
        Cell { x: c.x - 1, ..c },
        Cell { x: c.x + 1, ..c },
        Cell { y: c.y - 1, ..c },
        Cell { y: c.y + 1, ..c },
        Cell { z: c.z - 1, ..c },
        Cell { z: c.z + 1, ..c },
    ]
}

fn extend_cell_bounds((lo, hi): &mut (Cell, Cell), c: Cell) {
    lo.x = lo.x.min(c.x);
    lo.y = lo.y.min(c.y);
    lo.z = lo.z.min(c.z);
    hi.x = hi.x.max(c.x);
    hi.y = hi.y.max(c.y);
    hi.z = hi.z.max(c.z);
}

impl World {
    pub fn tree_masks(&self) -> impl ExactSizeIterator<Item = (Key, &TreeMask)> {
        self.tree_masks.iter().map(|(&key, mask)| (key, mask))
    }

    pub fn legacy_plant_mask(&self, record: &PlantRecord) -> Option<&TreeMask> {
        self.tree_masks
            .get(&(record.root, legacy_tag(record.species), record.rotation))
    }

    /// Seeded roots carrying a persisted native mask, for legacy grouped renderers.
    pub fn legacy_plant_masks(&self) -> impl Iterator<Item = (Cell, Species, u8, &TreeMask)> {
        self.tree_masks()
            .filter_map(|((root, kind, rotation), mask)| {
                let species = match kind {
                    LEGACY_TREE => Species::Rowan,
                    LEGACY_GRASS => Species::Grass,
                    LEGACY_FLOWER => Species::Edelweiss,
                    _ => return None,
                };
                Some((root, species, rotation, mask))
            })
    }

    /// Only seeded owners whose visible mask changed between snapshots. The
    /// common case (ordinary digging or fluid motion) shares the mask map.
    pub fn changed_legacy_plant_roots(&self, other: &Self) -> Vec<(Cell, Species)> {
        if Arc::ptr_eq(&self.tree_masks, &other.tree_masks) {
            return Vec::new();
        }
        let mut roots = BTreeSet::new();
        for (world, prior) in [(self, other), (other, self)] {
            for (root, species, rotation, mask) in world.legacy_plant_masks() {
                if prior.tree_masks.get(&(root, legacy_tag(species), rotation)) != Some(mask) {
                    roots.insert((root, species));
                }
            }
        }
        roots.into_iter().collect()
    }

    /// Stable renderer identity for grouped floor plants contributing to a tile.
    /// The input is the half-open cell rectangle. Native floor models extend
    /// at most eight cells beyond their seeded root.
    pub fn legacy_ground_mask_id(&self, min: [i64; 2], max: [i64; 2]) -> u64 {
        use std::hash::{Hash, Hasher};
        let mut hash = std::collections::hash_map::DefaultHasher::new();
        let mut edited = false;
        for (root, species, rotation, mask) in self.legacy_plant_masks() {
            if species != Species::Rowan
                && root.x >= min[0].saturating_sub(8)
                && root.x < max[0].saturating_add(8)
                && root.z >= min[1].saturating_sub(8)
                && root.z < max[1].saturating_add(8)
            {
                edited = true;
                (root, species, rotation, mask).hash(&mut hash);
            }
        }
        if edited {
            hash.finish().max(1)
        } else {
            0
        }
    }

    // During an asynchronous support search another strike may land on
    // wood now owned by the prepared body. Such a result must be retried,
    // even if another tree or terrain occupies the same cell underneath.
    pub(crate) fn newly_detached_at(&self, source: &World, at: Cell) -> bool {
        self.any_support_plant(at, false, |kind, record| {
            let key = (record.root, kind, record.rotation);
            let Some(mask) = self.tree_masks.get(&key) else { return false };
            let local = record.local_cell(at);
            let model = plant_model(kind, &record);
            mask.removes_in_model(local, &model)
                && !source
                    .tree_masks
                    .get(&key)
                    .is_some_and(|old| old.removes(local))
                && plant_cell(kind, &model, local).is_some()
        })
    }

    fn any_support_plant(
        &self,
        at: Cell,
        blocking_only: bool,
        mut test: impl FnMut(usize, PlantRecord) -> bool,
    ) -> bool {
        if self.module_flora_enabled() {
            return self
                .fbm_terrain()
                .is_some_and(|t| module_flora::nearby_plants(t, at).any(|(k, p)| test(k, p)));
        }
        let species = [Species::Rowan, Species::Grass, Species::Edelweiss];
        let count = if blocking_only { 1 } else { species.len() };
        for &species in &species[..count] {
            let r = if species == Species::Rowan {
                vegetation::MAX_PLANT_RADIUS_CELLS
            } else {
                8
            };
            for record in self.vegetation_records_species(
                [at.x - r, at.z - r],
                [at.x + r + 1, at.z + r + 1],
                species,
            ) {
                let local = record.local_cell(at);
                let (radius, height) = record.extent_cells();
                if (-1..=height).contains(&local.y)
                    && local.x.abs() <= radius
                    && local.z.abs() <= radius
                    && test(legacy_tag(species), record)
                {
                    return true;
                }
            }
        }
        false
    }

    pub(crate) fn standing_module_voxel(&self, c: Cell, blocking: bool) -> Option<PlantVoxel> {
        let terrain = self.fbm_terrain()?;
        if self.tree_masks.is_empty() && self.edits.is_empty() {
            return module_flora::voxel(terrain, c, blocking);
        }
        self.module_model_voxel(terrain, c, blocking).or_else(|| {
            if blocking {
                return None;
            }
            let col = terrain.column_cells(c.x, c.z);
            self.rooted_grass(c, terrain, col)
                .map(|material| PlantVoxel {
                    cell: c,
                    material,
                    color: material.color(),
                })
        })
    }

    fn module_model_voxel(
        &self,
        terrain: &crate::FbmTerrain,
        c: Cell,
        blocking: bool,
    ) -> Option<PlantVoxel> {
        module_flora::model_voxel_masked(terrain, c, blocking, |record, kind, local| {
            self.tree_masks
                .get(&(record.root, kind, record.rotation))
                .is_some_and(|mask| mask.removes(local))
        })
    }

    /// Visit actual downward contacts of a blocking plant component. A load
    /// resting on a fallen log or branch can follow it to the soil. Each
    /// component must ultimately reach a separate rooted terrain span.
    pub(crate) fn visit_module_footings(
        &self,
        at: Cell,
        visited: &mut HashMap<Key, HashSet<Cell>>,
        excluded: &impl Fn(Key, Cell) -> bool,
        mut anchored: impl FnMut(Cell) -> bool,
    ) -> bool {
        if !self.vegetation_enabled() || self.edits.contains_key(&at) {
            return false;
        }
        self.any_support_plant(at, true, |kind, record| {
            let model = plant_model(kind, &record);
            let key = (record.root, kind, record.rotation);
            let mask = self.tree_masks.get(&key);
            let available = |p| {
                plant_cell(kind, &model, p).is_some_and(|v| v.material.is_blocking())
                    && !mask.is_some_and(|m| m.removes(p))
                    && !self.edits.contains_key(&record.world_cell(p))
            };
            let start = record.local_cell(at);
            if !available(start) || excluded(key, start) {
                return false;
            }
            let seen = visited.entry(key).or_default();
            if !seen.insert(start) {
                return false;
            }
            let mut queue = vec![start];
            while let Some(p) = queue.pop() {
                let below = Cell { y: p.y - 1, ..p };
                if !available(below)
                    && (anchored(record.world_cell(below)) || anchored(record.world_cell(p)))
                {
                    return true;
                }
                // Descend first when searching for a root.
                let [west, east, down, up, north, south] = adjacent(p);
                for n in [up, west, east, north, south, down] {
                    if !seen.contains(&n) && available(n) && seen.insert(n) {
                        queue.push(n);
                    }
                }
            }
            false
        })
    }

    pub(crate) fn rooted_grass(
        &self,
        c: Cell,
        terrain: &crate::FbmTerrain,
        col: crate::terrain::TerrainColumn,
    ) -> Option<Material> {
        let material = module_flora::grass_material(c, terrain, col)?;
        self.grass_has_support(c, col.ground_top)
            .then_some(material)
    }

    fn grass_has_support(&self, c: Cell, ground_top: i64) -> bool {
        if !self.edits.is_empty() {
            for y in (ground_top - 1..c.y).rev() {
                if let Some(m) = self.edits.get(&Cell { y, ..c }) {
                    return m.is_blocking();
                }
            }
        }
        true
    }

    /// Call after committing the player's removed cells. Each connected piece
    /// changes ownership once. Placing wood into the cut later cannot reattach it.
    pub fn detach_cut_trees(&mut self, removed: &[Cell]) -> Vec<DetachedTree> {
        self.detach_affected_plants(removed, true)
    }

    pub(crate) fn detach_affected_plants(
        &mut self,
        removed: &[Cell],
        known_previous_support: bool,
    ) -> Vec<DetachedTree> {
        if let Some(atlas) = self.highlands_flora.as_ref() {
            // Reuse the support flood and crown ownership rules. These trees
            // have no legacy template ID, so publish ordinary native edits.
            let mut hits = BTreeMap::<Cell, (Cell, Vec<Cell>)>::new();
            for &cut in removed {
                if !self.edits.contains_key(&cut) { continue; }
                let above = Cell { y: cut.y.saturating_add(1), ..cut };
                for cell in [cut, above] {
                    let Some(root) = atlas.tree_root(cell) else { continue };
                    hits.entry(root).or_insert_with(|| (cell, Vec::new())).1.push(cut);
                    break;
                }
            }
            let mut pieces = Vec::new();
            for (root, (hit, cuts)) in hits {
                let Some(mut model) = atlas.tree_model(hit) else { continue };
                let record = PlantRecord {
                    root, rotation: 0, seed: self.seed, species: Species::Rowan, variant: 0,
                };
                // Buried template samples belong to the rock. Never carve
                // them out when a branch or trunk comes loose.
                model.voxels.retain(|v| !self.source(record.world_cell(v.cell)).is_blocking());
                let local: Vec<_> = cuts.into_iter().map(|p| record.local_cell(p)).collect();
                if let Some((bodies, _)) = split_tree(self, &record, LEGACY_TREE, &model, &local, None) {
                    pieces.extend(bodies);
                }
            }
            self.replay_terrain_edits(pieces.iter().flat_map(|body| body.voxels.iter())
                .map(|v| (v.cell, Material::Air)));
            return pieces;
        }
        if !self.vegetation_enabled() || removed.is_empty() {
            return Vec::new();
        }
        let mut candidates = BTreeMap::<Key, (PlantRecord, Vec<Cell>, bool)>::new();
        for &cut in removed {
            if !self.edits.contains_key(&cut) {
                continue;
            }
            self.any_support_plant(cut, false, |kind, record| {
                let model = plant_model(kind, &record);
                let local = record.local_cell(cut);
                let key = (record.root, kind, record.rotation);
                let mask = self.tree_masks.get(&key);
                let standing =
                    |p| plant_cell(kind, &model, p).filter(|_| !mask.is_some_and(|m| m.removes(p)));
                let cut_tissue = standing(local);
                let cut_support = cut_tissue.is_some_and(|v| carries_load(kind, v.material));
                let above = Cell {
                    y: local.y + 1,
                    ..local
                };
                if cut_tissue.is_some()
                    || (standing(above).is_some_and(|v| carries_load(kind, v.material))
                        && !self.edits.contains_key(&record.world_cell(above)))
                {
                    let entry = candidates
                        .entry(key)
                        .or_insert_with(|| (record, Vec::new(), false));
                    entry.1.push(local);
                    // Removing the substrate beneath a root may leave the whole
                    // wood graph connected while losing its last terrain contact.
                    entry.2 |= !cut_support || self.source(cut).is_blocking();
                }
                false
            });
        }
        let mut pieces = Vec::new();
        for (key, (record, cuts, dug_support)) in candidates {
            let previous = self.tree_masks.get(&key);
            let model = plant_model(key.1, &record);
            if known_previous_support
                && !dug_support
                && local_bridge_survives(self, &record, key.1, &model, &cuts, previous)
            {
                continue;
            }
            let Some((mut released, mask)) =
                split_tree(self, &record, key.1, &model, &cuts, previous)
            else {
                continue;
            };
            Arc::make_mut(&mut self.tree_masks).insert(key, mask);
            pieces.append(&mut released);
        }
        if !pieces.is_empty() {
            self.bump_revision();
        }
        if self.module_flora_enabled() {
            self.detach_ground_cover(removed, &mut pieces);
        }
        pieces
    }

    fn detach_ground_cover(&mut self, removed: &[Cell], pieces: &mut Vec<DetachedTree>) {
        let Some(terrain) = self.fbm_terrain() else {
            return;
        };
        let mut columns = BTreeMap::new();
        for &p in removed {
            if self.edits.get(&p).is_some_and(|m| !m.is_blocking()) {
                columns.entry((p.x, p.z)).or_insert_with(Vec::new).push(p.y);
            }
        }
        let mut tombstones = Vec::new();
        for ((x, z), cuts) in columns {
            let col = terrain.column_cells(x, z);
            let Some(lowest) = cuts
                .into_iter()
                .filter(|&y| {
                    y >= col.ground_top - 1 && y < col.ground_top + module_flora::GRASS_HEIGHT
                })
                .min()
            else {
                continue;
            };
            let (height, flower) = module_flora::grass(terrain, x, z, col);
            let end = col.ground_top + height;
            let mut voxels = Vec::new();
            for y in lowest + 1..end {
                let cell = Cell { x, y, z };
                if self.edits.contains_key(&cell)
                    || self.grass_has_support(cell, col.ground_top)
                    || self.module_model_voxel(terrain, cell, false).is_some()
                {
                    continue;
                }
                let material = if flower && y + 1 == end {
                    Material::Flower
                } else {
                    Material::Leaf
                };
                voxels.push(PlantVoxel {
                    cell,
                    material,
                    color: material.color(),
                });
                tombstones.push((cell, Material::Air));
            }
            if let Some(first) = voxels.first() {
                pieces.push(DetachedTree {
                    pivot: first.cell,
                    voxels,
                    module: None,
                });
            }
        }
        // The substrate edit already hides the blade from rooted_grass. Store
        // exactly these small removed segments so rebuilding the substrate
        // cannot regenerate them.
        if !tombstones.is_empty() {
            self.replay_terrain_edits(tombstones);
        }
    }
}

// A notch is usually only a few voxels. If every surviving woody neighbor of
// the cut is still joined locally, removing these cells cannot split the
// original wood graph. Stop early, without walking or allocating the canopy.
fn local_bridge_survives(
    world: &World,
    record: &PlantRecord,
    kind: usize,
    model: &PlantModel,
    cuts: &[Cell],
    mask: Option<&TreeMask>,
) -> bool {
    let material = |local| {
        if world.edits.contains_key(&record.world_cell(local))
            || mask.is_some_and(|m| m.removes_in_model(local, model))
        {
            return None;
        }
        plant_cell(kind, model, local).map(|v| v.material)
    };
    let mut border = BTreeSet::new();
    for &c in cuts {
        let w = record.world_cell(c);
        if world
            .column(w.x, w.z)
            .material_without_fluid(w.y - 1)
            .is_blocking()
        {
            return false;
        }
        for n in adjacent(c) {
            match material(n) {
                Some(m) if carries_load(kind, m) => {
                    border.insert(n);
                }
                Some(_) => return false, // loose foliage also needs ownership
                None => {}
            }
        }
    }
    let Some(&start) = border.first() else {
        return false;
    };
    let lo_y = cuts.iter().map(|c| c.y).min().unwrap() - 2;
    let hi_y = cuts.iter().map(|c| c.y).max().unwrap() + 2;
    let mut visited = HashSet::from([start]);
    let mut queue = vec![start];
    let mut head = 0;
    while head < queue.len() {
        let c = queue[head];
        head += 1;
        border.remove(&c);
        if border.is_empty() {
            return true;
        }
        // This limit only selects the full exact algorithm when the witness
        // path is long. It cannot classify a component as supported.
        if visited.len() > 2048 {
            return false;
        }
        for n in adjacent(c) {
            if (lo_y..=hi_y).contains(&n.y)
                && !visited.contains(&n)
                && material(n).is_some_and(|m| carries_load(kind, m))
                && visited.insert(n)
            {
                queue.push(n);
            }
        }
    }
    false
}

impl TreeMask {
    fn removes_in_model(&self, c: Cell, model: &PlantModel) -> bool {
        c.x >= model.min.x
            && c.x < model.max.x
            && c.y >= model.min.y
            && c.y < model.max.y
            && c.z >= model.min.z
            && c.z < model.max.z
            && self.removes(c)
    }
}

const LEAF: u32 = 1;
const SUPPORT: u32 = 2;
const STANDING: u32 = 3;
const FIRST_PIECE: u32 = 4;

// A padded dense scratch grid is local to the one severed template. It holds
// occupancy, flood labels and a one-cell border, independent of world position.
struct Grid {
    min: Cell,
    yz: usize,
    z: usize,
    cells: Vec<u32>,
}

impl Grid {
    fn new(model: &PlantModel) -> Self {
        let z = (model.max.z - model.min.z + 2) as usize;
        let yz = (model.max.y - model.min.y + 2) as usize * z;
        Self {
            min: model.min,
            yz,
            z,
            cells: vec![0; yz * (model.max.x - model.min.x + 2) as usize],
        }
    }
    fn id(&self, c: Cell) -> usize {
        (c.x - self.min.x + 1) as usize * self.yz
            + (c.y - self.min.y + 1) as usize * self.z
            + (c.z - self.min.z + 1) as usize
    }
    fn local(&self, i: usize) -> Cell {
        Cell {
            x: (i / self.yz) as i64 + self.min.x - 1,
            y: (i % self.yz / self.z) as i64 + self.min.y - 1,
            z: (i % self.z) as i64 + self.min.z - 1,
        }
    }
    fn neighbors(&self, i: usize) -> [usize; 6] {
        [
            i - self.yz,
            i + self.yz,
            i - self.z,
            i + self.z,
            i - 1,
            i + 1,
        ]
    }
    fn flood(&mut self, start: usize, old: u32, new: u32, queue: &mut Vec<usize>) {
        queue.clear();
        self.cells[start] = new;
        queue.push(start);
        let mut head = 0;
        while head < queue.len() {
            for n in self.neighbors(queue[head]) {
                if self.cells[n] == old {
                    self.cells[n] = new;
                    queue.push(n);
                }
            }
            head += 1;
        }
    }
}

fn split_tree(
    world: &World,
    record: &PlantRecord,
    kind: usize,
    model: &PlantModel,
    cuts: &[Cell],
    previous: Option<&TreeMask>,
) -> Option<(Vec<DetachedTree>, TreeMask)> {
    let mut grid = Grid::new(model);
    let mut gone = vec![false; model.voxels.len()];
    for (i, v) in model.voxels.iter().enumerate() {
        let id = grid.id(v.cell);
        gone[i] = previous.is_some_and(|m| m.removes(v.cell));
        if !gone[i] {
            grid.cells[id] = if carries_load(kind, v.material) {
                SUPPORT
            } else {
                LEAF
            };
        }
    }
    // Spatially query sparse world overrides once. A late-game cut must not
    // look up every canopy leaf in the entire terrain edit map.
    let a = record.world_cell(model.min);
    let b = record.world_cell(Cell {
        x: model.max.x - 1,
        y: model.max.y - 1,
        z: model.max.z - 1,
    });
    let min = Cell {
        x: a.x.min(b.x),
        y: a.y,
        z: a.z.min(b.z),
    };
    let max = Cell {
        x: a.x.max(b.x) + 1,
        y: b.y + 1,
        z: a.z.max(b.z) + 1,
    };
    for p in world.edit_cells_in_bounds(min, max) {
        if world.edits.contains_key(&p) {
            let id = grid.id(record.local_cell(p));
            grid.cells[id] = 0;
        }
    }
    let mut pivots = Vec::new();
    let mut queue = Vec::new();
    let mut columns = HashMap::new();
    for &cut in cuts {
        for n in grid.neighbors(grid.id(cut)) {
            if grid.cells[n] != SUPPORT {
                continue;
            }
            let label = FIRST_PIECE + pivots.len() as u32;
            grid.flood(n, SUPPORT, label, &mut queue);
            // Test downward contacts against actual edited terrain. A tree on
            // a slope can have multiple anchors and uneven embedded roots.
            let mut footings = crate::structural_support::SupportSearch::default();
            let excluded = |key, p| {
                key == (record.root, kind, record.rotation) && grid.cells[grid.id(p)] == label
            };
            let anchored = queue.iter().any(|&id| {
                if grid.cells[id - grid.z] == label {
                    return false;
                }
                let p = record.world_cell(grid.local(id));
                let col = columns
                    .entry((p.x, p.z))
                    .or_insert_with(|| world.column(p.x, p.z));
                [p.y - 1, p.y].into_iter().any(|y| {
                    col.material_without_fluid(y).is_blocking()
                        && footings.grounded_at(world, Cell { y, ..p }, &excluded)
                })
            });
            if anchored {
                for &id in &queue {
                    grid.cells[id] = STANDING;
                }
            } else {
                pivots.push(record.world_cell(grid.local(n)));
            }
        }
    }
    let cuts_touch_leaves = cuts.iter().any(|&p| {
        grid.neighbors(grid.id(p))
            .into_iter()
            .any(|n| grid.cells[n] == LEAF)
    });
    if pivots.is_empty() && !cuts_touch_leaves {
        return None;
    }

    // Propagate ownership outwards from living wood over leaf faces. Foliage
    // can follow a severed limb but cannot conduct structural load between limbs.
    queue.clear();
    let mut highest_standing = i64::MIN;
    let mut lowest_leaf = i64::MAX;
    for v in &model.voxels {
        let i = grid.id(v.cell);
        match grid.cells[i] {
            LEAF => {
                lowest_leaf = lowest_leaf.min(v.cell.y);
            }
            SUPPORT | STANDING => {
                grid.cells[i] = STANDING;
                highest_standing = highest_standing.max(v.cell.y);
            }
            _ => {}
        }
    }
    let entire_crown =
        pivots.len() == 1 && highest_standing.saturating_add(1) < lowest_leaf && !cuts_touch_leaves;
    if !entire_crown {
        for v in &model.voxels {
            let i = grid.id(v.cell);
            if grid.cells[i] >= STANDING && grid.neighbors(i).iter().any(|&n| grid.cells[n] == LEAF)
            {
                queue.push(i);
            }
        }
        let mut head = 0;
        while head < queue.len() {
            let i = queue[head];
            for n in grid.neighbors(i) {
                if grid.cells[n] == LEAF {
                    grid.cells[n] = grid.cells[i];
                    queue.push(n);
                }
            }
            head += 1;
        }
        // Canopy fragments whose last attachment was among the cut cells.
        for &cut in cuts {
            for n in grid.neighbors(grid.id(cut)) {
                if grid.cells[n] == LEAF {
                    grid.flood(n, LEAF, FIRST_PIECE + pivots.len() as u32, &mut queue);
                    pivots.push(record.world_cell(grid.local(n)));
                }
            }
        }
    }
    if pivots.is_empty() {
        return None;
    }
    let mut pieces: Vec<_> = pivots
        .into_iter()
        .map(|pivot| DetachedTree {
            pivot,
            voxels: Vec::new(),
            module: (kind < module_flora::TEMPLATE_COUNT).then_some((record.root, kind, record.rotation)),
        })
        .collect();
    for (index, &voxel) in model.voxels.iter().enumerate() {
        let mut label = grid.cells[grid.id(voxel.cell)];
        if entire_crown && label == LEAF {
            label = FIRST_PIECE;
        }
        if label >= FIRST_PIECE {
            gone[index] = true;
            pieces[(label - FIRST_PIECE) as usize]
                .voxels
                .push(PlantVoxel {
                    cell: record.world_cell(voxel.cell),
                    ..voxel
                });
        }
    }
    Some((pieces, TreeMask::from_cells(model, &gone)))
}

/// Serialized alongside terrain overrides. The procedural template is already
/// part of world source identity, so its cells and pigments need no copies.
#[derive(Debug, Default)]
pub struct TreeHistory(TreeMasks, bool, Vec<crate::terrain_edits::Cavity>);
const SEEDED_PLANT_HISTORY: &[u8; 8] = b"FVFELL03";
const HISTORY: &[u8; 8] = b"FVFELL02";
const GROUPED_UNDERSTORY_HISTORY: &[u8; 8] = b"FVFELL01";

impl World {
    pub fn write_tree_history(&self, bytes: &mut Vec<u8>) {
        if !self.edits.cavities.is_empty() {
            bytes.extend(b"FVVOID01");
            bytes.extend(self.seed().to_le_bytes());
            bytes.extend((self.edits.cavities.len() as u64).to_le_bytes());
            for c in self.edits.cavities.iter() {
                for n in [c.x, c.z, c.low, c.high] {
                    bytes.extend(n.to_le_bytes());
                }
            }
        }
        let seeded = self.legacy_plant_masks().next().is_some()
            || (self.vegetation_enabled()
                && !self.module_flora_enabled()
                && !self.edits.is_empty());
        if self.tree_masks.is_empty() && !seeded {
            return;
        }
        bytes.extend(if seeded {
            SEEDED_PLANT_HISTORY
        } else {
            HISTORY
        });
        bytes.extend(self.seed().to_le_bytes());
        bytes.extend((self.tree_masks.len() as u32).to_le_bytes());
        for ((root, kind, rotation), mask) in self.tree_masks.iter() {
            for v in [root.x, root.y, root.z] {
                bytes.extend(v.to_le_bytes());
            }
            bytes.push(*kind as u8);
            bytes.push(*rotation);
            bytes.extend(mask.from_y.to_le_bytes());
            bytes.extend((mask.exceptions.len() as u32).to_le_bytes());
            for &p in &mask.exceptions {
                bytes.extend(p.to_le_bytes());
            }
        }
    }

    pub fn read_tree_history<'a>(
        &self,
        bytes: &'a [u8],
    ) -> Result<(TreeHistory, &'a [u8]), &'static str> {
        let mut cavities = Vec::new();
        let mut bytes = bytes;
        if let Some(mut tail) = bytes.strip_prefix(b"FVVOID01") {
            if u64::from_le_bytes(take(&mut tail)?) != self.seed() {
                return Err("cavity seed mismatch");
            }
            let count = u64::from_le_bytes(take(&mut tail)?);
            if count == 0 || count > (tail.len() / 32) as u64 {
                return Err("truncated cavity history");
            }
            for _ in 0..count {
                let mut coord = || Ok::<_, &'static str>(i64::from_le_bytes(take(&mut tail)?));
                let c = crate::terrain_edits::Cavity { x:coord()?, z:coord()?, low:coord()?, high:coord()? };
                if c.low >= c.high || c.high.abs_diff(c.low) > 65536
                    || [c.x,c.z,c.low,c.high].iter().any(|v| v.unsigned_abs() >= 1 << 48)
                    || cavities.last().is_some_and(|a: &crate::terrain_edits::Cavity|
                        *a >= c || ((a.x,a.z) == (c.x,c.z) && a.high >= c.low)) {
                    return Err("invalid cavity history");
                }
                cavities.push(c);
            }
            bytes = tail;
        }
        let legacy = bytes.starts_with(GROUPED_UNDERSTORY_HISTORY);
        let seeded = bytes.starts_with(SEEDED_PLANT_HISTORY);
        let version = if seeded {
            SEEDED_PLANT_HISTORY
        } else if legacy {
            GROUPED_UNDERSTORY_HISTORY
        } else {
            HISTORY
        };
        let Some(mut rest) = bytes.strip_prefix(version) else {
            return Ok((TreeHistory(TreeMasks::default(), true, cavities), bytes));
        };
        let mut old_models = HashMap::new();
        fn take<const N: usize>(rest: &mut &[u8]) -> Result<[u8; N], &'static str> {
            let (v, tail) = rest
                .split_first_chunk::<N>()
                .ok_or("truncated felled tree history")?;
            *rest = tail;
            Ok(*v)
        }
        if u64::from_le_bytes(take(&mut rest)?) != self.seed() {
            return Err("felled tree world seed mismatch");
        }
        let count = u32::from_le_bytes(take(&mut rest)?) as usize;
        if count > rest.len() / 34 {
            return Err("invalid felled tree count");
        }
        let mut masks = BTreeMap::new();
        for _ in 0..count {
            let root = Cell {
                x: i64::from_le_bytes(take(&mut rest)?),
                y: i64::from_le_bytes(take(&mut rest)?),
                z: i64::from_le_bytes(take(&mut rest)?),
            };
            let [kind, rotation] = take(&mut rest)?;
            let kind = usize::from(kind);
            let from_y = i32::from_le_bytes(take(&mut rest)?);
            let n = u32::from_le_bytes(take(&mut rest)?) as usize;
            if (kind >= module_flora::TEMPLATE_COUNT
                && (!seeded || !(LEGACY_GRASS..=LEGACY_TREE).contains(&kind)))
                || rotation >= 4
                || !(-512..=512).contains(&from_y)
                || n > rest.len() / 4
            {
                return Err("invalid felled tree mask");
            }
            let mut exceptions = Vec::with_capacity(n);
            for _ in 0..n {
                let key = u32::from_le_bytes(take(&mut rest)?);
                if key >= 1 << 30 || exceptions.last().is_some_and(|&prev| prev >= key) {
                    return Err("invalid felled tree exception");
                }
                exceptions.push(key);
            }
            let mut mask = TreeMask { from_y, exceptions };
            if legacy {
                if let Some(old) = old_models
                    .entry(kind)
                    .or_insert_with(|| module_flora::understory_model(kind, true))
                {
                    // Keep standing cells only where both source generations
                    // had plant tissue, and retain every explicit previous cut.
                    let model = &templates()[kind];
                    let gone: Vec<_> = model
                        .voxels
                        .iter()
                        .map(|v| mask.removes(v.cell) || old.voxel(v.cell).is_none())
                        .collect();
                    mask = TreeMask::from_cells(model, &gone);
                }
            }
            if masks.insert((root, kind, rotation), mask).is_some() {
                return Err("duplicate felled tree");
            }
        }
        Ok((TreeHistory(masks, !seeded, cavities), rest))
    }

    /// Replay the saved static archive and return real plant edits that an older
    /// seeded-flora save could not have checked. Callers persist these addresses
    /// in the ordinary deferred support queue until the transfer is committed.
    pub fn restore_terrain_and_tree_history(
        &mut self,
        history: TreeHistory,
        edits: impl IntoIterator<Item = (Cell, Material)>,
    ) -> Vec<Cell> {
        let check = history.1 && self.vegetation_enabled() && !self.module_flora_enabled();
        self.restore_tree_history(history);
        self.replay_terrain_edits(edits);
        if !check || self.edits.is_empty() {
            return Vec::new();
        }
        self.historical_seeded_plant_cuts()
    }

    fn historical_seeded_plant_cuts(&self) -> Vec<Cell> {
        // One pass over saved addresses bounds placement work to edited regions.
        // Group by native 16 m placement page. Duplicated pages and models in a
        // contiguous mine or basin are examined just once.
        let seed_height = self
            .fbm_terrain()
            .filter(|t| t.params().recipe == crate::FbmRecipe::Eroded)
            .map(|t| {
                let [lo, hi] = crate::summary::fbm_height_envelope(t);
                let edge = crate::voxel_size();
                // Native local detail, two buried root cells, the substrate, and
                // outward quantization. Vegetation sits on the terrain column.
                let pad = crate::native_lattice::detail::HEIGHT_LIMIT + 4;
                ((lo / edge).floor() as i64).saturating_sub(pad)
                    ..=((hi / edge).ceil() as i64)
                        .saturating_add(pad + vegetation::MAX_PLANT_HEIGHT_CELLS)
            });
        let mut pages = BTreeMap::new();
        for &c in self.edits.keys() {
            if seed_height
                .as_ref()
                .is_some_and(|range| !range.contains(&c.y))
            {
                continue;
            }
            let k = (
                c.x.div_euclid(vegetation::TILE_SIZE_CELLS),
                c.z.div_euclid(vegetation::TILE_SIZE_CELLS),
            );
            extend_cell_bounds(pages.entry(k).or_insert((c, c)), c);
        }
        let mut visited = HashSet::new();
        let mut dirty = BTreeSet::new();
        for (lo, hi) in pages.into_values() {
            if !self.historical_page_reaches_flora(lo, hi) {
                continue;
            }
            for species in [Species::Rowan, Species::Grass, Species::Edelweiss] {
                let reach = if species == Species::Rowan {
                    vegetation::MAX_PLANT_RADIUS_CELLS
                } else {
                    8
                };
                let min = [lo.x.saturating_sub(reach), lo.z.saturating_sub(reach)];
                let max = [
                    hi.x.saturating_add(reach + 1),
                    hi.z.saturating_add(reach + 1),
                ];
                let records = if species == Species::Rowan {
                    self.vegetation_records_species(min, max, species)
                } else {
                    self.vegetation_ground_records_in(min, max, species)
                };
                for record in records {
                    let (_, h) = record.extent_cells();
                    if hi.y < record.root.y.saturating_sub(1)
                        || lo.y > record.root.y.saturating_add(h)
                        || !visited.insert((record.root, species, record.rotation))
                    {
                        continue;
                    }
                    self.gather_historical_plant_cuts(&record, &mut dirty);
                }
            }
        }
        dirty.into_iter().collect()
    }

    fn historical_page_reaches_flora(&self, lo: Cell, hi: Cell) -> bool {
        if let Some(t) = self.fbm_terrain().filter(|t| t.native_lattice_enabled()) {
            let reach = vegetation::MAX_PLANT_RADIUS_CELLS;
            let region = crate::affine_bounds::ColumnBox {
                min: [lo.x.saturating_sub(reach), lo.z.saturating_sub(reach)],
                size_cells: [
                    (hi.x - lo.x + 2 * reach + 1) as u32,
                    (hi.z - lo.z + 2 * reach + 1) as u32,
                ],
            };
            if let Some(bounds) =
                crate::affine_bounds::bound_native_height(t, region, Default::default())
            {
                let edge = crate::voxel_size();
                let bottom = (bounds.height_range[0] / edge).floor() as i64;
                let top = (bounds.height_range[1] / edge).ceil() as i64;
                return hi.y >= bottom.saturating_sub(3)
                    && lo.y <= top.saturating_add(vegetation::MAX_PLANT_HEIGHT_CELLS);
            }
        }
        true
    }

    fn gather_historical_plant_cuts(&self, record: &PlantRecord, dirty: &mut BTreeSet<Cell>) {
        let (r, h) = record.extent_cells();
        let species = record.species;
        let start = Cell {
            x: record.root.x.saturating_sub(r),
            y: record.root.y.saturating_sub(1),
            z: record.root.z.saturating_sub(r),
        };
        let end = Cell {
            x: record.root.x.saturating_add(r + 1),
            y: record.root.y.saturating_add(h + 1),
            z: record.root.z.saturating_add(r + 1),
        };
        let (edits, _) = self.indexed_edit_cells(
            [start.x, start.y, start.z].map(i128::from),
            [end.x, end.y, end.z].map(i128::from),
            false,
        );
        if edits.is_empty() {
            return;
        }

        // A lone old surface edit near a woodland crown usually
        // tests two cells. Materialize exactly its edited region
        // wherever the source provides an exact clipped recipe.
        let clipped = if species == Species::Rowan {
            let mut bounds = (edits[0], edits[0]);
            for e in &edits[1..] {
                extend_cell_bounds(&mut bounds, *e);
            }
            let (a, b) = bounds;
            let region = crate::volume_summary::CellBounds {
                min: a,
                max: Cell {
                    x: b.x.saturating_add(1),
                    y: b.y.saturating_add(2),
                    z: b.z.saturating_add(1),
                },
            };
            vegetation::clipped_woodland_voxels(record, region, &|| false)
        } else {
            None
        };
        let model;
        let voxels = if let Some(v) = &clipped {
            v.as_slice()
        } else {
            model = vegetation::model_for(record);
            &model.voxels
        };
        let tag = legacy_tag(species);
        let mask = self.legacy_plant_mask(record);
        let standing = |p| {
            let i = voxels.binary_search_by_key(&p, |v| v.cell).ok()?;
            (!mask.is_some_and(|m| m.removes(p))).then_some(voxels[i])
        };
        for c in edits {
            let local = record.local_cell(c);
            if standing(local).is_some()
                || (!self.edits[&c].is_blocking()
                    && standing(Cell {
                        y: local.y + 1,
                        ..local
                    })
                    .is_some_and(|v| carries_load(tag, v.material)))
            {
                dirty.insert(c);
            }
        }
    }

    pub fn restore_tree_history(&mut self, history: TreeHistory) {
        if history.2 != *self.edits.cavities {
            let endpoints: Vec<_> = history.2.iter().flat_map(|c| c.endpoints()).collect();
            self.apply_terrain_overrides(endpoints.into_iter().map(|p| (p, Material::Air)).collect());
            Arc::make_mut(&mut self.edits).cavities = Arc::new(history.2);
            self.bump_revision();
        }
        if history.0 != *self.tree_masks {
            self.tree_masks = Arc::new(history.0);
            self.bump_revision();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{FbmParams, FbmRecipe, FbmTerrain};
    use std::time::Instant;

    #[test]
    #[ignore = "cold historical restore across 48 km of native terrain"]
    fn historical_scattered_surface_edits_match_complete_original_plants() {
        let terrain = FbmTerrain::new(
            19,
            FbmParams {
                recipe: FbmRecipe::Eroded,
                ..Default::default()
            },
        )
        .unwrap()
        .with_native_detail();
        let mut world = World::from_fbm_terrain(terrain).with_vegetation();
        let archived: Vec<_> = (0..1000)
            .map(|n| {
                let (x, z) = (-95125 + n * 769, -124014 + n * 389);
                Cell {
                    x,
                    z,
                    y: world.column(x, z).ground_height_cells() - 1,
                }
            })
            .collect();
        // Exact indices from complete, unpruned source models for all
        // placements surrounding these 1,000 independently edited columns.
        let expected = [
            0, 8, 18, 32, 288, 296, 463, 487, 504, 512, 520, 535, 546, 562, 568, 601, 613, 615,
            623, 632, 799, 840, 858, 895, 938, 946, 980, 999,
        ]
        .map(|i| archived[i]);
        let (history, _) = world.read_tree_history(b"FVWATER3").unwrap();
        let start = Instant::now();
        let dirty = world.restore_terrain_and_tree_history(
            history,
            archived.into_iter().map(|c| (c, Material::Air)),
        );
        assert_eq!(dirty, expected);
        eprintln!(
            "1,000 scattered historical edits, {} contacts in {:?}",
            dirty.len(),
            start.elapsed()
        );
    }

    #[test]
    fn historical_wide_saw_cut_rechecks_an_unrooted_single_sided_edge() {
        let terrain = FbmTerrain::new(
            19,
            FbmParams {
                recipe: FbmRecipe::Eroded,
                ..Default::default()
            },
        )
        .unwrap()
        .with_native_detail();
        let (x, z) = (-95125, -124014);
        let mut world = World::from_fbm_terrain(terrain).with_vegetation();
        let rec = world.vegetation_records_species([x, z], [x + 1, z + 1], Species::Rowan)[0];
        let model = vegetation::model_for(&rec);
        let cuts = model
            .voxels
            .iter()
            .filter(|v| (19..=21).contains(&v.cell.y) && v.material == Material::Wood)
            .map(|v| (rec.world_cell(v.cell), Material::Air));
        let (history, _) = world.read_tree_history(b"FVWATER3").unwrap();
        let queue = world.restore_terrain_and_tree_history(history, cuts);
        let cut = queue
            .iter()
            .copied()
            .find(|&p| {
                p.y == rec.root.y + 21
                    && world.blocking_material(Cell { y: p.y + 1, ..p }) == Material::Wood
                    && adjacent(p)
                        .into_iter()
                        .filter(|&n| world.blocking_material(n) == Material::Wood)
                        .count()
                        == 1
            })
            .unwrap();
        // A certified walk from this single surviving woody face reaches the
        // whole crown, whose original footing is three carved layers away.
        let pieces = world.recheck_unsupported_voxels(&[cut]);
        assert!(pieces.iter().any(|b| b.voxels.len() > 90000));
        assert_eq!(
            world.blocking_material(Cell {
                y: cut.y + 1,
                ..cut
            }),
            Material::Air
        );
        assert!(world.recheck_unsupported_voxels(&queue).is_empty());
    }

    #[test]
    fn nonblocking_replacement_under_legacy_flower_releases_the_whole_plant() {
        use crate::{FbmParams, FbmRecipe, FbmTerrain};
        let terrain = FbmTerrain::new(
            19,
            FbmParams {
                recipe: FbmRecipe::Eroded,
                ..Default::default()
            },
        )
        .unwrap()
        .with_native_detail();
        let world = World::from_fbm_terrain(terrain).with_vegetation();
        let (x, z) = (-95166, -123933);
        // Select a real, unclipped plant. Recipe updates can move a root
        // without changing the support and mask contract being exercised.
        let plant = world
            .vegetation_records_species([x - 128, z - 128], [x + 128, z + 128], Species::Edelweiss)
            .into_iter()
            .find(|record| {
                let model = vegetation::model_for(record);
                model.voxels.len() > 1
                    && model
                        .voxels
                        .iter()
                        .all(|v| world.material(record.world_cell(v.cell)) == v.material)
            })
            .expect("a complete native flower in this meadow");
        let model = vegetation::model_for(&plant);
        let under = Cell {
            y: plant.root.y - 1,
            ..plant.root
        };
        let soil = world.material(under);
        assert!(soil.is_blocking());
        let standing = world.clone();
        for replacement in [Material::Water, Material::Leaf] {
            let mut world = standing.clone();
            world.set(under, replacement);
            let bodies = world.detach_unsupported_voxels(&[under]);
            let body = bodies
                .iter()
                .find(|b| b.voxels.iter().any(|v| v.cell == plant.root))
                .unwrap();
            assert_eq!(body.voxels.len(), model.voxels.len());
            let mut restored = world.clone();
            restored.set(under, soil);
            assert!(restored.detach_unsupported_voxels(&[under]).is_empty());
            assert_eq!(restored.material(plant.root), Material::Air);
            assert_eq!(restored.legacy_plant_mask(&plant).unwrap().from_y, 0);
        }
    }

    #[test]
    fn seeded_legacy_rowan_releases_its_crown_and_the_load_on_it() {
        use crate::{FbmParams, FbmRecipe, FbmTerrain};
        let source = FbmTerrain::new(
            19,
            FbmParams {
                recipe: FbmRecipe::Eroded,
                ..Default::default()
            },
        )
        .unwrap()
        .with_native_detail();
        let mut world = World::from_fbm_terrain(source).with_vegetation();
        let x = -95125;
        let z = -124014;
        let record = world.vegetation_records_species([x, z], [x + 1, z + 1], Species::Rowan)[0];
        let model = vegetation::model_for(&record);
        assert_eq!(record.seed, 3342916894117351893);
        let mut cut: Vec<_> = model
            .voxels
            .iter()
            .filter(|v| v.material == Material::Wood && v.cell.y == 20)
            .map(|v| record.world_cell(v.cell))
            .collect();
        assert_eq!(cut.len(), 253);
        let last_index = cut
            .iter()
            .position(|&p| {
                [-1, 1].into_iter().all(|dy| {
                    let local = record.local_cell(Cell { y: p.y + dy, ..p });
                    model
                        .voxel(local)
                        .is_some_and(|v| v.material == Material::Wood)
                })
            })
            .unwrap();
        let last = cut.swap_remove(last_index);
        let stump = Cell {
            y: last.y - 1,
            ..last
        };
        assert_eq!(world.blocking_material(stump), Material::Wood);
        let peak = model
            .voxels
            .iter()
            .filter(|v| v.material == Material::Wood)
            .max_by_key(|v| v.cell.y)
            .unwrap();
        let wood = record.world_cell(peak.cell);
        let load = Cell {
            y: wood.y + 1,
            ..wood
        };
        world.set(load, Material::Stone);
        assert!(world.detach_unsupported_voxels(&[load]).is_empty());
        world.set_batch(cut.iter().map(|&p| (p, Material::Air)));
        assert!(world.detach_unsupported_voxels(&cut).is_empty());
        assert_eq!(world.blocking_material(wood), Material::Wood);
        let before = world.clone();
        world.set(last, Material::Air);
        let bodies = world.detach_unsupported_voxels(&[last]);
        let body = bodies
            .iter()
            .find(|b| b.voxels.iter().any(|v| v.cell == wood))
            .unwrap();
        assert!(body.module.is_none() && body.voxels.len() > 90000);
        let mut count = 0;
        for v in &body.voxels {
            let original = model.voxel(record.local_cell(v.cell)).unwrap();
            assert_eq!((v.material, v.color), (original.material, original.color));
            count += usize::from(v.material == Material::Leaf);
        }
        assert!(count > 10000);
        assert!(bodies.iter().any(|b| b
            .voxels
            .iter()
            .any(|v| v.cell == load && v.material == Material::Stone)));
        assert_eq!(world.blocking_material(wood), Material::Air);
        assert_eq!(world.blocking_material(stump), Material::Wood);
        assert!(!world.shares_source_lineage(&before));
        world.set(last, Material::Wood);
        assert!(world.detach_unsupported_voxels(&[last]).is_empty());
        assert_eq!(world.blocking_material(wood), Material::Air);
        let mut save = Vec::new();
        world.write_tree_history(&mut save);
        let mut restored = before;
        restored.replay_terrain_edits(world.terrain_edits());
        let (history, tail) = restored.read_tree_history(&save).unwrap();
        assert!(save.starts_with(SEEDED_PLANT_HISTORY) && tail.is_empty() && save.len() < 1024);
        restored.restore_tree_history(history);
        assert_eq!(
            restored.legacy_plant_mask(&record),
            world.legacy_plant_mask(&record)
        );
        assert_eq!(restored.blocking_material(wood), Material::Air);
        assert_eq!(restored.blocking_material(stump), Material::Wood);
        eprintln!("legacy seeded native crown transferred {} original cells; {count} leaves; {} mask bytes; {} source overrides", body.voxels.len(), save.len(), world.terrain_edits().len());
    }

    #[test]
    fn version_one_understory_masks_keep_only_surviving_source_cells() {
        let mut world = World::new(17);
        let root = Cell { x: 7, y: 33, z: 82 };
        let kind = 21;
        let key = (root, kind, 1);
        let old = module_flora::understory_model(kind, true).unwrap();
        let removed: Vec<_> = old.voxels.iter().map(|v| v.cell.y >= 8).collect();
        let cut = TreeMask::from_cells(&old, &removed);
        Arc::make_mut(&mut world.tree_masks).insert(key, cut.clone());
        let mut bytes = Vec::new();
        world.write_tree_history(&mut bytes);
        bytes[..8].copy_from_slice(GROUPED_UNDERSTORY_HISTORY);
        let (history, tail) = world.read_tree_history(&bytes).unwrap();
        assert!(tail.is_empty());
        let mask = &history.0[&key];
        let mut survived = 0;
        let mut added = 0;
        for v in &templates()[kind].voxels {
            let existed = old.voxel(v.cell).is_some();
            added += usize::from(!existed);
            let standing = !mask.removes(v.cell);
            survived += usize::from(standing);
            assert_eq!(standing, existed && !cut.removes(v.cell));
        }
        assert!(added > 0 && survived > 0);
        world.restore_tree_history(history);
        bytes.clear();
        world.write_tree_history(&mut bytes);
        assert!(bytes.starts_with(HISTORY));
        assert_eq!(world.read_tree_history(&bytes).unwrap().0.0, *world.tree_masks);
    }

    #[test]
    fn foliage_does_not_brace_wood_and_a_second_footing_carries_the_branch() {
        let base = Cell {
            x: 100,
            y: 250,
            z: 100,
        };
        let record = PlantRecord {
            species: crate::vegetation::Species::Rowan,
            seed: 0,
            variant: 0,
            rotation: 1,
            root: base,
        };
        let at = |x, y| Cell { x, y, z: 0 };
        let voxel = |cell, material: Material| PlantVoxel {
            cell,
            material,
            color: material.color(),
        };
        // Two trunks share a low wood joint and a canopy of three leaves.
        let mut voxels: Vec<_> = [0, 4]
            .into_iter()
            .flat_map(|x| (0..=5).map(move |y| voxel(at(x, y), Material::Wood)))
            .collect();
        voxels.extend((1..4).map(|x| voxel(at(x, 0), Material::Wood)));
        voxels.extend((1..4).map(|x| voxel(at(x, 5), Material::Leaf)));
        voxels.sort_by_key(|v| v.cell);
        let model = PlantModel {
            voxels,
            min: at(0, 0),
            max: Cell { x: 5, y: 6, z: 1 },
        };
        let mut world = World::new(0);
        let footing = record.world_cell(at(0, -1));
        world.set_batch(
            (world.column(footing.x, footing.z).ground_height_cells()..=footing.y)
                .map(|y| (Cell { y, ..footing }, Material::Stone)),
        );
        let cut = at(4, 2);
        world.replay_terrain_edits([(record.world_cell(cut), Material::Air)]);
        let (pieces, mask) = split_tree(&world, &record, 0, &model, &[cut], None).unwrap();
        assert_eq!(pieces.len(), 1);
        assert!(mask.removes(at(4, 4)));
        assert!(mask.removes(at(3, 5)));
        assert!(!mask.removes(at(0, 5)));
        assert!(!mask.removes(at(1, 5)));
        assert!(!mask.exceptions.is_empty());
        assert!(pieces[0]
            .voxels
            .iter()
            .all(|v| mask.removes(record.local_cell(v.cell))));
        let second = record.world_cell(cut);
        world.set_batch(
            (world.column(second.x, second.z).ground_height_cells()..=second.y)
                .map(|y| (Cell { y, ..second }, Material::Stone)),
        );
        assert!(split_tree(&world, &record, 0, &model, &[cut], None).is_none());
    }

    #[test]
    fn undercut_native_stone_and_grass_keep_their_exact_cells() {
        let terrain = FbmTerrain::new(
            6401777571733596131,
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
        let (kind, record) = (-20..0)
            .flat_map(|x| {
                (-20..0).map(move |z| Cell {
                    x: x * module_flora::SITE_CELLS + 96,
                    y: 0,
                    z: z * module_flora::SITE_CELLS + 96,
                })
            })
            .flat_map(|p| module_flora::nearby_plants(&terrain, p))
            .find(|(kind, _)| module_flora::is_rock(*kind))
            .unwrap();
        let model = &templates()[kind];
        let mut soil = BTreeSet::new();
        let mut exposed = 0;
        let mut columns = HashMap::new();
        for v in &model.voxels {
            let p = record.world_cell(v.cell);
            let col = columns
                .entry((p.x, p.z))
                .or_insert_with(|| world.column(p.x, p.z));
            if !col.material_without_fluid(p.y).is_blocking() {
                exposed += 1;
            }
            for y in [p.y, p.y - 1] {
                if col.material_without_fluid(y).is_blocking() {
                    soil.insert(Cell { y, ..p });
                }
            }
        }
        drop(columns);
        let insert = model
            .voxels
            .iter()
            .map(|v| record.world_cell(v.cell))
            .find(|&p| {
                (p.y - 1..=p.y + 1).all(|y| {
                    let q = Cell { y, ..p };
                    !world
                        .column(p.x, p.z)
                        .material_without_fluid(y)
                        .is_blocking()
                        && module_flora::template_voxel(kind, record.local_cell(q))
                            .is_some_and(|v| v.material == Material::Stone)
                })
            })
            .expect("exposed rock has room for a timber insert");
        world.set(insert, Material::Wood);
        // The wood bears on the rock below and the same rock contacts its
        // top: this becomes a cycle after excavating the foundation.
        assert!(world.detach_unsupported_voxels(&[insert]).is_empty());
        let soil: Vec<_> = soil.into_iter().collect();
        world.set_batch(soil.iter().map(|&p| (p, Material::Air)));
        let bodies = world.detach_unsupported_voxels(&soil);
        assert!(bodies.iter().any(|b| b.module.is_none()
            && b.voxels
                .iter()
                .any(|v| v.cell == insert && v.material == Material::Wood)));
        let rocks: Vec<_> = bodies
            .iter()
            .filter(|body| body.module == Some((record.root, kind, record.rotation)))
            .collect();
        let freed = rocks.iter().map(|b| b.voxels.len()).sum::<usize>();
        assert!(freed > 0 && freed <= exposed);
        assert!(rocks
            .iter()
            .flat_map(|b| &b.voxels)
            .all(|v| v.material == Material::Stone));
        assert!(rocks
            .iter()
            .flat_map(|b| &b.voxels)
            .any(|v| world.blocking_material(v.cell) == Material::Air));

        let mut grass_world = World::from_fbm_terrain(terrain.clone())
            .with_vegetation()
            .with_module_flora(true);
        let (base, height) = (-2500..-2300)
            .flat_map(|x| (-1850..-1750).map(move |z| (x, z)))
            .find_map(|(x, z)| {
                let col = terrain.column_cells(x, z);
                let (h, _) = module_flora::grass(&terrain, x, z, col);
                let base = Cell {
                    x,
                    z,
                    y: col.ground_top - 1,
                };
                (h >= 2
                    && (1..=h).all(|dy| {
                        grass_world
                            .module_model_voxel(
                                &terrain,
                                Cell {
                                    y: base.y + dy,
                                    ..base
                                },
                                false,
                            )
                            .is_none()
                    }))
                .then_some((base, h))
            })
            .unwrap();
        let top = Cell {
            y: base.y + height,
            ..base
        };
        let ground = grass_world.material(base);
        assert!(ground.is_blocking());
        assert!(matches!(
            grass_world.material(top),
            Material::Leaf | Material::Flower
        ));
        grass_world.set(base, Material::Air);
        let bodies = grass_world.detach_cut_trees(&[base]);
        let blade = bodies
            .iter()
            .find(|b| b.module.is_none() && b.voxels.iter().any(|v| v.cell == top))
            .unwrap();
        assert_eq!(blade.voxels.len(), height as usize);
        grass_world.set(base, ground);
        assert_eq!(grass_world.material(top), Material::Air);
        assert_eq!(
            grass_world
                .column(base.x, base.z)
                .terrain_and_ground_cover(top.y),
            Material::Air
        );
    }

    #[test]
    fn a_real_trunk_keeps_its_last_bridge_then_detaches_once() {
        let terrain = FbmTerrain::new(
            6401777571733596131,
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
        let (kind, record) = (-13..-3)
            .flat_map(|x| {
                (-13..-3).map(move |z| Cell {
                    x: x * module_flora::SITE_CELLS + 96,
                    y: 0,
                    z: z * module_flora::SITE_CELLS + 96,
                })
            })
            .flat_map(|p| module_flora::nearby_plants(&terrain, p))
            .find(|(kind, _)| (0..11).contains(kind))
            .unwrap();
        let model = &templates()[kind];
        let cut_y = 38;
        let mut section: Vec<_> = model
            .voxels
            .iter()
            .filter(|v| v.cell.y == cut_y && v.material == Material::Wood)
            .map(|v| v.cell)
            .collect();
        assert!(section.len() > 1);
        let i = section
            .iter()
            .position(|&c| {
                [-1, 1].into_iter().all(|dy| {
                    model
                        .voxel(Cell { y: c.y + dy, ..c })
                        .is_some_and(|v| v.material == Material::Wood)
                })
            })
            .unwrap();
        let last = record.world_cell(section.swap_remove(i));
        let partial: Vec<_> = section.into_iter().map(|p| record.world_cell(p)).collect();
        assert!(partial.iter().all(|&p| world.material(p) == Material::Wood));
        let probe = record.world_cell(
            model
                .voxels
                .iter()
                .filter(|v| v.material == Material::Wood && v.cell.y > cut_y + 20)
                .min_by_key(|v| v.cell.x.abs() + v.cell.z.abs())
                .unwrap()
                .cell,
        );
        let stump = record.world_cell(Cell {
            y: cut_y - 2,
            ..record.local_cell(last)
        });
        assert_eq!(world.blocking_material(stump), Material::Wood);
        let standing = world.clone();
        world.set_batch(partial.iter().map(|&p| (p, Material::Air)));
        let start = Instant::now();
        assert!(world.detach_cut_trees(&partial).is_empty());
        let partial_time = start.elapsed();
        assert_eq!(world.blocking_material(probe), Material::Wood);
        world.set(last, Material::Air);
        let start = Instant::now();
        let source = world.clone();
        let pieces = world.detach_cut_trees(&[last]);
        let split_time = start.elapsed();
        let cells: usize = pieces.iter().map(|piece| piece.voxels.len()).sum();
        assert!(cells > 1000);
        assert_eq!(world.blocking_material(probe), Material::Air);
        assert_eq!(world.blocking_material(stump), Material::Wood);
        assert_eq!(standing.blocking_material(probe), Material::Wood);
        let mut conflict = source.clone();
        conflict.set(probe, Material::Air);
        assert!(!conflict.publish_support_result(&source, world.clone()));
        let mut continued = source.clone();
        continued.set(stump, Material::Air);
        assert!(continued.publish_support_result(&source, world.clone()));
        assert_eq!(continued.blocking_material(probe), Material::Air);
        assert_eq!(continued.blocking_material(stump), Material::Air);
        assert!(world.detach_cut_trees(&[last]).is_empty());
        let mask = world.tree_masks().next().unwrap().1;
        let detached: HashSet<_> = pieces
            .iter()
            .flat_map(|p| p.voxels.iter())
            .map(|v| {
                let local = record.local_cell(v.cell);
                let source = model.voxel(local).unwrap();
                assert_eq!((v.color, v.material), (source.color, source.material));
                local
            })
            .collect();
        assert_eq!(cells, detached.len());
        for v in &model.voxels {
            assert_eq!(mask.removes(v.cell), detached.contains(&v.cell));
        }
        assert!(world.terrain_edits().count() < cells / 4);
        world.set(last, Material::Wood);
        assert_eq!(world.blocking_material(probe), Material::Air);
        let mut bytes = Vec::new();
        let start = Instant::now();
        world.write_tree_history(&mut bytes);
        let mut restored = standing.clone();
        let (history, rest) = restored.read_tree_history(&bytes).unwrap();
        assert!(rest.is_empty());
        restored.restore_tree_history(history);
        restored.replay_terrain_edits(world.terrain_edits());
        assert_eq!(restored.edits, world.edits);
        let reload_time = start.elapsed();
        assert_eq!(restored.blocking_material(probe), Material::Air);
        assert_eq!(restored.blocking_material(last), Material::Wood);
        assert_eq!(restored.blocking_material(stump), Material::Wood);
        assert!(restored
            .read_tree_history(&bytes[..bytes.len() - 1])
            .is_err());
        eprintln!("felled kind={kind} root={:?} rotation={} cut_y={cut_y} cuts={} cells={cells} parts={} mask_bytes={} partial_ms={:.3} split_ms={:.3} checkpoint_roundtrip_ms={:.3}",
            record.root,record.rotation,partial.len()+1,pieces.len(),bytes.len(),partial_time.as_secs_f64()*1000.,split_time.as_secs_f64()*1000.,reload_time.as_secs_f64()*1000.);

        let mut treehouse = standing.clone();
        let deck = model
            .voxels
            .iter()
            .filter(|v| v.material == Material::Wood && v.cell.y > cut_y + 10)
            .map(|v| {
                record.world_cell(Cell {
                    y: v.cell.y + 1,
                    ..v.cell
                })
            })
            .find(|&p| treehouse.material(p) == Material::Air)
            .expect("exposed branch has an upward face");
        treehouse.set(deck, Material::Stone);
        assert!(treehouse.detach_unsupported_voxels(&[deck]).is_empty());
        let full_section: Vec<_> = partial.iter().copied().chain([last]).collect();
        treehouse.set_batch(full_section.iter().map(|&p| (p, Material::Air)));
        let bodies = treehouse.detach_unsupported_voxels(&full_section);
        assert!(bodies.iter().any(|b| b.module.is_none()
            && b.voxels
                .iter()
                .any(|v| v.cell == deck && v.material == Material::Stone)));
        assert!(!treehouse.blocking_material(deck).is_blocking());

        // Remove the actual supporting soil where this rotated instance's
        // wood intersects the slope. No above-ground trunk cuts are needed.
        let mut excavated = standing;
        let mut soil = BTreeSet::new();
        let mut columns = HashMap::new();
        for v in model.voxels.iter().filter(|v| v.material == Material::Wood) {
            let p = record.world_cell(v.cell);
            let col = columns
                .entry((p.x, p.z))
                .or_insert_with(|| excavated.column(p.x, p.z));
            for y in [p.y, p.y - 1] {
                if col.material_without_fluid(y).is_blocking() {
                    soil.insert(Cell { y, ..p });
                }
            }
        }
        drop(columns);
        let soil: Vec<_> = soil.into_iter().collect();
        assert!(!soil.is_empty());
        excavated.set_batch(soil.iter().map(|&p| (p, Material::Air)));
        let toppled = excavated.detach_cut_trees(&soil);
        assert!(toppled
            .iter()
            .any(|p| p.module == Some((record.root, kind, record.rotation))
                && p.voxels.len() > cells));
        assert_eq!(excavated.blocking_material(probe), Material::Air);
    }
}
