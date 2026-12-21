//! Air which the water cannot reach contributes displacement but no mass.
//! Six-connected flood fill in body space, using the current wet mask.
//! A tilted open container admits water as soon as its rim goes under.
use super::*;

// Avoid expanding a sparse mountain fracture into its full bounding box.
const MAX_CELLS: usize = 131072;
#[derive(Default)]
pub(super) struct Pockets {
    air: Vec<(usize, Vec3, bool)>,
    wet: Vec<bool>,
    stack: Vec<usize>,
    strides: [usize; 3],
}

impl Pockets {
    pub(super) fn build(grids: &Grids, center: Vec3, count: usize) -> Self {
        let mut result = Self::default();
        if !(5..MAX_CELLS).contains(&count) {
            return result;
        }
        let mut min = IVec3::MAX;
        let mut max = IVec3::MIN;
        for g in &grids.grid {
            let (lo, [x, y, z, _]) = g.block();
            min = min.min(lo);
            max = max.max(lo + IVec3::new(x as i32, y as i32, z as i32));
        }
        let size = max - min;
        let n = size.as_i64vec3().element_product() as usize;
        if size.min_element() < 3 || n <= count || n > MAX_CELLS {
            return result;
        }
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
