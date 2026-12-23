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
pub fn models() -> Vec<u32> {
    let variants = [
        living_flora::CONIFER,
        living_flora::CONIFER + 1,
        living_flora::ASPEN + 1,
        living_flora::ALDER + 1,
    ];
    let mut atlas = vec![0; PAGES * variants.len()];
    for (id, variant) in variants.into_iter().enumerate() {
        let model = model_for(&PlantRecord {
            species: Species::Rowan,
            seed: 8586 + u64::from(variant),
            variant,
            rotation: 0,
            root: Cell { x: 0, y: 0, z: 0 },
        });
        let mut frontier = std::collections::VecDeque::new();
        let index = |x, y, z| id * PAGES + x + SIDE * (z + SIDE * y);
        for voxel in &model.voxels {
            let Cell { x, y, z } = voxel.cell;
            let [x, y, z] = [x + 40, y, z + 40].map(|v| v as usize);
            assert!(x < 80 && y < 224 && z < 80, "model exceeds atlas");
            let page = index(x / 4, y / 4, z / 4);
            if atlas[page] == 0 {
                atlas[page] = atlas.len() as u32;
                atlas.resize(atlas.len() + 64, 0);
                frontier.push_back((x / 4, y / 4, z / 4, 0u32));
            }
            let [r, g, b] = voxel.color.map(|v| (v.clamp(0., 1.) * 255.).round() as u32);
            let cell = atlas[page] as usize + x % 4 + 4 * (z % 4 + 4 * (y % 4));
            atlas[cell] = (r | (g << 8) | (b << 16)).max(1);
        }
        while let Some((x, y, z, d)) = frontier.pop_front() {
            for j in y.saturating_sub(1)..=(y + 1).min(HEIGHT - 1) {
                for k in z.saturating_sub(1)..=(z + 1).min(SIDE - 1) {
                    for i in x.saturating_sub(1)..=(x + 1).min(SIDE - 1) {
                        let page = index(i, j, k);
                        if atlas[page] == 0 {
                            atlas[page] = d + 1;
                            frontier.push_back((i, j, k, d + 1));
                        }
                    }
                }
            }
        }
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
    pub fn site(&self, key: IVec3) -> Option<Site> {
        let r = self.recipe;
        let c = IVec3::new(key.x >> 1, key.y, key.z >> 1);
        if !(-5..15).contains(&c.y) {
            return None;
        }
        let k = (key.x & 1) + 2 * (key.z & 1);
        let h = r.site_hash(c.to_array(), 19 + k as u32);
        let base = c * 256;
        let root = base
            + IVec3::new(
                41 + (h % 46) as i32 + 128 * (k & 1),
                0,
                41 + ((h >> 7) % 46) as i32 + 128 * (k >> 1),
            );
        let lower = r.partial(root.to_array(), 8);
        let upper = r.partial((root + IVec3::Y * 256).to_array(), 8);
        if lower <= 3776 || upper > -3776 {
            return None;
        }
        let [a, b, d, e] = [0, 1, 2, 3]
            .map(|i| r.partial((base + IVec3::new(i & 1, 0, i >> 1) * 256).to_array(), 8) / 256);
        if 128 * ((b + e - a - d).abs() + (d + e - a - b).abs()) > lower - upper {
            return None;
        }
        let wet = 0.98 * (self.moisture(root) - 0.5)
            + 0.83 * r.habitat_noise((root + IVec3::new(6713, 821, 3209)).to_array(), 14)
            + 0.23 * r.habitat_noise(root.to_array(), 12);
        if wet < -0.18 || (h >> 24) as f32 > 168. + 300. * wet {
            return None;
        }
        if (1..=6).any(|i| r.partial((root + IVec3::Y * (512 * i)).to_array(), 10) > 0) {
            return None;
        }
        Some(Site { h, root })
    }
}
pub struct Site {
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
        let kind = (h >> 14) as usize & if p.y >= 2048 { 1 } else { 3 };
        let page = atlas[kind * PAGES + x / 4 + SIDE * (z / 4 + SIDE * (y / 4))] as usize;
        page >= 64 && atlas[page + x % 4 + 4 * (z % 4 + 4 * (y % 4))] != 0
    }
}

#[test]
fn atlas_preserves_native_occupancy() {
    let atlas = models();
    let audit_site = |h| Site {
        h,
        root: IVec3::ZERO,
    };
    for (k, variant) in [
        living_flora::CONIFER,
        living_flora::CONIFER + 1,
        living_flora::ASPEN + 1,
        living_flora::ALDER + 1,
    ]
    .into_iter()
    .enumerate()
    {
        let model = model_for(&PlantRecord {
            species: Species::Rowan,
            seed: 8586 + u64::from(variant),
            variant,
            rotation: 0,
            root: Cell { x: 0, y: 0, z: 0 },
        });
        let site = audit_site((k as u32) << 14);
        for v in &model.voxels {
            assert!(site.occupied(
                IVec3::new(v.cell.x as i32, v.cell.y as i32, v.cell.z as i32),
                &atlas
            ));
        }
        assert!(!site.occupied(IVec3::new(39, 223, 39), &atlas));
    }
}
