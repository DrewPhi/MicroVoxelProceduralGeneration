//! Moist-forest trees. Buttresses, secondary stems and the upper crown
//! share a single attachment. Native cells carry both shade and collision.
use super::growth::Plant;
use frontier_world::{vegetation::PlantVoxel, Material};
use glam::IVec3;

fn radial(a: f32, l: f32, y: i32) -> IVec3 {
    IVec3::new(
        (a.cos() * l).round() as i32,
        y,
        (a.sin() * l).round() as i32,
    )
}

fn bound(p: IVec3) -> IVec3 {
    let r = (p.x as f32).hypot(p.z as f32);
    let f = 51.5 / r.max(51.5);
    IVec3::new(
        (p.x as f32 * f) as i32,
        p.y.clamp(0, 220),
        (p.z as f32 * f) as i32,
    )
}

pub(super) fn tree(form: u8) -> Vec<PlantVoxel> {
    let mut rng = 0xbb74195_u32.wrapping_mul(u32::from(form) + 1);
    let mut draw = || {
        rng ^= rng << 13;
        rng ^= rng >> 17;
        rng ^= rng << 5;
        (rng >> 8) as f32 / 16777216.
    };
    let mut leaves = Plant::default();
    let mut wood = Plant::default();
    let warm = form >= 2;
    let (top, skirt, spread, tint) = match form {
        0 => (176, 75, 47., [0.079, 0.192, 0.035]),
        1 => (143, 42, 51., [0.105, 0.198, 0.052]),
        2 => (211, 132, 52., [0.053, 0.151, 0.022]),
        _ => (192, 84, 51., [0.028, 0.119, 0.049]),
    };
    let bark = if warm {
        [0.11, 0.078, 0.034]
    } else {
        [0.13, 0.072, 0.035]
    };
    let lean = draw() * 6.28;
    let trunk = |y: i32| {
        let t = y as f32 / top as f32;
        radial(lean + 0.64 * (t * 6.).sin(), 11. * t * t, y)
    };
    for y in 1..=top {
        let width = 1 + 3 * (top - y) / top + i32::from(y < 26);
        wood.stroke(trunk(y - 1), trunk(y), width, Material::Wood, bark);
    }
    let phi = 2.399963;
    for j in 0..7 {
        let a = j as f32 * phi + draw() * 0.43;
        let length = 10. + draw() * 16.;
        let height = if warm { 46 } else { 19 };
        for k in 0..7 {
            let t = k as f32 / 7.;
            let h = (height as f32 * t) as i32;
            let toe = radial(a, length * (1. - t).powi(2), 2);
            wood.stroke(trunk(h), toe, 1, Material::Wood, bark);
        }
    }
    // Radial limbs compete for space. Long limbs support flatter
    // outer crowns, while the short central branches reach for light.
    for level in 0..3 {
        let count = [10, 12, 9][level];
        let low = [skirt / 2, skirt, skirt + (top - skirt) / 2][level];
        let h = [skirt + 17, top - 23, top][level];
        for j in 0..count {
            let a = lean + (j + level * count) as f32 * phi + 0.38 * draw();
            let start = trunk(low + ((h - low) as f32 * draw() * 0.43) as i32);
            let scallop = 0.94 + 0.06 * (a * 3. + level as f32).sin();
            let reach = spread * scallop * (0.83 + draw() * 0.17) * [0.99, 1., 0.69][level];
            let elbow = start + radial(a + 0.24 * draw(), reach * 0.36, (h - start.y) / 2);
            wood.stroke(start, elbow, 1, Material::Wood, bark);
            let branch = bound(radial(a, reach * 0.78, h - 17 - (draw() * 13.) as i32));
            wood.stroke(elbow, branch, 1, Material::Wood, bark);
            let hue = 0.78 + draw() * 0.41;
            for j in 0..6 {
                let side = a + 1.68 * (draw() - 0.5) + (j as f32 - 3.) * 0.34;
                let tip =
                    bound(branch + radial(side, 8. + 12. * draw(), 7 + (draw() * 16.) as i32));
                wood.stroke(branch, tip, 0, Material::Wood, bark);
                for k in 0..14 {
                    let angle = side + k as f32 * phi + draw() * 0.32;
                    let l = 5. + draw() * 10.;
                    let tuft =
                        bound(tip + radial(angle, l, ((11. - 0.57 * l) * draw()) as i32 - 2));
                    let gain =
                        hue * (0.58 + 0.54 * tuft.y as f32 / top as f32) * (0.82 + 0.34 * draw());
                    let color = tint.map(|v| v * gain);
                    leaves.stroke(
                        tip,
                        tuft,
                        if k % 3 == 0 { 3 } else { 2 },
                        Material::Leaf,
                        color,
                    );
                    if warm && draw() < 0.04 {
                        let cord = IVec3::Y * (7 + (draw() * 27.) as i32);
                        leaves.stroke(
                            tuft,
                            tuft - cord,
                            0,
                            Material::Leaf,
                            color.map(|v| v * 0.61),
                        );
                    }
                }
            }
        }
    }
    leaves.0.extend(wood.0);
    leaves.0
}
