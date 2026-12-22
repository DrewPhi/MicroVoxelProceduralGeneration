//! Reusable construction assets and reversible authoring edits on the native lattice.
//! The caller supplies gameplay rules such as inventory, actor clearance and support.

use crate::{terrain_edits::TerrainEdits, Cell, Material, World};
use std::sync::{atomic::AtomicU64, Arc, Weak};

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
    fn transform(self, local: Cell, origin: Cell) -> Result<Cell, ConstructionError> {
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
        for &(local, material) in &self.voxels {
            let cell = rotation.transform(local, origin)?;
            let before = world.material(cell);
            let (terrain, after) = if remove {
                if world.edits.point(&cell) != Some(&material) {
                    return Err(ConstructionError::MissingPlacedVoxel(cell));
                }
                (Material::Air, world.compose_fluid(cell, Material::Air))
            } else {
                if before != Material::Air || world.material_without_fluid(cell) != Material::Air {
                    return Err(ConstructionError::Occupied(cell));
                }
                (material, material)
            };
            changes.push(CellChange {
                cell,
                before,
                after,
                terrain,
            });
        }
        changes.sort_unstable_by_key(|change| change.cell);
        Ok(EditPreview {
            lineage: Arc::downgrade(&world.counter),
            revision: world.revision(),
            changes,
        })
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

#[derive(Clone, Debug)]
pub struct EditPreview {
    lineage: Weak<AtomicU64>,
    revision: u64,
    changes: Vec<CellChange>,
}

impl EditPreview {
    pub fn revision(&self) -> u64 {
        self.revision
    }

    pub fn changes(&self) -> &[CellChange] {
        &self.changes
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
    revision: Option<u64>,
    lineage: Weak<AtomicU64>,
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
        if self.revision.is_some_and(|revision| {
            revision != world.revision() || !belongs_to(&self.lineage, world)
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
        if preview.revision != world.revision() || !belongs_to(&preview.lineage, world) {
            return Err(ConstructionError::StalePreview);
        }
        self.verify(world)?;
        let before = Arc::clone(&world.edits);
        world.replay_terrain_edits(
            preview
                .changes
                .iter()
                .map(|change| (change.cell, change.terrain)),
        );
        self.undo.push(Entry {
            before,
            after: Arc::clone(&world.edits),
            cells: preview
                .changes
                .into_iter()
                .map(|change| change.cell)
                .collect(),
        });
        self.redo.clear();
        self.revision = Some(world.revision());
        self.lineage = preview.lineage;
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
        self.revision = Some(world.revision());
    }
}

fn belongs_to(lineage: &Weak<AtomicU64>, world: &World) -> bool {
    lineage.ptr_eq(&Arc::downgrade(&world.counter))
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
