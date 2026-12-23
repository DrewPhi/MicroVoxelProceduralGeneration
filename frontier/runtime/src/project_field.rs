//! Constructive solid geometry at voxel centres. Bounds are evaluated with
//! the same monotone operations and operation order as the point expression.
use super::{Cell, Material};
use frontier_world::{volume::Volume, volume_summary::CellBounds, voxel_size};
use serde::Deserialize;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Field {
    union: Vec<Primitive>,
    #[serde(default)]
    subtract: Vec<Primitive>,
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Shape {
    #[default]
    Ellipsoid,
    Box,
    Diamond,
    Torus,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Primitive {
    #[serde(default)]
    shape: Shape,
    center: [f64; 3],
    radii: [f64; 3],
    // Horizontal displacement in metres per vertical metre.
    #[serde(default)]
    lean: [f64; 2],
}

impl Primitive {
    fn valid(&self) -> bool {
        self.center
            .iter()
            .chain(&self.lean)
            .all(|v| v.is_finite() && v.abs() <= 1e6)
            && self
                .radii
                .iter()
                .all(|&r| r.is_finite() && (1e-9..=1e6).contains(&r))
    }
    fn value(&self, p: [f64; 3]) -> f64 {
        let [x, y, z] = p;
        match self.shape {
            Shape::Ellipsoid => x * x + y * y + z * z,
            Shape::Box => x.max(y).max(z),
            Shape::Diamond => x + y + z,
            Shape::Torus => ((x * x + z * z).sqrt() - 2.).powi(2) + y * y,
        }
    }
    fn relative(&self, p: [f64; 3]) -> [f64; 3] {
        let h = p[1] - self.center[1];
        [
            (p[0] - self.center[0] - self.lean[0] * h) / self.radii[0],
            h / self.radii[1],
            (p[2] - self.center[2] - self.lean[1] * h) / self.radii[2],
        ]
    }
    fn inside(&self, p: [f64; 3]) -> bool {
        self.value(self.relative(p).map(f64::abs)) <= 1.
    }
    // Componentwise extrema over the sheared sample box. For a torus the
    // closest possible radius can lie between the two radial bounds.
    fn range(&self, lo: [f64; 3], hi: [f64; 3]) -> (bool, bool) {
        let a = self.relative(lo);
        let b = self.relative(hi);
        let c = self.relative([lo[0], hi[1], lo[2]]);
        let d = self.relative([hi[0], lo[1], hi[2]]);
        let mut near = [0.; 3];
        let mut far = [0.; 3];
        for i in 0..3 {
            let low = a[i].min(b[i]).min(c[i]).min(d[i]);
            let high = a[i].max(b[i]).max(c[i]).max(d[i]);
            near[i] = low.max(-high).max(0.);
            far[i] = low.abs().max(high.abs());
        }
        let (min, max) = if matches!(self.shape, Shape::Torus) {
            let r = |p: [f64; 3]| (p[0] * p[0] + p[2] * p[2]).sqrt() - 2.;
            let (u, v) = (r(near), r(far));
            (
                u.max(-v).max(0.).powi(2) + near[1] * near[1],
                u.abs().max(v.abs()).powi(2) + far[1] * far[1],
            )
        } else {
            (self.value(near), self.value(far))
        };
        (max <= 1., min <= 1.)
    }
}
impl Field {
    pub(super) fn valid(&self) -> bool {
        !self.union.is_empty()
            && self.union.len() + self.subtract.len() <= 64
            && self
                .union
                .iter()
                .chain(&self.subtract)
                .all(Primitive::valid)
    }
}

pub(super) struct Solid<'a> {
    pub field: Option<&'a Field>,
    pub size: [u32; 3],
    pub material: Material,
}
impl Solid<'_> {
    fn position(&self, p: Cell) -> [f64; 3] {
        let v = [p.x, p.y, p.z];
        std::array::from_fn(|i| (v[i] as f64 + 0.5 - self.size[i] as f64 * 0.5) * voxel_size())
    }
}
impl Volume for Solid<'_> {
    fn sample(&self, p: Cell) -> Material {
        let Some(f) = self.field else {
            return self.material;
        };
        let p = self.position(p);
        if f.union.iter().any(|e| e.inside(p)) && !f.subtract.iter().any(|e| e.inside(p)) {
            self.material
        } else {
            Material::Air
        }
    }
    fn uniform(&self, b: CellBounds) -> Option<Material> {
        let Some(f) = self.field else {
            return Some(self.material);
        };
        let lo = self.position(b.min);
        let hi = self.position(Cell {
            x: b.max.x - 1,
            y: b.max.y - 1,
            z: b.max.z - 1,
        });
        let bounds = |items: &[Primitive]| {
            let mut possible = false;
            for item in items {
                let (full, any) = item.range(lo, hi);
                if full {
                    return (true, true);
                }
                possible |= any;
            }
            (false, possible)
        };
        let (full, any) = bounds(&f.union);
        if !any {
            return Some(Material::Air);
        }
        let (hole, maybe) = bounds(&f.subtract);
        if hole {
            Some(Material::Air)
        } else if full && !maybe {
            Some(self.material)
        } else {
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn bounded_field_matches_every_native_sample() {
        for shape in ["box", "diamond", "ellipsoid", "torus"] {
            let text = serde_json::json!({"union":[{"shape":shape,"center":[0.11,-0.1,0.0],"radii":[0.22,0.39,0.27],"lean":[0.5,-0.8]}],
            "subtract":[{"center":[0.0,0.15,0.0],"radii":[0.08,0.1,1.2]}]});
            let f: Field = serde_json::from_value(text).unwrap();
            let s = Solid {
                field: Some(&f),
                size: [27, 23, 29],
                material: Material::Stone,
            };
            let b = CellBounds {
                min: Cell::default(),
                max: Cell {
                    x: 27,
                    y: 23,
                    z: 29,
                },
            };
            let mut seen = std::collections::HashSet::new();
            let mut blocks = 0;
            s.boxes(b, &mut |r, m| {
                blocks += 1;
                for x in r.min.x..r.max.x {
                    for z in r.min.z..r.max.z {
                        for y in r.min.y..r.max.y {
                            let c = Cell { x, y, z };
                            assert!(seen.insert(c));
                            assert_eq!(s.sample(c), m);
                        }
                    }
                }
            });
            assert_eq!(seen.len(), 27 * 23 * 29);
            assert!(blocks < seen.len() / 2);
        }
    }
}
