//! Native-cell plants for warm sites. Each stroke walks face neighbors,
//! including on diagonals. Later strokes win where they meet.
use frontier_world::{vegetation::PlantVoxel, Cell, Material};
use glam::IVec3;

#[derive(Default)]
struct Plant(Vec<PlantVoxel>);

impl Plant {
    fn stroke(&mut self, a: IVec3, b: IVec3, radius: i32, material: Material, color: [f32; 3]) {
        let delta = b - a;
        let steps = delta.abs().max_element().max(1);
        let mut p = a;
        for j in 0..=steps {
            let end = a + delta * j / steps;
            for axis in 0..3 {
                if end[axis] == p[axis] && (j != 0 || axis != 0) {
                    continue;
                }
                p[axis] = end[axis];
                for z in -radius..=radius {
                    for x in -radius..=radius {
                        let d = x * x + z * z;
                        if d > radius * radius + radius / 2 {
                            continue;
                        }
                        let cell = Cell {
                            x: (p.x + x) as i64,
                            y: p.y as i64,
                            z: (p.z + z) as i64,
                        };
                        let groove = if radius >= 3 && (x + z).rem_euclid(3) == 0 {
                            0.78
                        } else {
                            1.
                        };
                        self.0.push(PlantVoxel {
                            cell,
                            material,
                            color: color.map(|v| v * groove),
                        });
                    }
                }
            }
        }
    }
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
