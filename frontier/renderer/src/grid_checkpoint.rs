//! Keep cell-addressed checkpoints tied to the grid that produced them.
use frontier_world::{voxel_grid, Cell, Material, VoxelGrid};

const GRID_HEADER: &[u8; 8] = b"FVGRID01";

const TERRAIN_RECORD_BYTES: usize = 25;

pub(crate) fn write_terrain_edits(
    bytes: &mut Vec<u8>,
    edits: impl ExactSizeIterator<Item = (Cell, Material)>,
) {
    bytes.extend((edits.len() as u64).to_le_bytes());
    for (c, m) in edits {
        for coord in [c.x, c.y, c.z] {
            bytes.extend(coord.to_le_bytes());
        }
        bytes.push(m as u8);
    }
}

/// A count is valid when its complete native records fit the payload.
/// Validate all material IDs before the caller commits any terrain or fluid.
pub(crate) fn read_terrain_edits<'a>(
    bytes: &'a [u8],
    position: &mut usize,
) -> Result<impl ExactSizeIterator<Item = (Cell, Material)> + 'a, &'static str> {
    let (count, remaining) = bytes.get(*position..)
        .and_then(|b| b.split_first_chunk::<8>())
        .ok_or("truncated terrain edit count")?;
    let length = usize::try_from(u64::from_le_bytes(*count)).ok()
        .and_then(|n| n.checked_mul(TERRAIN_RECORD_BYTES))
        .ok_or("invalid terrain edit count")?;
    let records = remaining.get(..length).ok_or("truncated terrain edits")?;
    let (records, _) = records.as_chunks::<TERRAIN_RECORD_BYTES>();
    if records.iter().any(|r| r[24] as usize >= Material::ALL.len()) {
        return Err("invalid saved terrain material");
    }
    *position += 8 + length;
    Ok(records.iter().map(|r| {
        let coord = |start| i64::from_le_bytes(r[start..start + 8].try_into().unwrap());
        (Cell { x: coord(0), y: coord(8), z: coord(16) }, Material::ALL[r[24] as usize])
    }))
}

pub(crate) fn header(
    format: &[u8; 8],
    world: &frontier_world::World,
    bodies: &[crate::falling_body::FallingBody],
    pending: impl ExactSizeIterator<Item = frontier_world::Cell>,
) -> Vec<u8> {
    let mut bytes = Vec::new();
    world.write_tree_history(&mut bytes);
    crate::falling_body::checkpoint::write(&mut bytes, bodies, pending);
    bytes.extend(header_for(format, voxel_grid()));
    bytes
}

fn header_for(format: &[u8; 8], grid: VoxelGrid) -> Vec<u8> {
    let mut bytes = Vec::new();
    if grid != VoxelGrid::DEFAULT {
        bytes.extend(GRID_HEADER);
        bytes.extend(grid.size_m().to_le_bytes());
    }
    bytes.extend(format);
    bytes
}

pub(crate) fn payload<'a>(
    bytes: &'a [u8],
    world: &frontier_world::World,
) -> Result<
    (
        frontier_world::tree_felling::TreeHistory,
        crate::falling_body::checkpoint::Saved,
        &'a [u8],
    ),
    String,
> {
    let (history, bytes) = world.read_tree_history(bytes)?;
    let (bodies, bytes) = crate::falling_body::checkpoint::read(bytes)?;
    Ok((history, bodies, payload_for(bytes, voxel_grid())?))
}

/// Older seeded-vegetation saves contain terrain overrides without a plant
/// ownership record. Carry the exact affected addresses through the same
/// deferred queue as edits that were awaiting hydraulic reconciliation.
pub(crate) fn restore_terrain(
    world: &mut frontier_world::World,
    history: frontier_world::tree_felling::TreeHistory,
    edits: impl IntoIterator<Item = (Cell, Material)>,
    saved: &mut crate::falling_body::checkpoint::Saved,
) {
    let cuts = world.restore_terrain_and_tree_history(history, edits);
    if !cuts.is_empty() {
        saved.water_cuts.extend(cuts);
        saved.water_cuts.sort_unstable();
        saved.water_cuts.dedup();
    }
}

fn payload_for(bytes: &[u8], grid: VoxelGrid) -> Result<&[u8], String> {
    let (saved_size, payload) = if let Some(rest) = bytes.strip_prefix(GRID_HEADER) {
        let (size, payload) = rest.split_first_chunk::<8>().ok_or("truncated save grid")?;
        (f64::from_le_bytes(*size), payload)
    } else {
        (VoxelGrid::DEFAULT.size_m(), bytes)
    };
    if saved_size.to_bits() != grid.size_m().to_bits() {
        return Err(format!(
            "save uses {saved_size} m voxels, but this world uses {} m voxels",
            grid.size_m()
        ));
    }
    Ok(payload)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn large_excavations_reload_without_an_edit_count_limit() {
        let count = 1_048_576 + 17;
        let edit = |i: usize| (Cell { x: -(i as i64), y: 51, z: 4 }, Material::Air);
        let mut bytes = vec![27];
        write_terrain_edits(&mut bytes, (0..count).map(edit));
        let mut position = 1;
        assert!(read_terrain_edits(&bytes, &mut position).unwrap().eq((0..count).map(edit)));
        assert_eq!(position, bytes.len());
        assert!(read_terrain_edits(&bytes[..bytes.len() - 1], &mut 1).is_err());
        *bytes.last_mut().unwrap() = 255;
        assert!(read_terrain_edits(&bytes, &mut 1).is_err());
        assert!(read_terrain_edits(&u64::MAX.to_le_bytes(), &mut 0).is_err());
    }

    #[test]
    fn checkpoint_rejects_other_grids_and_preserves_legacy_bytes() {
        let format = b"FVWATER3";
        let decimal = VoxelGrid::new(0.03).unwrap();
        let legacy = header_for(format, VoxelGrid::DEFAULT);
        let resized = header_for(format, decimal);

        assert_eq!(&legacy, format);
        assert_eq!(payload_for(&legacy, VoxelGrid::DEFAULT).unwrap(), format);
        assert_eq!(payload_for(&resized, decimal).unwrap(), format);
        assert!(payload_for(&legacy, decimal).is_err());
        assert!(payload_for(&resized, VoxelGrid::DEFAULT).is_err());
        assert!(payload_for(GRID_HEADER, decimal).is_err());
    }
}
