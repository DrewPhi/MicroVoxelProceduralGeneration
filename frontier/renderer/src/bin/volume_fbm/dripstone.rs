//! Calcite deposits grown on the native grid. At the attachment plane
//! every satellite touches the central deposit. Each section tapers
//! towards a narrow tip. Relief comes from the cross-section itself.
use frontier_world::{vegetation::PlantVoxel, Cell, Material};

pub fn mineral(hanging: bool, cluster: bool) -> Vec<PlantVoxel> {
    let mut out = Vec::new();
    let length = if hanging {
        100
    } else if cluster {
        45
    } else {
        74
    };
    let arms = [
        (0, 0, 1.),
        (9, 3, 0.68),
        (-6, -8, 0.45),
        (-9, 4, 0.83),
        (3, -10, 0.36),
        (2, 9, 0.58),
    ];
    for (index, &(dx, dz, scale)) in arms.iter().enumerate() {
        if !cluster && index > 2 {
            break;
        }
        let height = (length as f32 * scale) as i64;
        let base = if index == 0 {
            if hanging {
                15.
            } else {
                12.
            }
        } else {
            6.
        };
        for j in 0..height {
            let t = j as f32 / height as f32;
            let r = if hanging {
                0.5 + base * (0.34 * (1. - t) + 0.66 * (1. - t).powi(5))
            } else {
                1.4 + base * (0.52 * (1. - t).sqrt() + 0.39 * (1. - t).powi(5))
            };
            let width = r.ceil() as i64;
            for z in -width..=width {
                for x in -width..=width {
                    let angle = (z as f32).atan2(x as f32);
                    let flute = (angle * 7. + 0.042 * j as f32).sin();
                    let d = ((x * x + z * z) as f32).sqrt();
                    if d > r * (0.95 + 0.075 * flute) {
                        continue;
                    }
                    let stripe = (0.41 * j as f32 + d * 0.42 + 0.17 * flute).sin();
                    let honey = 0.5 + 0.5 * (0.087 * j as f32 + angle.sin() + scale).cos();
                    let light = (0.91 + 0.14 * flute + 0.06 * stripe) * (0.83 + 0.26 * t);
                    let color = [
                        0.58 + 0.15 * honey,
                        0.51 - 0.10 * honey,
                        0.42 - 0.21 * honey,
                    ]
                    .map(|v| v * light);
                    out.push(PlantVoxel {
                        cell: Cell {
                            x: x + dx,
                            y: if hanging { 99 - j } else { j },
                            z: z + dz,
                        },
                        material: Material::Stone,
                        color,
                    });
                }
            }
        }
    }
    out
}

#[test]
fn deposits_reach_their_attachment() {
    use std::collections::HashSet;
    for hanging in [false, true] {
        for cluster in [false, true] {
            let mut remaining = HashSet::new();
            for v in mineral(hanging, cluster) {
                let Cell { x, y, z } = v.cell;
                remaining.insert([x, y, z]);
            }
            let anchor = [0, if hanging { 99 } else { 0 }, 0];
            assert!(remaining.remove(&anchor));
            let mut stack = vec![anchor];
            while let Some(p) = stack.pop() {
                for dir in 0..6 {
                    let mut q = p;
                    q[dir / 2] += if dir % 2 == 0 { 1 } else { -1 };
                    if remaining.remove(&q) {
                        stack.push(q);
                    }
                }
            }
            assert!(
                remaining.is_empty(),
                "{} disconnected voxels",
                remaining.len()
            );
        }
    }
}
