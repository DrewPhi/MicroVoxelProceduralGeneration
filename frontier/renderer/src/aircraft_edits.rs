//! Swept aircraft against native solids. Sparse edits and generated pages
//! use the same inverse search and posed voxel SAT. Joint and flex state
//! are frozen at this physics tick, as for parked impacts.
use super::*;
use crate::{
    aircraft::{axes, swept_probes, wheel_points, Contact as FlightContact, ProbeBody, STRUT_TRAVEL},
    destruction::Contact,
    falling_body::sweep::BoxSweep,
};
use frontier_world::{voxel_grid, Cell, Material, RayHit, World};

#[cfg(test)]
thread_local! {
    static WORK: std::cell::Cell<(usize, usize)> = const { std::cell::Cell::new((0, 0)) };
}

// Padded model-space limits in metres. Tested against every structural
// cell including the fine-part lattice. A new model must choose its limits.
fn rest_extent(kind: ModelKind) -> Vec3 {
    match kind {
        ModelKind::Skyhawk | ModelKind::Scout | ModelKind::Da62 => Vec3::new(9., 4., 10.),
        ModelKind::Sr71 => Vec3::new(10., 5., 22.),
    }
}

// Bound all current joints before loading geometry or inverting matrices.
// Arbitrary body rotation preserves this radius throughout the sweep.
pub(super) fn coarse_radius(kind: ModelKind, joints: &[Mat4; Part::COUNT], flex: [f32; 2]) -> f64 {
    let extent = rest_extent(kind);
    let mut reach = Vec3::ZERO;
    for &m in joints {
        let bound = Mat3::from_mat4(m).abs() * extent + m.w_axis.truncate().abs();
        if !bound.is_finite() { return f64::INFINITY; }
        reach = reach.max(bound);
    }
    reach.y += flex[0].abs().max(flex[1].abs());
    f64::from(reach.length()) * 1.0001 + 0.001
}

/// Enumerate possible centres in rest-cell coordinates. Clip transverse
/// ranges in each dominant-axis slice to avoid filling a diagonal swept box.
pub(super) fn candidates(bounds: Bounds, a: Vec3, b: Vec3, extent: Vec3, mut visit: impl FnMut(IVec3)) {
    let lo = (a.min(b) - extent).ceil().as_ivec3().max(bounds.first);
    let hi = (a.max(b) + extent).floor().as_ivec3().min(bounds.last);
    if lo.cmpgt(hi).any() { return; }
    let delta = b - a;
    let d = (0..3).max_by(|&i, &j| delta[i].abs().total_cmp(&delta[j].abs())).unwrap();
    let (j, k) = ((d + 1) % 3, (d + 2) % 3);
    let mut cell = IVec3::ZERO;
    for i in lo[d]..=hi[d] {
        let (low, high) = if delta[d].abs() > 1e-8 {
            let t0 = (i as f32 - extent[d] - a[d]) / delta[d];
            let t1 = (i as f32 + extent[d] - a[d]) / delta[d];
            let p = a + delta * t0.clamp(0., 1.);
            let q = a + delta * t1.clamp(0., 1.);
            (
                (p.min(q) - extent).ceil().as_ivec3().max(lo),
                (p.max(q) + extent).floor().as_ivec3().min(hi),
            )
        } else {
            (lo, hi)
        };
        cell[d] = i;
        for y in low[j]..=high[j] {
            cell[j] = y;
            for z in low[k]..=high[k] {
                cell[k] = z;
                visit(cell);
            }
        }
    }
}

// Coordinates in the part's unposed cell grid. Use the same half-open
// ownership as the terrain DDA for a ray exactly on an interior seam.
fn crosses_cell(a: Vec3, b: Vec3, c: IVec3) -> bool {
    let (mut enter, mut leave) = (0f32, f32::INFINITY);
    let p = a - c.as_vec3();
    for i in 0..3 {
        let delta = b[i] - a[i];
        if delta == 0. {
            if !(-0.5..0.5).contains(&p[i]) { return false; }
        } else {
            let t0 = (-0.5 - p[i]) / delta;
            let t1 = (0.5 - p[i]) / delta;
            enter = enter.max(t0.min(t1));
            leave = leave.min(t0.max(t1));
        }
    }
    enter <= 1. && enter < leave
}

impl Hull {
    /// Test a sight line (edge = 0) or a stationary world voxel. Both
    /// endpoints are in world axes relative to the parked aircraft origin.
    pub(crate) fn blocks_edit(&self, inverse: Mat3, start: Vec3, end: Vec3, edge: f32) -> bool {
        self.blocks_except(inverse, start, end, edge, |_, _| false)
    }

    pub(super) fn blocks_except(
        &self, inverse: Mat3, start: Vec3, end: Vec3, edge: f32,
        excluded: impl Fn(Part, IVec3) -> bool,
    ) -> bool {
        debug_assert!(edge == 0. || start == end);
        self.blocks_query::<false>(inverse, start, end, Vec3::splat(edge), excluded)
    }

    /// A parked plane can overlap one corner of a large construction.
    /// Share the joint pose and one SAT per part across the whole volume.
    pub(crate) fn blocks_box(&self, inverse: Mat3, center: Vec3, size: Vec3) -> bool {
        self.blocks_query::<true>(inverse, center, center, size, |_, _| false)
    }

    fn blocks_query<const BOX: bool>(
        &self, inverse: Mat3, start: Vec3, end: Vec3, size: Vec3,
        excluded: impl Fn(Part, IVec3) -> bool,
    ) -> bool {
        let a = inverse * start;
        let b = inverse * end;
        let half = inverse.abs() * (size * 0.5);
        let lo = a.min(b) - half;
        let hi = a.max(b) + half;
        if lo.cmpgt(self.high).any() || hi.cmplt(self.low).any() { return false; }
        let model = structural_cells(self.kind);
        for s in &self.parts {
            if lo.cmpgt(s.high).any() || hi.cmplt(s.low).any() { continue; }
            if BOX {
                // Avoid scanning an entire diagonal rest-space AABB. Empty
                // pages and completely detached stations never enter the SAT.
                let (scale, rot, _) = s.joint.to_scale_rotation_translation();
                let q = (Quat::from_mat3(&inverse.transpose()) * rot).normalize();
                let planes = BoxSweep::boxes(q, scale.abs() * damage::EDGE, size);
                for page in pages(self.kind, s.part) {
                    if page.members & self.attached == 0 { continue; }
                    let (mid, radius) = page.posed_box(s, self.flex_limit());
                    if (a - mid).abs().cmpgt(half + radius + 0.0001).any() { continue; }
                    let base = page.low & IVec3::splat(!7);
                    for (z, mut bits) in page.layers.into_iter().enumerate() {
                        while bits != 0 {
                            let i = bits.trailing_zeros() as i32;
                            bits &= bits - 1;
                            let c = base + IVec3::new(i & 7, i >> 3, z as i32);
                            let Some((_, local)) = self.posed_cell(s, c) else { continue };
                            let delta = inverse.transpose() * local - start;
                            if planes.entry(delta, delta).is_some() { return true; }
                        }
                    }
                }
                continue;
            }
            let edge = size.x;
            let rest = |p| s.inverse.transform_point3(p) / damage::EDGE - 0.5;
            let (first, last) = (rest(a), rest(b));
            let up = s.inverse.transform_vector3(Vec3::Y) / damage::EDGE;
            let inv = Mat3::from_mat4(s.inverse) * inverse;
            let extent = inv.abs() * Vec3::splat(edge * 0.5 / damage::EDGE)
                + up.abs() * self.flex_limit() + 0.501;
            let planes = (edge > 0.).then(|| {
                let (scale, rot, _) = s.joint.to_scale_rotation_translation();
                let q = (Quat::from_mat3(&inverse.transpose()) * rot).normalize();
                BoxSweep::new(q, scale.abs() * damage::EDGE, edge, 0.)
            });
            let mut hit = false;
            candidates(s.bounds, first, last, extent, |c| {
                if hit || !model[s.part as usize].contains_key(&c) || excluded(s.part, c) { return; }
                let node = damage::owner_for(self.kind, s.part, c);
                if !damage::live(self.attached, node) { return; }
                let center = (c.as_vec3() + 0.5) * damage::EDGE;
                let lift = if (1..17).contains(&node) {
                    damage::flex_profile(self.kind, center.x, self.flex).0
                } else { 0. };
                hit = if let Some(planes) = &planes {
                    let local = s.joint.transform_point3(center) + Vec3::Y * lift;
                    let delta = inverse.transpose() * local - start;
                    planes.entry(delta, delta).is_some()
                } else {
                    crosses_cell(first - up * lift, last - up * lift, c)
                };
            });
            if hit { return true; }
        }
        false
    }
}

fn pose(p: Camera) -> Pose {
    Pose { center: p.position, orientation: Quat::from_mat3(&axes(p)).normalize() }
}

impl Aircraft {
    /// Replace sparse body probes on the volumetric source, retaining
    /// the existing wheel sensors and travel rules in each flight mode.
    pub(in crate::aircraft) fn native_contact(
        &mut self, world: &World, from: Camera, to: Camera,
    ) -> Option<FlightContact> {
        let view = self.presentation(to);
        let joints = damage::pose_joints(view);
        let gear_down = self.gear < 0.03;
        let attached = self.attached();
        let wheels = wheel_points(view.kind).into_iter().enumerate()
            .filter(|(i, _)| gear_down && damage::live(attached, damage::GEAR_FIRST + i))
            .map(|(i, p)| (damage::GEAR_FIRST + i, p + Vec3::Y * STRUT_TRAVEL));
        let radius = coarse_radius(view.kind, &joints, view.wing_flex)
            .max(crate::destruction::probe_radius(wheels.clone().map(|(_, p)| p)));
        if frontier_world::highlands::clear_sweep(
            world, from.position.to_array(), to.position.to_array(), radius,
        ) {
            return None;
        }
        let contact = |impact: Contact| FlightContact {
            fraction: impact.fraction, wheel_on_top: false, impact,
        };
        let solid = Assembly::flight(attached, view, &joints).solid_contact(
            world, pose(from), pose(to), gear_down, Some(&mut self.terrain), |_, _| false,
        ).map(contact);
        if !gear_down { return solid; }
        let gear = if self.damage.is_some() {
            crate::destruction::sweep(world, pose(from), pose(to), wheels).map(contact)
        } else {
            swept_probes(world, from, to, STRUT_TRAVEL, view.kind, true, ProbeBody::WheelsOnly)
        };
        solid.into_iter().chain(gear).min_by(|a, b| a.fraction.total_cmp(&b.fraction))
    }

    pub(in crate::aircraft) fn edited_contact(
        &self, world: &World, from: Camera, to: Camera,
    ) -> Option<Contact> {
        if !world.has_blocking_overrides() { return None; }
        let view = self.presentation(to);
        let joints = damage::pose_joints(view);
        Assembly::flight(self.attached(), view, &joints).solid_contact(
            world, pose(from), pose(to), self.gear < 0.03, None, |_, _| false,
        )
    }
}

impl Assembly<'_> {
    /// The caller selects the live gear suspension and any already ejected
    /// cells. Everything else uses the same moving oriented voxel boxes.
    pub(crate) fn solid_contact(
        self, world: &World, from: Pose, to: Pose, suspension: bool,
        mut ground: Option<&mut TerrainPages>,
        excluded: impl Fn(Part, IVec3) -> bool,
    ) -> Option<Contact> {
        let grid = voxel_grid();
        let mut placed = world.has_blocking_overrides();
        if placed {
            let margin = coarse_radius(self.kind, self.joints, self.flex)
                + f64::from(self.center.length()) + grid.size_m();
            let low = from.center.min(to.center) - margin;
            let high = from.center.max(to.center) + margin + grid.size_m();
            if let (Some(lo), Some(hi)) = (grid.checked_cell(low.to_array()), grid.checked_cell(high.to_array())) {
                placed = world.may_have_blocking_overrides(lo, hi);
            }
        }
        if !placed && ground.is_none() { return None; }
        if let Some(terrain) = &mut ground { terrain.prepare(world); }
        #[cfg(test)]
        WORK.with(|w| w.set((w.get().0 + 1, w.get().1)));
        let hull = Hull::from_assembly(self);
        let radius = hull.radius_from(Vec3::ZERO);
        let model = structural_cells(hull.kind);
        let edge = grid.size_m() as f32;
        let mut best: Option<Contact> = None;
        for segment in segments(from, to, radius, edge) {
            let Segment { f, g, c0, c1, q0, qm, q1, da } = segment;
            let mid = Mat3::from_quat(qm);
            for s in &hull.parts {
                // Deployed wheels still use the suspension solver below
                // maximum travel. A post higher up can strike the leg or
                // the tyre even if it misses the central wheel ray.
                let sensor = if suspension && matches!(s.part,
                    Part::NoseGear | Part::LeftStrut | Part::RightStrut
                    | Part::NoseWheel | Part::LeftWheel | Part::RightWheel)
                {
                    let owner = damage::owner_for(hull.kind, s.part, s.bounds.first);
                    if !damage::live(hull.attached, owner) { continue; }
                    let tread = wheel_points(hull.kind)[owner - damage::GEAR_FIRST];
                    Some(tread + Vec3::Y * STRUT_TRAVEL)
                } else { None };
                // Every point is within radius * da/2 of its pose with
                // the midpoint rotation. Keep both sides of endpoint faces.
                let turn = radius * da * 0.5 + 0.0001;
                let center = mid * ((s.low + s.high) * 0.5);
                let half = mid.abs() * ((s.high - s.low) * 0.5) + turn;
                let mut min = grid.checked_cell((c0.min(c1) + (center - half).as_dvec3()).to_array())?;
                if let Some(p) = sensor.filter(|_| mid.y_axis.y - da * 0.5 >= 0.35) {
                    // Bound the lowest possible sensor height over the
                    // full arc, excluding flat runway cells before lookup.
                    let h0 = c0.y + f64::from((q0 * p).y);
                    let h1 = c1.y + f64::from((q1 * p).y);
                    let low = h0.min(h1) - f64::from(p.length() * da * da / 8. + 0.0001);
                    min.y = min.y.max(grid.checked_cell([0., low, 0.])?.y);
                }
                let max = grid.checked_cell(
                    (c0.max(c1) + (center + half).as_dvec3() + grid.size_m()).to_array(),
                )?;
                if min.y >= max.y { continue; }
                let blocks = if placed { world.blocking_overrides_in_bounds(min, max) } else { Vec::new() };
                if blocks.is_empty() && ground.is_none() { continue; }
                let (scale, rotation, _) = s.joint.to_scale_rotation_translation();
                if scale.abs().min_element() <= 1e-5 || !rotation.is_finite() { continue; }
                let size = scale.abs() * damage::EDGE;
                let pad = arc_pad(radius, size, da);
                let planes = BoxSweep::new((qm * rotation).normalize(), size, edge, pad);
                let inv = Mat3::from_mat4(s.inverse);
                let spread = (inv * mid.transpose()).abs() * Vec3::splat(edge * 0.5);
                let guard = Vec3::splat(turn + pad) + Vec3::Y * hull.flex_limit();
                let extent = (spread + inv.abs() * guard) / damage::EDGE + 0.5;
                let consider = |cell: Cell, material: Option<Material>, page: Option<&Page>, best: &mut Option<Contact>| {
                    let obstacle = DVec3::from_array(cell.center_m());
                    let rest_index = |p: DVec3| {
                        let body = qm.conjugate() * (obstacle - p).as_vec3();
                        s.inverse.transform_point3(body) / damage::EDGE - 0.5
                    };
                    let limits = page.map_or(s.bounds, |p| Bounds { first: p.low, last: p.high });
                    candidates(limits, rest_index(c0), rest_index(c1), extent, |c| {
                        #[cfg(test)]
                        WORK.with(|w| w.set((w.get().0, w.get().1 + 1)));
                        if !page.map_or_else(|| model[s.part as usize].contains_key(&c), |p| p.contains(c)) { return; }
                        let Some((node, local)) = hull.posed_cell(s, c) else { return };
                        if excluded(s.part, c) { return; }
                        let p0 = (c0 - obstacle).as_vec3() + q0 * local;
                        let p1 = (c1 - obstacle).as_vec3() + q1 * local;
                        let Some((t, normal)) = planes.approaching(p0, p1) else { return };
                        let fraction = f + (g - f) * f64::from(t);
                        if best.as_ref().is_some_and(|hit| hit.fraction <= fraction) { return; }
                        if let Some(p) = sensor {
                            let q = from.orientation.slerp(to.orientation, fraction as f32).normalize();
                            let limit = from.center.lerp(to.center, fraction).y + f64::from((q * p).y);
                            let top = obstacle.y + grid.size_m() * 0.5;
                            if (q * Vec3::Y).y >= 0.35 && top <= limit { return; }
                        }
                        // An excavated cell is still present in the immutable
                        // source mask. Only canonical surviving geometry hits.
                        let Some(material) = material.or_else(|| crate::aircraft::generated_hit(world, cell)) else { return };
                        let h = Vec3::splat(edge * 0.5);
                        let point = obstacle + p0.lerp(p1, t).clamp(-h, h).as_dvec3();
                        let mut face = [0; 3];
                        let d = (0..3).max_by(|&i, &j| normal[i].abs().total_cmp(&normal[j].abs())).unwrap();
                        face[d] = normal[d].signum() as i32;
                        *best = Some(Contact {
                            hit: RayHit {
                                cell,
                                material,
                                distance: from.center.distance(to.center) * fraction,
                                normal: face,
                            },
                            point, normal, fraction, local, node,
                        });
                    });
                };
                for (cell, material) in blocks {
                    consider(cell, Some(material), None, &mut best);
                }
                if let Some(terrain) = &mut ground {
                    terrain.visit(world, &hull, s, segment, turn, min, max, &mut best, |cell, page, best| {
                        consider(cell, None, Some(page), best);
                    });
                }
            }
            if best.is_some() { return best; }
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::aircraft::dynamics::Dynamics;

    fn level() -> Camera {
        Camera {
            position: DVec3::new(-2048., 5000., 1024.),
            yaw: 0., pitch: 0., roll: 0.,
            ..Camera::fixture()
        }
    }

    fn twin() -> Aircraft {
        Aircraft { dynamics: Dynamics::for_kind(ModelKind::Da62), ..Default::default() }
    }

    #[test]
    fn highlands_clearance_parked_wing_blocks_edits_until_detached() {
        use crate::{mining::Mining, shared_world::Reach};
        use std::time::{Duration, Instant};
        let mut plane = twin();
        plane.dynamics.wing_flex = [0.32, 0.];
        let cell = damage::asset_for(plane.kind()).cells[8].iter()
            .filter(|(part, _, _)| *part == Part::Body)
            .map(|(_, c, _)| *c).max_by_key(|c| (c.x, c.y, c.z)).unwrap();
        let rest = (cell.as_vec3() + 0.5) * damage::EDGE;
        let local = damage::flex_point(plane.kind(), rest, rest.x, plane.dynamics.wing_flex);
        let target = Cell { x: -33000, y: 80000, z: -60001 };
        let tip = DVec3::from_array(target.center_m()) - DVec3::Z * 0.5;
        let eye = tip - DVec3::Z * 0.5;
        let camera = Camera { position: eye, ..level() };
        let pose = Camera { position: tip - local.as_dvec3(), ..level() };
        let mut parked = (plane, pose);
        let reach = Reach::near(eye, None, Some(&parked));
        let block = Cell::from_meters(tip.to_array());
        assert!(reach.overlaps(block));
        let pitch = frontier_world::voxel_size() as f32;
        assert!(reach.overlaps_box(tip, Vec3::new(9., 1., 5.) * pitch));
        assert!(reach.blocked(eye, Vec3::Z, 0.5));
        let mut world = World::empty(71);
        world.set(target, Material::Snow);
        let mut mine = Mining::new(false);
        let now = Instant::now();
        mine.press(now);
        mine.release_near(&mut world, camera, now + Duration::from_secs(1), &reach);
        assert_eq!((mine.impacts, world.material(target)), (0, Material::Snow));
        assert!(mine.overlay_near(&world, camera, 1., true, now, &reach).outline.is_none());
        parked.0.dynamics.attached &= !(1 << 8);
        let clear = Reach::near(eye, None, Some(&parked));
        assert!(!clear.overlaps(block));
        assert!(!clear.overlaps_box(tip, Vec3::splat(pitch)));
        assert!(mine.overlay_near(&world, camera, 1., true, now, &clear).outline.is_some());
    }

    #[test]
    fn highlands_camera_build_parked_box_matches_native_cells_after_roll_and_flex() {
        let mut plane = twin();
        plane.dynamics.wing_flex = [0.32, -0.16];
        let pose = Camera { yaw: 0.53, pitch: 0.24, roll: -0.35, ..level() };
        let inverse = axes(pose).transpose();
        let hull = Hull::new(&plane, pose);
        let pitch = frontier_world::voxel_size() as f32;
        let size = Vec3::new(5., 1., 3.) * pitch;
        let mut tested = 0;
        for section in &hull.parts {
            // Include small child grids, flexed stations and empty spaces.
            let Some(page) = pages(hull.kind, section.part).first() else { continue };
            let base = page.low & IVec3::splat(!7);
            let (z, bits) = page.layers.iter().enumerate().find(|(_, b)| **b != 0).unwrap();
            let i = bits.trailing_zeros() as i32;
            let cell = base + IVec3::new(i & 7, i >> 3, z as i32);
            let Some((_, local)) = hull.posed_cell(section, cell) else { continue };
            for shift in [0., 0.23, 40.] {
                let center = inverse.transpose() * local + Vec3::Y * shift;
                let exact = (-2..=2).any(|x| (-1..=1).any(|z| {
                    let p = center + Vec3::new(x as f32, 0., z as f32) * pitch;
                    hull.blocks_edit(inverse, p, p, pitch)
                }));
                assert_eq!(hull.blocks_box(inverse, center, size), exact);
                if shift == 0. { assert!(exact); }
                if shift == 40. { assert!(!exact); }
            }
            tested += 1;
        }
        assert!(tested > 1);
    }

    #[test]
    fn highlands_clearance_parked_ray_seams_and_endpoint() {
        let origin = IVec3::ZERO;
        let a = Vec3::new(0.5, 0., -2.);
        let b = Vec3::new(0.5, 0., -0.5);
        assert!(!crosses_cell(a, b, origin));
        assert!(crosses_cell(a, b, IVec3::X));
        assert!(!crosses_cell(b, a, IVec3::X));
        assert!(!crosses_cell(a, b - Vec3::Z * 0.001, IVec3::X));
    }

    #[test]
    fn highlands_clearance_placed_wing_voxel_between_support_rays() {
        let mut world = World::highlands(71);
        let mut plane = twin();
        let asset = damage::asset_for(plane.kind());
        // Choose a leading-edge column that no old support ray traverses.
        let exposed = asset.cells[8].iter()
            .filter(|(part, c, _)| *part == Part::Body && !asset.probes.iter().flatten().any(|p| {
                let r = (*p / damage::EDGE).floor().as_ivec3();
                r.x == c.x && r.y == c.y
            }))
            .map(|(_, c, _)| *c).max_by_key(|c| c.z).unwrap();
        let start = level();
        let end = Camera { position: start.position + DVec3::Z * 4., ..start };
        let local = (exposed.as_vec3() + 0.5) * damage::EDGE;
        let block = Cell::from_meters((start.position + local.as_dvec3() + DVec3::Z * 2.).to_array());
        world.set(block, Material::Wood);
        let expected = (2. - f64::from(damage::EDGE)) / 4.;
        let rigid = plane.rigid_contact(&world, start, end).unwrap();
        assert!((rigid.fraction - expected).abs() < 1e-6);
        plane.enable_damage();
        let hit = plane.collision(&world, start, end).unwrap();
        assert_eq!((hit.hit.cell, hit.node, hit.normal), (block, 8, -Vec3::Z));
        assert!((hit.fraction - expected).abs() < 1e-6);
        let attached = plane.dynamics.attached;
        plane.dynamics.attached &= !(1 << 8);
        assert!(plane.collision(&world, start, end).is_none());
        plane.dynamics.attached = attached;
        world.set(block, Material::Air);
        assert!(plane.collision(&world, start, end).is_none());
    }

    #[test]
    fn highlands_clearance_turning_flexed_wing_at_large_negative_coordinates() {
        let mut world = World::highlands(0);
        let mut plane = twin();
        plane.dynamics.wing_flex = [0.58, -0.05];
        let pose = Camera {
            position: DVec3::new(-100_000_000.25, 5000., -100_000_000.5),
            ..level()
        };
        let cell = damage::asset_for(plane.kind()).cells[8].iter()
            .filter(|(part, _, _)| *part == Part::Body)
            .map(|(_, c, _)| *c).max_by_key(|c| c.x).unwrap();
        let rest = (cell.as_vec3() + 0.5) * damage::EDGE;
        let local = damage::flex_point(plane.kind(), rest, rest.x, plane.dynamics.wing_flex);
        let block = Cell::from_meters((pose.position + local.as_dvec3()).to_array());
        world.replay_terrain_edits([(block, Material::Wood)]);
        let a = Camera { roll: -0.35, ..pose };
        let b = Camera { roll: 0.35, ..pose };
        for (start, end) in [(a, b), (b, a)] {
            let hit = plane.edited_contact(&world, start, end).unwrap();
            assert_eq!((hit.hit.cell, hit.node), (block, 8));
            assert!((0.3..0.7).contains(&hit.fraction));
            assert!(hit.normal.is_normalized());
        }
        let p = Camera { position: pose.position + DVec3::Z * 8., ..pose };
        let q = Camera { position: pose.position - DVec3::Z * 8., ..pose };
        assert!(plane.edited_contact(&world, p, q).is_some());
        plane.dynamics.wing_flex = [0.; 2];
        assert!(plane.edited_contact(&world, p, q).is_none());
    }

    #[test]
    fn highlands_clearance_piloted_wing_clips_a_generated_runway_corner() {
        let mut plane = twin();
        let tip = damage::asset_for(plane.kind()).cells[8].iter()
            .filter(|(part, _, _)| *part == Part::Body)
            .map(|(_, c, _)| *c).max_by_key(|p| (p.x, p.z, p.y)).unwrap();
        let local = ((tip.as_vec3() + 0.5) * damage::EDGE).as_dvec3();
        let strip = frontier_world::DirtRunway::new([-32769, -60001], 80000, false);
        let mut world = World::from_fbm_terrain(
            World::highlands(44).fbm_terrain().unwrap().clone().with_dirt_runway(strip),
        );
        let [x, z] = strip.native_bounds().0;
        let cell = Cell { x, y: strip.top_cells() - 1, z };
        let center = DVec3::from_array(cell.center_m()) - local;
        let start = Camera { position: center - DVec3::Z * 0.1875, ..level() };
        let end = Camera { position: center - DVec3::Z * 0.03125, ..start };
        assert!(crate::aircraft::swept_contact(
            &world, start, end, STRUT_TRAVEL, plane.kind(), true,
        ).is_none());
        let rigid = plane.rigid_contact(&world, start, end).unwrap();
        assert!((rigid.fraction - 0.8).abs() < 1e-5);
        plane.enable_damage();
        let hit = plane.collision(&world, start, end).unwrap();
        assert_eq!((hit.node, hit.normal), (8, -Vec3::Z));
        assert_eq!(hit.fraction, rigid.fraction);
        world.replay_terrain_edits((0..8).map(|dy| (Cell { y: cell.y - dy, ..cell }, Material::Air)));
        assert!(plane.collision(&world, start, end).is_none());
        world.set(cell, Material::Ice);
        assert_eq!(plane.collision(&world, start, end).unwrap().hit.cell, cell);
    }

    #[test]
    fn highlands_clearance_graded_taxi_preserves_tyre_travel() {
        let strip = crate::aircraft::highlands_runway();
        let world = World::from_fbm_terrain(
            World::highlands(8).fbm_terrain().unwrap().clone().with_dirt_runway(strip),
        );
        for kind in [ModelKind::Skyhawk, ModelKind::Scout, ModelKind::Da62, ModelKind::Sr71] {
            let mut start = level();
            let mut plane = Aircraft::park_on_runway(&world, &mut start, strip, kind).unwrap();
            let position = start.position + axes(start).z_axis.as_dvec3() * 0.25;
            let end = Camera { position, ..start };
            assert!(plane.rigid_contact(&world, start, end).is_none(), "{kind:?}");
            plane.enable_damage();
            if plane.damage.is_some() {
                assert!(plane.collision(&world, start, end).is_none(), "{kind:?}");
            }
        }
    }

    #[test]
    fn highlands_clearance_no_placed_solids_means_no_hull_work() {
        let mut world = World::highlands(123);
        let mut plane = twin();
        let start = level();
        let end = Camera { position: start.position - DVec3::Z * 8., ..start };
        let c = Cell::from_meters(start.position.to_array());
        WORK.with(|w| w.set((0, 0)));
        for _ in 0..128 {
            assert!(plane.rigid_contact(&world, start, end).is_none());
        }
        world.set(c, Material::Stone);
        world.set(c, Material::Air);
        assert!(plane.rigid_contact(&world, start, end).is_none());
        WORK.with(|w| assert_eq!(w.get(), (0, 0)));
        world.set(Cell { y: 1, ..c }, Material::Wood);
        assert!(plane.rigid_contact(&world, start, end).is_none());
        WORK.with(|w| assert_eq!(w.get(), (0, 0)));
    }

    #[test]
    fn highlands_clearance_coarse_bound_encloses_all_structural_cells() {
        for kind in [ModelKind::Scout, ModelKind::Skyhawk, ModelKind::Da62, ModelKind::Sr71] {
            let extent = rest_extent(kind);
            for b in bounds(kind, u64::MAX).iter().flatten() {
                assert!((b.first.as_vec3() * damage::EDGE).cmpge(-extent).all());
                assert!(((b.last.as_vec3() + 1.) * damage::EDGE).cmple(extent).all());
            }
            let plane = Aircraft {
                dynamics: Dynamics { wing_flex: [0.68, -0.49], ..Dynamics::for_kind(kind) },
                gear: 0.5, door: 1., controls: Vec3::new(-1., 1., 1.),
                wheel_turn: [0.4, 1.7, 3.1], gear_compression: [0.24, 0.18, 0.02],
                ..Default::default()
            };
            let view = plane.presentation(level());
            let radius = coarse_radius(kind, &damage::pose_joints(view), view.wing_flex);
            assert!(f64::from(Hull::new(&plane, level()).radius_from(Vec3::ZERO)) <= radius);
        }
    }

    #[test]
    fn highlands_clearance_distant_foundations_skip_hull_even_after_refill() {
        let mut plane = twin();
        let start = level();
        let end = Camera { position: start.position + DVec3::Z * 8., ..start };
        let c = Cell::from_meters(start.position.to_array());
        for [x, y, z] in [[-8192, 0, 0], [0, -8192, 0], [0, 0, 8192]] {
            let mut world = World::highlands(71);
            world.replay_terrain_edits((0..1024).map(|i| (
                Cell { x: c.x + x + i / 32, y: c.y + y, z: c.z + z + i % 32 },
                Material::Stone,
            )));
            let distant = world.clone();
            WORK.with(|w| w.set((0, 0)));
            assert!(plane.rigid_contact(&world, start, end).is_none());
            WORK.with(|w| assert_eq!(w.get(), (0, 0)));
            world.set(c, Material::Wood);
            let _ = plane.edited_contact(&world, start, end);
            WORK.with(|w| assert_eq!(w.get().0, 1));
            world.set(c, Material::Air);
            WORK.with(|w| w.set((0, 0)));
            for snapshot in [&world, &distant] {
                assert!(frontier_world::highlands::clear_sweep(
                    snapshot, start.position.to_array(), end.position.to_array(), 10.,
                ));
                assert!(plane.rigid_contact(snapshot, start, end).is_none());
            }
            WORK.with(|w| assert_eq!(w.get(), (0, 0)));
        }
    }

    #[test]
    fn highlands_clearance_edited_runway_support_and_raised_leg_strike() {
        let mut world = World::highlands(744);
        let mut plane = twin();
        let mut start = level();
        let wheel = wheel_points(plane.kind())[1];
        start.position.y -= f64::from(wheel.y) + 0.03125;
        plane.gear_compression[1] = 0.03125;
        let end = Camera { position: start.position + DVec3::Z * 1.5, ..start };
        let floor = Cell::from_meters((start.position + wheel.as_dvec3()).to_array());
        world.replay_terrain_edits((0..32).map(|dz| (
            Cell { z: floor.z + dz, ..floor }, Material::Stone,
        )));
        assert!(plane.rigid_contact(&world, start, end).is_none());
        let node = damage::GEAR_FIRST + 1;
        let leg = damage::asset_for(plane.kind()).cells[node].iter()
            .filter(|(part, _, _)| *part == Part::LeftStrut)
            .map(|(_, c, _)| *c).min_by_key(|c| (c.y + 13).abs()).unwrap();
        let local = (leg.as_vec3() + 0.5) * damage::EDGE + Vec3::Y * plane.gear_compression[1];
        let post = Cell::from_meters((start.position + local.as_dvec3() + DVec3::Z * 0.75).to_array());
        world.set(post, Material::Wood);
        let hit = plane.edited_contact(&world, start, end).unwrap();
        assert_eq!((hit.node, hit.hit.cell), (node, post));
        assert!((0.05..0.95).contains(&hit.fraction));
        plane.dynamics.attached &= !(1 << node);
        assert!(plane.edited_contact(&world, start, end).is_none());
    }

    #[test]
    fn highlands_clearance_diagonal_candidates_and_departing_contacts() {
        let bounds = Bounds { first: IVec3::splat(-128), last: IVec3::splat(128) };
        let a = Vec3::splat(128.);
        let mut count = 0;
        let mut diagonal = 0;
        candidates(bounds, a, -a, Vec3::splat(1.1), |p| {
            count += 1;
            if p.x == p.y && p.y == p.z { diagonal += 1; }
        });
        assert_eq!(diagonal, 257);
        assert!(count <= 257 * 25);
        let sweep = BoxSweep::new(Quat::IDENTITY, Vec3::ONE, 1., 0.);
        assert_eq!(sweep.approaching(Vec3::Z * 2., -Vec3::Z * 2.), Some((0.25, Vec3::Z)));
        assert_eq!(sweep.approaching(Vec3::Z, Vec3::ZERO), Some((0., Vec3::Z)));
        assert_eq!(sweep.approaching(Vec3::Z * 0.97, Vec3::Z * 2.), None);
        assert_eq!(sweep.approaching(Vec3::Z, Vec3::Z + Vec3::X), None);
    }
}
