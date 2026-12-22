//! Relative-motion sweeps between airborne native bodies. Sweep-and-prune uses
//! a conservative interval over each body's entire motion within the fixed tick.
use super::*;
#[path="moving_islands.rs"]
mod islands;
pub(super) use islands::Batch;

#[derive(Clone, Copy, PartialEq)]
pub(super) struct State {
    center: DVec3,
    rotation: Quat,
}

impl State {
    pub(super) fn from_body(body: &FallingBody) -> Self {
        Self {
            center: body.center,
            rotation: body.rotation,
        }
    }
    pub(super) fn pose(self) -> Pose {
        Pose {
            center: self.center,
            orientation: self.rotation,
        }
    }
}

#[derive(Clone, Copy)]
pub(super) struct Travel {
    pub(super) index: usize,
    pub(super) before: State,
    min: DVec3,
    max: DVec3,
}

impl Travel {
    pub(super) fn new(index: usize, before: State, body: &FallingBody) -> Self {
        let (min,max) = body.swept_bounds(before.pose(), State::from_body(body).pose());
        Self { index, before, min, max }
    }
}

#[derive(Clone, Copy)]
struct Hit {
    samples: usize,
    cells: [Cell; 2],
    fraction: f64,
    point: DVec3,
    normal: Vec3,
}

// Clip against the target's own grid-aligned bounds before asking the
// native DDA. This rejects probes on distant limbs of interleaved bodies.
use crate::physics::meets_box;

fn relative_segment(
    shape: &FallingBody, from: DVec3, to: DVec3, p: Vec3, initial: bool,
) -> Option<Contact> {
    let hit = destruction::sweep_segment(from, to, 0, p, |c| shape.local_material(c))?;
    if !initial || hit.hit.normal != [0; 3] || !crate::physics::enabled() {
        return Some(hit);
    }
    let offset = from - DVec3::from_array(hit.hit.cell.center_m());
    let d = offset.abs();
    let axis = if d.x >= d.y.max(d.z) { 0 } else if d.y >= d.z { 1 } else { 2 };
    if offset[axis] * (to[axis] - from[axis]) < 0. {
        // Closing motion still has a valid face. Use its geometric normal
        // so friction cannot turn a tangential slide into a head-on impact.
        let mut normal = Vec3::ZERO;
        normal[axis] = offset[axis].signum() as f32;
        return Some(Contact { normal, ..hit });
    }
    // Ignore only the initial cell. A subsequent obstacle still stops the sweep.
    destruction::sweep_segment(from, to, 0, p, |c| {
        if c == hit.hit.cell { None } else { shape.local_material(c) }
    })
}

fn sweep(mover: &FallingBody, from: State, shape: &FallingBody, previous: State) -> Option<Hit> {
    let origin = shape.center_local.as_dvec3() + DVec3::splat(voxel_size() / 2.);
    let local = |p: Pose, s: Pose| {
        let inverse = s.orientation.conjugate();
        Pose {
            center: origin + (inverse * (p.center - s.center).as_vec3()).as_dvec3(),
            orientation: inverse * p.orientation,
        }
    };
    let shape_from = previous.pose();
    let shape_to = State::from_body(shape).pose();
    let mover_from = from.pose();
    let mover_to = State::from_body(mover).pose();
    let before = local(mover_from, shape_from);
    let after = local(mover_to, shape_to);
    let reach = before
        .center
        .distance(origin)
        .max(after.center.distance(origin)) as f32
        + mover.radius;
    let segments =
        rigid_rotation::arc_segments(mover_from.orientation, mover_to.orientation, mover.radius)
            + rigid_rotation::arc_segments(shape_from.orientation, shape_to.orientation, reach)
            - 1;
    if segments == 1
        && before.center.distance_squared(after.center) < 1e-15
        && before.orientation.abs_diff_eq(after.orientation, 1e-7)
    {
        return None;
    }
    let probes = if mover.pair_probes.is_empty() {
        &mover.probes
    } else {
        &mover.pair_probes
    };
    let [offset, half] = shape.solid_box.map(|v| v.as_dvec3());
    let min = origin + offset - half - DVec3::splat(0.001);
    let max = origin + offset + half + DVec3::splat(0.001);
    // A small rotating target can require many angular substeps, even
    // when most probes on a long moving piece cannot possibly touch it.
    // For each endpoint, bound the world displacement relative to the
    // target center by translation plus the mover tip's rotational travel.
    // Holding that initial relative vector fixed, the chord between its
    // two target-frame rotations retains at least cos(pi / (2 * N)) of
    // its length. The additional endpoint errors interpolate convexly.
    // Keep original probe order so simultaneous contacts never change.
    let mut nearby = Vec::new();
    let probes = if segments > 1 && probes.len() >= 32 && shape.radius < mover.radius {
        let relative = mover_from.center - shape_from.center;
        let translation = (mover_to.center - shape_to.center - relative).length();
        let cosine = mover_from.orientation.dot(mover_to.orientation).abs().min(1.) as f64;
        let motion = translation + 2. * f64::from(mover.radius) * (1. - cosine*cosine).sqrt();
        // Include the padded DDA box and a scale-dependent margin for f32
        // quaternion normalization, conversion, and small-angle slerp.
        let radius = (offset.abs() + half + DVec3::splat(0.001)).length();
        let limit = (radius + motion + 0.002 * (1. + f64::from(reach)))
            / (std::f64::consts::FRAC_PI_2 / segments as f64).cos();
        nearby.extend(probes.iter().copied().filter(|&p| {
            (relative + (mover_from.orientation * p).as_dvec3()).length_squared() <= limit * limit
        }));
        if nearby.is_empty() {
            return None;
        }
        &nearby
    } else {
        probes
    };
    let mut start = before;
    let mut contact = None;
    let mut point = DVec3::ZERO;
    let mut samples = 0;
    for i in 0..segments {
        let t = (i + 1) as f32 / segments as f32;
        let end = if i + 1 == segments {
            after
        } else {
            local(
                rigid_rotation::interpolate(mover_from, mover_to, t),
                rigid_rotation::interpolate(shape_from, shape_to, t),
            )
        };
        // Simultaneous corners make one face impulse at their centroid.
        for &p in probes {
            let from = start.center + (start.orientation * p).as_dvec3();
            let to = end.center + (end.orientation * p).as_dvec3();
            if !meets_box(from, to, min, max) {
                continue;
            }
            // An already interlocked corner is not an entering impact.
            // Reversing the delta as its normal would arrest *separation*
            // at t=0, repeatedly rewinding a whole crown onto its splinters.
            let Some(hit) = relative_segment(shape, from, to, p, i == 0) else {
                continue;
            };
            if contact.is_none_or(|old: Contact| hit.fraction < old.fraction - 1e-6) {
                contact = Some(hit);
                samples = 1;
                point = hit.point;
            } else if contact.is_some_and(|old| {
                (old.fraction - hit.fraction).abs() < 1e-6 && old.normal.dot(hit.normal) > 0.99
            }) {
                samples += 1;
                point += hit.point;
            }
        }
        if let Some(hit) = &mut contact {
            hit.fraction = (i as f64 + hit.fraction) / segments as f64;
            break;
        }
        start = end;
    }
    let contact = contact?;
    let point = point / samples as f64;
    let rotation = shape_from
        .orientation
        .slerp(shape_to.orientation, contact.fraction as f32);
    Some(Hit {
        samples,
        cells: [mover.impact_cell(contact.local), contact.hit.cell],
        fraction: contact.fraction,
        point: previous.center.lerp(shape.center, contact.fraction)
            + (rotation * (point - origin).as_vec3()).as_dvec3(),
        normal: rotation * contact.normal,
    })
}

fn contact(a: &FallingBody, pa: State, b: &FallingBody, pb: State) -> Option<Hit> {
    let first = sweep(a, pa, b, pb);
    let second = sweep(b, pb, a, pa).map(|mut h| {
        h.normal = -h.normal;
        h.cells.swap(0, 1);
        h
    });
    match (first, second) {
        (Some(a), Some(b)) => {
            if b.fraction < a.fraction - 1e-6
                || ((b.fraction - a.fraction).abs() < 1e-6 && b.samples > a.samples)
            {
                Some(b)
            } else {
                Some(a)
            }
        }
        (a, b) => a.or(b),
    }
}

fn impact(a: &mut FallingBody, pa: State, b: &mut FallingBody, pb: State, hit: Hit) -> Option<impact::CollisionWork> {
    let normal = hit.normal;
    let at = |p: State, body: &FallingBody| {
        if body.resting {
            body.center
        } else {
            p.center.lerp(body.center, hit.fraction)
        }
    };
    let ca = at(pa, a);
    let cb = at(pb, b);
    if crate::physics::enabled() && !a.resting && !b.resting {
        return shared::moving_pair(a, pa.pose(), ca, b, pb.pose(), cb,
            hit.fraction as f32, hit.point, normal, hit.cells);
    }
    let ra = (hit.point - ca).as_vec3();
    let rb = (hit.point - cb).as_vec3();
    let arm_a = ra.cross(normal);
    let arm_b = rb.cross(normal);
    let qa = pa.rotation.slerp(a.rotation, hit.fraction as f32);
    let qb = pb.rotation.slerp(b.rotation, hit.fraction as f32);
    let dwa = a.inertia.inverse_world(qa, arm_a);
    let dwb = b.inertia.inverse_world(qb, arm_b);
    let inverse = |body: &FallingBody| if body.resting { 0. } else { body.mass.recip() };
    let ia = inverse(a);
    let ib = inverse(b);
    let wa = a.spin_at(a.rotation, qa);
    let wb = b.spin_at(b.rotation, qb);
    let va = a.velocity + wa.cross(ra);
    let vb = b.velocity + wb.cross(rb);
    let closing = (va - vb).dot(normal);
    if closing >= 0. || ia + ib == 0. {
        return None;
    }
    let impulse = -closing / (ia * (1. + arm_a.dot(dwa)) + ib * (1. + arm_b.dot(dwb)));
    let skin = 0.0005 / (ia + ib);
    for (body, q, center, im, spin, dw, sign) in [(&mut *a, qa, ca, ia, wa, dwa, 1.), (&mut *b, qb, cb, ib, wb, dwb, -1.)] {
        if im == 0. {
            continue;
        }
        body.center = center + (normal * (sign * im * skin)).as_dvec3();
        body.rotation = q;
        body.velocity += normal * (sign * impulse * im);
        body.angular = spin + dw * (sign * impulse * im);
        body.anchors.clear();
    }
    if !impact::CollisionWork::active(-closing, impulse) {
        return None;
    }
    Some(impact::CollisionWork::new(
        impact::BodySite::at(a, hit.cells[0], hit.point),
        impact::Surface::Body(impact::BodySite::at(b, hit.cells[1], hit.point)),
        normal * impulse, -closing, a.radius.max(b.radius) * 2.,
    ))
}

#[derive(Clone, Copy)]
pub(super) struct Event {
    a: Travel,
    b: Travel,
    after_a: State,
    after_b: State,
    hit: Hit,
}

fn detect(
    bodies: &[FallingBody],
    active: &[Travel],
    indices: std::ops::Range<usize>,
    events: &mut Vec<Event>,
) {
    for n in indices {
        let a = active[n];
        for &b in &active[n + 1..] {
            if b.min.x > a.max.x {
                break;
            }
            if a.min.y > b.max.y || b.min.y > a.max.y || a.min.z > b.max.z || b.min.z > a.max.z {
                continue;
            }
            let (i, j) = if bodies[a.index].id <= bodies[b.index].id {
                (a, b)
            } else {
                (b, a)
            };
            let (left, right) = (&bodies[i.index], &bodies[j.index]);
            if left.resting && right.resting {
                continue;
            }
            if let Some(hit) = contact(left, i.before, right, j.before) {
                events.push(Event {
                    a: i,
                    b: j,
                    after_a: State::from_body(left),
                    after_b: State::from_body(right),
                    hit,
                });
            }
        }
    }
}

pub(super) fn collide(
    bodies: &mut [FallingBody],
    active: &mut [Travel],
    events: &mut Vec<Event>,
    impacts: &mut Vec<impact::CollisionWork>,
    batch: &mut Batch,
) {
    if active.len() < 2 {
        return;
    }
    active.sort_unstable_by(|a, b| {
        a.min
            .x
            .total_cmp(&b.min.x)
            .then_with(|| bodies[a.index].id.cmp(&bodies[b.index].id))
    });
    events.clear();
    // Detection reads a single immutable post-integration snapshot.
    // Resolve only after sorting by TOI and stable body IDs, independent
    // of worker completion order. Small scenes stay entirely inline.
    if active.len() < 96 {
        detect(bodies, active, 0..active.len(), events);
    } else {
        let bodies = &*bodies;
        let active = &*active;
        let next = std::sync::atomic::AtomicUsize::new(0);
        let collect = || {
            let mut hits = Vec::new();
            loop {
                let i = next.fetch_add(2, std::sync::atomic::Ordering::Relaxed);
                if i >= active.len() {
                    break;
                }
                detect(bodies, active, i..(i + 2).min(active.len()), &mut hits);
            }
            hits
        };
        std::thread::scope(|scope| {
            let mut workers = Vec::new();
            for _ in 0..3 {
                if let Ok(job) = std::thread::Builder::new().spawn_scoped(scope, collect) {
                    workers.push(job);
                }
            }
            events.extend(collect());
            for job in workers {
                events.extend(job.join().expect("rigid contact detection"));
            }
        });
    }
    events.sort_unstable_by(|a, b| {
        a.hit.fraction.total_cmp(&b.hit.fraction).then_with(|| {
            (bodies[a.a.index].id, bodies[a.b.index].id)
                .cmp(&(bodies[b.a.index].id, bodies[b.b.index].id))
        })
    });
    let mut pending = events.as_slice();
    while let Some(first) = pending.first() {
        // Compare each event with the first, not the previous, so a series
        // of nearly equal times cannot accumulate into one long interval.
        let end = first.hit.fraction + 1e-6;
        let count = pending.iter().take_while(|next| next.hit.fraction <= end).count().max(1);
        let (group, tail) = pending.split_at(count);
        pending = tail;
        if count > 1 && crate::physics::enabled() {
            batch.resolve(bodies, group, impacts);
        } else {
            for e in group {
                resolve_pair(bodies, e, impacts);
            }
        }
    }
}

fn resolve_pair(bodies:&mut [FallingBody], e:&Event, impacts:&mut Vec<impact::CollisionWork>) {
    let (a, b) = if e.a.index < e.b.index {
        let (l, r) = bodies.split_at_mut(e.b.index);
        (&mut l[e.a.index], &mut r[0])
    } else {
        let (l, r) = bodies.split_at_mut(e.a.index);
        (&mut r[0], &mut l[e.b.index])
    };
    // An earlier collision may have shortened either trajectory. Recheck
    // that pair's native surfaces before using its original time of impact.
    let hit = if State::from_body(a) == e.after_a && State::from_body(b) == e.after_b {
        Some(e.hit)
    } else {
        contact(a, e.a.before, b, e.b.before)
    };
    if let Some(h) = hit {
        if let Some(work) = impact(a, e.a.before, b, e.b.before, h) {
            impacts.push(work);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn block(c: Cell, material: Material) -> FallingBody {
        FallingBody::new(
            DetachedVoxelBody {
                pivot: c,
                module: None,
                voxels: vec![PlantVoxel {
                    cell: c,
                    material,
                    color: material.color(),
                }],
            },
            Vec3::ZERO,
            7,
        )
    }

    #[test]
    fn repeated_rewind_does_not_bank_gravity_from_a_cancelled_fall() {
        let mut body = block(Cell::default(), Material::Wood);
        body.velocity = Vec3::new(1., -12., 2.);
        for _ in 0..900 {
            let (_, predicted) = body.predict_for(STEP);
            body.velocity = body.velocity_at_drop(body.center.y - predicted.y, STEP);
        }
        assert!((body.velocity - Vec3::new(1., -12., 2.)).length() < 1e-4);
    }

    #[test]
    fn separating_corner_can_exit_but_entry_still_collides() {
        if !crate::physics::enabled() { return; }
        let c = Cell::default();
        let shape = block(c, Material::Wood);
        let start = DVec3::from_array(c.center_m()) + DVec3::X * 0.029;
        let dx = DVec3::X * 0.01;
        assert!(relative_segment(&shape, start, start + dx, Vec3::ZERO, true).is_none());
        let hit = relative_segment(&shape, start, start - dx, Vec3::ZERO, true).unwrap();
        assert_eq!(hit.normal, Vec3::X);
        let next = start + 2. * dx;
        assert!(relative_segment(&shape, next, start, Vec3::ZERO, true).unwrap().fraction > 0.);
    }

    #[test]
    fn airborne_stone_and_wreckage_share_air() {
        if !crate::physics::enabled() { return; }
        let world = World::new(7);
        let mut stones = [block(Cell{x: 7, y: 9200, z: 0}, Material::Stone)];
        let b = &stones[0];
        let p = State::from_body(b).pose();
        let mut fragment = destruction::Fragment::voxel(
            p, b.velocity, b.angular, voxel_size() as f32, b.mass, [1.; 3],
        );
        let air = crate::aircraft::Air { frame: None, fraction: 0., fallback: Vec3::X * 17. };
        let mut contacts = contacts::SettledBodies::default();
        contacts.advance_in_air(&mut stones, &world, STEP, None, None, Some(air));
        fragment.advance_sampled(
            &world, STEP, &|_|Vec3::ZERO, Some(air), None,
            &mut destruction::Clearance::default(), |_|None,
        );
        let v = stones[0].velocity.x;
        assert!(v>0. && (fragment.velocity.x-v).abs()<1e-6, "{v} vs {}", fragment.velocity.x);
    }

    #[test]
    fn simultaneous_native_squeeze_has_no_preferred_side() {
        if !crate::physics::enabled() {return}
        let trial = |reverse:bool|{
            let mut bodies = [-3,0,3].map(|x|block(Cell{x,y:900,z:0},Material::Stone));
            bodies[0].velocity.x=24.;
            bodies[2].velocity.x=-24.;
            if reverse{bodies.reverse()}
            let mut scene = contacts::SettledBodies::default();
            scene.advance(&mut bodies,&World::new(7),STEP);
            if reverse{bodies.reverse()}
            assert_eq!(scene.impacts.len(),2);
            assert!(bodies.iter().all(|b|b.velocity.x.abs()<0.0001),"{:?}",bodies.each_ref().map(|b|b.velocity));
            bodies.map(|b|(b.center,b.velocity))
        };
        assert_eq!(trial(true),trial(false));
    }

    #[test]
    fn an_offset_native_impact_applies_torque_about_two_axes() {
        let grid = Cell {
            x: 0,
            y: 1000,
            z: 0,
        };
        let mut projectile = block(grid, Material::Stone);
        let center = Cell { x: 6, ..grid };
        let target = FallingBody::new(
            DetachedVoxelBody {
                pivot: center,
                module: None,
                voxels: (-1..=1)
                    .flat_map(|x| (-1..=1).flat_map(move |y| (-1..=1).map(move |z| (x, y, z))))
                    .map(|(x, y, z)| PlantVoxel {
                        cell: Cell {
                            x: center.x + x,
                            y: center.y + y,
                            z: center.z + z,
                        },
                        material: Material::Wood,
                        color: Material::Wood.color(),
                    })
                    .collect(),
            },
            Vec3::ZERO,
            7,
        );
        projectile.center += DVec3::new(0., voxel_size() * 0.77, voxel_size() * 0.65);
        projectile.velocity = Vec3::X * 38.;
        let mut bodies = [projectile, target];
        let initial = bodies[0].mass * bodies[0].velocity.x;
        let mut scene = contacts::SettledBodies::default();
        scene.advance(&mut bodies, &World::new(7), STEP);
        let w = bodies[1].angular;
        assert!(w.y > 1. && w.z < -1., "off-center face impact spin {w:?}");
        assert!(
            (bodies[0].mass * bodies[0].velocity.x + bodies[1].mass * bodies[1].velocity.x
                - initial)
                .abs()
                < 1e-3
        );
    }

    #[test]
    fn fast_opposing_bodies_exchange_momentum_in_either_storage_order() {
        let world = World::new(7);
        let pivot = Cell {
            x: -81,
            y: 553,
            z: 28,
        };
        let trial = |reverse| {
            let mut a = block(pivot, Material::Stone);
            let mut b = block(
                Cell {
                    x: pivot.x + 8,
                    ..pivot
                },
                Material::Wood,
            );
            a.velocity.x = 50.;
            b.velocity.x = -30.;
            let mass = a.mass + b.mass;
            let momentum = a.mass * a.velocity.x + b.mass * b.velocity.x;
            let mut bodies = vec![a, b];
            if reverse {
                bodies.reverse();
            }
            let mut scene = SettledBodies::default();
            scene.advance(&mut bodies, &world, STEP);
            if reverse {
                bodies.reverse();
            }
            let a = &bodies[0];
            let b = &bodies[1];
            assert!(
                a.center.x + 0.9 * voxel_size() < b.center.x,
                "must detect crossing within tick"
            );
            assert!((a.velocity.x * a.mass + b.velocity.x * b.mass - momentum).abs() < 1e-4 * mass);
            assert!(a.velocity.x < 49. && b.velocity.x > -29.);
            [
                a.center.x,
                b.center.x,
                f64::from(a.velocity.x),
                f64::from(b.velocity.x),
            ]
        };
        assert_eq!(trial(false), trial(true));
    }

    #[test]
    fn a_fast_part_reaches_the_nearest_shield_first() {
        let w = World::new(7);
        let pivot = Cell {
            x: -85,
            y: 530,
            z: 46,
        };
        let mut mover = block(pivot, Material::Stone);
        mover.velocity.x = 160.;
        let nearest = block(
            Cell {
                x: pivot.x + 7,
                ..pivot
            },
            Material::Stone,
        );
        let furthest = block(
            Cell {
                x: pivot.x + 14,
                ..pivot
            },
            Material::Stone,
        );
        let mut bodies = vec![furthest, nearest, mover];
        let mut scene = SettledBodies::default();
        scene.advance(&mut bodies, &w, STEP);
        assert!(bodies[2].center.x < bodies[1].center.x - 0.9 * voxel_size());
        assert!(bodies[1].velocity.x > 10.);
        assert_eq!(bodies[0].velocity.x, 0.);
    }
    #[test]
    fn two_airborne_blocks_collide_before_the_lower_block_lands() {
        let mut world = World::new(7);
        let pivot = Cell {
            x: -81,
            y: 553,
            z: 28,
        };
        for x in -10..=10 {
            for z in -2..=2 {
                world.set(
                    Cell {
                        x: pivot.x + x,
                        y: pivot.y - 8,
                        z: pivot.z + z,
                    },
                    Material::Stone,
                );
            }
        }
        let mut top = block(
            Cell {
                y: pivot.y + 3,
                ..pivot
            },
            Material::Soil,
        );
        top.velocity.y = -8.;
        let bottom = block(pivot, Material::Stone);
        let mut bodies = vec![top, bottom];
        let mut scene = SettledBodies::default();
        for _ in 0..3 {
            scene.advance(&mut bodies, &world, STEP);
        }
        assert!(bodies[1].velocity.y < -1. && !bodies[1].resting);
        for _ in 0..550 {
            scene.advance(&mut bodies, &world, STEP);
        }
        assert!(bodies.iter().all(|b| b.resting));
        assert!(
            (bodies[0].center.y - bodies[1].center.y - voxel_size()).abs() < 0.004,
            "two-level stack {:?}",
            bodies
                .iter()
                .map(|b| (b.center, b.tilt()))
                .collect::<Vec<_>>()
        );
    }
}

#[cfg(test)]
#[path = "contact_scale.rs"]
mod scale;
