//! Native plant voxels and regional climate shared with the game.
//! Sites and exposure come from the volumetric field, never a height map.
use frontier_world::vegetation::PlantVoxel;
use frontier_world::{
    vegetation::{living_flora, model_for, PlantRecord, Species},
    Cell,
};
use glam::IVec3;
#[path = "stands.rs"]
mod stands;
#[cfg(test)]
#[path = "stand_bias.rs"]
mod stand_bias;
#[cfg(test)]
#[path = "stand_survey.rs"]
mod stand_survey;
#[path = "canopy.rs"]
mod canopy;
#[path = "coastal.rs"]
mod coastal;
#[path = "dripstone.rs"]
mod dripstone;
#[path = "evergreen.rs"]
mod evergreen;
#[path = "coppice.rs"]
mod coppice;
#[path = "growth.rs"]
mod growth;
#[path = "overstory.rs"]
mod overstory;

#[path = "climate.rs"]
pub(super) mod climate;
pub use climate::{climate, earth_climate, CLIMATE_SIDE};
// A two-level map keeps the original coordinates and per-voxel pigments.
// Empty 4^3 pages store a Chebyshev distance to occupied pages.
// 112 cells across for mature stands. The plantAt page strides in
// trace.wgsl use the same 28 × 56 × 28 page layout.
const SIDE: usize = 28;
const HEIGHT: usize = 56;
const PAGES: usize = SIDE * SIDE * HEIGHT;
const MODELS: [u8; 64] = [
    living_flora::CONIFER,
    living_flora::CONIFER + 1,
    living_flora::ASPEN + 1,
    living_flora::ALDER + 1,
    living_flora::CONIFER + 4,
    living_flora::ASPEN,
    living_flora::SAPLING + 3,
    living_flora::ALDER,
    living_flora::SAPLING + 1,
    living_flora::SAPLING,
    living_flora::SHRUB + 2,
    living_flora::SHRUB,
    living_flora::FERN + 3,
    living_flora::RUSH + 2,
    living_flora::GRASS + 7,
    living_flora::FLOWER,
    0,
    1,
    0,
    1,
    0,
    1,
    0,
    1,
    0,
    1,
    0,
    1,
    0,
    1,
    0,
    1,
    0,
    1,
    living_flora::FLOWER + 4,
    living_flora::FLOWER + 8,
    living_flora::FLOWER + 12,
    0,
    1,
    0,
    1,
    2,
    living_flora::SHRUB + 1,
    living_flora::SHRUB + 4,
    living_flora::SHRUB + 6,
    0,
    0,
    0,
    3,
    0,
    0,
    4,
    5,
    0,
    1,
    2,
    3,
    0,
    1,
    2,
    3,
    // Mature crowns in narrow openings. Keep the vertical competition
    // and the secondary stems even where a broad crown cannot grow.
    1,
    2,
    4,
];
pub const ATLAS_VARIANTS: usize = MODELS.len();

/// Deterministic native geometry for the engine's fixed atlas slots.
/// Models are in root-relative cells. Keep each slot's material role,
/// attachment and stand radius. The shared packer checks the bounds and
/// derives clearance, pigment, foam distances and shadow inputs.
pub trait ModelSource {
    fn model(id: usize) -> Vec<PlantVoxel>;

    /// Optional growth below the primary model in paint order.
    fn shoots(_id: usize, _model: &[PlantVoxel]) -> Vec<PlantVoxel> {
        Vec::new()
    }
}

pub struct NativeModels;

impl ModelSource for NativeModels {
    fn model(id: usize) -> Vec<PlantVoxel> {
        let tree = primary(id);
        if matches!(id, 45..=50 | 53..=63) && super::field::earth::enabled() {
            coppice::grow(id, tree)
        } else {
            tree
        }
    }

    fn shoots(id: usize, model: &[PlantVoxel]) -> Vec<PlantVoxel> {
        if super::field::earth::enabled() && matches!(id, 2 | 3 | 4 | 5 | 7 | 8) {
            Vec::new()
        } else {
            sprays(model, id)
        }
    }
}

// One selection for the CPU atlas, renderer and edited crown shadows.
// A change in native occupancy also requires a Highlands source version bump.
type GameModels = NativeModels;

#[cfg(test)]
fn source(id: usize) -> Vec<PlantVoxel> {
    GameModels::model(id)
}

fn primary(id: usize) -> Vec<PlantVoxel> {
    if id == 61 { return evergreen::conifer(MODELS[id]); }
    if id > 61 { return canopy::grow(MODELS[id] as usize); }
    if id >= 57 {
        return evergreen::veteran(MODELS[id]);
    }
    if id >= 53 {
        return overstory::tree(MODELS[id]);
    }
    if id >= 51 {
        return evergreen::conifer(MODELS[id]);
    }
    if id >= 49 {
        return canopy::coppice(id == 50);
    }
    if id >= 45 {
        return if id == 48 {
            evergreen::conifer(3)
        } else {
            canopy::grow(id)
        };
    }
    if super::field::earth::enabled() && matches!(id, 2 | 3 | 4 | 5 | 7 | 8) {
        return canopy::grow(id);
    }
    if super::field::earth::enabled() && matches!(id, 15 | 34..=36) {
        return coastal::colony(id);
    }
    let variant = MODELS[id];
    let species = match id {
        12..=14 => Species::Grass,
        15 | 34..=36 => return coastal::meadow(variant),
        16..=17 => return coastal::palm(variant != 0),
        18..=19 => return coastal::cactus(variant != 0),
        20..=23 => return dripstone::mineral(id < 22, variant != 0),
        24..=25 => return coastal::agave(variant != 0),
        26..=27 => return coastal::yucca(variant != 0),
        28..=31 => return coastal::outcrop(id >= 30, variant != 0),
        32..=33 => return coastal::beach_grass(variant != 0),
        37..=38 => return coastal::seagrass(variant != 0),
        39..=41 => return evergreen::conifer(variant),
        _ => Species::Rowan,
    };
    model_for(&PlantRecord {
        species,
        seed: 8586 + u64::from(variant),
        variant,
        rotation: 0,
        root: Cell { x: 0, y: 0, z: 0 },
    })
    .voxels
    .clone()
}
// Each fan grows from an existing leaf cell. The stroke brush
// connects bends and diagonal side shoots through face neighbors.
fn leaf_fan(out: &mut growth::Plant, bud: PlantVoxel, hash: u32, bound: i64) {
    use frontier_world::Material;
    let Cell { x, y, z } = bud.cell;
    let r = 4 + ((hash >> 9) & 7) as i32;
    if y + 12 >= 224 {
        return;
    }
    let origin = IVec3::new(x as i32, y as i32, z as i32);
    let tint = 0.74 + ((hash >> 15) & 255) as f32 * 0.002;
    let up = ((hash >> 6) & 7) as i32 - 4;
    let angle = (hash >> 23) as f32 * (std::f32::consts::TAU / 512.);
    let (sin, cos) = angle.sin_cos();
    let v = IVec3::new(
        (r as f32 * cos).round() as i32,
        up,
        (r as f32 * sin).round() as i32,
    );
    let tip = origin + v;
    if tip.x.abs().max(tip.z.abs()) + 4 > bound as i32 {
        return;
    }
    let color = bud.color.map(|c| c * tint);
    let knee = origin + v / 2;
    out.stroke(origin, knee, 0, Material::Leaf, color.map(|c| c * 0.64));
    out.stroke(knee, tip, 1, Material::Leaf, color);
    for j in 0..4 {
        let rise = ((hash >> (6 + 3 * j)) & 7) as i32 - 3;
        let end = tip + IVec3::new([3, 0, -3, 0][j], rise, [0, 3, 0, -3][j]);
        out.stroke(
            tip,
            end,
            1,
            Material::Leaf,
            color.map(|c| c * (1. + 0.07 * rise as f32)),
        );
    }
}

// Short downward sprays grow from actual leaf voxels on the engine's
// spruce branches. Walk one axis at a time to keep six-connected twigs.
// Original cells win collisions, including every trunk and branch cell.
fn sprays(model: &[PlantVoxel], id: usize) -> Vec<frontier_world::vegetation::PlantVoxel> {
    use frontier_world::Material;
    let mut out = growth::Plant::default();
    let deciduous = matches!(id, 2 | 3 | 5 | 7 | 10 | 11);
    if !deciduous && !matches!(id, 0 | 1 | 4 | 6 | 8 | 9) {
        return out.0;
    }
    let height = model.iter().map(|v| v.cell.y + 1).max().unwrap();
    let bound = if matches!(id, 9 | 11) { 17 } else { 39 };
    for v in model {
        let Cell { x, y, z } = v.cell;
        if v.material != Material::Leaf || y < 12 || x * x + z * z < 12 {
            continue;
        }
        let mut hash = (x as u32).wrapping_mul(0x9e3779b9)
            ^ (y as u32).wrapping_mul(0x85ebca6b)
            ^ (z as u32).wrapping_mul(0xc2b2ae35);
        hash = (hash ^ (hash >> 16)).wrapping_mul(0x7feb352d);
        if deciduous {
            if hash & 63 == 0 {
                leaf_fan(&mut out, *v, hash, bound);
            }
            continue;
        }
        if hash & 15 > 1 {
            continue;
        }
        let length = 3 + i64::from((hash >> 8) & 7) * height / 180;
        let mut needle = *v;
        let mut xstep = x.signum();
        let mut zstep = z.signum();
        if hash & 16 != 0 {
            xstep = 0;
        }
        if hash & 32 != 0 {
            zstep = 0;
        }
        let color = 0.68 + ((hash >> 12) & 255) as f32 * 0.0019;
        needle.color = v.color.map(|c| c * color);
        for j in 0..length {
            if needle.cell.y <= 1 {
                break;
            }
            needle.cell.y -= 1;
            out.0.push(needle);
            if j % 2 != 0 {
                continue;
            }
            let (dx, dz) = if hash & (1 << (16 + j)) != 0 {
                (xstep, 0)
            } else {
                (0, zstep)
            };
            if dx + dz != 0
                && (needle.cell.x + dx).abs() <= bound
                && (needle.cell.z + dz).abs() <= bound
            {
                needle.cell.x += dx;
                needle.cell.z += dz;
                out.0.push(needle);
            }
        }
    }
    out.0
}

// Evaluate all 112 X coordinates in parallel. For each upward ray,
// its four probes form a single blocked mask. Adding those nine masks
// as independent bit planes gives one exact 4-bit count per X.
fn blocked_counts(rows: &[u128], y: usize, z: usize) -> [u128; 4] {
    let mut counts = [0u128; 4];
    for dz in -1..=1 {
        let mut rays = [0u128; 3];
        for d in [2, 4, 8, 16] {
            let v = (z as i32 + dz * d as i32) as usize;
            if v < 112 && y + d < 224 {
                let mask = rows[v + 112 * (y + d)];
                rays[0] |= mask << d;
                rays[1] |= mask;
                rays[2] |= mask >> d;
            }
        }
        for mut carry in rays {
            for plane in &mut counts {
                let higher = *plane & carry;
                *plane ^= carry;
                carry = higher;
            }
        }
    }
    counts
}

// Use exactly the same projection for a model orientation and the
// surviving cells of an edited instance. All occupied centres lie
// within sqrt(59² + 112²) < 127 of the atlas centre.
pub(super) struct ShadowProjection {
    sun: glam::Vec3,
    axis: glam::Vec3,
    up: glam::Vec3,
}
impl ShadowProjection {
    pub(super) fn new(sun: glam::Vec3) -> Self {
        let axis = glam::Vec3::new(-sun.z, 0., sun.x);
        let axis = if axis.length_squared() < 1.0e-12 {
            glam::Vec3::X
        } else {
            axis.normalize()
        };
        Self { sun, axis, up: axis.cross(sun) }
    }

    #[inline]
    pub(super) fn texel(&self, p: glam::Vec3) -> (usize, u8) {
        let u = (p.dot(self.axis) + 64.5) as usize;
        let v = (p.dot(self.up) + 128.5) as usize;
        (v * 128 + u, (p.dot(self.sun) + 128.5) as u8)
    }
}

// Zero is empty. Positive bytes encode depth + 128.
pub fn shadow_maps(atlas: &mut Vec<u32>, sun: glam::Vec3) {
    let projection = ShadowProjection::new(sun);
    let bounds = atlas.split_off(atlas.len() - ATLAS_VARIANTS);
    let mut depths = vec![0u8; ATLAS_VARIANTS * 8 * 128 * 256];
    for (id, pages) in atlas[..ATLAS_VARIANTS * PAGES]
        .chunks_exact(PAGES)
        .enumerate()
    {
        for (index, &page) in pages.iter().enumerate() {
            if page >> 31 == 0 {
                continue;
            }
            let base = (page & 0x7fff_ffff) as usize;
            for (i, &cell) in atlas[base..base + 64].iter().enumerate() {
                if cell >> 31 != 0 {
                    continue;
                }
                let x = (4 * (index % SIDE) + i % 4) as f32 - 56.;
                let z = (4 * (index / SIDE % SIDE) + i / 4 % 4) as f32 - 56.;
                let y = (4 * (index / (SIDE * SIDE)) + i / 16) as f32 - 112.;
                for orientation in 0..8 {
                    let a = if orientation & 2 == 0 { x } else { -x };
                    let b = if orientation & 4 == 0 { z } else { -z };
                    let p = if orientation & 1 == 0 {
                        glam::Vec3::new(a, y, b)
                    } else {
                        glam::Vec3::new(b, y, a)
                    };
                    let (texel, d) = projection.texel(p);
                    let pixel = &mut depths[(8 * id + orientation) * 128 * 256 + texel];
                    *pixel = (*pixel).max(d);
                }
            }
        }
    }
    atlas.reserve(depths.len() / 4 + bounds.len());
    atlas.extend(
        depths
            .chunks_exact(4)
            .map(|s| u32::from_le_bytes(s.try_into().unwrap())),
    );
    atlas.extend(bounds);
}

// Manhattan distance in native cells, used only by wave foam. The
// model origins are at (44,10,44) in the padded volume. Two raster
// sweeps suffice: a shortest path can take its positive steps first.
fn surf_distances(model: &[PlantVoxel]) -> Vec<u8> {
    const N: usize = 88;
    const PLANE: usize = N * N;
    let mut dist = vec![10u8; PLANE * 48];
    for v in model {
        let Cell { x, y, z } = v.cell;
        assert!(x.abs() <= 34 && z.abs() <= 34 && (0..=28).contains(&y));
        let i = (x + 44) as usize + N * (z + 44) as usize + PLANE * (y + 10) as usize;
        dist[i] = 0;
    }
    // No wrap can reduce a capped distance. Reaching a horizontal
    // edge costs at least nine steps and crossing it costs one more.
    for i in PLANE..dist.len() {
        dist[i] = dist[i].min(1 + dist[i - 1].min(dist[i - N]).min(dist[i - PLANE]));
    }
    for i in (0..dist.len() - PLANE).rev() {
        dist[i] = dist[i].min(1 + dist[i + 1].min(dist[i + N]).min(dist[i + PLANE]));
    }
    dist
}

// Allocate pages on first contact to preserve their addresses. Growth
// brushes often repaint the same cell many times. Store the last
// writer's one-based index in its word until all occupancy is known,
// then shade each distinct sample exactly once.
fn stamp_model(
    atlas: &mut Vec<u32>,
    id: usize,
    highlands: bool,
    shoots: &[PlantVoxel],
    model: &[PlantVoxel],
    rows: &mut [u128],
) -> u32 {
    let mut top = [0u8; 112 * 112];
    let mut radius = 0;
    let mut height = 0;
    rows.fill(0);
    let support = if !super::field::earth::enabled() || matches!(id, 45..=50 | 53..=60) {
        stands::RADIUS
    } else {
        stands::COMPACT
    };
    assert!(shoots.len() + model.len() < u32::MAX as usize);
    for (i, voxel) in shoots.iter().chain(model).enumerate() {
        let Cell { x, y, z } = voxel.cell;
        assert!(
            x.abs() < 56 && z.abs() < 56 && (0..224).contains(&y),
            "model {id} exceeds atlas at ({x}, {y}, {z})"
        );
        if highlands {
            assert!(x*x + z*z <= i64::from(support).pow(2), "model {id} exceeds its stand");
        }
        radius = radius.max(x.abs()).max(z.abs());
        height = height.max(y + 1);
        let [x, y, z] = [x + 56, y, z + 56].map(|v| v as usize);
        top[x + 112 * z] = top[x + 112 * z].max(y as u8);
        rows[z + 112 * y] |= 1u128 << x;
        let page = id * PAGES + x / 4 + SIDE * (z / 4 + SIDE * (y / 4));
        if atlas[page] == 0 {
            atlas[page] = atlas.len() as u32;
            atlas.resize(atlas.len() + 64, 0);
        }
        let word = atlas[page] as usize + x % 4 + 4 * (z % 4 + 4 * (y % 4));
        atlas[word] = (i + 1) as u32;
    }
    let limit = if matches!(id, 9 | 11..=15 | 22..=25 | 28..=29 | 34..=36) {
        17
    } else if matches!(id, 32..=33) {
        22
    } else if matches!(id, 51..=52) {
        23
    } else if id >= 45 {
        55
    } else {
        40
    };
    assert!(radius <= limit);
    let stone = matches!(id, 20..=23 | 28..=31);
    for (row, &mask) in rows.iter().enumerate() {
        if mask == 0 {
            continue;
        }
        let (z, y) = (row % 112, row / 112);
        let counts = if highlands && !stone {
            blocked_counts(rows, y, z)
        } else {
            [0; 4]
        };
        let base = id * PAGES + SIDE * (z / 4 + SIDE * (y / 4));
        let inner = 4 * (z % 4 + 4 * (y % 4));
        for half in [0, 64] {
            let mut occupied = (mask >> half) as u64;
            let planes = counts.map(|m| (m >> half) as u64);
            while occupied != 0 {
                let bit = occupied.trailing_zeros() as usize;
                occupied &= occupied - 1;
                let x = bit + half;
                let cell = atlas[base + x / 4] as usize + inner + x % 4;
                let i = atlas[cell] as usize - 1;
                let voxel = if i < shoots.len() {
                    &shoots[i]
                } else {
                    &model[i - shoots.len()]
                };
                let [r, g, b] = voxel.color.map(|v| (v.clamp(0., 1.) * 255.).round() as u32);
                let mut pigment = (r | (g << 8) | (b << 16)).max(1);
                if stone {
                    pigment |= 28 << 24;
                } else if highlands {
                    let mut blocked = 0;
                    for (j, plane) in planes.iter().enumerate() {
                        blocked |= (((plane >> bit) & 1) as u32) << j;
                    }
                    pigment |= ((7 * (9 - blocked) + 4) / 9) << 26;
                    if voxel.material == frontier_world::Material::Leaf {
                        pigment |= 1 << 24;
                    }
                    if usize::from(top[x + 112 * z]) - y <= 2 {
                        pigment |= 1 << 25;
                    }
                    // Reserve auxiliary value 28 for stone.
                    if pigment >> 24 == 28 {
                        pigment -= 1 << 26;
                    }
                }
                atlas[cell] = pigment;
            }
        }
    }
    (radius as u32) | ((height as u32) << 8)
}

// Compute all eight signed empty cubes across page boundaries. For a
// fixed octant, a forward cube of radius r + 1 is the union of the
// radius-r cubes at a cell and its seven immediate forward neighbours.
// One u128 row processes all 112 X coordinates together. The seed and
// every update use the same signs, so spilled high bits cannot return.
fn model_clearance(atlas: &mut [u32], id: usize, rows: &[u128], height: usize) {
    let height = height.next_multiple_of(4);
    let rows = &rows[..112 * height];
    let mut source = rows.to_vec();
    let mut next = source.clone();
    let mut planes = vec![[0u128; 3]; rows.len()];
    for octant in 0..8 {
        source.copy_from_slice(rows);
        planes.fill([0; 3]);
        for r in 1..=7 {
            for y in 0..height {
                let yy = if octant & 4 == 0 { y.saturating_sub(1) } else { (y + 1).min(height - 1) };
                let current = &source[112*y..][..112];
                let forward = &source[112*yy..][..112];
                for z in 0usize..112 {
                    let zz = if octant & 2 == 0 { z.saturating_sub(1) } else { (z + 1).min(111) };
                    let slice = current[z] | current[zz] | forward[z] | forward[zz];
                    let occupied = slice | if octant & 1 == 0 { slice << 1 } else { slice >> 1 };
                    let index = 112*y + z;
                    next[index] = occupied;
                    // Each free cell contributes a consecutive prefix
                    // of ones. Bit b of its length flips at multiples
                    // of 2^b. A solid cell receives three zero bits.
                    planes[index][0] ^= !occupied;
                    if r & 1 == 0 { planes[index][1] ^= !occupied; }
                    if r == 4 { planes[index][2] = !occupied; }
                }
            }
            std::mem::swap(&mut source, &mut next);
        }
        for y in 0..height {
            for z in 0..112 {
                let directory = id * PAGES + SIDE * (z / 4 + SIDE * (y / 4));
                let local = 4 * (z % 4 + 4 * (y % 4));
                let [a, b, c] = planes[z + 112 * y];
                for j in 0..SIDE {
                    let addr = atlas[directory + j] as usize;
                    if addr == 0 { continue; }
                    let x = j * 4;
                    let (a, b, c) = ((a >> x) as u32, (b >> x) as u32, (c >> x) as u32);
                    for (i, word) in atlas[addr+local..][..4].iter_mut().enumerate() {
                        let span = ((a >> i) & 1) | (((b >> i) & 1) << 1) | (((c >> i) & 1) << 2);
                        if *word == 0 { *word = 1 << 31; }
                        *word |= span << (3 * octant);
                    }
                }
            }
        }
    }
}

pub fn models(highlands: bool) -> Vec<u32> {
    models_with::<GameModels>(highlands)
}

/// Build a standalone atlas for paired native queries and renderer uploads.
/// The live game always uses the same source via [`models`] and [`crate::atlas`].
pub fn models_with<S: ModelSource>(highlands: bool) -> Vec<u32> {
    let variants = &MODELS[..if highlands { MODELS.len() } else { 4 }];
    let mut atlas = vec![0; PAGES * variants.len()];
    // The fixed page directory is followed by the four-way root lookup.
    // Page pointers are absolute, so neither this insertion nor the
    // later shadow and support tables relocate a plant.
    if highlands && super::field::earth::enabled() {
        stands::append(&mut atlas);
    }
    let mut bounds = Vec::with_capacity(variants.len());
    let mut surf = Vec::<u32>::new();
    let mut rows = vec![0u128; 112 * 224];
    for id in 0..variants.len() {
        let model = S::model(id);
        if (28..=31).contains(&id) {
            let distances = surf_distances(&model);
            surf.extend(
                distances
                    .chunks_exact(4)
                    .map(|v| u32::from_le_bytes(v.try_into().unwrap())),
            );
        }
        let shoots = if highlands { S::shoots(id, &model) } else { Vec::new() };
        bounds.push(stamp_model(&mut atlas, id, highlands, &shoots, &model, &mut rows));
        let height = (bounds[id] >> 8) as usize;
        model_clearance(&mut atlas, id, &rows, height);
        // In each octant, visit pages from front to back in reverse ray
        // order. A forward cube of radius n is covered by the page and
        // the seven forward neighbors' cubes of radius n-1.
        let pages = &mut atlas[id * PAGES..(id + 1) * PAGES];
        for page in pages.iter_mut() {
            if *page != 0 {
                *page |= 1 << 31;
            }
        }
        for octant in 0..8 {
            let mut distance = vec![0u32; PAGES];
            for y in 0..HEIGHT {
                for z in 0..SIDE {
                    for x in 0..SIDE {
                        let i = x + SIDE * (z + SIDE * y);
                        let flip = |v, n, bit| if octant & bit != 0 { n - 1 - v } else { v };
                        let page = flip(x, SIDE, 1)
                            + SIDE * (flip(z, SIDE, 2) + SIDE * flip(y, HEIGHT, 4));
                        if pages[page] >> 31 != 0 {
                            continue;
                        }
                        let mut nearest = 7;
                        for dy in 0..=y.min(1) {
                            for dz in 0..=z.min(1) {
                                for dx in 0..=x.min(1) {
                                    let d = dx + SIDE * (dz + SIDE * dy);
                                    if d != 0 {
                                        nearest = nearest.min(distance[i - d]);
                                    }
                                }
                            }
                        }
                        pages[page] |= nearest << (3 * octant);
                        distance[i] = 1 + nearest;
                    }
                }
            }
        }
    }
    if highlands {
        atlas.extend(surf);
        atlas.extend(bounds);
    }
    atlas
}

// Independent CPU site evaluation shared by the one-cell audit and camera search.
use super::field::Recipe;
pub struct Audit<'a> {
    pub atlas: &'a [u32],
    pub climate: &'a [u32],
    pub origin: IVec3,
    pub recipe: Recipe,
}
// A native ray usually visits many cells inside one planting site.
#[derive(Default)]
pub struct Cursor {
    key: Option<IVec3>,
    sites: [Option<Site>; 2],
}

// Every native tail is in [-3776, 3528]. Resolve a shared endpoint
// exactly when its coarse sign is uncertain. One layer requires air
// at this endpoint and its neighbour requires solid, even at zero.
fn upright_bracket(lower: i64, upper: i64, earth: bool, mut solid: impl FnMut(i32) -> bool) -> bool {
    if !earth {
        return lower > 3776 && upper <= -3776;
    }
    lower > -3528 && upper <= 3776
        && (lower > 3776 || solid(0))
        && (upper <= -3528 || !solid(256))
}

// Sample ecological noise at the approximate surface, never the base
// of an entire 16 m layer. When a face's coarse sample is ambiguous
// both adjacent layers select that same face. Only the native bisection
// below can actually establish a root. Mirror shelterLift in trace.wgsl.
fn shelter_lift(lower: i64, upper: i64) -> i32 {
    let a = (lower - 3776).max(0);
    let b = (-upper - 3528).max(0);
    if a + b == 0 { 128 } else { (256 * a / (a + b)) as i32 }
}

// A crown crossing a 64 m face needs a shared knot on its support
// plane. The sculpt cap is 8*max(0,high)-14, so even a weak knot
// above -14 proves a positive coarse control on the shared face.
// The same cutoff guards the upper CROWN_AIR slab in grid.rs.
fn shared_support(root: IVec3, face: [i64; 4], cutoff: i64) -> bool {
    let (x, z) = (root.x & 1023, root.z & 1023);
    let left = x <= 968;
    let right = x >= 55;
    (left && ((z <= 968 && face[0] > cutoff) || (z >= 55 && face[2] > cutoff)))
        || (right && ((z <= 968 && face[1] > cutoff) || (z >= 55 && face[3] > cutoff)))
}

// Compare an approximate ground height against a salt exposure threshold.
// The adjacent layers share one reference plane 10 m above sea level. The
// ratio is a habitat cue only. The actual attachment still uses the native
// density search. Drop nine bits before the cross product to fit a GPU i32.
fn inland(layer: i32, h: u32, lower: i64, upper: i64, area: i32, grove: i32) -> bool {
    let rank = (h.wrapping_mul(0x85ebca6b) >> 24) as i32;
    let line = rank - 84 - (area >> 12) - (grove >> 10);
    let (a, b) = ((lower >> 9) as i32, (upper >> 9) as i32);
    let height = if layer == -6 { b } else { a };
    256 * height > line * (a - b)
}

// Geometry uses signed Q15. Warmth and moisture are in [0, UNIT]. Every
// product of two such values fits in i32. Scores can exceed one, so split
// the integer and fractional parts before multiplying (as in trace.wgsl).
const UNIT: i32 = 1 << 15;
fn recruited(score: i32, fraction: i32) -> i32 {
    (score >> 15) * fraction + (((score & (UNIT - 1)) * fraction) >> 15)
}

// In very wet woods a nursery could fill every gap, even where the
// establishment score of the adult trees was strongly negative. Reuse
// the 128 m shelter sample (Q17) and two 32 m fields (Q15). The strongest
// openings still retain at least an eighth of the original recruitment.
fn released(recruit: i32, area: i32, grove: i32, gaps: i32) -> i32 {
    let opening = -(area >> 1) - ((grove + gaps) >> 2) - UNIT / 2;
    (recruit * opening.clamp(0, 7 * UNIT / 8)) >> 15
}

fn stand_fields(r: Recipe, patch: IVec3) -> [i32; 3] {
    // Tetrahedral interpolation stretches along the common diagonal. Its
    // nodal kernel has covariance (I + 11ᵀ)/12. The pairwise sums below
    // have AAᵀ = I + 11ᵀ, cancelling that stretch. Scale by 3/4 to keep
    // broad groves. Only x + z can exceed i32 at Earth elevations, so
    // carry whole 128 m periods of x separately through the lattice shift.
    let v = patch - (patch >> 2u32);
    let q = IVec3::new(v.x + v.y, v.y + v.z, v.z + (v.x & 2047));
    stand_samples(r, q, v.x >> 11)
}

fn stand_samples(r: Recipe, q: IVec3, origin: i32) -> [i32; 3] {
    let fine = [0, 0, origin * 4];
    let grove = r.habitat_scalar_relative((q + IVec3::new(853, 198, 738)).to_array(), 9, fine);
    let gaps = r.habitat_scalar_relative((q + IVec3::new(107, 65, 3047)).to_array(), 9, fine);
    // The wide shelter field can otherwise draw long, straight
    // tree bands along a simplex face. Reuse both fine fields
    // to bend its sample by at most 32 m on either axis.
    // Neither the terrain sample nor the actual root moves.
    let bend = IVec3::new((grove + gaps) >> 7, 0, (grove - gaps) >> 7);
    let area = r.habitat_scalar_relative(
        (q + bend + IVec3::new(711, 1179, 5513)).to_array(), 11, [0, 0, origin],
    );
    [area, grove, gaps]
}

// Adult establishment, nursery floor, carrying capacity and released sites.
fn stand_scores(
    y: i32,
    [warmth, moisture]: [i32; 2],
    wet: i32,
    [area, grove, gaps]: [i32; 3],
    shelter: i32,
) -> [i32; 4] {
    let exposure = (y * (UNIT / 256) - 6 * UNIT - 108 * warmth).max(0);
    let tundra = (19 * UNIT - 100 * warmth).max(0) * 18;
    let sites = 65 * UNIT + 574 * wet + 688 * shelter
        + 129 * (warmth - 46 * UNIT / 100).max(0)
        - 19 * exposure
        - tundra;
    // Fine gaps break up regular spacing within larger stands.
    let capacity = 182 * UNIT + (wet * 135).clamp(0, 61 * UNIT) + 67 * gaps;
    // Closed, humid forest recruits between older groves.
    // Retain exposed gaps on ridges and dry valley floors.
    let humid = ((moisture - 56 * UNIT / 100) * 4).clamp(0, UNIT);
    let recruits = (humid * (warmth * 6 - 65 * UNIT / 100).clamp(0, UNIT)) >> 15;
    let vacant = released(recruits, area, grove, gaps);
    let recruit = recruits - vacant;
    let nursery = 236 * UNIT + 84 * wet + 95 * gaps - 19 * exposure - tundra;
    [sites, recruited(nursery, recruit), capacity + 46 * recruit, vacant]
}

impl Audit<'_> {
    pub fn site_key(&self, p: IVec3) -> IVec3 {
        if self.recipe.highlands && super::field::earth::enabled() {
            stands::owner(self.recipe, p)
        } else {
            IVec3::new(p.x >> 7, p.y >> 8, p.z >> 7)
        }
    }

    // A page aligned to a divisor of 64 cannot cross a change in
    // the four possible Earth roots. The old Highlands generator
    // keeps each model wholly inside its original 128-cell square.
    pub(super) fn page_keys(&self, p: IVec3) -> impl Iterator<Item = IVec3> {
        let earth = self.recipe.highlands && super::field::earth::enabled();
        let a = if earth { stands::first(p) } else { self.site_key(p) };
        (0..if earth { 4 } else { 1 }).map(move |k| a + IVec3::new(k & 1, 0, k >> 1))
    }

    pub(super) fn sites_for_key<'b>(
        &self,
        key: IVec3,
        sampler: &mut super::field::Sampler,
        cursor: &'b mut Cursor,
    ) -> &'b [Option<Site>; 2] {
        if cursor.key != Some(key) {
            cursor.key = Some(key);
            cursor.sites[0] = self.site(key, sampler);
            if self.recipe.highlands {
                cursor.sites[1] = self.site(key - IVec3::Y, sampler);
                assert!(cursor.sites[0].is_none() || cursor.sites[1].is_none());
            }
        }
        &cursor.sites
    }

    pub fn lookup<'b>(
        &self,
        p: IVec3,
        sampler: &mut super::field::Sampler,
        cursor: &'b mut Cursor,
    ) -> Option<&'b Site> {
        self.sites_for_key(self.site_key(p), sampler, cursor)
            .iter()
            .flatten()
            .find(|tree| tree.occupied(p, self.atlas))
    }

    fn site_weather(&self, p: IVec3) -> [i32; 2] {
        if !self.recipe.wild {
            return [UNIT / 2; 2];
        }
        let c = (p >> 13u32) - (self.origin >> 3u32);
        let i = (c.x + 30 * c.z) as usize;
        let (x, z) = (p.x & 8191, p.z & 8191);
        [0, 16].map(|shift| {
            // One guard bit beyond the packed u16. The second weighted
            // sum including rounding is < 2^30 at both hot and wet limits.
            let at = |j: usize| ((self.climate[i + j] >> shift) & 65535u32) as i32;
            let row = |j| (at(j) * (8192 - x) + at(j + 1) * x + 2048) >> 12;
            let m = (row(0) * (8192 - z) + row(30) * z + 4096) >> 13;
            // Round m * 32768 / 131070 exactly, including 1.0.
            (m + 2 + (m >> 16)) >> 2
        })
    }
    fn site_rain(&self, root: IVec3, moisture: i32) -> i32 {
        let broad = self.recipe.habitat_scalar((root + IVec3::new(6713, 821, 3209)).to_array(), 14);
        let local = self.recipe.habitat_scalar(root.to_array(), 12);
        // Accumulate in hundredths of Q20 and truncate only once.
        (98 * 32 * (moisture - UNIT / 2) + 26 * broad + 23 * 4 * local) / 3200
    }
    // Original floating recipe belongs to the saved Highlands generator.
    // Keep it isolated from Earth geometry decisions.
    fn weather(&self, p: IVec3, shift: u32) -> f32 {
        if !self.recipe.wild {
            return 0.5;
        }
        let c = (p >> 13u32) - (self.origin >> 3u32);
        let i = (c.x + 30 * c.z) as usize;
        let f = |n: usize| ((self.climate[n] >> shift) & 65535) as f32 / 65535.;
        let x = (p.x & 8191) as f32 / 8192.;
        let z = (p.z & 8191) as f32 / 8192.;
        (f(i) * (1. - x) + f(i + 1) * x) * (1. - z) + (f(i + 30) * (1. - x) + f(i + 31) * x) * z
    }
    pub fn rainfall(&self, root: IVec3) -> f32 {
        if self.recipe.highlands && super::field::earth::enabled() {
            return self.site_rain(root, self.site_weather(root)[1]) as f32 / UNIT as f32;
        }
        0.98 * (self.weather(root, 16) - 0.5)
            + (if super::field::earth::enabled() {
                0.26
            } else {
                0.83
            }) * self
                .recipe
                .habitat_noise((root + IVec3::new(6713, 821, 3209)).to_array(), 14)
            + 0.23 * self.recipe.habitat_noise(root.to_array(), 12)
    }
    fn classic_family(&self, root: IVec3, layer: i32, h: u32) -> Option<(i32, bool)> {
        let r = self.recipe;
        let wet = self.rainfall(root);
        let draw = (h >> 24) as f32;
        if !r.highlands {
            return (wet >= -0.18 && draw <= 168. + 300. * wet).then_some((1, false));
        }
        let area = r.habitat_noise((root + IVec3::new(711, 1179, 5513)).to_array(), 11);
        let grove = r.habitat_noise((root + IVec3::new(853, 198, 738)).to_array(), 9);
        let shelter = area + 0.65 * grove;
        let alpine = (layer - 9).max(0) as f32 * 36.;
        let chance = 145. + 206. * wet + 234. * shelter - alpine;
        let roll = (h >> 8) & 15;
        let mut family = 1;
        if layer == -6 {
            if draw > 176. + 96. * shelter { return None; }
        } else if wet < -0.20 {
            let density = if roll < 3 { 107. } else { 42. };
            if roll == 3 || layer > 6 || draw > density + 47. * shelter { return None; }
            family = if roll < 3 { 86 } else { 107 };
        } else if roll >= 4 && h & 3 == 0 && (-4..=9).contains(&layer)
            && wet < 0.32 && shelter < 0.06 && draw < 204. + 60. * shelter
        {
            family = 86;
        } else if draw > chance && !(roll < 2 && draw < 201. + 84. * wet) {
            return None;
        }
        if family == 1 && layer != -6 && layer < 3 && roll >= 4 && h & 3 != 0 {
            let heat = (0.5 - self.weather(root, 0))
                + 0.76 * r.habitat_noise((root + IVec3::new(817, -3001, 2000)).to_array(), 15);
            let coast = (layer + 5).max(0) as f32 * 0.039;
            if heat + coast < 0.035 + 0.24 * wet + 0.12 * shelter { family = 86; }
        }
        Some((family, wet > -0.15))
    }
    fn candidate_root(
        r: Recipe,
        key: IVec3,
        c: IVec3,
        earth: bool,
        [heat, damp]: [i32; 2],
    ) -> (IVec3, u32, bool, bool) {
        let k = (key.x & 1) + 2 * (key.z & 1);
        // Consecutive vertical sites share the root column. Their
        // solid-bottom and empty-top tests are mutually exclusive.
        let column = if r.highlands { c.with_y(0) } else { c };
        let mut h = r.site_hash(column.to_array(), 19 + k as u32);
        let base = c * 256;
        // Same competition draw as siteSeed. Keep it invariant over y.
        if earth
            && ((h >> 8) & 15) < 4
            && 1000 * damp > (540 + 14 * ((h >> 20) & 15) as i32) * UNIT
            && 100 * heat > 19 * UNIT
        {
            // Better light in a gap advances the age class, independent
            // of the occupancy draw in the upper byte.
            h |= 2048 | (1 << 17);
        }
        let tree = earth && ((h >> 8) & 15) >= 4;
        let pole = tree
            && (h & 48 == 0 || h & 0x80008 == 0)
            && (h & 0x80038 == 0
                || 1000 * damp < (550 + 12 * ((h >> 16) & 15) as i32) * UNIT)
            && 1000 * heat < (400 + 11 * ((h >> 20) & 15) as i32) * UNIT;
        let wide = tree && !pole && (h & 0xfe000) > 15 * 8192;
        if earth {
            let (root, radius) = stands::proposal(r, key);
            return (root, h, pole, wide && radius == stands::RADIUS);
        }
        let (pad, width) = if r.highlands && ((h >> 8) & 15) < 3 { (18, 92) } else { (41, 46) };
        let root = base + IVec3::new(
            pad + (h % width) as i32 + 128 * (k & 1),
            0,
            pad + ((h >> 7) % width) as i32 + 128 * (k >> 1),
        );
        (root, h, pole, wide)
    }
    pub fn site(&self, key: IVec3, sampler: &mut super::field::Sampler) -> Option<Site> {
        let r = self.recipe;
        let c = IVec3::new(key.x >> 1, key.y, key.z >> 1);
        let earth = super::field::earth::enabled() && r.highlands;
        let ceiling = if earth { 127 } else { 15 };
        if !(-6..ceiling).contains(&c.y) || (!r.highlands && c.y == -6) {
            return None;
        }
        let base = c * 256;
        let [heat, damp] = if earth { self.site_weather(base) } else { [UNIT / 2; 2] };
        let (root, h, pole, wide) = Self::candidate_root(r, key, c, earth, [heat, damp]);
        let lower = sampler.partial(root.to_array(), 8);
        let upper = sampler.partial((root + IVec3::Y * 256).to_array(), 8);
        // Orientation is fixed throughout the column, so opposite
        // layers still cannot compete for the same storage byte.
        let roll = (h >> 8) & 15;
        if r.highlands && roll == 3 && h & 32 != 0 {
            if c.y == -6 || lower > -3776 || upper <= 3776 {
                return None;
            }
            if earth {
                if 100 * self.site_rain(root, self.site_weather(root)[1]) < -15 * UNIT {
                    return None;
                }
                let face = [0, 1, 2, 3].map(|i| {
                    sampler.partial((base + IVec3::new(i & 1, 1, i >> 1) * 256).to_array(), 8) / 256
                });
                if !shared_support(root, face, 14) {
                    return None;
                }
            } else if self.rainfall(root) < -0.15 {
                return None;
            }
            let mut first = 14;
            let mut low = -1;
            while first - low > 1 {
                let middle = (low + first) / 2;
                let y = 99 + 12 * middle;
                if sampler.partial((root + IVec3::Y * y).to_array(), super::field::LAST) > 0 {
                    first = middle;
                } else {
                    low = middle;
                }
            }
            if first == 0 || first == 14 {
                return None;
            }
            return Some(Site {
                h,
                root: root + IVec3::Y * (12 * first),
                kind: 20 + ((h >> 22) & 1) as usize,
            });
        }
        if !upright_bracket(lower, upper, earth, |y| {
            sampler.partial((root + IVec3::Y * y).to_array(), super::field::LAST) > 0
        }) {
            return None;
        }
        let [a, b, d, e] = [0, 1, 2, 3].map(|i| {
            sampler.partial((base + IVec3::new(i & 1, 0, i >> 1) * 256).to_array(), 8) / 256
        });
        if earth && !shared_support(root, [a, b, d, e], -14) {
            return None;
        }
        if 128 * ((b + e - a - d).abs() + (d + e - a - b).abs()) > lower - upper {
            return None;
        }
        let (mut family, cave_wet) = if earth {
            let patch = root + IVec3::Y * shelter_lift(lower, upper);
            let [warmth, moisture] = self.site_weather(root);
            let wet = self.site_rain(patch, moisture);
            let mut family = 1;
            let [area, grove, gaps] = stand_fields(r, patch);
            // Area is Q17, grove is Q15. Retain both raw samples for
            // the salt exposure threshold and palm distribution.
            let shelter = (25 * area + 65 * grove) / 100;
            // Loose sand leaves little stable rooting area in the driest
            // lowlands. Shelter still permits isolated patches near water.
            if 100 * warmth > 68 * UNIT
                && c.y > -5
                && c.y <= 6
                && 100 * moisture + 9 * shelter < 12 * UNIT
            {
                return None;
            }
            let [sites, nursery, capacity, vacant] =
                stand_scores(patch.y, [warmth, moisture], wet, [area, grove, gaps], shelter);
            #[cfg(test)]
            stand_survey::note(patch, h, [area, grove, wet, warmth], [sites, nursery, capacity]);
            let chance = sites.max(nursery).min(capacity);
            let draw = (h >> 24) as i32 * UNIT;
            let strand = c.y <= -5 && roll >= 4
                && 100 * warmth >= 10 * UNIT && 100 * wet >= -20 * UNIT;
            if c.y == -6 {
                // Both 12-cell families are free on this layer. Use one
                // for palms and the other for ordinary forest recruits.
                if strand && !pole && draw <= chance && inland(c.y, h, lower, upper, area, grove) {
                    family = 107;
                } else if draw > 176 * UNIT + 96 * shelter {
                    return None;
                }
            } else if strand && !inland(c.y, h, lower, upper, area, grove) {
                // Heath and open ground continue into the lowest forest.
                if pole || h & 3 != 0 || draw > 176 * UNIT + 96 * shelter {
                    return None;
                }
                family = 86;
            } else if 100 * warmth < 10 * UNIT || (c.y - 18) * UNIT > 108 * warmth {
                // Only low ground cover survives above the climatic tree line.
                if roll >= 3 || draw > 104 * UNIT + 162 * wet + 76 * shelter {
                    return None;
                }
            } else if roll < 3 && 1000 * wet > -285 * UNIT && 100 * shelter < 28 * UNIT {
                // Flower colonies fill breaks in the tree cover.
            } else if 100 * wet < -20 * UNIT && 100 * warmth > 54 * UNIT {
                let small = roll < 3;
                let mut density = (if small { 78 } else { 24 }) * UNIT;
                density -= (-wet - 27 * UNIT / 100).clamp(0, 24 * UNIT / 100) * 420;
                if roll == 3 || c.y > 6 || draw > density + 47 * shelter {
                    return None;
                }
                family = if small { 86 } else { 107 };
            } else {
                // Use the non-palm quarter of broad sites at sheltered
                // meadow edges. These can share the palm height encoding.
                if roll >= 4
                    && h & 3 == 0
                    && (-4..=9).contains(&c.y)
                    && 100 * moisture < 59 * UNIT
                    && 100 * wet < 32 * UNIT
                    && 100 * shelter < 6 * UNIT
                    && draw < 204 * UNIT + 60 * shelter
                {
                    family = 86;
                } else if draw > chance && !(roll < 2 && draw < 201 * UNIT + 84 * wet) {
                    // Some vacated sites support low heath. Keep its
                    // 40-cell radius on the non-palm, non-pole owners.
                    if roll < 4 || h & 3 != 0 || draw >= chance + 128 * vacant || pole {
                        return None;
                    }
                    family = 86;
                }
            }
            // Patchy palms share the stand's shelter. Avoid the extra
            // heat sample in cold climates and at incompatible sites.
            let recruit = if c.y == -6 { family == 107 } else { family == 1 };
            if recruit && c.y < 3 && roll >= 4 && h & 3 != 0 && 100 * warmth > 72 * UNIT {
                let rank = (h.wrapping_mul(0x27d4eb2d) >> 24) as i32;
                let palms = 157 + ((area * 3) >> 12) + (grove >> 9)
                    - 21 * (c.y + 5).max(0);
                if rank < palms {
                    let thermal = r.habitat_scalar((patch + IVec3::new(817, -3001, 2000)).to_array(), 15);
                    // 760 thousandths from Q21 to Q15.
                    let heat = 1000 * (UNIT / 2 - warmth) + ((95 * thermal) >> 3);
                    let coast = (c.y + 5).max(0) * 39 * UNIT;
                    if heat + coast < 35 * UNIT + 240 * wet + 120 * shelter {
                        family = 86;
                    }
                }
            }
            (family, 100 * wet > -15 * UNIT)
        } else {
            self.classic_family(root, c.y, h)?
        };
        if r.highlands {
            let x = (root.x & 1023) >> 2;
            let z = (root.z & 1023) >> 2;
            let q = root >> 10u32;
            for y in ((root.y + 256) >> 10) + 1..=super::field::earth::top() {
                let mut density = 0;
                for i in 0..4 {
                    let v = [q.x + (i & 1), y, q.z + (i >> 1)];
                    let d = sampler.control(v) - super::field::TREND * y;
                    density += d
                        * (if i & 1 == 0 { 256 - x } else { x })
                        * (if i & 2 == 0 { 256 - z } else { z });
                }
                if density > -18 * 65536 {
                    if c.y != -6 && roll < 3 && density > 48 * 65536 && cave_wet {
                        family = 107;
                        break;
                    }
                    return None;
                }
            }
        } else if (1..=6).any(|i| sampler.probe((root + IVec3::Y * (512 * i)).to_array()) > 0) {
            return None;
        }
        let mut lift = 0;
        if r.highlands {
            let mut low = 1;
            let mut high = if family == 1 { 86 } else { 22 };
            for _ in 0..7 {
                let code = (low + high) / 2;
                if code == low {
                    break;
                }
                let y = (if family == 1 { 3 } else { 12 }) * (code - 1);
                if sampler.partial((root + IVec3::Y * y).to_array(), super::field::LAST) > 0 {
                    low = code;
                    lift = y;
                } else {
                    high = code;
                }
            }
        }
        let species = (h >> 14) as usize & if c.y >= 8 { 1 } else { 3 };
        let conifer = c.y >= 8 || species < 2;

        let shore_tree = c.y == -6 && family != 1;
        if shore_tree {
            // Do not let an approximate salt threshold establish a tree
            // in the water. Both family codes keep their nominal XZ.
            if lift < 126 {
                return None;
            }
            if family == 107 {
                family = 1;
            }
        }
        let kind = if !r.highlands {
            species
        } else if c.y == -6 && !shore_tree {
            let base = if lift < 54 && roll >= 3 && !pole {
                37
            } else if lift < 63 {
                return None;
            } else if roll < 3 || pole {
                28
            } else if lift >= 126 && roll >= 9 {
                32
            } else {
                30
            };
            // Match the stone embed depth in rootCode.
            lift -= match base {
                28 => 3,
                30 => 9,
                _ => 0,
            };
            base + ((h >> 22) & 1) as usize
        } else if pole {
            if family != 1 {
                24 + ((h >> 22) & 1) as usize
            } else {
                51 + ((h >> 22) & 1) as usize
            }
        } else if family == 107 && roll < 3 {
            22 + ((h >> 22) & 1) as usize
        } else if family == 86 && roll < 3 {
            24 + ((h >> 22) & 1) as usize
        } else if family == 86 && h & 3 == 0 {
            42 + (roll as usize - 4) / 4
        } else if family == 107 && roll < 9 {
            26 + ((h >> 22) & 1) as usize
        } else if family != 1 {
            (if family == 86 { 16 } else { 18 }) + ((h >> 22) & 1) as usize
        } else if earth && roll < 3 && (h & 7) != 0 {
            let temp = 2500 * heat - 16 * (c.y + 4).max(0) * UNIT;
            if temp < 425 * UNIT {
                15
            } else if temp < 900 * UNIT {
                36
            } else if 100 * damp < 49 * UNIT {
                34
            } else if 100 * damp < 70 * UNIT {
                35
            } else {
                12
            }
        } else if earth && roll >= 4 {
            // Match plantKind at the origin of the site. Cool or high
            // sites favor conifers, wet soils favor tall trees of either family.
            // Vigor and summer retain hundredths of Q15. Age is a
            // seven-bit draw. Only ages 16..127 can have a wide crown.
            let soil = r.habitat_scalar((base + IVec3::new(913, 777, 117)).to_array(), 11) >> 2;
            let age = ((h >> 13) & 127) as i32;
            let vigor = 100 * damp + 28 * soil + 54 * age * (UNIT / 128) - 32 * UNIT;
            let summer = 100 * heat + 13 * soil;
            let forest = (500 * damp - 275 * UNIT).clamp(0, 100 * UNIT);
            let mature = age >= 16 && 100 * vigor > 5100 * UNIT - 14 * forest && 100 * damp > 40 * UNIT;
            if 25 * summer < (650 + 14 * c.y + 200 * ((h >> 14) & 3) as i32) * UNIT {
                if mature && !wide {
                    61
                } else if mature {
                    // Older pine cohorts share the same planting
                    // bounds but can divide into competing leaders.
                    match h & 7 {
                        0..=2 => 48,
                        3 => 57,
                        4 => 58,
                        5 => 59,
                        _ if age <= 70 => 58,
                        _ => 60,
                    }
                } else if vigor < 31 * UNIT {
                    41
                } else if vigor < 55 * UNIT {
                    if h & 8 != 0 {
                        1
                    } else {
                        40
                    }
                } else if h & 8 != 0 {
                    39
                } else {
                    0
                }
            } else if summer > 64 * UNIT && 100 * damp + 15 * soil < 46 * UNIT && age >= 24 {
                8
            } else if mature && !wide {
                62 + usize::from(summer > 58 * UNIT)
            } else if mature && 100 * damp + 18 * soil > 61 * UNIT && (h & 0x60) != 0 {
                53 + 2 * usize::from(summer > 58 * UNIT) + ((h >> 22) & 1) as usize
            } else if mature {
                if h & 128 != 0 {
                    if 100 * damp > 70 * UNIT && summer > 51 * UNIT {
                        50
                    } else {
                        49
                    }
                } else if summer > 72 * UNIT && h & 4 != 0 {
                    47
                } else if vigor < 78 * UNIT {
                    46
                } else {
                    45
                }
            } else if summer > 72 * UNIT && vigor > 72 * UNIT && h & 4 != 0 {
                4
            } else if age <= 11 || vigor < 32 * UNIT {
                7
            } else if age <= 23 || vigor < 51 * UNIT {
                5
            } else if vigor < 72 * UNIT {
                3
            } else {
                2
            }
        } else {
            match roll {
                0 if c.y == -5 => 13,
                0 if c.y > 5 || h & 32 != 0 => 14,
                0 => 12,
                1 if h & 64 != 0 => [15, 34, 35, 36][((h >> 22) & 3) as usize],
                1 => 11,
                2 if h & 3 == 0 && c.y < 7 => [15, 34, 35, 36][((h >> 22) & 3) as usize],
                2 => 9,
                3 => 10,
                4..=5 => {
                    if conifer {
                        8
                    } else {
                        7
                    }
                }
                6..=7 => {
                    if conifer {
                        6
                    } else {
                        5
                    }
                }
                8..=9 => {
                    if conifer {
                        4
                    } else {
                        3
                    }
                }
                10..=12 if conifer => 39 + (roll - 10) as usize,
                _ => species,
            }
        };
        debug_assert!(lift + 224 <= 512);
        Some(Site {
            h,
            root: root + IVec3::Y * lift,
            kind,
        })
    }
}
#[derive(Clone, Copy, Debug)]
pub struct Site {
    kind: usize,
    h: u32,
    pub root: IVec3,
}
impl Site {
    /// Highlands stores native model dimensions at the end of the atlas.
    pub fn height_m(&self, atlas: &[u32]) -> f64 {
        f64::from(self.extent(atlas).1) / 16.
    }
    /// Native maximum lateral offset and exclusive height from stamp_model.
    pub(super) fn extent(&self, atlas: &[u32]) -> (i32, i32) {
        let v = atlas[atlas.len() - ATLAS_VARIANTS + self.kind];
        ((v & 255) as i32, (v >> 8) as i32)
    }
    /// Identity of the fully rotated footprint, independent of location.
    pub fn orientation_key(&self) -> usize {
        self.kind * 8 + ((self.h >> 16) & 7) as usize
    }
    pub fn is_tree(&self) -> bool {
        matches!(self.kind,0..=8|16..=17|39..=41|45..=63)
    }
    pub fn is_flower(&self) -> bool {
        matches!(self.kind, 15 | 34..=36)
    }
    pub fn is_heath(&self) -> bool {
        matches!(self.kind, 42..=44)
    }
    pub fn is_desert(&self) -> bool {
        matches!(self.kind,18..=19|24..=27)
    }
    pub fn is_stone(&self) -> bool {
        matches!(self.kind,20..=23|28..=31)
    }
    pub fn occupied(&self, p: IVec3, atlas: &[u32]) -> bool {
        self.pigment(p, atlas).is_some()
    }
    /// Walk only populated 4³ pages. Invert the same mirror and swap as
    /// pigment() to recover each native voxel in site-local coordinates.
    pub fn visit_occupied(&self, atlas: &[u32], mut emit: impl FnMut(IVec3)) {
        self.visit_pigments(atlas, |p, _| emit(p));
    }
    /// Visit a native model before orientation or placement, including each
    /// occupied voxel's packed pigment, leaf, exposure and openness fields.
    /// For each axis-aligned ray the coordinates are emitted in rising order.
    pub fn visit_model(kind: usize, atlas: &[u32], emit: impl FnMut(IVec3, u32)) {
        Self { kind, h: 0, root: IVec3::ZERO }.visit_pigments(atlas, emit);
    }
    fn visit_pigments(&self, atlas: &[u32], mut emit: impl FnMut(IVec3, u32)) {
        for (j, &page) in atlas[self.kind * PAGES..(self.kind + 1) * PAGES]
            .iter()
            .enumerate()
        {
            if page >> 31 == 0 {
                continue;
            }
            let base = (page & 0x7fff_ffff) as usize;
            let x0 = 4 * (j % SIDE) as i32 - 56;
            let z0 = 4 * (j / SIDE % SIDE) as i32 - 56;
            let y0 = 4 * (j / (SIDE * SIDE)) as i32;
            for (i, &v) in atlas[base..base + 64].iter().enumerate() {
                if v >> 31 != 0 {
                    continue;
                }
                let mut x = x0 + (i & 3) as i32;
                let mut z = z0 + ((i >> 2) & 3) as i32;
                if self.h & 131072 != 0 {
                    x = -x;
                }
                if self.h & 262144 != 0 {
                    z = -z;
                }
                if self.h & 65536 != 0 {
                    std::mem::swap(&mut x, &mut z);
                }
                emit(IVec3::new(x, y0 + (i >> 4) as i32, z), v);
            }
        }
    }
    pub fn pigment(&self, p: IVec3, atlas: &[u32]) -> Option<u32> {
        let h = self.h;
        let IVec3 { mut x, y, mut z } = p - self.root;
        if h & 65536 != 0 {
            std::mem::swap(&mut x, &mut z);
        }
        if h & 131072 != 0 {
            x = -x;
        }
        if h & 262144 != 0 {
            z = -z;
        }
        let [x, y, z] = [x + 56, y, z + 56].map(|v| v as usize);
        if x >= 112 || z >= 112 || y >= 224 {
            return None;
        }
        let page = atlas[self.kind * PAGES + x / 4 + SIDE * (z / 4 + SIDE * (y / 4))] as usize;
        if page >> 31 == 0 {
            return None;
        }
        let voxel = atlas[(page & 0x7fffffff) + x % 4 + 4 * (z % 4 + 4 * (y % 4))];
        (voxel < 1 << 31).then_some(voxel)
    }
}

#[test]
fn clusters_attach_and_surf_follows_voxels() {
    use std::collections::{HashSet, VecDeque};
    for kind in (28..ATLAS_VARIANTS).chain([15]) {
        let model = source(kind);
        let mut cells: HashSet<_> = model
            .iter()
            .map(|v| IVec3::new(v.cell.x as i32, v.cell.y as i32, v.cell.z as i32))
            .collect();
        let attachment = IVec3::Y
            * match kind {
                28 | 29 => 3,
                30 | 31 => 9,
                _ => 0,
            };
        assert!(cells.remove(&attachment));
        let mut queue = VecDeque::from([attachment]);
        while let Some(p) = queue.pop_front() {
            for d in [IVec3::X, IVec3::Y, IVec3::Z] {
                for q in [p - d, p + d] {
                    if cells.remove(&q) {
                        queue.push_back(q);
                    }
                }
            }
        }
        assert!(cells.is_empty(), "disconnected model {kind}");
        if !(28..32).contains(&kind) {
            continue;
        }
        let dist = surf_distances(&model);
        // Check representative points against a direct nearest-cell search.
        for i in (0..dist.len()).step_by(7919) {
            let x = (i % 88) as i64 - 44;
            let z = (i / 88 % 88) as i64 - 44;
            let y = (i / (88 * 88)) as i64 - 10;
            let expected = model
                .iter()
                .map(|v| (v.cell.x - x).abs() + (v.cell.y - y).abs() + (v.cell.z - z).abs())
                .min()
                .unwrap()
                .min(10);
            assert_eq!(i64::from(dist[i]), expected);
        }
    }
}

#[test]
fn atlas_rows_match_independent_native_rays() {
    use frontier_world::Material::{Leaf, Wood};
    let mut rows = vec![0u128; 112 * 224];
    let mut bits = 0x946c_4b75_f1d2_36b9u128;
    for row in &mut rows {
        bits = bits.rotate_left(13).wrapping_mul(0x9e37_79b9);
        *row = bits & ((1u128 << 112) - 1);
    }
    // Check every X at the atlas edges and through the 64-bit seam.
    for y in [0, 3, 111, 207, 208, 219, 222, 223] {
        for z in [0, 1, 15, 16, 55, 96, 110, 111] {
            let planes = blocked_counts(&rows, y, z);
            for x in 0..112 {
                let mut direct = 0u128;
                for dz in -1..=1 {
                    for dx in -1..=1 {
                        let hit = [2, 4, 8, 16].into_iter().any(|d| {
                            let u = (x + dx * d) as usize;
                            let v = (z as i32 + dz * d) as usize;
                            let h = y + d as usize;
                            u < 112 && v < 112 && h < 224 && rows[v + 112 * h] & (1u128 << u) != 0
                        });
                        direct += u128::from(hit);
                    }
                }
                for (j, plane) in planes.iter().enumerate() {
                    assert_eq!((plane >> x) & 1, (direct >> j) & 1);
                }
            }
        }
    }

    // The first stroke fixes a page address. Repainting only changes
    // its pigment. Two probes block the blue trunk and an odd-height
    // leaf covers the red stem while missing all four probe distances.
    let voxel = |x, y, z, material, color| PlantVoxel {
        cell: Cell { x, y, z },
        material,
        color,
    };
    let leaf = |x, y, z| voxel(x, y, z, Leaf, [0., 1., 0.]);
    let shoots = [leaf(0, 0, 0), leaf(4, 2, 0)];
    let model = [
        voxel(0, 0, 0, Wood, [1., 0., 0.]),
        leaf(0, 4, 0),
        leaf(2, 2, -2),
        voxel(0, 0, 0, Wood, [0., 0., 1.]),
        voxel(-12, 0, 0, Wood, [1., 0., 0.]),
        leaf(-12, 3, 0),
    ];
    let mut atlas = vec![0; PAGES];
    let bounds = stamp_model(&mut atlas, 0, true, &shoots, &model, &mut rows);
    assert_eq!(bounds, 12 | (5 << 8));
    let first = 14 + SIDE * 14;
    assert_eq!(atlas[first] as usize, PAGES);
    assert_eq!(atlas[first + 1] as usize, PAGES + 64);
    assert_eq!(atlas[PAGES], (5 << 26) | 0xff0000);
    assert_eq!(atlas[PAGES + 64 + 32], (31 << 24) | 0xff00);
    assert_eq!(atlas[atlas[first - 3] as usize], (24 << 24) | 0xff);
}

#[test]
fn atlas_preserves_native_occupancy_for_alternate_model_source() {
    use frontier_world::Material::{Leaf, Wood};

    struct Sapling;
    impl ModelSource for Sapling {
        fn model(id: usize) -> Vec<PlantVoxel> {
            let wood = PlantVoxel {
                cell: Cell { x: 0, y: 0, z: 0 },
                material: Wood,
                color: [1., 0., 0.],
            };
            let mut model = vec![wood];
            if id == 1 {
                model.push(PlantVoxel {
                    cell: Cell { x: 1, y: 0, z: 0 },
                    material: Leaf,
                    color: [0., 1., 0.],
                });
            }
            model
        }
    }

    let mut atlas = models_with::<Sapling>(true);
    let maps = atlas.len() - ATLAS_VARIANTS;
    shadow_maps(&mut atlas, glam::Vec3::Y);
    let root = IVec3::new(-17, 71, 23);
    for flip in 0..8 {
        let site = Site { kind: 1, h: flip << 16, root };
        let axis = if flip & 1 == 0 { IVec3::X } else { IVec3::Z };
        let tip = if flip & 2 == 0 { axis } else { -axis };
        assert_eq!(site.extent(&atlas), (1, 1));
        assert_eq!(site.pigment(root, &atlas).unwrap() & 0x1ff_ffff, 0xff);
        assert_eq!(site.pigment(root + tip, &atlas).unwrap() & 0x1ff_ffff, 0x0100_ff00);
        assert!(!site.occupied(root - tip, &atlas));
        // Overhead light uses X as the horizontal axis and X cross Y = +Z
        // as the row axis. At y = 0 the packed depth is -112 + 128.
        let depth = |offset: IVec3| {
            let index = site.orientation_key() * 128 * 256
                + (128 + offset.z) as usize * 128 + (64 + offset.x) as usize;
            atlas[maps + index / 4].to_le_bytes()[index % 4]
        };
        assert_eq!(depth(tip), 16, "leaf in orientation {flip}");
        assert_eq!(depth(-tip), 0, "empty side in orientation {flip}");
    }
}

#[test]
fn atlas_preserves_native_occupancy() {
    let mut atlas = models(true);
    let shadows = atlas.len() - ATLAS_VARIANTS;
    let original = atlas[shadows..].to_vec();
    shadow_maps(&mut atlas, glam::Vec3::Y);
    assert_eq!(&atlas[atlas.len() - ATLAS_VARIANTS..], original);
    let maps = &atlas[shadows..];
    for k in 0..MODELS.len() {
        let model = source(k);
        let site = Site {
            kind: k,
            h: 0,
            root: IVec3::ZERO,
        };
        if site.is_tree() {
            let mut expected = None;
            for flip in 0..8 {
                let transformed = Site {
                    h: flip << 16,
                    ..site
                };
                let mut count = 0;
                transformed.visit_occupied(&atlas, |p| {
                    assert!(transformed.occupied(p, &atlas));
                    count += 1;
                });
                assert!(count > 0);
                assert_eq!(count, *expected.get_or_insert(count));
            }
        }
        for v in model {
            // With overhead light the unrotated map must cover every
            // original cell at its own height or a higher occupied cell.
            let index =
                ((8 * k) * 256 + (128 + v.cell.z) as usize) * 128 + (64 + v.cell.x) as usize;
            let depth = maps[index / 4].to_le_bytes()[index % 4];
            assert!(i64::from(depth) >= v.cell.y + 16);
            assert!(site.occupied(
                IVec3::new(v.cell.x as i32, v.cell.y as i32, v.cell.z as i32),
                &atlas
            ));
        }
        assert!(!site.occupied(IVec3::new(39, 223, 39), &atlas));
    }
}

#[test]
fn empty_cubes_match_independent_summed_volumes() {
    // A summed-volume table counts occupied sites in an arbitrary box.
    // Check both the certified radius and the first excluded shell.
    fn check(data: &[u32], side: usize, height: usize, pages: bool) {
        let pitch = side + 1;
        let layer = pitch * pitch;
        let mut sums = vec![0i32; layer * (height + 1)];
        let empty = |v: u32| (v >> 31 == 0) == pages;
        let pos = |i: usize| [i % side, i / side % side, i / (side * side)];
        for (i, &v) in data.iter().enumerate() {
            let [x, z, y] = pos(i);
            let p = x + 1 + (z + 1) * pitch + (y + 1) * layer;
            sums[p] = i32::from(!empty(v)) + sums[p - 1] + sums[p - pitch] + sums[p - layer]
                - sums[p - 1 - pitch]
                - sums[p - 1 - layer]
                - sums[p - pitch - layer]
                + sums[p - 1 - pitch - layer];
        }
        let bits = 3;
        let cap = (1 << bits) - 1;
        for (i, &v) in data.iter().enumerate().filter(|(_, v)| empty(**v) && **v != u32::MAX) {
            let [x, z, y] = pos(i);
            for octant in 0..8 {
                let count = |r: usize| {
                    let bound = |a: usize, n: usize, flag: usize, stride: usize| {
                        if octant & flag == 0 {
                            [a.saturating_sub(r) * stride, (a + 1) * stride]
                        } else {
                            [a * stride, (a + 1 + r).min(n) * stride]
                        }
                    };
                    let [a, b] = bound(x, side, 1, 1);
                    let [c, d] = bound(z, side, 2, pitch);
                    let [e, f] = bound(y, height, 4, layer);
                    let slab = |p: usize| {
                        sums[b + d + p] - sums[a + d + p] - sums[b + c + p] + sums[a + c + p]
                    };
                    slab(f) - slab(e)
                };
                let r = ((v as usize) >> (octant * bits)) & cap;
                assert_eq!(count(r), 0);
                if r < cap {
                    assert!(count(r + 1) > 0);
                }
            }
        }
    }
    let atlas = models(true);
    // Decompress the geometry independently from the distance transform.
    // Missing pages are air with no per-voxel certificate to test.
    let mut voxels = vec![u32::MAX; 112 * 112 * 224];
    for pages in atlas[..PAGES * MODELS.len()].chunks_exact(PAGES) {
        check(pages, SIDE, HEIGHT, true);
        voxels.fill(u32::MAX);
        for (p, &word) in pages.iter().enumerate() {
            if word >> 31 == 0 { continue; }
            let base = (word & 0x7fff_ffff) as usize;
            let x = 4 * (p % SIDE);
            let z = 4 * (p / SIDE % SIDE);
            let y = 4 * (p / (SIDE * SIDE));
            for (k, &v) in atlas[base..base+64].iter().enumerate() {
                let cell = x + k % 4 + 112 * (z + k / 4 % 4 + 112 * (y + k / 16));
                voxels[cell] = v;
            }
        }
        check(&voxels, 112, 224, false);
    }
}

#[test]
fn displaced_stands_have_unique_owners() {
    for seed in [0, 1718846597, u32::MAX] {
        let r = frontier_world::highlands::recipe(seed.into());
        for x in -32..32 {
            for z in -32..32 {
                let key = IVec3::new(x, -3, z);
                let (centre, radius) = stands::proposal(r, key);
                assert_eq!((centre.x >> 7, centre.z >> 7), (x, z));
                // The furthest integer cells on the boundary of every
                // horizontal chord of the atlas disk stay with this root.
                for dx in -radius..=radius {
                    let dz = (radius*radius - dx*dx).isqrt();
                    for sign in [-1, 1] {
                        let p = centre + IVec3::new(dx, 0, sign*dz);
                        assert_eq!(stands::owner(r, p), key);
                        for side in [8, 32] {
                            assert_eq!(stands::first(p), stands::first(p & IVec3::splat(-side)));
                        }
                    }
                }
            }
        }
    }
}

#[test]
fn packed_stand_instance_words_preserve_layer_orientation_and_species() {
    const { assert!(ATLAS_VARIANTS <= 64) };
    // Fields of the GPU record don't overlap. Sweep every XZ pair and
    // independently exercise the low byte and both extreme model IDs.
    let roundtrip = |x: u32, z: u32, lower: u32, rot: u32, kind: u32| {
        let bits = lower | (x << 8) | (z << 15) | (rot << 23) | (kind << 26);
        assert_eq!(((bits >> 8) & 127, (bits >> 15) & 127), (x, z));
        assert_eq!((bits & 255, (bits >> 23) & 7, bits >> 26), (lower, rot, kind));
    };
    for x in 0..128 {
        for z in 0..128 {
            roundtrip(x, z, 255, 7, 63);
        }
    }
    for code in 0..=255 {
        for rot in 0..8 {
            for kind in [0, 1, 60, 63] {
                roundtrip(127, 127, code, rot, kind);
            }
        }
    }
}

#[test]
fn packed_stand_weather_rounds_both_channels_and_one_exactly() {
    let recipe = frontier_world::highlands::recipe(44);
    let mut knots = [0; 32];
    // A half-step recovers every possible 17-bit intermediate. Run
    // both channels in opposite directions to catch accidental carries.
    let scale = |m: u32| ((i64::from(m) * i64::from(UNIT) + 65535) / 131070) as i32;
    for m in 0..=131070u32 {
        let pack = |v: u32| v | ((65535 - v) << 16);
        knots[0] = pack(m / 2);
        knots[1] = pack(m - m / 2);
        let a = Audit { recipe, origin: IVec3::ZERO, climate: &knots, atlas: &[] };
        assert_eq!(a.site_weather(IVec3::new(4096, 0, 0)), [scale(m), scale(131070 - m)]);
    }
}

#[test]
fn packed_stand_weather_survives_negative_grid_rebases() {
    let recipe = frontier_world::highlands::recipe(u64::MAX);
    let knot = |x, z| recipe.site_hash([x, 0, z], 815);
    let origins = [IVec3::splat(-113), IVec3::new(-104, -24, -154)];
    let grids = origins.map(|origin| {
        let base = origin >> 3u32;
        (0..900).map(|i| knot(base.x + i % 30, base.z + i / 30)).collect::<Vec<_>>()
    });
    let samples = [-8193, -8192, -8191, -256, -1, 0, 1, 255, 8191, 8192, 8193];
    for x in samples {
        for z in samples {
            let p = IVec3::new(x, -1536, z);
            let result = [0, 1].map(|i| {
                let a = Audit { recipe, origin: origins[i], climate: &grids[i], atlas: &[] };
                a.site_weather(p.with_y(if i == 0 { -1536 } else { 32511 }))
            });
            assert_eq!(result[0], result[1]);
            // Compare with the unrounded 42-bit bilinear numerator.
            for (shift, actual) in [0u32, 16].into_iter().zip(result[0]) {
                let mut sum = 0i64;
                for j in 0..4 {
                    let v = knot((x >> 13) + (j & 1), (z >> 13) + (j >> 1));
                    let u = (v >> shift) & 65535;
                    let wx = if j & 1 == 0 { 8192 - (x & 8191) } else { x & 8191 };
                    let wz = if j & 2 == 0 { 8192 - (z & 8191) } else { z & 8191 };
                    sum += i64::from(u) * i64::from(wx) * i64::from(wz);
                }
                let scale = 65535i64 << 26;
                let ideal = (sum * i64::from(UNIT) + scale / 2) / scale;
                assert!((i64::from(actual) - ideal).abs() <= 1);
            }
        }
    }
}

#[test]
fn packed_stand_recruitment_is_a_signed_fixed_point_product() {
    for score in [i32::MIN, -2137 * UNIT + 1, -1, 0, 1, 331 * UNIT + 17, i32::MAX] {
        for fraction in [0, 1, 327, 16384, UNIT - 1, UNIT] {
            let wide = i64::from(score) * i64::from(fraction);
            assert_eq!(i64::from(recruited(score, fraction)), wide >> 15);
        }
    }
}

#[test]
fn packed_stand_openings_retain_recruits_and_leave_dry_woods_alone() {
    for recruit in [0, 1, UNIT / 2, UNIT - 1, UNIT] {
        assert_eq!(released(recruit, 0, -UNIT, -UNIT), 0);
        let mut last = 0;
        for t in 0..=256 {
            let loss = released(recruit, -t * 512, 0, 0);
            assert!(loss >= last && 8 * loss <= 7 * recruit);
            assert_eq!(released(0, -t * 512, -UNIT, -UNIT), 0);
            last = loss;
        }
        assert_eq!(last, (7 * recruit) / 8);
    }
    assert_eq!(released(UNIT, -65536, 0, 0), UNIT / 2);
}

#[test]
fn packed_stand_shelter_samples_the_shared_surface() {
    for seam in -3528..=3776 {
        for drop in [8300, 65536, 1048576] {
            assert_eq!(shelter_lift(seam + drop, seam), 256);
            assert_eq!(shelter_lift(seam, seam - drop), 0);
        }
    }
    assert_eq!(shelter_lift(3776, -3528), 128);
    for drop in [1, 32, 700, 30100] {
        for i in 0..=256 {
            let a = drop * i;
            let b = drop * (256 - i);
            assert_eq!(shelter_lift(3776 + a, -3528 - b), i as i32);
            assert!(i32::try_from(a * 256).is_ok());
        }
    }
}

#[test]
fn packed_stand_shore_line_is_continuous_across_layers() {
    // Both sides of a linear density profile predict the same exposure.
    // Compare the shader's signed shifts with mathematical floors.
    for h in 0u32..256 {
        for (a, g) in [(-131072, -32768), (-1, 3), (0, 0), (129024, 32256)] {
            let rank = (h.wrapping_mul(0x85ebca6b) >> 24) as i32;
            let line = rank - 84 - i32::div_euclid(a, 4096) - i32::div_euclid(g, 1024);
            for height in [line - 1, line, line + 1, -1, 0, 1] {
                let face = i64::from(height) * 512;
                let lower = inland(-6, h, face + 256 * 512, face, a, g);
                let upper = inland(-5, h, face, face - 256 * 512, a, g);
                assert_eq!(lower, upper);
                assert_eq!(upper, height > line);
            }
        }
    }
}

#[test]
fn packed_stand_endpoint_has_exactly_one_owner_even_at_zero() {
    // The last included amplitude at each level is one smaller on
    // the positive side of the signed noise lattice.
    for (level, negative, positive) in [(8, 3776, 3528), (6, 704, 648)] {
        assert_eq!(super::field::bound(level), negative);
        assert_eq!(negative - ((1 << level) - (1 << super::field::LAST)), positive);
    }
    for d in -3900..=3900 {
        for residual in [-3776, 0, 3528] {
            let solid = d + residual > 0;
            let mut probes = 0;
            let below = upright_bracket(8192, d, true, |y| {
                assert_eq!(y, 256);
                probes += 1;
                solid
            });
            let above = upright_bracket(d, -8192, true, |y| {
                assert_eq!(y, 0);
                probes += 1;
                solid
            });
            assert_eq!((below, above), (!solid, solid));
            assert_eq!(probes, if (-3527..=3776).contains(&d) { 2 } else { 0 });
            assert_eq!(upright_bracket(8192, d, false, |_| unreachable!()), d <= -3776);
            assert_eq!(upright_bracket(d, -8192, false, |_| unreachable!()), d > 3776);
        }
    }
}

#[test]
fn packed_stand_support_must_reach_each_crossed_face() {
    for (i, x, z) in [(0, 54, 54), (1, 969, 54), (2, 54, 969), (3, 969, 969)] {
        let p = IVec3::new(x, 768, z);
        let mut face = [15; 4];
        face[i] = -14;
        assert!(!shared_support(p, face, -14));
        face[i] = -13;
        assert!(shared_support(p, face, -14));
        assert!(!shared_support(p, face, 14));
    }
}

#[cfg(test)]
fn shore_sites() -> &'static [(IVec3, [Option<Site>; 2])] {
    // Cache only the immutable survey shared by the Earth fixtures.
    static SITES: std::sync::OnceLock<Vec<(IVec3, [Option<Site>; 2])>> = std::sync::OnceLock::new();
    assert!(super::field::earth::enabled());
    SITES.get_or_init(|| {
        let recipe = frontier_world::highlands::recipe(1718846597);
        let (x, z) = (-33184 >> 3, -40600 >> 3);
        let origin = IVec3::new((x >> 3) - 112, -24, (z >> 3) - 112);
        let mut grid = vec![];
        climate(origin, &mut grid, recipe.seed);
        let audit = Audit { recipe, origin, climate: &grid, atlas: &[] };
        let mut sampler = super::field::Sampler::new(recipe);
        let mut sites = Vec::new();
        for u in x - 12..x + 12 {
            for v in z - 12..z + 12 {
                let key = IVec3::new(u, -6, v);
                let pair = [key, key + IVec3::Y].map(|k| audit.site(k, &mut sampler));
                sites.push((key, pair));
            }
        }
        sites
    })
}

#[test]
#[ignore = "requires FRONTIER_EARTH=1"]
fn earth_outcrop_loses_every_exposed_stone_at_its_last_terrain_contact() {
    use frontier_world::{highlands::DATUM, Material};
    use std::collections::{BTreeSet, HashSet};

    let mut w = super::world(1718846597);
    let terrain = |c: Cell| w.column(c.x, c.z).material_without_fluid(c.y);
    // Find a real shore outcrop. Its buried samples belong to the field.
    // Each exposed component of a connected, embedded model touches rock.
    let exposed = shore_sites()
        .iter()
        .filter_map(|(_, pair)| pair[0].as_ref())
        .filter(|site| site.is_stone())
        .find_map(|site| {
            let mut cells = HashSet::new();
            site.visit_occupied(super::atlas(), |d| {
                let p = site.root + d;
                let c = Cell { x: p.x.into(), y: (p.y + DATUM).into(), z: p.z.into() };
                if !terrain(c).is_blocking() {
                    cells.insert(c);
                }
            });
            (!cells.is_empty()).then_some(cells)
        })
        .expect("exposed shore outcrop");
    let mut contacts = BTreeSet::new();
    for &p in &exposed {
        assert_eq!(w.material_without_fluid(p), Material::Stone);
        for step in [-1, 1] {
            for q in [
                Cell { x: p.x + step, ..p },
                Cell { y: p.y + step, ..p },
                Cell { z: p.z + step, ..p },
            ] {
                if !exposed.contains(&q) && terrain(q).is_blocking() {
                    contacts.insert(q);
                }
            }
        }
    }
    assert!(!contacts.is_empty());
    let cuts: Vec<_> = contacts.into_iter().collect();
    w.replay_terrain_edits(cuts.iter().map(|&p| (p, Material::Air)));
    let mut released = HashSet::new();
    for v in w.detach_cut_trees(&cuts).into_iter().flat_map(|b| b.voxels) {
        if exposed.contains(&v.cell) {
            assert_eq!(v.material, Material::Stone);
            assert!(released.insert(v.cell));
        }
    }
    assert_eq!(released.len(), exposed.len());
    let mut restored = super::world(1718846597);
    restored.replay_terrain_edits(w.terrain_edits());
    for p in exposed {
        assert_eq!(restored.material_without_fluid(p), Material::Air);
    }
}

#[test]
#[ignore = "requires FRONTIER_EARTH=1"]
fn earth_beach_grass_has_one_supported_owner() {
    let recipe = frontier_world::highlands::recipe(1718846597);
    let audit = Audit { recipe, origin: IVec3::ZERO, climate: &[], atlas: &[] };
    let mut sampler = super::field::Sampler::new(recipe);
    for &(key, pair) in shore_sites() {
        assert!(pair[0].is_none() || pair[1].is_none(), "double owner at {key:?}");
        for (layer, site) in pair.into_iter().enumerate() {
            let Some(site) = site else { continue };
            let p = site.root;
            let owner = key + IVec3::Y * layer as i32;
            assert_eq!(audit.site_key(p), owner);
            assert_eq!((p.x >> 8, p.z >> 8), (key.x >> 1, key.z >> 1));
            if !(site.is_tree() || matches!(site.kind, 32 | 33)) {
                continue;
            }
            let base = p.with_y(owner.y * 256);
            assert!(sampler.partial(base.to_array(), super::field::LAST) > 0);
            assert!(sampler.partial((base + IVec3::Y * 256).to_array(), super::field::LAST) <= 0);
            assert!(sampler.partial(p.to_array(), super::field::LAST) > 0);
            if layer != 0 {
                continue;
            }
            assert_eq!(stands::root(recipe, owner), base);
            let margin = |radius| {
                for d in [IVec3::X, -IVec3::X, IVec3::Z, -IVec3::Z] {
                    assert_eq!(audit.site_key(p + d * radius), owner);
                }
            };
            if site.is_tree() {
                assert!((126..=240).contains(&(p.y & 255)));
                assert_eq!((p.y & 255) % 12, 0);
                let wide = site.h & 0xfe000 > 15 * 8192 && stands::proposal(recipe, owner).1 == stands::RADIUS;
                margin(if wide { 55 } else { 40 });
            } else {
                assert!((126..=252).contains(&(p.y & 255)));
                margin(22);
            }
        }
    }
}

#[test]
#[ignore = "requires FRONTIER_EARTH=1"]
fn earth_beach_grass_has_one_supported_owner_at_a_mixed_forest_edge() {
    let recipe = frontier_world::highlands::recipe(1718846597);
    let mut spread = false;
    let mut trees = [false; 2];
    for &(key, pair) in shore_sites() {
        for (layer, site) in pair.into_iter().enumerate() {
            let Some(site) = site else { continue };
            trees[layer] |= site.is_tree();
            if matches!(site.kind, 32 | 33) {
                let p = site.root;
                assert_eq!(stands::root(recipe, key + IVec3::Y * layer as i32), p.with_y(p.y & -256));
                // Clumps may cross either edge of the nominal 8 m bin.
                let (x, z) = (p.x & 127, p.z & 127);
                spread |= x.min(127-x).min(z).min(127-z) < 22;
            }
        }
    }
    assert!(spread);
    assert_eq!(trees, [true, true]);
}

#[test]
#[ignore = "requires FRONTIER_EARTH=1"]
fn earth_crowns_cross_brick_borders_without_changing_owner() {
    use frontier_world::highlands;
    assert!(super::field::earth::enabled());
    let recipe = highlands::recipe(1718846597);
    let atlas = models(true);
    let mut sampler = super::field::Sampler::new(recipe);
    let (x, z) = (-33284 >> 3, -40480 >> 3);
    let origin = IVec3::new((x >> 3) - 112, -24, (z >> 3) - 112);
    let mut field = vec![];
    climate(origin, &mut field, recipe.seed);
    let audit = Audit {
        recipe,
        atlas: &atlas,
        origin,
        climate: &field,
    };
    let mut cursor = Cursor::default();
    let mut crosses = 0;
    for u in x - 8..x + 8 {
        for v in z - 8..z + 8 {
            for y in -5..15 {
                let key = IVec3::new(u, y, v);
                let Some(site) = audit.site(key, &mut sampler) else {
                    continue;
                };
                if !site.is_tree() {
                    continue;
                }
                let root = site.root;
                assert_eq!(audit.site_key(root), key);
                assert_eq!((root.x >> 8, root.z >> 8), (u >> 1, v >> 1));
                let mut crossing = None;
                site.visit_occupied(&atlas, |t| {
                    let p = root + t;
                    if (p.x >> 10, p.z >> 10) != (root.x >> 10, root.z >> 10) {
                        crossing = Some(p);
                    }
                });
                if let Some(p) = crossing {
                    let owner = audit
                        .lookup(p, &mut sampler, &mut cursor)
                        .expect("lost crown");
                    assert_eq!(owner.root, root);
                    assert_eq!(owner.pigment(p, &atlas), site.pigment(p, &atlas));
                    crosses += 1;
                }
            }
        }
    }
    assert!(crosses > 0);
}
