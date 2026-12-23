//! Exact, half-open native volumes. A uniform answer is a proof about every
//! sample in the region. Unknowns descend to the source's point query.
use crate::{volume_summary::CellBounds, Cell, Material, World};

pub trait Volume {
    fn sample(&self, cell: Cell) -> Material;
    fn uniform(&self, _region: CellBounds) -> Option<Material> {
        None
    }

    /// Sparse bodies can skip empty interiors and stream spans or bricks
    /// directly. As with boxes(), each blocking cell must occur exactly once.
    fn solids(&self, region: CellBounds, visit: &mut dyn FnMut(CellBounds, Material)) {
        self.boxes(region, &mut |b, material| {
            if material.is_blocking() {
                visit(b, material);
            }
        });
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

    fn uniform(&self, b: CellBounds) -> Option<Material> {
        let (lo, hi) = (b.min, b.max);
        if (!self.is_highlands() && !self.is_empty_source())
            || lo.x >= hi.x
            || lo.y >= hi.y
            || lo.z >= hi.z
            || self.topology_base.is_some()
            || !self.rock_formations.is_empty()
            || self.edits.may_intersect(lo, hi)
            || self.fluid.range(lo..hi).next().is_some()
        {
            return None;
        }
        if self.is_empty_source() {
            return Some(Material::Air);
        }
        if let Some(strip) = self.fbm_terrain()?.dirt_runway() {
            let ([x0, z0], [x1, z1]) = strip.native_bounds();
            if lo.x < x1 && lo.z < z1 && hi.x > x0 && hi.z > z0 {
                return None;
            }
        }
        // Small unresolved boxes are cheaper to query directly.
        let count =
            lo.x.abs_diff(hi.x)
                .saturating_mul(lo.y.abs_diff(hi.y))
                .saturating_mul(lo.z.abs_diff(hi.z));
        if count < 32 {
            return None;
        }
        let material = crate::highlands::uniform(self.seed, b)?;
        if material != Material::Stone
            && (self.vegetation_enabled()
                || self.module_flora_enabled()
                || self
                    .highlands_flora
                    .as_ref()
                    .is_some_and(|f| f.may_intersect(b)))
        {
            return None;
        }
        Some(material)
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

/// A bounded replacement in world coordinates. Air in the patch carves
/// through the base. Outside the patch, retain the base acceleration.
pub struct Overlay<'a> {
    pub base: &'a dyn Volume,
    pub patch: &'a dyn Volume,
    pub bounds: CellBounds,
}
impl Volume for Overlay<'_> {
    fn sample(&self, c: Cell) -> Material {
        if self.bounds.contains(c) {
            self.patch.sample(c)
        } else {
            self.base.sample(c)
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
            return self.base.uniform(b);
        }
        if r.contains(b.min) && b.max.x <= r.max.x && b.max.y <= r.max.y && b.max.z <= r.max.z {
            return self.patch.uniform(b);
        }
        let m = self.base.uniform(b)?;
        (self.patch.uniform(b) == Some(m)).then_some(m)
    }
}

#[test]
fn overlay_carves_only_the_half_open_interval() {
    struct Fill(Material);
    impl Volume for Fill {
        fn sample(&self, _: Cell) -> Material {
            self.0
        }
        fn uniform(&self, _: CellBounds) -> Option<Material> {
            Some(self.0)
        }
    }
    let point = |y| Cell { x: -1, y, z: 0 };
    let v = Overlay {
        base: &Fill(Material::Stone),
        patch: &Fill(Material::Air),
        bounds: CellBounds {
            min: point(-2),
            max: Cell { x: 0, y: 4, z: 1 },
        },
    };
    let mut runs = Vec::new();
    v.intervals(-1, 0, -5..6, &mut |r, m| runs.push((r, m)));
    assert_eq!(
        runs,
        [
            (-5..-2, Material::Stone),
            (-2..4, Material::Air),
            (4..6, Material::Stone)
        ]
    );
    assert_eq!(v.sample(Cell { x: 0, ..point(1) }), Material::Stone);
}

#[test]
fn support_and_solid_cache_keys_track_independent_changes() {
    let base = World::empty(5);
    let cell = Cell::default();
    let anchored = base.clone().with_anchors([cell]).unwrap();
    assert!(!anchored.shares_source_lineage(&base));
    assert!(!anchored.matches_edit_source(&base.edit_cursor()));
    let mut edited = anchored.clone();
    let id = anchored.solid_snapshot();
    edited.set_fluid_occupancy([(cell, true)]);
    assert!(edited.matches_solid_snapshot(&id));
    edited.set(cell, Material::Stone);
    assert!(!edited.matches_solid_snapshot(&id));
    assert!(anchored.matches_solid_snapshot(&id));
}
