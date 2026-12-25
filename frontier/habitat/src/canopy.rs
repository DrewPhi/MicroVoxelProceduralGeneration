//! Broadleaf crowns for Earth. Each leaf cluster grows from a secondary
//! fork. Insert the trunk and scaffold last so the atlas keeps wood where
//! stems and leaves overlap, exactly as in the collision model.
use super::growth::Plant;
use frontier_world::{vegetation::PlantVoxel, Material};
use glam::IVec3;

pub fn grow(form: usize) -> Vec<PlantVoxel> {
    let wide = form >= 45;
    let key = form;
    let form = if wide { [2, 3, 4][form - 45] } else { form };
    let (height, mut width, skirt, lean, color) = match form {
        2 => (177, 32., 78, 3., [0.075, 0.185, 0.041]), // wet, tall canopy
        3 => (137, 30., 39, -5., [0.055, 0.146, 0.048]),
        4 => (206, 33., 115, -3., [0.033, 0.138, 0.052]), // humid evergreen
        8 => (94, 31., 51, 6., [0.163, 0.189, 0.049]),    // savanna umbrella
        5 => (108, 29., 35, 4., [0.154, 0.221, 0.043]),
        _ => (77, 24., 17, 6., [0.129, 0.168, 0.049]),
    };
    // Older trees branch farther outward. Keep every spray inside
    // both the native habitat cell and the sun projection footprint.
    if wide {
        width = if form == 3 { 49. } else { 51. };
    }
    let mut random = 0x159bca9u32 ^ (key as u32 * 131);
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
    let branches = if wide {
        74
    } else {
        match form {
            4 => 46,
            2 | 3 => 34,
            8 => 19,
            _ => 28,
        }
    };
    for i in 0..branches {
        let t = i as f32 / branches as f32;
        let root = stem(skirt + ((height - skirt - 12) as f32 * t) as i32);
        let angle = 2.39996 * i as f32 + 0.38 * draw();
        let reach = if form == 8 {
            width * (0.56 + 0.44 * draw())
        } else if wide {
            // Mature, light-limited branches spread out in the lower
            // storey. Sunlit leaders above them still narrow to a dome.
            let asymmetry = 0.94 + 0.06 * (3. * angle + lean).cos();
            width * (0.79 + 0.21 * draw()) * asymmetry * (1. - 1.27 * (t - 0.34).powi(2))
        } else if form == 4 {
            // Tall evergreen scaffolds spread above competing crowns.
            width * (0.72 + 0.28 * draw()) * (1. - 1.32 * (t - 0.44).powi(2))
        } else {
            width * (0.65 + 0.33 * draw()) * (1. - (t - 0.3).powi(2) * 1.7)
        };
        let rise = if form == 8 {
            height - root.y - (reach * 0.24) as i32
        } else if form == 4 {
            (height - root.y).min(23 + (draw() * 23.) as i32)
        } else {
            (height - root.y).min(12 + (draw() * 24.) as i32)
        };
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
                // The bud can grow to the last rotatable cell. Keep
                // the complete leaf brush inside the atlas on both axes.
                let end = if wide {
                    let r = (end.x as f32).hypot(end.z as f32);
                    let f = 51. / r.max(51.);
                    IVec3::new(
                        (end.x as f32 * f) as i32,
                        end.y.clamp(0, 220),
                        (end.z as f32 * f) as i32,
                    )
                } else {
                    end.clamp(IVec3::new(-36, 0, -36), IVec3::new(36, 223, 36))
                };
                leaves.stroke(
                    tip,
                    end,
                    if matches!(form, 2..=4) && k % 3 == 0 {
                        3
                    } else {
                        2
                    },
                    Material::Leaf,
                    color.map(|v| v * tint * (0.78 + 0.36 * draw())),
                );
            }
        }
    }
    if matches!(form, 2 | 3 | 4 | 5) {
        // Young stems and ferns occupy gaps below the dominant crown.
        // Each spray begins at a stem, each stem at the same root.
        let count = if form == 4 { 9 } else { 4 };
        for j in 0..count {
            let angle = 2.39996 * j as f32 + draw() * 0.48;
            let length = 12. + 12. * draw();
            let root = stem(2);
            let base = IVec3::new(
                (length * angle.cos()) as i32,
                5,
                (length * angle.sin()) as i32,
            );
            let tip = base + IVec3::Y * (8 + (draw() * 24.) as i32);
            wood.stroke(root, base, 0, Material::Wood, bark);
            wood.stroke(base, tip, 0, Material::Wood, bark);
            for k in 0..14 {
                let a = k as f32 * 2.39996 + angle;
                let start = tip - IVec3::Y * (k / 2);
                let l = 4. + draw() * 9.;
                let leaf =
                    start + IVec3::new((l * a.cos()) as i32, 5 - (k / 2), (l * a.sin()) as i32);
                leaves.stroke(
                    start,
                    leaf,
                    1,
                    Material::Leaf,
                    color.map(|v| v * (0.61 + draw() * 0.45)),
                );
            }
        }
    }
    if form == 4 {
        // Buttresses support the emergent crown. A second fan of
        // shade-tolerant shoots occupies the open space below the canopy.
        for k in 0..9 {
            let a = k as f32 * 2.39996;
            let radial = |r: f32, h| IVec3::new((r * a.cos()) as i32, h, (r * a.sin()) as i32);
            let root = radial(13. + draw() * 6., 0);
            wood.stroke(stem(23), root, 1, Material::Wood, bark);
            for j in 0..6 {
                let b = a + j as f32 * 1.047;
                let reach = 6. + draw() * 8.;
                let tip = root
                    + IVec3::new(
                        (reach * b.cos()) as i32,
                        6 + (draw() * 10.) as i32,
                        (reach * b.sin()) as i32,
                    );
                leaves.stroke(root, tip, 1, Material::Leaf, [0.043, 0.142, 0.039]);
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

// Stems share a root stool but divide the available light between them.
// Occupancy and shade come from the branches themselves, including the
// openings between leaders. The crown stays within the 59-cell sun bound.
pub fn coppice(wet: bool) -> Vec<PlantVoxel> {
    let mut state = if wet { 0x1c9e761u32 } else { 0x72df192u32 };
    let mut draw = || {
        state ^= state << 13;
        state ^= state >> 17;
        state ^= state << 5;
        (state >> 8) as f32 / 16777216.
    };
    let mut leaves = Plant::default();
    let mut wood = Plant::default();
    let bark = [0.082, 0.048, 0.019];
    let leaf = if wet {
        [0.042, 0.145, 0.037]
    } else {
        [0.091, 0.184, 0.039]
    };
    let count = if wet { 9 } else { 7 };
    let radial = |angle: f32, length: f32, y: i32| {
        IVec3::new(
            (angle.cos() * length).round() as i32,
            y,
            (angle.sin() * length).round() as i32,
        )
    };
    let bounded = |p: IVec3| {
        let r = (p.x as f32).hypot(p.z as f32);
        let s = 51. / r.max(51.);
        IVec3::new(
            (p.x as f32 * s) as i32,
            p.y.min(220),
            (p.z as f32 * s) as i32,
        )
    };
    for j in 0..count {
        let heading = j as f32 * 2.39996 + draw() * 0.65;
        let reach = if j == 0 { 7. } else { 29. + draw() * 13. };
        let height = if j == 0 {
            if wet {
                197
            } else {
                149
            }
        } else {
            (if wet { 91 } else { 53 }) + (draw() * 66.) as i32
        };
        let stem = |t: f32| {
            radial(
                heading + 0.21 * (6. * t).sin(),
                reach * t * (1.8 - 0.8 * t),
                (t * height as f32).round() as i32,
            )
        };
        let mut last = IVec3::ZERO;
        for k in 1..=19 {
            let joint = stem(k as f32 / 19.);
            wood.stroke(
                last,
                joint,
                if k < 4 {
                    2
                } else if k < 14 {
                    1
                } else {
                    0
                },
                Material::Wood,
                bark,
            );
            last = joint;
        }
        for layer in 0..12 {
            let t = layer as f32 / 12.;
            // The analytic curve and the rasterized 19-segment stem
            // can round to different cells. Join the branch to a known
            // trunk sample so cutting the stem also releases this limb.
            let along = 0.49 + 0.48 * t;
            let base = stem(along);
            if super::super::field::earth::enabled() {
                let anchor = stem((19. * along).round() / 19.);
                wood.stroke(anchor, base, 0, Material::Wood, bark);
            }
            let a = heading + layer as f32 * 2.39996 + draw() * 0.6;
            let l = (17. + draw() * 14.) * (1. - 0.51 * t * t);
            let joint = bounded(base + radial(a, l * 0.62, 3 + (9. * draw()) as i32));
            wood.stroke(base, joint, 0, Material::Wood, bark);
            let tint = (0.8 + 0.43 * draw()) * (0.63 + 0.41 * t);
            for side in [-1., 0., 1.] {
                let fork = a + side * 0.86;
                let tip = bounded(joint + radial(fork, l * 0.52, 4 + (7. * draw()) as i32));
                wood.stroke(joint, tip, 0, Material::Wood, bark);
                for bud in 0..7 {
                    let end = bounded(
                        tip + radial(
                            fork + bud as f32 * 2.4,
                            4. + 4. * draw(),
                            (11. * draw()) as i32 - 5,
                        ),
                    );
                    let color = leaf.map(|v| v * tint * (0.81 + 0.33 * draw()));
                    leaves.stroke(
                        tip,
                        end,
                        if bud % 3 == 0 { 3 } else { 2 },
                        Material::Leaf,
                        color,
                    );
                }
            }
        }
    }
    leaves.0.extend(wood.0);
    leaves.0
}
