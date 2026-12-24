//! Native plant voxels and regional climate shared with the game.
//! Sites and exposure come from the volumetric field, never a height map.
use frontier_world::vegetation::PlantVoxel;
use frontier_world::{
    vegetation::{living_flora, model_for, PlantRecord, Species},
    Cell,
};
use glam::IVec3;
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
mod climate;
pub use climate::{climate, CLIMATE_SIDE};
// A two-level map keeps the original coordinates and per-voxel pigments.
// Empty 4^3 pages store a Chebyshev distance to occupied pages.
// 112 cells across for mature stands. The plantAt page strides in
// trace.wgsl use the same 28 × 56 × 28 page layout.
const SIDE: usize = 28;
const HEIGHT: usize = 56;
const PAGES: usize = SIDE * SIDE * HEIGHT;
const MODELS: [u8; 61] = [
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
];
pub const ATLAS_VARIANTS: usize = MODELS.len();
fn source(id: usize) -> Vec<PlantVoxel> {
    let tree = primary(id);
    if matches!(id, 45..=50 | 53..=60) && super::field::earth::enabled() {
        coppice::grow(id, tree)
    } else {
        tree
    }
}

fn primary(id: usize) -> Vec<PlantVoxel> {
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

// Seven levels of local sky access plus full occlusion, evaluated
// once on the native plant. The symmetric set of upward directions
// is unchanged by instance rotations and reflections.
fn openness(occupied: &[bool], x: usize, y: usize, z: usize) -> u32 {
    let mut open = 0;
    for dz in -1..=1 {
        for dx in -1..=1 {
            let blocked = [2usize, 4, 8, 16].into_iter().any(|d| {
                let u = (x as i32 + dx * d as i32) as usize;
                let v = (z as i32 + dz * d as i32) as usize;
                u < 112 && v < 112 && y + d < 224 && occupied[u + 112 * (v + 112 * (y + d))]
            });
            open += u32::from(!blocked);
        }
    }
    (7 * open + 4) / 9
}

// Orthographic depth in native cell units for each model orientation.
// All occupied centres lie within sqrt(59² + 112²) < 127 of
// the atlas centre. Zero is empty. Positive bytes encode depth + 128.
pub fn shadow_maps(atlas: &mut Vec<u32>, sun: glam::Vec3) {
    let axis = glam::Vec3::new(-sun.z, 0., sun.x);
    let axis = if axis.length_squared() < 1.0e-12 {
        glam::Vec3::X
    } else {
        axis.normalize()
    };
    let up = axis.cross(sun);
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
                    let u = (p.dot(axis) + 64.5) as usize;
                    let v = (p.dot(up) + 128.5) as usize;
                    let d = (p.dot(sun) + 128.5) as u8;
                    let pixel = &mut depths[((8 * id + orientation) * 256 + v) * 128 + u];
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
pub fn models(highlands: bool) -> Vec<u32> {
    let variants = &MODELS[..if highlands { MODELS.len() } else { 4 }];
    let mut atlas = vec![0; PAGES * variants.len()];
    let mut bounds = Vec::with_capacity(variants.len());
    let mut surf = Vec::<u32>::new();
    let mut occupied = vec![false; if highlands { 112 * 112 * 224 } else { 0 }];
    for id in 0..variants.len() {
        let model = source(id);
        if (28..=31).contains(&id) {
            let distances = surf_distances(&model);
            surf.extend(
                distances
                    .chunks_exact(4)
                    .map(|v| u32::from_le_bytes(v.try_into().unwrap())),
            );
        }
        let shoots = if highlands
            && !(super::field::earth::enabled() && matches!(id, 2 | 3 | 4 | 5 | 7 | 8))
        {
            sprays(&model, id)
        } else {
            vec![]
        };
        let cells = shoots.iter().chain(&model);
        // Keep two material flags with each original pigment. A leaf
        // can collect snow only where the vertical column is exposed.
        let mut top = [-1i64; 112 * 112];
        if highlands {
            occupied.fill(false);
            for v in cells.clone() {
                let Cell { x, y, z } = v.cell;
                assert!(
                    x.abs() < 56
                        && z.abs() < 56
                        && x * x + z * z <= 59 * 59
                        && (0..224).contains(&y),
                    "model {id} exceeds the rotatable atlas at ({x}, {y}, {z})"
                );
                let column = (x + 56 + 112 * (z + 56)) as usize;
                top[column] = top[column].max(y);
                occupied[column + 112 * 112 * y as usize] = true;
            }
        }
        // Pack dimensions from the actual voxels, including sprays.
        // Rotation and reflection keep this horizontal radius valid.
        let radius = cells
            .clone()
            .map(|v| v.cell.x.abs().max(v.cell.z.abs()))
            .max()
            .unwrap();
        let limit = if matches!(id, 9 | 11..=15 | 22..=25 | 28..=29 | 34..=36) {
            17
        } else if matches!(id, 51..=52) {
            23
        } else if id >= 45 {
            55
        } else {
            40
        };
        assert!(radius <= limit);
        let height = cells.clone().map(|v| v.cell.y + 1).max().unwrap();
        assert!(height <= 224);
        bounds.push((radius as u32) | ((height as u32) << 8));
        let index = |x, y, z| id * PAGES + x + SIDE * (z + SIDE * y);
        for voxel in cells {
            let Cell { x, y, z } = voxel.cell;
            let [x, y, z] = [x + 56, y, z + 56].map(|v| v as usize);
            assert!(x < 112 && y < 224 && z < 112, "model exceeds atlas");
            let page = index(x / 4, y / 4, z / 4);
            if atlas[page] == 0 {
                atlas[page] = atlas.len() as u32;
                atlas.resize(atlas.len() + 64, 0);
            }
            let [r, g, b] = voxel.color.map(|v| (v.clamp(0., 1.) * 255.).round() as u32);
            let cell = atlas[page] as usize + x % 4 + 4 * (z % 4 + 4 * (y % 4));
            let mut pigment = (r | (g << 8) | (b << 16)).max(1);
            if highlands {
                pigment |= openness(&occupied, x, y, z) << 26;
                if voxel.material == frontier_world::Material::Leaf {
                    pigment |= 1 << 24;
                }
                if top[x + 112 * z] - y as i64 <= 2 {
                    pigment |= 1 << 25;
                }
            }
            // Reserve one auxiliary value for stone. A covered woody
            // voxel with all nine probes open uses the adjacent level.
            if highlands && pigment >> 24 == 28 {
                pigment -= 1 << 26;
            }
            if matches!(id,20..=23|28..=31) {
                pigment = (pigment & 0xffffff) | (28 << 24);
            }
            atlas[cell] = pigment;
        }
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
    // Occupied voxels keep their RGB. In the remaining words store an
    // independent 2-bit clearance for each local traversal octant.
    let mut masks = [[[0u64; 3]; 8]; 64];
    for (a, entry) in masks.iter_mut().enumerate() {
        for (octant, ranges) in entry.iter_mut().enumerate() {
            for b in 0usize..64 {
                let mut radius = 0;
                for axis in 0..3 {
                    let v = (a >> (2 * axis)) & 3;
                    let w = (b >> (2 * axis)) & 3;
                    if v != w && (w > v) != (octant & (1 << axis) != 0) {
                        radius = 4;
                        break;
                    }
                    radius = radius.max(v.abs_diff(w));
                }
                for (r, mask) in ranges.iter_mut().enumerate() {
                    if radius <= r + 1 {
                        *mask |= 1 << b;
                    }
                }
            }
        }
    }
    for block in atlas[PAGES * variants.len()..].chunks_exact_mut(64) {
        let occupied = block
            .iter()
            .enumerate()
            .fold(0u64, |acc, (i, v)| acc | (u64::from(*v != 0) << i));
        for (v, entry) in block.iter_mut().zip(&masks) {
            if *v != 0 {
                continue;
            }
            *v = 1 << 31;
            for (j, r) in entry.iter().enumerate() {
                *v |= (r.iter().take_while(|m| **m & occupied == 0).count() as u32) << (2 * j);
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

// One horizontal partition per 64 m tile. Shifting successive cut lines
// by at most 16 cells leaves at least 112 cells for a rotated crown.
// Shifts never exceed half a site, so inversion takes two comparisons.
// The long axis alternates by tile. Each transverse strip has its own
// drift along the row. See standBounds and standAt in trace.wgsl.
fn edge(i: i32, h: u32) -> i32 {
    let bound = 16 * i.min(8 - i);
    let drift = 2 * ((h & 63) as i32) - 63;
    128 * i + drift.clamp(-bound, bound)
}
fn strip(x: i32, h: u32) -> i32 {
    let i = x >> 7;
    i - i32::from(x < edge(i, h)) + i32::from(x >= edge(i + 1, h))
}
fn partition(r: super::field::Recipe, x: i32, z: i32, inverse: bool) -> [[i32; 3]; 2] {
    let shift = if inverse { 10 } else { 3 };
    let [a, b] = [x >> shift, z >> shift];
    let hash = |row| r.site_hash([a, row, b], 333);
    let h = hash(-1);
    let swap = h & 256 != 0;
    let [u, v] = if swap { [z, x] } else { [x, z] };
    let axis = |p: i32, h: u32| {
        let i = if inverse { strip(p & 1023, h) } else { p & 7 };
        [i, edge(i, h), edge(i + 1, h)]
    };
    let row = axis(v, h);
    let col = axis(u, hash(row[0]));
    if swap {
        [row, col]
    } else {
        [col, row]
    }
}

impl Audit<'_> {
    pub fn site_key(&self, p: IVec3) -> IVec3 {
        let mut key = IVec3::new(p.x >> 7, p.y >> 8, p.z >> 7);
        if self.recipe.highlands && super::field::earth::enabled() {
            let [x, z] = partition(self.recipe, p.x, p.z, true);
            key.x = (key.x & !7) + x[0];
            key.z = (key.z & !7) + z[0];
        }
        key
    }

    pub fn lookup<'b>(
        &self,
        p: IVec3,
        sampler: &mut super::field::Sampler,
        cursor: &'b mut Cursor,
    ) -> Option<&'b Site> {
        let key = self.site_key(p);
        if cursor.key != Some(key) {
            cursor.key = Some(key);
            cursor.sites[0] = self.site(key, sampler);
            if self.recipe.highlands {
                cursor.sites[1] = self.site(key - IVec3::Y, sampler);
                assert!(cursor.sites[0].is_none() || cursor.sites[1].is_none());
            }
        }
        cursor
            .sites
            .iter()
            .flatten()
            .find(|tree| tree.occupied(p, self.atlas))
    }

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
    pub(super) fn rainfall(&self, root: IVec3) -> f32 {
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
    pub fn site(&self, key: IVec3, sampler: &mut super::field::Sampler) -> Option<Site> {
        let r = self.recipe;
        let c = IVec3::new(key.x >> 1, key.y, key.z >> 1);
        let earth = super::field::earth::enabled() && r.highlands;
        let ceiling = if earth { 127 } else { 15 };
        if !(-6..ceiling).contains(&c.y) || (!r.highlands && c.y == -6) {
            return None;
        }
        let k = (key.x & 1) + 2 * (key.z & 1);
        // Consecutive vertical sites share the root column. Their
        // solid-bottom and empty-top tests are mutually exclusive.
        let column = if r.highlands { c.with_y(0) } else { c };
        let mut h = r.site_hash(column.to_array(), 19 + k as u32);
        // Same competition draw as siteSeed. Keep it invariant over y.
        if earth
            && ((h >> 8) & 15) < 4
            && self.weather(column * 256, 16) > 0.54 + 0.014 * ((h >> 20) & 15) as f32
            && self.weather(column * 256, 0) > 0.19
        {
            // Better light in a gap advances the age class, independent
            // of the occupancy draw in the upper byte.
            h |= 2048 | (1 << 17);
        }
        let base = c * 256;
        // Young stands have a smaller exclusion radius. Let their
        // roots occupy a five-metre span instead of concentrating all
        // trunks in the central metre reserved for mature crowns.
        let tree = earth && ((h >> 8) & 15) >= 4;
        let pole = tree
            && (h & 48 == 0 || h & 0x80008 == 0)
            && (h & 0x80038 == 0
                || self.weather(base, 16) < 0.55 + 0.012 * ((h >> 16) & 15) as f32)
            && self.weather(base, 0) < 0.40 + 0.011 * ((h >> 20) & 15) as f32;
        let wide = tree && !pole && (h & 0xfe000) > 15 * 8192;
        let (pad, width) = if pole {
            (24, 80)
        } else if wide {
            (56, 16)
        } else if r.highlands && ((h >> 8) & 15) < 3 {
            (18, 92)
        } else {
            (41, 46)
        };
        let root = if earth {
            let [x, z] = partition(r, key.x, key.z, false);
            let offset = |[i, left, right]: [i32; 3], draw: u32| {
                // Roots must sample their own 16 m terrain stencil.
                // A branch may cross that stencil inside its own strip.
                let anchor = (i >> 1) * 256;
                let radius = pad - 1;
                let lo = (left + radius - anchor).max(0);
                let hi = (right - radius - anchor).min(256);
                lo + (draw % (hi - lo) as u32) as i32
            };
            base + IVec3::new(offset(x, h), 0, offset(z, h.rotate_right(17)))
        } else {
            base + IVec3::new(
                pad + (h % width) as i32 + 128 * (k & 1),
                0,
                pad + ((h >> 7) % width) as i32 + 128 * (k >> 1),
            )
        };
        let lower = sampler.partial(root.to_array(), 8);
        let upper = sampler.partial((root + IVec3::Y * 256).to_array(), 8);
        // Orientation is fixed throughout the column, so opposite
        // layers still cannot compete for the same storage byte.
        let roll = (h >> 8) & 15;
        if r.highlands && roll == 3 && h & 32 != 0 {
            if c.y == -6 || lower > -3776 || upper <= 3776 || self.rainfall(root) < -0.15 {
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
        if lower <= 3776 || upper > -3776 {
            return None;
        }
        let [a, b, d, e] = [0, 1, 2, 3].map(|i| {
            sampler.partial((base + IVec3::new(i & 1, 0, i >> 1) * 256).to_array(), 8) / 256
        });
        if 128 * ((b + e - a - d).abs() + (d + e - a - b).abs()) > lower - upper {
            return None;
        }
        let wet = self.rainfall(root);
        let mut family = 1;
        if r.highlands {
            let area = r.habitat_noise((root + IVec3::new(711, 1179, 5513)).to_array(), 11);
            let grove = r.habitat_noise((root + IVec3::new(853, 198, 738)).to_array(), 9);
            let shelter = area + 0.65 * grove;
            let alpine = (c.y - 9).max(0) as f32 * 36.;
            let warmth = if earth { self.weather(root, 0) } else { 0.5 };
            // Loose sand leaves little stable rooting area in the driest
            // lowlands. Shelter still permits isolated patches near water.
            if earth
                && warmth > 0.68
                && c.y > -5
                && c.y <= 6
                && self.weather(root, 16) + 0.09 * shelter < 0.12
            {
                return None;
            }
            let chance = if earth {
                let exposure = (c.y as f32 - 6. - 108. * warmth).max(0.);
                let tundra = (0.19 - warmth).max(0.) * 1800.;
                let sites = 65. + 574. * wet + 688. * shelter + 129. * (warmth - 0.46).max(0.)
                    - 19. * exposure
                    - tundra;
                // Fine gaps break up regular spacing within larger stands.
                let gaps = r.habitat_noise((root + IVec3::new(107, 65, 3047)).to_array(), 9);
                let capacity = 182. + (wet * 135.).clamp(0., 61.) + 67. * gaps;
                // Closed, humid forest recruits between older groves.
                // Retain exposed gaps on ridges and dry valley floors.
                let humid = ((self.weather(root, 16) - 0.56) * 4.).clamp(0., 1.);
                let recruit = humid * (warmth * 6. - 0.65).clamp(0., 1.);
                let nursery = 236. + 84. * wet + 95. * gaps - 19. * exposure - tundra;
                sites.max(recruit * nursery).min(capacity + 46. * recruit)
            } else {
                145. + 206. * wet + 234. * shelter - alpine
            };
            let draw = (h >> 24) as f32;
            if c.y == -6 {
                if draw > 176. + 96. * shelter {
                    return None;
                }
            } else if earth && (warmth < 0.10 || c.y as f32 > 18. + 108. * warmth) {
                // Only low ground cover survives above the climatic tree line.
                if roll >= 3 || draw > 104. + 162. * wet + 76. * shelter {
                    return None;
                }
            } else if earth && roll < 3 && wet > -0.285 && shelter < 0.28 {
                // Flower colonies fill breaks in the tree cover.
            } else if wet < -0.20 && (!earth || warmth > 0.54) {
                let small = roll < 3;
                let mut density = match (earth, small) {
                    (true, true) => 78.,
                    (true, false) => 24.,
                    (false, true) => 107.,
                    (false, false) => 42.,
                };
                if earth {
                    density -= (-wet - 0.27).clamp(0., 0.24) * 420.;
                }
                if roll == 3 || c.y > 6 || draw > density + 47. * shelter {
                    return None;
                }
                family = if small { 86 } else { 107 };
            } else {
                // Use the non-palm quarter of broad sites at sheltered
                // meadow edges. These can share the palm height encoding.
                if roll >= 4
                    && h & 3 == 0
                    && (-4..=9).contains(&c.y)
                    && (!earth || self.weather(root, 16) < 0.59)
                    && wet < 0.32
                    && shelter < 0.06
                    && draw < 204. + 60. * shelter
                {
                    family = 86;
                } else if draw > chance && !(roll < 2 && draw < 201. + 84. * wet) {
                    return None;
                }
                if c.y < 3 && roll >= 4 && (!earth || c.y <= -4 || (h & 192) == 0) {
                    let heat = (0.5 - self.weather(root, 0))
                        + 0.76
                            * r.habitat_noise((root + IVec3::new(817, -3001, 2000)).to_array(), 15);
                    let coast = (c.y + 5) as f32 * 0.039;
                    if heat + coast < 0.035 + 0.24 * wet + 0.12 * shelter
                        && h & 3 != 0
                        && (!super::field::earth::enabled() || self.weather(root, 0) > 0.72)
                    {
                        family = 86;
                    }
                }
            }
        } else if wet < -0.18 || (h >> 24) as f32 > 168. + 300. * wet {
            return None;
        }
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
                    if c.y != -6 && roll < 3 && density > 48 * 65536 && wet > -0.15 {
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

        let kind = if !r.highlands {
            species
        } else if c.y == -6 {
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
            let temp = self.weather(c * 256, 0) - 0.0064 * (c.y + 4).max(0) as f32;
            let damp = self.weather(c * 256, 16);
            if temp < 0.17 {
                15
            } else if temp < 0.36 {
                36
            } else if damp < 0.49 {
                34
            } else if damp < 0.70 {
                35
            } else {
                12
            }
        } else if earth && roll >= 4 {
            // Match plantKind at the origin of the site. Cool or high
            // sites favor conifers, wet soils favor tall trees of either family.
            let warmth = self.weather(c * 256, 0);
            let moisture = self.weather(c * 256, 16);
            // Local cohorts share growing conditions. A second draw
            // allows young trees to recruit under a mature wet canopy.
            let soil = r.habitat_noise((c * 256 + IVec3::new(913, 777, 117)).to_array(), 11);
            let age = ((h >> 13) & 127) as f32 / 128.;
            let vigor = moisture + 0.28 * soil + 0.54 * age - 0.32;
            let summer = warmth + 0.13 * soil;
            let mature = wide
                && vigor > 0.51 - 0.14 * (5. * (moisture - 0.55)).clamp(0., 1.)
                && moisture > 0.40
                && age > 0.12;
            if summer < 0.26 + 0.0056 * c.y as f32 + 0.24 * ((h >> 14) & 3) as f32 / 3. {
                if mature {
                    // Older pine cohorts share the same planting
                    // bounds but can divide into competing leaders.
                    match h & 7 {
                        0..=2 => 48,
                        3 => 57,
                        4 => 58,
                        5 => 59,
                        _ if age < 0.55 => 58,
                        _ => 60,
                    }
                } else if vigor < 0.31 {
                    41
                } else if vigor < 0.55 {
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
            } else if summer > 0.64 && moisture + 0.15 * soil < 0.46 && age > 0.18 {
                8
            } else if mature && moisture + 0.18 * soil > 0.61 && (h & 0x60) != 0 {
                53 + 2 * usize::from(summer > 0.58) + ((h >> 22) & 1) as usize
            } else if mature {
                if h & 128 != 0 {
                    if moisture > 0.70 && summer > 0.51 {
                        50
                    } else {
                        49
                    }
                } else if summer > 0.72 && h & 4 != 0 {
                    47
                } else if vigor < 0.78 {
                    46
                } else {
                    45
                }
            } else if summer > 0.72 && vigor > 0.72 && h & 4 != 0 {
                4
            } else if age < 0.09 || vigor < 0.32 {
                7
            } else if age < 0.18 || vigor < 0.51 {
                5
            } else if vigor < 0.72 {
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
    pub(super) root: IVec3,
}
impl Site {
    /// Highlands stores native model dimensions at the end of the atlas.
    pub(super) fn height_m(&self, atlas: &[u32]) -> f64 {
        f64::from(atlas[atlas.len() - ATLAS_VARIANTS + self.kind] >> 8) / 16.
    }
    /// Identity of the fully rotated footprint, independent of location.
    pub(super) fn orientation_key(&self) -> usize {
        self.kind * 8 + ((self.h >> 16) & 7) as usize
    }
    pub(super) fn is_tree(&self) -> bool {
        matches!(self.kind,0..=8|16..=17|39..=41|45..=60)
    }
    pub(super) fn is_flower(&self) -> bool {
        matches!(self.kind, 15 | 34..=36)
    }
    pub(super) fn is_heath(&self) -> bool {
        matches!(self.kind, 42..=44)
    }
    pub(super) fn is_desert(&self) -> bool {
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
    pub(super) fn visit_occupied(&self, atlas: &[u32], mut emit: impl FnMut(IVec3)) {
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
                emit(IVec3::new(x, y0 + (i >> 4) as i32, z));
            }
        }
    }
    pub(super) fn pigment(&self, p: IVec3, atlas: &[u32]) -> Option<u32> {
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
        let bits = if pages { 3 } else { 2 };
        let cap = (1 << bits) - 1;
        for (i, &v) in data.iter().enumerate().filter(|(_, v)| empty(**v)) {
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
    for pages in atlas[..PAGES * MODELS.len()].chunks_exact(PAGES) {
        check(pages, SIDE, HEIGHT, true);
    }
    for block in atlas[PAGES * MODELS.len()..].chunks_exact(64) {
        check(block, 4, 4, false);
    }
}

#[test]
fn displaced_stands_have_unique_owners() {
    for h in 0..64 {
        assert_eq!((edge(0, h), edge(8, h)), (0, 1024));
        for i in 0..8 {
            let (lo, hi) = (edge(i, h), edge(i + 1, h));
            let base = (i >> 1) * 256;
            assert!(hi - lo >= 112);
            assert!((lo + 55).max(base) < (hi - 55).min(base + 256));
            assert!((lo..hi).all(|x| strip(x, h) == i));
        }
    }
    let recipe = super::field::Recipe {
        seed: 8,
        highlands: true,
        wild: true,
        oblique: false,
    };
    for x in -16..16 {
        for z in -16..16 {
            let rect = partition(recipe, x, z, false);
            for i in [rect[0][1], rect[0][2] - 1] {
                for j in [rect[1][1], rect[1][2] - 1] {
                    assert_eq!(
                        partition(recipe, (x >> 3) * 1024 + i, (z >> 3) * 1024 + j, true),
                        rect
                    );
                }
            }
        }
    }
}
