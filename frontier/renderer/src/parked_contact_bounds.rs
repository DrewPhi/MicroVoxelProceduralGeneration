//! One articulated sweep shared by every falling native assembly in
//! an actor pass. The stopped-aircraft pass gets its own poses and cache.
//! Keep station, part and occupied-cell order, including exact SAT ties.
use super::*;
use crate::aircraft_model::Part;
use glam::{IVec3, Mat4};
use std::sync::OnceLock;

type Cells = &'static [(Part, IVec3, [f32; 3])];

struct Group {
    node: usize,
    part: Part,
    bounds: Window,
    spans: Vec<(Window, Cells)>,
}

fn groups(kind: ModelKind) -> &'static [Group] {
    static MODELS: [OnceLock<Vec<Group>>; 4] = [const { OnceLock::new() }; 4];
    MODELS[kind as usize].get_or_init(|| {
        let mut groups = Vec::new();
        for (node, cells) in damage::asset_for(kind).cells.iter().enumerate() {
            for cells in cells.chunk_by(|a, b| a.0 == b.0) {
                groups.push(Group {
                    node,
                    part: cells[0].0,
                    bounds: Window::cells(cells),
                    spans: cells.chunks(96).map(|s| (Window::cells(s), s)).collect(),
                });
            }
        }
        groups
    })
}

#[derive(Clone, Copy)]
struct Window {
    lo: IVec3,
    hi: IVec3,
}

impl Window {
    const ALL: Self = Self { lo: IVec3::MIN, hi: IVec3::MAX };

    fn cells(cells: Cells) -> Self {
        let mut lo = cells[0].1;
        let mut hi = lo;
        for &(_, c, _) in cells {
            lo = lo.min(c);
            hi = hi.max(c);
        }
        Self { lo, hi }
    }

    fn overlaps(&self, bounds: Self) -> bool {
        self.lo.cmple(bounds.hi).all() && self.hi.cmpge(bounds.lo).all()
    }

    fn posed(self, joint: Mat4, padding: Vec3) -> Bounds {
        let center = (self.lo + self.hi + IVec3::ONE).as_vec3() * (0.5 * damage::EDGE);
        let half = (self.hi - self.lo).as_vec3() * (0.5 * damage::EDGE);
        Bounds {
            center: joint.transform_point3(center),
            half: Mat3::from_mat4(joint).abs() * half + padding,
        }
    }
}

#[derive(Clone, Copy)]
struct Bounds {
    center: Vec3,
    half: Vec3,
}

impl Bounds {
    // The fixed midpoint frame halves the maximum angular displacement
    // of the airframe. Bound the native body's translation AND rotation
    // using the union of both endpoint boxes plus the chord sagitta.
    fn swept(
        body: &FallingBody, old: Pose, from: Pose, to: Pose, radius: f32, cg: Vec3,
    ) -> Self {
        let (center, rotation) = body.world_pose();
        let turn = |p: Quat, q: Quat| (p - q).length().min((p + q).length());
        let h = turn(from.orientation, to.orientation);
        let k = turn(old.orientation, rotation);
        let a = 2.1 * h + 0.002;
        let b = 2.1 * k + 0.002;
        let [middle, half] = body.contact_centers();
        let d0 = (old.center - from.center).as_vec3();
        let d1 = (center - to.center).as_vec3();
        let roundoff = body.contact_roundoff(old.orientation, d0, d1, radius);
        let edge = voxel_size() as f32;
        if a > 0.25 || b > 0.25 {
            // For larger turns retain the starting frame and the full
            // quaternion chord bound (twice 2rh for the SAT padding).
            let inverse = from.orientation.conjugate();
            let p = inverse * d0;
            let q = inverse * d1;
            let relative = inverse * old.orientation;
            let arc = radius * h + body.contact_radius() * k;
            return Self {
                center: cg + (p + q) * 0.5 + relative * middle,
                half: (q - p).abs() * 0.5 + Mat3::from_quat(relative).abs() * half
                    + Vec3::splat(4. * arc + 2. * edge + 0.001 + roundoff),
            };
        }
        let inverse = from.orientation.slerp(to.orientation, 0.5).normalize().conjugate();
        let bounds = |offset: Vec3, q: Quat| {
            let relative = inverse * q;
            let p = inverse * offset + relative * middle;
            let h = Mat3::from_quat(relative).abs() * half;
            (p - h, p + h)
        };
        let (lo0, hi0) = bounds(d0, old.orientation);
        let (lo1, hi1) = bounds(d1, rotation);
        let lo = lo0.min(lo1);
        let hi = hi0.max(hi1);
        // The SAT's three native axes bound centre separation by
        // sqrt(3) * (half_edge + corner + pad). For a,b <= 0.25 the
        // corner term fits the full aircraft cell diagonal added below.
        // The native term is <=1.06 edges. Three sagittas cover both
        // the remaining SAT inflation and native path curvature.
        let sag = (radius * a * a + body.contact_radius() * b * b) * 0.125;
        let pad = radius * (0.51 * a) + 3. * sag + edge * 1.1 + 0.003 + roundoff;
        Self {
            center: cg + (lo + hi) * 0.5,
            half: (hi - lo) * 0.5 + Vec3::splat(pad),
        }
    }

    fn overlaps(self, other: Self) -> bool {
        (self.center - other.center).abs().cmple(self.half + other.half).all()
    }

    // Invert the inflated query once per group, including flex and the
    // scaled cube diagonal. Round outward on both sides of the rest grid.
    // A nearly singular gear transform simply keeps the entire group.
    fn window(self, joint: &Frame, padding: Vec3) -> Window {
        let Some(inverse) = joint.inverse else { return Window::ALL; };
        let center = inverse.transform_point3(self.center);
        let half = Mat3::from_mat4(inverse).abs() * (self.half + padding);
        Window {
            lo: ((center - half) / damage::EDGE - 0.5).floor().as_ivec3(),
            hi: ((center + half) / damage::EDGE - 0.5).ceil().as_ivec3(),
        }
    }
}

#[derive(Clone)]
struct Frame {
    joint: Mat4,
    inverse: Option<Mat4>,
    inverse_rotation: Quat,
    size: Vec3,
    from: Pose,
    to: Pose,
}

impl Frame {
    fn new(joint: Mat4, start: Pose, end: Pose) -> Option<Self> {
        if !joint.is_finite() || joint.determinant() <= 0. { return None; }
        let (scale, q, _) = joint.to_scale_rotation_translation();
        if scale.min_element() <= 1e-5 || !q.is_finite() { return None; }
        let q = q.normalize();
        let turn = |pose: Pose| Pose {
            center: pose.center,
            orientation: (pose.orientation * q).normalize(),
        };
        Some(Self {
            joint,
            inverse: (scale.min_element() > 0.001).then(|| joint.inverse()),
            inverse_rotation: q.conjugate(),
            size: scale * damage::EDGE,
            from: turn(start),
            to: turn(end),
        })
    }
}

#[derive(Clone)]
struct Target {
    group: &'static Group,
    bounds: Bounds,
    padding: Vec3,
}

#[derive(Clone)]
pub(super) struct Query {
    kind: ModelKind,
    cg: Vec3,
    flex: [f32; 2],
    radius: f32,
    from: Pose,
    to: Pose,
    frames: [Option<Frame>; Part::COUNT],
    targets: Vec<Target>,
    points: Vec<Vec3>,
    rows: Vec<u64>,
}

impl Query {
    pub(super) fn new(plane: &Aircraft, start: Camera, pose: Camera, radius: f32) -> Self {
        let cg = plane.dynamics.loading.center;
        let at = |p: Camera| {
            let orientation = Quat::from_mat3(&axes(p)).normalize();
            Pose { center: p.position + (orientation * cg).as_dvec3(), orientation }
        };
        let from = at(start);
        let to = at(pose);
        let view = plane.presentation(pose);
        let frames = damage::pose_joints(view).map(|joint| Frame::new(joint, from, to));
        let groups = groups(view.kind);
        let mut targets = Vec::with_capacity(groups.len());
        for group in groups {
            if !damage::live(plane.attached(), group.node) { continue; }
            let Some(frame) = &frames[group.part as usize] else { continue; };
            let flex = if (1..17).contains(&group.node) {
                view.wing_flex[0].abs().max(view.wing_flex[1].abs())
            } else { 0. };
            let padding = Vec3::Y * flex + Vec3::splat(frame.size.length());
            targets.push(Target {
                group, padding, bounds: group.bounds.posed(frame.joint, padding),
            });
        }
        Self {
            kind: view.kind, cg, flex: view.wing_flex, radius, from, to,
            frames, targets, points: Vec::new(), rows: Vec::new(),
        }
    }

    pub(super) fn hits(
        self,
        bodies: &[FallingBody],
        candidates: &[(usize, Pose)],
        stop: Option<f64>,
        resolved: &[usize],
        workers: usize,
    ) -> Vec<(usize, sweep::Hit, usize, Pose)> {
        sweep::jobs::ordered(candidates, self, workers, |query, &(i, old)| {
            let body = &bodies[i];
            let (rock_start, t0) = if let Some(t) = stop {
                if resolved.binary_search(&i).is_ok() {
                    return None;
                }
                let (center, orientation) = body.world_pose();
                (
                    Pose {
                        center: old.center.lerp(center, t),
                        orientation: old.orientation.slerp(orientation, t as f32).normalize(),
                    },
                    t,
                )
            } else {
                (old, 0.)
            };
            let (node, mut hit) = query.first::<true>(body, rock_start)?;
            hit.t = t0 + (1. - t0) * hit.t;
            Some((node, hit, i, old))
        })
    }

    pub(super) fn first<const CULL: bool>(
        &mut self, body: &FallingBody, old: Pose,
    ) -> Option<(usize, sweep::Hit)> {
        let (center, rotation) = body.world_pose();
        let moving = center != old.center || rotation != old.orientation
            || self.from.center != self.to.center || self.from.orientation != self.to.orientation;
        let envelope = CULL.then(|| Bounds::swept(
            body, old, self.from, self.to, self.radius, self.cg,
        ));
        let mut found: Option<(usize, sweep::Hit)> = None;
        let mut native = sweep::Lattice::raw(body);
        let mut scratch = CULL.then_some(&mut self.rows);
        for target in &self.targets {
            if envelope.is_some_and(|e| !e.overlaps(target.bounds)) { continue; }
            let group = target.group;
            let frame = self.frames[group.part as usize].as_ref().unwrap();
            let window = envelope.map_or(Window::ALL, |e| e.window(frame, target.padding));
            let coverage = envelope.map(|e| Bounds {
                center: e.center, half: e.half + Vec3::splat(frame.size.length()),
            });
            // Asset cells are sorted by X, Y, Z within each part and
            // station. Cull complete spans first, then actual cell centres.
            let mut spans = group.spans.as_slice();
            if CULL {
                let first = spans.partition_point(|(s, _)| s.hi.x < window.lo.x);
                spans = &spans[first..];
                spans = &spans[..spans.partition_point(|(s, _)| s.lo.x <= window.hi.x)];
            }
            // Every arc subdivision and the endpoint overlap use the same
            // articulated positions. Keep scratch local to this actor pass.
            self.points.clear();
            for &(span, cells) in spans {
                if CULL && !window.overlaps(span) { continue; }
                for &(_, cell, _) in cells {
                    if CULL && (cell.cmplt(window.lo).any() || cell.cmpgt(window.hi).any()) {
                        continue;
                    }
                    let p = (cell.as_vec3() + 0.5) * damage::EDGE;
                    let moved = frame.joint.transform_point3(p);
                    let local = if (1..17).contains(&group.node) {
                        damage::flex_point(self.kind, moved, p.x, self.flex)
                    } else {
                        moved
                    };
                    // Flex and joint displacement are exact at this point.
                    if coverage.is_some_and(|e| (e.center - local).abs().cmpgt(e.half).any()) {
                        continue;
                    }
                    self.points.push(frame.inverse_rotation * (local - self.cg));
                }
            }
            if self.points.is_empty() { continue; }
            // Prepare once per body that actually reaches a station.
            // Share the exact occupancy with CCD and static overlap.
            if let Some(rows) = scratch.take() {
                native = sweep::Lattice::indexed(body, rows);
            }
            let points = self.points.iter().copied();
            let h = if moving {
                sweep::lattice_in(native, frame.from, frame.to, old, self.radius, frame.size, points.clone())
            } else {
                None
            }
            .or_else(|| {
                // An endpoint cannot beat a prior station or win a tie.
                if CULL && found.is_some() { return None; }
                native.overlap_depth(frame.to, frame.size, points)
                    .map(|(point, normal, _)| sweep::Hit { point, normal, t: 1. })
            });
            if let Some(hit) = h {
                if found.is_none_or(|(_, last)| hit.t < last.t) {
                    found = Some((group.node, hit));
                    if CULL && (!moving || hit.t == 0.) { break; }
                }
            }
        }
        found
    }
}
