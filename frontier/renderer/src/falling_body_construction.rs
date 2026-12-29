//! A native post can fit between the probes of a slab, or through the
//! four projected corners of a single cube turned 45 degrees. For pure
//! translation, sweep placed cells back through the moving lattice.
use super::{destruction::Contact, sweep::BoxSweep, *};
use frontier_world::{voxel_grid, RayHit};

// Sweep a placed voxel through the body's native index space. Clip the
// next axis to the interval still inside the previous slabs, retaining
// the same X/Y/Z tie order as a complete swept-box enumeration.
struct Path {
    start: DVec3,
    delta: DVec3,
    extent: DVec3,
    first: IVec3,
    last: IVec3,
}

impl Path {
    fn new(
        a: Vec3, b: Vec3, inv: Quat, edge: f32,
        (offset, first, last): (Vec3, IVec3, IVec3),
    ) -> Self {
        // Leave room for roundoff in both f32 transforms. Keep all
        // subsequent interpolation and interval intersections in f64.
        let scale = f64::from(edge);
        let start = (inv * a + offset).as_dvec3() / scale;
        let end = (inv * b + offset).as_dvec3() / scale;
        let radius = a.abs().max(b.abs()).max(offset.abs()).max_element();
        let pad = f64::from(32. * f32::EPSILON * (radius + edge)) / scale;
        let half = Vec3::splat(0.5);
        let extent = (glam::Mat3::from_quat(inv).abs() * half + half).as_dvec3() + pad;
        Self { start, delta: end - start, extent, first, last }
    }

    fn range(&self, axis: usize, (lo, hi): (f64, f64)) -> std::ops::RangeInclusive<i32> {
        let a = self.start[axis] + self.delta[axis] * lo;
        let b = self.start[axis] + self.delta[axis] * hi;
        let low = (a.min(b) - self.extent[axis]).ceil() as i32;
        let high = (a.max(b) + self.extent[axis]).floor() as i32;
        low.max(self.first[axis])..=high.min(self.last[axis])
    }

    fn clip(&self, axis: usize, index: i32, span: (f64, f64)) -> (f64, f64) {
        let speed = self.delta[axis];
        if speed.abs() < 1e-12 {
            return span;
        }
        let d = f64::from(index) - self.start[axis];
        let a = (d - self.extent[axis]) / speed;
        let b = (d + self.extent[axis]) / speed;
        (span.0.max(a.min(b)), span.1.min(a.max(b)))
    }

    fn visit(&self, until: f64, mut visit: impl FnMut(IVec3)) {
        for x in self.range(0, (0., until)) {
            let tx = self.clip(0, x, (0., until));
            for y in self.range(1, tx) {
                let txy = self.clip(1, y, tx);
                for z in self.range(2, txy) {
                    visit(IVec3::new(x, y, z));
                }
            }
        }
    }
}

pub(super) struct Placement {
    pub(super) hit: Contact,
    tops: Vec<(Cell, Material)>,
}

impl FallingBody {
    pub(super) fn placement_contact(
        &self, world: &World, before: Pose, after: Pose, sampled: Option<Contact>,
    ) -> Option<Placement> {
        if !world.has_blocking_overrides()
            || before.orientation != after.orientation
            || sampled.is_some_and(|h| h.fraction == 0.)
        {
            return None;
        }
        let travel = after.center - before.center;
        let distance = travel.length();
        if distance < 1e-7 {
            return None;
        }
        let grid = voxel_grid();
        let edge = grid.size_m() as f32;
        let until = sampled.map_or(1., |h| h.fraction);
        let sweep = travel * until;
        let (low, high) = self.pose_bounds(before);
        let min = grid.checked_cell((low.min(low + sweep) - 0.001).to_array())?;
        let max = grid.checked_cell((high.max(high + sweep) + grid.size_m() + 0.001).to_array())?;
        let mut placed = world.blocking_overrides_in_bounds(min, max);
        if placed.is_empty() {
            return None;
        }

        let q = before.orientation;
        let inv = q.conjugate();
        let planes = BoxSweep::new(q, Vec3::splat(edge), edge, 0.);
        let bounds = self.contact_grid();
        let half = Vec3::splat(edge * 0.5);
        let mut result: Option<Contact> = None;
        // Reuse the visited prefix of the candidate buffer. Each placed
        // voxel contributes at most one top, even at a moving grid seam.
        let mut tops = 0;
        for index in 0..placed.len() {
            let (cell, material) = placed[index];
            let mut carries = false;
            let obstacle = DVec3::from_array(cell.center_m());
            let a = (obstacle - before.center).as_vec3();
            let b = (obstacle - after.center).as_vec3();
            Path::new(a, b, inv, edge, bounds).visit(until, |c| {
                if self.blocking_cell(c).is_none() {
                    return;
                }
                let arm = c.as_vec3() * edge - bounds.0;
                let start = q * arm - a;
                let end = q * arm - b;
                let Some((t, normal)) = planes.entry(start, end) else { return };
                // Existing overlaps have no entering face. Keep the
                // original probe for contacts within its inset.
                let fraction = f64::from(t);
                if !(0. ..=1.).contains(&t)
                    || sampled.is_some_and(|h| {
                        (h.fraction - fraction) * -travel.dot(normal.as_dvec3())
                            <= grid.size_m() * 0.004
                    })
                {
                    return;
                }
                if let Some(first) = result {
                    if first.fraction <= fraction {
                        // Keep the first impact for damage and recoil, but
                        // every simultaneous support for balance.
                        carries |= first.fraction == fraction
                            && first.normal.y > 0.99999 && normal.y > 0.99999;
                        return;
                    }
                }
                tops = 0;
                carries = normal.y > 0.99999;
                let center = start.lerp(end, t);
                let point = center.clamp(-half, half);
                let inset = half * 0.996;
                let local = arm + (inv * (point - center)).clamp(-inset, inset);
                let mut face = [0; 3];
                let d = (0..3).max_by(|&i, &j| {
                    normal[i].abs().total_cmp(&normal[j].abs())
                }).unwrap();
                face[d] = normal[d].signum() as i32;
                result = Some(Contact {
                    hit: RayHit { cell, material, normal: face, distance: distance * fraction },
                    point: obstacle + point.as_dvec3(),
                    normal,
                    fraction,
                    local,
                    node: 0,
                });
            });
            if carries {
                placed[tops] = (cell, material);
                tops += 1;
            }
        }
        placed.truncate(tops);
        result.map(|hit| Placement { hit, tops: placed })
    }

    // Recover a real support patch on the top of the post when the
    // ordinary probes missed it. Keep only exposed moving material.
    pub(super) fn placement_supports(&self, placement: Placement, points: &mut Vec<Support>) {
        let inv = self.rotation.conjugate();
        let skin = inv * (Vec3::Y * 0.003);
        let up = DVec3::Y * (voxel_size() * 0.5 + 0.001);
        // The support polygon lives in XZ. At each X only the two Z
        // extrema can be hull vertices. This retains at most six points
        // per native X column, independent of the depth of a platform.
        for row in placement.tops.chunk_by(|a, b| a.0.x == b.0.x) {
            for x in [-1., 0., 1.] {
                let mut ends: Option<[Support; 2]> = None;
                for &(cell, _) in row {
                    let top = DVec3::from_array(cell.center_m()) + up;
                    for z in [-1., 0., 1.] {
                        let world = top + DVec3::new(x, 0., z) * (0.498 * voxel_size());
                        let local = inv * (world - self.center).as_vec3();
                        if self.local_material(self.impact_cell(local + skin)).is_none()
                            || self.local_material(self.impact_cell(local - skin)).is_some()
                        {
                            continue;
                        }
                        let p = Support { world, local, cell };
                        let [lo, hi] = ends.get_or_insert([p, p]);
                        if world.z < lo.world.z { *lo = p; }
                        if world.z > hi.world.z { *hi = p; }
                    }
                }
                if let Some([lo, hi]) = ends {
                    points.push(lo);
                    if lo.world.z != hi.world.z { points.push(hi); }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn highlands_clearance_thin_clipping_matches_exhaustive_swept_boxes() {
        let edge = voxel_size() as f32;
        let bounds = (Vec3::new(0.25, -0.125, 0.5) * edge, IVec3::splat(-8), IVec3::splat(8));
        let turns = [
            Quat::IDENTITY,
            Quat::from_rotation_y(std::f32::consts::FRAC_PI_4),
            Quat::from_euler(glam::EulerRot::XYZ, 0.63, -1.23, 0.127),
        ];
        let mut paths = vec![
            (Vec3::splat(-11.), Vec3::splat(11.)),
            (Vec3::new(7., -17., 3.), Vec3::new(-9., 10., -7.)),
            (Vec3::new(-0.25, -0.75, 0.25), Vec3::new(0.1, 0.2, -0.2)),
        ];
        for x in [0.75 - 1e-6, 0.75, 0.75 + 1e-6] {
            // A face exactly grazing the central column, and either side.
            paths.push((Vec3::new(x, -9., -0.5), Vec3::new(x, 9., -0.5)));
        }
        for q in turns {
            let planes = BoxSweep::new(q, Vec3::splat(edge), edge, 0.);
            for &(p, r) in &paths {
                for (a, b) in [(p * edge, r * edge), (r * edge, p * edge)] {
                    for until in [0.375, 1.] {
                        // Enumerate every cell in the test volume, without
                        // inverse bounds or time clipping. Compare all hits
                        // in order so a lost equal-time candidate also fails.
                        let hit = |c: IVec3| {
                            let arm = q * (c.as_vec3() * edge - bounds.0);
                            let (t, n) = planes.entry(arm - a, arm - b)?;
                            (t >= 0. && f64::from(t) <= until)
                                .then_some((c, t.to_bits(), n))
                        };
                        let mut expected = Vec::new();
                        for x in -8..=8 {
                            for y in -8..=8 {
                                for z in -8..=8 {
                                    expected.extend(hit(IVec3::new(x, y, z)));
                                }
                            }
                        }
                        let mut actual = Vec::new();
                        Path::new(a, b, q.conjugate(), edge, bounds)
                            .visit(until, |c| actual.extend(hit(c)));
                        assert_eq!(actual, expected, "q={q:?}, a={a:?}, b={b:?}, until={until}");
                    }
                }
            }
        }
    }

    #[test]
    fn highlands_clearance_thin_diagonal_visits_a_narrow_band() {
        let edge = voxel_size() as f32;
        let bounds = (Vec3::ZERO, IVec3::splat(-64), IVec3::splat(64));
        let limit = Vec3::splat(64. * edge);
        let mut count = 0;
        Path::new(-limit, limit, Quat::IDENTITY, edge, bounds).visit(1., |_| count += 1);
        // For each X, at most five Y and five Z indices remain in range.
        assert!((129..=129 * 25).contains(&count), "{count} candidates");
    }
}
