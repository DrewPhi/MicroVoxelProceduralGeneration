//! Reusable construction assets and reversible authoring edits on the native lattice.
//! The caller supplies gameplay rules such as inventory, actor clearance and support.

use crate::{terrain_edits::TerrainEdits, Cell, EditCursor, Material, World};
use std::sync::Arc;

const MAGIC: &[u8; 8] = b"FVBLUE01";
const RECORD_BYTES: usize = 25;
pub const MAX_BLUEPRINT_CELLS: usize = 262_144;
// Keep cell centers exactly addressable through world-space f64.
const MAX_WORLD_CELL: i64 = (1 << 52) - 1;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ConstructionError {
    Empty,
    TooManyCells,
    Duplicate(Cell),
    InvalidMaterial(Material),
    CoordinateOutOfRange,
    Occupied(Cell),
    MissingPlacedVoxel(Cell),
    StalePreview,
    StaleHistory,
    NoHistory,
    InvalidEncoding,
}

impl std::fmt::Display for ConstructionError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Empty => f.write_str("blueprint is empty"),
            Self::TooManyCells => f.write_str("blueprint exceeds the cell limit"),
            Self::Duplicate(cell) => write!(f, "duplicate blueprint voxel at {cell:?}"),
            Self::InvalidMaterial(material) => {
                write!(f, "invalid construction material {material:?}")
            }
            Self::CoordinateOutOfRange => {
                f.write_str("construction coordinate is outside the native range")
            }
            Self::Occupied(cell) => write!(f, "placement cell is occupied at {cell:?}"),
            Self::MissingPlacedVoxel(cell) => {
                write!(f, "matching placed voxel missing at {cell:?}")
            }
            Self::StalePreview => {
                f.write_str("edit preview belongs to a different world or revision")
            }
            Self::StaleHistory => f.write_str("construction history no longer matches the world"),
            Self::NoHistory => f.write_str("no construction edit in this direction"),
            Self::InvalidEncoding => f.write_str("invalid or unsupported blueprint file"),
        }
    }
}

impl std::error::Error for ConstructionError {}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum QuarterTurn {
    #[default]
    Zero,
    One,
    Two,
    Three,
}

impl QuarterTurn {
    /// Rotate a local voxel about the vertical axis through cell zero,
    /// translate by the chosen world origin, and check native coordinates.
    pub fn transform(self, local: Cell, origin: Cell) -> Result<Cell, ConstructionError> {
        // Rotate about the center of cell (0, 0, 0) and add the destination
        // in wide integers so even malformed or very large offsets are safe.
        let (x, z) = (i128::from(local.x), i128::from(local.z));
        let (x, z) = match self {
            Self::Zero => (x, z),
            Self::One => (-z, x),
            Self::Two => (-x, -z),
            Self::Three => (z, -x),
        };
        let translate = |offset: i128, axis: i64| {
            let result = offset + i128::from(axis);
            if result.abs() <= i128::from(MAX_WORLD_CELL) {
                Ok(result as i64)
            } else {
                Err(ConstructionError::CoordinateOutOfRange)
            }
        };
        Ok(Cell {
            x: translate(x, origin.x)?,
            y: translate(i128::from(local.y), origin.y)?,
            z: translate(z, origin.z)?,
        })
    }
}

/// A sparse collection of solid voxels in local cell coordinates.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Blueprint {
    voxels: Vec<(Cell, Material)>,
}

impl Blueprint {
    pub fn new(mut voxels: Vec<(Cell, Material)>) -> Result<Self, ConstructionError> {
        if voxels.is_empty() {
            return Err(ConstructionError::Empty);
        }
        if voxels.len() > MAX_BLUEPRINT_CELLS {
            return Err(ConstructionError::TooManyCells);
        }
        for &(cell, material) in &voxels {
            QuarterTurn::Zero.transform(cell, Cell::default())?;
            if !WIRE_MATERIALS.contains(&material) {
                return Err(ConstructionError::InvalidMaterial(material));
            }
        }
        voxels.sort_unstable_by_key(|&(cell, _)| cell);
        if let Some(pair) = voxels.windows(2).find(|pair| pair[0].0 == pair[1].0) {
            return Err(ConstructionError::Duplicate(pair[0].0));
        }
        Ok(Self { voxels })
    }

    pub fn voxels(&self) -> &[(Cell, Material)] {
        &self.voxels
    }

    pub fn encode(&self) -> Vec<u8> {
        let mut data = Vec::with_capacity(12 + self.voxels.len() * RECORD_BYTES);
        data.extend_from_slice(MAGIC);
        data.extend_from_slice(&(self.voxels.len() as u32).to_le_bytes());
        for &(cell, material) in &self.voxels {
            for axis in [cell.x, cell.y, cell.z] {
                data.extend_from_slice(&axis.to_le_bytes());
            }
            // Blueprint v1 has an explicit wire table independent of Rust discriminants.
            data.push(WIRE_MATERIALS.iter().position(|&m| m == material).unwrap() as u8);
        }
        data
    }

    pub fn decode(data: &[u8]) -> Result<Self, ConstructionError> {
        if data.len() < 12 || &data[..8] != MAGIC {
            return Err(ConstructionError::InvalidEncoding);
        }
        let count = u32::from_le_bytes(data[8..12].try_into().unwrap()) as usize;
        if count > MAX_BLUEPRINT_CELLS {
            return Err(ConstructionError::TooManyCells);
        }
        if data.len() != 12 + count * RECORD_BYTES {
            return Err(ConstructionError::InvalidEncoding);
        }
        let mut voxels = Vec::with_capacity(count);
        for record in data[12..].chunks_exact(RECORD_BYTES) {
            let axis = |start| i64::from_le_bytes(record[start..start + 8].try_into().unwrap());
            let cell = Cell {
                x: axis(0),
                y: axis(8),
                z: axis(16),
            };
            let material = WIRE_MATERIALS
                .get(record[24] as usize)
                .copied()
                .ok_or(ConstructionError::InvalidEncoding)?;
            voxels.push((cell, material));
        }
        Self::new(voxels)
    }

    /// Every destination must be dry air. Placement replaces no existing material.
    pub fn preview_place(
        &self,
        world: &World,
        origin: Cell,
        rotation: QuarterTurn,
    ) -> Result<EditPreview, ConstructionError> {
        self.preview(world, origin, rotation, false)
    }

    /// Fill an inclusive native box of dry air. Walk in Cell order so a
    /// single preview needs neither an intermediate asset nor a sort.
    pub fn preview_box(
        world: &World,
        min: Cell,
        max: Cell,
        material: Material,
    ) -> Result<EditPreview, ConstructionError> {
        if !WIRE_MATERIALS.contains(&material) {
            return Err(ConstructionError::InvalidMaterial(material));
        }
        Self::preview_volume(world, min, max, Some(material))
    }

    /// Excavate an inclusive native box. Include generated solids and
    /// foliage, skip air and water, and preserve hidden fluid occupancy.
    pub fn preview_cut(
        world: &World,
        min: Cell,
        max: Cell,
    ) -> Result<EditPreview, ConstructionError> {
        Self::preview_volume(world, min, max, None)
    }

    fn preview_volume(
        world: &World,
        min: Cell,
        max: Cell,
        fill: Option<Material>,
    ) -> Result<EditPreview, ConstructionError> {
        if min.x > max.x || min.y > max.y || min.z > max.z {
            return Err(ConstructionError::Empty);
        }
        for bound in [min, max] {
            QuarterTurn::Zero.transform(bound, Cell::default())?;
        }
        let count = [max.x - min.x, max.y - min.y, max.z - min.z]
            .into_iter()
            .try_fold(1usize, |n, span| n.checked_mul(usize::try_from(span + 1).ok()?))
            .filter(|&n| n <= MAX_BLUEPRINT_CELLS)
            .ok_or(ConstructionError::TooManyCells)?;
        let mut changes = Vec::with_capacity(count);
        let mut sample = world.sample_region(count);
        for x in min.x..=max.x {
            for y in min.y..=max.y {
                for z in min.z..=max.z {
                    let cell = Cell { x, y, z };
                    let base = sample(cell);
                    if let Some(material) = fill {
                        changes.push(CellChange::placement(world, cell, base, material)?);
                    } else if !matches!(base, Material::Air | Material::Water) {
                        changes.push(CellChange::cut(world, cell, base));
                    }
                }
            }
        }
        if changes.is_empty() {
            return Err(ConstructionError::Empty);
        }
        Ok(EditPreview::new(world, changes))
    }

    /// Remove matching explicit terrain overrides. Generated terrain of the same
    /// material is protected. Callers can hold the origin and rotation as an instance reference.
    pub fn preview_remove(
        &self,
        world: &World,
        origin: Cell,
        rotation: QuarterTurn,
    ) -> Result<EditPreview, ConstructionError> {
        self.preview(world, origin, rotation, true)
    }

    fn preview(
        &self,
        world: &World,
        origin: Cell,
        rotation: QuarterTurn,
        remove: bool,
    ) -> Result<EditPreview, ConstructionError> {
        let mut changes = Vec::with_capacity(self.voxels.len());
        // A quarter turn preserves box volume. Avoid building source pages
        // for sparse stamps spanning distant addresses or for removals.
        let mut dense = 0;
        if !remove && self.voxels.len() >= 512 {
            let mut lo = [i64::MAX; 3];
            let mut hi = [i64::MIN; 3];
            for &(p, _) in &self.voxels {
                for (i, value) in [p.x, p.y, p.z].into_iter().enumerate() {
                    lo[i] = lo[i].min(value);
                    hi[i] = hi[i].max(value);
                }
            }
            let volume = (0..3).fold(1u64, |n, i| n.saturating_mul(lo[i].abs_diff(hi[i]) + 1));
            if volume <= self.voxels.len() as u64 * 8 {
                dense = self.voxels.len();
            }
        }
        let mut sample = world.sample_region(dense);
        for &(local, material) in &self.voxels {
            let cell = rotation.transform(local, origin)?;
            changes.push(if remove {
                if world.edits.point(&cell) != Some(&material) {
                    return Err(ConstructionError::MissingPlacedVoxel(cell));
                }
                CellChange::cut(world, cell, material)
            } else {
                CellChange::placement(world, cell, sample(cell), material)?
            });
        }
        changes.sort_unstable_by_key(|change| change.cell);
        Ok(EditPreview::new(world, changes))
    }
}

const WIRE_MATERIALS: [Material; 7] = [
    Material::Grass,
    Material::Soil,
    Material::Stone,
    Material::Wood,
    Material::Sand,
    Material::Snow,
    Material::Ice,
];

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct CellChange {
    pub cell: Cell,
    pub before: Material,
    pub after: Material,
    terrain: Material,
}

impl CellChange {
    fn placement(
        world: &World,
        cell: Cell,
        base: Material,
        material: Material,
    ) -> Result<Self, ConstructionError> {
        if base != Material::Air || world.compose_fluid(cell, base) != Material::Air {
            return Err(ConstructionError::Occupied(cell));
        }
        Ok(Self {
            cell,
            before: Material::Air,
            after: material,
            terrain: material,
        })
    }

    fn cut(world: &World, cell: Cell, before: Material) -> Self {
        Self {
            cell,
            before,
            after: world.compose_fluid(cell, Material::Air),
            terrain: Material::Air,
        }
    }
}

#[derive(Clone, Debug)]
pub struct EditPreview {
    source: EditCursor,
    revision: u64,
    changes: Vec<CellChange>,
}

impl EditPreview {
    fn new(world: &World, changes: Vec<CellChange>) -> Self {
        Self {
            source: world.edit_cursor(),
            revision: world.revision(),
            changes,
        }
    }

    pub fn revision(&self) -> u64 {
        self.revision
    }

    pub fn changes(&self) -> &[CellChange] {
        &self.changes
    }

    /// Commit without retaining undo snapshots. Return the changed native
    /// cells in deterministic order for support and other edit consumers.
    pub fn commit(self, world: &mut World) -> Result<Vec<Cell>, ConstructionError> {
        self.verify(world)?;
        Ok(self.apply_verified(world))
    }

    fn verify(&self, world: &World) -> Result<(), ConstructionError> {
        if self.revision != world.revision() || !world.matches_edit_source(&self.source) {
            return Err(ConstructionError::StalePreview);
        }
        // A change to water hidden by a solid advances the edit journal
        // without changing the visible revision. Only a cut exposing that
        // cell can have a different result. The usual commit stays O(1)
        // to validate and never samples terrain or vegetation a second time.
        if self.source.token != world.change_token
            && self.changes.iter().any(|v| {
                v.terrain == Material::Air && world.compose_fluid(v.cell, v.terrain) != v.after
            })
        {
            return Err(ConstructionError::StalePreview);
        }
        Ok(())
    }

    fn apply_verified(self, world: &mut World) -> Vec<Cell> {
        // The preview already established unique, effective point changes.
        // No second round of terrain queries or duplicate resolution here.
        let mut cells = Vec::with_capacity(self.changes.len());
        let mut updates = Vec::with_capacity(self.changes.len());
        for change in self.changes {
            cells.push(change.cell);
            updates.push((change.cell, change.terrain));
        }
        world.apply_terrain_overrides(updates);
        cells
    }
}

struct Entry {
    before: Arc<TerrainEdits>,
    after: Arc<TerrainEdits>,
    cells: Vec<Cell>,
}

/// The editor owns one history for a world. Edits through other systems
/// invalidate the history, which can be cleared with a fresh History value.
#[derive(Default)]
pub struct History {
    source: Option<(u64, EditCursor)>,
    undo: Vec<Entry>,
    redo: Vec<Entry>,
}

impl History {
    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    fn verify(&self, world: &World) -> Result<(), ConstructionError> {
        if self.source.as_ref().is_some_and(|(revision, source)| {
            *revision != world.revision() || !world.matches_edit_source(source)
        }) {
            return Err(ConstructionError::StaleHistory);
        }
        Ok(())
    }

    pub fn apply(
        &mut self,
        world: &mut World,
        preview: EditPreview,
    ) -> Result<(), ConstructionError> {
        preview.verify(world)?;
        self.verify(world)?;
        let before = Arc::clone(&world.edits);
        let cells = preview.apply_verified(world);
        self.undo.push(Entry {
            before,
            after: Arc::clone(&world.edits),
            cells,
        });
        self.redo.clear();
        self.source = Some((world.revision(), world.edit_cursor()));
        Ok(())
    }

    pub fn undo(&mut self, world: &mut World) -> Result<(), ConstructionError> {
        self.verify(world)?;
        let entry = self.undo.pop().ok_or(ConstructionError::NoHistory)?;
        self.restore(world, &entry.before, &entry.cells);
        self.redo.push(entry);
        Ok(())
    }

    pub fn redo(&mut self, world: &mut World) -> Result<(), ConstructionError> {
        self.verify(world)?;
        let entry = self.redo.pop().ok_or(ConstructionError::NoHistory)?;
        self.restore(world, &entry.after, &entry.cells);
        self.undo.push(entry);
        Ok(())
    }

    fn restore(&mut self, world: &mut World, edits: &Arc<TerrainEdits>, cells: &[Cell]) {
        // Restore native ownership as well as material. Writing Air back would
        // leave a permanent override in cells that were originally procedural.
        world.edits = Arc::clone(edits);
        world.record_changes(cells.to_vec());
        world.bump_revision();
        self.source = Some((world.revision(), world.edit_cursor()));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ORIGIN: Cell = Cell {
        x: -42,
        y: 900,
        z: 72,
    };
    const STEP: Cell = Cell { x: 2, y: 1, z: 0 };

    fn blueprint() -> Blueprint {
        Blueprint::new(vec![
            (STEP, Material::Wood),
            (Cell::default(), Material::Stone),
        ])
        .unwrap()
    }

    #[test]
    fn box_matches_sparse_asset_and_rejects_wet_or_occupied_cells_atomically() {
        let mut world = World::empty(19);
        let min = Cell { x: -2, y: -1, z: -3 };
        let max = Cell { x: 1, y: 2, z: 0 };
        let preview = Blueprint::preview_box(&world, min, max, Material::Stone).unwrap();
        let asset = Blueprint::new(
            (0..4)
                .flat_map(|x| (0..4).flat_map(move |y| {
                    (0..4).map(move |z| (Cell { x, y, z }, Material::Stone))
                }))
                .collect(),
        ).unwrap();
        let expected = asset.preview_place(&world, min, QuarterTurn::Zero).unwrap();
        assert_eq!(preview.changes(), expected.changes());
        let mut live = world.clone();
        let stale = preview.clone();
        let placed = preview.clone().commit(&mut live).unwrap();
        assert!(placed.iter().copied().eq(preview.changes().iter().map(|change| change.cell)));
        assert_eq!(stale.commit(&mut live), Err(ConstructionError::StalePreview));
        assert_eq!(preview.clone().commit(&mut World::empty(19)), Err(ConstructionError::StalePreview));
        let mut history = History::default();
        history.apply(&mut world, preview).unwrap();
        assert_eq!(world.terrain_edits().len(), 64);
        assert!(live.terrain_edits().eq(world.terrain_edits()));
        history.undo(&mut world).unwrap();
        assert!(world.terrain_edits().next().is_none());
        for (base, wet) in [(Material::Wood, false), (Material::Air, true), (Material::Water, false)] {
            let mut branch = world.clone();
            branch.set(max, base);
            branch.set_fluid_occupancy([(max, wet)]);
            let revision = branch.revision();
            assert_eq!(
                Blueprint::preview_box(&branch, min, max, Material::Stone).unwrap_err(),
                ConstructionError::Occupied(max)
            );
            assert_eq!(revision, branch.revision());
            assert_eq!(branch.material(min), Material::Air);
        }
    }

    #[test]
    fn box_cut_includes_terrain_and_foliage_and_exposes_hidden_water() {
        let mut world = World::new(19);
        let p = |x| Cell { x, y: -200, z: 15 };
        world.set_batch([
            (p(1), Material::Air),
            (p(2), Material::Leaf),
            (p(3), Material::Water),
            (p(4), Material::Air),
        ]);
        world.set_fluid_occupancy([(p(4), true)]);
        world.set(p(4), Material::Wood);
        let original = world.clone();
        let preview = Blueprint::preview_cut(&world, p(0), p(4)).unwrap();
        assert_eq!(preview.changes().iter()
            .map(|v| (v.cell, v.before, v.after)).collect::<Vec<_>>(), [
            (p(0), Material::Stone, Material::Air),
            (p(2), Material::Leaf, Material::Air),
            (p(4), Material::Wood, Material::Water),
        ]);
        let mut history = History::default();
        history.apply(&mut world, preview).unwrap();
        assert_eq!(world.material(p(4)), Material::Water);
        assert_eq!(Blueprint::preview_cut(&world, p(0), p(4)).unwrap_err(), ConstructionError::Empty);
        history.undo(&mut world).unwrap();
        assert!(original.terrain_edits().eq(world.terrain_edits()));
        history.redo(&mut world).unwrap();
        assert_eq!(world.material(p(0)), Material::Air);
        assert_eq!(world.material(p(4)), Material::Water);
    }

    #[test]
    fn box_checks_limits_before_allocation() {
        let world = World::empty(19);
        let min = Cell::default();
        let rejected = |max, m| Blueprint::preview_box(&world, min, max, m).unwrap_err();
        assert_eq!(rejected(min, Material::Air), ConstructionError::InvalidMaterial(Material::Air));
        assert_eq!(rejected(Cell { z: -1, ..min }, Material::Stone), ConstructionError::Empty);
        assert_eq!(
            rejected(Cell { y: i64::MAX, ..min }, Material::Stone),
            ConstructionError::CoordinateOutOfRange
        );
        for max in [
            Cell { x: MAX_BLUEPRINT_CELLS as i64, ..min },
            Cell { x: MAX_WORLD_CELL, y: MAX_WORLD_CELL, z: MAX_WORLD_CELL },
        ] {
            assert_eq!(rejected(max, Material::Wood), ConstructionError::TooManyCells);
        }
    }

    #[test]
    fn rotated_placement_removal_undo_and_redo_restore_ownership() {
        let mut world = World::new(19);
        let mut history = History::default();
        let blueprint = blueprint();
        let second = Cell {
            y: ORIGIN.y + 1,
            z: ORIGIN.z + 2,
            ..ORIGIN
        };
        let preview = blueprint
            .preview_place(&world, ORIGIN, QuarterTurn::One)
            .unwrap();
        assert_eq!(
            preview.changes().iter().map(|c| c.cell).collect::<Vec<_>>(),
            vec![ORIGIN, second]
        );
        assert_eq!(world.terrain_edits().len(), 0);
        history.apply(&mut world, preview).unwrap();
        assert_eq!(world.material(second), Material::Wood);
        let removal = blueprint
            .preview_remove(&world, ORIGIN, QuarterTurn::One)
            .unwrap();
        history.apply(&mut world, removal).unwrap();
        assert_eq!(world.material(second), Material::Air);
        history.undo(&mut world).unwrap();
        assert_eq!(world.material(second), Material::Wood);
        history.undo(&mut world).unwrap();
        assert_eq!(world.terrain_edits().len(), 0);
        history.redo(&mut world).unwrap();
        history.redo(&mut world).unwrap();
        assert_eq!(world.material(second), Material::Air);
    }

    #[test]
    fn reject_occupied_foreign_and_stale_edits_without_partial_writes() {
        let mut world = World::new(19);
        let blueprint = blueprint();
        let mut history = History::default();
        let preview = blueprint
            .preview_place(&world, ORIGIN, QuarterTurn::Zero)
            .unwrap();
        assert_eq!(
            history.apply(&mut World::new(19), preview.clone()),
            Err(ConstructionError::StalePreview)
        );
        let target = preview.changes()[1].cell;
        world.set(target, Material::Wood);
        assert!(
            matches!(blueprint.preview_place(&world, ORIGIN, QuarterTurn::Zero), Err(ConstructionError::Occupied(c)) if c == target)
        );
        assert_eq!(
            history.apply(&mut world, preview),
            Err(ConstructionError::StalePreview)
        );
        assert_eq!(world.material(ORIGIN), Material::Air);
        world.set(target, Material::Air);
        let preview = blueprint
            .preview_place(&world, ORIGIN, QuarterTurn::Zero)
            .unwrap();
        history.apply(&mut world, preview).unwrap();
        world.set(target, Material::Stone);
        assert_eq!(
            history.undo(&mut world),
            Err(ConstructionError::StaleHistory)
        );
        assert_eq!(world.material(target), Material::Stone);
    }

    #[test]
    fn hidden_fluid_change_invalidates_only_a_cut_that_would_expose_it() {
        let mut world = World::empty(19);
        world.set_fluid_occupancy([(ORIGIN, true), (STEP, true)]);
        world.set_batch([(ORIGIN, Material::Wood), (STEP, Material::Stone)]);
        let preview = Blueprint::preview_cut(&world, ORIGIN, ORIGIN).unwrap();
        assert_eq!(preview.changes()[0].after, Material::Water);
        world.set_fluid_occupancy([(STEP, false)]);
        let mut other = world.clone();
        preview.clone().commit(&mut other).unwrap();
        assert_eq!(other.material(ORIGIN), Material::Water);
        world.set_fluid_occupancy([(ORIGIN, false)]);
        assert_eq!(world.revision(), preview.revision());
        assert_eq!(preview.commit(&mut world), Err(ConstructionError::StalePreview));
        assert_eq!(world.material(ORIGIN), Material::Wood);
        let dry = Blueprint::preview_cut(&world, ORIGIN, ORIGIN).unwrap();
        dry.commit(&mut world).unwrap();
        assert_eq!(world.material(ORIGIN), Material::Air);
    }

    #[test]
    fn a_new_flora_owner_invalidates_placements_and_undo_at_the_same_revision() {
        #[derive(Debug)]
        struct Stem(Cell);
        impl crate::highlands::HighlandsFlora for Stem {
            fn voxel(&self, cell: Cell) -> Option<crate::vegetation::PlantVoxel> {
                (cell == self.0).then_some(crate::vegetation::PlantVoxel {
                    cell,
                    material: Material::Wood,
                    color: Material::Wood.color(),
                })
            }
        }
        let at = Cell { y: 1_000_000, ..ORIGIN };
        let mut bare = World::highlands(19);
        let preview = Blueprint::preview_box(&bare, at, at, Material::Stone).unwrap();
        let mut changed = bare.clone().with_highlands_flora(Arc::new(Stem(at)));
        assert_eq!(changed.revision(), preview.revision());
        assert_eq!(preview.clone().commit(&mut changed), Err(ConstructionError::StalePreview));
        assert_eq!(changed.material(at), Material::Wood);
        let mut history = History::default();
        history.apply(&mut bare, preview).unwrap();
        changed = bare.with_highlands_flora(Arc::new(Stem(at)));
        assert_eq!(history.undo(&mut changed), Err(ConstructionError::StaleHistory));
        assert_eq!(changed.material(at), Material::Stone);
    }

    #[test]
    fn serialization_is_canonical_and_rejects_invalid_payloads() {
        let blueprint = blueprint();
        let mut data = blueprint.encode();
        assert_eq!(Blueprint::decode(&data), Ok(blueprint.clone()));
        assert_eq!(
            Blueprint::decode(&data[..data.len() - 1]),
            Err(ConstructionError::InvalidEncoding)
        );
        *data.last_mut().unwrap() = 255;
        assert_eq!(
            Blueprint::decode(&data),
            Err(ConstructionError::InvalidEncoding)
        );
        assert_eq!(
            Blueprint::new(vec![(STEP, Material::Wood), (STEP, Material::Stone)]),
            Err(ConstructionError::Duplicate(STEP))
        );
        assert!(matches!(
            blueprint.preview_place(
                &World::new(19),
                Cell {
                    x: i64::MAX,
                    ..ORIGIN
                },
                QuarterTurn::Three
            ),
            Err(ConstructionError::CoordinateOutOfRange)
        ));
    }
}
