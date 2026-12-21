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
pub const TEMPLATE_COUNT: usize = 32;
pub const BROADLEAF: usize = 29;
pub const WIND_PRUNED: usize = 30;
pub const GROVE_ELDER: usize = 31;

pub fn is_mature_tree(kind: usize) -> bool {
    kind < 11 || kind == BROADLEAF || kind == WIND_PRUNED || kind == GROVE_ELDER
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
    let threshold = (44 + (grove * 176 >> 8) + (grove - 156).max(0)
        + (grove - 128) / 2).clamp(0, 256);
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
    } else if cover >= 180 && roll & 3 == 0 {
        GROVE_ELDER
    } else if cover >= WOODLAND_LITTER {
        [29, 3, 29, 5, 8, 29, 10, 2][roll & 7]
    } else {
        roll
    }
}

/// One independent understory or rock cluster per site. The weight comes
/// from the same native-lattice controls that choose forested sites.
fn field_site(terrain: &FbmTerrain, [x, z]: [i64; 2], seed: u32) -> Option<(Cell, usize, u8)> {
    let key = hash(x, z, seed ^ 0xa32e09bf);
    let root = [
        SITE_CELLS * x + 26 + i64::from((key & 255) * 140 >> 8),
        SITE_CELLS * z + 26 + i64::from(((key >> 8) & 255) * 140 >> 8),
    ];
    let roll = (key >> 17) & 15;
    let (surface, woodland, [arid, cold], wet_margin) = terrain.native_flora_ecology(root[0], root[1]);
    if surface.visible_top != surface.ground_top {
        return None;
    }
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
            } else if patch > 9 + (cold as i32 - HEATH_COLD as i32) / 3 {
                match roll {
                    0..=10 => if alternate { 24 } else { 16 },
                    11..=13 => 17,
                    _ => if alternate { 26 } else { 18 },
                }
            } else if roll < 4 {
                if alternate { 26 } else { 18 }
            } else if roll < 7 {
                17
            } else {
                return None;
            }
        }
        // A second canopy cohort occupies humid, high-productivity patches.
        // The 32 m community field leaves gaps for saplings and forest floor.
        Material::Grass | Material::Soil if woodland >= 158 && cold < 46 && arid < 40
            && i64::from((key >> 8) & 255) < (2 * (woodland - 158) + 2 * i64::from(patch)).clamp(0, 218) =>
        {
            if wet_margin >= WET_MARGIN { 9 + usize::from(alternate) }
            else if cold >= 28 { if alternate { 3 } else { 2 } }
            else if alternate { GROVE_ELDER } else { BROADLEAF }
        }
        Material::Grass | Material::Soil if woodland > 108 && patch < -16 => match roll {
            0..=2 if wet_margin >= WET_MARGIN => 21,
            0..=3 => 14,
            4..=5 if woodland >= WOODLAND_LITTER => 15,
            6 => 18,
            _ => return None,
        },
        Material::Grass | Material::Soil if woodland > 108 => match roll {
            0..=3 if woodland < 178 || wet_margin >= WET_MARGIN => 21,
            0..=3 => 14,
            4..=6 if woodland < 178 || patch >= 24 => 11,
            4..=6 => 28,
            7..=10 => 14,
            11..=12 if woodland >= WOODLAND_LITTER => 15,
            13 => 18,
            14..=15 if woodland >= 180 && cold < 28 && arid < 38 && patch > 6 => {
                if alternate { GROVE_ELDER } else { BROADLEAF }
            }
            _ => return None,
        },
        Material::Grass if scale_cues_enabled() && roll < 5 && patch > 18 => {
            if alternate { 26 } else { 18 }
        }
        Material::Grass if roll < 3 && patch > 13 && (!scale_cues_enabled() || roll == 0) => 18,
        Material::Grass if roll < 3 => 22,
        Material::Grass if roll < 14 && (patch > 8 || wet_margin >= WET_MARGIN) => 22,
        Material::Stone if roll < 11 => if arid >= 30 { if alternate { 27 } else { 19 } }
            else if alternate { 26 } else { 18 },
        Material::Sand if arid >= 30 && roll == 0 && patch > 17 => 23,
        Material::Soil if arid >= 30 && (wet_margin >= WET_MARGIN || patch > 5) && roll < 9 => {
            if roll < 5 { if alternate { 27 } else { 19 } } else { 23 }
        }
        _ => return None,
    };
    if terrain.natural_root_is_carved(root[0], root[1], surface.ground_top) {
        return None;
    }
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
    let embed = if is_rock(kind) { 6 } else if is_mature_tree(kind) { 4 } else if kind == 22 { 2 } else { 0 };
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
    let cover = habitat_grass(terrain, x, z, column);
    if cover.0 > 0 && terrain.natural_root_is_carved(x, z, column.ground_top) {
        return (0, false);
    }
    cover
}

fn habitat_grass(terrain: &FbmTerrain, x: i64, z: i64, column: TerrainColumn) -> (i64, bool) {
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
    MODELS.get_or_init(|| std::array::from_fn(|i| Arc::clone(template(i))))
}

// A collision probe may touch a single rock long before any canopy is
// visible. Keep each canonical model shared with the full render atlas.
fn template(i: usize) -> &'static Arc<PlantModel> {
    static SLOTS: [OnceLock<Arc<PlantModel>>; TEMPLATE_COUNT] = [const { OnceLock::new() }; TEMPLATE_COUNT];
    SLOTS[i].get_or_init(|| {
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
        let seed = 0xad31_3282_5c16_65d7u64.wrapping_mul(i as u64 + 1);
        if i < 11 {
            return Arc::new(living_flora::mature_canopy(seed, variants[i]));
        }
        if matches!(i, BROADLEAF | WIND_PRUNED | GROVE_ELDER) {
            use living_flora::CrownForm;
            let form = match i {
                WIND_PRUNED => CrownForm::WindPruned,
                GROVE_ELDER => CrownForm::GroveElder,
                _ => CrownForm::Broadleaf,
            };
            return Arc::new(living_flora::habitat_tree(seed, form));
        }
        if is_rock(i) {
            return Arc::new(living_flora::broken_stone(
                seed,
                i == 19 || i == 27,
                scale_cues_enabled() && (i == 26 || i == 27),
            ));
        }
        if let Some(model) = understory_model(i, false) {
            return Arc::new(model);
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
}

// The original grouped plants are rebuilt only to translate a previously
// saved local removal mask. Both generations use the same planted root key.
pub(crate) fn understory_model(kind: usize, legacy_patch: bool) -> Option<PlantModel> {
    let seed = 0xad31_3282_5c16_65d7u64.wrapping_mul(kind as u64 + 1);
    Some(match kind {
        16 | 24 => living_flora::dwarf_heath(seed, kind == 24, legacy_patch),
        22 => living_flora::meadow_flowers(seed, legacy_patch),
        17 | 20 | 21 | 25 | 28 => {
            let variant = match kind {
                17 => living_flora::CUSHION + 1,
                20 => living_flora::RUSH + 2,
                25 => living_flora::RUSH,
                21 => living_flora::FERN + 3,
                _ => living_flora::FERN + 2,
            };
            living_flora::woodland_floor_patch(seed, variant, legacy_patch)
        }
        _ => return None,
    })
}

fn woody_root(terrain: &FbmTerrain, seed: u32, site: [i64; 2]) -> Option<(Cell, usize, u8)> {
    let ([x, z], kind, rotation) = woody_site(site, seed)?;
    let (surface, woodland, [arid, cold], wet) = terrain.native_flora_ecology(x, z);
    let substrate = surface.ground_surface == Material::Grass
        || (surface.ground_surface == Material::Soil && woodland >= WOODLAND_LITTER);
    if surface.visible_top != surface.ground_top || !substrate
        || i64::from(hash(x, z, seed ^ 0x3226a851) & 255) >= woodland
    {
        return None;
    }
    if terrain.natural_root_is_carved(x, z, surface.ground_top) {
        return None;
    }
    let kind = woodland_kind(kind, woodland, arid, cold, wet);
    if kind == 15 && !log_supported(terrain, [x, z], surface.ground_top, rotation) {
        return None;
    }
    let embed = if is_mature_tree(kind) { 4 } else { 0 };
    Some((Cell { x, y: surface.ground_top - embed, z }, kind, rotation))
}

type SiteRoots = [Option<(Cell, usize, u8)>; 2];

#[derive(Clone, Copy)]
struct CachedSite {
    source: u64,
    site: [i64; 2],
    roots: SiteRoots,
}

// Nearby hull probes, footsteps and excavation neighbors revisit the same
// planting sites at different heights. Site plans depend on the immutable
// terrain identity (including runway), while edits still override each cell.
fn roots_for_site(terrain: &FbmTerrain, seed: u32, site: [i64; 2]) -> SiteRoots {
    thread_local! {
        static SITES: [std::cell::Cell<Option<CachedSite>>; 256] =
            const { [const { std::cell::Cell::new(None) }; 256] };
    }
    let compute = || [woody_root(terrain,seed,site), field_site(terrain,site,seed)];
    let source = terrain.lattice_identity();
    if source == 0 { return compute(); }
    let slot = (site[0].wrapping_add(site[1].wrapping_mul(37)) as usize) & 255;
    SITES.with(|cache| {
        if let Some(hit) = cache[slot].get() {
            if hit.source == source && hit.site == site { return hit.roots; }
        }
        let roots = compute();
        cache[slot].set(Some(CachedSite { source, site, roots }));
        roots
    })
}

// Conservative exclusive ceilings in native cells for both rock scales.
// The model bounds test checks every generated voxel against these bands.
fn template_ceiling(kind: usize) -> i64 {
    if is_mature_tree(kind) { 416 } else if kind == 11 { 144 } else { 48 }
}

// Native physics queries test individual plant cells. The model is already
// sorted by (x,y,z). Bound the search to one x slice and eight Y rows,
// preserving the original voxel records, even where crowns interlock.
pub(crate) fn template_voxel(kind: usize, cell: Cell) -> Option<PlantVoxel> {
    static ROWS: [OnceLock<Vec<u32>>; TEMPLATE_COUNT] = [const { OnceLock::new() }; TEMPLATE_COUNT];
    if !(0..template_ceiling(kind)).contains(&cell.y) {
        return None;
    }
    let model = template(kind);
    let min = model.min;
    let max = model.max;
    if cell.x < min.x || cell.x >= max.x || cell.y < min.y || cell.y >= max.y
        || cell.z < min.z || cell.z >= max.z {
        return None;
    }
    let bands = ((max.y - min.y + 7) / 8) as usize;
    let key = |c: Cell| (c.x-min.x) as usize * bands + ((c.y-min.y) as usize >> 3);
    let rows = ROWS[kind].get_or_init(|| {
        let groups = (max.x-min.x) as usize * bands;
        let mut rows = Vec::with_capacity(groups + 1);
        let mut pos = 0;
        for group in 0..groups {
            rows.push(pos as u32);
            while pos < model.voxels.len() && key(model.voxels[pos].cell) == group {
                pos += 1;
            }
        }
        debug_assert_eq!(pos, model.voxels.len());
        rows.push(pos as u32);
        rows
    });
    let index = key(cell);
    let band = &model.voxels[rows[index] as usize..rows[index + 1] as usize];
    let i = band.binary_search_by_key(&cell, |v| v.cell).ok()?;
    Some(band[i])
}

/// Native plant instances whose source footprint covers the queried column.
pub fn nearby_plants(
    terrain: &FbmTerrain,
    cell: Cell,
) -> impl Iterator<Item = (usize, PlantRecord)> + '_ {
    let seed = relief_seed(terrain.seed());
    let sites = |p: i64| {
        (p - TREE_RADIUS).div_euclid(SITE_CELLS)..=(p + TREE_RADIUS).div_euclid(SITE_CELLS)
    };
    sites(cell.x).flat_map(move |x| {
        sites(cell.z).flat_map(move |z| {
            roots_for_site(terrain, seed, [x, z])
                .into_iter()
                .enumerate()
                .filter_map(move |(slot, plant)| {
                    let (root, kind, rotation) = plant?;
                    let reach = if slot == 0 || is_mature_tree(kind) {
                        TREE_RADIUS
                    } else {
                        64
                    };
                    if (cell.x - root.x).abs() > reach || (cell.z - root.z).abs() > reach {
                        return None;
                    }
                    Some((
                        kind,
                        PlantRecord {
                            species: Species::Rowan,
                            seed: 0,
                            variant: 0,
                            rotation,
                            root,
                        },
                    ))
                })
        })
    })
}

pub fn voxel(terrain: &FbmTerrain, cell: Cell, blocking_only: bool) -> Option<PlantVoxel> {
    model_voxel_masked(terrain, cell, blocking_only, |_, _, _| false).or_else(|| {
        if blocking_only {
            return None;
        }
        let column = terrain.column_cells(cell.x, cell.z);
        grass_material(cell, terrain, column).map(|material| PlantVoxel {
            cell,
            material,
            color: material.color(),
        })
    })
}

pub(crate) fn model_voxel_masked(
    terrain: &FbmTerrain,
    cell: Cell,
    blocking_only: bool,
    removed: impl Fn(&PlantRecord, usize, Cell) -> bool,
) -> Option<PlantVoxel> {
    let mut leaf = None;
    for (kind, record) in nearby_plants(terrain, cell) {
        let local = record.local_cell(cell);
        let Some(mut voxel) = template_voxel(kind, local) else {
            continue;
        };
        if removed(&record, kind, local) {
            continue;
        }
        voxel.cell = cell;
        if voxel.material.is_blocking() {
            return Some(voxel);
        }
        leaf = leaf.or(Some(voxel));
    }
    if blocking_only {
        None
    } else {
        leaf
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_natural_cave_cannot_sprout_boulders_or_blades_above_its_opening() {
        use crate::{FbmParams, FbmRecipe, World};
        let seed = 6401777571733596131;
        let terrain = FbmTerrain::new(seed, FbmParams { recipe: FbmRecipe::Eroded, ..Default::default() })
            .unwrap().with_native_detail();
        let [x, z] = [-55996, -170808];
        let ground = terrain.column_cells(x, z).ground_top;
        assert!(terrain.natural_root_is_carved(x, z, ground));
        let site = [x.div_euclid(SITE_CELLS), z.div_euclid(SITE_CELLS)];
        assert!(field_site(&terrain, site, relief_seed(seed)).is_none());
        let world = World::from_fbm_terrain(terrain.clone()).with_vegetation().with_module_flora(true);
        let cave = terrain.natural_rock_at(x, z).unwrap();
        let (lo, hi) = cave.overlay_columns();
        let exposed_blade = (lo[1]..hi[1]).find_map(|z| (lo[0]..hi[0]).find_map(|x| {
            let col = terrain.column_cells(x,z);
            (habitat_grass(&terrain, x, z, col).0 > 0 && terrain.natural_root_is_carved(x, z, col.ground_top))
                .then_some((Cell {x, y: col.ground_top, z}, col))
        })).expect("cave cuts native grassland");
        let (cell, col) = exposed_blade;
        assert_eq!(grass(&terrain, cell.x, cell.z, col), (0,false));
        assert_eq!(world.column(cell.x,cell.z).terrain_and_ground_cover(cell.y), Material::Air);
    }

    #[test]
    fn native_understory_has_one_grounded_crown_on_a_seeded_slope() {
        use std::collections::HashSet;
        use crate::{FbmParams, FbmRecipe, World};
        for kind in [16, 17, 20, 21, 22, 24, 25, 28] {
            let model = &templates()[kind];
            let mut pending: HashSet<Cell> = model.voxels.iter().map(|v| v.cell).collect();
            let mut queue = vec![Cell::default()];
            assert!(pending.remove(&queue[0]), "missing native root in kind {kind}");
            while let Some(p) = queue.pop() {
                for n in [Cell { x: p.x-1, ..p }, Cell { x: p.x+1, ..p },
                    Cell { y: p.y-1, ..p }, Cell { y: p.y+1, ..p },
                    Cell { z: p.z-1, ..p }, Cell { z: p.z+1, ..p }] {
                    if pending.remove(&n) { queue.push(n); }
                }
            }
            assert!(pending.is_empty(), "unsupported cells in kind {kind}");
        }
        let seed = 6401777571733596131;
        let terrain = FbmTerrain::new(seed, FbmParams { recipe: FbmRecipe::Eroded, ..Default::default() })
            .unwrap().with_native_detail();
        let world = World::from_fbm_terrain(terrain.clone()).with_vegetation().with_module_flora(true);
        let old_fern = understory_model(21, true).unwrap();
        let (kind, record, previous_fern) = (0i64..32).find_map(|radius| {
            (-radius..=radius).flat_map(|x| (-radius..=radius).map(move |z| [x,z]))
                .filter(|&[x,z]| x.abs().max(z.abs()) == radius)
                .find_map(|site| {
                    let (root, kind, rotation) = field_site(&terrain, site, relief_seed(seed))?;
                    if kind != 21 { return None; }
                    let record = PlantRecord { root, rotation, species: Species::Rowan, seed: 0, variant: 0 };
                    let previous = old_fern.voxels.iter().filter(|v| v.cell.y == 0).find_map(|v| {
                        let p = record.world_cell(v.cell);
                        (p.y - world.column(p.x,p.z).ground_height_cells() >= 10
                            && world.material(p) == Material::Air).then_some(p)
                    })?;
                    Some((kind, record, previous))
                })
        }).expect("seeded woodland has a fern on a substantial native slope");
        let root = record.root;
        assert!(world.column(root.x,root.z).material_without_fluid(root.y-1).is_blocking());
        assert_eq!(world.material(previous_fern), Material::Air);
        eprintln!("Seeded fern slope root {root:?}, rotation {}, former air patch {previous_fern:?}", record.rotation);
        for v in &templates()[kind].voxels {
            let p = record.world_cell(v.cell);
            if world.column(p.x,p.z).material_without_fluid(p.y) == Material::Air {
                assert_eq!(world.material(p), v.material);
            }
        }
    }

    #[test]
    fn template_rows_preserve_solid_cells_and_canopy_gaps() {
        for (kind, model) in templates().iter().enumerate() {
            for voxel in model.voxels.iter().step_by(17) {
                let p = voxel.cell;
                for y in [p.y, p.y - 1, p.y + 8] {
                    let cell = Cell { y, ..p };
                    assert_eq!(template_voxel(kind, cell), model.voxel(cell));
                }
            }
        }
    }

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
            assert!(Arc::ptr_eq(model, template(kind)));
            let radius = if !is_mature_tree(kind) { 64 } else { TREE_RADIUS };
            for v in &model.voxels {
                assert!(v.cell.x.abs() <= radius && v.cell.z.abs() <= radius, "template {kind}, {:?}", v.cell);
                assert!((0..template_ceiling(kind)).contains(&v.cell.y), "template {kind}");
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
