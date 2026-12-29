//! Conifers grown as face-connected branches and hanging needle sprays.
use super::growth::Plant;
use frontier_world::{vegetation::PlantVoxel, Material};
use glam::IVec3;

pub fn conifer(form: u8) -> Vec<PlantVoxel> {
    // Open pine, long-skirted spruce, shorter wind-bent fir.
    let (height, skirt, levels, radius, bend) = match form {
        4 => (102, 21, 14, 17., 4.),
        5 => (166, 45, 19, 18., -3.),
        3 => (204, 54, 24, 51., 2.),
        0 => (215, 79, 17, 31., 3.),
        1 => (191, 29, 20, 30., -2.),
        _ => (132, 23, 16, 26., 7.),
    };
    let mut tree = Plant::default();
    let mut wood = Plant::default();
    let connected = super::super::field::earth::enabled();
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
            let reach = if form == 3 {
                // Older conifers retain broad, drooping skirt branches.
                radius * (1. - t).powf(0.48) * (0.81 + 0.18 * draw())
            } else {
                width * (0.64 + 0.35 * draw())
            };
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
                let brush = if connected { &mut wood } else { &mut tree };
                brush.stroke(prev, joint, 0, Material::Wood, bark);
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
        let brush = if connected { &mut wood } else { &mut tree };
        brush.stroke(stem(y - 1), stem(y), r, Material::Wood, color);
    }
    tree.stroke(stem(height - 6), stem(height), 1, Material::Leaf, leaf);
    tree.stroke(
        stem(height),
        stem(height) + IVec3::Y * 3,
        0,
        Material::Leaf,
        leaf.map(|v| v * 1.48),
    );
    // Sprays grow along the very same segments as their branches.
    // Keep the continuous wood under the needles for structural cuts.
    tree.0.extend(wood.0);
    tree.0
}

// An older stand self-prunes the shaded side of its lower whorls.
// Where a leader divides, two separate crowns compete for lateral
// light. Each whorl grows from a point on the actual curved stem.
pub fn veteran(form: u8) -> Vec<PlantVoxel> {
    let (height, fork, spread, lean, base, leaf) = match form {
        0 => (218, 72, 44., 6., 65, [0.046, 0.114, 0.053]),
        1 => (146, 38, 48., -9., 26, [0.097, 0.169, 0.046]),
        2 => (178, 0, 53., 9., 48, [0.045, 0.123, 0.091]),
        _ => (193, 0, 47., -6., 87, [0.112, 0.162, 0.059]),
    };
    let mut bits = 0x32b751d1u32.wrapping_mul(1 + u32::from(form));
    let mut draw = || {
        bits ^= bits << 13;
        bits ^= bits >> 17;
        bits ^= bits << 5;
        (bits >> 8) as f32 / 16777216.
    };
    let mut wood = Plant::default();
    let mut leaves = Plant::default();
    let bark = [0.126, 0.056, 0.023];
    let offset = |a: f32, r: f32, h: f32| {
        let (s, c) = a.sin_cos();
        IVec3::new(
            (c * r).round() as i32,
            h.round() as i32,
            (s * r).round() as i32,
        )
    };
    let constrain = |p: IVec3| {
        let r = (p.x as f32).hypot(p.z as f32);
        let factor = (51. / r.max(51.)).min(1.);
        IVec3::new(
            (p.x as f32 * factor) as i32,
            p.y.clamp(4, 221),
            (p.z as f32 * factor) as i32,
        )
    };
    let wind = 6.28 * draw();
    for arm in 0..=i32::from(fork > 0) {
        let start = arm * fork;
        let top = height - arm * (18 + i32::from(form) * 9);
        let stem = |y: i32| {
            let t = y as f32 / height as f32;
            let split = (y - fork).max(0) as f32 / (height - fork) as f32;
            let side = if fork == 0 {
                0.
            } else if arm == 0 {
                -10.
            } else {
                21.
            };
            offset(wind, lean * t * t, y as f32)
                + offset(
                    wind + 1.49,
                    side * (1. - (1. - split).powi(3)) + 2.9 * t * (t * 8.).sin(),
                    0.,
                )
        };
        for y in start + 1..=top {
            let radius = if y < 10 {
                4
            } else {
                (3 * (top - y) / (top - start)).max(1) - arm
            };
            wood.stroke(stem(y - 1), stem(y), radius, Material::Wood, bark);
        }
        let skirt = base.max(start + 12);
        let mut y = skirt;
        let mut angle = wind;
        while y < top - 2 {
            let t = (y - skirt) as f32 / (top - skirt) as f32;
            let count = 4 + (draw() * 5.) as i32;
            for k in 0..count {
                let theta =
                    angle + (k as f32 + draw() * 0.47) * std::f32::consts::TAU / count as f32;
                let light = 0.5 + 0.5 * (theta - wind).cos();
                if draw() < 0.30 * (1. - light) * (1. - t) {
                    continue;
                }
                let open = if arm == 0 { 1. } else { 0.75 };
                let reach = spread
                    * open
                    * (1. - t).powf(if form == 3 { 0.32 } else { 0.59 })
                    * (0.62 + 0.36 * draw() + 0.14 * light);
                let joint = stem((y + (draw() * 7.) as i32).min(top));
                let bend = draw() * 0.56 - 0.28;
                let droop = if form == 3 { 0.1 } else { 0.25 + 0.27 * draw() };
                let tint = (0.71 + 0.48 * draw()) * (0.71 + 0.39 * t + 0.14 * light);
                let mut prev = joint;
                for j in 1..=9 {
                    let u = j as f32 / 9.;
                    let h = reach * u * (0.43 * u * u - droop * (1. - t));
                    let tip = constrain(joint + offset(theta + bend * u, reach * u, h));
                    wood.stroke(prev, tip, 0, Material::Wood, bark);
                    prev = tip;
                    if j < 3 && t < 0.55 {
                        continue;
                    }
                    for side in [-1., 1.] {
                        let size = (0.10 + 0.23 * (1. - u)) * reach * (0.6 + 0.66 * draw());
                        let a = theta + side * (0.61 + draw() * 0.74);
                        let out = constrain(tip + offset(a, size, (draw() - 0.6) * size));
                        let colour = leaf.map(|v| v * tint * (0.83 + 0.29 * u));
                        leaves.stroke(tip, out, 1, Material::Leaf, colour);
                        for f in 0..3 {
                            let b = a + 0.67 * (f as f32 - 1.);
                            let end = constrain(
                                out + offset(
                                    b,
                                    1. + 4. * draw(),
                                    (draw() - 0.63) * (4. + 9. * (1. - t)),
                                ),
                            );
                            leaves.stroke(
                                out,
                                end,
                                i32::from(f == 1),
                                Material::Leaf,
                                colour.map(|v| v * (0.8 + 0.14 * f as f32)),
                            );
                        }
                    }
                }
            }
            angle += 2.4;
            y += 4 + (draw() * 6.) as i32;
        }
        leaves.stroke(
            stem(top - 3),
            stem(top) + IVec3::Y * 3,
            1,
            Material::Leaf,
            leaf,
        );
    }
    leaves.0.extend(wood.0);
    leaves.0
}

#[cfg(test)]
#[path = "conifer_experiment.rs"]
mod conifer_experiment;
