//! Tandem pressure cabins. Local X points to port. The hoods hinge at
//! their aft bulkheads. Glass and frames share the same station curves.
use super::super::{quad, tube, ModelVertex, Vertex};
use super::*;
use glam::vec3;
type Parts = [Vec<Vertex>; Part::COUNT];
const SLATE: Color = [0.18, 0.21, 0.22];
const SEAL: Color = [0.027, 0.033, 0.035];
const WEB: Color = [0.27, 0.29, 0.17];
const IVORY: Color = [0.81, 0.81, 0.69];

fn block(out: &mut Vec<Vertex>, c: Vec3, size: Vec3, col: Color) {
    let h = size * 0.5;
    for (n, u, v) in [
        (Vec3::X, Vec3::Y, Vec3::Z),
        (Vec3::Y, Vec3::Z, Vec3::X),
        (Vec3::Z, Vec3::X, Vec3::Y),
    ] {
        for s in [-1., 1.] {
            let p = c + n * h * s;
            let a = u * h * s;
            let b = v * h;
            quad(out, [p - a - b, p + a - b, p + a + b, p - a + b], col);
        }
    }
}

fn bezel(out: &mut Vec<Vertex>, center: Vec3, r: f32, depth: f32) {
    let point = |i: usize, scale: f32, d: f32| {
        let a = std::f32::consts::TAU * i as f32 / 40.;
        center + vec3(r * scale * a.cos(), r * scale * a.sin(), -d)
    };
    for i in 0..40 {
        for (a, b, c, d, tint) in [
            (1., 0., 0.985, depth, SEAL),
            (0.985, depth, 0.933, depth, EDGE),
            (0.933, depth, 0.91, 0., DARK),
        ] {
            quad(
                out,
                [
                    point(i, a, b),
                    point(i, c, d),
                    point(i + 1, c, d),
                    point(i + 1, a, b),
                ],
                tint,
            );
        }
    }
}

fn hood(z: f32, a: f32) -> Vec3 {
    // Vary the upper window boundary continuously at each station. Keep
    // the lower sill and crown fixed so adjacent panels meet exactly.
    let shift = profile(
        z,
        &[
            (12.25, 0.),
            (12.69, 2.3),
            (12.94, 0.42),
            (13.38, 0.),
            (13.58, 0.65),
            (13.69, 0.),
        ],
    ) + profile(
        z,
        &[
            (9.98, 0.),
            (10.30, 1.3),
            (10.46, 0.),
            (11.05, 0.),
            (11.29, 1.3),
            (11.57, 0.),
        ],
    );
    let u = a.abs() * 24. / std::f32::consts::PI;
    let seam = if z < 12. { 6. } else { 4. };
    let a = a + a.signum()
        * shift
        * (u / seam).min((9. - u) / (9. - seam)).max(0.)
        * std::f32::consts::PI
        / 24.;
    let top = profile(
        z,
        &[
            (7.9, 0.74),
            (9., 1.02),
            (10.25, 1.39),
            (10.9, 1.43),
            (12., 1.4),
            (13.2, 1.44),
            (13.63, 1.39),
            (14.12, 1.15),
            (14.91, 0.67),
            (15.5, 0.40),
        ],
    );
    let w = profile(
        z,
        &[
            (7.9, 0.25),
            (9.8, 0.63),
            (12.6, 0.64),
            (13.63, 0.60),
            (14.91, 0.46),
            (15.5, 0.24),
        ],
    );
    vec3(w * a.sin(), 0.39 + (top - 0.39) * a.cos(), z)
}
pub(super) fn cabin(parts: &mut Parts, clear: &mut Vec<(Part, [Vec3; 4])>) {
    // A fixed, swept three-light windscreen, a large pilot side light
    // and smaller reconnaissance station ports on each side.
    // Thin tip caps and the nose sensor finish the dimensions between
    // native grid lines, without rescaling the rest of the aircraft.
    let body = &mut parts[Part::Body as usize];
    tube(
        body,
        vec3(0., 0., 19.31),
        vec3(0., 0., 19.4175),
        0.019,
        METAL,
    );
    for side in [-1., 1.] {
        block(
            body,
            vec3(8.45375 * side, 0., -7.5),
            vec3(0.0325, 0.10, 1.57),
            EDGE,
        );
    }
    for (i, leg) in [Part::RightStrut, Part::LeftStrut, Part::NoseGear]
        .into_iter()
        .enumerate()
    {
        let gear = &mut parts[leg as usize];
        let axle = TREAD[i] + Vec3::Y * if i == 2 { 0.34 } else { 0.52 };
        let half = if i == 2 { 0.22 } else { 0.42 };
        tube(
            gear,
            axle - Vec3::X * half,
            axle + Vec3::X * half,
            0.067,
            SLATE,
        );
        tube(
            gear,
            axle + Vec3::Y * 0.62,
            axle + Vec3::Y * 1.5 + Vec3::Z * 0.65,
            0.042,
            SLATE,
        );
        for side in [-1., 1.] {
            let h = axle + Vec3::X * side * half;
            tube(gear, h, h + Vec3::X * side * 0.026, 0.13, METAL);
            tube(
                gear,
                h + Vec3::X * side * 0.026,
                h + Vec3::X * side * 0.039,
                0.073,
                DARK,
            );
        }
    }
    let stations = [
        7.9, 9., 9.98, 10.30, 10.46, 11.05, 11.29, 11.57, 12.25, 12.69, 12.94, 13.38, 13.58, 13.69,
        14.12, 14.53, 14.91, 15.5,
    ];
    for section in stations.windows(2) {
        let (z0, z1) = (section[0], section[1]);
        let pilot = (12.25..13.58).contains(&z0);
        let aft = (9.98..11.57).contains(&z0);
        let wind = (13.69..14.91).contains(&z0);
        let part = if pilot {
            Part::LeftDoor
        } else if aft {
            Part::RightDoor
        } else {
            Part::Cabin
        };
        let out = &mut parts[part as usize];
        for i in -12..12 {
            let a = i as f32 * std::f32::consts::PI / 24.;
            let b = (i + 1) as f32 * std::f32::consts::PI / 24.;
            let k = i.max(-1 - i);
            let light = (wind && k < 9)
                || (pilot && (12.69..13.58).contains(&z0) && k >= 4 && k < 9)
                || (aft && (10.30..11.29).contains(&z0) && k >= 6 && k < 9);
            let q = [hood(z0, a), hood(z1, a), hood(z1, b), hood(z0, b)];
            if light {
                clear.push((part, q));
                let (top, base) = if i >= 0 {
                    ([q[0], q[1]], [q[3], q[2]])
                } else {
                    ([q[3], q[2]], [q[0], q[1]])
                };
                if !wind && k == if pilot { 4 } else { 6 } {
                    tube(out, top[0], top[1], 0.013, SEAL);
                }
                if k == 8 {
                    tube(out, base[0], base[1], 0.013, SEAL);
                }
                if z0 == 12.69 || z0 == 10.30 {
                    tube(out, q[0], q[3], 0.012, SEAL);
                }
                if z1 == 11.29 {
                    tube(out, q[1], q[2], 0.012, SEAL);
                }
                if wind && (i == 3 || i == -3) {
                    tube(out, q[0], q[1], 0.018, SEAL);
                }
            } else {
                quad(
                    out,
                    q,
                    if (13.58..13.69).contains(&z0) {
                        SEAL
                    } else {
                        SKIN
                    },
                );
            }
            if [9.98, 11.57, 12.25, 13.58, 13.69].contains(&z0) {
                tube(out, q[0], q[3], 0.023, SEAL);
                if z0 == 9.98 || z0 == 12.25 {
                    quad(
                        out,
                        [q[0], q[3], q[3].with_y(0.38), q[0].with_y(0.38)],
                        DARK,
                    );
                }
            }
        }
    }
    let out = &mut parts[Part::Cabin as usize];
    for z in [13.25, 10.94] {
        let rear = z < 12.;
        // Ejection seat rails, harness, cushion and headrest.
        block(out, vec3(0., 0.42, z - 0.19), vec3(0.54, 0.13, 0.64), WEB);
        block(out, vec3(0., 0.72, z - 0.41), vec3(0.56, 0.68, 0.15), SEAL);
        block(
            out,
            vec3(0., 1.14, z - 0.44),
            vec3(0.36, 0.26, 0.21),
            RUBBER,
        );
        for s in [-1., 1.] {
            let x = 0.32 * s;
            block(out, vec3(x, 0.79, z - 0.52), vec3(0.045, 0.91, 0.07), SLATE);
            block(
                out,
                vec3(0.17 * s, 0.78, z - 0.317),
                vec3(0.064, 0.56, 0.02),
                WEB,
            );
            block(
                out,
                vec3(0.17 * s, 0.75, z - 0.30),
                vec3(0.08, 0.043, 0.02),
                METAL,
            );
            block(
                out,
                vec3(0.47 * s, 0.36, z + 0.11),
                vec3(0.18, 0.29, 1.25),
                DARK,
            );
            // Recessed side consoles with rows of switches, guards and knobs.
            for row in 0..5 {
                let u = z - 0.31 + 0.205 * row as f32;
                if !rear && s > 0. && row >= 2 {
                    continue;
                }
                block(
                    out,
                    vec3(s * 0.46, 0.51, u),
                    vec3(0.193, 0.017, 0.195),
                    SLATE,
                );
                for j in 0..3 {
                    let at = vec3(s * (0.39 + 0.061 * j as f32), 0.523, u);
                    block(out, at, vec3(0.052, 0.014, 0.165), SEAL);
                    tube(out, at, at + vec3(0., 0.036, 0.012), 0.009, METAL);
                    block(
                        out,
                        at + vec3(0., 0.01, 0.057),
                        vec3(0.029, 0.004, 0.006),
                        IVORY,
                    );
                }
            }
        }
    }
    // Lever slots, stops and afterburner detents.
    for x in [0.477, 0.401] {
        block(out, vec3(x, 0.51, 13.55), vec3(0.071, 0.016, 0.35), SLATE);
        block(out, vec3(x, 0.521, 13.55), vec3(0.028, 0.01, 0.305), SEAL);
        for n in 0..11 {
            block(
                out,
                vec3(x - 0.024, 0.523, 13.43 + 0.024 * n as f32),
                vec3(0.013, 0.006, 0.006),
                if n >= 9 { RED } else { IVORY },
            );
        }
    }
    // The shader supplies moving faces under machined, raised bezels.
    for (x, r) in [
        (58.67, 56.),
        (176., 56.),
        (293.34, 56.),
        (392., 39.),
        (472., 39.),
    ] {
        for y in [107., 227.] {
            let center = vec3(0.4 - x / 640., 0.762 - y / 640., 14.049);
            bezel(out, center, r / 640., 0.010);
        }
    }
    bezel(out, vec3(0., 0.539, 11.624), 0.177, 0.028);
    // Recessed panel, coaming, glare lip and shock mounts.
    for (z, w) in [(14.115, 0.86), (11.69, 0.82)] {
        block(out, vec3(0., 0.537, z), vec3(w, 0.516, 0.12), SLATE);
        block(
            out,
            vec3(0., 0.813, z - 0.025),
            vec3(w + 0.035, 0.029, 0.17),
            SEAL,
        );
        tube(
            out,
            vec3(-w * 0.5, 0.813, z - 0.11),
            vec3(w * 0.5, 0.813, z - 0.11),
            0.016,
            RUBBER,
        );
        for s in [-1., 1.] {
            block(
                out,
                vec3(s * 0.42, 0.65, z - 0.075),
                vec3(0.032, 0.26, 0.03),
                DARK,
            );
            for y in [0.55, 0.75] {
                tube(
                    out,
                    vec3(0.42 * s, y, z - 0.094),
                    vec3(0.42 * s, y, z - 0.087),
                    0.009,
                    METAL,
                );
            }
        }
    }
    for (part, x) in [(Part::Throttle, 0.477), (Part::Mixture, 0.401)] {
        let out = &mut parts[part as usize];
        block(out, vec3(x, 0.567, 13.43), vec3(0.022, 0.125, 0.025), METAL);
        block(out, vec3(x, 0.645, 13.43), vec3(0.066, 0.054, 0.088), SEAL);
        block(out, vec3(x, 0.673, 13.43), vec3(0.047, 0.004, 0.007), IVORY);
    }
    let stick = &mut parts[Part::Yoke as usize];
    tube(
        stick,
        vec3(0., 0.13, 13.66),
        vec3(0., 0.389, 13.76),
        0.024,
        SLATE,
    );
    tube(
        stick,
        vec3(0., 0.38, 13.76),
        vec3(0., 0.509, 13.735),
        0.032,
        RUBBER,
    );
    block(
        stick,
        vec3(0., 0.519, 13.735),
        vec3(0.084, 0.065, 0.081),
        DARK,
    );
    block(
        stick,
        vec3(-0.021, 0.526, 13.689),
        vec3(0.021, 0.018, 0.013),
        RED,
    );
    block(
        stick,
        vec3(0.018, 0.521, 13.684),
        vec3(0.023, 0.023, 0.018),
        EDGE,
    );
    let gear = &mut parts[Part::FlapSelector as usize];
    tube(
        gear,
        vec3(0.422, 0.615, 14.04),
        vec3(0.422, 0.615, 13.948),
        0.008,
        METAL,
    );
    tube(
        gear,
        vec3(0.405, 0.615, 13.948),
        vec3(0.439, 0.615, 13.948),
        0.027,
        IVORY,
    );
}

// Bounding faces for analytic, view-independent exhaust columns. Only the
// entrance face integrates the luminous gas. These never cast shadows.
pub(super) fn transparency(
    vertices: &mut Vec<ModelVertex>,
    clear: Vec<(Part, [Vec3; 4])>,
) -> Vec<Pane> {
    let mut panes = Vec::new();
    for (part, q) in clear {
        let first = vertices.len() as u32;
        rectangle(vertices, part, 0, q);
        panes.push(Pane {
            part,
            first,
            count: 6,
            center: q.iter().sum::<Vec3>() * 0.25,
            prop_disc: false,
        });
    }
    for side in [-1., 1.] {
        let center = vec3(4.95 * side, 0., -15.5);
        let first = vertices.len() as u32;
        let mut bounds = Vec::new();
        block(&mut bounds, center, vec3(2.5, 2.5, 8.5), DARK);
        vertices.extend(bounds.into_iter().map(|v| {
            let mut p = solid_vertex(v, Part::Body as usize);
            p.display = 14;
            p
        }));
        panes.push(Pane {
            part: Part::Body,
            first,
            count: 36,
            center,
            prop_disc: false,
        });
    }
    panes
}
