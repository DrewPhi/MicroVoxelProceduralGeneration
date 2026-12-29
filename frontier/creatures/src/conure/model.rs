//! A large, stylized sun conure. Each part stays on the world's lattice
//! spacing, including primaries and the white skin surrounding each eye.
use super::*;
use crate::anatomy::{hash, mix, pt, tone, Paint, S};

const GOLD: u32 = 0xffc914;
const LEMON: u32 = 0xffe337;
const MANGO: u32 = 0xff9415;
const PAPAYA: u32 = 0xf95717;
const LEAF: u32 = 0x63a932;
const JADE: u32 = 0x168965;
const OCEAN: u32 = 0x1267a3;
const COBALT: u32 = 0x233870;

fn head(seed: u32, m: Morphology) -> Chain {
    let mut p = Paint::default();
    let cheek = mix(0xff7622, 0xf34211, m.pigment);
    let crown = mix(GOLD, LEMON, m.maturity);
    p.loft(
        &[
            (-2, 1.55, -1.45, 1.45),
            (-1, 2.32, -2.23, 2.22),
            (0, 2.4, -2.33, 2.43),
            (1, 2.36, -2.16, 2.25),
            (2, 1.62, -1.45, 1.65),
        ],
        |x, y, _| {
            if y >= 2 || (x < 0 && y > 0) {
                crown
            } else if y > 0 || x < 0 {
                mix(MANGO, cheek, 0.5)
            } else if y < -1 {
                GOLD
            } else {
                cheek
            }
        },
    );
    for side in [-1, 1] {
        // A compact eye-ring in the cheek plane. The near-black pupil is
        // recessed relative to the bridge of the bill in three-quarter view.
        for (x, y) in [(0, 0), (2, 0), (1, 1), (1, -1)] {
            p.put(x, y, side * 2, 0xffefd3);
        }
        p.put(1, 0, side * 2, 0x211323);
        p.put(0, -1, side * 2, cheek);
        p.put(0, 1, side * 2, cheek);
        p.put(-1, 0, side * 2, MANGO);
        p.put(-1, -1, side * 2, cheek);
        p.put(2, -1, side, cheek);
    }
    // Hooked upper mandible and a shorter lower jaw.
    for z in -1i32..=1 {
        p.put(2, 0, z, 0x403442);
        p.put(3, 0, z, if z == 0 { 0x4e434c } else { 0x302737 });
        p.put(3, -1, z, 0x211f30);
    }
    p.put(3, 1, 0, 0x493b43);
    p.put(4, -1, 0, 0x171822);
    p.put(4, -2, 0, 0x131729);
    p.put(3, -2, 0, 0x5c4245);
    Chain {
        socket: pt(1.4, 1.38, 0.),
        links: vec![(p.finish("Sun conure · head", seed, 15.), pt(1.4, 1.6, 0.))],
        stiffness: 115.,
        motion: ChainMotion::Gaze,
    }
}

fn tail(seed: u32, m: Morphology) -> Chain {
    let mut p = Paint::default();
    let n = 10 + (2.8 * m.stature) as i32;
    for z in -1i32..=1 {
        let len = n - z.abs() * (1 + (m.pattern * 2.) as i32);
        for x in 0..len {
            let u = x as f64 / n as f64;
            let c = if u < 0.28 {
                mix(LEAF, JADE, u * 3.)
            } else {
                mix(JADE, COBALT, (u - 0.25) * 1.4)
            };
            p.put(-x, 0, z, tone(c, -10 * z.abs()));
        }
    }
    Chain {
        socket: pt(-3.1, 0.15, 0.),
        links: vec![(p.finish("Graduated tail", seed, 6.), pt(-0.8, 0., 0.))],
        stiffness: 68.,
        motion: ChainMotion::Follow,
    }
}

pub(super) const HINGE: usize = 5;
fn wing(seed: u32, m: Morphology, side: i32) -> Chain {
    let n = 6 + (m.stature > 0.49) as i32;
    let mut coverts = Paint::default();
    let mut primary = Paint::default();
    let mantle = mix(LEAF, LEMON, 0.38 + 0.62 * m.maturity);
    let jade = mix(0x137348, 0x269b7c, m.pattern);
    // Spanwise stations form a swept leading edge, then split primary
    // tips. Only the shoulder is two cells thick.
    for z in 0..(HINGE as i32 + n) {
        let j = z - HINGE as i32;
        let (back, front) = if j < 0 {
            (-3, if z == 0 { 0 } else { 1 })
        } else if j >= n - 2 {
            (-3, -2 - (j == n - 1) as i32)
        } else {
            (-3 - (j % 2), 1 - (j + 1) / 2)
        };
        let p = if j < 0 { &mut coverts } else { &mut primary };
        let across = if j < 0 { z } else { j };
        for x in back..=front {
            let edge = x - back;
            let c = if j < 0 {
                if edge == 0 {
                    jade
                } else if x >= 0 && z <= 3 {
                    LEMON
                } else if x + 2 >= z - 2 {
                    mantle
                } else {
                    LEAF
                }
            } else if j >= n - 2 || edge == 0 {
                COBALT
            } else if j >= 2 || edge == 1 {
                OCEAN
            } else if edge >= 3 {
                LEAF
            } else {
                jade
            };
            let streak = if edge == 0 {
                -6
            } else if (z + 1) % 2 == 0 {
                8
            } else {
                0
            };
            p.put(x, 0, side * across, tone(c, streak));
            if j < 0 && z < 3 && (-1..=0).contains(&x) {
                p.put(x, -1, side * across, if z == 0 { GOLD } else { mantle });
            }
        }
    }
    let link = |mut part: Part| {
        for b in &mut part.cells {
            b.center.z += side as f64 * S * 0.5;
        }
        part
    };
    Chain {
        socket: pt(0.4, 1.22, side as f64 * 2.04),
        links: vec![
            (
                link(coverts.finish("Wing · coverts", seed, 6.5)),
                pt(0.6, 0., side as f64 * 0.21),
            ),
            (
                link(primary.finish("Wing · primaries", seed, 4.5)),
                pt(0., 0., side as f64 * HINGE as f64),
            ),
        ],
        stiffness: 92.,
        motion: ChainMotion::Follow,
    }
}

/// The conure is deliberately oversized to keep the cheek, bill, feather
/// tips and feet legible without a second, finer voxel grid.
pub fn rig(seed: u32) -> Rig {
    let m = Morphology::from_seed(seed);
    let mut body = Paint::default();
    let belly = mix(MANGO, PAPAYA, m.pigment);
    let back = mix(LEAF, LEMON, 0.12 + m.maturity * 0.65);
    let width = 2.08 + 0.34 * m.bulk;
    body.loft(
        &[
            (-4, 0.9, -0.85, 1.12),
            (-3, 1.45, -1.13, 1.48),
            (-1, 2.12, -1.85, width),
            (0, 2.39, -2.2, width),
            (1, 2.46, -2.1, width),
            (2, 2.02, -1.79, 1.85),
            (3, 1.76, -1.1, 1.35),
        ],
        |x, y, z| {
            let spot =
                hash(seed ^ (x as u32).wrapping_mul(16567) ^ (y as u32).rotate_left(12) ^ z as u32);
            if y >= 1 && x < -1 {
                back
            } else if y >= 1 {
                LEMON
            } else if x >= 1 && y < 0 && (spot & 3) != 0 {
                belly
            } else if x >= 0 && y < 0 {
                MANGO
            } else if x < -2 {
                back
            } else {
                GOLD
            }
        },
    );
    let mut limbs = vec![];
    for (i, side) in [1., -1.].into_iter().enumerate() {
        let bone = |color, name| {
            let mut p = Paint::default();
            p.put(0, 0, 0, color);
            let mut b = p.finish(name, seed, 28.);
            b.cells[0].center.y = -0.61 * S;
            b
        };
        let mut foot = Paint::default();
        for x in -1..=1 {
            foot.put(x, 0, 0, if x == 0 { 0x79666b } else { 0x4e424f });
        }
        limbs.push(Limb {
            socket: pt(0., -1.46, side),
            reach: [1.26 * S, 1.26 * S],
            pole: -V::X,
            rest: pt(0.13, -3.24, side * 1.13),
            flexion: [0., 2.61],
            group: i,
            force_limit: 56.,
            pieces: [
                bone(MANGO, "Thigh"),
                bone(0x936e62, "Shank"),
                foot.finish("Opposed toes", seed, 14.),
            ],
        });
    }
    m.condition(Rig {
        pitch: S,
        trunk: body.finish("Sun conure · chest", seed, 26.),
        limbs,
        chains: vec![
            head(seed, m),
            tail(seed, m),
            wing(seed, m, 1),
            wing(seed, m, -1),
        ],
        clearance: S * 3.74,
        stride: S * 2.2,
        lift: S * 1.18,
        swing_seconds: 0.15,
    })
}
