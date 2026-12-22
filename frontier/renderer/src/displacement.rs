//! Air which the water cannot reach contributes displacement but no mass.
//! Six-connected flood fill in body space, using the current wet mask.
//! A tilted open container admits water as soon as its rim goes under.
use super::*;

// Avoid expanding a sparse mountain fracture into its full bounding box.
const MAX_CELLS: usize = 131072;
#[derive(Default, Clone)]
pub(super) struct Pockets {
    air: Vec<(usize, Vec3, bool)>,
    wet: Vec<bool>,
    stack: Vec<usize>,
    strides: [usize; 3],
    neighbors: Vec<[usize; 6]>,
}

impl Pockets {
    pub(super) fn build(grids: &Grids, center: Vec3, count: usize) -> Self {
        let mut result = Self::default();
        if count < 5 || grids.grid.is_empty() {
            return result;
        }
        let mut min = IVec3::MAX;
        let mut max = IVec3::MIN;
        for g in &grids.grid {
            let (lo, [x, y, z, _]) = g.block();
            min = min.min(lo);
            max = max.max(lo + IVec3::new(x as i32, y as i32, z as i32));
        }
        let extent = max.as_i64vec3() - min.as_i64vec3();
        let n = extent
            .to_array()
            .into_iter()
            .fold(1usize, |n, v| n.saturating_mul(v as usize));
        if extent.min_element() < 3 || n <= count {
            return result;
        }
        if n > MAX_CELLS {
            if !crate::physics::enabled() {
                return result;
            }
            let mut solids = HashSet::new();
            for grid in &grids.grid {
                let (lo, [nx, ny, nz, offset]) = grid.block();
                for z in 0..nz {
                    for y in 0..ny {
                        for x in 0..nx {
                            if grids.cells[(offset + x + nx * (y + ny * z)) as usize] != 0 {
                                solids.insert(lo + IVec3::new(x as i32, y as i32, z as i32));
                            }
                        }
                    }
                }
            }
            return Self::sparse(solids, min, max, center);
        }
        let size = max - min;
        let stride = [1, size.x as usize, (size.x * size.y) as usize];
        let index = |p: IVec3| p.x as usize + p.y as usize * stride[1] + p.z as usize * stride[2];
        let mut solid = vec![false; n];
        for g in &grids.grid {
            let (lo, [nx, ny, nz, offset]) = g.block();
            for z in 0..nz {
                for y in 0..ny {
                    for x in 0..nx {
                        let word = grids.cells[(offset + x + nx * (y + ny * z)) as usize];
                        if word != 0 {
                            solid[index(lo - min + IVec3::new(x as i32, y as i32, z as i32))] =
                                true;
                        }
                    }
                }
            }
        }
        // An unobstructed through-line has a downhill exit in at least
        // one direction at every orientation. Skip these exterior runs
        // (especially important for branches and other sparse debris).
        let mut exterior = vec![false; n];
        for (axis, step) in stride.into_iter().enumerate() {
            let length = size[axis] as usize;
            for origin in (0..n).step_by(length * step) {
                for base in origin..origin + step {
                    if (0..length).all(|i| !solid[base + i * step]) {
                        for i in 0..length {
                            exterior[base + i * step] = true;
                        }
                    }
                }
            }
        }
        result.strides = stride;
        result.wet = vec![false; n];
        for z in 0..size.z {
            for y in 0..size.y {
                for x in 0..size.x {
                    let p = IVec3::new(x, y, z);
                    let i = index(p);
                    if solid[i] {
                        continue;
                    }
                    let boundary =
                        exterior[i] || p.min_element() == 0 || (size - p).min_element() == 1;
                    if boundary
                        && !stride.iter().any(|&step| {
                            [i.wrapping_sub(step), i + step]
                                .into_iter()
                                .any(|j| j < n && !solid[j] && !exterior[j])
                        })
                    {
                        continue;
                    }
                    let arm = (min + p).as_vec3() * voxel_size() as f32 - center;
                    result.air.push((i, arm, boundary));
                }
            }
        }
        if result.air.iter().all(|entry| entry.2) {
            return Self::default();
        }
        result
    }

    // A void can only displace water if all three axis lines meet the
    // solid. Intersect projections rather than allocating the intervening
    // empty volume. Keep the first layer of exterior cells as flood sources.
    fn sparse(solid: HashSet<IVec3>, min: IVec3, max: IVec3, center: Vec3) -> Self {
        let mut yz = HashSet::new();
        let mut xz = HashSet::new();
        let mut xy: HashMap<i32, Vec<i32>> = HashMap::new();
        for p in &solid {
            yz.insert((p.y, p.z));
            xz.insert((p.x, p.z));
            xy.entry(p.y).or_default().push(p.x);
        }
        for xs in xy.values_mut() {
            xs.sort_unstable();
            xs.dedup();
        }
        let mut interior = Vec::new();
        for (y, z) in yz {
            for &x in &xy[&y] {
                let p = IVec3::new(x, y, z);
                if p.cmpgt(min).all()
                    && p.cmplt(max - 1).all()
                    && xz.contains(&(x, z))
                    && !solid.contains(&p)
                {
                    interior.push(p);
                }
            }
        }
        // Match dense traversal order for deterministic moment accumulation.
        interior.sort_unstable_by_key(|p| (p.z, p.y, p.x));
        let mut result = Self::default();
        let mut ids = HashMap::new();
        let arm = |p: IVec3| p.as_vec3() * voxel_size() as f32 - center;
        for (i, &p) in interior.iter().enumerate() {
            ids.insert(p, i);
            result.air.push((i, arm(p), false));
        }
        // Only edges pointing to interior cells are traversed. Exterior
        // cells are always seeds or dry, so a reverse edge is unnecessary.
        result.neighbors.resize(interior.len(), [usize::MAX; 6]);
        for (i, p) in interior.into_iter().enumerate() {
            for (k, d) in [
                IVec3::X,
                -IVec3::X,
                IVec3::Y,
                -IVec3::Y,
                IVec3::Z,
                -IVec3::Z,
            ]
            .into_iter()
            .enumerate()
            {
                let q = p + d;
                if !solid.contains(&q) {
                    let j = *ids.entry(q).or_insert_with(|| {
                        let id = result.air.len();
                        result.air.push((id, arm(q), true));
                        result.neighbors.push([usize::MAX; 6]);
                        id
                    });
                    result.neighbors[j][k] = i;
                }
            }
        }
        result.wet.resize(result.air.len(), false);
        result
    }

    pub(super) fn displaced(
        &mut self,
        center: DVec3,
        rotation: Quat,
        wet: impl Fn(Cell) -> bool,
    ) -> (f32, Vec3) {
        // Boundary cells are already connected to the exterior. Only mark
        // interior cells as potential displaced water.
        for &(i, arm, boundary) in &self.air {
            let p = center + (rotation * arm).as_dvec3();
            let under = wet(Cell::from_meters(p.to_array()));
            self.wet[i] = under && !boundary;
            if under && boundary {
                self.stack.push(i);
            }
        }
        while let Some(i) = self.stack.pop() {
            if !self.neighbors.is_empty() {
                for j in self.neighbors[i] {
                    if j != usize::MAX && self.wet[j] {
                        self.wet[j] = false;
                        self.stack.push(j);
                    }
                }
                continue;
            }
            for d in self.strides {
                for j in [i.wrapping_sub(d), i + d] {
                    // A wrap would land on a boundary cell, never marked wet.
                    if j < self.wet.len() && self.wet[j] {
                        self.wet[j] = false;
                        self.stack.push(j);
                    }
                }
            }
        }
        let mut count = 0;
        let mut sum = Vec3::ZERO;
        for &(i, arm, _) in &self.air {
            if self.wet[i] {
                count += 1;
                sum += arm;
            }
        }
        let unit = (voxel_size() as f32).powi(3);
        (count as f32 * unit, rotation * sum * unit)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sealed_and_breached_voids_across_dense_limit() {
        for zlen in [63, 64, 65] {
            for breached in [true, false] {
                let mut cells = vec![];
                for z in 0..zlen {
                    for y in 0..32 {
                        for x in 0..64 {
                            if (x == 0 || x == 63 || y == 0 || y == 31 || z == 0 || z == zlen - 1)
                                && !(breached && (x, y, z) == (30, 0, 30))
                            {
                                cells.push((IVec3::new(x - 32, y - 16, z), 1));
                            }
                        }
                    }
                }
                let mut grids = Grids::default();
                grids.push_packed(
                    pickaxe::Pose {
                        position: Vec3::ZERO,
                        rotation: Quat::IDENTITY,
                    },
                    voxel_size() as f32,
                    cells.iter().copied(),
                );
                let mut p = Pockets::build(&grids, Vec3::ZERO, cells.len());
                let (v, _) = p.displaced(DVec3::ZERO, Quat::IDENTITY, |_| true);
                let expected = if breached || (zlen > 64 && !crate::physics::enabled()) {
                    0
                } else {
                    62 * 30 * (zlen - 2)
                };
                assert_eq!(v, expected as f32 * (voxel_size() as f32).powi(3));
            }
        }
    }

    #[test]
    fn sparse_voids_ignore_empty_distance_and_flood_independently() {
        let mut solids = HashSet::new();
        for offset in [-1000000, 1000000] {
            for x in -1..=1 {
                for y in -1..=1 {
                    for z in -1..=1 {
                        if (x, y, z) != (0, 0, 0) {
                            solids.insert(IVec3::new(x + offset, y, z));
                        }
                    }
                }
            }
        }
        let make = |s| {
            Pockets::sparse(
                s,
                IVec3::new(-1000001, -1, -1),
                IVec3::new(1000002, 2, 2),
                Vec3::ZERO,
            )
        };
        let volume = |mut p: Pockets| {
            assert!(p.air.len() < 10);
            p.displaced(DVec3::ZERO, Quat::IDENTITY, |_| true).0
        };
        let unit = (voxel_size() as f32).powi(3);
        assert_eq!(volume(make(solids.clone())), 2. * unit);
        solids.remove(&IVec3::new(-1000000, -1, 0));
        assert_eq!(volume(make(solids)), unit);
    }

    #[test]
    fn stone_shell_floats_until_breached_or_overtopped() {
        let pivot = Cell { x: 0, y: 900, z: 0 };
        let shell = |roof: bool, breach: bool| {
            let mut voxels = Vec::new();
            for z in 0..19 {
                for y in 0..19 {
                    for x in 0..19 {
                        if breach && (x, y, z) == (9, 0, 9) {
                            continue;
                        }
                        if x == 0 || x == 18 || z == 0 || z == 18 || y == 0 || roof && y == 18 {
                            voxels.push(PlantVoxel {
                                cell: Cell {
                                    x,
                                    y: pivot.y + y,
                                    z,
                                },
                                material: Material::Stone,
                                color: Material::Stone.color(),
                            });
                        }
                    }
                }
            }
            FallingBody::new(
                DetachedVoxelBody {
                    pivot,
                    module: None,
                    voxels,
                },
                Vec3::ZERO,
                7,
            )
        };
        let water = |top| {
            let mut w = World::new(7);
            w.set_fluid_occupancy((0..19).flat_map(|x| {
                (0..19).flat_map(move |z| {
                    (0..top).map(move |y| {
                        (
                            Cell {
                                x,
                                y: pivot.y + y,
                                z,
                            },
                            true,
                        )
                    })
                })
            }));
            w
        };
        let deep = water(19);
        let mut sealed = shell(true, false);
        let mut open = shell(false, false);
        let mut leaking = shell(true, true);
        let (lift, arm) = sealed.submerged(&deep, None).unwrap();
        assert!(lift > 1. && arm.length() < 0.04, "{lift} {arm:?}");
        assert!(leaking.submerged(&deep, None).unwrap().0 < 0.4);
        assert!(open.submerged(&water(16), None).unwrap().0 > 1.);
        assert!(open.submerged(&deep, None).unwrap().0 < 0.4);
        sealed.advance(&deep, STEP);
        leaking.advance(&deep, STEP);
        assert!(sealed.velocity.y > 0. && leaking.velocity.y < 0.);
    }
}
