//! Seeded anatomy. Build body-local cell sets once, then let the
//! contact controller drive them without knowledge of the species.
use super::anatomy::{hash, mix, pt, tone, Paint, S};
use super::*;

const BLACK: u32 = 0x241b21;
const WHITE: u32 = 0xffedd2;

fn bone(name: &str, n: usize, seed: u32, start: f64, paint: impl Fn(usize) -> u32) -> Part {
    let mut p = Paint::default();
    for i in 0..n {
        p.put(0, -(i as i32), 0, paint(i))
    }
    let mut part = p.finish(name, seed, 420.);
    for b in &mut part.cells {
        b.center.y -= S * start;
    }
    part
}
fn foot(name: &str, color: u32) -> Part {
    Part {
        name: name.into(),
        density: 440.,
        cells: vec![Block {
            center: V::ZERO,
            rgb: color,
        }],
    }
}
// A tapered shoulder or haunch rides the proximal segment. The last
// block stays narrow to expose the bending joint.
fn upper_leg(n: usize, front: bool, side: f64, seed: u32, fur: u32) -> Part {
    let mut p = Paint::default();
    let outside = side as i32;
    for j in 0..n as i32 {
        let y = -j;
        let shade = tone(fur, if j == 0 { 6 } else { -8 * j });
        p.put(0, y, 0, shade);
        let outside_edge = if front { 1 } else { -1 };
        if j < n as i32 - 2 && (!front || n > 3) {
            p.put(outside_edge, y, 0, shade)
        }
        if j == 0 || (!front && j < n as i32 - 2) {
            p.put(-outside_edge, y, 0, shade)
        }
        if !front && j < n as i32 - 3 {
            p.put(0, y, outside, shade)
        }
    }
    let mut part = p.finish(if front { "Shoulder" } else { "Haunch" }, seed, 340.);
    for b in &mut part.cells {
        b.center.y -= S * 0.5;
    }
    part
}
struct Frame {
    // Offsets in whole cells keep joints on the generated coat at every size.
    front: i32,
    rear: i32,
    leg: i32,
}
impl Frame {
    fn from_traits(m: Morphology) -> Self {
        Self {
            front: ((m.stature - 0.5) * 3.).round() as i32,
            rear: ((0.55 * m.stature + 0.45 * m.build - 0.5) * 3.).round() as i32,
            leg: ((m.stature - 0.5) * 2.8).round() as i32,
        }
    }
}

fn quadruped_legs(seed: u32, is_deer: bool, fur: u32, clearance: f64, frame: &Frame) -> Vec<Limb> {
    let mut legs = vec![];
    for (i, (front, side)) in [(true, 1.), (true, -1.), (false, 1.), (false, -1.)]
        .into_iter()
        .enumerate()
    {
        let mount = if is_deer { 5.5 } else { 3.65 };
        let x = if front {
            mount + frame.front as f64
        } else {
            -mount - frame.rear as f64
        };
        let z = if is_deer { 2.1 } else { 1.78 };
        let (a, b) = if is_deer { (5, 6) } else { (3, 3) };
        let b = (b + frame.leg) as usize;
        let upper = upper_leg(a, front, side, seed, fur);
        // Divide the half-cell overlap between knee and paw to cover
        // both seams as the leg flexes.
        let lower = bone("Lower leg", b, seed, 0.25, |j| {
            if is_deer {
                if j == b - 1 {
                    0x513025
                } else {
                    mix(fur, 0xeaaf78, 0.28)
                }
            } else if j == 0 {
                0x7d321c
            } else {
                0x392328
            }
        });
        legs.push(Limb {
            socket: pt(
                x + if front { 0.4 } else { 0. },
                if is_deer { -0.22 } else { 0.16 },
                z * side,
            ),
            reach: [a as f64 * S, b as f64 * S],
            flexion: [0., 166_f64.to_radians()],
            pole: if front { -V::X } else { V::X },
            rest: pt(
                x + if front { 0.25 } else { -0.25 },
                0.5 - clearance,
                side * (z + if is_deer { 0.8 } else { 0.36 }),
            ),
            group: [0, 1, 1, 0][i],
            force_limit: if is_deer { 625. } else { 260. },
            pieces: [
                upper,
                lower,
                foot(if is_deer { "Hoof" } else { "Paw" }, BLACK),
            ],
        });
    }
    legs
}

pub fn fox(seed: u32) -> Rig {
    let m = Morphology::from_seed(seed);
    let mut frame = Frame::from_traits(m);
    // Even the shortest fox needs room between its haunch and flank.
    frame.rear = frame.rear.max(0);
    let (fore, aft) = (frame.front, frame.rear);
    let fur = if m.pigment < 0.55 {
        mix(0x4b3840, 0xe25519, m.pigment / 0.55)
    } else {
        mix(0xe25519, 0xf9b566, (m.pigment - 0.55) / 0.45)
    };
    let dark = mix(fur, 0x422529, 0.24);
    let sun = mix(fur, 0xffb265, 0.28);
    let mut body = Paint::default();
    // Sloping rump, high flank behind the ribs, deep russet chest and bib.
    let winter = 0.9 * (m.bulk - 0.34);
    let build = 0.68 * (m.muscle - 0.5);
    body.loft(
        &[
            (-5 - aft, 1.48, -1.24, 1.55),
            (-4 - aft, 2.41 + winter, -2.1, 2.42 + build),
            (-3 - aft, 2.54 + winter, -1.78, 2.41 + build),
            (-1, 1.96, -1.19, 1.65 + 0.5 * winter),
            (0, 1.97, -1.54, 1.8),
            (2, 2.28, -2.15 - winter, 2.34 + winter),
            (3, 2.83 + build, -2.48, 2.47 + build),
            (5 + fore, 3.30 + build, -1.88, 2.05),
            (6 + fore, 1.75, -0.35, 1.14),
        ],
        |x, y, z| {
            if (x >= 0 && y <= -2) || (x >= 4 + fore && y <= -1) || (x >= 5 + fore && y <= 0) {
                WHITE
            } else if y >= 1 && z <= i32::from(m.pattern > 0.7) && x < 3 {
                dark
            } else if y == -1 && (-1..=3).contains(&x) {
                mix(fur, WHITE, if x < 2 { 0.16 } else { 0.4 })
            } else if y > 0 {
                sun
            } else if y < 0 {
                dark
            } else {
                fur
            }
        },
    );
    let mut ruff = Paint::default();
    ruff.loft(
        &[
            (-1, 1.58, -1.65, 1.9),
            (0, 1.86 + winter, -2.75 - winter, 2.4 + winter),
            (1, 1.48, -2.15, 1.7),
        ],
        |x, y, z| {
            if y < 0 || (x >= 0 && y == 0 && z < 2) {
                WHITE
            } else {
                fur
            }
        },
    );
    let mut head = Paint::default();
    head.loft(
        &[
            (-1, 1.35, -0.88, 1.75),
            (0, 1.8, -1.55, 2.7),
            (1, 1.56, -1.43, 2.4),
            (2, 0.4, -1.1, 1.15),
        ],
        |x, y, z| {
            if y < 0 {
                WHITE
            } else if x == 1 && y == 0 && z == 2 {
                BLACK
            } else {
                fur
            }
        },
    );
    for side in [-1, 1] {
        head.put(0, -1, 2 * side, WHITE);
        head.put(0, 1, 2 * side, fur);
        head.put(1, -1, 2 * side, WHITE);
        head.put(1, 1, 2 * side, sun);
        head.put(0, 2, side, fur);
        head.put(0, 2, side * 2, 0x542b23);
        head.put(0, 3, side * 2, BLACK);
        if m.build < 0.34 {
            head.put(0, 4, side * 2, BLACK);
        }
        head.put(1, 2, side * 2, 0xffb187);
        head.put(2, -1, side, WHITE);
    }
    head.put(2, 0, 0, fur);
    head.put(2, -1, 0, WHITE);
    let nose = 3 + i32::from(m.maturity > 0.73);
    if nose > 3 {
        head.put(3, 0, 0, fur);
    }
    head.put(nose, 0, 0, BLACK);
    let look = Chain {
        socket: pt(3.8 + fore as f64, 0.6, 0.),
        stiffness: 420.,
        motion: ChainMotion::Gaze,
        links: vec![
            (ruff.finish("Ruff", seed, 270.), pt(1.1, 0.73, 0.)),
            (head.finish("Mask", seed, 260.), pt(1.6, 0.85, 0.)),
        ],
    };
    let mut brush = vec![];
    let count = 8 + (3. * m.stature + m.pattern).floor() as i32;
    for i in 0..count {
        let mut ring = Paint::default();
        let radius2 = match i {
            _ if i == count - 1 => 0,
            0 | 1 => 1,
            _ if i == count - 2 => 1,
            _ if (i - count / 2).abs() <= (2.5 * m.bulk).round() as i32 => 4,
            _ => 2,
        };
        for y in -2..=2 {
            for z in -2..=2 {
                if y * y + z * z <= radius2 {
                    let tip = i >= count - 2
                        || i == count - 3 && y < 1
                        || i == count - 4 && m.pattern > 0.73;
                    ring.put(
                        0,
                        y,
                        z,
                        if tip {
                            WHITE
                        } else if y > 0 {
                            sun
                        } else if y < 0 {
                            dark
                        } else {
                            fur
                        },
                    );
                }
            }
        }
        brush.push((
            ring.finish("Brush", seed ^ i as u32, 88.),
            pt(-0.96, -0.53 + 0.083 * i as f64, 0.),
        ));
    }
    let clearance = 5.7 + frame.leg as f64;
    m.condition(Rig {
        pitch: S,
        trunk: body.finish("Red coat", seed, 375.),
        limbs: quadruped_legs(seed, false, fur, clearance, &frame),
        chains: vec![
            look,
            Chain {
                socket: pt(-5. - aft as f64, 0.45, 0.),
                links: brush,
                stiffness: 135.,
                motion: ChainMotion::Follow,
            },
        ],
        clearance: clearance * S,
        stride: 3.9 * S * (clearance / 5.7).sqrt(),
        lift: 2.05 * S,
        swing_seconds: 0.18,
    })
}

// A pair grows from the same developmental state. Beam, brow tine,
// upright tines and end fork advance one lattice face at a time. Small
// differences in terminal growth are independent for each side.
fn antler(head: &mut Paint, seed: u32, side: i32, m: Morphology) {
    let growth = m.ornament - 0.20;
    if growth <= 0. {
        return;
    }
    let sections = (1. + 9. * growth).round().min(5.) as i32;
    let side_seed = hash(seed ^ if side < 0 { 0x6aa5 } else { 0xe533 });
    let root = mix(0x6f4025, 0x9d673c, m.pigment);
    let tip = 0xf6d39a;
    head.put(0, 2, side, root);
    head.put(0, 3, side, root);
    // A young spike. Brow tines and branching appear with later growth.
    if sections == 1 {
        head.put(0, 4, side, tip);
        return;
    }
    let mut z = 1;
    for i in 0..sections {
        let (x, y) = (-i, 3 + i);
        let bark = mix(root, 0xc59364, i as f64 / sections as f64);
        if i < 2 || m.build > 0.55 || i % 2 == 0 {
            z += 1;
        }
        head.put(x, y, side * z, bark);
        head.put(x - 1, y, side * z, bark);
        head.put(x - 1, y + 1, side * z, bark);
        if i == 0 || (i % 2 == 1 && i + 1 < sections) {
            let branch_x = if i == 0 { 1 } else { x };
            let branch_y = if i == 0 { y } else { y + 1 };
            let height = 2 + (hash(side_seed ^ (i as u32)) % 2) as i32 + i32::from(growth > 0.45);
            for h in 0..height {
                head.put(
                    branch_x,
                    branch_y + h,
                    side * z,
                    if h + 1 == height { tip } else { 0xc79360 },
                );
            }
        }
    }
    let height = 1 + (side_seed % 2) as i32;
    for dy in 1..=height {
        head.put(
            -sections,
            3 + sections + dy,
            side * z,
            if dy == height { tip } else { 0xc79360 },
        );
    }
}

pub fn deer(seed: u32) -> Rig {
    let m = Morphology::from_seed(seed);
    let frame = Frame::from_traits(m);
    let (fore, aft) = (frame.front, frame.rear);
    let fur = mix(0x663c2c, 0xdf9958, m.pigment);
    let saddle = mix(fur, 0x47231e, 0.39);
    let flank = mix(fur, 0xf4bd82, 0.35);
    let mut hide = Paint::default();
    let flank_width = (m.bulk - 0.5) * 0.95;
    let shoulder = (m.muscle - 0.5) * 1.15;
    let height = (m.stature - 0.5) * 1.3;
    // Change croup and shoulder spacing with the frame. Keep each leg
    // socket inside the hide and a tuck behind the deepest ribs.
    hide.loft(
        &[
            (-8 - aft, 1.64, -1.33, 1.8 + flank_width * 0.45),
            (-6 - aft, 3.68 + height, -3.18, 3.22 + flank_width),
            (-5 - aft, 3.5 + height, -2.89, 3.04 + flank_width),
            (-3, 2.80 + height, -1.86, 2.32 + flank_width),
            (-2, 2.76 + height, -1.94, 2.24 + flank_width * 0.5),
            (0, 2.78 + height, -2.90 - flank_width, 2.74 + flank_width),
            (3, 3.29 + height, -3.85, 3.18 + flank_width),
            (5 + fore, 3.70 + height + shoulder, -3.58, 3.02 + shoulder),
            (7 + fore, 3.75 + height, -2.34, 2.23 + shoulder * 0.45),
            (8 + fore, 2.49 + height, -0.52, 1.45),
        ],
        |x, y, z| {
            let freckle = hash(seed ^ ((x + 10) * 17 + y + 4) as u32) as f64 / u32::MAX as f64;
            if freckle < 0.42 * m.pattern && (-6 - aft..=3).contains(&x) && y > 0 && z >= 2 {
                0xffcf8d
            } else if y <= -3 || (x <= -7 - aft && y < 1) {
                0xffe4b8
            } else if y >= 2 && z <= 1 {
                saddle
            } else if y <= -1 {
                flank
            } else {
                fur
            }
        },
    );
    let mut neck = Paint::default();
    let top = 3 + frame.leg;
    let lean = 0.42 + 0.26 * m.stature;
    for y in -3..=top {
        let n = (y as f64 * lean).round() as i32;
        let radius = 1.4 + (m.muscle - 0.5) * 0.94 + (top - y) as f64 * 0.18;
        let width = radius.floor() as i32;
        for x in -width..=width {
            for z in -width..=width {
                if (x * x + z * z) as f64 <= radius * radius {
                    let color = if x == width {
                        0xf4c289
                    } else if x == -width {
                        saddle
                    } else {
                        fur
                    };
                    neck.put(n + x, y, z, color);
                }
            }
        }
    }
    let mut head = Paint::default();
    for x in -1..=2 {
        for y in -1..=1 {
            for z in -1i32..=1 {
                head.put(
                    x,
                    y,
                    z,
                    if x == 1 && y == 0 && z != 0 {
                        BLACK
                    } else if y < 0 {
                        0xfad5a2
                    } else {
                        fur
                    },
                );
            }
        }
    }
    for side in [-1, 1] {
        head.put(-1, 1, 2 * side, fur);
        head.put(-1, 2, 3 * side, 0x663a28);
        head.put(-1, 1, 3 * side, 0xe9ae77);
        if m.build > 0.36 {
            head.put(-1, 2, 4 * side, fur);
        } else {
            head.put(-1, 3, 3 * side, fur);
        }
        antler(&mut head, seed, side, m);
    }
    let snout = 3 + i32::from(m.maturity > 0.33) + i32::from(m.stature > 0.78);
    for x in 3..snout {
        head.put(x, 0, 0, fur);
        head.put(x, -1, 0, 0xfad5a2);
    }
    head.put(snout, 0, 0, BLACK);
    let look = Chain {
        socket: pt(5. + fore as f64, 1.35, 0.),
        stiffness: 520.,
        motion: ChainMotion::Gaze,
        links: vec![
            (neck.finish("Neck", seed, 360.), pt(2., 2.6, 0.)),
            (
                head.finish("Crown", seed, 180.),
                pt((top as f64 * lean).round() + 0.8, top as f64 + 0.4, 0.),
            ),
        ],
    };
    let mut flag = Paint::default();
    flag.put(0, 0, 0, WHITE);
    flag.put(-1, 0, 0, WHITE);
    flag.put(-1, 1, 0, fur);
    let clearance = 11. + frame.leg as f64;
    m.condition(Rig {
        pitch: S,
        trunk: hide.finish("Spotted hide", seed, 395.),
        limbs: quadruped_legs(seed, true, fur, clearance, &frame),
        chains: vec![
            look,
            Chain {
                socket: pt(-7.6 - aft as f64, 0.5, 0.),
                links: vec![(flag.finish("Flag", seed, 165.), pt(-0.96, 0.2, 0.))],
                stiffness: 260.,
                motion: ChainMotion::Follow,
            },
        ],
        clearance: clearance * S,
        stride: 5.4 * S * (clearance / 11.).sqrt(),
        lift: 2.8 * S,
        swing_seconds: 0.23,
    })
}

pub fn spider(seed: u32) -> Rig {
    let m = Morphology::from_seed(seed);
    let shell = mix(0x131f35, 0x54273c, m.pigment);
    let stripe = mix(0xc33030, 0xffae26, m.pattern);
    let mut p = Paint::default();
    // A domed abdomen and a low eye plate meet at the narrow pedicel.
    let band = mix(stripe, 0xfcbc41, m.maturity);
    let depth = (m.bulk - 0.42) * 1.82;
    let breadth = (m.muscle - 0.5) * 1.65;
    let extra = i32::from(m.stature > 0.64);
    p.loft(
        &[
            (-7 - extra, 1.94, 0.36, 1.3),
            (-6 - extra, 3.46 + depth, -0.43, 2.48 + breadth),
            (-5, 4.24 + depth, -0.81, 3.18 + breadth),
            (-4, 4.17 + depth, -0.92, 3.19 + breadth),
            (-3, 3.01 + depth * 0.5, -0.76, 2.49 + breadth * 0.7),
            (-2, 1.37, -0.61, 1.21),
            (-1, 1.47, -1.16, 1.93),
            (1, 2.16 + 0.4 * depth, -1.55, 2.42 + 0.4 * breadth),
            (2, 1.91, -1.22, 2.35),
            (3, 1.18, -1.26, 1.37),
        ],
        |x, y, z| {
            if x <= -3 && y >= 2 {
                let marking = if m.pattern < 0.33 {
                    z == 1 && x >= -6
                } else if m.pattern < 0.66 {
                    x + 5 == z
                } else {
                    x == -5 || x == -3
                };
                if marking {
                    band
                } else if y == 2 && z >= 2 {
                    mix(shell, 0xb776cf, 0.5)
                } else {
                    mix(shell, 0x9461bd, 0.29)
                }
            } else if y > 0 && x >= 0 {
                tone(shell, 12)
            } else {
                shell
            }
        },
    );
    for side in [-1, 1] {
        p.put(3, 1, side, mix(0x86ddff, 0x77ffc3, m.pigment));
        p.put(2, 1, side * 2, 0x1da2ad);
        p.put(3, -1, side, 0xdfab65);
        p.put(3, -2, side, 0x90421e);
    }
    let tibia = (6. + ((m.stature - 0.5) * 3.).round()) as usize;
    let scale = (4 + tibia) as f64 / 10.;
    let clearance = 3.6 * scale;
    let mut legs = vec![];
    for (i, (sx, fx, fz)) in [(2., 7., 6.), (1., 3., 8.), (-0.5, -3., 8.), (-1.5, -7., 6.)]
        .into_iter()
        .enumerate()
    {
        for (j, side) in [1., -1.].into_iter().enumerate() {
            let upper = bone(
                "Femur",
                4,
                seed,
                0.5,
                |n| if n == 3 { stripe } else { shell },
            );
            let lower = bone("Tibia", tibia, seed, 0.25, |n| {
                if n == 0 || n + 2 == tibia {
                    band
                } else {
                    0x251e2e
                }
            });
            legs.push(Limb {
                socket: pt(sx, 0., side * 1.5),
                reach: [4. * S, tibia as f64 * S],
                flexion: [0., 157_f64.to_radians()],
                pole: V::Y,
                rest: pt(
                    sx + (fx - sx) * scale,
                    0.5 - clearance,
                    (1.5 + (fz - 1.5) * scale) * side,
                ),
                group: (i + j) % 2,
                force_limit: 105.,
                pieces: [upper, lower, foot("Tarsus", BLACK)],
            });
        }
    }
    m.condition(Rig {
        pitch: S,
        trunk: p.finish("Carapace", seed, 260.),
        limbs: legs,
        chains: vec![],
        clearance: clearance * S,
        stride: 3.1 * S * scale.sqrt(),
        lift: 1.65 * S,
        swing_seconds: 0.14,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    #[test]
    fn identity_and_world_choose_a_repeatable_animal() {
        let seed = individual_seed(68, 19);
        assert_ne!(seed, individual_seed(68 + (1 << 32), 19));
        assert_ne!(seed, individual_seed(68, 19 + (1 << 32)));
        let coat = |id| {
            deer(individual_seed(68, id))
                .parts()
                .flat_map(|part| part.cells.iter().map(|b| (b.center, b.rgb)))
                .collect::<Vec<_>>()
        };
        let first = coat(19);
        assert_ne!(first, coat(18));
        assert_eq!(first, coat(19));
    }

    #[test]
    fn individuals_differ_in_coat_shape_reach_and_strength() {
        for make in [meerkat::rig, fox, deer, spider] {
            let mut bodies = BTreeSet::new();
            let mut shades = BTreeSet::new();
            let mut reaches = BTreeSet::new();
            let mut forces = BTreeSet::new();
            let mut masses = BTreeSet::new();
            for id in 0..20 {
                let r = make(individual_seed(68, id));
                r.validate().unwrap();
                let body: Vec<_> = r
                    .trunk
                    .cells
                    .iter()
                    .map(|b| (b.center / r.pitch).as_ivec3().to_array())
                    .collect();
                bodies.insert(body);
                let center = r.trunk.cells.iter().find(|b| b.center == V::ZERO).unwrap();
                shades.insert(center.rgb >> 16);
                reaches.insert(r.limbs[0].reach.map(f64::to_bits));
                forces.insert(r.limbs[0].force_limit.to_bits());
                masses.insert(r.parts().map(|p| p.mass(r.pitch)).sum::<f64>().to_bits());
            }
            assert!(bodies.len() >= 8 && masses.len() >= 8);
            // Look for a pigment change beyond the small per-voxel jitter.
            assert!(shades.last().unwrap() - shades.first().unwrap() > 20);
            assert!(reaches.len() >= 2 && forces.len() >= 4);
        }
    }

    #[test]
    fn herd_includes_bare_heads_spikes_and_branched_antlers() {
        let mut forms = [0; 3];
        let mut crowns = BTreeSet::new();
        for id in 0..20 {
            let r = deer(individual_seed(68, id));
            let head = &r.chains[0].links.last().unwrap().0;
            let antlers = head.cells.iter().any(|b| b.center.y > 3. * r.pitch);
            let brow_tine = head
                .cells
                .iter()
                .any(|b| b.center.y >= 3. * r.pitch && b.center.x > 0.);
            forms[usize::from(antlers) + usize::from(brow_tine)] += 1;
            crowns.insert(
                head.cells
                    .iter()
                    .filter(|b| b.center.y > 3. * r.pitch)
                    .map(|b| (b.center / r.pitch).as_ivec3().to_array())
                    .collect::<Vec<_>>(),
            );
        }
        assert!(forms.iter().all(|&count| count > 0), "{forms:?}");
        assert!(crowns.len() >= 4);
    }

    #[test]
    fn each_deer_in_the_herd_can_walk() {
        struct Pasture;
        impl Terrain for Pasture {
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
        let drive = Drive {
            velocity: V::X * 0.9,
            ..Drive::default()
        };
        for id in 0..20 {
            let r = deer(individual_seed(68, id));
            let y = r.clearance;
            let mut animal = Animal::new(r, V::Y * y).unwrap();
            for _ in 0..480 {
                animal.step(&Pasture, drive);
                assert!((animal.body().orientation * V::Y).y > 0.8, "id {id}");
            }
            assert!(
                animal.body().at.x > drive.velocity.x * TICK * 480. * 0.8,
                "id {id}"
            );
        }
    }
}
