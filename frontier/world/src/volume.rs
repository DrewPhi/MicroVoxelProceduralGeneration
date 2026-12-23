//! Exact, half-open native volumes. A uniform answer is a proof about every
//! sample in the region. Unknowns descend to the source's point query.
use crate::{volume_summary::CellBounds, Cell, Material, World};

pub trait Volume {
    fn sample(&self, cell: Cell) -> Material;
    fn uniform(&self, _region: CellBounds) -> Option<Material> {
        None
    }

    /// Visit disjoint constant boxes, in stable order and without resampling
    /// interiors. Bounds belong to the caller, never to the camera.
    fn boxes(&self, region: CellBounds, visit: &mut dyn FnMut(CellBounds, Material)) {
        let CellBounds { min: a, max: b } = region;
        if a.x >= b.x || a.y >= b.y || a.z >= b.z {
            return;
        }
        let (dx, dy, dz) = (a.x.abs_diff(b.x), a.y.abs_diff(b.y), a.z.abs_diff(b.z));
        if dx.max(dy).max(dz) == 1 {
            return visit(region, self.sample(a));
        }
        if let Some(mat) = self.uniform(region) {
            return visit(region, mat);
        }
        let mut left = region;
        let mut right = region;
        if dx >= dy && dx >= dz {
            left.max.x = a.x + (a.x.abs_diff(b.x) / 2) as i64;
            right.min.x = left.max.x;
        } else if dy >= dz {
            left.max.y = a.y + (a.y.abs_diff(b.y) / 2) as i64;
            right.min.y = left.max.y;
        } else {
            left.max.z = a.z + (a.z.abs_diff(b.z) / 2) as i64;
            right.min.z = left.max.z;
        }
        self.boxes(left, visit);
        self.boxes(right, visit);
    }

    fn intervals(
        &self,
        x: i64,
        z: i64,
        y: std::ops::Range<i64>,
        visit: &mut dyn FnMut(std::ops::Range<i64>, Material),
    ) {
        if y.is_empty() {
            return;
        }
        if x == i64::MAX || z == i64::MAX {
            for h in y {
                visit(h..h + 1, self.sample(Cell { x, y: h, z }));
            }
            return;
        }
        let bounds = CellBounds {
            min: Cell { x, y: y.start, z },
            max: Cell {
                x: x + 1,
                y: y.end,
                z: z + 1,
            },
        };
        let mut run = None;
        self.boxes(bounds, &mut |b, m| {
            if let Some((start, material)) = run {
                if material == m {
                    return;
                }
                visit(start..b.min.y, material);
            }
            run = Some((b.min.y, m));
        });
        if let Some((start, material)) = run {
            visit(start..y.end, material);
        }
    }
}

impl Volume for World {
    fn sample(&self, cell: Cell) -> Material {
        self.material(cell)
    }
}

/// A moved or clipped region shares its immutable source. Coordinates here
/// are body-local, so moving a body never resamples its immutable contents.
pub struct Region<V: ?Sized> {
    pub bounds: CellBounds,
    pub source: std::sync::Arc<V>,
}
impl<V: ?Sized> Clone for Region<V> {
    fn clone(&self) -> Self {
        Self {
            bounds: self.bounds,
            source: self.source.clone(),
        }
    }
}
impl<V: Volume + ?Sized> Volume for Region<V> {
    fn sample(&self, c: Cell) -> Material {
        if self.bounds.contains(c) {
            self.source.sample(c)
        } else {
            Material::Air
        }
    }
    fn uniform(&self, b: CellBounds) -> Option<Material> {
        let r = self.bounds;
        if b.max.x <= r.min.x
            || b.min.x >= r.max.x
            || b.max.y <= r.min.y
            || b.min.y >= r.max.y
            || b.max.z <= r.min.z
            || b.min.z >= r.max.z
        {
            return Some(Material::Air);
        }
        if r.contains(b.min) && b.max.x <= r.max.x && b.max.y <= r.max.y && b.max.z <= r.max.z {
            self.source.uniform(b)
        } else {
            None
        }
    }
}
