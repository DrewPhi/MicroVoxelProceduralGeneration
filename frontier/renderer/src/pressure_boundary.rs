//! Integrate large shapes on the boundary. The six orientations have
//! independent quadrature, so interior volume cannot hide an entire side.
use super::*;
use crate::falling_body::rock_runs::Span;

const LIMIT: usize = 512;
const DIR: [IVec3; 6] = [
    IVec3::X,
    IVec3::NEG_X,
    IVec3::Y,
    IVec3::NEG_Y,
    IVec3::Z,
    IVec3::NEG_Z,
];

fn sample_index(i: usize, count: usize) -> usize {
    if count <= LIMIT {
        return i;
    }
    if i >= LIMIT {
        return count;
    }
    // Deterministic jitter avoids phase-locking a stride to periodic rows.
    // Reflect paired samples to keep a symmetric interval centred.
    let j = i.min(LIMIT - 1 - i);
    let low = j * count / LIMIT;
    let width = (j + 1) * count / LIMIT - low;
    let k = low + (((j as u32).wrapping_mul(2654435769) >> 8) as usize * width >> 24);
    if i == j {
        k
    } else {
        count - 1 - k
    }
}

// Emit only the portions of a vertical span not covered by its neighbour.
// The spans are sorted by x, z and then height, including on restore.
fn strips(spans: &[Span], mut emit: impl FnMut(usize, IVec3, usize)) {
    for (i, s) in spans.iter().enumerate() {
        let at = |y| IVec3::new(s.x, y, s.z);
        if !spans
            .get(i + 1)
            .is_some_and(|n| (n.x, n.z, n.low) == (s.x, s.z, s.high + 1))
        {
            emit(2, at(s.high), 1);
        }
        if !i
            .checked_sub(1)
            .and_then(|j| spans.get(j))
            .is_some_and(|n| (n.x, n.z, n.high) == (s.x, s.z, s.low - 1))
        {
            emit(3, at(s.low), 1);
        }
        for d in [0, 1, 4, 5] {
            let key = (s.x + DIR[d].x, s.z + DIR[d].z);
            let first = spans.partition_point(|n| (n.x, n.z, n.high) < (key.0, key.1, s.low));
            let mut y = s.low;
            for n in &spans[first..] {
                if (n.x, n.z) != key || n.low > s.high {
                    break;
                }
                if n.low > y {
                    emit(d, at(y), (n.low - y) as usize);
                }
                y = n.high + 1;
                if y > s.high {
                    break;
                }
            }
            if y <= s.high {
                emit(d, at(y), (s.high - y + 1) as usize);
            }
        }
    }
}

impl FallingBody {
    fn visit_boundary(&self, mut emit: impl FnMut(usize, IVec3, usize)) {
        if let Some(spans) = &self.stone {
            strips(spans, emit);
            return;
        }
        for grid in &self.grids.grid {
            let (lo, [sx, sy, sz, offset]) = grid.block();
            for z in 0..sz {
                for y in 0..sy {
                    for x in 0..sx {
                        if self.grids.cells[(offset + x + sx * (y + sy * z)) as usize] == 0 {
                            continue;
                        }
                        let p = lo + IVec3::new(x as i32, y as i32, z as i32);
                        for (d, dir) in DIR.iter().enumerate() {
                            let q = (p + *dir).as_i64vec3();
                            if self
                                .local_material(Cell {
                                    x: q.x,
                                    y: q.y,
                                    z: q.z,
                                })
                                .is_none()
                            {
                                emit(d, p, 1);
                            }
                        }
                    }
                }
            }
        }
    }

    pub(super) fn boundary_pressure(&self) -> Vec<Face> {
        let edge = voxel_size();
        let mut faces = Vec::new();
        let mut push = |d: usize, p: IVec3, count: usize| {
            let normal = DIR[d].as_vec3();
            let area = (edge * edge * count as f64 / count.min(LIMIT) as f64) as f32;
            faces.push(Face {
                arm: ((p.as_dvec3() + normal.as_dvec3() * 0.5) * edge
                    - self.center_local.as_dvec3())
                .as_vec3(),
                normal,
                area,
                aspect: 0.,
            });
        };
        // Prove a solid box by integer occupancy, never by rounded mass.
        // A 100 m slab with repeated brick payloads costs O(bricks + spans).
        if let Some(spans) = &self.stone {
            let mut lo = IVec3::splat(i32::MAX);
            let mut end = IVec3::splat(i32::MIN);
            for g in &self.grids.grid {
                let (p, [x, y, z, _]) = g.block();
                lo = lo.min(p);
                end = end.max(p + IVec3::new(x as i32, y as i32, z as i32));
            }
            let size = end - lo;
            if size.as_i64vec3().element_product()
                == spans.iter().map(|s| s.len() as i64).sum::<i64>()
            {
                for d in 0..6 {
                    let a = d / 2;
                    let b = (a + 1) % 3;
                    let c = (a + 2) % 3;
                    let count = size[b] as usize * size[c] as usize;
                    for i in 0..count.min(LIMIT) {
                        let k = sample_index(i, count);
                        let mut p = lo;
                        if d % 2 == 0 {
                            p[a] = end[a] - 1;
                        }
                        p[b] += (k % size[b] as usize) as i32;
                        p[c] += (k / size[b] as usize) as i32;
                        push(d, p, count);
                    }
                }
                return faces;
            }
        }
        let mut counts = [0usize; 6];
        self.visit_boundary(|d, _, len| counts[d] += len);
        let mut offset = [0; 6];
        let mut indices = [0; 6];
        self.visit_boundary(|d, p, len| {
            let stop = offset[d] + len;
            loop {
                let k = sample_index(indices[d], counts[d]);
                if k >= stop {
                    break;
                }
                push(d, p + IVec3::Y * (k - offset[d]) as i32, counts[d]);
                indices[d] += 1;
            }
            offset[d] = stop;
        });
        faces
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use frontier_world::Material;
    use std::collections::HashSet;

    #[test]
    fn native_strips_agree_with_exhaustive_faces_in_a_perforated_slab() {
        let mut spans = vec![];
        let mut cells = HashSet::new();
        for x in -10..10 {
            for z in -11..11 {
                if x * x + z * z < 9 {
                    continue;
                }
                for (low, high) in [(-29, -5), (-4, 0), (2, 21 + (x * z) % 4)] {
                    spans.push(Span { x, z, low, high, material: Material::Stone });
                    cells.extend((low..=high).map(|y| IVec3::new(x, y, z)));
                }
            }
        }
        let mut expected = HashSet::new();
        for &p in &cells {
            for (d, n) in DIR.iter().enumerate() {
                if !cells.contains(&(p + *n)) {
                    expected.insert((d, p));
                }
            }
        }
        let mut actual = HashSet::new();
        strips(&spans, |d, p, n| {
            for i in 0..n {
                assert!(actual.insert((d, p + IVec3::Y * i as i32)));
            }
        });
        assert_eq!(actual, expected);
        for count in [513, 1023, 1024, 8193, 1_000_000_000] {
            let indices: Vec<_> = (0..LIMIT).map(|i| sample_index(i, count)).collect();
            assert!(indices.windows(2).all(|w| w[0] < w[1]));
            assert_eq!(indices.iter().sum::<usize>(), (count - 1) * (LIMIT / 2));
        }
    }

    #[test]
    #[ignore = "measure construction and pressure quadrature on 409.6 million cells"]
    fn pressure_slab_preserves_each_projected_area() {
        if !crate::physics::enabled() {
            return;
        }
        let spans: Vec<_> = (0..1600)
            .flat_map(|x| {
                (0..320).map(move |z| Span {
                    material: Material::Stone,
                    x,
                    z,
                    low: 0,
                    high: 799,
                })
            })
            .collect();
        let body = crate::falling_body::rock_runs::rebuild(&spans, Vec3::X);
        let now = std::time::Instant::now();
        let faces = body.exposed_faces();
        eprintln!(
            "slab pressure 409600000 cells, {} native face samples, build {:?}",
            faces.len(),
            now.elapsed()
        );
        assert_eq!(faces.len(), 6 * LIMIT);
        for (d, n) in DIR.iter().enumerate() {
            let mut area = 0.;
            let mut moment = DVec3::ZERO;
            for f in faces.iter().filter(|f| f.normal == n.as_vec3()) {
                area += f.area as f64;
                moment += f.arm.as_dvec3().cross(f.normal.as_dvec3()) * f.area as f64;
            }
            assert!((area - [1000., 2000., 5000.][d / 2]).abs() < 0.001);
            assert!(moment.length() < 0.001);
        }
    }
}
