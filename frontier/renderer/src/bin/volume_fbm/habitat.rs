//! Native plant voxels and regional climate shared with the game.
//! Sites and exposure come from the volumetric field, never a height map.
use frontier_world::{
    vegetation::{living_flora, model_for, PlantRecord, Species},
    Cell, FbmParams, FbmRecipe, FbmTerrain,
};
use glam::IVec3;

pub fn climate(origin: IVec3, out: &mut Vec<u32>, seed: u32) {
    let weather = FbmTerrain::new(
        seed.into(),
        FbmParams {
            recipe: FbmRecipe::Eroded,
            ..Default::default()
        },
    )
    .unwrap();
    // A global 512 m climate lattice with a halo for bilinear interpolation.
    for z in 0..30 {
        for x in 0..30 {
            let [_, warmth, moisture] = weather.sample_climate_surface(
                f64::from((origin.x >> 3) + x) * 512.,
                f64::from((origin.z >> 3) + z) * 512.,
            );
            let encode = |v: f64| (v.clamp(0., 1.) * 65535.).round() as u32;
            out.push(encode(warmth) | (encode(moisture) << 16));
        }
    }
}

// A two-level map keeps the original coordinates and per-voxel pigments.
// Empty 4^3 pages store a Chebyshev distance to occupied pages.
const SIDE: usize = 20;
const HEIGHT: usize = 56;
const PAGES: usize = SIDE * SIDE * HEIGHT;
const MODELS: [u8; 12] = [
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
];
const HEIGHTS: [i64; 12] = [205, 219, 209, 187, 194, 158, 156, 119, 114, 75, 33, 21];
// Short downward sprays grow from actual leaf voxels on the engine's
// spruce branches. Walk one axis at a time to keep six-connected twigs.
// Original cells win collisions, including every trunk and branch cell.
fn sprays(
    model: &frontier_world::vegetation::PlantModel,
    id: usize,
) -> Vec<frontier_world::vegetation::PlantVoxel> {
    use frontier_world::Material;
    let mut out = Vec::new();
    if !matches!(id, 0 | 1 | 4 | 6 | 8 | 9) {
        return out;
    }
    let height = HEIGHTS[id];
    let bound = if id == 9 { 17 } else { 39 };
    for v in &model.voxels {
        let Cell { x, y, z } = v.cell;
        if v.material != Material::Leaf || y < 12 || x * x + z * z < 12 {
            continue;
        }
        let mut hash = (x as u32).wrapping_mul(0x9e3779b9)
            ^ (y as u32).wrapping_mul(0x85ebca6b)
            ^ (z as u32).wrapping_mul(0xc2b2ae35);
        hash = (hash ^ (hash >> 16)).wrapping_mul(0x7feb352d);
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
            out.push(needle);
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
                out.push(needle);
            }
        }
    }
    out
}

pub fn models(highlands: bool) -> Vec<u32> {
    let variants = &MODELS[..if highlands { MODELS.len() } else { 4 }];
    let mut atlas = vec![0; PAGES * variants.len()];
    let mut bounds = Vec::with_capacity(variants.len());
    for (id, variant) in variants.iter().copied().enumerate() {
        let model = model_for(&PlantRecord {
            species: Species::Rowan,
            seed: 8586 + u64::from(variant),
            variant,
            rotation: 0,
            root: Cell { x: 0, y: 0, z: 0 },
        });

        assert_eq!(model.max.y, HEIGHTS[id]);
        let needles = if highlands {
            sprays(&model, id)
        } else {
            vec![]
        };
        let cells = needles.iter().chain(&model.voxels);
        // Keep two material flags with each original pigment. A leaf
        // can collect snow only where the vertical column is exposed.
        let mut top = [-1i64; 80 * 80];
        if highlands {
            for v in cells.clone() {
                let Cell { x, y, z } = v.cell;
                let column = (x + 40 + 80 * (z + 40)) as usize;
                top[column] = top[column].max(y);
            }
        }
        // Pack dimensions from the actual voxels, including sprays.
        // Rotation and reflection keep this horizontal radius valid.
        let radius = cells
            .clone()
            .map(|v| v.cell.x.abs().max(v.cell.z.abs()))
            .max()
            .unwrap();
        let limit = if matches!(id, 9 | 11) { 17 } else { 40 };
        assert!(radius <= limit);
        bounds.push((radius as u32) | ((HEIGHTS[id] as u32) << 8));
        let index = |x, y, z| id * PAGES + x + SIDE * (z + SIDE * y);
        for voxel in cells {
            let Cell { x, y, z } = voxel.cell;
            let [x, y, z] = [x + 40, y, z + 40].map(|v| v as usize);
            assert!(x < 80 && y < 224 && z < 80, "model exceeds atlas");
            let page = index(x / 4, y / 4, z / 4);
            if atlas[page] == 0 {
                atlas[page] = atlas.len() as u32;
                atlas.resize(atlas.len() + 64, 0);
            }
            let [r, g, b] = voxel.color.map(|v| (v.clamp(0., 1.) * 255.).round() as u32);
            let cell = atlas[page] as usize + x % 4 + 4 * (z % 4 + 4 * (y % 4));
            let mut pigment = (r | (g << 8) | (b << 16)).max(1);
            if highlands {
                if voxel.material == frontier_world::Material::Leaf {
                    pigment |= 1 << 24;
                }
                if top[x + 80 * z] - y as i64 <= 2 {
                    pigment |= 1 << 25;
                }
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
        atlas.extend(bounds);
    }
    atlas
}

// Independent CPU site evaluation used only by the one-cell DDA audit.
use super::field::Recipe;
pub struct Audit<'a> {
    pub atlas: &'a [u32],
    pub climate: &'a [u32],
    pub origin: IVec3,
    pub recipe: Recipe,
}
impl Audit<'_> {
    fn moisture(&self, p: IVec3) -> f32 {
        if !self.recipe.wild {
            return 0.5;
        }
        let c = (p >> 13u32) - (self.origin >> 3u32);
        let i = (c.x + 30 * c.z) as usize;
        let f = |n: usize| (self.climate[n] >> 16) as f32 / 65535.;
        let x = (p.x & 8191) as f32 / 8192.;
        let z = (p.z & 8191) as f32 / 8192.;
        (f(i) * (1. - x) + f(i + 1) * x) * (1. - z) + (f(i + 30) * (1. - x) + f(i + 31) * x) * z
    }
    pub fn site(&self, key: IVec3, sampler: &mut super::field::Sampler) -> Option<Site> {
        let r = self.recipe;
        let c = IVec3::new(key.x >> 1, key.y, key.z >> 1);
        if !(-5..15).contains(&c.y) {
            return None;
        }
        let k = (key.x & 1) + 2 * (key.z & 1);
        // Consecutive vertical sites share the root column. Their
        // solid-bottom and empty-top tests are mutually exclusive.
        let column = if r.highlands { c.with_y(0) } else { c };
        let h = r.site_hash(column.to_array(), 19 + k as u32);
        let base = c * 256;
        let (pad, width) = if r.highlands && ((h >> 8) & 15) < 3 {
            (18, 92)
        } else {
            (41, 46)
        };
        let root = base
            + IVec3::new(
                pad + (h % width) as i32 + 128 * (k & 1),
                0,
                pad + ((h >> 7) % width) as i32 + 128 * (k >> 1),
            );
        let lower = sampler.partial(root.to_array(), 8);
        let upper = sampler.partial((root + IVec3::Y * 256).to_array(), 8);
        if lower <= 3776 || upper > -3776 {
            return None;
        }
        let [a, b, d, e] = [0, 1, 2, 3].map(|i| {
            sampler.partial((base + IVec3::new(i & 1, 0, i >> 1) * 256).to_array(), 8) / 256
        });
        if 128 * ((b + e - a - d).abs() + (d + e - a - b).abs()) > lower - upper {
            return None;
        }
        let wet = 0.98 * (self.moisture(root) - 0.5)
            + 0.83 * r.habitat_noise((root + IVec3::new(6713, 821, 3209)).to_array(), 14)
            + 0.23 * r.habitat_noise(root.to_array(), 12);
        if r.highlands {
            let area = r.habitat_noise((root + IVec3::new(711, 1179, 5513)).to_array(), 11);
            let grove = r.habitat_noise((root + IVec3::new(853, 198, 738)).to_array(), 9);
            let shelter = area + 0.65 * grove;
            let alpine = (c.y - 9).max(0) as f32 * 36.;
            let chance = 145. + 206. * wet + 234. * shelter - alpine;
            if wet < -0.20 || (h >> 24) as f32 > chance {
                return None;
            }
        } else if wet < -0.18 || (h >> 24) as f32 > 168. + 300. * wet {
            return None;
        }
        if (1..=6).any(|i| sampler.probe((root + IVec3::Y * (512 * i)).to_array()) > 0) {
            return None;
        }
        if r.highlands
            && (4..=14).any(|i| {
                let v = root + IVec3::Y * (1024 * i);
                v.y < 24576 && sampler.probe(v.to_array()) > 0
            })
        {
            return None;
        }
        let mut lift = 0;
        if r.highlands {
            let mut low = 1;
            let mut high = 16;
            for _ in 0..4 {
                let code = (low + high) / 2;
                if code == low {
                    break;
                }
                let y = 16 * (code - 1) + ((h >> 20) & 15) as i32 - 7;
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
        let roll = (h >> 8) & 15;
        let kind = if !r.highlands {
            species
        } else {
            match roll {
                0..=1 => 11,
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
                _ => species,
            }
        };
        debug_assert!(HEIGHTS[kind] + i64::from(lift) <= 512);
        Some(Site {
            h,
            root: root + IVec3::Y * lift,
            kind,
        })
    }
}
pub struct Site {
    kind: usize,
    h: u32,
    root: IVec3,
}
impl Site {
    pub fn occupied(&self, p: IVec3, atlas: &[u32]) -> bool {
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
        let [x, y, z] = [x + 40, y, z + 40].map(|v| v as usize);
        if x >= 80 || z >= 80 || y >= 224 {
            return false;
        }
        let kind = self.kind;
        let page = atlas[kind * PAGES + x / 4 + SIDE * (z / 4 + SIDE * (y / 4))] as usize;
        page >> 31 != 0
            && atlas[(page & 0x7fffffff) + x % 4 + 4 * (z % 4 + 4 * (y % 4))] < (1 << 31)
    }
}

#[test]
fn atlas_preserves_native_occupancy() {
    let atlas = models(true);
    for (k, variant) in MODELS.into_iter().enumerate() {
        let model = model_for(&PlantRecord {
            species: Species::Rowan,
            seed: 8586 + u64::from(variant),
            variant,
            rotation: 0,
            root: Cell { x: 0, y: 0, z: 0 },
        });
        let site = Site {
            kind: k,
            h: 0,
            root: IVec3::ZERO,
        };
        for v in &model.voxels {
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
