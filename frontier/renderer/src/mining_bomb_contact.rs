//! A thrown bomb and a detached body occupy the same point only when
//! their sweeps meet at the same time. The projectile uses its center ray,
//! just as on terrain. A hit carries the bomb with a single native cell.
use super::*;
use crate::falling_body::{contacts::SettledBodies, FallingBody};
use glam::DMat3;

const CLEARANCE: f64 = 0.09;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(in crate::mining) enum Mount {
    Free,
    Terrain(Cell),
    Body { id: u64, cell: Cell, offset: DVec3 },
}

impl Mount {
    // A fracture can replace one index by an unrelated body. Release at the
    // last carried position and velocity when the original cell disappears.
    pub(super) fn carry(
        &mut self, world: &World, bodies: &[FallingBody], point: &mut DVec3,
        velocity: &mut DVec3, fraction: f64,
    ) -> bool {
        match *self {
            Self::Free => return false,
            Self::Terrain(cell) if world.blocking_hit(cell).is_some() => return true,
            Self::Terrain(_) => {}
            Self::Body { id, cell, offset } => {
                if let Some(body) = bodies.iter().find(|b| b.id == id && b.local_material(cell).is_some()) {
                    let (center, rotation) = body.face_pose(cell);
                    let end = center + rotation.as_dquat() * offset;
                    *point = point.lerp(end, fraction);
                    *velocity = body.contact_site(end).velocity;
                    return true;
                }
            }
        }
        *self = Self::Free;
        false
    }
}

// Gameplay model for a charge fixed to a single solid cell. Use the
// authored blast's 20 m/s ejection cap (runtime/src/project_blast.rs) as
// the separation speed scale. The 8 kg casing is the reaction mass. This
// represents one local pulse, independent of the terrain volume setting.
const SEPARATION_SPEED: f64 = 20.;
const PULSE_J: f64 = 0.5 * MASS * SEPARATION_SPEED * SEPARATION_SPEED;

impl Mining {
    pub(super) fn strike_bomb_owner(&mut self, world: &mut World) {
        use crate::falling_body::impact;
        let State::Armed { mount: Mount::Body { id, cell, offset }, .. } = self.bomb else {
            return;
        };
        let Some(i) = self.detached.iter().position(|b| b.id == id) else {
            return;
        };
        let body = &mut self.detached[i];
        if body.local_material(cell).is_none() {
            return;
        }
        // Push through the mounted face, along the line through the charge
        // center. A change in owner or an ambiguous interior site gets no kick.
        let half = DVec3::splat(voxel_size() * 0.5);
        let face = offset.clamp(-half, half);
        let (center, rotation) = body.face_pose(cell);
        let rotation = rotation.as_dquat().normalize();
        let Some(n) = (rotation * (face - offset)).try_normalize() else {
            return;
        };
        let point = center + rotation * face;
        let site = body.contact_site(point);
        let inverse = MASS.recip() + n.dot(site.response(n));
        // The owner (including its spin) and the vented casing receive
        // opposite impulses. For reduced mass mu their relative motion costs
        // J²/(2 mu). Reserve at most the same work again for blunt damage.
        let speed = SEPARATION_SPEED.min((PULSE_J * inverse).sqrt());
        let j = speed / inverse;
        let impulse = n * j;
        let recoil = 0.5 * j * j * inverse;
        let work = impact::CollisionWork::charge(
            body, cell, point, impulse.as_vec3(), speed as f32, (PULSE_J - recoil).max(0.) as f32,
        );
        self.worker.invalidate();
        body.contact_reaction(site, impulse);
        self.contacts.wake(i, body);
        self.aim_signature = None;
        if let Some(work) = work {
            // A manual trigger can precede the next rigid tick, which clears
            // the contact list. Process this one event now, but leave splits
            // queued until the normal publication point so indices stay valid.
            let cuts = impact::apply_into(
                &mut vec![work], world, std::slice::from_mut(body), &mut self.body_fractures, None,
            );
            debug_assert!(cuts.is_empty());
        }
    }
}

pub(super) struct Hit {
    pub fraction: f64,
    pub point: DVec3,
    pub mount: Mount,
    index: Option<usize>,
}

impl Hit {
    // A sticky point contact cancels relative velocity on all three axes.
    // Solve once at the carried center, including the owner's rotational
    // response. Do not rewind a host that has already resolved other contacts.
    pub(super) fn attach(
        &self, bodies: &mut [FallingBody], contacts: &mut SettledBodies, velocity: &mut DVec3,
    ) -> bool {
        let (Some(i), Mount::Body { id, cell, offset }) = (self.index, self.mount) else {
            *velocity = DVec3::ZERO;
            return false;
        };
        let body = &mut bodies[i];
        debug_assert_eq!(id, body.id);
        let (center, rotation) = body.face_pose(cell);
        let end = center + rotation.as_dquat() * offset;
        let site = body.contact_site(end);
        let response = |axis: DVec3| axis / MASS + site.response(axis);
        let mobility = DMat3::from_cols(response(DVec3::X), response(DVec3::Y), response(DVec3::Z));
        let impulse = mobility.inverse() * (*velocity - site.velocity);
        if impulse == DVec3::ZERO {
            return false;
        }
        body.contact_reaction(site, impulse);
        contacts.wake(i, body);
        *velocity = body.contact_site(end).velocity;
        true
    }
}

pub(super) fn first(
    world: &World, bodies: &[FallingBody], contacts: &SettledBodies,
    point: DVec3, delta: DVec3, elapsed: f64, step: f64, frame: f64,
) -> Option<Hit> {
    let length = delta.length();
    let mut first = None;
    if length >= 1e-12 {
        let dir = delta / length;
        if let Some(hit) = frontier_world::raycast_solid(world, point.to_array(), dir.to_array(), length) {
            first = Some(Hit {
                fraction: (hit.distance / length).clamp(0., 1.),
                point: point + dir * hit.distance + IVec3::from_array(hit.normal).as_dvec3() * CLEARANCE,
                mount: Mount::Terrain(hit.cell),
                index: None,
            });
        }
    }
    if bodies.is_empty() {
        return first;
    }
    // The broad phase interpolates both *full frame* sweeps. Extend just this
    // ballistic or water chord for that query, then restrict the native-grid
    // traversal to its actual interval. A later chord must never replay an
    // earlier crossing. Resting and newly detached bodies are included too.
    let start = point - delta * (elapsed / step);
    let end = point + delta * ((frame - elapsed) / step);
    for (i, before) in contacts.swept_candidates(bodies, start, end, 0.001) {
        let body = &bodies[i];
        let Some(mut hit) = sweep(
            body, before, point, delta, elapsed / frame, step / frame,
        ) else {
            continue;
        };
        // Terrain wins a tie, then retain the candidate order.
        if first.as_ref().is_none_or(|h| hit.fraction < h.fraction) {
            hit.index = Some(i);
            first = Some(hit);
        }
    }
    first
}

fn sweep(
    body: &FallingBody, before: destruction::Pose, point: DVec3, delta: DVec3,
    from: f64, span: f64,
) -> Option<Hit> {
    let (center, rotation) = body.world_pose();
    let a = point - before.center.lerp(center, from);
    let b = point + delta - before.center.lerp(center, from + span);
    if !crate::falling_body::sweep::reaches(a, b, f64::from(body.contact_radius())) {
        return None;
    }
    let origin = body.contact_grid().0.as_dvec3() + DVec3::splat(voxel_size() * 0.5);
    let q0 = before.orientation.as_dquat().normalize();
    let q1 = rotation.as_dquat().normalize();
    let orientation = |t: f64| q0.slerp(q1, from + t * span);
    let local = |t: f64| origin + orientation(t).conjugate() * a.lerp(b, t);
    // Translation is one exact relative DDA, at any speed. With rotation,
    // bound the second derivative of inverse-rotated linear motion and keep
    // chord error below 1/128 cell until the extreme-spin work cap.
    let turn = q0.angle_between(q1).abs() * span;
    let curvature = turn * (turn * a.length().max(b.length()) + 2. * a.distance(b));
    let n = (curvature * 16. / voxel_size()).sqrt().ceil().clamp(1., 128.) as usize;
    let mut p = local(0.);
    for k in 0..n {
        let q = local((k + 1) as f64 / n as f64);
        if let Some(hit) = destruction::sweep_segment(p, q, 0, Vec3::ZERO, |c| body.local_material(c)) {
            let fraction = (k as f64 + hit.fraction) / n as f64;
            let cell = hit.hit.cell;
            let arm = hit.normal.as_dvec3() * CLEARANCE;
            let offset = hit.point + arm - DVec3::from_array(cell.center_m());
            return Some(Hit {
                fraction,
                point: point + delta * fraction + orientation(fraction) * arm,
                mount: Mount::Body { id: body.id, cell, offset },
                index: None,
            });
        }
        p = q;
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use frontier_world::{tree_felling::DetachedVoxelBody, vegetation::PlantVoxel};

    fn piece(cells: impl IntoIterator<Item = (Cell, Material)>, point: DVec3, speed: Vec3) -> FallingBody {
        let voxels = cells.into_iter().map(|(cell, material)| PlantVoxel {
            cell, material, color: material.color(),
        }).collect();
        let mut body = FallingBody::new(
            DetachedVoxelBody { pivot: Cell::default(), voxels, module: None },
            Vec3::ZERO, 0,
        );
        body.launch(point, Quat::IDENTITY, speed, Vec3::ZERO);
        body
    }

    fn stone(point: DVec3, speed: Vec3) -> FallingBody {
        piece([(Cell::default(), Material::Stone)], point, speed)
    }

    fn shot(point: DVec3, velocity: DVec3, detached: Vec<FallingBody>) -> Mining {
        let mut m = Mining::new(false);
        m.bomb = State::Armed { point, velocity, left: FUSE, mount: Mount::Free };
        m.ingest_prepared(detached);
        m
    }

    fn mounted(body: FallingBody, tangent: f64) -> Mining {
        let cell = Cell::default();
        let offset = DVec3::new(-CLEARANCE - 0.5 * voxel_size(), tangent, 0.);
        let (center, rotation) = body.face_pose(cell);
        let point = center + rotation.as_dquat() * offset;
        let velocity = body.contact_site(point).velocity;
        let mount = Mount::Body { id: body.id, cell, offset };
        let mut m = shot(point, velocity, vec![body]);
        m.bomb = State::Armed { point, velocity, left: 0.005, mount };
        m
    }

    #[test]
    fn attached_detonation_bounds_recoil_and_damage_for_light_and_heavy_owners() {
        let tiny = piece([(Cell::default(), Material::Snow)], DVec3::ZERO, Vec3::X * 3.);
        let slab = (0..16).flat_map(|x| (-8..=8).flat_map(move |y| {
            (-8..=8).map(move |z| (Cell { x, y, z }, Material::Stone))
        }));
        let heavy = piece(slab, DVec3::ZERO, Vec3::ZERO);
        assert!(tiny.node().inverse_mass > 1. && heavy.node().inverse_mass < 0.001);
        for (remote, body) in [(true, tiny), (false, heavy)] {
            let mut world = World::empty(41);
            let before = body.node();
            let mut m = mounted(body, 0.);
            let neighbor = stone(DVec3::Y * 0.9, Vec3::ZERO);
            m.ingest_prepared(vec![neighbor]);
            if remote {
                m.throw_or_detonate(&mut world, Camera::fixture());
            } else {
                m.advance_bomb(&mut world, 1. / 64., None);
            }
            assert!(matches!(m.bomb, State::Burst { .. }));
            let after = m.detached[0].node();
            let j = (after.velocity - before.velocity) / before.inverse_mass;
            let inverse = MASS.recip() + before.inverse_mass;
            let expected = SEPARATION_SPEED.min((PULSE_J * inverse).sqrt());
            assert!(j.x > 0. && (j.x * inverse - expected).abs() < 1e-4);
            assert!(after.spin.length() < 1e-4);
            let recoil = 0.5 * inverse * j.length_squared();
            let ledger = &m.body_fractures.ledger;
            assert_eq!(ledger.impacts, 1);
            assert!((ledger.input_j - recoil).abs() < 0.005);
            assert!(ledger.input_j + recoil <= PULSE_J + 0.005);
            assert!(ledger.unallocated_j() >= -1e-5);
            assert_eq!(m.detached[1].node().velocity, DVec3::ZERO);
            m.throw_or_detonate(&mut world, Camera::fixture());
            m.advance_blast(&mut world);
            m.advance_bomb(&mut world, 1. / 64., None);
            assert_eq!(m.detached[0].node().velocity, after.velocity);
            assert_eq!(m.body_fractures.ledger.impacts, 1);
        }
    }

    #[test]
    fn attached_detonation_respects_rotated_face_and_off_center_inertia() {
        let mut world = World::empty(23);
        let mut body = stone(DVec3::ZERO, Vec3::ZERO);
        body.launch(DVec3::ZERO, Quat::from_rotation_z(std::f32::consts::FRAC_PI_2),
            Vec3::ZERO, Vec3::ZERO);
        let before = body.node();
        let mut m = mounted(body, 0.25 * voxel_size());
        m.throw_or_detonate(&mut world, Camera::fixture());
        let after = m.detached[0].node();
        assert!(after.velocity.y > 0. && after.velocity.x.abs() < 1e-4 && after.spin.z < 0.);
        let j = after.velocity / before.inverse_mass;
        let linear = 0.5 * j.length_squared() * (before.inverse_mass + MASS.recip());
        let spin = 0.5 * after.spin.dot(before.inverse_inertia.inverse() * after.spin);
        assert!((linear + spin - m.body_fractures.ledger.input_j).abs() < 0.005);
    }

    #[test]
    fn attached_detonation_breaks_a_weak_bond_without_replacing_live_indices() {
        let mut world = World::empty(42);
        let cells = (0..31).map(|x| (Cell { x, ..Cell::default() }, Material::Snow));
        let rod = piece(cells, DVec3::ZERO, Vec3::ZERO);
        let id = rod.id;
        let mut m = mounted(rod, 0.);
        m.throw_or_detonate(&mut world, Camera::fixture());
        assert_eq!(m.detached.len(), 1);
        assert_eq!(m.detached[0].id, id);
        assert!(m.body_fractures.ledger.faces > 0 && m.body_fractures.ledger.bond_j > 0.);
        m.body_fractures.finish(&mut m.detached);
        assert!(m.detached.len() >= 2);
        assert_eq!(m.detached.iter().map(FallingBody::native_cells).sum::<usize>(), 31);
        assert!(m.body_fractures.ledger.unallocated_j() >= -1e-5);
    }

    #[test]
    fn attached_detonation_skips_free_terrain_replaced_and_missing_cell_targets() {
        for mode in 0..4 {
            let mut world = World::empty(55);
            let mut m = mounted(stone(DVec3::ZERO, Vec3::ZERO), 0.);
            let State::Armed { mount, .. } = &mut m.bomb else { panic!() };
            match mode {
                0 => *mount = Mount::Free,
                1 => *mount = Mount::Terrain(Cell::default()),
                2 => m.detached[0] = stone(DVec3::ZERO, Vec3::ZERO),
                _ => {
                    let Mount::Body { cell, .. } = mount else { panic!() };
                    cell.y += 1;
                }
            }
            m.throw_or_detonate(&mut world, Camera::fixture());
            assert!(matches!(m.bomb, State::Burst { .. }));
            assert_eq!(m.detached[0].node().velocity, DVec3::ZERO);
            assert_eq!(m.body_fractures.ledger.impacts, 0);
        }
    }

    #[test]
    fn fast_throw_hits_first_native_cell_and_balances_the_sticking_impulse() {
        let mut world = World::empty(5);
        let c = DVec3::from_array(Cell::default().center_m());
        let speed = DVec3::X * 256.;
        let mut m = shot(c - 2. * DVec3::X, speed, vec![
            stone(c + DVec3::X, Vec3::ZERO),
            stone(c, Vec3::ZERO),
        ]);
        world.set(Cell { x: 8, ..Cell::default() }, Material::Stone);
        let dt = 1. / 64.;
        m.advance_bomb(&mut world, dt, None);
        let State::Armed { point, velocity, left, mount: Mount::Body { id, .. } } = m.bomb else {
            panic!("fast throw tunneled through a one-cell body");
        };
        let hit = &m.detached[1];
        assert_eq!(id, hit.id);
        assert_eq!(m.detached[0].node().velocity, DVec3::ZERO);
        let time = (2. - voxel_size() * 0.5) / speed.x;
        assert!((point.x + CLEARANCE).abs() < 1e-10);
        assert!((left - (0.85 - (f64::from(dt) - time))).abs() < 1e-10);
        let site = hit.contact_site(point);
        assert!(velocity.distance(site.velocity) < 1e-7);
        let momentum = hit.node().velocity / site.inverse_mass + MASS * velocity;
        assert!(momentum.distance(MASS * (speed + GRAVITY * time)) < 0.002);
    }

    #[test]
    fn falling_cell_must_cross_the_flight_path_at_the_same_time() {
        let dt = crate::physics::seconds(crate::physics::BODY);
        for (height, hit) in [(0.5, true), (1., false)] {
            let mut world = World::empty(7);
            let falling = stone(DVec3::Y * height, -Vec3::Y * 90.);
            let mut m = shot(-DVec3::X, DVec3::X * 180., vec![falling]);
            m.advance_with_surface(&mut world, Camera::fixture(), false, dt, None);
            let State::Armed { point, mount, .. } = m.bomb else { panic!() };
            assert_eq!(matches!(mount, Mount::Body { .. }), hit);
            if hit {
                assert!(point.y < -0.4, "a moving attachment must follow the falling cell");
            } else {
                assert!(point.x > 0.99, "the body only reached the path after the shot passed");
            }
        }
    }

    #[test]
    fn subdividing_a_shot_does_not_replay_the_body_motion() {
        let world = World::empty(5);
        let mut bodies = [stone(DVec3::Y * 0.75, -Vec3::Y * 90.)];
        let mut contacts = SettledBodies::default();
        contacts.track_actors(true);
        let dt = crate::physics::seconds(crate::physics::BODY);
        contacts.advance(&mut bodies, &world, dt);
        let first_in = |time: f64, length: f64| {
            first(&world, &bodies, &contacts, DVec3::X * (2. * time - 1.5),
                DVec3::X * (2. * length), time, length, 1.)
        };
        let all = first_in(0., 1.).unwrap();
        assert!(first_in(0., 0.5).is_none());
        let last = first_in(0.5, 0.5).unwrap();
        assert!((all.fraction - (0.5 + 0.5 * last.fraction)).abs() < 1e-10);
        assert!(all.point.distance(last.point) < 1e-10);
    }

    #[test]
    fn rotation_sweeps_a_thin_beam_through_an_otherwise_stationary_shot() {
        let cells = (-8..=8).map(|x| (Cell { x, ..Cell::default() }, Material::Stone));
        let mut beam = piece(cells, DVec3::ZERO, Vec3::ZERO);
        let before = destruction::Pose { center: DVec3::ZERO, orientation: Quat::IDENTITY };
        let quarter = std::f32::consts::FRAC_PI_2;
        beam.launch(DVec3::ZERO, Quat::from_rotation_z(quarter), Vec3::ZERO, Vec3::ZERO);
        let arm = voxel_size() * 8.;
        let point = DVec3::new(1., 1., 0.).normalize() * arm;
        let hit = sweep(&beam, before, point, DVec3::ZERO, 0., 1.).unwrap();
        let enter = 0.5 - (voxel_size() * 0.5 / arm).asin() / f64::from(quarter);
        assert!((hit.fraction - enter).abs() < 0.002);
        assert!(sweep(&beam, before, point + DVec3::Z * voxel_size(), DVec3::ZERO, 0., 1.).is_none());
    }

    #[test]
    fn nonblocking_gap_and_nearer_terrain_do_not_impulse_unrelated_bodies() {
        let mut world = World::empty(7);
        let wall = Cell { x: 8, ..Cell::default() };
        world.set(wall, Material::Stone);
        let c = DVec3::from_array(Cell::default().center_m());
        let gap = piece((-1..=1).map(|y| {
            let material = if y == 0 { Material::Leaf } else { Material::Wood };
            (Cell { y, ..Cell::default() }, material)
        }), c, Vec3::ZERO);
        let mut m = shot(c - DVec3::X, DVec3::X * 256., vec![gap, stone(c + DVec3::X, Vec3::ZERO)]);
        m.advance_bomb(&mut world, 1. / 64., None);
        assert!(matches!(m.bomb, State::Armed { mount: Mount::Terrain(cell), .. } if cell == wall));
        assert!(m.detached.iter().all(|b| b.node().velocity == DVec3::ZERO));
    }

    #[test]
    fn attachment_follows_pose_and_releases_with_site_velocity_after_owner_change() {
        let mut world = World::empty(3);
        let mut m = shot(-DVec3::X, DVec3::X * 128., vec![
            stone(DVec3::ZERO, Vec3::ZERO), stone(DVec3::Y * 10., Vec3::ZERO),
        ]);
        let dt = 1. / 64.;
        m.advance_bomb(&mut world, dt, None);
        let State::Armed { mount: Mount::Body { id, cell, offset }, .. } = m.bomb else { panic!() };
        m.detached.swap(0, 1);
        m.contacts.edited();
        m.detached[1].launch(DVec3::Z, Quat::from_rotation_y(1.), Vec3::X * 2., Vec3::Y * 3.);
        m.advance_bomb(&mut world, dt, None);
        let State::Armed { point, velocity, mount: Mount::Body { id: owner, .. }, .. } = m.bomb else {
            panic!("reordering detached bodies lost a valid attachment");
        };
        assert_eq!(id, owner);
        let (origin, turn) = m.detached[1].face_pose(cell);
        assert!(point.distance(origin + turn.as_dquat() * offset) < 1e-10);
        assert!(velocity.distance(m.detached[1].contact_site(point).velocity) < 1e-9);
        let mut missing = Mount::Body {
            id, cell: Cell { z: cell.z + 1, ..cell }, offset,
        };
        let (mut p, mut v) = (point, velocity);
        assert!(!missing.carry(&world, &m.detached, &mut p, &mut v, 1.));
        assert_eq!((missing, p, v), (Mount::Free, point, velocity));
        m.detached[1] = stone(DVec3::Y * 20., Vec3::ZERO);
        m.contacts.edited();
        m.advance_bomb(&mut world, dt, None);
        let State::Armed { point: released, velocity: speed, mount: Mount::Free, .. } = m.bomb else {
            panic!("a reused vector index is not the previous owner");
        };
        let t = f64::from(dt);
        assert!(speed.distance(velocity + GRAVITY * t) < 1e-9);
        assert!(released.distance(point + (velocity + GRAVITY * (0.5 * t)) * t) < 1e-9);
    }
}
