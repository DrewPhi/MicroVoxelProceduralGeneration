//! Single-seat turboprop scout, traced from the approved orthographic sheet.
//! Blueprint dimensions are measured aft from the spinner and up from the
//! ground. The model and physics share the transformed metrical stations.
use super::{
    cabin, cockpit, loft, rectangle, solid_vertex, tire, tube, turn, voxels, CockpitControl,
    Geometry, Pane, Part, Presentation, Rig, BLACK, METAL, WHITE,
};
use crate::aircraft::airframe::{
    elevator_deflection, nose_wheel_steering, trimmed_pitch, AILERON_TRAVEL, FLAP_TRAVEL,
    RUDDER_TRAVEL,
};
use glam::{IVec3, Mat4, Vec3};
use std::sync::OnceLock;

const STATION: f32 = 3.75;
const GROUND: f32 = -2.;
const CELL: f32 = cabin::EDGE;
const BLUE: [f32; 3] = [0.025, 0.22, 0.28];
const GOLD: [f32; 3] = [0.83, 0.46, 0.13];
const PANEL: [f32; 3] = [0.069, 0.078, 0.083];
const LEATHER: [f32; 3] = [0.33, 0.26, 0.19];

pub(crate) const SPAN: f32 = 6.375;
pub(crate) const TAIL_SPAN: f32 = 1.90;
pub(crate) const FIN_ROOT: f32 = 1.88 + GROUND;
pub(crate) const FIN_HEIGHT: f32 = 1.88;
pub(crate) const PROP: Vec3 = point(0., 1.99, 0.39);
pub(crate) const PROP_RADIUS: f32 = 1.50;
pub(crate) const POWER: f32 = 895_000.; // 1,200 shaft horsepower
pub(crate) const LOAD_MASS: f32 = 1700.;
pub(crate) fn prop_speed(throttle: f32) -> f32 {
    90. + 120. * throttle.sqrt()
}
pub(super) fn prop_speed_fraction(throttle: f32) -> f32 {
    prop_speed(throttle) / prop_speed(1.)
}
pub(crate) const PILOT_EYE: Vec3 = point(0., 2.73, 2.75);
pub(crate) const PILOT_VIEW_DOWN: f32 = 0.33;
pub(crate) const MAIN_RADIUS: f32 = 0.33;
pub(crate) const NOSE_RADIUS: f32 = 0.245;
const MAIN: Vec3 = point(1.56, MAIN_RADIUS, 4.49);
const NOSE: Vec3 = point(0., NOSE_RADIUS, 1.36);
pub(crate) const TREAD: [Vec3; 3] = [
    point(-1.56, 0., 4.49),
    point(1.56, 0., 4.49),
    point(0., 0., 1.36),
];
pub(crate) const HULL_PROBES: [Vec3; 7] = [
    Vec3::ZERO,
    point(0., 1.99, 0.),
    point(0., 1.32, 0.85),
    point(0., 3.15, 2.56),
    point(0., 1.76, 8.21),
    point(-SPAN, 2.905, 4.25),
    point(SPAN, 2.905, 4.25),
];

const fn point(port: f32, height: f32, station: f32) -> Vec3 {
    Vec3::new(port, height + GROUND, STATION - station)
}

// Each sample gives its station, half-width, center height and half-height.
const HULL: &[(f32, [f32; 3])] = &[
    (0.46, [0.22, 1.99, 0.23]),
    (0.60, [0.29, 1.98, 0.33]),
    (0.78, [0.40, 1.96, 0.44]),
    (1.10, [0.52, 1.94, 0.53]),
    (1.48, [0.58, 1.93, 0.58]),
    (1.80, [0.63, 1.94, 0.61]),
    (2.20, [0.65, 1.93, 0.63]),
    (2.70, [0.64, 1.92, 0.61]),
    (3.12, [0.62, 1.91, 0.60]),
    (3.67, [0.58, 1.89, 0.57]),
    (4.24, [0.52, 1.88, 0.50]),
    (4.90, [0.44, 1.88, 0.42]),
    (5.48, [0.36, 1.89, 0.34]),
    (6.14, [0.29, 1.93, 0.27]),
    (6.84, [0.22, 1.97, 0.21]),
    (7.43, [0.17, 2.00, 0.17]),
    (8.12, [0.12, 2.02, 0.12]),
    (8.46, [0.07, 2.01, 0.08]),
    (8.62, [0.015, 2.01, 0.027]),
];
const CANOPY: &[(f32, [f32; 3])] = &[
    (1.82, [0.06, 2.48, 0.075]),
    (1.92, [0.25, 2.49, 0.20]),
    (2.08, [0.41, 2.51, 0.39]),
    (2.30, [0.48, 2.525, 0.54]),
    (2.56, [0.495, 2.53, 0.62]),
    (2.76, [0.465, 2.515, 0.60]),
    (2.94, [0.39, 2.50, 0.49]),
    (3.10, [0.28, 2.485, 0.35]),
    (3.25, [0.15, 2.475, 0.17]),
    (3.33, [0.015, 2.465, 0.035]),
];
const FIN: &[(f32, [f32; 3])] = &[
    (1.88, [6.69, 8.75, 0.12]),
    (2.23, [6.57, 8.70, 0.106]),
    (2.67, [6.84, 8.60, 0.10]),
    (3.19, [7.20, 8.47, 0.09]),
    (3.62, [7.59, 8.34, 0.081]),
    (3.76, [7.81, 8.27, 0.078]),
];

fn section(table: &[(f32, [f32; 3])], at: f32) -> [f32; 3] {
    for pair in table.windows(2) {
        let [(a, low), (b, high)] = [pair[0], pair[1]];
        if at <= b {
            let t = ((at - a) / (b - a)).max(0.);
            return std::array::from_fn(|i| low[i] + (high[i] - low[i]) * t);
        }
    }
    table.last().unwrap().1
}

pub(crate) fn surface(tail: bool, u: f32) -> [f32; 3] {
    if tail {
        [
            STATION - 7.09 - 0.36 * u,
            1.29 - 0.48 * u,
            2.02 + GROUND + 0.035 * u,
        ]
    } else {
        [
            STATION - 3.08 - 0.53 * u,
            2.05 - 0.65 * u,
            2.57 + GROUND + 0.0525 * SPAN * u,
        ]
    }
}

pub(crate) fn fin(y: f32) -> [f32; 3] {
    let [front, rear, thickness] = section(FIN, y - GROUND);
    [STATION - front, STATION - rear, thickness]
}

fn foil(u: f32, thickness: f32) -> f32 {
    5. * thickness * (0.2969 * u.sqrt() + u * (-0.1260 + u * (-0.3516 + u * (0.2843 - 0.1036 * u))))
}

fn in_loft(p: Vec3, stations: &[(f32, [f32; 3])]) -> bool {
    let s = STATION - p.z;
    if !(stations[0].0..=stations.last().unwrap().0).contains(&s) {
        return false;
    }
    let [w, y, h] = section(stations, s);
    (p.x / w).powi(2) + ((p.y - y - GROUND) / h).powi(2) <= 1.
}

pub(crate) fn parked_solid(p: Vec3) -> bool {
    let [lead, chord, y] = surface(false, p.x.abs() / SPAN);
    in_loft(p, HULL)
        || in_loft(p, CANOPY)
        || (p.x.abs() < SPAN && (lead - chord..lead).contains(&p.z) && (p.y - y).abs() < 0.10)
        || [
            (MAIN.with_x(-MAIN.x), MAIN_RADIUS),
            (MAIN, MAIN_RADIUS),
            (NOSE, NOSE_RADIUS),
        ]
        .into_iter()
        .any(|(c, r)| (p.x - c.x).abs() < 0.11 && (p.y - c.y).hypot(p.z - c.z) < r)
}

fn cells_in(lo: Vec3, hi: Vec3, edge: f32, mut f: impl FnMut(IVec3, Vec3)) {
    let lo = (lo / edge).floor().as_ivec3();
    let hi = (hi / edge).ceil().as_ivec3();
    for z in lo.z..hi.z {
        for y in lo.y..hi.y {
            for x in lo.x..hi.x {
                let cell = IVec3::new(x, y, z);
                f(cell, (cell.as_vec3() + 0.5) * edge);
            }
        }
    }
}

fn fuselage(solid: &mut [voxels::Voxels; Part::COUNT]) {
    let outer = |p: Vec3| in_loft(p, HULL);
    let body = &mut solid[Part::Body as usize];
    cells_in(
        Vec3::new(-0.66, -0.78, -4.88),
        Vec3::new(0.66, 0.58, 3.3),
        CELL,
        |cell, p| {
            let station = STATION - p.z;
            let cabin_opening = (1.99..3.16).contains(&station)
                && p.y > 0.21
                && p.x.abs() < 0.98 * section(CANOPY, station)[0];
            if cabin_opening
                || !outer(p)
                || [Vec3::X, Vec3::Y, Vec3::Z]
                    .into_iter()
                    .all(|d| outer(p + CELL * d) && outer(p - CELL * d))
            {
                return;
            }
            let stripe = -0.14 + 0.022 * (station - 4.);
            let color = if p.y < stripe {
                BLUE
            } else if p.y < stripe + 0.055 {
                GOLD
            } else {
                WHITE
            };
            body.insert(cell, color);
        },
    );
    let mut detail = Vec::new();
    for side in [-1., 1.] {
        // Side exhausts and the narrow vent lips behind the removable cowl.
        let ring = Vec3::new(side * 0.588, -0.175, 2.12);
        tube(
            &mut detail,
            ring + Vec3::Z * 0.19,
            ring - Vec3::Z * 0.20,
            0.085,
            METAL,
        );
        tube(
            &mut detail,
            ring - Vec3::Z * 0.11,
            ring - Vec3::Z * 0.217,
            0.052,
            BLACK,
        );
    }
    let scoop = [
        (0.66, 0.10, 1.61),
        (0.81, 0.22, 1.51),
        (1.09, 0.25, 1.48),
        (1.52, 0.16, 1.45),
        (1.82, 0.023, 1.45),
    ];
    loft(
        &mut detail,
        scoop.len(),
        24,
        |i, s, c| {
            let (station, width, height) = scoop[i];
            point(c * width, height + s * width * 0.42, station)
        },
        |i, _| if i == 0 { BLACK } else { BLUE },
    );
    tube(
        &mut detail,
        point(0., 1.93, 8.03),
        point(0., 1.79, 8.21),
        0.037,
        METAL,
    );
    tube(
        &mut detail,
        point(0., 2.27, 5.22),
        point(0., 2.47, 5.32),
        0.018,
        METAL,
    );
    body.extend(voxels::rasterize_unpainted(&detail));
}

fn surfaces(solid: &mut [voxels::Voxels; Part::COUNT]) {
    for tail in [false, true] {
        let span = if tail { TAIL_SPAN } else { SPAN };
        let bounds = if tail {
            [-4.62, -3.27, -0.125, 0.19]
        } else {
            [-1.42, 0.74, 0.36, 1.04]
        };
        let [back, front, bottom, top] = bounds;
        cells_in(
            Vec3::new(-span, bottom, back),
            Vec3::new(span, top, front),
            CELL,
            |cell, p| {
                let x = p.x.abs();
                if x >= span {
                    return;
                }
                let u = x / span;
                let [lead, chord, y] = surface(tail, u);
                let c = (lead - p.z) / chord;
                if !(0.0..=1.0).contains(&c) {
                    return;
                }
                let camber =
                    chord * (if tail { 0.009 } else { 0.019 }) * (std::f32::consts::PI * c).sin();
                let thickness = chord * foil(c, if tail { 0.10 } else { 0.14 - 0.045 * u });
                if (p.y - y - camber).abs() > thickness.max(CELL * 0.51) {
                    return;
                }
                let part = if tail && c > 0.69 && (0.16..1.79).contains(&x) {
                    Part::Elevator
                } else if !tail && c > 0.72 && (0.79..4.13).contains(&x) {
                    if p.x > 0. {
                        Part::LeftFlap
                    } else {
                        Part::RightFlap
                    }
                } else if !tail && c > 0.73 && (4.35..6.17).contains(&x) {
                    if p.x > 0. {
                        Part::LeftAileron
                    } else {
                        Part::RightAileron
                    }
                } else {
                    Part::Body
                };
                let paint = if u > 0.965 {
                    if tail {
                        BLUE
                    } else if c < 0.13 && p.y > y {
                        GOLD
                    } else {
                        BLUE
                    }
                } else if !tail && (1.02..5.98).contains(&x) && (c - 0.13).abs() < 0.02 {
                    METAL
                } else if part != Part::Body && c < if tail { 0.74 } else { 0.76 } {
                    [0.55, 0.65, 0.66]
                } else {
                    WHITE
                };
                solid[part as usize].insert(cell, paint);
            },
        );
    }
    cells_in(
        Vec3::new(-0.15, FIN_ROOT, -5.0),
        Vec3::new(0.15, 1.76, -2.75),
        CELL,
        |cell, p| {
            if !(FIN_ROOT..FIN_ROOT + FIN_HEIGHT).contains(&p.y) {
                return;
            }
            let [front, rear, t] = fin(p.y);
            let c = (front - p.z) / (front - rear);
            if !(0.0..=1.0).contains(&c)
                || p.x.abs() > ((front - rear) * foil(c, t)).max(CELL * 0.51)
            {
                return;
            }
            let part = if c > 0.69 && (0.13..1.62).contains(&p.y) {
                Part::Rudder
            } else {
                Part::Body
            };
            let paint = if p.y > 1.63 || c > 0.86 {
                BLUE
            } else if (1.52..1.63).contains(&p.y) {
                GOLD
            } else {
                WHITE
            };
            solid[part as usize].insert(cell, paint);
        },
    );
}

fn undercarriage(solid: &mut [voxels::Voxels; Part::COUNT]) {
    let mut add = |part, a, b, radius, paint| {
        let mut skin = Vec::new();
        tube(&mut skin, a, b, radius, paint);
        solid[part as usize].extend(voxels::rasterize_unpainted(&skin));
    };
    for (side, part) in [(1., Part::LeftStrut), (-1., Part::RightStrut)] {
        let axle = MAIN.with_x(MAIN.x * side);
        add(part, point(0.39 * side, 1.55, 3.91), axle, 0.071, WHITE);
        add(
            part,
            point(0.31 * side, 1.50, 4.57),
            axle + Vec3::Y * 0.08,
            0.038,
            METAL,
        );
    }
    add(Part::NoseGear, point(0., 1.48, 1.54), NOSE, 0.055, METAL);
    add(
        Part::NoseGear,
        point(0., 1.44, 1.93),
        NOSE + Vec3::Y * 0.185,
        0.038,
        WHITE,
    );
    for (part, center, radius, width) in [
        (Part::LeftWheel, MAIN, MAIN_RADIUS, 0.1125),
        (Part::RightWheel, MAIN.with_x(-MAIN.x), MAIN_RADIUS, 0.1125),
        (Part::NoseWheel, NOSE, NOSE_RADIUS, 0.085),
    ] {
        let mut skin = Vec::new();
        tire(&mut skin, center, radius, width);
        let mut tread = voxels::rasterize_unpainted(&skin);
        tread.retain(|p, _| p.y >= (GROUND / CELL) as i32);
        solid[part as usize] = tread;
    }
}

fn propeller(solids: &mut [voxels::Voxels; Part::COUNT]) {
    let mut skin = Vec::new();
    let spinner = [
        (0., 0.001),
        (0.05, 0.09),
        (0.15, 0.16),
        (0.30, 0.205),
        (0.49, 0.22),
        (0.55, 0.212),
    ];
    loft(
        &mut skin,
        spinner.len(),
        24,
        |i, s, c| {
            let (station, r) = spinner[i];
            point(r * c, 1.99 + r * s, station)
        },
        |_, _| [0.46, 0.54, 0.56],
    );
    let spinner = voxels::rasterize_unpainted(&skin);
    solids[Part::Body as usize].extend(
        spinner
            .into_iter()
            .filter(|(p, _)| p.z < (STATION / CELL) as i32),
    );
    skin.clear();
    let blade: [(f32, f32, f32, f32, f32); 8] = [
        (0.17, 0., 0.041, 0.018, 0.80),
        (0.29, 0.006, 0.089, 0.024, 0.66),
        (0.56, 0.024, 0.150, 0.023, 0.54),
        (0.89, 0.048, 0.149, 0.018, 0.44),
        (1.17, 0.074, 0.129, 0.014, 0.34),
        (1.40, 0.122, 0.088, 0.011, 0.29),
        (1.48, 0.156, 0.038, 0.007, 0.24),
        (PROP_RADIUS, 0.167, 0.0015, 0.002, 0.24),
    ];
    for i in 0..5 {
        let a = std::f32::consts::TAU * i as f32 / 5.;
        let (s, c) = a.sin_cos();
        let radial = Vec3::new(-s, c, 0.);
        let tangent = Vec3::new(-c, -s, 0.);
        loft(
            &mut skin,
            blade.len(),
            12,
            |i, s, c| {
                let (r, sweep, w, h, angle) = blade[i];
                let (sp, cp) = angle.sin_cos();
                let chord = tangent * cp - Vec3::Z * sp;
                let normal = -tangent * sp - Vec3::Z * cp;
                PROP + radial * (r * r - sweep * sweep).sqrt()
                    + tangent * sweep
                    + c * w * chord
                    + s * h * normal
            },
            |i, _| if i >= 5 { WHITE } else { BLACK },
        );
    }
    solids[Part::Prop as usize] = voxels::rasterize_unpainted(&skin);
}

fn canopy(frame: &mut voxels::Voxels) -> [Vec<Vec3>; 5] {
    let mut faces = std::array::from_fn(|_| Vec::new());
    let directions = [Vec3::X, Vec3::NEG_X, Vec3::Z, Vec3::NEG_Z, Vec3::Y];
    cells_in(
        Vec3::new(-0.50, 0.36, 0.40),
        Vec3::new(0.50, 1.18, 1.96),
        CELL,
        |cell, p| {
            if !in_loft(p, CANOPY) || p.y < 0.44 {
                return;
            }
            let s = STATION - p.z;
            for (group, n) in directions.into_iter().enumerate() {
                if in_loft(p + n * CELL, CANOPY) {
                    continue;
                }
                if p.y < 0.54 || s > 3.16 || s < 1.955 {
                    frame.insert(cell, BLUE);
                } else {
                    faces[group].push(p);
                }
            }
        },
    );
    for group in &mut faces {
        group.retain(|p| !frame.contains_key(&(p / CELL).floor().as_ivec3()));
    }
    faces
}

const STICK: Vec3 = point(0., 1.67, 2.24);
const THROTTLE: Vec3 = point(0.38, 2.13, 2.16);
const PANEL_POS: f32 = 1.60;
const IGNITION: Vec3 = Vec3::new(0.33, 0.17, PANEL_POS - 0.044);
const AVIONICS: Vec3 = Vec3::new(-0.33, 0.17, PANEL_POS - 0.044);
const FLAPS: Vec3 = point(0.36, 2.05, 2.24);

fn cockpit() -> [voxels::Voxels; Part::COUNT] {
    let edge = cockpit::EDGE;
    let mut pieces = std::array::from_fn(|_| voxels::Voxels::new());
    let mut block = |part: Part, lo: Vec3, hi: Vec3, paint| {
        cells_in(lo, hi, edge, |c, p| {
            if p.cmpge(lo).all() && p.cmplt(hi).all() {
                pieces[part as usize].insert(c, paint);
            }
        });
    };
    let cabin = Part::Cabin;
    block(
        cabin,
        Vec3::new(-0.46, -0.40, 0.65),
        Vec3::new(0.46, -0.355, 2.),
        PANEL,
    );
    block(
        cabin,
        Vec3::new(-0.23, -0.355, 0.767),
        Vec3::new(0.23, -0.155, 1.25),
        LEATHER,
    );
    // Three narrower layers round the seat edges without creating a second seat.
    for (width, depth, height, paint) in [
        (0.218, 0.13, 0.66, LEATHER),
        (0.195, 0.19, 0.63, LEATHER),
        (0.166, 0.205, 0.59, [0.49, 0.40, 0.30]),
    ] {
        block(
            cabin,
            Vec3::new(-width, -0.19, 0.68),
            Vec3::new(width, height, 0.68 + depth),
            paint,
        );
    }
    block(
        cabin,
        Vec3::new(-0.123, 0.54, 0.685),
        Vec3::new(0.123, 0.735, 0.814),
        LEATHER,
    );
    block(
        cabin,
        Vec3::new(-0.39, 0.187, PANEL_POS),
        Vec3::new(0.39, 0.466, PANEL_POS + 0.19),
        PANEL,
    );
    block(
        cabin,
        Vec3::new(-0.40, 0.466, PANEL_POS - 0.035),
        Vec3::new(0.40, 0.494, PANEL_POS + 0.18),
        BLACK,
    );
    block(
        cabin,
        Vec3::new(-0.369, 0.035, PANEL_POS - 0.019),
        Vec3::new(0.369, 0.19, PANEL_POS + 0.14),
        PANEL,
    );
    let mut centered = |part, p, half: Vec3, color| block(part, p - half, p + half, color);
    centered(
        Part::Yoke,
        STICK + Vec3::Y * 0.245,
        Vec3::new(0.025, 0.245, 0.026),
        METAL,
    );
    centered(
        Part::Yoke,
        STICK + Vec3::Y * 0.50,
        Vec3::new(0.043, 0.069, 0.038),
        BLACK,
    );
    centered(
        Part::Yoke,
        STICK + Vec3::new(0., 0.553, -0.026),
        Vec3::splat(0.018),
        GOLD,
    );
    centered(
        cabin,
        THROTTLE - Vec3::Y * 0.210,
        Vec3::new(0.060, 0.055, 0.141),
        PANEL,
    );
    centered(
        Part::Throttle,
        THROTTLE - Vec3::Y * 0.102,
        Vec3::new(0.022, 0.101, 0.027),
        METAL,
    );
    centered(
        Part::Throttle,
        THROTTLE,
        Vec3::new(0.043, 0.026, 0.044),
        BLACK,
    );
    for (part, center, color) in [
        (Part::Ignition, IGNITION, GOLD),
        (Part::Avionics, AVIONICS, WHITE),
        (Part::FlapSelector, FLAPS, WHITE),
    ] {
        centered(part, center, Vec3::splat(0.022), color);
    }
    for (part, side) in [(Part::LeftPedal, 1.), (Part::RightPedal, -1.)] {
        centered(
            part,
            Vec3::new(side * 0.145, -0.25, 1.95),
            Vec3::new(0.056, 0.061, 0.026),
            METAL,
        );
    }
    pieces
}

pub(super) fn geometry() -> &'static Geometry {
    static MESH: OnceLock<Geometry> = OnceLock::new();
    MESH.get_or_init(|| {
        let mut solids = std::array::from_fn(|_| voxels::Voxels::new());
        fuselage(&mut solids);
        surfaces(&mut solids);
        undercarriage(&mut solids);
        propeller(&mut solids);
        let glass = canopy(&mut solids[Part::LeftDoor as usize]);
        let mut controls = cockpit();
        let volumes = std::array::from_fn(|i| solids[i].len() + controls[i].len());
        let mut vertices = Vec::new();
        let mut fine_parts = std::array::from_fn(|_| 0..0);
        let parts = std::array::from_fn(|i| {
            let start = vertices.len() as u32;
            vertices.extend(
                voxels::mesh(solids[i].clone())
                    .into_iter()
                    .map(|v| solid_vertex(v, i)),
            );
            let fine = vertices.len() as u32;
            vertices.extend(
                voxels::mesh_at(std::mem::take(&mut controls[i]), cockpit::EDGE)
                    .into_iter()
                    .map(|v| solid_vertex(v, i)),
            );
            fine_parts[i] = fine..vertices.len() as u32;
            start..vertices.len() as u32
        });
        let displays_start = vertices.len() as u32;
        for (id, center) in [(7, 0.185), (8, -0.185)] {
            let z = PANEL_POS - 0.009;
            rectangle(
                &mut vertices,
                Part::Cabin,
                id,
                [
                    Vec3::new(center + 0.161, 0.440, z),
                    Vec3::new(center - 0.161, 0.440, z),
                    Vec3::new(center - 0.161, 0.215, z),
                    Vec3::new(center + 0.161, 0.215, z),
                ],
            );
        }
        let opaque_count = vertices.len() as u32;
        let mut panes = Vec::new();
        let normals = [Vec3::X, Vec3::NEG_X, Vec3::Z, Vec3::NEG_Z, Vec3::Y];
        for (centers, n) in glass.into_iter().zip(normals) {
            if centers.is_empty() {
                continue;
            }
            let first = vertices.len() as u32;
            let center = centers.iter().sum::<Vec3>() / centers.len() as f32 + n * CELL * 0.5;
            let u = n.any_orthonormal_vector() * (CELL * 0.5);
            let v = n.cross(u);
            for p in centers {
                let face = p + n * CELL * 0.5;
                let implicit = |v: Vec3| {
                    let [w, y, h] = section(CANOPY, STATION - v.z);
                    (v.x / w).powi(2) + ((v.y - y - GROUND) / h).powi(2)
                };
                let gradient = [Vec3::X, Vec3::Y, Vec3::Z].map(|axis| {
                    let d = axis * 0.005;
                    implicit(face + d) - implicit(face - d)
                });
                let start = vertices.len();
                rectangle(
                    &mut vertices,
                    Part::LeftDoor,
                    0,
                    [face - u - v, face + u - v, face + u + v, face - u + v],
                );
                for v in &mut vertices[start..] {
                    v.normal = Vec3::from_array(gradient).normalize_or_zero().to_array();
                }
            }
            panes.push(Pane {
                first,
                count: vertices.len() as u32 - first,
                center,
                part: Part::LeftDoor,
                prop_disc: false,
            });
        }
        let first = vertices.len() as u32;
        let r = PROP_RADIUS;
        rectangle(
            &mut vertices,
            Part::Body,
            9,
            [
                PROP + Vec3::new(-r, r, 0.),
                PROP + Vec3::new(r, r, 0.),
                PROP + Vec3::new(r, -r, 0.),
                PROP + Vec3::new(-r, -r, 0.),
            ],
        );
        panes.push(Pane {
            first,
            count: 6,
            center: PROP,
            part: Part::Body,
            prop_disc: true,
        });
        Geometry {
            prop: parts[Part::Prop as usize].clone(),
            parts,
            fine_parts,
            displays_start,
            volumes,
            vertices,
            opaque_count,
            panes,
            solids,
        }
    })
}

pub(crate) fn joints(pose: Presentation, rig: Rig) -> [Mat4; Part::COUNT] {
    let mut joints = [Mat4::IDENTITY; Part::COUNT];
    let [roll, pitch, throttle] = pose.controls.to_array();
    joints[Part::Prop as usize] = turn(PROP, Mat4::from_rotation_z(pose.prop_angle));
    joints[Part::LeftDoor as usize] = turn(
        Vec3::new(-0.43, 0.48, 1.17),
        Mat4::from_rotation_z(1.21 * rig.doors[0]),
    );
    for (side, flap, aileron, wheel, strut, i) in [
        (
            1.,
            Part::LeftFlap,
            Part::LeftAileron,
            Part::LeftWheel,
            Part::LeftStrut,
            1,
        ),
        (
            -1.,
            Part::RightFlap,
            Part::RightAileron,
            Part::RightWheel,
            Part::RightStrut,
            0,
        ),
    ] {
        for (part, fraction, x, angle) in [
            (flap, 0.72, 0.79, -FLAP_TRAVEL * rig.flaps),
            (aileron, 0.73, 4.35, -AILERON_TRAVEL * roll * side),
        ] {
            let [lead, chord, y] = surface(false, x / SPAN);
            let axis = Vec3::new(1., side * 0.0525, side * (fraction * 0.65 - 0.53) / SPAN);
            joints[part as usize] = turn(
                Vec3::new(side * x, y, lead - fraction * chord),
                Mat4::from_axis_angle(axis.normalize(), angle),
            );
        }
        let compression = pose.gear_compression[i];
        joints[strut as usize] = turn(
            point(0., 1.55, 3.91),
            Mat4::from_scale(Vec3::new(1., 1. - compression / 1.22, 1.)),
        );
        joints[wheel as usize] = Mat4::from_translation(Vec3::Y * compression)
            * turn(
                MAIN.with_x(side * MAIN.x),
                Mat4::from_rotation_x(pose.wheel_turn[i]),
            );
    }
    let [lead, chord, y] = surface(true, 0.);
    joints[Part::Elevator as usize] = turn(
        Vec3::new(0., y, lead - 0.69 * chord),
        Mat4::from_rotation_x(elevator_deflection(trimmed_pitch(
            pitch,
            pose.instruments.pitch_trim,
        ))),
    );
    let [front, rear, _] = fin(0.20);
    let hinge = front + (rear - front) * 0.69;
    joints[Part::Rudder as usize] = turn(
        Vec3::new(0., 0.2, hinge),
        Mat4::from_axis_angle(
            Vec3::new(0., 1., -0.35).normalize(),
            RUDDER_TRAVEL * pose.rudder,
        ),
    );
    let compression = pose.gear_compression[2];
    let steer = if pose.instruments.grounded {
        nose_wheel_steering(pose.rudder)
    } else {
        0.
    };
    let steering = turn(NOSE, Mat4::from_rotation_y(steer));
    joints[Part::NoseGear as usize] = steering
        * turn(
            point(0., 1.48, 1.54),
            Mat4::from_scale(Vec3::new(1., 1. - compression / 1.235, 1.)),
        );
    joints[Part::NoseWheel as usize] = Mat4::from_translation(Vec3::Y * compression)
        * steering
        * turn(NOSE, Mat4::from_rotation_x(pose.wheel_turn[2]));
    joints[Part::Yoke as usize] = turn(
        STICK,
        Mat4::from_euler(glam::EulerRot::XYZ, pitch * 0.28, 0., roll * 0.26),
    );
    joints[Part::Throttle as usize] = turn(
        THROTTLE - Vec3::Y * 0.21,
        Mat4::from_rotation_x(0.53 - 1.06 * throttle),
    );
    for (part, travel) in [
        (Part::LeftPedal, pose.rudder),
        (Part::RightPedal, -pose.rudder),
    ] {
        joints[part as usize] = Mat4::from_translation(Vec3::Z * travel * 0.037);
    }
    joints
}

pub(super) fn controls() -> [(CockpitControl, Part, Vec3, f32); 4] {
    [
        (CockpitControl::Throttle, Part::Throttle, THROTTLE, 0.060),
        (CockpitControl::Ignition, Part::Ignition, IGNITION, 0.038),
        (CockpitControl::Avionics, Part::Avionics, AVIONICS, 0.038),
        (CockpitControl::Flaps, Part::FlapSelector, FLAPS, 0.038),
    ]
}
