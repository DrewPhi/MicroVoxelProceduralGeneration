//! The native hull is the sparse side of a liquid query. A single ocean
//! column may be arbitrarily deep. Cull attached parts and occupied pages,
//! then test actual swept voxels against the published water mask.
use super::*;
use crate::{aircraft::Presentation, falling_body::sweep::BoxSweep, medium::Water};
use frontier_world::{voxel_size, Cell};

pub(in crate::aircraft) struct WetContact {
    pub(in crate::aircraft) fraction: f64,
    pub(in crate::aircraft) duration: f32,
    pub(in crate::aircraft) node: usize,
    pub(in crate::aircraft) local: Vec3,
    pub(in crate::aircraft) cell: Cell,
}

pub(in crate::aircraft) struct WetSweep<'a> {
    water: Water<'a>,
    legacy: bool,
    crest: i64,
    attached: u64,
    view: Presentation,
    pub(in crate::aircraft) joints: [Mat4; Part::COUNT],
    origin: DVec3,
    end: DVec3,
    a: Quat,
    b: Quat,
}

impl Aircraft {
    pub(in crate::aircraft) fn wet_sweep<'a>(
        &mut self, water: Water<'a>, pose: Camera, frame: Mat3, end: DVec3, next: Mat3,
    ) -> Option<WetSweep<'a>> {
        let view = self.presentation(pose);
        let joints = damage::pose_joints(view);
        let radius = edits::coarse_radius(view.kind, &joints, view.wing_flex);
        let origin = pose.position;
        let world = water.world;
        // The old heightfield family has lakes above the datum. A roof
        // certificate excludes those, never live water or published waves.
        let legacy = !world.is_highlands()
            && world.fbm_terrain().is_some_and(|t| t.params().recipe.has_static_water())
            && !self.damage.as_mut().map_or_else(
                || crate::destruction::Clearance::default().sky(world, origin, end, radius),
                |d| d.clearance.sky(world, origin, end, radius),
            );
        let crest = water.surface.map_or(0, |s| {
            let local = s.regions().any(|r| r.frame().is_some());
            i64::from(s.ocean.field.limit() + if local { crate::voxel_waves::MAX_LIFT } else { 0 })
        });
        let sweep = WetSweep {
            water, legacy, crest, attached: self.attached(), view, joints, origin, end,
            a: Quat::from_mat3(&frame).normalize(),
            b: Quat::from_mat3(&next).normalize(),
        };
        sweep.possible(origin.min(end) - radius, origin.max(end) + radius).then_some(sweep)
    }
}

impl WetSweep<'_> {
    fn possible(&self, low: DVec3, high: DVec3) -> bool {
        let lo = Cell::from_meters(low.to_array());
        let hi = Cell::from_meters(high.to_array());
        self.legacy || (self.water.world.is_highlands() && lo.y < 0)
            || self.water.world.may_touch_live_water(lo, hi)
            || (self.crest > 0 && lo.y < self.crest && hi.y >= -self.crest)
            || self.water.surface.is_some_and(|s| s.touches(lo, hi))
    }

    pub(in crate::aircraft) fn first(&self) -> Option<WetContact> {
        let hull = Hull::from_assembly(Assembly::flight(self.attached, self.view, &self.joints));
        let radius = hull.radius_from(Vec3::ZERO);
        let edge = voxel_size() as f32;
        let from = Pose { center: self.origin, orientation: self.a };
        let to = Pose { center: self.end, orientation: self.b };
        let mut best: Option<WetContact> = None;
        for Segment { f, g, c0, c1, q0, qm, q1, da } in segments(from, to, radius, edge) {
            let mid = Mat3::from_quat(qm);
            let possible = |center: Vec3, half: Vec3| {
                let center = mid * center;
                let half = mid.abs() * half + radius * da * 0.5 + 0.0001;
                self.possible(
                    c0.min(c1) + (center - half).as_dvec3(),
                    c0.max(c1) + (center + half).as_dvec3(),
                )
            };
            for s in &hull.parts {
                if !possible((s.low + s.high) * 0.5, (s.high - s.low) * 0.5) { continue; }
                let (scale, joint, _) = s.joint.to_scale_rotation_translation();
                if scale.abs().min_element() <= 1e-5 || !joint.is_finite() { continue; }
                let size = scale.abs() * damage::EDGE;
                let rotation = (qm * joint).normalize();
                let pad = arc_pad(radius, size, da);
                let planes = BoxSweep::new(rotation, size, edge, pad);
                let extent = (Mat3::from_quat(rotation).abs() * (size * 0.5) + pad) / edge + 0.501;
                for page in pages(hull.kind, s.part) {
                    if page.members & hull.attached == 0 { continue; }
                    let (center, half) = page.posed_box(s, hull.flex_limit());
                    if !possible(center, half) { continue; }
                    let base = (page.low >> 3u32) << 3u32;
                    for (z, mut bits) in page.layers.into_iter().enumerate() {
                        while bits != 0 {
                            let i = bits.trailing_zeros() as i32;
                            bits &= bits - 1;
                            let c = base + IVec3::new(i & 7, i >> 3, z as i32);
                            let Some((node, local)) = hull.posed_cell(s, c) else { continue };
                            let a = c0 + (q0 * local).as_dvec3();
                            let b = c1 + (q1 * local).as_dvec3();
                            let margin = (extent * edge).as_dvec3();
                            if !self.possible(a.min(b) - margin, a.max(b) + margin) { continue; }
                            // A local origin retains native resolution far from the origin.
                            let start = Cell::from_meters(a.to_array());
                            let origin = DVec3::from_array(start.center_m());
                            let limits = Bounds { first: IVec3::MIN, last: IVec3::MAX };
                            edits::candidates(limits, (a - origin).as_vec3() / edge,
                                (b - origin).as_vec3() / edge, extent, |offset| {
                                let cell = Cell {
                                    x: start.x + i64::from(offset.x),
                                    y: start.y + i64::from(offset.y),
                                    z: start.z + i64::from(offset.z),
                                };
                                let center = DVec3::from_array(cell.center_m());
                                let p = (a - center).as_vec3();
                                let q = (b - center).as_vec3();
                                let Some([t, end]) = window(&planes, p, q) else { return };
                                if best.as_ref().is_some_and(|hit| hit.fraction <= f + (g - f) * f64::from(t))
                                    || !self.water.wet(cell)
                                {
                                    return;
                                }
                                let time = if da > 0. {
                                    let pose = |u: f32| {
                                        let rot = q0.slerp(q1, u).normalize();
                                        let delta = (c0.lerp(c1, f64::from(u)) - center).as_vec3() + rot * local;
                                        (delta, (rot * joint).normalize())
                                    };
                                    let turn = Turn { pose, size, edge, angle: da, radius };
                                    let Some(time) = turn.first(t, end, 0) else { return };
                                    time
                                } else { t };
                                let fraction = f + (g - f) * f64::from(time);
                                if best.as_ref().is_none_or(|hit| fraction < hit.fraction) {
                                    best = Some(WetContact {
                                        fraction, duration: (end - time) * (g - f) as f32,
                                        node, local, cell,
                                    });
                                }
                            });
                            if best.as_ref().is_some_and(|hit| hit.fraction == 0.) { return best; }
                        }
                    }
                }
            }
            if best.is_some() { break; }
        }
        best
    }
}

fn window(sat: &BoxSweep, a: Vec3, b: Vec3) -> Option<[f32; 2]> {
    let lo = sat.entry(a, b)?.0.max(0.);
    let hi = 1. - sat.entry(b, a)?.0.max(0.);
    (lo < hi).then_some([lo, hi])
}

struct Turn<F> {
    pose: F,
    size: Vec3,
    edge: f32,
    angle: f32,
    radius: f32,
}

impl<F: Fn(f32) -> (Vec3, Quat)> Turn<F> {
    // Clip both halves against tighter chord bounds, earliest first.
    // Require an actual uninflated overlap even at the refinement limit.
    fn first(&self, lo: f32, hi: f32, depth: u8) -> Option<f32> {
        let (a, qa) = (self.pose)(lo);
        if BoxSweep::new(qa, self.size, self.edge, 0.).entry(a, a).is_some() {
            return Some(lo);
        }
        let (b, _) = (self.pose)(hi);
        let (m, qm) = (self.pose)((lo + hi) * 0.5);
        let pad = arc_pad(self.radius, self.size, (hi - lo) * self.angle);
        let sat = BoxSweep::new(qm, self.size, self.edge, pad);
        let [enter, leave] = window(&sat, a, b)?;
        let start = lo + (hi - lo) * enter;
        let end = lo + (hi - lo) * leave;
        let mid = (start + end) * 0.5;
        let occupied = BoxSweep::new(qm, self.size, self.edge, 0.).entry(m, m).is_some();
        if depth == 14 || start >= mid || end <= mid || (pad <= 0.000008 && !occupied) {
            return [start, mid, end].into_iter().find(|&t| {
                let (p, q) = (self.pose)(t);
                BoxSweep::new(q, self.size, self.edge, 0.).entry(p, p).is_some()
            });
        }
        if occupied {
            let mut a = lo;
            let mut b = (lo + hi) * 0.5;
            for _ in 0..14 {
                let t = (a + b) * 0.5;
                let (p, q) = (self.pose)(t);
                if BoxSweep::new(q, self.size, self.edge, 0.).entry(p, p).is_some() {
                    b = t;
                } else {
                    a = t;
                }
            }
            return Some(b);
        }
        self.first(start, mid, depth + 1).or_else(|| self.first(mid, end, depth + 1))
    }
}
