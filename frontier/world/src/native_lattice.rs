//! A fixed world-space control lattice defining exact integer voxel columns.
use crate::{terrain::TerrainColumn, FbmTerrain, Material};
use std::cell::RefCell;

pub mod detail;

pub const PITCH_CELLS: i64 = 128;
pub const RELIEF_MAX: i64 = 3;
pub const DRY_HEAD_DROP: i64 = 1;
pub const MAX_COVER_DEPTH: u16 = 2047;

pub fn relief_seed(seed: u64) -> u32 {
    (seed ^ (seed >> 32)) as u32
}

pub fn interpolate(corners: [i64; 4], local: [i64; 2], width: i64) -> i64 {
    let [u, v] = local.map(|p| 2 * p + 1);
    let d = 2 * width;
    let [a, b, c, e] = corners;
    let north = a * (d - u) + b * u;
    let south = c * (d - u) + e * u;
    (north * (d - v) + south * v).div_euclid(d * d)
}

/// Extend channel heads to dry controls across the bank. A high cliff carries
/// the neighboring water plane along the shore. A dry lowland stays dry.
pub fn patch_water_heads(heights: [i64; 4], stages: [Option<i64>; 4]) -> [i64; 4] {
    std::array::from_fn(|i| {
        if let Some(stage) = stages[i] {
            return stage;
        }
        let (across, lower) = match (stages[i ^ 1], stages[i ^ 2]) {
            (Some(x), Some(z)) => {
                let level = stages[i ^ 3].map_or((x + z).div_euclid(2), |opposite| {
                    (x + z - opposite).clamp(x.min(z), x.max(z))
                });
                (level, x.min(z))
            }
            (Some(h), None) | (None, Some(h)) => (h, h),
            (None, None) => {
                let h = stages[i ^ 3].unwrap_or(heights[i]);
                (h, h)
            }
        };
        // A dry control well below the neighboring stage lies on an
        // unsupported slope. Its signed dry depth must stop the shoreline
        // before a thin film stretches down the full lattice interval.
        // At a waterfall a dry lip beside the lower pool can also see
        // the much higher upper channel. The lowest incident wet stage
        // determines whether this dry control really hangs off a cliff.
        let unsupported = (lower - heights[i] - 16).max(0);
        across.min(heights[i] - DRY_HEAD_DROP - unsupported)
    })
}

fn water_heads(corners: [TerrainColumn; 4]) -> [i64; 4] {
    patch_water_heads(
        corners.map(|c| c.ground_top),
        corners.map(|c| (c.visible_top > c.ground_top).then_some(c.visible_top)),
    )
}

fn hash(x: i64, z: i64, seed: u32) -> i32 {
    let mut v = (x as u32).wrapping_mul(0x9e3779b9) ^ (z as u32).wrapping_mul(0x85ebca6b) ^ seed;
    v = (v ^ (v >> 16)).wrapping_mul(0x7feb352d);
    v = (v ^ (v >> 15)).wrapping_mul(0x846ca68b);
    ((v ^ (v >> 16)) & 255) as i32 - 128
}

pub(crate) fn band([x, z]: [i64; 2], power: u32, seed: u32) -> i32 {
    let width = 1 << power;
    let [u, v] = [x, z].map(|c| c as i32 & (width - 1));
    let [x, z] = [x >> power, z >> power];
    let a = hash(x, z, seed) * (width - u) + hash(x + 1, z, seed) * u;
    let b = hash(x, z + 1, seed) * (width - u) + hash(x + 1, z + 1, seed) * u;
    (a * (width - v) + b * v) >> (2 * power)
}

pub(crate) fn streambed_surface(column: &mut TerrainColumn, cell: [i64; 2], seed: u32) {
    if column.visible_top <= column.ground_top {
        return;
    }
    if column.ground_surface == Material::Grass {
        // A dry bank control can own the nearest material inside a shallow
        // wet cell. The rooted surface ends at the actual waterline.
        column.ground_surface = column.ground_subsurface;
    } else if column.ground_surface == Material::Sand && column.ground_subsurface == Material::Stone
    {
        let cobbles =
            2 * band(cell, 2, seed ^ 0xa71f_92d3) + hash(cell[0], cell[1], seed ^ 0x17f3_41a9);
        if cobbles > 20 {
            column.ground_surface = Material::Stone;
        }
    }
}

pub fn relief(cell: [i64; 2], seed: u32) -> i64 {
    i64::from((3 * band(cell, 4, seed) + band(cell, 2, seed ^ 0x2d1189a1)) >> 7)
}

// Fixed-point weights shared with native_lattice.wgsl. Interpolating weights
// at column centers keeps the transition independent of tile ownership.
pub const RELIEF_FULL: i64 = 64;

pub fn relief_weight(column: TerrainColumn) -> i64 {
    relief_weight_from_tag(column.ground_surface as u8, column.visible_top > column.ground_top)
}

pub fn relief_weight_from_tag(material: u8, wet: bool) -> i64 {
    if wet {
        return 0;
    }
    match material {
        m if m == Material::Stone as u8 => RELIEF_FULL,
        m if m == Material::Soil as u8 => 18,
        m if m == Material::Grass as u8 || m == Material::Snow as u8 => 12,
        m if m == Material::Ice as u8 => 8,
        m if m == Material::Sand as u8 => 5,
        _ => 0,
    }
}

pub fn scale_relief(height: i64, weight: i64) -> i64 {
    (height * weight + RELIEF_FULL / 2).div_euclid(RELIEF_FULL)
}

#[derive(Clone, Copy)]
struct CachedControl {
    origin: [i64; 2],
    column: TerrainColumn,
    woodland: i64,
    climate: [i64; 2],
}

thread_local! {
    // Thread-local sampling also serves physics and the parallel native
    // caches. Identical source clones share the key without holding a lock.
    static CONTROLS: RefCell<(u64, Vec<Option<CachedControl>>)> =
        RefCell::new((0, vec![None; 4096]));
}

pub(crate) fn column(terrain: &FbmTerrain, identity: u64, cell: [i64; 2]) -> TerrainColumn {
    sample(terrain, identity, cell).0
}

fn control_stencil<const N: usize>(terrain: &FbmTerrain, identity: u64, origin: [i64;2],
                                  offsets: [[i64;2];N]) -> [CachedControl;N] {
    CONTROLS.with(|cache| {
        let mut cache = cache.borrow_mut();
        if cache.0 != identity {
            cache.0 = identity;
            cache.1.fill(None);
        }
        offsets
        .map(|delta| {
            let point = [origin[0] + delta[0], origin[1] + delta[1]];
            let slot = &mut cache.1[hash(point[0] / PITCH_CELLS, point[1] / PITCH_CELLS, 0)
                as usize
                & 255
                | ((point[1] / PITCH_CELLS) as usize & 15) << 8];
            if let Some(sample) = slot.filter(|sample| sample.origin == point) {
                return sample;
            }
            let (column, woodland, climate) = terrain.lattice_control_ecology(point);
            let sample = CachedControl { origin: point, column, woodland, climate };
            *slot = Some(sample);
            sample
        })
    })
}

/// An already-aligned native control for bounded source-region consumers.
/// A feature overlapping a recently sampled site can reuse its terrain and
/// drainage work through the same per-thread cache as normal cell queries.
pub(crate) fn cached_control(terrain: &FbmTerrain, point: [i64;2]) -> TerrainColumn {
    control_stencil(terrain, terrain.lattice_identity(), point, [[0,0]])[0].column
}

/// Sea-level support in a native column, in 1/256 units. A patch with
/// no sea controls cannot supply swash, even in a low inland depression.
/// Adjacent patches interpolate the same values along their shared edge.
pub fn ocean_support(terrain: &FbmTerrain, cell: [i64; 2]) -> i32 {
    if terrain.is_highlands() {
        let c = crate::Cell { x: cell[0], y: -1, z: cell[1] };
        return i32::from(crate::highlands::material(terrain.seed(), c) == Material::Water) * 256;
    }
    let n = PITCH_CELLS;
    let local = cell.map(|p| p.rem_euclid(n));
    let origin = [cell[0] - local[0], cell[1] - local[1]];
    let corners = control_stencil(terrain, terrain.lattice_identity(), origin,
        [[0, 0], [n, 0], [0, n], [n, n]]).map(|c| c.column);
    let weights = corners.map(|c| if c.visible_top == 0 && c.ground_top < 0 { 256 } else { 0 });
    if weights == [0; 4] || interpolate(water_heads(corners), local, n) != 0 {
        return 0;
    }
    (interpolate(weights, local, n) * 4).min(256) as i32
}

// The surface renderer uses this same centered derivative at each wet
// control. A dry bank contributes no fictitious hydraulic head.
pub(crate) fn channel_gradient(terrain: &FbmTerrain, identity: u64, cell: [i64;2]) -> [f64;2] {
    let n = PITCH_CELLS;
    let local = cell.map(|p| p.rem_euclid(n));
    let origin = [cell[0]-local[0],cell[1]-local[1]];
    let [a,b,c,d,aw,bn,cn,de,an,be,cs,ds] = control_stencil(terrain,identity,origin,[
        [0,0],[n,0],[0,n],[n,n],[-n,0],[n,-n],[-n,n],[2*n,n],
        [0,-n],[2*n,0],[0,2*n],[n,2*n],
    ]).map(|c| (c.column.visible_top>c.column.ground_top).then_some(c.column.visible_top));
    let slope = |left: Option<i64>, mid: Option<i64>, right: Option<i64>| {
        mid.map_or(0., |mid| {
            let span = if left.is_some() && right.is_some() {2*n} else {n};
            (left.unwrap_or(mid)-right.unwrap_or(mid)) as f64 / span as f64
        })
    };
    let x=(local[0] as f64+0.5)/n as f64;
    let z=(local[1] as f64+0.5)/n as f64;
    let lerp=|a:f64,b:f64,t:f64| a+(b-a)*t;
    [lerp(lerp(slope(aw,a,b),slope(a,b,be),x),lerp(slope(cn,c,d),slope(c,d,de),x),z),
     lerp(lerp(slope(an,a,c),slope(bn,b,d),x),lerp(slope(a,c,cs),slope(b,d,ds),x),z)]
}

pub(crate) fn sample(
    terrain: &FbmTerrain,
    identity: u64,
    cell: [i64; 2],
) -> (TerrainColumn, i64, [i64; 2], i64) {
    let local = cell.map(|p| p.rem_euclid(PITCH_CELLS));
    let origin = [cell[0] - local[0], cell[1] - local[1]];
    let corners = control_stencil(terrain,identity,origin,[
        [0,0], [PITCH_CELLS,0], [0,PITCH_CELLS], [PITCH_CELLS,PITCH_CELLS],
    ]);
    let detailed = terrain.native_detail_enabled();
    let seed = relief_seed(terrain.seed());
    let woodland = interpolate(corners.map(|c| c.woodland), local, PITCH_CELLS);
    let climate = std::array::from_fn(|i| {
        interpolate(corners.map(|c| c.climate[i]), local, PITCH_CELLS)
    });
    let corners = corners.map(|c| c.column);
    let wet_margin = interpolate(
        corners.map(|c| if c.visible_top > c.ground_top { 255 } else { 0 }),
        local,
        PITCH_CELLS,
    );
    let mut paint = local;
    if detailed && corners.iter().any(|c| c.ground_surface != corners[0].ground_surface) {
        paint[0] += i64::from(band(cell, 5, seed ^ 0x6a719b3d) >> 3);
        paint[1] += i64::from(band(cell, 5, seed ^ 0xb43983f1) >> 3);
    }
    let mut result = corners
        [usize::from(paint[0] >= PITCH_CELLS / 2) + 2 * usize::from(paint[1] >= PITCH_CELLS / 2)];
    if result.cover_depth > 0 {
        let depths = corners.map(|c| i64::from(c.cover_depth));
        result.cover_depth = interpolate(depths, local, PITCH_CELLS).max(1) as u16;
    }
    result.ground_top = interpolate(corners.map(|c| c.ground_top), local, PITCH_CELLS);
    let carrier = result.ground_top;
    if terrain.lattice_relief_at(origin) {
        result.ground_top += if detailed {
            let tile = detail::tile_index(origin.map(|v| v / PITCH_CELLS), seed);
            let weight = interpolate(corners.map(relief_weight), local, PITCH_CELLS);
            scale_relief(detail::column(tile, local[0] as usize, local[1] as usize), weight)
        } else {
            relief(cell, seed)
        };
    }
    result.visible_top = result.ground_top;
    if corners.iter().any(|c| c.visible_top > c.ground_top) {
        let heads = water_heads(corners);
        let water = interpolate(heads, local, PITCH_CELLS);
        if detailed && water > carrier {
            // Maintain connected channels through small-scale bed relief.
            result.ground_top = result.ground_top.min(water - 1);
        }
        if water > result.ground_top && !terrain.waterfall_open_at(cell, water) {
            result.visible_top = water;
        } else {
            result.visible_top = result.ground_top;
        }
        if result.visible_top > result.ground_top && result.cover_depth > 0 {
            result.ground_surface = result.ground_subsurface;
            result.cover_depth = 0;
        }
        streambed_surface(&mut result, cell, seed);
    }
    (result, woodland, climate, wet_margin)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::affine_bounds::{bound_native_height, BoundBudget, ColumnBox};
    use crate::{voxel_size, DirtRunway, FbmParams, FbmRecipe, Material};

    #[test]
    fn dry_control_between_two_pools_keeps_the_lower_shore_level() {
        let heads = patch_water_heads([64, 48, 118, 48], [None, Some(64), Some(128), Some(64)]);
        assert_eq!(heads, [63, 64, 128, 64]);
    }

    #[test]
    fn low_dry_ledge_ends_water_before_it_can_follow_the_cliff_face() {
        let ground = [0, -96, 0, -96];
        let heads = patch_water_heads(ground, [Some(32), None, Some(32), None]);
        let wet_at = |x| {
            let cell = [x, PITCH_CELLS / 2];
            interpolate(heads, cell, PITCH_CELLS) > interpolate(ground, cell, PITCH_CELLS)
        };
        assert!(wet_at(0));
        assert!(!wet_at(PITCH_CELLS / 3));
        assert!(!wet_at(PITCH_CELLS - 1));
    }

    #[test]
    fn dry_cliff_cannot_lift_an_ocean_surface() {
        let cliff = TerrainColumn {
            cover_depth: 0,
            ground_top: 640, visible_top: 640, ground_surface: Material::Stone,
            ground_subsurface: Material::Stone,
        };
        let wet = TerrainColumn { ground_top: -60, visible_top: 0, ..cliff };
        let heads = water_heads([wet, cliff, wet, cliff]);
        assert_eq!(heads, [0; 4]);
        let river = TerrainColumn { ground_top: 11, visible_top: 20, ..wet };
        assert_eq!(water_heads([river, cliff, river, cliff]), [20; 4]);
    }

    #[test]
    fn grass_and_sand_reduce_relief_without_changing_rock() {
        use Material::*;
        let base = TerrainColumn {
            cover_depth: 0,
            ground_top: 64, visible_top: 64, ground_surface: Grass, ground_subsurface: Soil,
        };
        for (material, bound) in [(Grass, 11), (Soil, 16), (Sand, 5), (Snow, 11), (Stone, 55)] {
            let c = TerrainColumn { ground_surface: material, ..base };
            let w = relief_weight(c);
            assert!(scale_relief(detail::HEIGHT_LIMIT, w) <= bound);
        }
        for y in -detail::HEIGHT_LIMIT..=detail::HEIGHT_LIMIT {
            assert_eq!(scale_relief(y, relief_weight(TerrainColumn { ground_surface: Stone, ..base })), y);
            assert_eq!(scale_relief(y, relief_weight(TerrainColumn { visible_top: 65, ..base })), 0);
        }
    }

    #[test]
    fn native_lattice_covers_negative_coast_and_flattens_runway() {
        let terrain = FbmTerrain::new(
            1074065143,
            FbmParams {
                recipe: FbmRecipe::Eroded,
                ..Default::default()
            },
        )
        .unwrap()
        .with_native_lattice();
        let coast = [-8430 * 16 + 9, 1628 * 16 + 9];
        let wet = terrain.column_cells(coast[0], coast[1]);
        assert!(wet.visible_top > wet.ground_top);
        assert_eq!(wet.material(wet.visible_top - 1), Material::Water);
        let bounds = bound_native_height(
            &terrain,
            ColumnBox {
                min: coast.map(|v| v - 90),
                size_cells: [180; 2],
            },
            BoundBudget::default(),
        )
        .unwrap();
        for dz in (-90..90).step_by(7) {
            for dx in (-90..90).step_by(7) {
                let column = terrain.column_cells(coast[0] + dx, coast[1] + dz);
                assert!(column.visible_top >= column.ground_top);
                assert!(column.ground_top as f64 * voxel_size() >= bounds.height_range[0]);
                assert!(column.visible_top as f64 * voxel_size() <= bounds.height_range[1]);
            }
        }
        // Source clones can share control samples. Grading the runway must
        // invalidate those same controls even with the same seed.
        let top = 640;
        let graded = terrain
            .clone()
            .with_dirt_runway(DirtRunway::new(coast, top, true));
        for dz in [-190, 0, 190] {
            for dx in [-4100, 0, 4100] {
                let column = graded.column_cells(coast[0] + dx, coast[1] + dz);
                assert_eq!((column.ground_top, column.visible_top), (top, top));
                assert_eq!(column.ground_surface, Material::Soil);
            }
        }
        assert_eq!(terrain.column_cells(coast[0], coast[1]), wet);
    }

    #[test]
    fn glacial_ice_column_has_an_editable_thickness_and_a_bed() {
        let terrain = FbmTerrain::new(1601932663, FbmParams {
            recipe: FbmRecipe::Eroded,
            ..Default::default()
        }).unwrap().with_native_detail();
        let cell = crate::Cell::from_meters([-40079., 0., -20934.]);
        let col = terrain.column_cells(cell.x, cell.z);
        assert_eq!(col.ground_surface, Material::Ice);
        assert!(col.cover_depth > 16, "glacial ice thickness was {} cells", col.cover_depth);
        let bed = col.ground_top - i64::from(col.cover_depth);
        assert_eq!(col.material(bed), Material::Ice);
        assert_eq!(col.material(bed - 1), col.ground_subsurface);
        assert_eq!(col.material(col.ground_top), Material::Air);
    }
}
