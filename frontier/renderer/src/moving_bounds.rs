//! Derived from the existing native bricks. A compact table covers
//! ordinary contiguous page ranges. Scattered debris keeps the sparse
//! lookup. Neither structure treats a populated brick as solid.

use super::*;

#[derive(Clone, Copy)]
pub(super) struct Region {
    pub(super) lo: DVec3,
    pub(super) hi: DVec3,
}

impl Region {
    pub(super) fn whole(shape: &FallingBody) -> Self {
        let origin = shape.center_local.as_dvec3() + DVec3::splat(voxel_size() / 2.);
        let [offset, half] = shape.solid_box.map(|v| v.as_dvec3());
        Self {
            lo: origin + offset - half - DVec3::splat(0.001),
            hi: origin + offset + half + DVec3::splat(0.001),
        }
    }
}

#[derive(Clone, Copy)]
struct Blocks {
    lo: IVec3,
    hi: IVec3,
}

impl Blocks {
    fn of(grid: &crate::pickaxe_demo::Grid) -> Self {
        let (lo, [x, y, z, _]) = grid.block();
        Self {
            lo,
            hi: lo + (IVec3::new(x as i32, y as i32, z as i32) - IVec3::ONE),
        }
    }

    fn union(self, other: Self) -> Self {
        Self {
            lo: self.lo.min(other.lo),
            hi: self.hi.max(other.hi),
        }
    }

    fn region(self) -> Region {
        Region {
            lo: self.lo.as_dvec3() * voxel_size() - 0.001,
            hi: (self.hi.as_dvec3() + DVec3::ONE) * voxel_size() + 0.001,
        }
    }

    fn volume(self) -> f64 {
        (self.hi.as_dvec3() - self.lo.as_dvec3() + DVec3::ONE).element_product()
    }
}

// Try the page boundaries along the long axis. A mast with a wide
// foot or an L-shaped slab often has far more empty space than matter.
// Bound construction work independently of the size of a landslide.
fn split(grids: &Grids, bounds: Blocks) -> Option<[Region; 2]> {
    if grids.grid.len() > 32 {
        return None;
    }
    let size = bounds.hi.as_i64vec3() - bounds.lo.as_i64vec3();
    let axis = (0..3).max_by_key(|&i| size[i]).unwrap();
    let first = bounds.lo[axis] >> 4;
    let last = bounds.hi[axis] >> 4;
    let mut best = bounds.volume() * 0.65;
    let mut halves = None;
    for boundary in first..last {
        let mut parts = [None::<Blocks>; 2];
        for grid in &grids.grid {
            let b = Blocks::of(grid);
            let index = usize::from(b.lo[axis] >> 4 > boundary);
            parts[index] = Some(parts[index].map_or(b, |prior| prior.union(b)));
        }
        let [Some(a), Some(b)] = parts else { continue };
        let volume = a.volume() + b.volume();
        if volume < best {
            best = volume;
            halves = Some([a.region(), b.region()]);
        }
    }
    halves
}

pub(super) struct PageIndex {
    lo: IVec3,
    dims: IVec3,
    slots: Box<[u16]>,
    halves: Option<[Region; 2]>,
}

impl PageIndex {
    pub(super) fn new(grids: &Grids) -> Option<Arc<Self>> {
        let count = grids.grid.len();
        if !(2..=4096).contains(&count) {
            return None;
        }
        let bounds = grids.grid.iter().map(Blocks::of).reduce(Blocks::union)?;
        let lo = bounds.lo >> 4;
        let dims: IVec3 = (bounds.hi >> 4) - lo + IVec3::ONE;
        let pages = dims
            .to_array()
            .into_iter()
            .try_fold(1usize, |size, axis| size.checked_mul(usize::try_from(axis).ok()?))?;
        if pages > (count * 4 + 8).min(8192) {
            return None;
        }
        let mut index = Self {
            lo,
            dims,
            slots: vec![u16::MAX; pages].into_boxed_slice(),
            halves: split(grids, bounds),
        };
        for (i, grid) in grids.grid.iter().enumerate() {
            let b = Blocks::of(grid);
            if (b.lo >> 4) != (b.hi >> 4) {
                return None;
            }
            let slot = index.slot(b.lo)?;
            if index.slots[slot] != u16::MAX {
                return None;
            }
            index.slots[slot] = i as u16;
        }
        Some(Arc::new(index))
    }

    #[inline]
    fn slot(&self, cell: IVec3) -> Option<usize> {
        let p: IVec3 = (cell >> 4) - self.lo;
        if p.min_element() < 0 || p.cmpge(self.dims).any() {
            return None;
        }
        Some((p.x + self.dims.x * (p.y + self.dims.y * p.z)) as usize)
    }

    #[inline]
    pub(super) fn grid(&self, cell: IVec3) -> Option<usize> {
        let index = self.slots[self.slot(cell)?];
        (index != u16::MAX).then_some(usize::from(index))
    }
}

struct Arms {
    low: Vec3,
    high: Vec3,
}

impl Arms {
    #[inline]
    fn contains(&self, p: Vec3) -> bool {
        p.cmpge(self.low).all() && p.cmple(self.high).all()
    }
}

// Reject a probe in its own coordinates, before applying either
// quaternion. Bounds are recomputed on each arc chord and after each
// rewind. A candidate still takes the original f64 clip and native DDA.
pub(super) struct Clip {
    first: Arms,
    other: Option<Arms>,
}

impl Clip {
    pub(super) fn new(shape: &FallingBody, whole: Region, start: Pose, end: Pose) -> Option<Self> {
        let a = start.orientation;
        let b = end.orientation;
        let dot = a.dot(b);
        if !a.is_normalized() || !b.is_normalized() || dot.abs() < 0.96 {
            return None;
        }
        let inverse = glam::Mat3::from_quat(a.conjugate());
        let span = inverse.abs();
        let rotation = (if dot < 0. { a + b } else { a - b }).length();
        let project = |region: Region| {
            let midpoint = (region.lo + region.hi) * 0.5;
            let half = (region.hi - region.lo).as_vec3() * 0.5;
            let u = (midpoint - start.center).as_vec3();
            let v = (midpoint - end.center).as_vec3();
            // A chord between rotations of p retains >= |dot(a,b)| of
            // |p|. If it touches the box, |p| <= reach / |dot(a,b)|.
            // In the start frame either rotated endpoint differs by
            // <= 2 |a-b| |p|. Round 2/0.96 up and allow for f32 poses.
            let reach = u.length_squared().max(v.length_squared()).sqrt() + half.length();
            let pad = (2.1 * rotation + 0.002) * (1. + reach);
            let extent = span * half + Vec3::splat(pad);
            let left = inverse * u;
            let right = inverse * v;
            Arms {
                low: left.min(right) - extent,
                high: left.max(right) + extent,
            }
        };
        Some(match shape.page_index.as_ref().and_then(|index| index.halves) {
            Some([a, b]) => Self {
                first: project(a),
                other: Some(project(b)),
            },
            None => Self {
                first: project(whole),
                other: None,
            },
        })
    }

    #[inline]
    pub(super) fn contains(&self, p: Vec3) -> bool {
        self.first.contains(p) || self.other.as_ref().is_some_and(|b| b.contains(p))
    }
}
