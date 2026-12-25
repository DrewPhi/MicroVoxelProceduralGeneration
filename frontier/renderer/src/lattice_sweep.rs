//! Continuous SAT for translation. For rotation, split arcs and inflate
//! midpoint axes by the maximum displacement of corners from the chord.
use super::*;

fn pose(a: Pose, b: Pose, t: f64) -> Pose {
    Pose {
        center: a.center.lerp(b.center, t),
        orientation: a.orientation.slerp(b.orientation, t as f32).normalize(),
    }
}

pub(crate) fn reaches(a: DVec3, b: DVec3, r: f64) -> bool {
    let v = b - a;
    let d = v.length_squared();
    let t = if d == 0. {
        0.
    } else {
        (-a.dot(v) / d).clamp(0., 1.)
    };
    (a + v * t).length_squared() <= r * r
}

#[derive(Clone, Copy)]
pub(crate) struct Hit {
    pub t: f64,
    pub point: DVec3,
    pub normal: DVec3,
}

/// Fifteen separating axes for a moving oriented box against one
/// stationary native cube. Reuse the planes for every local cell.
pub(crate) struct BoxSweep {
    bounds: Vec3,
    planes: [(Vec3, f32); 15],
}

impl BoxSweep {
    pub(crate) fn new(relative: Quat, size: Vec3, edge: f32, pad: f32) -> Self {
        let unit = [Vec3::X, Vec3::Y, Vec3::Z];
        let axes = unit.map(|v| relative * v);
        let width = |v: Vec3| {
            0.5 * (edge * v.abs().element_sum()
                + axes
                    .iter()
                    .zip(size.to_array())
                    .map(|(n, e)| e * v.dot(*n).abs())
                    .sum::<f32>())
                + pad
        };
        let bounds = Vec3::from_array(unit.map(width));
        let planes: [(Vec3, f32); 15] = std::array::from_fn(|i| {
            let v = match i {
                0..=2 => unit[i],
                3..=5 => axes[i - 3],
                _ => unit[(i - 6) / 3].cross(axes[(i - 6) % 3]),
            };
            let n = if v.length_squared() < 1e-10 {
                Vec3::ZERO
            } else {
                v.normalize()
            };
            (n, width(n))
        });
        Self { bounds, planes }
    }

    /// A negative entry time denotes preexisting overlap, handled by
    /// each solver according to its contact convention.
    #[inline]
    pub(crate) fn entry(&self, p0: Vec3, p1: Vec3) -> Option<(f32, Vec3)> {
        let mut enter = f32::NEG_INFINITY;
        let mut leave = 1f32;
        let mut axis = Vec3::ZERO;
        for &(n, w) in &self.planes {
            if n == Vec3::ZERO {
                continue;
            }
            let pos = n.dot(p0);
            let speed = n.dot(p1 - p0);
            if speed.abs() < 1e-10 {
                if pos.abs() >= w {
                    return None;
                }
                continue;
            }
            let t0 = (-w - pos) / speed;
            let t1 = (w - pos) / speed;
            if t0.min(t1) > enter {
                enter = t0.min(t1);
                axis = -n * speed.signum();
            }
            leave = leave.min(t0.max(t1));
            if enter > leave {
                return None;
            }
        }
        Some((enter, axis))
    }

    /// Allow separation after contact. Only resolve a starting overlap
    /// when the centre is moving further through the nearest contact face.
    pub(crate) fn approaching(&self, p0: Vec3, p1: Vec3) -> Option<(f32, Vec3)> {
        let (t, axis) = self.entry(p0, p1)?;
        if t >= 0. {
            return Some((t, axis));
        }
        let mut depth = f32::INFINITY;
        let mut normal = Vec3::ZERO;
        for &(n, w) in &self.planes {
            if n == Vec3::ZERO { continue; }
            let pos = n.dot(p0);
            let gap = w - pos.abs();
            if gap < 0. { return None; }
            if gap < depth {
                depth = gap;
                normal = n * pos.signum();
            }
        }
        ((p1 - p0).dot(normal) < 0.).then_some((0., normal))
    }
}

pub(crate) fn lattice(
    body: &FallingBody,
    from: Pose,
    to: Pose,
    old: Pose,
    radius: f32,
    size: Vec3,
    points: impl Iterator<Item = Vec3> + Clone,
) -> Option<Hit> {
    let corner = size.length() * 0.5;
    let (center, orientation) = body.world_pose();
    let end = Pose {
        center,
        orientation,
    };
    let edge = voxel_size() as f32;
    let span = body.contact_radius();

    let (local_com, low, high) = body.contact_grid();
    let a = from.orientation.angle_between(to.orientation).abs();
    let b = old.orientation.angle_between(end.orientation).abs();
    let segments = |angle: f32, r: f32| {
        (angle * (r / (edge.min(size.min_element()) * 0.125)).sqrt()).ceil() as usize
    };
    // The cap limits work on very long bodies. Angular bounds still cover
    // their arcs but may cause contacts slightly before geometric entry.
    let steps = segments(a, radius).max(segments(b, span)).clamp(1, 128);
    let da = a / steps as f32;
    let db = b / steps as f32;
    let sag = radius * da * da / 8. + span * db * db / 8.;
    let pad = sag + 0.5 * da * corner + 0.434 * db * edge;
    for k in 0..steps {
        let f = k as f64 / steps as f64;
        let g = (k + 1) as f64 / steps as f64;
        let m = (f + g) * 0.5;
        let (h0, h1, hm) = (pose(from, to, f), pose(from, to, g), pose(from, to, m));
        let (d0, d1, dm) = (pose(old, end, f), pose(old, end, g), pose(old, end, m));
        let inverse = dm.orientation.conjugate();
        let relative = inverse * hm.orientation;
        let planes = BoxSweep::new(relative, size, edge, pad);
        let bounds = planes.bounds + Vec3::splat(span * db * 0.5);
        let mut first = 2.;
        let mut normal = Vec3::ZERO;
        let mut sum = DVec3::ZERO;
        let mut count = 0;
        for arm in points.clone() {
            let p = h0.center + (h0.orientation * arm).as_dvec3();
            let q = h1.center + (h1.orientation * arm).as_dvec3();
            if !reaches(p - d0.center, q - d1.center, f64::from(span + corner + sag)) {
                continue;
            }
            let u = inverse * (p - d0.center).as_vec3();
            let v = inverse * (q - d1.center).as_vec3();
            let lo = ((u.min(v) + local_com - bounds) / edge)
                .ceil()
                .as_ivec3()
                .max(low);
            let hi = ((u.max(v) + local_com + bounds) / edge)
                .floor()
                .as_ivec3()
                .min(high);
            for x in lo.x..=hi.x {
                for y in lo.y..=hi.y {
                    for z in lo.z..=hi.z {
                        let c = Cell {
                            x: x.into(),
                            y: y.into(),
                            z: z.into(),
                        };
                        if body.local_material(c).is_none() {
                            continue;
                        }
                        let r = IVec3::new(x, y, z).as_vec3() * edge - local_com;
                        let p0 = u - inverse * (d0.orientation * r);
                        let p1 = v - inverse * (d1.orientation * r);
                        let Some((enter, axis)) = planes.entry(p0, p1) else { continue };
                        if enter < -1e-6 || enter > first + 1e-6 {
                            continue;
                        }
                        let t = enter.max(0.);
                        if t < first - 1e-6 {
                            first = t;
                            normal = axis;
                            sum = DVec3::ZERO;
                            count = 0;
                        }
                        if axis.dot(normal) > 0.9999 {
                            let cell0 = d0.center + (d0.orientation * r).as_dvec3();
                            let cell1 = d1.center + (d1.orientation * r).as_dvec3();
                            sum += (p.lerp(q, t as f64) + cell0.lerp(cell1, t as f64)) * 0.5;
                            count += 1;
                        }
                    }
                }
            }
        }
        if count > 0 {
            return Some(Hit {
                t: f + (g - f) * f64::from(first),
                point: sum / f64::from(count),
                normal: (dm.orientation * normal).as_dvec3(),
            });
        }
    }
    None
}
