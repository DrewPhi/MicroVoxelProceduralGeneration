//! Two-legged explorer. Geometry is generated at the same pitch as the world.
//! Local +X faces forward, +Z is the wearer's right.
use super::anatomy::{hash, mix, pt, tone, Paint, S};
use super::{Chain, ChainMotion, Limb, Morphology, Part, Rig, V};

const TROUSERS: u32 = 0x37465b;
const BOOT: u32 = 0x663f30;
const SOLE: u32 = 0x251d26;

struct Outfit {
    shell: u32,
    trim: u32,
    skin: u32,
    hair: u32,
}

impl Outfit {
    fn new(m: Morphology) -> Self {
        // Keep the small silhouette readable by pairing a bright shell
        // with contrasting cuffs and collar.
        let (shell, trim) = match (m.pattern * 5.) as usize {
            0 => (0xb94436, 0xf8ca79),
            1 => (0x288483, 0xf3a642),
            2 => (0xf09531, 0x204f64),
            3 => (0x4766a9, 0xe55936),
            _ => (0x82659e, 0x80c9c9),
        };
        Self {
            shell,
            trim,
            skin: mix(0xffdaaf, 0x905339, m.pigment),
            hair: mix(0xb66b36, 0x211720, m.pigment),
        }
    }
}

// Loft in Y using the same solid-section generator as the quadrupeds.
// The first two axes exchange places, leaving the sagittal plane intact.
fn torso(seed: u32, m: Morphology, outfit: &Outfit, shoulder: i32) -> Part {
    let mut p = Paint::default();
    let hip = 2.46 + 0.72 * m.bulk;
    let waist = 1.9 + 0.87 * m.bulk;
    let rib = 2.54 + 0.80 * m.muscle;
    let depth = 1.58 + 0.83 * m.bulk;
    let yoke = 2.9 + 0.68 * m.build;
    p.loft(
        &[
            (-1, 1.65, -1.68, hip),
            (0, 1.7, -1.86, hip),
            (2, 1.5, -1.73, waist),
            (shoulder - 2, depth + 0.35, -depth, rib),
            (shoulder, depth + 0.08, -depth, yoke),
            (shoulder + 1, 1.65, -1.88, 2.25),
        ],
        |y, x, z| {
            if y < 0 {
                TROUSERS
            } else if y == 0 {
                if x > 0 && z == 0 {
                    0xe4b765
                } else {
                    0x543933
                }
            } else if y > shoulder {
                outfit.trim
            } else if x > 0 && z == 0 {
                if y >= shoulder - 1 {
                    outfit.trim
                } else {
                    0x4a3840
                }
            } else if x > 0 && y == shoulder - 1 && z > 0 {
                0xffedbc
            } else if y <= 1 || z >= 3 {
                tone(outfit.shell, -25)
            } else {
                outfit.shell
            }
        },
    );
    for side in [-1, 1] {
        // Belt pouch and the raised back of a folded hood.
        p.put(0, 0, side * 3, BOOT);
        p.put(shoulder + 1, -2, side, outfit.trim);
        p.put(shoulder, -2, side, tone(outfit.trim, -16));
    }
    p.put(shoulder + 1, -2, 0, outfit.trim);
    p.put(shoulder + 1, 2, 0, outfit.trim);
    let mut part = p.finish("Hiking jacket", seed, 685.);
    for cell in &mut part.cells {
        cell.center = V::new(cell.center.y, cell.center.x, cell.center.z);
    }
    part
}

fn head(seed: u32, m: Morphology, o: &Outfit, shoulder: i32) -> Chain {
    let mut neck = Paint::default();
    for z in -1..=1 {
        neck.put(0, 0, z, tone(o.skin, -14));
    }
    let mut face = Paint::default();
    let fringe = if hash(seed ^ 131) & 1 == 0 { 1 } else { -1 };
    let cut = if m.ornament > 0.38 { -1 } else { 0 };
    for y in -2..=2 {
        for x in -2i32..=2 {
            for z in -2i32..=2 {
                let side = z.abs();
                if x.abs() == 2 && side == 2
                    || (y == -2 && (x < -1 || side == 2))
                    || (y == 2 && x * x + z * z > 5)
                {
                    continue;
                }
                let c = if y == 2
                    || x == -2 && y >= cut
                    || (x < 0 && side == 2 && y >= 0)
                    || (x == 2 && y == 1 && z == fringe)
                {
                    tone(o.hair, if y == 2 { 14 } else { 0 })
                } else if x == 2 && y == 0 && side == 1 {
                    0x1e1a22
                } else if y == -2 {
                    tone(o.skin, -18)
                } else {
                    o.skin
                };
                face.put(x, y, z, c);
            }
        }
    }
    for side in [-1, 1] {
        face.put(1, 1, side * 2, o.hair);
        face.put(0, 1, side * 2, o.hair);
        face.put(0, 0, side * 2, tone(o.skin, -14));
    }
    // Small asymmetric crest, grown out of the hairline.
    if m.pattern > 0.34 {
        for x in 0..=1 {
            for z in [0, fringe] {
                face.put(x, 3, z, tone(o.hair, 19));
            }
        }
    }
    Chain {
        socket: pt(0., shoulder as f64 + 0.8, 0.),
        motion: ChainMotion::Gaze,
        stiffness: 610.,
        links: vec![
            (neck.finish("Neck", seed, 560.), pt(0., 0.9, 0.)),
            (face.finish("Head", seed, 306.), pt(0.24, 2.72, 0.)),
        ],
    }
}

fn leg_segment(seed: u32, n: i32, thigh: bool, m: Morphology, side: i32) -> Part {
    let mut p = Paint::default();
    for i in 0..n {
        let t = i as f64 / (n - 1) as f64;
        let wide = if thigh {
            t < 0.33 + 0.56 * m.muscle
        } else {
            i == 1 || (i == 2 && m.bulk > 0.55)
        };
        for x in -1i32..=1 {
            for z in -1i32..=1 {
                // The last shin voxel sits inside the boot. A broad cap
                // there can protrude through the sole on a tilted shin.
                if !thigh && i == n - 1 && (x != 0 || z != 0) {
                    continue;
                }
                if !wide && x * z != 0 {
                    continue;
                }
                let c = if !thigh && i >= n - 2 {
                    if i == n - 2 {
                        0x936042
                    } else {
                        BOOT
                    }
                } else if x == 1 && ((thigh && i == n - 1) || (!thigh && i == 0)) {
                    0x263242
                } else if thigh && z == side && i > 0 && i < 4 {
                    0x50637a
                } else {
                    tone(TROUSERS, if x < 0 { -11 } else { 0 })
                };
                p.put(x, -i, z, c);
            }
        }
    }
    let mut part = p.finish(
        if thigh { "Thigh" } else { "Shin" },
        seed,
        if thigh { 625. } else { 462. },
    );
    for b in &mut part.cells {
        b.center.y -= 0.5 * S;
    }
    part
}

fn boot(seed: u32) -> Part {
    let mut p = Paint::default();
    for z in 0..=1 {
        for x in -1..=2 {
            p.put(x, 0, z, SOLE);
            p.put(x, 1, z, if x == 2 || x == -1 { BOOT } else { 0x99623e });
        }
    }
    let mut part = p.finish("Boot", seed, 322.);
    for b in &mut part.cells {
        b.center.z -= S * 0.5;
    }
    part
}

fn arm(seed: u32, m: Morphology, o: &Outfit, side: i32, shoulder: i32) -> Chain {
    // Chain poses are at distal joints, so each solid link extends back
    // up to its parent. The offset in the forearm builds in elbow flexion.
    let mut sleeve = Paint::default();
    let mut cuff = Paint::default();
    let mut hand = Paint::default();
    for z in 0..=1 {
        for y in 0..5 {
            for x in 0..=1 {
                let c = match y {
                    0 => o.trim,
                    3 => 0xffebbd,
                    _ => o.shell,
                };
                sleeve.put(x, y, z, c);
            }
            if y > 1 && (m.muscle > 0.44 || y == 4) {
                sleeve.put(-1, y, z, tone(o.shell, -18));
            }
        }
        for y in 0..4 {
            let offset = if y >= 2 { -1 } else { 0 };
            for x in offset..=offset + 1 {
                cuff.put(x, y, z, if y == 0 { o.trim } else { tone(o.shell, -12) });
            }
        }
        hand.put(0, 0, z, BOOT);
        hand.put(0, 1, z, 0x543637);
        hand.put(1, 0, z, 0x7f5134);
    }
    let finish = |p: Paint, name: &str, shift: f64, density: f64| {
        let mut part = p.finish(name, seed, density);
        for b in &mut part.cells {
            b.center += pt(shift, 0.42, -0.5);
        }
        part
    };
    let s = side as f64;
    let width = 3.14 + 0.53 * m.build;
    Chain {
        socket: pt(0., shoulder as f64 - 0.2, width * s),
        stiffness: 440.,
        motion: ChainMotion::ArmSwing,
        links: vec![
            (
                finish(sleeve, "Upper arm", -0.18, 492.),
                pt(-0.59, -4.8, 0.23 * s),
            ),
            (
                finish(cuff, "Forearm", -0.56, 438.),
                pt(1.18, -3.83, -0.06 * s),
            ),
            (
                finish(hand, "Glove", -0.35, 348.),
                pt(0.36, -1.63, -0.16 * s),
            ),
        ],
    }
}

/// Build a player-scale explorer from a persistent individual seed.
pub fn rig(seed: u32) -> Rig {
    let m = Morphology::from_seed(seed);
    let outfit = Outfit::new(m);
    let shoulder = if m.stature < 0.32 { 6 } else { 7 };
    let thigh = if m.stature > 0.74 { 8 } else { 7 };
    let shin = if m.stature < 0.28 { 6 } else { 7 };
    let length = (thigh + shin) as f64;
    // Hip centre is one cell below the controller origin and the sole
    // centre is half a cell above ground. Leave enough flexion to keep a
    // definite knee pole in stance. Walking shortens dynamically.
    let clearance = length + 1.32;
    let mut limbs = vec![];
    let mut chains = vec![head(seed, m, &outfit, shoulder)];
    let hip = 1.48 + 0.21 * m.build;
    for (group, side) in [1, -1].into_iter().enumerate() {
        let z = side as f64 * hip;
        limbs.push(Limb {
            socket: pt(0., -1., z),
            reach: [thigh as f64 * S, shin as f64 * S],
            flexion: [0., 156f64.to_radians()],
            pole: V::X,
            rest: pt(0., 0.5 - clearance, z * 1.05),
            group,
            force_limit: 1900. + 800. * m.muscle,
            pieces: [
                leg_segment(seed, thigh, true, m, side),
                leg_segment(seed, shin, false, m, side),
                boot(seed),
            ],
        });
        chains.push(arm(seed, m, &outfit, side, shoulder));
    }
    Rig {
        pitch: S,
        trunk: torso(seed, m, &outfit, shoulder),
        limbs,
        chains,
        clearance: clearance * S,
        stride: length * 0.60 * S,
        lift: 2.20 * S,
        swing_seconds: 0.31,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{locomotion::biped::arm_goal, Animal, Drive, Foot, Pose, Terrain, Q};

    /// Separating axis check between the actual posed cubes of two links.
    /// Rest-pose alone misses sleeve gaps when the shoulder accelerates.
    fn joined(a: &Part, p: Pose, b: &Part, q: Pose) -> bool {
        let r = p.orientation.inverse() * q.orientation;
        let axes = V::AXES.map(|axis| r * axis);
        let normals = V::AXES.into_iter().chain(axes).chain(
            V::AXES
                .into_iter()
                .flat_map(|x| axes.map(move |y| x.cross(y))),
        );
        let intervals = normals
            .map(|n| {
                let width =
                    0.5 * S * (n.abs().element_sum() + (r.inverse() * n).abs().element_sum());
                (n, width + 1e-10)
            })
            .collect::<Vec<_>>();
        let offset = p.orientation.inverse() * (q.at - p.at);
        b.cells.iter().any(|v| {
            let center = offset + r * v.center;
            a.cells.iter().any(|u| {
                let d = u.center - center;
                d.length_squared() <= 3. * S * S
                    && intervals.iter().all(|&(n, w)| d.dot(n).abs() <= w)
            })
        })
    }

    #[test]
    fn arms_stay_attached_and_counter_swing_while_walking() {
        use frontier_world::{Cell, Material, VoxelGrid};
        struct Floor;
        impl Terrain for Floor {
            fn grid(&self) -> VoxelGrid {
                VoxelGrid::DEFAULT
            }
            fn material(&self, c: Cell) -> Material {
                if c.y < 0 {
                    Material::Sand
                } else {
                    Material::Air
                }
            }
        }
        for (seed, speed) in [(0, 1.15), (68, 1.15), (179, 0.58), (u32::MAX, 0.92)] {
            let r = rig(seed);
            let mut a = Animal::new(r.clone(), V::Y * r.clearance).unwrap();
            let parts = r.parts().collect::<Vec<_>>();
            let mut poses = vec![];
            let mut gaps = vec![0; parts.len()];
            let mut feet2 = 0.;
            let mut hands2 = 0.;
            let mut cross = 0.;
            for t in 0..480 {
                a.step(
                    &Floor,
                    Drive {
                        velocity: V::X * speed,
                        ..Drive::default()
                    },
                );
                if t % 4 != 0 {
                    continue;
                }
                a.poses_into(&mut poses);
                let forward = a.body().orientation * V::X;
                let legs = (a.feet()[0].at - a.feet()[1].at).dot(forward);
                let left = poses.len() - 1;
                let right = left - r.chains[2].links.len();
                let arms = (poses[left].at - poses[right].at).dot(forward);
                feet2 += legs * legs;
                hands2 += arms * arms;
                cross += legs * arms;
                let mut i = 1 + 3 * r.limbs.len();
                for c in &r.chains {
                    let mut parent = 0;
                    for _ in &c.links {
                        if !joined(parts[parent], poses[parent], parts[i], poses[i]) {
                            gaps[i] += 1;
                        }
                        parent = i;
                        i += 1;
                    }
                }
            }
            assert!(
                gaps.iter().all(|&n| n == 0),
                "seed {seed}, gaps by part {gaps:?}"
            );
            // A disconnected or idle shoulder motor may still look right
            // in isolated frames. Measure synchrony over the whole walk.
            let phase = cross / (feet2 * hands2).sqrt();
            let ratio = (hands2 / feet2).sqrt();
            assert!(
                phase > 0.75 && (0.5..1.5).contains(&ratio),
                "seed {seed}, counter-swing correlation {phase:.2}, amplitude ratio {ratio:.2}"
            );
        }
    }

    #[test]
    fn different_frames_keep_their_feet_planted_and_knees_bent() {
        let mut shortest = f64::INFINITY;
        let mut tallest = 0_f64;
        let mut lightest = f64::INFINITY;
        let mut heaviest = 0_f64;
        for seed in (0..64).chain([68, u32::MAX]) {
            let r = rig(seed);
            let a = Animal::new(r.clone(), V::Y * r.clearance).unwrap();
            assert_eq!(r.limbs.len(), 2);
            assert_eq!(r.chains.len(), 3);
            for (leg, foot) in r.limbs.iter().zip(a.feet()) {
                assert!((foot.at.y - S * 0.5).abs() < 1e-9);
                assert!((leg.rest - leg.socket).length() < leg.max_length());
                assert!(leg.knee(leg.socket, leg.rest, Q::IDENTITY).x > 0.);
                assert!(leg.force_limit > a.mass() * 9.81);
            }
            let parts = a.poses();
            let top = r
                .parts()
                .zip(&parts)
                .map(|(part, p)| {
                    part.cells
                        .iter()
                        .map(|b| p.point(b.center).y + S * 0.5)
                        .fold(f64::NEG_INFINITY, f64::max)
                })
                .fold(f64::NEG_INFINITY, f64::max);
            shortest = shortest.min(top);
            tallest = tallest.max(top);
            heaviest = heaviest.max(a.mass());
            lightest = lightest.min(a.mass());
        }
        assert!(shortest > 1.45 && tallest < 2.1 && tallest - shortest >= S * 2.);
        assert!(lightest > 35. && heaviest < 120. && heaviest - lightest > 5.);
    }

    #[test]
    fn arms_respond_to_actual_feet_in_the_wearers_frame() {
        let r = rig(68);
        let a = Animal::new(r.clone(), V::Y * r.clearance).unwrap();
        let mut feet = a.feet().to_vec();
        let mut body = a.body();
        let goal = |arm: &Chain, feet: &[Foot], body: Pose| {
            arm_goal(&r, feet, body, arm, 0, arm.links[0].1)
        };
        let right = &r.chains[1];
        let left = &r.chains[2];
        let rest = right.links[0].1;
        assert!((goal(right, &feet, body) - rest).length() < 1e-9);
        feet[0].at.x += r.stride * 0.4;
        feet[1].at.x -= r.stride * 0.4;
        let back = goal(right, &feet, body);
        assert!(back.x < rest.x && goal(left, &feet, body).x > 0.);
        assert!((back.length() - rest.length()).abs() < 1e-9);
        body.orientation = Q::from_rotation_y(1.5);
        for f in &mut feet {
            f.at = body.point(f.at - body.at);
        }
        assert!((goal(right, &feet, body) - back).length() < 1e-9);
    }
}
