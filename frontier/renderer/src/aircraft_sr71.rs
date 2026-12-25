//! Native 1/16 m airframe. Longitudinal stations measured aft of the nose.
#[path = "sr71_cabin.rs"]
mod cabin;
use super::{rectangle, solid_vertex, turn, voxels, Geometry, Pane, Part, Presentation, Rig};
use glam::{IVec3, Mat4, Vec3};
use std::sync::OnceLock;
pub(crate) const EXHAUST_SPEED: f32 = 900.;
pub(crate) const MASS: f32 = 61000.;
pub(crate) const INERTIA_PER_MASS: Vec3 = Vec3::new(46., 55., 13.);
pub(crate) const EYE: Vec3 = Vec3::new(0., 0.98, 13.25);
pub(crate) const TREAD: [Vec3; 3] = [
    Vec3::new(-2.52, -2.25, -1.7),
    Vec3::new(2.52, -2.25, -1.7),
    Vec3::new(0., -2.25, 10.),
];
pub(crate) const HULL: [Vec3; 7] = [
    Vec3::new(0., -0.93, 2.),
    Vec3::new(0., 0., 19.25),
    Vec3::new(0., 0., -13.1),
    Vec3::new(-4.95, -0.98, -9.),
    Vec3::new(4.95, -0.98, -9.),
    Vec3::new(-8.36, 0., -7.),
    Vec3::new(8.36, 0., -7.),
];
const SKIN: [f32; 3] = [0.062, 0.078, 0.099];
const EDGE: [f32; 3] = [0.12, 0.135, 0.151];
const DARK: [f32; 3] = [0.016, 0.019, 0.024];
const RED: [f32; 3] = [0.74, 0.088, 0.035];
const METAL: [f32; 3] = [0.46, 0.49, 0.54];
const RUBBER: [f32; 3] = [0.043, 0.047, 0.049];
type Color = [f32; 3];
fn profile(s: f32, stations: &[(f32, f32)]) -> f32 {
    for pair in stations.windows(2) {
        let [(a, u), (b, v)] = [pair[0], pair[1]];
        if (a..=b).contains(&s) {
            return u + (v - u) * (s - a) / (b - a);
        }
    }
    0.
}
fn at(p: Vec3) -> Option<(Part, Color)> {
    let x = p.x.abs();
    let y = p.y;
    let s = 19.4 - p.z;
    let body = |color| Some((Part::Body, color));
    let port = p.x > 0.;
    let d = x - 4.95;
    let r = d.hypot(y);
    // Twin inward-canted fins above the afterburner ducts.
    if y > 0.6
        && y < 3.38
        && (d + 0.32 * (y - 0.6)).abs() < 0.067
        && s > 22.2 + 1.46 * y
        && s < 30.2 - 0.35 * y
    {
        return Some((
            if port { Part::Rudder } else { Part::RearDoor },
            if y > 3.17 || (y > 2.24 && y < 2.37 && s > 26.8) {
                RED
            } else {
                SKIN
            },
        ));
    }
    if r < 1.18 && (13.5..31.2).contains(&s) {
        let radius = profile(
            s,
            &[
                (15.95, 0.84),
                (18., 1.05),
                (22., 1.13),
                (27., 1.05),
                (29., 0.94),
                (31.1, 0.77),
            ],
        );
        if s < 17.75 && r < (s - 13.5) * 0.197 {
            return Some((Part::Elevator, EDGE));
        }
        if radius > 0. && r < radius {
            if r > radius - 0.095 {
                let hot = s > 29.;
                let paint = if hot {
                    if ((y.atan2(d) * 10.).sin()) > 0.4 {
                        EDGE
                    } else {
                        DARK
                    }
                } else if (s - 16.1).abs() < 0.07 || (s - 28.65).abs() < 0.045 {
                    EDGE
                } else {
                    SKIN
                };
                return body(paint);
            }
            if s > 17.65 && s < 30.43 {
                return body(DARK);
            }
            return None;
        }
    }
    // Continuous chines blend the needle nose into a compound delta.
    let width = profile(
        s,
        &[
            (0., 0.02),
            (1., 0.49),
            (4., 1.32),
            (9., 1.85),
            (12., 2.22),
            (16., 3.58),
            (19., 5.84),
            (26.1, 8.46),
            (27.7, 8.46),
            (29.25, 1.62),
            (32.73, 0.1),
        ],
    );
    let tube = profile(
        s,
        &[
            (0., 0.04),
            (4., 0.66),
            (7., 0.96),
            (16., 1.06),
            (23., 1.02),
            (28., 0.71),
            (32.73, 0.1),
        ],
    );
    if x < width {
        let inside = x < 0.5625 && s > 5.1 && s < 9.55 && y > 0.12;
        let crown = tube * (1. - (x / tube).powi(2)).max(0.).sqrt();
        let thick = 0.052 + 0.19 * (1. - x / width);
        if !inside && y.abs() < thick.max(crown * 0.83) {
            let elevon = s > 27.8 - 0.19 * x && x > 1.66;
            let part = if elevon {
                if port {
                    Part::LeftAileron
                } else {
                    Part::RightAileron
                }
            } else {
                Part::Body
            };
            let paint = if y > 0.
                && (((x - 1.46).abs() < 0.038 && s > 10. && s < 27.)
                    || ((x - 3.61).abs() < 0.033 && s > 16.8 && s < 27.)
                    || ((s - 26.94).abs() < 0.033 && x > 1.46 && x < 3.61))
            {
                RED
            } else if (s * 0.77).fract() < 0.045 || (x - 3.33).abs() < 0.04 {
                EDGE
            } else {
                SKIN
            };
            return Some((part, paint));
        }
    }
    None
}
pub(super) fn controls() -> [(super::CockpitControl, Part, Vec3, f32); 3] {
    use super::CockpitControl::*;
    [
        (
            LeftPower,
            Part::Throttle,
            Vec3::new(0.477, 0.645, 13.43),
            0.039,
        ),
        (
            RightPower,
            Part::Mixture,
            Vec3::new(0.401, 0.645, 13.43),
            0.039,
        ),
        (
            Gear,
            Part::FlapSelector,
            Vec3::new(0.422, 0.615, 13.948),
            0.033,
        ),
    ]
}
pub(crate) fn parked_solid(p: Vec3) -> bool {
    if at(p).is_some() {
        return true;
    }
    let cell = (p * 16.).floor().as_ivec3();
    let solids = &geometry().solids;
    [
        Part::Cabin,
        Part::LeftStrut,
        Part::RightStrut,
        Part::NoseGear,
        Part::LeftWheel,
        Part::RightWheel,
        Part::NoseWheel,
    ]
    .iter()
    .any(|part| solids[*part as usize].contains_key(&cell))
}
pub(super) fn geometry() -> &'static Geometry {
    static G: OnceLock<Geometry> = OnceLock::new();
    G.get_or_init(|| {
        let mut solids = std::array::from_fn(|_| voxels::Voxels::new());
        for iz in -213..310 {
            for ix in -136i32..136 {
                for iy in -18..54 {
                    if iy > 18 && !(58..=81).contains(&ix.abs()) {
                        continue;
                    }
                    let v = IVec3::new(ix, iy, iz);
                    let p = (v.as_vec3() + 0.5) / 16.;
                    if let Some((part, c)) = at(p) {
                        solids[part as usize].insert(v, c);
                    }
                }
            }
        }
        let mut put = |part: Part, lo: Vec3, hi: Vec3, c: Color| {
            let a = (lo * 16.).round().as_ivec3();
            let b = (hi * 16.).round().as_ivec3();
            for x in a.x..b.x {
                for y in a.y..b.y {
                    for z in a.z..b.z {
                        solids[part as usize].insert(IVec3::new(x, y, z), c);
                    }
                }
            }
        };
        for side in [-1., 1.] {
            let x = side * 0.56;
            put(
                Part::Cabin,
                Vec3::new(x - 0.055, 0.05, 9.84),
                Vec3::new(x + 0.055, 0.55, 14.36),
                SKIN,
            );
        }
        for (i, t) in TREAD.into_iter().enumerate() {
            let (leg, wheel) = [
                (Part::RightStrut, Part::RightWheel),
                (Part::LeftStrut, Part::LeftWheel),
                (Part::NoseGear, Part::NoseWheel),
            ][i];
            put(
                leg,
                t + Vec3::new(-0.071, 0.31, -0.08),
                t + Vec3::new(0.071, 2.24, 0.08),
                METAL,
            );
            let radius = if i == 2 { 0.34 } else { 0.52 };
            for n in 0..if i == 2 { 2 } else { 3 } {
                let dx =
                    (n as f32 - if i == 2 { 0.5 } else { 1. }) * if i == 2 { 0.21 } else { 0.30 };
                let hub = t + Vec3::new(dx, radius, 0.);
                for y in -8..=8 {
                    for z in -8..=8 {
                        let r = (y as f32).hypot(z as f32) / 16.;
                        if r > radius {
                            continue;
                        }
                        let a = hub + Vec3::new(-0.105, y as f32 / 16., z as f32 / 16.);
                        put(
                            wheel,
                            a,
                            a + Vec3::new(0.21, 0.0625, 0.0625),
                            if r < 0.47 * radius { METAL } else { RUBBER },
                        );
                    }
                }
            }
        }
        let volumes = std::array::from_fn(|i| solids[i].len());
        let mut vertices = Vec::new();
        let mut detail = std::array::from_fn(|_| Vec::new());
        let mut clear = Vec::new();
        cabin::cabin(&mut detail, &mut clear);
        let mut fine_parts = std::array::from_fn(|_| 0..0);
        let parts: [_; Part::COUNT] = std::array::from_fn(|i| {
            let start = vertices.len() as u32;
            vertices.extend(
                voxels::mesh(solids[i].clone())
                    .into_iter()
                    .map(|v| solid_vertex(v, i)),
            );
            let fine = vertices.len() as u32;
            vertices.extend(detail[i].drain(..).map(|v| solid_vertex(v, i)));
            fine_parts[i] = fine..vertices.len() as u32;
            start..vertices.len() as u32
        });
        let displays_start = vertices.len() as u32;
        rectangle(
            &mut vertices,
            Part::Cabin,
            13,
            [
                Vec3::new(0.400, 0.762, 14.05),
                Vec3::new(-0.400, 0.762, 14.05),
                Vec3::new(-0.400, 0.312, 14.05),
                Vec3::new(0.400, 0.312, 14.05),
            ],
        );
        rectangle(
            &mut vertices,
            Part::Cabin,
            15,
            [
                Vec3::new(0.39, 0.759, 11.625),
                Vec3::new(-0.39, 0.759, 11.625),
                Vec3::new(-0.39, 0.319, 11.625),
                Vec3::new(0.39, 0.319, 11.625),
            ],
        );
        let opaque_count = vertices.len() as u32;
        let panes = cabin::transparency(&mut vertices, clear);
        Geometry {
            prop: 0..0,
            parts,
            fine_parts,
            volumes,
            vertices,
            displays_start,
            opaque_count,
            panes,
            solids,
        }
    })
}
pub(crate) fn joints(p: Presentation, r: Rig) -> [Mat4; Part::COUNT] {
    let mut m = [Mat4::IDENTITY; Part::COUNT];
    for (i, (strut, wheel)) in [
        (Part::RightStrut, Part::RightWheel),
        (Part::LeftStrut, Part::LeftWheel),
        (Part::NoseGear, Part::NoseWheel),
    ]
    .into_iter()
    .enumerate()
    {
        let t = TREAD[i];
        if r.gear >= 0.99 {
            // Inside the closed gear bay, including the wheel bogies.
            m[strut as usize] = Mat4::from_scale(Vec3::splat(0.001));
            m[wheel as usize] = m[strut as usize];
            continue;
        }
        let pivot = t.with_y(-0.12);
        let joint = Mat4::from_translation(Vec3::Y * p.gear_compression[i])
            * turn(pivot, Mat4::from_rotation_x(1.52 * r.gear));
        m[strut as usize] = joint;
        m[wheel as usize] = joint
            * turn(
                t + Vec3::Y * if i == 2 { 0.34 } else { 0.52 },
                Mat4::from_rotation_x(p.wheel_turn[i]),
            );
    }
    for (part, side) in [(Part::LeftAileron, 1.), (Part::RightAileron, -1.)] {
        m[part as usize] = turn(
            Vec3::new(0., 0., -8.4),
            Mat4::from_axis_angle(
                Vec3::new(1., 0., 0.19 * side).normalize(),
                0.28 * (p.controls.y - side * p.controls.x),
            ),
        );
    }
    // Reuse the unused rear-door joint for the starboard all-moving fin.
    for (part, side) in [(Part::Rudder, 1.), (Part::RearDoor, -1.)] {
        m[part as usize] = turn(
            Vec3::new(4.8 * side, 1., -6.2),
            Mat4::from_axis_angle(
                Vec3::new(-0.32 * side, 1., 0.).normalize(),
                -0.23 * p.rudder,
            ),
        );
    }
    m[Part::Yoke as usize] = turn(
        Vec3::new(0., 0.04, 13.66),
        Mat4::from_rotation_z(0.31 * p.controls.x) * Mat4::from_rotation_x(-0.35 * p.controls.y),
    );
    m[Part::Throttle as usize] = Mat4::from_translation(Vec3::Z * 0.24 * p.instruments.throttle);
    m[Part::Mixture as usize] = Mat4::from_translation(Vec3::Z * 0.24 * p.right_power);
    m[Part::FlapSelector as usize] = Mat4::from_translation(Vec3::Y * 0.11 * r.gear);
    for (part, z, travel) in [
        (Part::LeftDoor, 12.25, r.doors[0]),
        (Part::RightDoor, 9.98, r.doors[1]),
    ] {
        m[part as usize] = turn(
            Vec3::new(0., 0.57, z),
            Mat4::from_rotation_x(-1.24 * travel),
        );
    }
    let air = p.instruments;
    let mach = air.true_speed_mps
        / (340.3 * (1. - 2.25577e-5 * (air.altitude_m as f32).clamp(0., 11000.)).sqrt());
    m[Part::Elevator as usize] =
        Mat4::from_translation(-Vec3::Z * 0.6604 * ((mach - 1.6) / 1.6).clamp(0., 1.));
    m
}
