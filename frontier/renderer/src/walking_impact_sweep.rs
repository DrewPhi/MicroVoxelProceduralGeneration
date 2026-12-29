//! Sweep a real occupied native cube against the continuous crouched box.
//! Bounds and angular displacement reject work. Only the unpadded separating
//! axes can admit a contact, including when a spinning edge crosses a hole.
use super::*;

const TOLERANCE: f64 = 1e-8;
type Planes = [(DVec3, f64); 15];

fn planes(rotation: DQuat, half: DVec3) -> Planes {
    let world = [DVec3::X, DVec3::Y, DVec3::Z];
    let cube = world.map(|n| rotation * n);
    std::array::from_fn(|i| {
        let n = match i {
            0..=2 => world[i],
            3..=5 => cube[i - 3],
            _ => {
                let k = i - 6;
                let axis = world[k / 3].cross(cube[k % 3]);
                if axis.length_squared() < 1e-18 { return (DVec3::ZERO, 0.); }
                axis.normalize()
            }
        };
        let projection = (rotation.conjugate() * n).abs().element_sum() * (voxel_size() * 0.5);
        (n, n.abs().dot(half) + projection)
    })
}

fn translation(planes: &Planes, center: DVec3, motion: DVec3) -> Option<(f64, DVec3)> {
    let mut enter = f64::NEG_INFINITY;
    let mut exit = f64::INFINITY;
    let mut normal = DVec3::ZERO;
    for &(n, half) in planes {
        if n == DVec3::ZERO { continue; }
        let p = center.dot(n);
        let v = motion.dot(n);
        if v.abs() < 1e-14 {
            if p.abs() >= half { return None; }
            continue;
        }
        let sign = v.signum();
        let near = (-p - sign * half) / v;
        if near > enter {
            enter = near;
            normal = n * sign;
        }
        exit = f64::min(exit, (-p + sign * half) / v);
        if enter >= exit || enter > 1. { return None; }
    }
    // A genuine pre-existing overlap provides no entering face.
    (enter >= -TOLERANCE && exit > 0.).then_some((enter.max(0.), normal))
}

// Clip the cube's incident face, edge or vertex to the player. Simply
// clamping a rotated face centre to the AABB can put the lever off the
// cube entirely. A four-vertex face gains at most one vertex per plane.
fn patch(center: DVec3, rotation: DQuat, normal: DVec3, half: DVec3) -> Option<DVec3> {
    let edge = voxel_size() * 0.5;
    if rotation == DQuat::IDENTITY {
        return Some(((center - edge).max(-half) + (center + edge).min(half)) * 0.5);
    }
    let local = rotation.conjugate() * normal;
    let mut points = [DVec3::ZERO; 10];
    points[0] = center;
    let mut count = 1;
    for (i, axis) in [DVec3::X, DVec3::Y, DVec3::Z].into_iter().enumerate() {
        let offset = rotation * (axis * edge);
        if local[i].abs() <= 1e-10 {
            for j in 0..count {
                points[2 * count - 1 - j] = points[j] + offset;
                points[j] -= offset;
            }
            count *= 2;
        } else {
            for point in &mut points[..count] {
                *point += offset * local[i].signum();
            }
        }
    }
    for i in 0..3 {
        for sign in [-1., 1.] {
            let gap = |p: DVec3| sign * p[i] - half[i] - 2. * TOLERANCE;
            let mut prev = points[count - 1];
            let mut old = gap(prev);
            let mut out = [DVec3::ZERO; 10];
            let mut n = 0;
            for &p in &points[..count] {
                let new = gap(p);
                if (new <= 0.) != (old <= 0.) {
                    out[n] = prev.lerp(p, old / (old - new));
                    n += 1;
                }
                if new <= 0. {
                    out[n] = p;
                    n += 1;
                }
                prev = p;
                old = new;
            }
            if n == 0 { return None; }
            count = n;
            points = out;
        }
    }
    Some(points[..count].iter().copied().sum::<DVec3>() / count as f64)
}

struct Relative {
    start: DVec3,
    motion: DVec3,
    a: DQuat,
    b: DQuat,
    turn: DVec3,
    half: DVec3,
    fixed: Planes,
}

impl Relative {
    fn rotating(&self, arm: DVec3, limit: f64) -> Option<(f64, DVec3)> {
        // Conservative advancement along the most separating axis. The
        // maximum speed of a rotating corner bounds the next possible
        // closing time. Recompute the exact axes there, with no skin.
        let angle = self.turn.length();
        let corner = 0.5 * 3_f64.sqrt() * voxel_size();
        let radius = arm.length();
        let start = self.start + self.a * arm;
        let reach = corner + limit * (self.motion.abs() + angle * radius);
        if (start.abs() - self.half).cmpgt(reach).any() { return None; }
        let mut t = 0.;
        for _ in 0..40 {
            let q = self.a.slerp(self.b, t).normalize();
            let offset = q * arm;
            let center = self.start + self.motion * t + offset;
            let mut gap = f64::NEG_INFINITY;
            let mut normal = DVec3::ZERO;
            for (n, h) in planes(q, self.half) {
                if n == DVec3::ZERO { continue; }
                let u = center.dot(n);
                if u.abs() - h > gap {
                    gap = u.abs() - h;
                    normal = -u.signum() * n;
                }
            }
            if gap <= 0. || (t > 0. && gap <= TOLERANCE) {
                return (t > 0. || gap >= -TOLERANCE).then_some((t, normal));
            }
            let speed = self.motion.dot(normal);
            let cap = speed + angle * (radius + corner);
            if cap <= 0. || (limit - t) * cap < gap { return None; }
            // Also bound the centre by its instantaneous speed and
            // maximum angular acceleration. This converges near pivots.
            let v = speed + self.turn.cross(offset).dot(normal) + angle * corner;
            let a = angle * angle * radius;
            let root = (v * v + 2. * a * gap).sqrt();
            let local = if v >= 0. { 2. * gap / (v + root) } else { (root - v) / a };
            t += (gap / cap).max(local);
            if t > limit { return None; }
        }
        None
    }

    fn cube(&self, arm: DVec3, limit: f64) -> Option<Hit> {
        let (t, normal) = if self.turn == DVec3::ZERO {
            translation(&self.fixed, self.start + self.a * arm, self.motion)?
        } else {
            self.rotating(arm, limit)?
        };
        if t > limit { return None; }
        let rotation = self.a.slerp(self.b, t).normalize();
        let center = self.start + self.motion * t;
        let point = patch(center + rotation * arm, rotation, normal, self.half)?;
        let r = point - center;
        if (self.motion + self.turn.cross(r)).dot(normal) <= 0. { return None; }
        Some(Hit { fraction: t, normal, point, center: DVec3::ZERO })
    }
}

pub(super) fn first(
    body: &FallingBody, before: Pose, after: Pose, from: DVec3, to: DVec3, half: DVec3,
) -> Option<Hit> {
    let a = before.orientation.as_dquat().normalize();
    let mut b = after.orientation.as_dquat().normalize();
    if a.dot(b) < 0. { b = -b; }
    let start = before.center - from;
    let end = after.center - to;
    let turn = if a == b { DVec3::ZERO } else { (b * a.conjugate()).to_scaled_axis() };
    let sweep = Relative { start, motion: end - start, a, b, turn, half, fixed: planes(a, half) };
    let (pivot, first, last) = body.contact_grid();
    let pivot = pivot.as_dvec3();
    let edge = voxel_size();
    let unit = DVec3::splat(edge * 0.5);
    let inverse = a.conjugate();
    let reach = start.length().max(end.length()) + half.length() + unit.length();
    let arc = turn.length() * f64::from(body.contact_radius()).min(reach);
    let span = DMat3::from_quat(inverse).abs() * half + unit + arc + TOLERANCE;
    let lo = pivot - inverse * start;
    let hi = pivot - inverse * end;
    let low = ((lo.min(hi) - span) / edge).ceil().as_ivec3().max(first);
    let high = ((lo.max(hi) + span) / edge).floor().as_ivec3().min(last);
    if low.cmpgt(high).any() { return None; }
    let mut best: Option<Hit> = None;
    let mut count = 0_f64;
    let mut visit = |cell: IVec3| {
        let arm = cell.as_dvec3() * edge - pivot;
        let limit = best.as_ref().map_or(1., |h| (h.fraction + TOLERANCE).min(1.));
        let Some(hit) = sweep.cube(arm, limit) else { return };
        if let Some(first) = &mut best {
            if (hit.fraction - first.fraction).abs() <= TOLERANCE {
                if hit.normal.dot(first.normal) > 0.999999 {
                    first.point += hit.point;
                    count += 1.;
                }
                return;
            }
        }
        best = Some(hit);
        count = 1.;
    };
    // Query local cells directly on a vast owner. For a sparse shape
    // intersect the individual bricks instead of visiting the empty span.
    let grids = &body.grids;
    let size = high.as_dvec3() - low.as_dvec3() + 1.;
    if size.x * size.y * size.z < 32. * grids.grid.len() as f64 {
        for z in low.z..=high.z {
            for y in low.y..=high.y {
                for x in low.x..=high.x {
                    let c = Cell { x: x.into(), y: y.into(), z: z.into() };
                    if body.local_material(c).is_some() { visit(IVec3::new(x, y, z)); }
                }
            }
        }
    } else {
        for brick in &grids.grid {
            let (p, [w, h, d, _]) = brick.block();
            let end = p + IVec3::new(w as i32, h as i32, d as i32) - IVec3::ONE;
            let l = p.max(low);
            let r = end.min(high);
            if l.cmpgt(r).any() { continue; }
            for z in l.z..=r.z {
                for y in l.y..=r.y {
                    for x in l.x..=r.x {
                        let c = IVec3::new(x, y, z);
                        let word = brick.sample(c, &grids.cells);
                        if Material::ALL[(word >> 24) as usize].is_blocking() { visit(c); }
                    }
                }
            }
        }
    }
    let mut hit = best?;
    hit.center = from.lerp(to, hit.fraction);
    hit.point = hit.center + hit.point / count;
    Some(hit)
}
