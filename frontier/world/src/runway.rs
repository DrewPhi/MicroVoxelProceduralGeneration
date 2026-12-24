//! Immutable cut-and-fill grade sampled by canonical native columns.
use crate::voxel_size;

#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub struct DirtRunway {
    center: [i64; 2],
    top: i64,
    along_x: bool,
    pub paved: bool,
}

impl DirtRunway {
    pub const HALF_LENGTH_M: f64 = 260.;
    pub const HALF_WIDTH_M: f64 = 12.;
    const SHOULDER_M: f64 = 28.;

    pub fn new(center: [i64; 2], top: i64, along_x: bool) -> Self {
        Self {
            center,
            top,
            along_x,
            paved:false,
        }
    }

    pub fn center_m(self) -> [f64; 2] {
        self.center.map(|c| c as f64 * voxel_size())
    }

    pub fn along_x(self) -> bool {
        self.along_x
    }

    pub fn top_cells(self) -> i64 {
        self.top
    }

    pub fn height_m(self) -> f64 {
        self.top as f64 * voxel_size()
    }

    pub fn half_extents_m(self) -> [f64; 2] {
        if self.paved { return if self.along_x {[2100.,30.]}else{[30.,2100.]}; }
        if self.along_x {
            [Self::HALF_LENGTH_M, Self::HALF_WIDTH_M]
        } else {
            [Self::HALF_WIDTH_M, Self::HALF_LENGTH_M]
        }
    }

    /// Inclusive lower and exclusive upper native bounds. Highlands
    /// grades the enclosed columns and retains the 3D field outside.
    pub fn native_bounds(self) -> ([i64; 2], [i64; 2]) {
        let extent = self.half_extents_m().map(|m| (m / voxel_size()).round() as i64);
        (
            std::array::from_fn(|i| self.center[i] - extent[i]),
            std::array::from_fn(|i| self.center[i] + extent[i]),
        )
    }

    pub(crate) fn contains_column(self, x: i64, z: i64) -> bool {
        let ([x0, z0], [x1, z1]) = self.native_bounds();
        (x0..x1).contains(&x) && (z0..z1).contains(&z)
    }

    // Native sand inlays on a compacted dirt cap. Keep in sync with
    // runwayAt in trace.wgsl. A cut in either material exposes real rock.
    pub(crate) fn grade(self, c: crate::Cell) -> crate::Material {
        use crate::Material;
        if c.y >= self.top { return Material::Air; }
        if c.y < self.top - 4 { return Material::Stone; }
        let [dx, dz] = [c.x - self.center[0], c.z - self.center[1]];
        let (along, across) = if self.along_x { (dx, dz) } else { (dz, dx) };
        let a = along.max(-1 - along);
        let b = across.max(-1 - across);
        if self.paved {
            let end = 33600 - a;
            let paint = (444..452).contains(&b)
                || (b < 6 && end > 850 && end % 800 < 480)
                || ((160..700).contains(&end) && b < 384 && b % 64 < 32)
                || ((4800..5520).contains(&end) && (160..288).contains(&b))
                || ((1600..10400).contains(&end) && end % 2400 < 320 && (144..208).contains(&b));
            return if c.y == self.top-1 && paint {Material::Sand} else {Material::Stone};
        }
        if c.y == self.top - 1 && ((170..174).contains(&b)
            || (b < 3 && a % 320 < 160)
            || ((3808..4000).contains(&a) && b < 144 && b % 32 < 16))
        {
            Material::Sand
        } else {
            Material::Soil
        }
    }

    pub(super) fn weight(self, point: [f64; 2]) -> f64 {
        let center = self.center_m();
        let extent = self.half_extents_m();
        let across_x = (point[0] - center[0]).abs() - extent[0];
        let across_z = (point[1] - center[1]).abs() - extent[1];
        let t = (across_x.max(across_z) / Self::SHOULDER_M).clamp(0., 1.);
        1. - t * t * (3. - 2. * t)
    }

    pub(crate) fn intersects(self, min: [f64; 2], max: [f64; 2]) -> bool {
        let center = self.center_m();
        let extent = self.half_extents_m();
        (0..2).all(|i| {
            min[i] <= center[i] + extent[i] + Self::SHOULDER_M
                && max[i] >= center[i] - extent[i] - Self::SHOULDER_M
        })
    }

    pub(crate) fn covers(self, min: [f64; 2], max: [f64; 2]) -> bool {
        let center = self.center_m();
        let extent = self.half_extents_m();
        (0..2).all(|i| min[i] >= center[i] - extent[i] && max[i] <= center[i] + extent[i])
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        affine_bounds, raycast_solid, Cell, FbmParams, FbmRecipe, FbmTerrain, Material, World,
    };

    #[test]
    fn dirt_runway_flattens_canonical_columns_and_preserves_the_surroundings() {
        for recipe in [FbmRecipe::SeededWorld, FbmRecipe::Alpine] {
            let base = FbmTerrain::new(
                7,
                FbmParams {
                    recipe,
                    ..Default::default()
                },
            )
            .unwrap();
            let center = Cell::from_meters([-123.25, 0., 881.5]);
            let top = base.column_cells(center.x, center.z).ground_top;
            let runway = DirtRunway::new([center.x, center.z], top, true);
            let world =
                World::from_fbm_terrain(base.clone().with_dirt_runway(runway)).with_vegetation();
            let [x, z] = runway.center_m();
            for along in [-259., -130., 0., 130., 259.] {
                for side in [-11., 0., 11.] {
                    let position = [x + along, runway.height_m() + 4., z + side];
                    let c = Cell::from_meters(position);
                    let column = world.column(c.x, c.z);
                    assert_eq!(column.height_cells(), top);
                    assert_eq!(column.ground_height_cells(), top);
                    let hit = raycast_solid(&world, position, [0., -1., 0.], 5.).unwrap();
                    assert_eq!(hit.material, Material::Soil);
                    assert!((hit.distance - 4.).abs() < 1e-9);
                }
            }
            let outside = Cell::from_meters([x, 0., z + 65.]);
            assert_eq!(
                world.column(outside.x, outside.z).height_m(),
                base.height_m(x, z + 65.)
            );
            let h = affine_bounds::bound_native_height(
                world.fbm_terrain().unwrap(),
                affine_bounds::ColumnBox {
                    min: [center.x - 8, center.z - 8],
                    size_cells: [16, 16],
                },
                affine_bounds::BoundBudget::default(),
            )
            .unwrap();
            assert_eq!(h.center_height_m, runway.height_m());
            assert_eq!(h.remainder_m, 0.);
        }
    }
}
