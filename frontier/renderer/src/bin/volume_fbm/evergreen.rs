//! Conifers grown as face-connected branches and hanging needle sprays.
use super::growth::Plant;
use frontier_world::{vegetation::PlantVoxel, Material};
use glam::IVec3;

pub fn conifer(form: u8) -> Vec<PlantVoxel> {
    // Open pine, long-skirted spruce, shorter wind-bent fir.
    let (height, skirt, levels, radius, bend) = match form {
        0 => (215, 79, 17, 31., 3.),
        1 => (191, 29, 20, 30., -2.),
        _ => (132, 23, 16, 26., 7.),
    };
    let mut tree = Plant::default();
    let mut bits = 0x27dd07fd_u32 ^ u32::from(form);
    let mut draw = || {
        bits ^= bits << 13;
        bits ^= bits >> 17;
        bits ^= bits << 5;
        (bits >> 8) as f32 / 16777216.
    };
    let stem = |y: i32| {
        let t = y as f32 / height as f32;
        IVec3::new(
            (bend * t * t).round() as i32,
            y,
            (1.7 * t * (6. * t).sin()).round() as i32,
        )
    };
    let bark = [0.167, 0.077, 0.036];
    let leaf = match form {
        0 => [0.079, 0.162, 0.058],
        1 => [0.034, 0.117, 0.072],
        _ => [0.058, 0.161, 0.105],
    };
    // Successive whorls start at different azimuths. Lower limbs
    // droop under their weight and the new growth turns back up.
    for ring in 0..levels {
        let t = ring as f32 / levels as f32;
        let y = skirt + (height - skirt - 3) * ring / levels;
        let width = radius * (1. - t).powf(if form == 0 { 0.46 } else { 0.64 });
        let count = if form == 0 { 6 } else { 8 };
        let first = 2.4 * ring as f32;
        for k in 0..count {
            let a = first + (k as f32 + 0.39 * draw()) * std::f32::consts::TAU / count as f32;
            let (sin, cos) = a.sin_cos();
            let start = stem(y + (draw() * 8.) as i32);
            let reach = width * (0.64 + 0.35 * draw());
            let droop = if form == 0 { 0.16 } else { 0.54 };
            let age = droop * (1. - t) + 0.24 * draw();
            let point = |v: f32, side: f32, down: f32| {
                let u = v * reach;
                let h = u * (0.34 * v * v - age - 0.1) - down;
                start
                    + IVec3::new(
                        (u * cos - side * sin).round() as i32,
                        h.round() as i32,
                        (u * sin + side * cos).round() as i32,
                    )
            };
            let mut prev = start;
            let steps = (reach * 0.42).ceil() as i32;
            let tint = (0.76 + 0.55 * draw()) * (0.75 + 0.43 * t);
            let needle = leaf.map(|v| v * tint);
            for i in 1..=steps {
                let u = i as f32 / steps as f32;
                let joint = point(u, 0., 0.);
                tree.stroke(prev, joint, 0, Material::Wood, bark);
                if u > 0.19 || form != 0 {
                    let thickness = if u < 0.9 { 1 } else { 0 };
                    if i > 1 {
                        tree.stroke(prev, joint, thickness, Material::Leaf, needle);
                    }
                    for sign in [-1., 1.] {
                        let side = sign * (1. + (1. - u) * (0.20 * reach) * (0.48 + 0.52 * draw()));
                        let drop = if form == 0 { 2.7 } else { 5.4 };
                        let tip = point((u + 0.12).min(1.), side, (1. - u) * drop * draw());
                        let tail = tip - IVec3::Y * (1. + (1. - t) * (1. + drop * draw())) as i32;
                        tree.stroke(joint, tip, thickness, Material::Leaf, needle);
                        tree.stroke(tip, tail, 0, Material::Leaf, needle.map(|v| v * 0.79));
                    }
                }
                prev = joint;
            }
        }
    }
    // Fill the bole last so every whorl touches wood at its joint.
    for y in 1..=height {
        let r = if y < 7 {
            4
        } else if y < height / 3 {
            3
        } else if y < height * 2 / 3 {
            2
        } else {
            1
        };
        let color = bark.map(|v| v * (0.7 + 0.51 * draw()));
        tree.stroke(stem(y - 1), stem(y), r, Material::Wood, color);
    }
    tree.stroke(stem(height - 6), stem(height), 1, Material::Leaf, leaf);
    tree.stroke(
        stem(height),
        stem(height) + IVec3::Y * 3,
        0,
        Material::Leaf,
        leaf.map(|v| v * 1.48),
    );
    tree.0
}
