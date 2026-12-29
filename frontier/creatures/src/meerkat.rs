//! Species-specific anatomy and pigmentation. Distances in cells before
//! converting to body-local metres.
use super::anatomy::{hash, mix, pt as point, tone, Paint, S};
use super::*;

pub fn rig(seed: u32) -> Rig {
    let pitch = S;
    let m = Morphology::from_seed(seed);
    let tan = mix(0x885433, 0xffbe71, m.pigment);
    let cream = mix(0xe6bc81, 0xffedc0, m.pigment);
    let dark = 0x543126;
    let mut serial = seed;
    let mut part = |name: &str, density: f64, blocks: Vec<(V, u32)>| Part {
        name: name.into(),
        density,
        cells: blocks
            .into_iter()
            .map(|(center, color)| {
                serial = serial.wrapping_add(1);
                Block {
                    center,
                    rgb: tone(color, (hash(serial) % 15) as i32 - 7),
                }
            })
            .collect(),
    };
    let mut coat = Paint::default();
    let bands = (hash(seed ^ 89) % 2) as i32;
    let girth = (m.bulk - 0.4) * 0.5;
    let rise = (m.stature - 0.5) * 0.8;
    let extra = i32::from(m.stature > 0.70);
    // At this scale lifting the belly by a single cell makes the waist
    // visible without changing the standing height or the contact plane.
    coat.loft(
        &[
            (-3 - extra, 1.61, -0.75, 1.31),
            (-2, 2.40 + rise, -1.35, 1.80 + girth),
            (-1, 2.48 + rise, -1.09, 1.71 + girth),
            (0, 2.22 + rise, -0.78, 1.36),
            (1, 2.02 + rise, -1.36, 1.44 + girth),
            (2, 1.83 + rise, -1.64, 1.63 + girth),
            (3, 2.15, -0.42, 1.12),
        ],
        |x, y, z| {
            if y < 0 || x == 3 && y == 0 {
                cream
            } else if x < 2 && (x + bands) % 2 == 0 && (y > 0 || x < 0 && z == 1 || m.pattern > 0.7)
            {
                mix(tan, dark, 0.38 + 0.45 * m.pattern)
            } else {
                tan
            }
        },
    );
    let trunk = coat.finish("Chest & hips", seed, 500.);
    // The two-cell bones overlap slightly at each joint, which allows
    // small variations in reach without stretching individual cells.
    let growth = 0.2 * (m.stature - 0.5);
    let clearance = 3.53 + growth;
    let mut limbs = vec![];
    for (i, (x, z, name)) in [
        (2.25, 1.28, "Fore R"),
        (2.25, -1.28, "Fore L"),
        (-2.25, 1.28, "Hind R"),
        (-2.25, -1.28, "Hind L"),
    ]
    .into_iter()
    .enumerate()
    {
        let front = x > 0.;
        let length = (if front { 1.90 } else { 2.0 }) + growth * 0.5;
        let bone = |a, b| vec![(point(0., -0.5, 0.), a), (point(0., -1.5, 0.), b)];
        let pieces = [
            {
                let mut thigh = bone(tan, 0xb4743f);
                if !front {
                    thigh.push((point(0., 0.5, 0.), tan));
                }
                part(&format!("{name} upper"), 320., thigh)
            },
            part(
                &format!("{name} lower"),
                300.,
                vec![
                    (point(0., -0.2, 0.), 0xb36e39),
                    (point(0., -1.2, 0.), 0x85502d),
                ],
            ),
            part(&format!("{name} paw"), 380., vec![(V::ZERO, dark)]),
        ];
        limbs.push(Limb {
            socket: point(x, 0.04, z),
            reach: [length * pitch; 2],
            flexion: [0., 160_f64.to_radians()],
            pole: if front { -V::X } else { V::X },
            rest: point(x, 0.5 - clearance, z * 1.14),
            group: [0, 1, 1, 0][i],
            force_limit: 95.,
            pieces,
        });
    }
    let mut face = vec![];
    for x in -1i32..=1 {
        for y in -1i32..=1 {
            for z in -1i32..=1 {
                if x == -1 && y == -1 && z != 0 {
                    continue;
                }
                let rgb = match (x, y, z.abs()) {
                    (1, 0, 1) => 0x190f10,
                    (0, 0, 1) => 0x69412f,
                    (_, -1, _) => cream,
                    (1, 1, 1) => mix(tan, cream, 0.7),
                    (1, 0, 0) => mix(tan, cream, 0.42),
                    _ => tan,
                };
                face.push((point(x as f64, y as f64, z as f64), rgb));
            }
        }
    }
    for s in [-1., 1.] {
        face.push((point(-1., 1., s * 2.), 0x583226));
        if m.maturity < 0.29 {
            face.push((point(-1., 2., s * 2.), dark));
        }
    }
    face.push((point(2., -1., 0.), cream));
    if m.maturity >= 0.29 {
        face.push((point(2., 0., 0.), mix(tan, cream, 0.36)));
        face.push((point(3., 0., 0.), 0x2f1f1a));
    } else {
        face.push((point(2., 0., 0.), 0x2f1f1a));
    }
    let head = part("Mask & muzzle", 375., face);
    let neck = part(
        "Neck",
        355.,
        vec![(V::ZERO, cream), (point(-1., 0., 0.), tan)],
    );
    let look = Chain {
        socket: point(2.3, 0.48, 0.),
        motion: ChainMotion::Gaze,
        stiffness: 500.,
        links: vec![(neck, point(0.8, 0.75, 0.)), (head, point(1.03, 0.78, 0.))],
    };
    let mut tail = vec![];
    let n = 6 + (m.stature * 2. + m.build * 2.).floor() as usize;
    for j in 0..n {
        let shade = if j + 2 >= n { 0x422724 } else { tan };
        let tip = part(&format!("Tail {}", j + 1), 145., vec![(V::ZERO, shade)]);
        tail.push((tip, point(-0.94, -0.39 + 0.054 * j as f64, 0.)));
    }
    let tail = Chain {
        socket: point(-3. - extra as f64, 0.36, 0.),
        links: tail,
        stiffness: 98.,
        motion: ChainMotion::Follow,
    };
    m.condition(Rig {
        pitch,
        trunk,
        limbs,
        chains: vec![look, tail],
        clearance: clearance * pitch,
        stride: 2.45 * pitch,
        lift: 1.54 * pitch,
        swing_seconds: 0.165,
    })
}
