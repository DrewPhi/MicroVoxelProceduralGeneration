//! Posed aircraft contact geometry, shared by flight and detached parts.
//! Cache bounds in model space, never world space.
use super::{aircraft_damage as damage, Aircraft, Camera, ModelKind};
use crate::aircraft_model::{structural_cells, Part};
use crate::destruction::Pose;
use glam::{DVec3, IVec3, Mat3, Mat4, Quat, Vec3};
use std::{collections::BTreeMap, sync::OnceLock};

#[path = "aircraft_edits.rs"]
mod edits;
#[path = "aircraft_immersion.rs"]
mod immersion;
#[path = "aircraft_ground.rs"]
mod ground;
#[path = "aircraft_pressure.rs"]
mod pressure;
pub(crate) use ground::TerrainPages;

/// The pilot pose is relative to the model origin. A fragment rotates
/// around its own mass centre after the joints and flex have been frozen.
pub(crate) struct Assembly<'a> {
    pub kind: ModelKind,
    pub attached: u64,
    pub flex: [f32; 2],
    pub joints: &'a [Mat4; Part::COUNT],
    pub center: Vec3,
}

impl<'a> Assembly<'a> {
    fn flight(attached: u64, view: super::Presentation, joints: &'a [Mat4; Part::COUNT]) -> Self {
        Self { kind: view.kind, attached, flex: view.wing_flex, joints, center: Vec3::ZERO }
    }
}

#[derive(Clone, Copy)]
struct Segment {
    f: f64,
    g: f64,
    c0: DVec3,
    c1: DVec3,
    q0: Quat,
    qm: Quat,
    q1: Quat,
    da: f32,
}

/// The same chord subdivision bounds water entry, flight and wreckage.
fn segments(from: Pose, to: Pose, radius: f32, edge: f32) -> impl Iterator<Item = Segment> {
    let rel = from.orientation.conjugate() * to.orientation;
    let angle = 2. * Vec3::new(rel.x, rel.y, rel.z).length().atan2(rel.w.abs());
    let turns = angle * (radius / (0.125 * edge.min(damage::EDGE))).sqrt();
    let n = (turns.ceil() as usize).clamp(1, 128);
    let rotate = move |t: f64| from.orientation.slerp(to.orientation, t as f32).normalize();
    (0..n).map(move |i| {
        let f = i as f64 / n as f64;
        let g = (i + 1) as f64 / n as f64;
        Segment {
            f, g, da: angle / n as f32,
            c0: from.center.lerp(to.center, f),
            c1: from.center.lerp(to.center, g),
            q0: rotate(f), qm: rotate((f + g) * 0.5), q1: rotate(g),
        }
    })
}

fn arc_pad(radius: f32, size: Vec3, da: f32) -> f32 {
    if da == 0. { return 0.; }
    // Centre sagitta and corner displacement from the midpoint axes.
    radius * da * da / 8. + 0.25 * da * size.length() + 0.000004
}

#[derive(Clone, Copy)]
struct Bounds {
    first: IVec3,
    last: IVec3,
}

impl Bounds {
    fn union(self, other: Self) -> Self {
        Self { first: self.first.min(other.first), last: self.last.max(other.last) }
    }
}

// Retain bounds by member as well as articulated part. A broken wing
// should never collect a runway's edits underneath the rest of the plane.
fn bounds(kind: ModelKind, attached: u64) -> [Option<Bounds>; Part::COUNT] {
    type Parts = [Vec<(u64, Bounds)>; Part::COUNT];
    static MODELS: [OnceLock<Parts>; 4] = [const { OnceLock::new() }; 4];
    let members = MODELS[kind as usize].get_or_init(|| {
        let cells = structural_cells(kind);
        std::array::from_fn(|i| {
            let mut by_node = [None::<Bounds>; damage::COUNT];
            for &p in cells[i].keys() {
                let node = damage::owner_for(kind, Part::ALL[i], p);
                let b = Bounds { first: p, last: p };
                by_node[node] = Some(by_node[node].map_or(b, |a| a.union(b)));
            }
            by_node.into_iter().enumerate().filter_map(|(node, b)| Some((1u64 << node, b?))).collect()
        })
    });
    std::array::from_fn(|i| {
        members[i].iter().filter_map(|&(mask, b)| (attached & mask != 0).then_some(b))
            .reduce(Bounds::union)
    })
}

struct Page {
    members: u64,
    low: IVec3,
    high: IVec3,
    layers: [u64; 8],
}

impl Page {
    fn contains(&self, c: IVec3) -> bool {
        self.layers[(c.z & 7) as usize] & (1 << ((c.x & 7) + 8 * (c.y & 7))) != 0
    }

    fn posed_box(&self, s: &Section, flex: f32) -> (Vec3, Vec3) {
        let low = self.low.as_vec3() * damage::EDGE;
        let high = (self.high.as_vec3() + 1.) * damage::EDGE;
        let center = s.joint.transform_point3((low + high) * 0.5);
        let half = Mat3::from_mat4(s.joint).abs() * ((high - low) * 0.5) + Vec3::Y * flex;
        (center, half)
    }
}

// Deterministic occupied 8^3 pages, built lazily per model and part.
fn pages(kind: ModelKind, part: Part) -> &'static [Page] {
    static INDEX: [[OnceLock<Vec<Page>>; Part::COUNT]; 4] =
        [const { [const { OnceLock::new() }; Part::COUNT] }; 4];
    INDEX[kind as usize][part as usize].get_or_init(|| {
        let mut pages = BTreeMap::new();
        for &c in structural_cells(kind)[part as usize].keys() {
            let key = (c >> 3u32).to_array();
            let p = pages.entry(key).or_insert(Page { members: 0, low: c, high: c, layers: [0; 8] });
            p.members |= 1 << damage::owner_for(kind, part, c);
            p.low = p.low.min(c);
            p.high = p.high.max(c);
            p.layers[(c.z & 7) as usize] |= 1 << ((c.x & 7) + (c.y & 7) * 8);
        }
        pages.into_values().collect()
    })
}

struct Section {
    part: Part,
    bounds: Bounds,
    joint: Mat4,
    inverse: Mat4,
    low: Vec3,
    high: Vec3,
}

pub(crate) struct Hull {
    kind: ModelKind,
    attached: u64,
    flex: [f32; 2],
    parts: Vec<Section>,
    low: Vec3,
    high: Vec3,
}

impl Hull {
    /// Bound the posed assembly about its current centre of mass without
    /// touching the model lattice or allocating articulated sections.
    pub(crate) fn broad_radius(plane: &Aircraft, pose: Camera) -> f32 {
        let view = plane.presentation(pose);
        let joints = damage::pose_joints(view);
        edits::coarse_radius(view.kind, &joints, view.wing_flex) as f32
            + plane.dynamics.loading.center.length()
    }

    pub(crate) fn new(plane: &Aircraft, pose: Camera) -> Self {
        let view = plane.presentation(pose);
        Self::from_assembly(Assembly::flight(plane.attached(), view, &damage::pose_joints(view)))
    }

    pub(crate) fn from_assembly(body: Assembly<'_>) -> Self {
        let mut hull = Self {
            kind: body.kind,
            attached: body.attached,
            flex: body.flex,
            parts: Vec::with_capacity(Part::COUNT),
            low: Vec3::splat(f32::INFINITY),
            high: Vec3::splat(f32::NEG_INFINITY),
        };
        let models = bounds(body.kind, body.attached);
        for part in Part::ALL {
            let Some(b) = models[part as usize] else { continue };
            let mut joint = body.joints[part as usize];
            joint.w_axis -= body.center.extend(0.);
            let lo = b.first.as_vec3() * damage::EDGE;
            let hi = (b.last.as_vec3() + 1.) * damage::EDGE;
            let center = joint.transform_point3((lo + hi) * 0.5);
            let half = Mat3::from_mat4(joint).abs() * ((hi - lo) * 0.5);
            // Flex is a vertical translation of each occupied cell. Its
            // coefficient remains in [0,1] for both half-wings.
            let extent = half + Vec3::Y * hull.flex_limit() + 0.0001;
            hull.low = hull.low.min(center - extent);
            hull.high = hull.high.max(center + extent);
            hull.parts.push(Section {
                part,
                bounds: b,
                joint,
                inverse: joint.inverse(),
                low: center - extent,
                high: center + extent,
            });
        }
        hull
    }

    fn flex_limit(&self) -> f32 {
        self.flex[0].abs().max(self.flex[1].abs())
    }

    /// Caller has already established occupancy on the model lattice.
    fn posed_cell(&self, s: &Section, c: IVec3) -> Option<(usize, Vec3)> {
        let node = damage::owner_for(self.kind, s.part, c);
        if !damage::live(self.attached, node) { return None; }
        let rest = (c.as_vec3() + 0.5) * damage::EDGE;
        let mut local = s.joint.transform_point3(rest);
        if (1..17).contains(&node) {
            local = damage::flex_point(self.kind, local, rest.x, self.flex);
        }
        Some((node, local))
    }

    pub(crate) fn radius_from(&self, origin: Vec3) -> f32 {
        (self.low - origin).abs().max((self.high - origin).abs()).length()
    }

    /// Classify a point in aircraft coordinates. Search all possible
    /// pre-flex owners before testing the exact local cell of each part.
    pub(crate) fn contains(&self, p: Vec3) -> bool {
        if p.cmplt(self.low).any() || p.cmpgt(self.high).any() {
            return false;
        }
        let model = structural_cells(self.kind);
        for s in &self.parts {
            if p.cmplt(s.low).any() || p.cmpgt(s.high).any() {
                continue;
            }
            let rest = s.inverse.transform_point3(p);
            let up = s.inverse.transform_vector3(Vec3::Y);
            let pad = up.abs() * self.flex_limit();
            let cell = |q: Vec3| (q / damage::EDGE).floor().as_ivec3();
            let lo = cell(rest - pad).max(s.bounds.first);
            let hi = cell(rest + pad).min(s.bounds.last);
            for x in lo.x..=hi.x {
                for y in lo.y..=hi.y {
                    for z in lo.z..=hi.z {
                        let c = IVec3::new(x, y, z);
                        if !model[s.part as usize].contains_key(&c) {
                            continue;
                        }
                        let node = damage::owner_for(self.kind, s.part, c);
                        if !damage::live(self.attached, node) {
                            continue;
                        }
                        let lift = if (1..17).contains(&node) {
                            damage::flex_profile(self.kind, (x as f32 + 0.5) * damage::EDGE, self.flex).0
                        } else {
                            0.
                        };
                        if cell(rest - up * lift) == c {
                            return true;
                        }
                    }
                }
            }
        }
        false
    }
}
