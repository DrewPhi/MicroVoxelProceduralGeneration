//! Broadleaf crowns for Earth. Each leaf cluster grows from a secondary
//! fork. Insert the trunk and scaffold last so the atlas keeps wood where
//! stems and leaves overlap, exactly as in the collision model.
use super::growth::Plant;
use frontier_world::{vegetation::PlantVoxel, Material};
use glam::IVec3;

pub fn grow(form: usize) -> Vec<PlantVoxel> {
    let (height, width, skirt, lean, color) = match form {
        2 => (198, 27., 93, 2., [0.075, 0.185, 0.041]), // wet, tall canopy
        3 => (164, 27., 56, -2., [0.055, 0.146, 0.048]),
        5 => (118, 27., 48, 3., [0.154, 0.221, 0.043]),
        _ => (88, 25., 28, 5., [0.129, 0.168, 0.049]),
    };
    let mut random = 0x159bca9u32 ^ (form as u32 * 131);
    let mut draw = || {
        random ^= random << 13;
        random ^= random >> 17;
        random ^= random << 5;
        (random >> 8) as f32 / 16777216.
    };
    let stem = |y: i32| {
        let t = y as f32 / height as f32;
        IVec3::new(
            (lean * t * t).round() as i32,
            y,
            (2. * t * (8. * t).sin()).round() as i32,
        )
    };
    let bark = [0.105, 0.054, 0.024];
    let mut wood = Plant::default();
    let mut leaves = Plant::default();
    for i in 0..28 {
        let t = i as f32 / 28.;
        let root = stem(skirt + ((height - skirt - 12) as f32 * t) as i32);
        let angle = 2.39996 * i as f32 + 0.38 * draw();
        let reach = width * (0.65 + 0.33 * draw()) * (1. - (t - 0.3).powi(2) * 1.7);
        let rise = (height - root.y).min(12 + (draw() * 24.) as i32);
        let limb =
            |a: f32, r: f32, h: i32| IVec3::new((a.cos() * r) as i32, h, (a.sin() * r) as i32);
        let joint = root + limb(angle, reach * 0.51, rise / 3);
        wood.stroke(root, joint, 1, Material::Wood, bark);
        for j in -1..=1 {
            let tip = joint + limb(angle + j as f32 * 0.86, reach * 0.49, rise * 2 / 3);
            wood.stroke(joint, tip, 0, Material::Wood, bark);
            let tint = (0.63 + 0.58 * draw()) * (0.75 + 0.37 * t);
            for k in 0..10 {
                let end = tip
                    + limb(
                        k as f32 * 2.4 + angle,
                        3. + 3. * draw(),
                        (draw() * 12.) as i32 - 3,
                    );
                leaves.stroke(
                    tip,
                    end,
                    2,
                    Material::Leaf,
                    color.map(|v| v * tint * (0.78 + 0.36 * draw())),
                );
            }
        }
    }
    for y in 1..=height {
        let radius = 1 + 2 * (height - y) / height + i32::from(y < 10);
        wood.stroke(stem(y - 1), stem(y), radius, Material::Wood, bark);
    }
    leaves.0.extend(wood.0);
    leaves.0
}
