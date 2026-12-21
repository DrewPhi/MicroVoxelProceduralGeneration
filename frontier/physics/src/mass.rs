//! Compact local-frame mass properties. All geometry inputs are cell centres
//! in metres. Uniform runs are cuboids, regardless of their storage format.
use crate::{cuboid, parallel_axis};
use glam::{DMat3, DVec3};

#[derive(Clone, Copy, Debug)]
pub struct Mass {
    pub kg: f64,
    pub center: DVec3,
    pub inertia: DMat3,
}

impl Mass {
    pub fn point(kg: f64, center: DVec3) -> Self {
        Self {
            kg,
            center,
            inertia: DMat3::ZERO,
        }
    }

    pub fn block(density: f64, center: DVec3, size: DVec3) -> Self {
        let kg = density * size.element_product();
        Self {
            kg,
            center,
            inertia: DMat3::from_diagonal(cuboid(size)) * kg,
        }
    }

    /// Combine tensors about the new centre without subtracting large
    /// nearly equal moments about a remote world origin.
    pub fn join(self, other: Self) -> Self {
        if other.kg == 0. {
            return self;
        }
        if self.kg == 0. {
            return other;
        }
        let kg = self.kg + other.kg;
        let r = other.center - self.center;
        let fraction = other.kg / kg;
        Self {
            kg,
            center: self.center + r * fraction,
            inertia: self.inertia + other.inertia + parallel_axis(r) * (self.kg * fraction),
        }
    }

    /// Remove a known subset. Reject an empty remainder, or a non-physical
    /// tensor from incoherent authoring. The caller must rebuild in that case.
    pub fn without(self, other: Self) -> Option<Self> {
        let kg = self.kg - other.kg;
        if !(kg > 0. && other.kg >= 0.) {
            return None;
        }
        let r = other.center - self.center;
        let center = self.center - r * (other.kg / kg);
        let inertia = self.inertia - other.inertia - parallel_axis(r) * (self.kg * other.kg / kg);
        let minor = inertia.x_axis.x * inertia.y_axis.y - inertia.x_axis.y * inertia.y_axis.x;
        (center.is_finite()
            && inertia.is_finite()
            && inertia.x_axis.x > 0.
            && minor > 0.
            && inertia.determinant() > 0.)
            .then_some(Self {
                kg,
                center,
                inertia,
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn off_axis_load_and_removal() {
        let hull = Mass::block(355., DVec3::new(1., 2., 3.), DVec3::new(2., 0.2, 4.));
        let load = Mass::point(85., DVec3::new(-1., 3., 4.));
        let loaded = hull.join(load);
        assert!(loaded.center.x < hull.center.x);
        assert!(loaded.inertia.y_axis.x.abs() > 1.);
        let empty = loaded.without(load).unwrap();
        assert!(empty.center.abs_diff_eq(hull.center, 1e-10));
        assert!(empty.inertia.abs_diff_eq(hull.inertia, 1e-10));
        assert!(hull.without(loaded).is_none());
    }

    #[test]
    fn native_runs_match_cells_including_negative_positions() {
        for edge in [0.0625, 0.125, 0.03] {
            for length in [1, 3, 254, 2048] {
                let start = DVec3::new(-50., -20., 7.);
                let cell = |i| {
                    Mass::block(
                        2650.,
                        start + DVec3::Y * (edge * i as f64),
                        DVec3::splat(edge),
                    )
                };
                let sum = (0..length).map(cell).reduce(Mass::join).unwrap();
                let run = Mass::block(
                    2650.,
                    start + DVec3::Y * (edge * (length - 1) as f64 * 0.5),
                    DVec3::new(1., length as f64, 1.) * edge,
                );
                assert!((run.kg - sum.kg).abs() < run.kg * 1e-10);
                assert!(run.center.abs_diff_eq(sum.center, 1e-10));
                assert!(run
                    .inertia
                    .abs_diff_eq(sum.inertia, run.inertia.x_axis.x * 1e-9));
            }
        }
    }
}
