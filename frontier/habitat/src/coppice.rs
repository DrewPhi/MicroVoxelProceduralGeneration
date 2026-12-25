//! Grow subordinate stems into gaps in the upper canopy. All dimensions
//! are in native cells. Only atlas construction pays for the light search.
use super::growth::Plant;
use frontier_world::{vegetation::PlantVoxel, Material};
use glam::IVec3;

fn radial(a: f32, length: f32, y: i32) -> IVec3 {
    let (s, c) = a.sin_cos();
    IVec3::new((c * length).round() as i32, y, (s * length).round() as i32)
}

// Leave room for the two-cell brush and the orthographic shadow atlas.
fn within(p: IVec3, reach: f32) -> IVec3 {
    let span = (p.x as f32).hypot(p.z as f32);
    let f = reach / span.max(reach);
    IVec3::new(
        ((p.x as f32 * f) as i32).clamp(-53, 53),
        p.y,
        ((p.z as f32 * f) as i32).clamp(-53, 53),
    )
}

pub(super) fn grow(id: usize, mut parent: Vec<PlantVoxel>) -> Vec<PlantVoxel> {
    let mut seed = (id as u32).wrapping_mul(0x39af8d11);
    let mut draw = || {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        (seed >> 8) as f32 / 16777216.
    };
    let compact = id >= 61;
    let scale = if compact { 0.66 } else { 1. };
    let inside = |p| within(p, if compact { 36. } else { 55. });
    let pine = id == 48 || (57..=61).contains(&id);
    let warm = matches!(id, 47 | 50 | 55 | 56 | 63);
    let bark = if pine {
        [0.13, 0.059, 0.027]
    } else {
        [0.094, 0.060, 0.027]
    };
    let green = if pine {
        [0.046, 0.121, 0.063]
    } else if warm {
        [0.064, 0.162, 0.027]
    } else {
        [0.114, 0.193, 0.038]
    };
    let mut lower = Plant::default();
    let mut wood = Plant::default();
    let mut covered = [false; 112 * 112];
    let column = |x: i32, z: i32| ((x + 56) + 112 * (z + 56)) as usize;
    for p in &parent {
        if p.cell.y > 24 {
            covered[column(p.cell.x as i32, p.cell.z as i32)] = true;
        }
    }
    let mut occupied = [false; 24];
    let mut first = 0;
    for _ in 0..if warm { 7 } else { 6 } {
        // Prefer naturally open edges of the crown. Penalise neighbouring
        // azimuths once a new leader colonises the available patch.
        let mut best = 0.;
        let start = draw() * 0.21;
        for (j, used) in occupied.iter().enumerate() {
            if *used {
                continue;
            }
            let angle = start + j as f32 * std::f32::consts::TAU / 24.;
            let mut space = 0.;
            for r in (25..54).step_by(3) {
                for sector in -3..=3 {
                    let v = radial(angle + 0.084 * sector as f32, r as f32 * scale, 0);
                    if !covered[column(v.x, v.z)] {
                        space += 1.;
                    }
                }
            }
            let value = space * (0.82 + 0.24 * draw());
            if value > best {
                best = value;
                first = j;
            }
        }
        if best < 8. {
            break;
        }
        for n in 22..=26 {
            occupied[(first + n) % 24] = true;
        }
        let a = start + first as f32 * std::f32::consts::TAU / 24.;
        let height = if pine {
            68
        } else if warm {
            50
        } else {
            37
        } + (draw() * 57.) as i32;
        let length = (37. + draw() * 8.) * scale;
        // Basal branches rise out of a shared root collar and curve
        // upward. All strokes start on the existing connected wood.
        let knee = radial(a - 0.15, length * 0.38, 8);
        let bend = radial(a + 0.07, length * 0.81, height / 3);
        wood.stroke(IVec3::ZERO, knee, 2, Material::Wood, bark);
        wood.stroke(knee, bend, 1, Material::Wood, bark);
        let tip = radial(a, length, height);
        let crown = |j: i32| bend + (tip - bend) * j / 16;
        // Use the exact same joint for each branch and trunk segment.
        let tint = 0.66 + draw() * 0.39;
        for j in 1..=16 {
            let pivot = crown(j);
            wood.stroke(crown(j - 1), pivot, i32::from(j < 9), Material::Wood, bark);
            let direction = j as f32 * 2.399963 + a + 0.5 * draw();
            let t = j as f32 / 16.;
            let radius = scale * if pine {
                18. * (1. - t).sqrt()
            } else {
                13. + 6. * (t * 3.14).sin()
            };
            let branch =
                inside(pivot + radial(direction, radius * 0.67, if pine { -2 } else { 6 }));
            wood.stroke(pivot, branch, 0, Material::Wood, bark);
            for k in 0..8 {
                let theta = direction + 0.51 * (k as f32 - 3.5) + 0.7 * draw();
                let rise = if pine {
                    -(draw() * 6.) as i32
                } else {
                    (draw() * 10.) as i32 - 2
                };
                let bud = inside(branch + radial(theta, radius * (0.28 + draw() * 0.48), rise));
                // A second spray grows across the first, giving each
                // leader a flattened, divided fan. Open the lowest
                // storey for light and avoid a solid wall of leaves.
                if j > 3 && k % 2 == 0 {
                    let axis = theta + if k < 4 { -1.18 } else { 1.18 };
                    let frond = inside(bud + radial(axis, (5. + 5. * t)*scale, if pine { -3 } else { 3 }));
                    lower.stroke(
                        bud,
                        frond,
                        1,
                        Material::Leaf,
                        green.map(|v| v * tint * (0.85 + 0.58 * t)),
                    );
                }
                let colour = green.map(|v| v * tint * (0.71 + 0.51 * t));
                lower.stroke(
                    branch,
                    bud,
                    if k % 3 == 0 { 2 } else { 1 },
                    Material::Leaf,
                    colour,
                );
            }
        }
    }
    // Parent leaves can intersect a rising branch. Their pigment must
    // never replace its load-bearing cells in the last-writer atlas.
    lower.0.append(&mut parent);
    lower.0.extend(wood.0);
    lower.0
}

#[test]
#[ignore = "requires FRONTIER_EARTH=1"]
fn coppice_keeps_every_branch_connected_to_wood() {
    // The structural solver follows the final material of each native
    // cell. A path through leaves can pass an occupancy-only test while
    // leaving unsupported branches behind after a trunk cut.
    assert!(super::super::field::earth::enabled());
    const PLANE: usize = 112 * 112;
    for id in (48..=50).chain(61..=63) {
        let mut wood = vec![false; 226 * PLANE];
        for voxel in super::source(id) {
            let p = voxel.cell;
            let i = (p.x + 56) as usize
                + 112 * (p.z + 56) as usize
                + PLANE * (p.y + 1) as usize;
            wood[i] = voxel.material == Material::Wood;
        }
        let root = 56 + 112 * 56 + PLANE;
        assert!(wood[root]);
        wood[root] = false;
        let mut queue = vec![root];
        while let Some(i) = queue.pop() {
            for n in [i - 1, i + 1, i - 112, i + 112, i - PLANE, i + PLANE] {
                if wood[n] {
                    wood[n] = false;
                    queue.push(n);
                }
            }
        }
        assert!(!wood.into_iter().any(|v| v), "disconnected wood in model {id}");
    }
}
