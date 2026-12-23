//! Native-cell plants for coastal sites and meadow openings. Each stroke walks face neighbors,
//! including on diagonals. Later strokes win where they meet.
use frontier_world::{vegetation::PlantVoxel, Cell, Material};
use glam::IVec3;

use super::growth::Plant;

// Underwater shoots branch from one creeping rhizome on the native
// grid. Both forms fit in a wide site and stay below mean sea level.
pub fn seagrass(tall: bool) -> Vec<PlantVoxel> {
    let mut bed = Plant::default();
    let n = if tall { 13 } else { 23 };
    for i in 0..n {
        let a = i as f32 * 2.399963;
        let r = 5. * (i as f32 / n as f32).sqrt();
        let root = IVec3::new(
            (r * a.cos()).round() as i32,
            0,
            (r * a.sin()).round() as i32,
        );
        bed.stroke(IVec3::ZERO, root, 0, Material::Wood, [0.081, 0.067, 0.023]);
        let blades = if tall { 3 } else { 6 };
        for j in 0..blades {
            let b = a + j as f32 * 2.4;
            let height = if tall {
                18 + (7 * i + 11 * j) % 20
            } else {
                6 + (11 * i + 7 * j) % 13
            };
            let mut prev = root;
            let spread = if tall { 10. } else { 11. };
            for y in 1..=height {
                let t = y as f32 / height as f32;
                let lean = t * t * (8. + 2. * a.sin());
                let fan = 11. * (i as f32 / n as f32).sqrt() * t * (2. - t);
                let x = lean + fan * a.cos() + spread * b.cos() * t + 1.6 * t * (7. * t + a).sin();
                let z = fan * a.sin() + spread * b.sin() * t + 1.6 * t * (6. * t + b).cos();
                let next = root + IVec3::new(x.round() as i32, y, z.round() as i32);
                let gold = 0.5 + 0.5 * b.sin();
                let leaf = if tall {
                    [0.114 + 0.14 * gold, 0.178 + 0.071 * gold, 0.026]
                } else {
                    [0.057 + 0.065 * gold, 0.261, 0.098 - 0.05 * gold]
                };
                let color = leaf.map(|v| v * (0.31 + 1.03 * t));
                bed.stroke(prev, next, 0, Material::Leaf, color);
                if tall && y > 6 && y + 3 < height {
                    bed.stroke(
                        next,
                        next + IVec3::Z,
                        0,
                        Material::Leaf,
                        color.map(|v| v * 0.76),
                    );
                }
                prev = next;
            }
        }
    }
    bed.0
}

pub fn palm(lean: bool) -> Vec<PlantVoxel> {
    let mut tree = Plant::default();
    let height = if lean { 116 } else { 155 };
    let mut crown = IVec3::ZERO;
    for y in 1..=height {
        let t = y as f32 / height as f32;
        let x = if lean {
            10. * t * (2. - t)
        } else {
            -3. * t * t
        };
        let next = IVec3::new(x.round() as i32, y, (3. * (4. * t).sin()).round() as i32);
        let bark = if (y + 2 * (y / 17)) % 6 == 0 {
            [0.174, 0.091, 0.047]
        } else {
            [0.277, 0.164, 0.085]
        };
        tree.stroke(
            crown,
            next,
            if y < 10 {
                4
            } else if y > 62 {
                2
            } else {
                3
            },
            Material::Wood,
            bark,
        );
        crown = next;
    }
    // Older fronds droop and darken. Split each pinna away from the
    // rib to leave narrow gaps between the tips.
    for i in 0..19 {
        let a = i as f32 * 2.399963;
        let age = i as f32 / 18.;
        let dir = glam::Vec3::new(a.cos(), 0., a.sin());
        let cross = dir.cross(glam::Vec3::Y);
        let reach = (if lean { 26. } else { 34. }) * (0.45 + 0.55 * (2.2 * age).sin());
        let color = [
            0.166 - 0.114 * age,
            0.364 - 0.235 * age,
            0.042 + 0.017 * age,
        ];
        let mut prev = crown;
        for j in 1..=24 {
            let f = j as f32 / 24.;
            let dy = f * (31. - (11. + 36. * age) * f);
            let pos = dir * (reach * f) + glam::Vec3::Y * dy;
            let next = crown + pos.round().as_ivec3();
            tree.stroke(prev, next, 0, Material::Leaf, color);
            if j >= 4 && j % 2 == 0 {
                let span = (std::f32::consts::PI * f).sin();
                for side in [-1., 1.] {
                    let tip = pos
                        + span * (dir * 4. + side * cross * 4.5 - glam::Vec3::Y * (3. + 5. * age));
                    tree.stroke(
                        next,
                        crown + tip.round().as_ivec3(),
                        0,
                        Material::Leaf,
                        color,
                    );
                }
            }
            prev = next;
        }
    }
    tree.0
}

pub fn cactus(tall: bool) -> Vec<PlantVoxel> {
    let mut plant = Plant::default();
    let skin = [0.106, 0.237, 0.078];
    let height = if tall { 106 } else { 68 };
    for (arm, dx, dz) in [(0, 0, 0), (1, 16, 4), (2, -13, 6), (3, 2, -15)] {
        if arm == 3 && !tall {
            continue;
        }
        let foot = IVec3::Y * (if arm == 0 { 0 } else { height / (arm + 1) });
        let elbow = foot + IVec3::new(dx, 10, dz);
        let top = IVec3::new(dx, height - arm * height / 6, dz);
        let radius = if arm == 0 { 4 } else { 3 };
        let mut last = foot;
        for i in 1..=10 {
            let f = i as f32 * std::f32::consts::FRAC_PI_2 / 10.;
            let p = foot
                + IVec3::new(
                    (dx as f32 * f.sin()).round() as i32,
                    (10. * (1. - f.cos())).round() as i32,
                    (dz as f32 * f.sin()).round() as i32,
                );
            plant.stroke(last, p, radius, Material::Wood, skin);
            last = p;
        }
        plant.stroke(elbow, top, radius, Material::Wood, skin);
        plant.stroke(
            top,
            top + 2 * IVec3::Y,
            2,
            Material::Wood,
            [0.17, 0.31, 0.085],
        );
        if arm % 2 == 1 {
            plant.stroke(
                top + 2 * IVec3::Y,
                top + 4 * IVec3::Y,
                1,
                Material::Wood,
                [0.93, 0.32, 0.094],
            );
        }
    }
    plant.0
}

// Long, tapering leaves grow from one solid bud. Keep the connected
// centre line when a blade narrows to a single cell.
fn rosette(plant: &mut Plant, bud: IVec3, radius: f32, blue: bool) {
    for i in 0..31 {
        let age = i as f32 / 30.;
        let a = i as f32 * 2.399963;
        let dir = glam::Vec3::new(a.cos(), 0., a.sin());
        let length = radius * (0.44 + 0.56 * age);
        let green = if blue {
            [0.081, 0.284, 0.227]
        } else {
            [0.176, 0.313, 0.064]
        };
        let mut prev = bud;
        for j in 1..=8 {
            let t = j as f32 / 8.;
            let rise = radius * t * (1.45 - age * (0.54 + 0.75 * t));
            let next = bud
                + (dir * (length * t) + glam::Vec3::Y * rise)
                    .round()
                    .as_ivec3();
            let tint = (1.16 - 0.5 * age) * (0.65 + 0.55 * t);
            plant.stroke(
                prev,
                next,
                i32::from(j <= 4),
                Material::Leaf,
                green.map(|x| x * tint),
            );
            prev = next;
        }
    }
}

pub fn agave(blue: bool) -> Vec<PlantVoxel> {
    let mut plant = Plant::default();
    let stem = IVec3::Y * 9;
    plant.stroke(IVec3::ZERO, stem, 2, Material::Wood, [0.182, 0.14, 0.056]);
    rosette(&mut plant, stem, 15., blue);
    let top = if blue { 56 } else { 42 };
    plant.stroke(
        stem,
        IVec3::Y * top,
        0,
        Material::Wood,
        [0.264, 0.305, 0.086],
    );
    for i in 0..11 {
        let a = i as f32 * 2.399963;
        let reach = (12 - i) as f32 * 0.57;
        let node = IVec3::Y * (top - 2 * (11 - i));
        let end = node
            + IVec3::new(
                (a.cos() * reach).round() as i32,
                3,
                (a.sin() * reach).round() as i32,
            );
        plant.stroke(node, end, 0, Material::Wood, [0.392, 0.29, 0.078]);
        let petal = if blue {
            [0.984, 0.635, 0.103]
        } else {
            [0.868, 0.132, 0.028]
        };
        plant.stroke(end, end + 2 * IVec3::Y, 1, Material::Wood, petal);
    }
    plant.0
}

pub fn yucca(forked: bool) -> Vec<PlantVoxel> {
    let mut plant = Plant::default();
    let bark = [0.214, 0.126, 0.062];
    let shoulder = IVec3::new(-4, if forked { 42 } else { 27 }, 2);
    let bend = IVec3::new(1, 13, 0);
    plant.stroke(IVec3::ZERO, bend, 4, Material::Wood, bark);
    plant.stroke(bend, shoulder, 3, Material::Wood, bark);
    for i in 0..if forked { 5 } else { 3 } {
        let a = i as f32 * 2.399963;
        let dir = glam::Vec3::new(a.cos(), 0., a.sin());
        let root = shoulder - IVec3::Y * (i * 3);
        let elbow = root
            + (dir * (11. + i as f32) + 7. * glam::Vec3::Y)
                .round()
                .as_ivec3();
        let bud = elbow + (dir * 4.).round().as_ivec3() + IVec3::Y * (14 + (i * 11) % 21);
        plant.stroke(root, elbow, 2, Material::Wood, bark);
        plant.stroke(elbow, bud, 2, Material::Wood, bark);
        for k in 0..9 {
            let theta = k as f32 * 2.399963;
            let tip = bud
                + IVec3::new(
                    (5. * theta.cos()) as i32,
                    -6 - k % 4,
                    (5. * theta.sin()) as i32,
                );
            plant.stroke(bud, tip, 0, Material::Wood, [0.365, 0.213, 0.08]);
        }
        rosette(&mut plant, bud, 13., false);
    }
    plant.0
}

// Beach stones are unions of overlapping rounded blocks. Keep the bottom
// at the tested attachment cell and taper the underside above the sand.
pub fn outcrop(wide: bool, split: bool) -> Vec<PlantVoxel> {
    let mut out = Vec::new();
    let blocks = match (wide, split) {
        (true, true) => [
            (0, 0, 17, 13, 22),
            (-18, 5, 13, 10, 13),
            (14, -9, 13, 15, 9),
        ],
        (true, false) => [(0, 0, 23, 18, 13), (18, 6, 16, 16, 8), (-15, -10, 13, 9, 7)],
        (false, true) => [(0, 0, 9, 11, 11), (-8, 4, 8, 7, 5), (7, -6, 6, 8, 4)],
        (false, false) => [(0, 0, 13, 8, 6), (9, 3, 8, 6, 4), (-5, -6, 7, 8, 3)],
    };
    for (dx, dz, rx, rz, height) in blocks {
        for z in -rz..=rz {
            for x in -rx..=rx {
                let u = x as f32 / rx as f32;
                let v = z as f32 / rz as f32;
                let a = u + 0.17 * v;
                let b = v - 0.12 * u;
                let edge = a.abs().powi(3) + b.abs().powi(3);
                if edge > 1. {
                    continue;
                }
                let bottom = (0.36 * height as f32 * edge).round() as i32;
                let top = (height as f32 * (1. - 0.56 * edge + 0.16 * u - 0.07 * v)).round() as i32;
                for y in bottom..=top {
                    let (x, z) = (x + dx, z + dz);
                    let seam = (y * 5 + x + 2 * z + x * z / 16).rem_euclid(43);
                    let tint = if seam < 3 {
                        1.56
                    } else if seam < 14 {
                        0.8
                    } else {
                        1.
                    };
                    let tone = if split {
                        [0.20, 0.185, 0.167]
                    } else {
                        [0.26, 0.225, 0.175]
                    };
                    out.push(PlantVoxel {
                        cell: Cell {
                            x: x.into(),
                            y: y.into(),
                            z: z.into(),
                        },
                        material: Material::Stone,
                        color: tone.map(|v| v * tint),
                    });
                }
            }
        }
    }
    out
}

pub fn beach_grass(tall: bool) -> Vec<PlantVoxel> {
    let mut clump = Plant::default();
    // Connected rhizomes carry several tufts. Long outer blades arch
    // back toward the sand while the flower stems stand above them.
    let offsets = if tall {
        [(0, 0), (-9, 1), (4, 7), (2, -5)]
    } else {
        [(0, 0), (7, 3), (-4, 8), (-7, -5)]
    };
    for (idx, (x, z)) in offsets.into_iter().enumerate() {
        let root = IVec3::new(x, 0, z);
        clump.stroke(IVec3::ZERO, root, 0, Material::Leaf, [0.21, 0.145, 0.054]);
        for j in 0..23 {
            let angle = (j + idx as i32 * 3) as f32 * 2.39996;
            let axis = glam::Vec3::new(angle.cos(), 0., angle.sin());
            let radius = 3. + (7 * j % 11) as f32;
            let height = (if tall { 21. } else { 16. }) - 0.53 * radius - idx as f32 * 1.3;
            let position =
                |r: f32, y: f32| root + (axis * r + glam::Vec3::Y * y).round().as_ivec3();
            let knee = position(radius * 0.34, height * 0.71);
            let bend = position(radius * 0.7, height);
            let tip = position(radius, height - 0.32 * radius);
            let green = match j % 4 {
                0 => [0.45, 0.33, 0.106],
                1 => [0.18, 0.285, 0.08],
                _ => [0.27, 0.295, 0.06],
            };
            clump.stroke(root, knee, 0, Material::Leaf, green.map(|v| v * 0.56));
            clump.stroke(knee, bend, 0, Material::Leaf, green);
            clump.stroke(bend, tip, 0, Material::Leaf, green.map(|v| v * 1.24));
            if j == 3 || j == 16 || (j == 9 && idx == 0) {
                let end = position(radius * 0.62, height + 6. + (j % 5) as f32);
                clump.stroke(knee, end, 0, Material::Leaf, green);
                clump.stroke(
                    end,
                    end + IVec3::new(1, 3, 0),
                    0,
                    Material::Leaf,
                    [0.74, 0.51, 0.19],
                );
            }
        }
    }
    clump.0
}

// Reuse the native grass and flower growth recipes. The offshoots
// share a single tested anchor through a connected creeping stem.
pub fn meadow(variant: u8) -> Vec<PlantVoxel> {
    use frontier_world::vegetation::{generate_edelweiss, generate_grass, living_flora};
    let mut tuft = Plant::default();
    // Uneven clumps along creeping stems. An occasional secondary flower
    // and tall grasses break up the outline of the dominant species.
    let form = (variant - living_flora::FLOWER) / 4;
    let companion = [3, 0, 1, 2][form as usize];
    let offsets = [
        (0, 0),
        (7, 3),
        (-5, 5),
        (-2, -7),
        (6, -6),
        (-9, -3),
        (1, 9),
        (10, -1),
        (-7, 0),
        (4, 6),
        (-9, 7),
        (4, -10),
        (-3, 9),
        (-6, -8),
        (10, 6),
        (1, -3),
    ];
    for (i, (x, z)) in offsets.into_iter().enumerate() {
        let seed = 8586 + u64::from(variant) + i as u64 * 3107;
        let origin = IVec3::new(x, 0, z);
        tuft.stroke(
            IVec3::ZERO,
            origin,
            0,
            Material::Leaf,
            [0.086, 0.105, 0.026],
        );
        let stalk = if i >= 9 {
            3 + (i % 4) as u8
        } else {
            ((i + 1) % 4) as u8
        };
        let grass = generate_grass(seed, living_flora::GRASS + stalk);
        let mut growth = grass.voxels;
        if i < 9 {
            let flower = if i == 5 || i == 6 {
                living_flora::FLOWER + 4 * companion
            } else {
                variant
            };
            let lift = ((i + form as usize) % 3) as i32 * 2;
            tuft.stroke(
                origin,
                origin + IVec3::Y * lift,
                0,
                Material::Leaf,
                [0.078, 0.144, 0.042],
            );
            let bloom = generate_edelweiss(seed, flower + (i % 4) as u8);
            growth.extend(bloom.voxels.into_iter().map(|mut v| {
                v.cell.y += i64::from(lift);
                v
            }));
        }
        for mut voxel in growth {
            voxel.cell.x += i64::from(x);
            voxel.cell.z += i64::from(z);
            tuft.0.push(voxel);
        }
    }
    tuft.0
}

// A creeping root system bears a colony of flowers. All flower parts use
// native leaf voxels and remain within the 17-cell radius of a small site.
pub fn colony(form: usize) -> Vec<PlantVoxel> {
    let mut plant = Plant::default();
    let green = [0.058, 0.166, 0.031];
    let petals = match form {
        15 => [0.79, 0.047, 0.014],
        34 => [0.95, 0.29, 0.012],
        35 => [0.30, 0.091, 0.75],
        _ => [0.57, 0.087, 0.26],
    };
    let spike = matches!(form, 35 | 36);
    for i in 0..29 {
        let angle = 2.39996 * i as f32 + form as f32;
        let side = |a: f32, r: f32| {
            IVec3::new(
                (a.cos() * r).round() as i32,
                0,
                (a.sin() * r).round() as i32,
            )
        };
        let foot = side(angle, (i as f32 * 6.).sqrt());
        let height = 4 + (i * 17 + form as i32) % 7;
        let top = foot + IVec3::Y * height + side(angle, 1.);
        plant.stroke(IVec3::ZERO, foot, 0, Material::Leaf, green);
        plant.stroke(foot, top, 0, Material::Leaf, green);
        for k in 0..3 {
            let a = angle + k as f32 * 2.1;
            plant.stroke(
                foot,
                foot + side(a, 3.) + IVec3::Y * (2 + k),
                0,
                Material::Leaf,
                green,
            );
        }
        if i % 4 == 0 {
            continue;
        }
        for k in 0..6 {
            let p = top + IVec3::Y * if spike { k } else { 0 };
            let q = p + side(angle + 1.047 * k as f32, if spike { 1. } else { 2. }) + IVec3::Y;
            plant.stroke(
                p,
                q,
                0,
                Material::Leaf,
                petals.map(|v| v * (0.79 + 0.038 * k as f32)),
            );
        }
        if !spike {
            plant.stroke(top, top + IVec3::Y, 0, Material::Leaf, [0.94, 0.63, 0.045]);
        }
    }
    plant.0
}
