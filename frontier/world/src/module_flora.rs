//! Canonical flora for the native terrain lattice. Positions are integer cells,
//! so terrain streaming, ray visibility and gameplay address the same plant.
use crate::{
    native_lattice::relief_seed,
    terrain::TerrainColumn,
    vegetation::{living_flora, model_for, PlantModel, PlantRecord, PlantVoxel, Species},
    Cell, FbmTerrain, Material,
};
use std::sync::{Arc, OnceLock};

pub const SITE_CELLS: i64 = 192;
pub const TREE_RADIUS: i64 = 128;
pub const GRASS_HEIGHT: i64 = 10;
pub const HEATH_COLD: i64 = 49;
pub const WOODLAND_LITTER: i64 = 137;
const WET_MARGIN: i64 = 42;
pub const TEMPLATE_COUNT: usize = 31;
pub const BROADLEAF: usize = 29;
pub const WIND_PRUNED: usize = 30;

pub fn is_mature_tree(kind: usize) -> bool {
    kind < 11 || kind == BROADLEAF || kind == WIND_PRUNED
}

pub fn scale_cues_enabled() -> bool {
    static ENABLED: OnceLock<bool> = OnceLock::new();
    *ENABLED.get_or_init(|| std::env::var_os("FRONTIER_SCALE_CUES").is_some_and(|v| v == "1"))
}

pub fn is_rock(kind: usize) -> bool {
    matches!(kind, 18 | 19 | 26 | 27)
}

pub fn hash(x: i64, z: i64, seed: u32) -> u32 {
    let mut v = (x as u32).wrapping_mul(0x9e37_79b9) ^ (z as u32).wrapping_mul(0x85eb_ca6b) ^ seed;
    v = (v ^ (v >> 16)).wrapping_mul(0x7feb_352d);
    v = (v ^ (v >> 15)).wrapping_mul(0x846c_a68b);
    v ^ (v >> 16)
}

/// Every potential woody site is assigned a root and a shared native model
/// before terrain placement is evaluated. The jitter is inside its own site.
pub fn woody_site(site: [i64; 2], seed: u32) -> Option<([i64; 2], usize, u8)> {
    let [x, z] = site;
    let h = hash(x, z, seed ^ 0x7e01_3e59);
    let sx = x.rem_euclid(16);
    let sz = z.rem_euclid(16);
    let [gx, gz] = [x.div_euclid(16), z.div_euclid(16)];
    let groves = [[gx, gz], [gx + 1, gz], [gx, gz + 1], [gx + 1, gz + 1]]
        .map(|[x, z]| i64::from(hash(x, z, seed ^ 0xf7ba_a127) & 255));
    let [a, b, c, d] = groves;
    let grove = ((a * (16 - sx) + b * sx) * (16 - sz) + (c * (16 - sx) + d * sx) * sz) >> 8;
    // Wide mature crowns compete for open space. Keep the background sparser,
    // while the upper tail can still form interlocking stands.
    let threshold = 44 + (grove * 176 >> 8);
    // Amplify the existing world-space grove field around its mean to open
    // clearings between distinct stands, using the same planting sites.
    let threshold = if scale_cues_enabled() {
        (2 * threshold - 132).clamp(0, 256)
    } else {
        threshold
    };
    if (h >> 24) as i64 >= threshold {
        return None;
    }
    let root = [
        SITE_CELLS * x + 36 + i64::from((h & 255) * 120 >> 8),
        SITE_CELLS * z + 36 + i64::from(((h >> 8) & 255) * 120 >> 8),
    ];
    let kind = ((h >> 16) & 15) as usize;
    let rotation = ((h >> 20) & 3) as u8;
    Some((root, kind, rotation))
}

fn woodland_kind(roll: usize, cover: i64, arid: i64, cold: i64, wet: i64) -> usize {
    if cold >= 47 {
        if roll < 12 { WIND_PRUNED } else { 12 }
    } else if wet >= WET_MARGIN && cold < 39 {
        9 + (roll & 1)
    } else if cold >= 28 {
        [1, 2, 3, 3, 1, 2, 3, 11][roll & 7]
    } else if arid >= 38 {
        if roll < 10 { 4 + (roll & 1) } else { 12 + (roll & 1) }
    } else if cover >= WOODLAND_LITTER {
        [29, 3, 29, 5, 8, 29, 10, 2][roll & 7]
    } else {
        roll
    }
}

/// One independent understory or rock cluster per site. The weight comes
/// from the same native-lattice controls that choose forested sites.
fn field_site(terrain: &FbmTerrain, [x, z]: [i64; 2], seed: u32, cell: Cell) -> Option<(Cell, usize, u8)> {
    let key = hash(x, z, seed ^ 0xa32e09bf);
    let root = [
        SITE_CELLS * x + 26 + i64::from((key & 255) * 140 >> 8),
        SITE_CELLS * z + 26 + i64::from(((key >> 8) & 255) * 140 >> 8),
    ];
    if (cell.x - root[0]).abs() > 64 || (cell.z - root[1]).abs() > 64 {
        return None;
    }
    let (surface, woodland, [arid, cold], wet_margin) = terrain.native_flora_ecology(root[0], root[1]);
    if surface.visible_top != surface.ground_top {
        return None;
    }
    let roll = (key >> 17) & 15;
    let alternate = (key >> 24) & 1 != 0;
    let patch = community(root, seed);
    let kind = match surface.ground_surface {
        Material::Grass | Material::Soil if cold >= HEATH_COLD => {
            if wet_margin >= WET_MARGIN {
                match roll {
                    0..=9 => if alternate { 25 } else { 20 },
                    10..=13 => 17,
                    _ => if alternate { 24 } else { 16 },
                }
            } else if patch > 17 {
                match roll {
                    0..=10 => if alternate { 24 } else { 16 },
                    11..=13 => 17,
                    _ => if alternate { 26 } else { 18 },
                }
            } else if roll < 6 {
                if alternate { 26 } else { 18 }
            } else if roll < 9 {
                17
            } else {
                return None;
            }
        }
        Material::Grass | Material::Soil if woodland > 108 => match roll {
            0..=3 if woodland < 178 || wet_margin >= WET_MARGIN => 21,
            0..=3 => 14,
            4..=6 if woodland < 178 => 11,
            4..=6 => 28,
            7..=10 => 14,
            11..=12 if woodland >= WOODLAND_LITTER => 15,
            13 => 18,
            _ => return None,
        },
        Material::Grass if scale_cues_enabled() && roll < 5 && patch > 18 => {
            if alternate { 26 } else { 18 }
        }
        Material::Grass if roll < 3 && (!scale_cues_enabled() || roll == 0) => 18,
        Material::Grass if roll < 3 => 22,
        Material::Grass if roll < 14 && (patch > 8 || wet_margin >= WET_MARGIN) => 22,
        Material::Stone if roll < 11 => if arid >= 30 { if alternate { 27 } else { 19 } }
            else if alternate { 26 } else { 18 },
        Material::Sand if arid >= 30 && roll == 0 && patch > 17 => 23,
        Material::Soil if arid >= 30 && roll < 9 => {
            if roll < 6 { if alternate { 27 } else { 19 } } else { 23 }
        }
        _ => return None,
    };
    let rotation = ((key >> 21) & 3) as u8;
    if kind == 15 && !log_supported(terrain, root, surface.ground_top, rotation) {
        return None;
    }
    if is_rock(kind) && [(-11, 0), (11, 0), (0, -11), (0, 11)]
        .into_iter()
        .any(|(dx, dz)| {
            let c = terrain.column_cells(root[0] + dx, root[1] + dz);
            c.visible_top > c.ground_top || (c.ground_top - surface.ground_top).abs() > 8
        })
    {
        return None;
    }
    let embed = if is_rock(kind) { 6 } else if kind == 22 { 2 } else { 0 };
    Some((
        Cell { x: root[0], y: surface.ground_top - embed, z: root[1] },
        kind,
        rotation,
    ))
}

// Shared across the canonical queries, placement compute and ground-cover DDA.
fn community(cell: [i64; 2], seed: u32) -> i32 {
    crate::native_lattice::band(cell, 9, seed ^ 0xc893_a76d)
}

/// Conservative blade height for one aligned 8 m terrain patch.
/// The 32 m community field is bilinear over this entire patch.
pub fn grass_patch_cap(
    origin: [i64; 2],
    seed: u32,
    cold_min: i32,
    woodland: [i32; 2],
    dry: bool,
) -> i64 {
    if i64::from(cold_min) >= HEATH_COLD {
        return 2;
    }
    if i64::from(woodland[0]) >= WOODLAND_LITTER {
        return 4;
    }
    use crate::native_lattice::PITCH_CELLS;
    debug_assert!(origin.into_iter().all(|c| c % PITCH_CELLS == 0));
    let last = PITCH_CELLS - 1;
    if dry && [[0, 0], [last, 0], [0, last], [last, last]]
        .into_iter()
        .all(|[x, z]| community([origin[0] + x, origin[1] + z], seed) <= 32)
    {
        return if i64::from(woodland[1]) < WOODLAND_LITTER { 2 } else { 4 };
    }
    GRASS_HEIGHT
}

fn log_supported(terrain: &FbmTerrain, [x, z]: [i64; 2], ground: i64, rotation: u8) -> bool {
    [-35, 35].into_iter().all(|side| {
        let (x, z) = if rotation & 1 == 0 { (x + side, z) } else { (x, z + side) };
        let end = terrain.column_cells(x, z);
        end.visible_top == end.ground_top && (end.ground_top - ground).abs() <= 9
    })
}

fn clump_hash(tile: usize, x: usize, z: usize) -> u32 {
    let seed = (tile as u32).wrapping_mul(0x63a9_60ef);
    hash((x >> 4) as i64, (z >> 4) as i64, seed ^ 0x502c_a93d)
}

fn ground_pattern(tile: usize, x: usize, z: usize, sheltered: bool) -> u8 {
    pattern_in_clump(clump_hash(tile, x, z), x, z, sheltered)
}

#[inline]
fn pattern_in_clump(clump: u32, x: usize, z: usize, sheltered: bool) -> u8 {
    let blade = hash(x as i64, z as i64, clump ^ 0xa832_137f);
    // Rooted clumps have tufted interiors and gradually thin at their edges.
    // Centers stay far enough inside the sites to avoid a seam at tile edges.
    let center = |shift: u32| 5 + ((clump >> shift) & 7).min(5) as i32;
    let dx = (x & 15) as i32 - center(0);
    let dz = (z & 15) as i32 - center(5);
    let radius = (25 - dx * dx - dz * dz).max(0) as u32;
    let ribbons = (clump >> 12) & 7;
    if sheltered {
        if (blade & 255) >= 3 + radius * 3 {
            return 0;
        }
        let species = (clump >> 21) & 3;
        return (1 + radius * (2 + species) / 21 + ((blade >> 9) & 1)).min(4) as u8;
    }
    if (blade & 255) >= 22 + radius * 8 + ribbons * 5 {
        return 0;
    }
    let flower_cluster = (clump >> 19) & 15 < 4;
    if flower_cluster && radius > 6 && ((blade >> 8) & 7) < 3 {
        return 16 | (6 + ((blade >> 14) & 3)) as u8;
    }
    let species = (clump >> 23) & 3;
    (1 + radius * (3 + species) / 16 + ((blade >> 8) & 1)).min(GRASS_HEIGHT as u32) as u8
}

pub fn grass(terrain: &FbmTerrain, x: i64, z: i64, column: TerrainColumn) -> (i64, bool) {
    if column.visible_top != column.ground_top
        || !matches!(column.ground_surface, Material::Grass | Material::Soil)
    {
        return (0, false);
    }
    let (_, woodland, [_, cold], wet_margin) = terrain.native_flora_ecology(x, z);
    let heath = cold >= HEATH_COLD;
    if column.ground_surface == Material::Soil && !heath {
        return (0, false);
    }
    use crate::native_lattice::{detail, PITCH_CELLS};
    let seed = relief_seed(terrain.seed());
    let tile = detail::tile_index([x.div_euclid(PITCH_CELLS), z.div_euclid(PITCH_CELLS)], seed);
    let code = ground_pattern(
        tile,
        x.rem_euclid(PITCH_CELLS) as usize,
        z.rem_euclid(PITCH_CELLS) as usize,
        heath || woodland >= WOODLAND_LITTER,
    );
    let height = i64::from(code & 15);
    if heath {
        ((height + 1).div_euclid(2).min(4), false)
    } else if woodland >= WOODLAND_LITTER {
        (height, false)
    } else if height > 2 && wet_margin < WET_MARGIN && community([x, z], seed) <= 32 {
        ((height + 1).div_euclid(4).min(2), false)
    } else {
        (height, code & 16 != 0)
    }
}

pub fn grass_material(c: Cell, terrain: &FbmTerrain, column: TerrainColumn) -> Option<Material> {
    let y = c.y - column.ground_top;
    if !(0..GRASS_HEIGHT).contains(&y) {
        return None;
    }
    let (height, flower) = grass(terrain, c.x, c.z, column);
    if y >= height {
        return None;
    }
    Some(if flower && y == height - 1 {
        Material::Flower
    } else {
        Material::Leaf
    })
}

/// Lower 16 bits preserve the terrain bound and mean. At leaves the upper
/// bytes store alternate native cover heights. Interior nodes store the
/// tallest possible blade in the footprint, before habitat can shorten it.
pub fn cover_atlas() -> &'static [u32] {
    use crate::native_lattice::detail;
    static ATLAS: OnceLock<Vec<u32>> = OnceLock::new();
    ATLAS.get_or_init(|| cover_tiles(0..detail::atlas().len() / detail::NODES))
}

/// Build only the requested layers for transient GPU uploads. Each layer
/// is root first and uses the same native cell indices as the relief atlas.
pub fn cover_tiles(tiles: std::ops::Range<usize>) -> Vec<u32> {
    use crate::native_lattice::{detail, PITCH_CELLS};
    let original = detail::atlas();
    assert!(tiles.end <= original.len() / detail::NODES);
    let mut result = vec![0; tiles.len() * detail::NODES];
    let per_worker = tiles.len().div_ceil(8).max(1);
    std::thread::scope(|scope| {
        for (group, layers) in result.chunks_mut(per_worker * detail::NODES).enumerate() {
            let first = tiles.start + group * per_worker;
            scope.spawn(move || {
                let side = PITCH_CELLS as usize;
                let offset = |width: usize| (width * width - 1) / 3;
                for (i, levels) in layers.chunks_exact_mut(detail::NODES).enumerate() {
                    let tile = first + i;
                    let relief = &original[tile * detail::NODES..][..detail::NODES];
                    for z in 0..side {
                        for x0 in (0..side).step_by(16) {
                            let clump = clump_hash(tile, x0, z);
                            for x in x0..x0 + 16 {
                                let at = offset(side) + z * side + x;
                                let open = pattern_in_clump(clump, x, z, false);
                                let sheltered = pattern_in_clump(clump, x, z, true);
                                levels[at] = u32::from(relief[at])
                                    | (u32::from(sheltered) << 16)
                                    | (u32::from(open) << 24);
                            }
                        }
                    }
                    let mut width = side / 2;
                    while width > 0 {
                        let parent = offset(width);
                        let child = offset(2 * width);
                        for z in 0..width {
                            for x in 0..width {
                                let first = child + 2 * (z * 2 * width + x);
                                let children = [
                                    first, first + 1, first + 2 * width, first + 2 * width + 1,
                                ];
                                let leaves = 2 * width == side;
                                let (maximum, sheltered) = children.into_iter().map(|i| {
                                    let child = levels[i];
                                    let sheltered = if leaves { (child >> 16) & 15 } else { child >> 28 };
                                    (((child >> 24) & 15).max(sheltered), sheltered)
                                }).fold((0, 0), |(maximum, sheltered), (child_max, child_sheltered)| {
                                    (maximum.max(child_max), sheltered.max(child_sheltered))
                                });
                                let i = parent + z * width + x;
                                levels[i] = u32::from(relief[i]) | (maximum << 24) | (sheltered << 28);
                            }
                        }
                        width /= 2;
                    }
                }
            });
        }
    });
    result
}

/// Seed-grown reference archetypes shared by all worlds. A site's seed
/// chooses its archetype and quarter turn at every viewing distance.
pub fn templates() -> &'static [Arc<PlantModel>; TEMPLATE_COUNT] {
    static MODELS: OnceLock<[Arc<PlantModel>; TEMPLATE_COUNT]> = OnceLock::new();
    MODELS.get_or_init(|| {
        // Each slot combines the original canonical branch strokes and
        // foliage clusters at native resolution.
        let variants = [
            living_flora::CONIFER,
            living_flora::CONIFER + 1,
            living_flora::CONIFER + 2,
            living_flora::CONIFER + 3,
            living_flora::CONIFER + 5,
            living_flora::CONIFER + 7,
            living_flora::ASPEN,
            living_flora::ASPEN + 1,
            living_flora::ASPEN + 3,
            living_flora::ALDER,
            living_flora::ALDER + 2,
            living_flora::SAPLING + 2,
            living_flora::SHRUB,
            living_flora::SHRUB + 1,
            living_flora::SHRUB + 3,
            living_flora::SHRUB + 5,
        ];
        std::array::from_fn(|i| {
            let seed = 0xad31_3282_5c16_65d7u64.wrapping_mul(i as u64 + 1);
            if i < 11 {
                return Arc::new(living_flora::mature_canopy(seed, variants[i]));
            }
            if i == BROADLEAF || i == WIND_PRUNED {
                return Arc::new(living_flora::habitat_tree(seed, i == WIND_PRUNED));
            }
            if is_rock(i) {
                return Arc::new(living_flora::broken_stone(
                    seed,
                    i == 19 || i == 27,
                    scale_cues_enabled() && (i == 26 || i == 27),
                ));
            }
            if i == 16 || i == 24 {
                return Arc::new(living_flora::dwarf_heath(seed, i == 24));
            }
            if i == 22 {
                return Arc::new(living_flora::meadow_flowers(seed));
            }
            if matches!(i, 17 | 20 | 21 | 25 | 28) {
                let variant = match i {
                    17 => living_flora::CUSHION + 1,
                    20 => living_flora::RUSH + 2,
                    25 => living_flora::RUSH,
                    21 => living_flora::FERN + 3,
                    _ => living_flora::FERN + 2,
                };
                return Arc::new(living_flora::woodland_floor_patch(seed, variant));
            }
            if i == 15 {
                return Arc::new(living_flora::fallen_wood(0x6ec7b2b2));
            }
            let (species, variant) = match i {
                12 => (Species::Grass, living_flora::FERN + 1),
                14 => (Species::Grass, living_flora::MOSS + 2),
                23 => (Species::Grass, living_flora::TUSSOCK + 3),
                _ => (Species::Rowan, variants[i]),
            };
            model_for(&PlantRecord {
                species,
                root: Cell { x: 0, y: 0, z: 0 },
                seed,
                variant,
                rotation: 0,
            })
        })
    })
}

fn woody_root(terrain: &FbmTerrain, seed: u32, site: [i64; 2], cell: Cell) -> Option<(Cell, usize, u8)> {
    let ([x, z], kind, rotation) = woody_site(site, seed)?;
    if (cell.x - x).abs() > TREE_RADIUS || (cell.z - z).abs() > TREE_RADIUS {
        return None;
    }
    let (surface, woodland, [arid, cold], wet) = terrain.native_flora_ecology(x, z);
    let substrate = surface.ground_surface == Material::Grass
        || (surface.ground_surface == Material::Soil && woodland >= WOODLAND_LITTER);
    if surface.visible_top != surface.ground_top || !substrate
        || i64::from(hash(x, z, seed ^ 0x3226a851) & 255) >= woodland
    {
        return None;
    }
    let kind = woodland_kind(kind, woodland, arid, cold, wet);
    if kind == 15 && !log_supported(terrain, [x, z], surface.ground_top, rotation) {
        return None;
    }
    let embed = if is_mature_tree(kind) { 4 } else { 0 };
    Some((Cell { x, y: surface.ground_top - embed, z }, kind, rotation))
}

pub fn voxel(terrain: &FbmTerrain, cell: Cell, blocking_only: bool) -> Option<PlantVoxel> {
    let seed = relief_seed(terrain.seed());
    let mut leaf = None;
    for x in (cell.x - TREE_RADIUS).div_euclid(SITE_CELLS)
        ..=(cell.x + TREE_RADIUS).div_euclid(SITE_CELLS)
    {
        for z in (cell.z - TREE_RADIUS).div_euclid(SITE_CELLS)
            ..=(cell.z + TREE_RADIUS).div_euclid(SITE_CELLS)
        {
            let sites = [
                woody_root(terrain, seed, [x, z], cell),
                field_site(terrain, [x, z], seed, cell),
            ];
            for (root, kind, rotation) in sites.into_iter().flatten() {
                let record = PlantRecord { species: Species::Rowan, seed: 0, variant: 0, rotation, root };
                let Some(mut voxel) = templates()[kind].voxel(record.local_cell(cell)) else {
                    continue;
                };
                voxel.cell = cell;
                if voxel.material.is_blocking() {
                    return Some(voxel);
                }
                leaf = leaf.or(Some(voxel));
            }
        }
    }
    if blocking_only {
        return None;
    }
    leaf.or_else(|| {
        let column = terrain.column_cells(cell.x, cell.z);
        grass_material(cell, terrain, column).map(|material| PlantVoxel {
            cell,
            material,
            color: material.color(),
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn partial_cover_atlas_preserves_native_samples_and_ancestor_bounds() {
        use crate::native_lattice::{detail, PITCH_CELLS};
        let side = PITCH_CELLS as usize;
        let offset = |width: usize| (width * width - 1) / 3;
        let range = 253..256;
        let cover = cover_tiles(range.clone());
        assert_eq!(cover.len(), range.len() * detail::NODES);
        for (tile, nodes) in range.zip(cover.chunks_exact(detail::NODES)) {
            let relief = &detail::atlas()[tile * detail::NODES..][..detail::NODES];
            for (word, &ground) in nodes.iter().zip(relief) {
                assert_eq!(*word as u16, ground);
            }
            for z in 0..side {
                for x in 0..side {
                    let word = nodes[offset(side) + z * side + x];
                    assert_eq!((word >> 24) as u8, ground_pattern(tile, x, z, false));
                    assert_eq!((word >> 16) as u8, ground_pattern(tile, x, z, true));
                }
            }
            let mut width = side / 2;
            while width > 0 {
                for z in 0..width {
                    for x in 0..width {
                        let child_width = 2 * width;
                        let i = offset(child_width) + 2 * (z * child_width + x);
                        let children = [i, i + 1, i + child_width, i + child_width + 1];
                        let sheltered = children.map(|j| {
                            if child_width == side { (nodes[j] >> 16) & 15 } else { nodes[j] >> 28 }
                        }).into_iter().max().unwrap();
                        let open = children.map(|j| (nodes[j] >> 24) & 15).into_iter().max().unwrap();
                        assert_eq!(nodes[offset(width) + z * width + x] >> 24, open.max(sheltered) | (sheltered << 4));
                    }
                }
                width /= 2;
            }
        }
    }

    #[test]
    fn shared_models_and_grass_fit_their_conservative_bounds() {
        for (kind, model) in templates().iter().enumerate() {
            assert!(!model.voxels.is_empty());
            let radius = if !is_mature_tree(kind) { 64 } else { TREE_RADIUS };
            for v in &model.voxels {
                assert!(v.cell.x.abs() <= radius && v.cell.z.abs() <= radius, "template {kind}, {:?}", v.cell);
                assert!(v.cell.y >= 0);
            }
        }
        for x in -40..40 {
            for z in -40..40 {
                for sheltered in [false, true] {
                    let height = i64::from(
                        ground_pattern(17, (x + 40) as usize, (z + 40) as usize, sheltered) & 15,
                    );
                    assert!((0..=GRASS_HEIGHT).contains(&height));
                }
                if let Some(([rx, rz], kind, rotation)) = woody_site([x, z], 17) {
                    assert_eq!(
                        [rx.div_euclid(SITE_CELLS), rz.div_euclid(SITE_CELLS)],
                        [x, z]
                    );
                    assert!(kind < TEMPLATE_COUNT && rotation < 4);
                }
            }
        }
    }
}
