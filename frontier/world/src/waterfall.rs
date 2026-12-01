//! Open spillway between the upstream and downstream water reservoirs.
use super::{FbmTerrain, WaterfallReach};
use crate::{native_lattice::PITCH_CELLS, voxel_size};
use std::cell::RefCell;

const CACHE_TILE: i64 = 1024;
const PADDING_M: f64 = 12.;
const AXIS_SCALE: f64 = 256.;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WaterfallMask {
    pub origin: [i64; 2],
    pub axis: [i32; 2],
    pub along: [i32; 2],
    pub radius: i32,
    pub heads: [i32; 2],
    pub min: [i64; 2],
    pub max: [i64; 2],
}

impl WaterfallMask {
    fn new(reach: WaterfallReach) -> Self {
        let edge = voxel_size();
        let a = [reach.upstream[0], reach.upstream[2]];
        let b = [reach.downstream[0], reach.downstream[2]];
        let v = [b[0] - a[0], b[1] - a[1]];
        let length = v[0].hypot(v[1]);
        let offset = (PADDING_M / edge * AXIS_SCALE).ceil() as i32;
        let margin = reach.half_width + 2. * PADDING_M + edge * PITCH_CELLS as f64;
        Self {
            origin: a.map(|x| (x / edge).floor() as i64),
            axis: v.map(|x| (x / length * AXIS_SCALE).round() as i32),
            along: [-offset, (length / edge * AXIS_SCALE).ceil() as i32 + offset],
            radius: ((reach.half_width + PADDING_M) / edge * AXIS_SCALE).ceil() as i32,
            heads: [
                ((reach.downstream[1] + 0.35) / edge).ceil() as i32,
                ((reach.upstream[1] - 0.16) / edge).floor() as i32,
            ],
            min: std::array::from_fn(|i| ((a[i].min(b[i]) - margin) / edge).floor() as i64),
            max: std::array::from_fn(|i| ((a[i].max(b[i]) + margin) / edge).ceil() as i64),
        }
    }

    pub fn cuts_at(&self, cell: [i64; 2], head: i64) -> bool {
        if head <= i64::from(self.heads[0])
            || head >= i64::from(self.heads[1])
            || (0..2).any(|i| cell[i] < self.min[i] || cell[i] >= self.max[i])
        {
            return false;
        }
        let [x, z] = std::array::from_fn(|i| cell[i] - self.origin[i]);
        let [u, v] = self.axis.map(i64::from);
        let along = x * u + z * v;
        (i64::from(self.along[0])..i64::from(self.along[1])).contains(&along)
            && (x * v - z * u).abs() < i64::from(self.radius)
    }
}

impl FbmTerrain {
    pub fn waterfall_masks(&self, min: [i64; 2], max: [i64; 2]) -> Vec<WaterfallMask> {
        if !self.physical_waterfalls() {
            return Vec::new();
        }
        let edge = voxel_size();
        let lo = min.map(|c| c as f64 * edge - 3. * PADDING_M);
        let hi = max.map(|c| c as f64 * edge + 3. * PADDING_M);
        let pitch = 4. * 2400. * self.params().horizontal_scale / 1800.;
        let begin = lo.map(|x| (x / pitch).floor() as i64);
        let end = hi.map(|x| (x / pitch).floor() as i64);
        let mut masks = Vec::new();
        for z in begin[1]..=end[1] {
            for x in begin[0]..=end[0] {
                let tile = [x, z];
                let a = std::array::from_fn(|i| lo[i].max(tile[i] as f64 * pitch));
                let b = std::array::from_fn(|i| hi[i].min((tile[i] as f64 + 1.) * pitch - 1e-6));
                for r in self.waterfall_reaches(a, b) {
                    let m = WaterfallMask::new(r);
                    if (0..2).all(|i| min[i] < m.max[i] && max[i] > m.min[i]) && !masks.contains(&m)
                    {
                        masks.push(m);
                    }
                }
            }
        }
        masks.sort_unstable_by_key(|m| (m.origin, m.heads));
        masks
    }

    pub fn waterfall_open_at(&self, cell: [i64; 2], head: i64) -> bool {
        if head <= 0 || !self.physical_waterfalls() {
            return false;
        }
        let root = cell.map(|v| v.div_euclid(CACHE_TILE));
        CACHE.with(|cache| {
            let mut cache = cache.borrow_mut();
            let slot = &mut cache[((root[0] ^ root[1] * 11) & 63) as usize];
            let key = (self.lattice_identity(), root);
            if slot.key != key {
                slot.key = key;
                let lo = root.map(|v| v * CACHE_TILE);
                slot.masks = self.waterfall_masks(lo, lo.map(|v| v + CACHE_TILE));
            }
            slot.masks.iter().any(|m| m.cuts_at(cell, head))
        })
    }
}

#[derive(Default)]
struct Entry {
    key: (u64, [i64; 2]),
    masks: Vec<WaterfallMask>,
}

thread_local! {
    static CACHE: RefCell<[Entry; 64]> = RefCell::new(std::array::from_fn(|_| Entry::default()));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{FbmParams, FbmRecipe};

    #[test]
    fn opening_the_spillway_preserves_its_bed_and_reservoirs() {
        let raw = FbmTerrain::new(
            19,
            FbmParams {
                recipe: FbmRecipe::Eroded,
                ..Default::default()
            },
        )
        .unwrap()
        .with_native_detail();
        let terrain = raw.clone().with_physical_waterfalls();
        let [x, z] = [29662, 58428];
        let base = raw.column_cells(x, z);
        assert!(base.visible_top > base.ground_top);
        assert!(terrain.waterfall_open_at([x, z], base.visible_top));
        let open = terrain.column_cells(x, z);
        assert_eq!(open.ground_top, base.ground_top);
        assert_eq!(open.visible_top, open.ground_top);
        let before = crate::World::from_fbm_terrain(raw.clone());
        let after = crate::World::from_fbm_terrain(terrain.clone());
        let alcove = [1851.59375, 149.09375, 3651.34375];
        assert_eq!(
            after.material(crate::Cell::from_meters(alcove)),
            crate::Material::Air
        );
        for direction in [[0., 1., 0.], [0., -1., 0.]] {
            assert_eq!(
                crate::raycast_solid(&before, alcove, direction, 4.),
                crate::raycast_solid(&after, alcove, direction, 4.)
            );
        }

        let reach = raw.waterfall_reaches([1820., 3620.], [1880., 3690.])[0];
        let a = [reach.upstream[0], reach.upstream[2]];
        let b = [reach.downstream[0], reach.downstream[2]];
        let axis = [b[0] - a[0], b[1] - a[1]];
        let len = axis[0].hypot(axis[1]);
        for (point, dir) in [(a, -1.), (b, 1.)] {
            let point = std::array::from_fn(|i| point[i] + 14. * dir * axis[i] / len);
            let [x, z] = point.map(|p: f64| (p / voxel_size()).floor() as i64);
            let old = raw.column_cells(x, z);
            let new = terrain.column_cells(x, z);
            assert_eq!(
                (new.ground_top, new.visible_top),
                (old.ground_top, old.visible_top)
            );
            assert!(
                new.visible_top > new.ground_top,
                "endpoint reservoir at {point:?}"
            );
        }
    }
}
