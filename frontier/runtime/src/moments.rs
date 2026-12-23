//! Fold disjoint native boxes in a binary tree with logarithmic scratch space.
use frontier_physics::Mass;
use frontier_world::{
    mechanics::density, volume::Volume, volume_summary::CellBounds, voxel_size, Cell,
};
use glam::DVec3;

/// Mass of blocking cells. The origin is the centre of the datum cell.
pub fn solid_mass(source: &impl Volume, bounds: CellBounds, datum: Cell) -> Option<Mass> {
    let mut levels = Vec::<Option<Mass>>::new();
    let delta = |a: i64, b: i64| (a as i128 - b as i128) as f64;
    let local = |p: Cell| {
        DVec3::new(
            delta(p.x, datum.x),
            delta(p.y, datum.y),
            delta(p.z, datum.z),
        )
    };
    source.boxes(bounds, &mut |b, m| {
        if !m.is_blocking() {
            return;
        }
        let (lo, hi) = (local(b.min), local(b.max));
        let mut total = Mass::block(
            density(m),
            (lo + hi - DVec3::ONE) * (voxel_size() * 0.5),
            (hi - lo) * voxel_size(),
        );
        for level in &mut levels {
            if let Some(left) = level.take() {
                total = left.join(total);
            } else {
                *level = Some(total);
                return;
            }
        }
        levels.push(Some(total));
    });
    levels.into_iter().rev().flatten().reduce(Mass::join)
}

#[cfg(test)]
mod tests {
    use super::*;
    use frontier_world::{volume::Region, Material};
    use std::sync::Arc;
    struct Seam;
    impl Volume for Seam {
        fn sample(&self, c: Cell) -> Material {
            if c.x < 0 {
                Material::Stone
            } else {
                Material::Wood
            }
        }
        fn uniform(&self, b: CellBounds) -> Option<Material> {
            (b.min.x >= 0 || b.max.x <= 0).then(|| self.sample(b.min))
        }
    }
    #[test]
    fn split_regions_recover_mass_and_inertia() {
        let bounds = CellBounds {
            min: Cell { x: -32, y: 0, z: 0 },
            max: Cell {
                x: 32,
                y: 32,
                z: 32,
            },
        };
        let mut left = Region {
            bounds,
            source: Arc::new(Seam),
        };
        let mut right = left.clone();
        assert!(Arc::ptr_eq(&left.source, &right.source));
        let get = |r: &Region<Seam>| solid_mass(r, bounds, Cell::default()).unwrap();
        let whole = get(&left);
        left.bounds.max.x = 0;
        right.bounds.min.x = 0;
        let (a, b) = (get(&left), get(&right));
        assert_eq!(whole.kg, 8. * (2650. + 600.));
        assert!(whole.center.x < 0.);
        assert!(whole.inertia.abs_diff_eq(a.join(b).inertia, 1e-8));
        assert!(whole
            .without(a)
            .unwrap()
            .inertia
            .abs_diff_eq(b.inertia, 1e-8));
    }
}
