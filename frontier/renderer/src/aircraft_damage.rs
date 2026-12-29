//! Aircraft structural description and its mapping to actual model-local voxels.
use crate::aircraft_model::{da62, scout, sr71, ModelKind};
use crate::{
    aircraft,
    aircraft_model::{self, Part},
    destruction,
};
use frontier_runtime::structure::{Joint, Load, Member, Node, Structure};
use glam::{DVec3, IVec3, Mat3, Mat4, Quat, Vec3};
use std::sync::{Arc, OnceLock};

use aircraft::airframe::{FIN_HEIGHT, FIN_ROOT, TAIL, WING};

pub const ENGINES: usize = 36;
pub const REAR_DOOR: usize = 38;
pub const COUNT: usize = 39;
pub const INTACT: u64 = (1 << ENGINES) - 1;
pub fn intact(kind: ModelKind) -> u64 {
    match kind {
        ModelKind::Da62 => (1 << COUNT) - 1,
        ModelKind::Skyhawk => INTACT,
        ModelKind::Sr71 => 1 | (1 << NOSE) | (7 << GEAR_FIRST) | (3 << ENGINES),
        ModelKind::Scout => INTACT & !(1 << (DOOR_FIRST + 1)),
    }
}
pub const TAILCONE: usize = 17;
pub const TAIL_FIRST: usize = 18;
pub const FIN_FIRST: usize = 26;
pub const NOSE: usize = 30;
pub const GEAR_FIRST: usize = 31;
const DOOR_FIRST: usize = 34;
pub(crate) const EDGE: f32 = 0.0625;

pub fn live(mask: u64, node: usize) -> bool {
    mask & (1 << node) != 0
}

pub fn section_node(index: usize) -> usize {
    match index {
        0..16 => 1 + index,
        16..24 => TAIL_FIRST + index - 16,
        _ => FIN_FIRST + index - 24,
    }
}

pub fn wing_flex(kind: ModelKind, structure: &Structure<COUNT>, active: u64) -> [f32; 2] {
    let model = asset_for(kind);
    let span = wing_span(kind);
    let dx = span / 8.;
    std::array::from_fn(|side| {
        let sign = if side == 0 { 1. } else { -1. };
        (0..8)
            .filter(|i| live(active, 1 + side * 8 + i))
            .map(|i| {
                let n = 1 + side * 8 + i;
                let load = structure.reaction(n);
                let node = model.structure[n];
                let joint = node.joint.unwrap();
                let moment = load.moment + (node.center - joint.anchor).cross(load.force);
                let u = i as f32 / 8.;
                let rigidity = if kind == ModelKind::Da62 { 2.3 } else { 1. }
                    * (1_580_000. * (1. - u).powi(2) + 185_000.);
                sign * moment.z / rigidity * (span - (i as f32 + 0.5) * dx) * dx
            })
            .sum::<f32>()
            .clamp(-0.18, 0.30)
    })
}

fn wing_span(kind: ModelKind) -> f32 {
    match kind {
        ModelKind::Da62 => da62::SPAN,
        ModelKind::Sr71 => 8.47,
        ModelKind::Scout => scout::SPAN,
        ModelKind::Skyhawk => WING.span,
    }
}

pub fn flex_point(kind: ModelKind, mut p: Vec3, x: f32, flex: [f32; 2]) -> Vec3 {
    p.y += flex_profile(kind, x, flex).0;
    p
}

pub(super) fn flex_profile(kind: ModelKind, x: f32, flex: [f32; 2]) -> (f32, f32) {
    let width = wing_span(kind) - 0.6;
    let span = ((x.abs() - 0.6) / width).clamp(0., 1.);
    let tip = flex[usize::from(x < 0.)];
    (tip * span * span, 2. * tip * span * x.signum() / width)
}

fn strip(p: Vec3, root: usize, count: usize, span: f32) -> usize {
    root + usize::from(p.x < 0.) * count
        + ((p.x.abs() / span * count as f32) as usize).min(count - 1)
}

pub fn owner(part: Part, cell: IVec3) -> usize {
    let p = (cell.as_vec3() + Vec3::splat(0.5)) * EDGE;
    match part {
        Part::Prop => NOSE,
        Part::LeftDoor => DOOR_FIRST,
        Part::RightDoor => DOOR_FIRST + 1,
        Part::LeftFlap | Part::RightFlap | Part::LeftAileron | Part::RightAileron => {
            strip(p, 1, 8, WING.span)
        }
        Part::Elevator => strip(p, TAIL_FIRST, 4, TAIL.span),
        Part::Rudder => fin(p),
        Part::RightWheel | Part::RightStrut => GEAR_FIRST,
        Part::LeftWheel | Part::LeftStrut => GEAR_FIRST + 1,
        Part::NoseWheel | Part::NoseGear => GEAR_FIRST + 2,
        Part::Body => {
            let (chord, center, y) = WING.section((p.x.abs() / WING.span).min(1.));
            if p.x.abs() > 0.60
                && (p.y - y).abs() < 0.23
                && (p.z - center).abs() < chord * 0.5 + EDGE
            {
                strip(p, 1, 8, WING.span)
            } else if p.z > 1.19 {
                NOSE
            } else if p.z < -3.78 && p.y > 0.32 && p.x.abs() < 0.18 {
                fin(p)
            } else if p.z < -3.78 && (p.y - 0.22).abs() < 0.12 && p.x.abs() > 0.25 {
                strip(p, TAIL_FIRST, 4, TAIL.span)
            } else if p.z < -2.04 {
                TAILCONE
            } else {
                0
            }
        }
        _ => 0,
    }
}

pub(super) fn owner_for(kind: ModelKind, part: Part, cell: IVec3) -> usize {
    if kind == ModelKind::Skyhawk {
        return owner(part, cell);
    }
    owner_at(kind, part, (cell.as_vec3() + 0.5) * EDGE)
}

pub(super) fn owner_at(kind: ModelKind, part: Part, p: Vec3) -> usize {
    match kind {
        ModelKind::Da62 => da62_owner(part, p),
        ModelKind::Skyhawk => owner(part, (p / EDGE).floor().as_ivec3()),
        ModelKind::Sr71 => match part {
            Part::LeftWheel | Part::LeftStrut => GEAR_FIRST+1,
            Part::RightWheel | Part::RightStrut => GEAR_FIRST,
            Part::NoseWheel | Part::NoseGear => GEAR_FIRST+2,
            _ if p.z>14. => NOSE,
            _ if p.x.abs()>3.6 && p.x.abs()<6.2 => ENGINES+usize::from(p.x<0.),
            _ => 0,
        },
        ModelKind::Scout => scout_owner(part, p),
    }
}

fn scout_owner(part: Part, p: Vec3) -> usize {
    let x = p.x.abs();
    let wing = || strip(p, 1, 8, scout::SPAN);
    let tail = || strip(p, TAIL_FIRST, 4, scout::TAIL_SPAN);
    let fin = || FIN_FIRST + (((p.y - scout::FIN_ROOT) / scout::FIN_HEIGHT * 4.) as usize).min(3);
    match part {
        Part::Prop => NOSE,
        Part::LeftDoor => DOOR_FIRST,
        Part::LeftFlap | Part::RightFlap | Part::LeftAileron | Part::RightAileron => wing(),
        Part::Elevator => tail(),
        Part::Rudder => fin(),
        Part::RightWheel | Part::RightStrut => GEAR_FIRST,
        Part::LeftWheel | Part::LeftStrut => GEAR_FIRST + 1,
        Part::NoseWheel | Part::NoseGear => GEAR_FIRST + 2,
        Part::Body => {
            let [lead, chord, y] = scout::surface(false, x / scout::SPAN);
            if x > 0.625 && (lead - chord - EDGE..lead + EDGE).contains(&p.z) && (p.y - y).abs() < 0.23 {
                return wing();
            }
            let [lead, chord, y] = scout::surface(true, x / scout::TAIL_SPAN);
            if x > 0.16 && x < scout::TAIL_SPAN + EDGE && (lead - chord - EDGE..lead + EDGE).contains(&p.z)
                && (p.y - y).abs() < 0.115 {
                return tail();
            }
            let [lead, trailing, _] = scout::fin(p.y);
            if x < 0.15 && p.y > scout::FIN_ROOT && (trailing - EDGE..lead + EDGE).contains(&p.z) {
                return fin();
            }
            if p.z > 1.94 { return NOSE; }
            if p.z < -1.92 { return TAILCONE; }
            0
        }
        _ => 0,
    }
}

pub(super) fn da62_owner(part: Part, p: Vec3) -> usize {
    let x = p.x.abs();
    let side = usize::from(p.x < 0.);
    let tail = || strip(p, TAIL_FIRST, 4, da62::TAIL_SPAN);
    let fin = || FIN_FIRST + (((p.y - da62::FIN_ROOT) / da62::FIN_HEIGHT * 4.) as usize).min(3);
    match part {
        Part::Prop => ENGINES,
        Part::RightProp => ENGINES + 1,
        Part::LeftDoor => DOOR_FIRST,
        Part::RightDoor => DOOR_FIRST + 1,
        Part::RearDoor => REAR_DOOR,
        Part::LeftFlap | Part::RightFlap | Part::LeftAileron | Part::RightAileron => {
            strip(p, 1, 8, da62::SPAN)
        }
        Part::Elevator => tail(),
        Part::Rudder => fin(),
        Part::RightWheel | Part::RightStrut => GEAR_FIRST,
        Part::LeftWheel | Part::LeftStrut => GEAR_FIRST + 1,
        Part::NoseWheel | Part::NoseGear => GEAR_FIRST + 2,
        Part::Body => {
            if p.z < -4.70 && p.y >= 1.29 && x >= 0.095 {
                return tail();
            }
            if p.z < -3.65 && p.y > 0.39 && x < 0.16 {
                return fin();
            }
            if (1.37..2.13).contains(&x) && (-1.88..1.46).contains(&p.z) {
                let [lead, chord, height] = da62::surface(false, x / da62::SPAN);
                let outside_wing =
                    !(lead - chord..lead).contains(&p.z) || (p.y - height).abs() > 0.145;
                if (-0.47..0.34).contains(&p.y) && outside_wing {
                    return ENGINES + side;
                }
            }
            if x > 0.72 && p.z > -2. && p.z < 1.54 {
                return strip(p, 1, 8, da62::SPAN);
            }
            if p.z > 1.17 {
                return NOSE;
            }
            if p.z < -3.05 {
                return TAILCONE;
            }
            0
        }
        _ => 0,
    }
}

fn fin(p: Vec3) -> usize {
    FIN_FIRST + (((p.y - FIN_ROOT).max(0.) / FIN_HEIGHT * 4.) as usize).min(3)
}

pub struct Asset {
    pub structure: [Node; COUNT],
    pub order: [usize; COUNT - 1],
    pub probes: [Vec<Vec3>; COUNT],
    pub inertia: [Mat3; COUNT],
    pub(crate) cells: [Vec<(Part, IVec3, [f32; 3])>; COUNT],
    surface_cells: [Vec<usize>; COUNT],
    pub part_nodes: [u64; Part::COUNT],
}

fn joint(kind: ModelKind, node: usize, p: Vec3) -> Option<Joint> {
    let twin = kind == ModelKind::Da62;
    let (mut parent, mut anchor, axes, mut forces, mut moments, toughness) = match node {
        0 => return None,
        1..17 => {
            let index = (node - 1) % 8;
            let u = index as f32 / 8.;
            let side = p.x.signum();
            let (_, z, y) = WING.section(u);
            let taper = (1. - u).powf(1.45) + 0.035;
            (
                if index == 0 { 0 } else { node - 1 },
                Vec3::new(side * (u * WING.span).max(0.55), y, z),
                Mat3::IDENTITY,
                Vec3::new(29_000., 29_000., 21_000.) * taper,
                Vec3::new(12_000., 24_000., 39_000.) * taper,
                0.24,
            )
        }
        TAILCONE => (
            0,
            Vec3::new(0., 0.06, -2.04),
            Mat3::IDENTITY,
            Vec3::splat(28_000.),
            Vec3::splat(18_000.),
            0.23,
        ),
        TAIL_FIRST..FIN_FIRST => {
            let index = (node - TAIL_FIRST) % 4;
            let u = index as f32 / 4.;
            let (_, z, y) = TAIL.section(u);
            let taper = 1. - 0.82 * u;
            (
                if index == 0 { TAILCONE } else { node - 1 },
                Vec3::new(p.x.signum() * u * TAIL.span, y, z),
                Mat3::IDENTITY,
                Vec3::splat(8_000. * taper),
                Vec3::splat(3_300. * taper),
                0.18,
            )
        }
        FIN_FIRST..NOSE => {
            let u = (node - FIN_FIRST) as f32 / 4.;
            let taper = 1. - 0.82 * u;
            (
                if node == FIN_FIRST {
                    TAILCONE
                } else {
                    node - 1
                },
                Vec3::new(0., FIN_ROOT + u * FIN_HEIGHT, -4.9),
                Mat3::from_rotation_z(std::f32::consts::FRAC_PI_2),
                Vec3::splat(6_800. * taper),
                Vec3::splat(2_600. * taper),
                0.16,
            )
        }
        NOSE => (
            0,
            Vec3::new(0., -0.04, 1.19),
            Mat3::IDENTITY,
            Vec3::splat(66_000.),
            Vec3::splat(34_000.),
            0.21,
        ),
        GEAR_FIRST..DOOR_FIRST => (
            0,
            Vec3::new(p.x * 0.57, -0.48, p.z),
            Mat3::IDENTITY,
            Vec3::new(19_000., 49_000., 19_000.),
            Vec3::splat(12_000.),
            0.16,
        ),
        ENGINES..REAR_DOOR => (
            strip(p, 1, 8, da62::SPAN),
            da62::PROP.with_x(p.x),
            Mat3::IDENTITY,
            Vec3::splat(48_000.),
            Vec3::splat(27_000.),
            0.19,
        ),
        _ => (
            0,
            Vec3::new(p.x, 0.16, 0.35),
            Mat3::IDENTITY,
            Vec3::splat(9_500.),
            Vec3::splat(4_100.),
            0.14,
        ),
    };
    if kind == ModelKind::Sr71 {
        // The delta wing and fuselage share the root. In particular an
        // engine cannot attach to one of the absent light-aircraft spars.
        parent = 0;
        anchor = match node {
            NOSE => Vec3::new(0., p.y, 14.),
            GEAR_FIRST..DOOR_FIRST => sr71::TREAD[node - GEAR_FIRST].with_y(-0.12),
            ENGINES..REAR_DOOR => p.with_x(3.6 * p.x.signum()),
            _ => unreachable!("unexpected jet joint"),
        };
    }
    if twin {
        match node {
            1..17 => {
                let u = ((node - 1) % 8) as f32 / 8.;
                let [lead, chord, y] = da62::surface(false, u);
                anchor = Vec3::new(
                    p.x.signum() * (u * da62::SPAN).max(0.71),
                    y,
                    lead - 0.45 * chord,
                );
            }
            TAILCONE => anchor = Vec3::new(0., 0.04, -3.05),
            TAIL_FIRST..FIN_FIRST => {
                let u = ((node - TAIL_FIRST) % 4) as f32 / 4.;
                let [lead, chord, y] = da62::surface(true, u);
                anchor = Vec3::new(p.x.signum() * u * da62::TAIL_SPAN, y, lead - 0.45 * chord);
                if u == 0. {
                    parent = NOSE - 1;
                }
            }
            FIN_FIRST..NOSE => {
                anchor = Vec3::new(
                    0.,
                    da62::FIN_ROOT + ((node - FIN_FIRST) as f32 / 4.) * da62::FIN_HEIGHT,
                    -5.30,
                )
            }
            GEAR_FIRST..=32 => parent = ENGINES + usize::from(p.x < 0.),
            _ => {}
        }
        if node < ENGINES {
            forces *= 1.85;
            moments *= 2.15;
        }
    }
    if kind == ModelKind::Scout {
        match node {
            1..17 => {
                let u = ((node - 1) % 8) as f32 / 8.;
                let [lead, chord, y] = scout::surface(false, u);
                anchor = Vec3::new(p.x.signum() * (u * scout::SPAN).max(0.61), y, lead - 0.34 * chord);
            }
            TAILCONE => anchor = Vec3::new(0., -0.09, -1.92),
            TAIL_FIRST..FIN_FIRST => {
                let u = ((node - TAIL_FIRST) % 4) as f32 / 4.;
                let [lead, chord, y] = scout::surface(true, u);
                anchor = Vec3::new(p.x.signum() * u * scout::TAIL_SPAN, y, lead - 0.40 * chord);
            }
            FIN_FIRST..NOSE => {
                let y = scout::FIN_ROOT + (node - FIN_FIRST) as f32 * scout::FIN_HEIGHT / 4.;
                let [lead, rear, _] = scout::fin(y);
                anchor = Vec3::new(0., y, 0.6 * lead + 0.4 * rear);
            }
            NOSE => anchor = Vec3::new(0., -0.05, 1.94),
            GEAR_FIRST..DOOR_FIRST => anchor = Vec3::new(p.x * 0.4, -0.47, p.z),
            DOOR_FIRST => anchor = Vec3::new(-0.43, 0.48, 1.17),
            _ => {}
        }
        let strength = if node == DOOR_FIRST { 1. } else { 2.25 };
        forces *= strength;
        moments *= strength;
    }
    Some(Joint {
        parent,
        anchor,
        axes,
        // Spars carry the bulk of the load. The lower-toughness skin can
        // yield first, transferring its load to the structural members.
        members: std::array::from_fn(|i| {
            let stiffness = [0.53, 0.32, 0.15][i];
            let strength = [0.57, 0.34, 0.105][i];
            Member {
                force: forces * strength,
                moment: moments * strength,
                stiffness,
                toughness: toughness * [1.15, 0.87, 0.43][i],
            }
        }),
    })
}

fn mass(kind: ModelKind, node: usize) -> f32 {
    if kind == ModelKind::Da62 {
        return match node {
            0 => 0.,
            1..17 => [24., 31., 29., 19., 17., 12., 8., 5.][(node - 1) % 8],
            TAILCONE => 72.,
            TAIL_FIRST..FIN_FIRST => 4.4,
            FIN_FIRST..NOSE => 5.,
            NOSE => 58.,
            GEAR_FIRST..DOOR_FIRST => 22.,
            ENGINES..REAR_DOOR => 201.,
            _ => 12.,
        };
    }
    if kind == ModelKind::Scout {
        return match node {
            0 => 0.,
            1..17 => [26., 25., 23., 17., 14., 11., 7., 4.][(node - 1) % 8],
            TAILCONE => 64.,
            TAIL_FIRST..FIN_FIRST => 4.,
            FIN_FIRST..NOSE => 5.,
            NOSE => 247.,
            GEAR_FIRST..DOOR_FIRST => 21.,
            _ => 13.,
        };
    }
    match node {
        0 => 0.,
        1..17 => [11., 21., 17., 10., 7., 6., 5., 4.][(node - 1) % 8],
        TAILCONE => 42.,
        TAIL_FIRST..FIN_FIRST => 2.4,
        FIN_FIRST..NOSE => 2.5,
        NOSE => 135.,
        GEAR_FIRST..DOOR_FIRST => 13.,
        _ => 9.,
    }
}

#[cfg(test)]
pub fn asset() -> &'static Asset {
    asset_for(ModelKind::Skyhawk)
}

pub fn asset_for(kind: ModelKind) -> &'static Asset {
    static ASSET: OnceLock<Asset> = OnceLock::new();
    static DIAMOND: OnceLock<Asset> = OnceLock::new();
    static SCOUT: OnceLock<Asset> = OnceLock::new();
    static JET: OnceLock<Asset> = OnceLock::new();
    let cache = match kind {
        ModelKind::Sr71 => &JET,
        ModelKind::Skyhawk => &ASSET,
        ModelKind::Da62 => &DIAMOND,
        ModelKind::Scout => &SCOUT,
    };
    cache.get_or_init(|| {
        let solids = aircraft_model::structural_cells(kind);
        if kind == ModelKind::Da62 {
            aircraft_model::da62_details();
        }
        let mut points: [Vec<Vec3>; COUNT] = std::array::from_fn(|_| Vec::new());
        let mut groups: [Vec<(Part, IVec3, [f32; 3])>; COUNT] = std::array::from_fn(|_| Vec::new());
        for part in Part::ALL {
            let mut cells: Vec<_> = solids[part as usize].keys().copied().collect();
            cells.sort_unstable_by_key(|p| (p.x, p.y, p.z));
            for cell in cells {
                let owner = owner_for(kind, part, cell);
                points[owner].push((cell.as_vec3() + Vec3::splat(0.5)) * EDGE);
                groups[owner].push((part, cell, solids[part as usize][&cell]));
            }
        }
        let mut part_nodes = [0u64; Part::COUNT];
        let surface_cells = std::array::from_fn(|owner| {
            groups[owner].iter().enumerate().filter_map(|(index, &(part, cell, _))| {
                part_nodes[part as usize] |= 1 << owner;
                let cells = &solids[part as usize];
                [IVec3::X, IVec3::Y, IVec3::Z].into_iter()
                    .any(|d| !cells.contains_key(&(cell+d)) || !cells.contains_key(&(cell-d)))
                    .then_some(index)
            }).collect()
        });
        let jet = kind == ModelKind::Sr71;
        let count = points.iter().map(Vec::len).sum::<usize>() as f32;
        let mut structure = std::array::from_fn(|i| {
            if !live(intact(kind), i) {
                return Node {
                    center: Vec3::ZERO,
                    mass: 0.,
                    joint: None,
                };
            }
            assert!(!points[i].is_empty(), "empty structural assembly {i}");
            let center = points[i].iter().sum::<Vec3>() / points[i].len() as f32;
            Node {
                center,
                mass: if jet && i != 0 {
                    sr71::MASS * (points[i].len() as f32 / count)
                } else { mass(kind, i) },
                joint: joint(kind, i, center),
            }
        });
        let mut inertia = std::array::from_fn(|i| {
            let node = structure[i];
            let voxel_mass = node.mass / points[i].len().max(1) as f32;
            points[i].iter().fold(
                Mat3::from_diagonal(Vec3::splat(node.mass * EDGE * EDGE / 6.)),
                |m, p| m + point_inertia(*p - node.center) * voxel_mass,
            )
        });
        if jet {
            balance_jet(&mut structure, &mut inertia);
        }
        let probes = std::array::from_fn(|i| {
            let xs = &points[i];
            support_points(xs)
        });
        let mut order = std::array::from_fn(|i| i + 1);
        if kind == ModelKind::Da62 {
            let depth = |mut i: usize| {
                let mut steps = 0;
                while let Some(joint) = structure[i].joint {
                    i = joint.parent;
                    steps += 1;
                    assert!(steps < COUNT, "cycle in DA62 attachments");
                }
                steps
            };
            order.sort_by_key(|&i| depth(i));
        }
        Asset {
            structure,
            order,
            probes,
            inertia,
            cells: groups,
            surface_cells,
            part_nodes,
        }
    })
}

fn support_points(xs: &[Vec3]) -> Vec<Vec3> {
    let mut probes = Vec::new();
    for direction in [
        Vec3::X,
        -Vec3::X,
        Vec3::Y,
        -Vec3::Y,
        Vec3::Z,
        -Vec3::Z,
        Vec3::new(1., -1., 0.),
        Vec3::new(-1., -1., 0.),
        Vec3::new(0., -1., 1.),
        Vec3::new(0., -1., -1.),
    ] {
        if let Some((_, p)) = xs.iter().map(|&p| (p.dot(direction), p))
            .max_by(|a,b| a.0.total_cmp(&b.0)) {
            let point = p + direction.signum() * (EDGE * 0.49) * direction.abs().min(Vec3::ONE);
            if !probes.contains(&point) {
                probes.push(point);
            }
        }
    }
    probes
}

pub use crate::physics::point_inertia;

const FRAGMENT_INERTIA: f32 = 0.010;

fn root_properties(
    structure: &[Node; COUNT], active: u64, mass: f32, cg: Vec3,
) -> (f32, Vec3) {
    let parts = structure.iter().enumerate().skip(1).filter(|(i, _)| live(active, *i));
    let root_mass = mass - parts.clone().map(|(_, n)| n.mass).sum::<f32>();
    let root_center =
        (cg * mass - parts.map(|(_, n)| n.center * n.mass).sum::<Vec3>()) / root_mass;
    (root_mass, root_center)
}

// Start with uniform native-cell mass for detachable jet assemblies.
// Assign the remainder to the airframe, retaining the flight CG and tensor.
// If outboard mass exceeds a principal second moment, halve the common
// density until the root covariance is positive definite. This runs once.
fn balance_jet(nodes: &mut [Node; COUNT], inertia: &mut [Mat3; COUNT]) {
    let mask = intact(ModelKind::Sr71);
    let full = Mat3::from_diagonal((sr71::INERTIA_PER_MASS - FRAGMENT_INERTIA) * sr71::MASS);
    for _ in 0..32 {
        let (mass, center) = root_properties(nodes, mask, sr71::MASS, Vec3::ZERO);
        let mut root = full - point_inertia(center) * mass;
        for i in 1..COUNT {
            root -= inertia[i] + point_inertia(nodes[i].center) * nodes[i].mass;
        }
        // Covariance = trace(I)/2 * identity - I. Strict diagonal
        // dominance with positive diagonal suffices for this symmetric matrix.
        let diagonal = Vec3::new(root.x_axis.x, root.y_axis.y, root.z_axis.z);
        let covariance = Vec3::splat(diagonal.element_sum() * 0.5) - diagonal;
        let off = root.abs() * Vec3::ONE - diagonal.abs();
        if covariance.cmpgt(off).all() {
            inertia[0] = root;
            return;
        }
        for i in 1..COUNT {
            nodes[i].mass *= 0.5;
            inertia[i] = inertia[i] * 0.5;
        }
    }
    unreachable!("invalid jet geometry or flight tensor");
}

pub struct Damage {
    pub kind: ModelKind,
    pub active: u64,
    pub structure: Structure<COUNT>,
    pub fragments: Vec<destruction::Fragment>,
    pub impacts: Vec<destruction::Impact>,
    pub clearance: destruction::Clearance,
    pub peak_seen: f32,
}

impl Default for Damage {
    fn default() -> Self {
        Self {
            kind: ModelKind::Skyhawk,
            active: INTACT,
            structure: Structure::default(),
            fragments: Vec::new(),
            impacts: Vec::new(),
            clearance: Default::default(),
            peak_seen: 0.,
        }
    }
}

#[path = "aircraft_fragment_checkpoint.rs"]
mod checkpoint;
#[path = "aircraft_fragment_loads.rs"]
mod fragment_loads;

#[derive(Clone)]
pub struct FragmentStructure {
    kind: ModelKind,
    mask: u64,
    structure: Structure<COUNT>,
    joints: [Mat4; Part::COUNT],
    root_mass: f32,
    root_center: Vec3,
    excluded: Vec<Chip>,
    flex: [f32; 2],
}

#[derive(Clone, Copy)]
struct Chip {
    node: usize,
    part: Part,
    cell: IVec3,
    color: [f32; 3],
    center: Vec3,
    mass: f32,
}

pub fn pose_joints(pose: aircraft::Presentation) -> [Mat4; Part::COUNT] {
    pose.kind.joints(pose, aircraft_model::Rig::flight(pose))
}

impl FragmentStructure {
    pub(crate) fn joint_at(&self, center: Vec3, local: Vec3) -> Option<usize> {
        if self.mask.count_ones() <= 1 {
            return None;
        }
        self.hull(center).contact_station(local, self)
    }

    pub(crate) fn hull(&self, center: Vec3) -> aircraft::hull::Hull {
        aircraft::hull::Hull::from_assembly(aircraft::hull::Assembly {
            kind: self.kind, attached: self.mask, flex: self.flex, joints: &self.joints, center,
        })
    }

    pub(crate) fn ejected(&self, part: Part, cell: IVec3) -> bool {
        self.excluded.iter().any(|chip| chip.part == part && chip.cell == cell)
    }

    pub(crate) fn solid_contact(
        &self, world: &frontier_world::World, from: destruction::Pose, to: destruction::Pose,
        center: Vec3, ground: Option<&mut aircraft::hull::TerrainPages>,
    ) -> Option<destruction::Contact> {
        let body = aircraft::hull::Assembly {
            kind: self.kind, attached: self.mask, flex: self.flex, joints: &self.joints, center,
        };
        // Detached gear has no suspension. Ejected cells now belong to
        // independent bodies and must no longer hit on the assembly.
        body.solid_contact(world, from, to, false, ground, |part, cell| self.ejected(part, cell))
    }

    fn create(
        &self,
        mask: u64,
        origin: DVec3,
        orientation: Quat,
        cg_world: DVec3,
        velocity: Vec3,
        angular: Vec3,
    ) -> destruction::Fragment {
        let asset = asset_for(self.kind);
        let mass_of = |i| self.station(asset, i).0;
        let members = || (0..COUNT).filter(|&i| live(mask, i));
        let center_of = |i| self.station(asset, i).1;
        let excluded = || self.excluded.iter().filter(|chip| live(mask, chip.node));
        let mass =
            members().map(mass_of).sum::<f32>() - excluded().map(|chip| chip.mass).sum::<f32>();
        let center = (members().map(|i| center_of(i) * mass_of(i)).sum::<Vec3>()
            - excluded().map(|chip| chip.center * chip.mass).sum::<Vec3>())
            / mass;
        let inertia = members().fold(Mat3::from_diagonal(Vec3::splat(mass * FRAGMENT_INERTIA)), |m, i| {
            let r = center_of(i) - center;
            let local = self.station(asset, i).2;
            m + local + point_inertia(r) * mass_of(i)
        }) - excluded().fold(Mat3::ZERO, |m, chip| {
            m + point_inertia(chip.center - center) * chip.mass
        });
        // Suppress reduction-order roundoff on intact rigid handoff and
        // reload. Secondary splits still use each member's native tensor.
        let (mass, center, inertia) = if self.kind == ModelKind::Sr71
            && mask == intact(self.kind) && self.excluded.is_empty()
        {
            (sr71::MASS, Vec3::ZERO, Mat3::from_diagonal(sr71::MASS * sr71::INERTIA_PER_MASS))
        } else { (mass, center, inertia) };
        let mut collision_points = Vec::new();
        let mut positions = Vec::new();
        let mut vertices = Vec::new();
        let mut lo = Vec3::splat(f32::INFINITY);
        let mut hi = Vec3::splat(f32::NEG_INFINITY);
        let mut corner = Vec3::ZERO;
        let mut parts: [std::collections::HashMap<IVec3, [f32; 3]>; Part::COUNT] =
            std::array::from_fn(|_| std::collections::HashMap::new());
        for i in members() {
            for &(part, cell, paint) in &asset.cells[i] {
                if !self
                    .excluded
                    .iter()
                    .any(|chip| chip.part == part && chip.cell == cell)
                {
                    parts[part as usize].insert(cell, paint);
                }
            }
        }
        for part in Part::ALL {
            let cells = std::mem::take(&mut parts[part as usize]);
            if cells.is_empty() {
                continue;
            }
            let joint = self.joints[part as usize];
            corner = corner.max(Mat3::from_mat4(joint).abs() * Vec3::splat(EDGE * 0.5));
            let first = positions.len();
            let mut coords: Vec<_> = cells.keys().copied().collect();
            coords.sort_unstable_by_key(|p| (p.x, p.y, p.z));
            for p in coords {
                let rest = (p.as_vec3() + Vec3::splat(0.5)) * EDGE;
                let moved = joint.transform_point3(rest);
                let point = if (1..17).contains(&owner_for(self.kind, part, p)) {
                    flex_point(self.kind, moved, rest.x, self.flex)
                } else {
                    moved
                } - center;
                lo = lo.min(point);
                hi = hi.max(point);
                positions.push(point);
            }
            if crate::physics::enabled() {
                if let Some(group) = destruction::CellGroup::new(joint, EDGE, &positions[first..]) {
                    collision_points.push(group);
                }
            }
            // Coarse occupancy represents the contact shape of fine-only gear and
            // propellers. Render those parts from their own detail lattice.
            let cells = if self.kind == ModelKind::Da62 {
                let original = &aircraft_model::solid_parts_for(self.kind)[part as usize];
                cells
                    .into_iter()
                    .filter(|(p, _)| original.contains_key(p))
                    .collect()
            } else {
                cells
            };
            aircraft_model::fragment_part(
                self.kind,
                cells,
                part,
                joint,
                center,
                self.flex,
                &mut vertices,
            );
        }
        if self.kind == ModelKind::Da62 {
            aircraft_model::da62_fragment_details(
                mask,
                &self.joints,
                center,
                self.flex,
                &mut vertices,
            );
        }
        // Build contact extrema for each occupied segment, preserving the
        // leading and trailing edges of long, slender fragments.
        let mut probes = Vec::new();
        let size = hi - lo;
        let axis = (0..3).max_by(|&a, &b| size[a].total_cmp(&size[b])).unwrap();
        let width = (hi[axis] - lo[axis]).max(EDGE);
        let count = (width / 0.75).ceil().clamp(1., 12.) as usize;
        let mut groups = vec![Vec::new(); count];
        let wet = destruction::Samples::new(positions.len(),EDGE,|i|positions[i]);
        for p in positions {
            let group = (((p[axis] - lo[axis]) / width * count as f32) as usize).min(count - 1);
            groups[group].push(p);
        }
        for points in &groups {
            probes.extend(support_points(points));
        }
        let world_center = origin + (orientation * center).as_dvec3();
        // A support probe need not be the farthest voxel corner. Include
        // the entire posed box in terrain and edit clearance certificates.
        let radius = f64::from((lo.abs().max(hi.abs()) + corner).length()) * 1.0001 + 0.001;
        destruction::Fragment {
            runtime_id: crate::falling_body::next_body_id(),
            pose: destruction::Pose {
                center: world_center,
                orientation,
            },
            velocity: velocity + angular.cross((world_center - cg_world).as_vec3()),
            angular,
            shape: Arc::new(destruction::Shape {
                collision_points: collision_points.into_boxed_slice(),
                wet,
                pressure_centers: destruction::pressure_centers(&vertices),
                vertices,
                probe_radius: radius.max(destruction::probe_radius(probes.iter().copied())),
                probes,
                mass,
                center,
                size: hi - lo + Vec3::splat(EDGE),
                inverse_inertia: inertia.inverse(),
            }),
            source: Some(Self {
                kind: self.kind,
                mask,
                structure: self.structure.clone(),
                joints: self.joints,
                root_mass: self.root_mass,
                root_center: self.root_center,
                excluded: excluded().copied().collect(),
                flex: self.flex,
            }),
            sleep: 0.,
            clock: 0.,

        }
    }

    fn detach(
        &mut self,
        mask: u64,
        origin: DVec3,
        orientation: Quat,
        cg_world: DVec3,
        velocity: Vec3,
        angular: Vec3,
        chips_out: &mut Vec<destruction::Fragment>,
    ) -> destruction::Fragment {
        let asset = asset_for(self.kind);
        let node = [0]
            .into_iter()
            .chain(asset.order)
            .find(|&i| live(mask, i))
            .unwrap();
        let mut chips = Vec::new();
        let mut direction = Vec3::ZERO;
        let mut speed = 0.;
        if let Some(joint) = asset.structure[node].joint {
            let reaction = self.structure.reaction(node);
            let axis = (asset.structure[node].center - joint.anchor).normalize_or_zero();
            direction = (reaction.moment.cross(axis) + reaction.force * 0.3).normalize_or_zero();
            if direction != Vec3::ZERO {
                let stress = reaction.force.length() + reaction.moment.length();
                let count = (stress / 14_000.).ceil().clamp(1., 4.) as usize;
                speed = (stress * 0.000075).sqrt().clamp(0.65, 3.5);
                let mut candidates = Vec::new();
                for &index in &asset.surface_cells[node] {
                    let (part, cell, color) = asset.cells[node][index];
                    if self
                        .excluded
                        .iter()
                        .any(|c| c.part == part && c.cell == cell)
                    {
                        continue;
                    }
                    let rest = (cell.as_vec3() + Vec3::splat(0.5)) * EDGE;
                    let moved = self.joints[part as usize].transform_point3(rest);
                    let center = if (1..17).contains(&node) {
                        flex_point(self.kind, moved, rest.x, self.flex)
                    } else {
                        moved
                    };
                    let delta = center - joint.anchor;
                    let score = delta.dot(axis).abs() - 0.18 * delta.dot(direction);
                    candidates.push((
                        score,
                        Chip {
                            node,
                            part,
                            cell,
                            color,
                            center,
                            mass: asset.structure[node].mass / asset.cells[node].len() as f32,
                        },
                    ));
                }
                let order = |(a, p): &(f32, Chip), (b, q): &(f32, Chip)| {
                    a.total_cmp(b).then_with(|| {
                        (p.part as usize, p.cell.to_array())
                            .cmp(&(q.part as usize, q.cell.to_array()))
                    })
                };
                if candidates.len() > count {
                    candidates.select_nth_unstable_by(count, order);
                    candidates.truncate(count);
                }
                candidates.sort_unstable_by(order);
                chips.extend(candidates.into_iter().map(|(_, c)| c));
                self.excluded.extend(chips.iter().copied());
            }
        }
        let mut body = self.create(mask, origin, orientation, cg_world, velocity, angular);
        let mut recoil = Vec3::ZERO;
        let mut torque = Vec3::ZERO;
        for (index, chip) in chips.into_iter().enumerate() {
            let center = origin + (orientation * chip.center).as_dvec3();
            let ejection = orientation * direction * (speed * (0.74 + 0.12 * index as f32));
            recoil += ejection * chip.mass;
            torque += (center - body.pose.center)
                .as_vec3()
                .cross(ejection * chip.mass);
            chips_out.push(destruction::Fragment::voxel(
                destruction::Pose {
                    center,
                    orientation,
                },
                velocity + angular.cross((center - cg_world).as_vec3()) + ejection,
                angular,
                EDGE,
                chip.mass,
                chip.color,
            ));
        }
        body.velocity -= recoil / body.shape.mass;
        body.angular -=
            orientation * (body.shape.inverse_inertia * (orientation.conjugate() * torque));
        body
    }
}

pub fn separate(
    mask: u64,
    damage: &mut Damage,
    pose: aircraft::Presentation,
    cg: Vec3,
    mass: f32,
    velocity: Vec3,
    omega: Vec3,
) {
    let axes = aircraft::axes(pose.pose);
    let orientation = Quat::from_mat3(&axes);
    let origin = pose.pose.position;
    let cg_world = origin + (axes * cg).as_dvec3();
    let (root_mass, root_center) =
        root_properties(&asset_for(pose.kind).structure, damage.active, mass, cg);
    let mut source = FragmentStructure {
        kind: pose.kind,
        mask,
        structure: damage.structure.clone(),
        joints: pose_joints(pose),
        root_mass,
        root_center,
        excluded: Vec::new(),
        flex: pose.wing_flex,
    };
    let body = source.detach(
        mask,
        origin,
        orientation,
        cg_world,
        velocity,
        axes * omega,
        &mut damage.fragments,
    );
    damage.fragments.push(body);
}

pub fn fracture_fragment(
    body: &mut destruction::Fragment,
    hit: destruction::Impact,
    struck: Option<usize>,
    remaining_j: &mut f64,
    spawned: &mut Vec<destruction::Fragment>,
) {
    load_fragment(
        body, hit.contact.point, hit.impulse, struck,
        crate::physics::enabled().then_some(remaining_j), spawned,
    );
}

/// Budget direct loads at the struck station without fabricating a terrain hit.
pub(crate) fn load_fragment(
    body: &mut destruction::Fragment,
    point: DVec3,
    impulse: Vec3,
    struck: Option<usize>,
    remaining_j: Option<&mut f64>,
    spawned: &mut Vec<destruction::Fragment>,
) {
    let Some(source) = &mut body.source else {
        return;
    };
    if source.mask.count_ones() <= 1 {
        return;
    }
    let orientation = body.pose.orientation;
    let point = orientation.conjugate() * (point - body.pose.center).as_vec3()
        + body.shape.center;
    let impulse = orientation.conjugate() * impulse;
    let asset = asset_for(source.kind);
    let node = struck.unwrap_or_else(|| (0..COUNT)
        .filter(|&i| live(source.mask, i))
        .min_by(|&a, &b| {
            asset.structure[a]
                .center
                .distance_squared(point)
                .total_cmp(&asset.structure[b].center.distance_squared(point))
        })
        .unwrap());
    const DURATION: f32 = 0.018;
    let loads = if crate::physics::enabled() {
        source.balanced_loads(&body.shape, node, point, impulse / DURATION)
    } else {
        let mut loads = [Load::default(); COUNT];
        for (i, n) in asset
            .structure
            .iter()
            .enumerate()
            .filter(|(i, _)| live(source.mask, *i))
        {
            let mass = if i == 0 { source.root_mass } else { n.mass };
            loads[i].force -= impulse * (mass / body.shape.mass / DURATION);
        }
        loads[node].apply(impulse / DURATION, point - asset.structure[node].center);
        loads
    };
    let mut components = Vec::new();
    let order = asset.order.iter().copied();
    let changed = if let Some(remaining_j) = remaining_j {
        source.structure.solve_impact(
            &asset.structure, source.mask, &loads, DURATION, &mut components, order, remaining_j,
        )
    } else {
        source.structure.solve_in_order(
            &asset.structure, source.mask, &loads, DURATION, &mut components, order,
        )
    };
    if !changed {
        return;
    }
    let origin = body.pose.center - (orientation * body.shape.center).as_dvec3();
    let mut masks = components.into_iter();
    let root = masks
        .next()
        .expect("at least one component survives a fracture");
    for mask in masks {
        let fragment = source.detach(
            mask,
            origin,
            orientation,
            body.pose.center,
            body.velocity,
            body.angular,
            spawned,
        );
        spawned.push(fragment);
    }
    let mut first = source.create(
        root,
        origin,
        orientation,
        body.pose.center,
        body.velocity,
        body.angular,
    );
    first.clock = body.clock;
    *body = first;
}

#[cfg(test)]
#[test]
fn highlands_clearance_jet_native_sectors_preserve_flight_tensor() {
    let kind = ModelKind::Sr71;
    let mask = intact(kind);
    let asset = asset_for(kind);
    let (root_mass, root_center) = root_properties(&asset.structure, mask, sr71::MASS, Vec3::ZERO);
    let mut sum = 0.;
    let mut first = Vec3::ZERO;
    let mut tensor = Mat3::ZERO;
    for i in 0..COUNT {
        if !live(mask, i) { continue; }
        let n = &asset.structure[i];
        let (mass, center) = if i == 0 { (root_mass, root_center) } else { (n.mass, n.center) };
        assert!(mass > 0. && asset.inertia[i].determinant() > 0.);
        sum += mass;
        first += center * mass;
        tensor += asset.inertia[i] + point_inertia(center) * mass
            + Mat3::from_diagonal(Vec3::splat(FRAGMENT_INERTIA * mass));
    }
    assert!((sum - sr71::MASS).abs() < 0.05);
    assert!(first.length() / sum < 1e-5);
    assert!(tensor.abs_diff_eq(Mat3::from_diagonal(sr71::MASS * sr71::INERTIA_PER_MASS), 4.));

    let malformed = FragmentStructure {
        kind, mask, structure: Structure::default(), joints: [Mat4::IDENTITY; Part::COUNT],
        root_mass: root_mass + 1., root_center, excluded: Vec::new(), flex: [0.; 2],
    };
    let mut budget = asset.cells.iter().map(Vec::len).sum::<usize>() - 1;
    assert!(malformed.reserve_fragment(&mut budget).is_err());
    let mut bytes = Vec::new();
    malformed.write_fragment(&mut bytes);
    let mut budget = usize::MAX;
    assert!(FragmentStructure::read_fragment(&mut bytes.as_slice(), &mut budget).is_err());
}

#[cfg(test)]
fn test_wing() -> FragmentStructure {
    FragmentStructure {
        kind: ModelKind::Da62,
        mask: 1 << 4,
        structure: Structure::default(),
        joints: [Mat4::from_rotation_x(0.09); Part::COUNT],
        root_mass: 950.,
        root_center: Vec3::ZERO,
        excluded: Vec::new(),
        flex: [0.12, 0.03],
    }
}

#[cfg(test)]
pub(crate) fn paired_wing(origin: DVec3) -> (destruction::Fragment, DVec3) {
    let source = FragmentStructure {
        mask: (1 << 7) | (1 << 8),
        joints: [Mat4::IDENTITY; Part::COUNT],
        flex: [0.; 2],
        ..test_wing()
    };
    let tip = asset_for(source.kind).cells[8].iter()
        .map(|&(_, cell, _)| cell)
        .max_by_key(|c| (c.x, c.y, c.z)).unwrap();
    let part = source.create(source.mask, origin, Quat::IDENTITY, origin, Vec3::ZERO, Vec3::ZERO);
    (part, origin + (tip.as_dvec3() + 0.5) * f64::from(EDGE))
}

#[cfg(test)]
#[test]
fn highlands_clearance_detached_clear_sky_does_no_page_work() {
    let source = test_wing();
    let above = DVec3::new(-1234., 6000., 1200.);
    let speed = Vec3::Z * 330.;
    let mut wing = source.create(
        source.mask, above, Quat::IDENTITY, above, speed, Vec3::X,
    );
    let mut clearance = destruction::Clearance::default();
    let world = frontier_world::World::highlands(93);
    for _ in 0..8 {
        assert!(wing.advance_sampled(
            &world, 1. / 120., &|_| speed, None, None, &mut clearance, |_| unreachable!(),
        ).is_none());
    }
    assert_eq!(clearance.terrain.misses, 0);
}

#[cfg(test)]
#[test]
fn highlands_clearance_detached_wing_hits_ice_between_support_rays() {
    use frontier_world::{Cell, Material, World};
    let source = test_wing();
    let speed = -Vec3::Y * 240.;
    let mut wing = source.create(
        source.mask, DVec3::ZERO, Quat::IDENTITY, DVec3::ZERO, speed, Vec3::ZERO,
    );
    let point = asset_for(source.kind).cells[4].iter().map(|&(part, cell, _)| {
        let rest = (cell.as_vec3() + 0.5) * EDGE;
        let posed = source.joints[part as usize].transform_point3(rest);
        flex_point(source.kind, posed, rest.x, source.flex) - wing.shape.center
    }).find(|q| wing.shape.probes.iter().all(|p| {
        (p.x - q.x).abs().max((p.z - q.z).abs()) > EDGE
    })).unwrap();
    let target = Cell { x: -900005, y: 80000, z: -41009 };
    let mut world = World::highlands(93);
    world.set(target, Material::Ice);
    let above = DVec3::from_array(target.center_m()) - point.as_dvec3() + DVec3::Y;
    wing.pose.center = above;
    let end = destruction::Pose { center: above - DVec3::Y * 2., ..wing.pose };
    assert!(destruction::sweep(&world, wing.pose, end,
        wing.shape.probes.iter().map(|p| (0, *p))).is_none());
    let hit = wing.advance(&mut world, 1. / 120., &|_| speed).unwrap().contact;
    assert_eq!((hit.hit.cell, hit.node, hit.hit.material), (target, 4, Material::Ice));
    assert!(hit.normal.y > 0.9 && (0.1..0.5).contains(&hit.fraction));
}

#[cfg(test)]
#[test]
fn highlands_clearance_detached_tread_has_no_suspension_or_ejected_chip() {
    use frontier_world::{Cell, Material, World};
    let node = GEAR_FIRST;
    let mut source = FragmentStructure {
        mask: 1 << node, joints: [Mat4::IDENTITY; Part::COUNT], flex: [0.; 2],
        ..test_wing()
    };
    let cells = &asset_for(source.kind).cells[node];
    let &(part, cell, color) = cells.iter().min_by_key(|(_, c, _)| c.y).unwrap();
    let center = (cell.as_vec3() + 0.5) * EDGE;
    let target = Cell { x: -911, y: 80000, z: -40 };
    let mut world = World::highlands(7);
    world.set(target, Material::Wood);
    let pose = |dy: f64| destruction::Pose {
        center: DVec3::from_array(target.center_m()) - center.as_dvec3() + DVec3::Y * dy,
        orientation: Quat::IDENTITY,
    };
    let sweep = |s: &FragmentStructure| {
        s.solid_contact(&world, pose(0.09375), pose(0.03125), Vec3::ZERO, None)
    };
    let hit = sweep(&source).unwrap();
    assert_eq!((hit.hit.cell, hit.node, hit.normal), (target, node, Vec3::Y));
    assert!((hit.fraction - 0.5).abs() < 1e-6);
    source.excluded.push(Chip { part, cell, color, center, node, mass: 0.01 });
    assert!(sweep(&source).is_none());
}

#[cfg(test)]
#[test]
fn restored_wing_keeps_the_native_contact_lattice() {
    if !crate::physics::enabled() {
        return;
    }
    let source = test_wing();
    let wing = source.create(
        source.mask, DVec3::ZERO, Quat::IDENTITY, DVec3::ZERO, Vec3::X, Vec3::Y,
    );
    assert!(!wing.shape.collision_points.is_empty());
    let mut scene = destruction::Scene::interactive();
    scene.bodies.push(wing);
    let world = frontier_world::World::new(17);
    let mut bytes = Vec::new();
    scene.write_scene(&world, &mut bytes).unwrap();
    let mut cursor = bytes.as_slice();
    let restored = destruction::Scene::read_scene(&mut cursor, &world).unwrap();
    assert!(cursor.is_empty());
    assert_eq!(
        scene.bodies[0].shape.collision_points,
        restored.bodies[0].shape.collision_points
    );
}
