//! Exact native-cell surface extraction. The bounded fixture is deliberately not a LOD.
use bytemuck::{Pod, Zeroable};
use frontier_world::{voxel_size, Cell, Material};

#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
pub struct Vertex {
    pub position: [f32; 3],
    pub color: [f32; 3],
    pub normal: [f32; 3],
}

pub struct Mesh {
    pub vertices: Vec<Vertex>,
    pub indices: Vec<u32>,
    /// Integer origin retained in CPU precision; vertex positions are local meters.
    pub origin: Cell,
    pub exposed_native_faces: usize,
}

/// Samples a one-cell halo so crop boundaries never invent faces inside solid terrain.
/// Greedy rectangles only join equal materials and normals: no voxel is approximated.
pub fn extract(sample: impl FnMut(Cell) -> Material, min: Cell, size: [usize; 3]) -> Mesh {
    build_quads(sample, min, size)
}

/// Same exact greedy rectangles, with edges split at neighboring mesh vertices so
/// T-junctions cannot open subpixel cracks when projected near the horizon.
pub fn extract_conforming(sample: impl FnMut(Cell) -> Material, min: Cell, size: [usize; 3]) -> Mesh {
    let mut mesh = build_quads(sample, min, size);
    stitch_quads(&mut mesh, size);
    mesh
}

fn build_quads(mut sample: impl FnMut(Cell) -> Material, min: Cell, size: [usize; 3]) -> Mesh {
    let halo = [size[0] + 2, size[1] + 2, size[2] + 2];
    let index = |p: [usize; 3]| (p[2] * halo[1] + p[1]) * halo[0] + p[0];
    let mut cells = vec![Material::Air; halo.iter().product()];
    for z in 0..halo[2] {
        for y in 0..halo[1] {
            for x in 0..halo[0] {
                cells[index([x, y, z])] = sample(Cell {
                    x: min.x + x as i64 - 1,
                    y: min.y + y as i64 - 1,
                    z: min.z + z as i64 - 1,
                });
            }
        }
    }
    let at = |p: [usize; 3]| cells[index([p[0] + 1, p[1] + 1, p[2] + 1])];
    let mut mesh = Mesh {
        vertices: vec![],
        indices: vec![],
        origin: min,
        exposed_native_faces: 0,
    };
    for axis in 0..3 {
        let u = (axis + 1) % 3;
        let v = (axis + 2) % 3;
        for positive in [false, true] {
            for layer in 0..size[axis] {
                let mut mask = vec![None; size[u] * size[v]];
                for j in 0..size[v] {
                    for i in 0..size[u] {
                        let mut p = [0; 3];
                        p[axis] = layer;
                        p[u] = i;
                        p[v] = j;
                        let material = at(p);
                        let mut neighbor = [p[0] + 1, p[1] + 1, p[2] + 1];
                        if positive {
                            neighbor[axis] += 1;
                        } else {
                            neighbor[axis] -= 1;
                        }
                        if material != Material::Air && cells[index(neighbor)] == Material::Air {
                            mask[j * size[u] + i] = Some(material);
                            mesh.exposed_native_faces += 1;
                        }
                    }
                }
                for j in 0..size[v] {
                    let mut i = 0;
                    while i < size[u] {
                        let Some(material) = mask[j * size[u] + i] else {
                            i += 1;
                            continue;
                        };
                        let mut width = 1;
                        while i + width < size[u] && mask[j * size[u] + i + width] == Some(material)
                        {
                            width += 1;
                        }
                        let mut height = 1;
                        'rows: while j + height < size[v] {
                            for x in i..i + width {
                                if mask[(j + height) * size[u] + x] != Some(material) {
                                    break 'rows;
                                }
                            }
                            height += 1;
                        }
                        for y in j..j + height {
                            for x in i..i + width {
                                mask[y * size[u] + x] = None;
                            }
                        }
                        let mut p = [0.; 3];
                        p[axis] = (layer + usize::from(positive)) as f32;
                        p[u] = i as f32;
                        p[v] = j as f32;
                        let mut normal = [0.; 3];
                        normal[axis] = if positive { 1. } else { -1. };
                        let base = mesh.vertices.len() as u32;
                        for (du, dv) in [
                            (0., 0.),
                            (width as f32, 0.),
                            (width as f32, height as f32),
                            (0., height as f32),
                        ] {
                            let mut position = p;
                            position[u] += du;
                            position[v] += dv;
                            for value in &mut position {
                                *value *= voxel_size() as f32;
                            }
                            mesh.vertices.push(Vertex {
                                position,
                                color: material.color(),
                                normal,
                            });
                        }
                        let quad_indices = if positive {
                            [0, 1, 2, 0, 2, 3]
                        } else {
                            [0, 2, 1, 0, 3, 2]
                        };
                        mesh.indices.extend(quad_indices.map(|c| base + c));
                        i += width;
                    }
                }
            }
        }
    }
    mesh
}

fn grid_of(pos: [f32; 3], inv: f64) -> [i32; 3] {
    [
        (pos[0] as f64 * inv).round() as i32,
        (pos[1] as f64 * inv).round() as i32,
        (pos[2] as f64 * inv).round() as i32,
    ]
}

fn stitch_quads(mesh: &mut Mesh, size: [usize; 3]) {
    let dims = [size[0] + 1, size[1] + 1, size[2] + 1];
    let total = dims[0] * dims[1] * dims[2];
    let mut occupied = vec![0u64; (total + 63) / 64];
    let inv = 1.0 / voxel_size();
    let bit = |g: [i32; 3]| ((g[2] as usize * dims[1] + g[1] as usize) * dims[0] + g[0] as usize);
    for vertex in &mesh.vertices {
        let g = grid_of(vertex.position, inv);
        let b = bit(g);
        occupied[b / 64] |= 1u64 << (b % 64);
    }
    let voxel = voxel_size() as f32;
    let old_vertices = std::mem::take(&mut mesh.vertices);
    let mut vertices = Vec::with_capacity(old_vertices.len());
    let mut indices = Vec::with_capacity(mesh.indices.len());
    let mut boundary: Vec<(Vertex, [i32; 3])> = Vec::new();
    for quad in old_vertices.chunks_exact(4) {
        let corners = [quad[0], quad[1], quad[2], quad[3]];
        let a = glam::Vec3::from(corners[0].position);
        let b = glam::Vec3::from(corners[1].position);
        let c = glam::Vec3::from(corners[2].position);
        let normal = glam::Vec3::from(corners[0].normal);
        let order = if (b - a).cross(c - a).dot(normal) > 0. {
            [0, 1, 2, 3]
        } else {
            [0, 3, 2, 1]
        };
        boundary.clear();
        for e in 0..4 {
            let start = corners[order[e]];
            let end = corners[order[(e + 1) % 4]];
            let ag = grid_of(start.position, inv);
            let bg = grid_of(end.position, inv);
            if e == 0 {
                boundary.push((start, ag));
            }
            let axis = (0..3).find(|&axis| ag[axis] != bg[axis]).unwrap();
            let step = (bg[axis] - ag[axis]).signum();
            let count = (bg[axis] - ag[axis]).abs();
            for t in 1..count {
                let mut g = ag;
                g[axis] += step * t;
                let b = bit(g);
                if occupied[b / 64] & (1u64 << (b % 64)) != 0 {
                    boundary.push((
                        Vertex {
                            position: [g[0] as f32 * voxel, g[1] as f32 * voxel, g[2] as f32 * voxel],
                            color: start.color,
                            normal: start.normal,
                        },
                        g,
                    ));
                }
            }
            if e < 3 {
                boundary.push((end, bg));
            }
        }
        let base = vertices.len() as u32;
        let face_axis = (0..3)
            .max_by(|&x, &y| {
                corners[0].normal[x]
                    .abs()
                    .partial_cmp(&corners[0].normal[y].abs())
                    .unwrap()
            })
            .unwrap();
        let u = (face_axis + 1) % 3;
        let v = (face_axis + 2) % 3;
        let points: Vec<[f64; 2]> = boundary
            .iter()
            .map(|(_, g)| [g[u] as f64, g[v] as f64])
            .collect();
        let mut area2 = 0f64;
        for i in 0..points.len() {
            let p = points[i];
            let q = points[(i + 1) % points.len()];
            area2 += p[0] * q[1] - q[0] * p[1];
        }
        let orient = if area2 >= 0. { 1. } else { -1. };
        for (vertex, _) in &boundary {
            vertices.push(*vertex);
        }
        let mut alive: Vec<usize> = (0..boundary.len()).collect();
        let mut triangulated = true;
        while alive.len() > 3 {
            let m = alive.len();
            let mut clipped = None;
            for k in 0..m {
                let ip = alive[(k + m - 1) % m];
                let ic = alive[k];
                let inx = alive[(k + 1) % m];
                let pa = points[ip];
                let pb = points[ic];
                let pc = points[inx];
                let cross = (pb[0] - pa[0]) * (pc[1] - pb[1])
                    - (pb[1] - pa[1]) * (pc[0] - pb[0]);
                if cross * orient <= 1e-12 {
                    continue;
                }
                let mut blocked = false;
                for &other in &alive {
                    if other == ip || other == ic || other == inx {
                        continue;
                    }
                    let p = points[other];
                    let abx = pc[0] - pa[0];
                    let aby = pc[1] - pa[1];
                    if (abx * (p[1] - pa[1]) - aby * (p[0] - pa[0])).abs() > 1e-12 {
                        continue;
                    }
                    let dot = (p[0] - pa[0]) * abx + (p[1] - pa[1]) * aby;
                    let len2 = abx * abx + aby * aby;
                    if dot > 1e-12 && dot < len2 - 1e-12 {
                        blocked = true;
                        break;
                    }
                }
                if blocked {
                    continue;
                }
                indices.extend([base + ip as u32, base + ic as u32, base + inx as u32]);
                alive.remove(k);
                clipped = Some(());
                break;
            }
            if clipped.is_none() {
                triangulated = false;
                break;
            }
        }
        if triangulated && alive.len() == 3 {
            indices.extend([
                base + alive[0] as u32,
                base + alive[1] as u32,
                base + alive[2] as u32,
            ]);
        } else if !triangulated {
            let mut center = [0f32; 3];
            for &i in &alive {
                for ax in 0..3 {
                    center[ax] += boundary[i].0.position[ax];
                }
            }
            for ax in 0..3 {
                center[ax] /= alive.len() as f32;
            }
            let center_index = vertices.len() as u32;
            vertices.push(Vertex {
                position: center,
                color: boundary[0].0.color,
                normal: boundary[0].0.normal,
            });
            for k in 0..alive.len() {
                indices.extend([
                    center_index,
                    base + alive[k] as u32,
                    base + alive[(k + 1) % alive.len()] as u32,
                ]);
            }
        }
    }
    let mut remap = std::collections::HashMap::with_capacity(vertices.len());
    let mut dedup = Vec::with_capacity(vertices.len());
    for index in &mut indices {
        let vertex = vertices[*index as usize];
        let key = (
            vertex.position.map(f32::to_bits),
            vertex.color.map(f32::to_bits),
            vertex.normal.map(f32::to_bits),
        );
        *index = *remap.entry(key).or_insert_with(|| {
            let i = dedup.len() as u32;
            dedup.push(vertex);
            i
        });
    }
    mesh.vertices = dedup;
    mesh.indices = indices;
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn solid_block_has_six_greedy_quads_and_exact_native_area() {
        let m = extract(
            |p| {
                if (0..3).contains(&p.x) && (0..2).contains(&p.y) && (0..4).contains(&p.z) {
                    Material::Stone
                } else {
                    Material::Air
                }
            },
            Cell { x: 0, y: 0, z: 0 },
            [3, 2, 4],
        );
        assert_eq!(m.indices.len(), 36);
        assert_eq!(m.exposed_native_faces, 2 * (3 * 2 + 2 * 4 + 3 * 4));
        let area: f32 = m
            .indices
            .chunks_exact(3)
            .map(|t| {
                let a = glam::Vec3::from(m.vertices[t[0] as usize].position);
                let b = glam::Vec3::from(m.vertices[t[1] as usize].position);
                let c = glam::Vec3::from(m.vertices[t[2] as usize].position);
                let cross = (b - a).cross(c - a);
                assert!(cross.dot(glam::Vec3::from(m.vertices[t[0] as usize].normal)) > 0.);
                cross.length() / 2.
            })
            .sum();
        assert!(
            (area - m.exposed_native_faces as f32 * (voxel_size() as f32).powi(2)).abs() < 1e-6
        );
    }
    #[test]
    fn halo_does_not_cap_a_solid_crop() {
        let m = extract(
            |_| Material::Stone,
            Cell {
                x: -1000000,
                y: 0,
                z: 0,
            },
            [2; 3],
        );
        assert!(m.indices.is_empty());
    }
    #[test]
    fn holes_and_material_seams_preserve_face_coverage() {
        let sample = |p: Cell| {
            if p.x >= 0 && p.x < 3 && p.y >= 0 && p.y < 3 && p.z == 0 && !(p.x == 1 && p.y == 1) {
                if p.x == 0 {
                    Material::Wood
                } else {
                    Material::Stone
                }
            } else {
                Material::Air
            }
        };
        let m = extract(sample, Cell { x: 0, y: 0, z: 0 }, [3, 3, 1]);
        assert_eq!(m.exposed_native_faces, 32); // front/back 16, outer perimeter 12, inner hole 4
        let area: f32 = m
            .indices
            .chunks_exact(3)
            .map(|t| {
                let p = |i| glam::Vec3::from(m.vertices[t[i] as usize].position);
                (p(1) - p(0)).cross(p(2) - p(0)).length() / 2.
            })
            .sum();
        assert!((area / (voxel_size() as f32).powi(2) - 32.).abs() < 1e-5);
    }
}
