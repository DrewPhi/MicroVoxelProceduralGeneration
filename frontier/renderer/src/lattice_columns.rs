//! Temporary native occupancy for an articulated actor pass. Most pieces
//! fit in one 64-bit word per (x,y) column. Use the immutable brick sample
//! for outliers, without allocating for the empty space of a sparse truss.
use super::*;

impl FallingBody {
    // The stored box includes the outer half-cell. SAT adds both cell
    // sizes itself, so query the centres directly before grid rounding.
    pub(crate) fn contact_centers(&self) -> [Vec3; 2] {
        let [offset, half] = self.local_box;
        let inset = (0.5 * voxel_size() as f32
            - 8. * f32::EPSILON * self.center_local.abs().max_element()).max(0.);
        [offset, (half - Vec3::splat(inset)).max(Vec3::ZERO)]
    }

    // Only inflate rejection bounds. Sweep entry accepts times down to
    // -1e-6, and old checkpoints preserve quaternions whose squared
    // length can differ from one by 1e-4. Scale the margin with travel,
    // local pivot distance and both arms. World position cancels in f64.
    pub(crate) fn contact_roundoff(
        &self, old: Quat, start: Vec3, end: Vec3, radius: f32,
    ) -> f32 {
        let drift = (old.length_squared() - 1.).abs()
            .max((self.rotation.length_squared() - 1.).abs());
        let range = start.abs().max(end.abs()).max_element()
            + self.center_local.abs().max_element() + radius + self.radius;
        (128. * f32::EPSILON + 8. * drift) * range
    }
}

#[derive(Clone, Copy)]
pub(crate) struct Lattice<'a> {
    pub(in crate::falling_body) body: &'a FallingBody,
    index: Option<Columns<'a>>,
}

#[derive(Clone, Copy)]
struct Columns<'a> {
    low: IVec3,
    high: IVec3,
    stride: usize,
    rows: &'a [u64],
}

impl<'a> Lattice<'a> {
    pub(crate) fn raw(body: &'a FallingBody) -> Self {
        Self { body, index: None }
    }

    pub(crate) fn indexed(body: &'a FallingBody, rows: &'a mut Vec<u64>) -> Self {
        let Some((low, high, stride)) = pack(body, rows) else { return Self::raw(body); };
        Self { body, index: Some(Columns { low, high, stride, rows }) }
    }

    // Preserve the original x/y/z accumulation order for first-hit ties
    // and the mean point on a coplanar face.
    #[inline]
    pub(in crate::falling_body) fn visit(
        self, lo: IVec3, hi: IVec3, mut cell: impl FnMut(IVec3),
    ) {
        let Some(c) = self.index else {
            for x in lo.x..=hi.x {
                for y in lo.y..=hi.y {
                    for z in lo.z..=hi.z {
                        let p = IVec3::new(x, y, z);
                        if self.body.blocking_cell(p).is_some() {
                            cell(p);
                        }
                    }
                }
            }
            return;
        };
        let lo = lo.max(c.low);
        let hi = hi.min(c.high);
        if lo.cmpgt(hi).any() { return; }
        let a = lo - c.low;
        let b = hi - c.low;
        let mask = (u64::MAX << a.z) & (u64::MAX >> (63 - b.z));
        for x in a.x..=b.x {
            let first = x as usize * c.stride;
            for y in a.y..=b.y {
                let mut occupied = c.rows[first + y as usize] & mask;
                while occupied != 0 {
                    let z = occupied.trailing_zeros() as i32;
                    occupied &= occupied - 1;
                    cell(IVec3::new(x, y, z) + c.low);
                }
            }
        }
    }
}

// Collected events borrow a frozen set of rock poses. The shared index
// lives only until those events reach the solver, before rewinds or splits.
pub(crate) struct Candidate<'a> {
    pub(crate) body: &'a FallingBody,
    packed: std::sync::OnceLock<Option<(IVec3, IVec3, usize, Vec<u64>)>>,
}

impl<'a> Candidate<'a> {
    pub(crate) fn new(body: &'a FallingBody) -> Self {
        Self { body, packed: Default::default() }
    }

    pub(crate) fn lattice(&self) -> Lattice<'_> {
        let table = self.packed.get_or_init(|| {
            let mut rows = Vec::new();
            let (low, high, stride) = pack(self.body, &mut rows)?;
            Some((low, high, stride, rows))
        });
        let index = table.as_ref().map(|&(low, high, stride, ref rows)| {
            Columns { low, high, stride, rows }
        });
        Lattice { body: self.body, index }
    }
}

fn pack(body: &FallingBody, rows: &mut Vec<u64>) -> Option<(IVec3, IVec3, usize)> {
    let (_, low, high) = body.contact_grid();
    let size = high.as_i64vec3() - low.as_i64vec3() + glam::I64Vec3::ONE;
    if size.min_element() < 1 || size.z > 64 || size.x > 4096 || size.x * size.y > 4096 {
        return None;
    }
    let stride = size.y as usize;
    rows.clear();
    rows.resize(size.x as usize * stride, 0);
    for grid in &body.grids.grid {
        let (lo, [sx, sy, sz, base]) = grid.block();
        let offset = lo - low;
        let end = offset + IVec3::new(sx as i32, sy as i32, sz as i32) - IVec3::ONE;
        if offset.min_element() < 0 || end.cmpgt(high - low).any() {
            return None;
        }
        for z in 0..sz {
            let bit = 1u64 << (offset.z as u32 + z);
            for y in 0..sy {
                let start = (base + sx * (y + sy * z)) as usize;
                let column = offset.x as usize * stride + offset.y as usize + y as usize;
                let slice = &body.grids.cells[start..start + sx as usize];
                for (x, &word) in slice.iter().enumerate() {
                    if Material::ALL[(word >> 24) as usize].is_blocking() {
                        rows[column + x * stride] |= bit;
                    }
                }
            }
        }
    }
    Some((low, high, stride))
}

#[test]
fn highlands_clearance_native_columns_keep_holes_and_station_ties() {
    use frontier_world::{tree_felling::DetachedVoxelBody, vegetation::PlantVoxel};
    let mut scratch = Vec::new();
    for (last, indexed) in [(30, true), (42, false), (-17, true)] {
        let mut voxels = Vec::new();
        for x in -1..=1 {
            for y in -2..=2 {
                for z in -31..=last {
                    if x == 0 && y == 0 || (x + y + z) % 7 == 1 { continue; }
                    voxels.push(PlantVoxel {
                        cell: Cell { x, y, z },
                        material: Material::Wood,
                        color: Material::Wood.color(),
                    });
                }
            }
        }
        let body = FallingBody::new(DetachedVoxelBody {
            pivot: Cell::default(), module: None, voxels,
        }, Vec3::ZERO, 44);
        let raw = Lattice::raw(&body);
        let scan = Lattice::indexed(&body, &mut scratch);
        assert_eq!(scan.index.is_some(), indexed);
        for z in [-55, -31, -28, -10, -1, 0, 10, 29, 32, 41] {
            for span in [0, 7, 99] {
                let lo = IVec3::new(-2, -3, z);
                let hi = IVec3::new(2, 3, z + span);
                let mut direct = Vec::new();
                let mut fast = Vec::new();
                raw.visit(lo, hi, |p| direct.push(p));
                scan.visit(lo, hi, |p| fast.push(p));
                assert_eq!(direct, fast);
            }
        }
    }
}
