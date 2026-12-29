//! Relative-motion sweeps between airborne native bodies. Sweep-and-prune uses
//! a conservative interval over each body's entire motion within the fixed tick.
use super::*;
#[path="moving_islands.rs"]
mod islands;
pub(super) use islands::Batch;
#[path="moving_carry.rs"]
mod crowded;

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
#[cfg_attr(test, derive(Debug, PartialEq))]
struct Hit {
    samples: usize,
    penetration: f64,
    cells: [Cell; 2],
    fraction: f64,
    point: DVec3,
    normal: Vec3,
}

// Clip against the target's own grid-aligned bounds before asking the
// native DDA. This rejects probes on distant limbs of interleaved bodies.
use crate::physics::meets_box;

// A probe can be inside another body's cells at the start of a sweep
// (a second cut, a body settling, or roundoff at a shared face). Use the
// nearest *exposed* face, never a seam between two cells of one solid.
// Search one shell at a time. Even a badly interlocked pair has bounded
// lookup cost and falls back to a conservative stop if no face is near.
fn exit_face(
    mut sample: impl FnMut(Cell) -> Option<Material>,
    cell: Cell,
    point: DVec3,
) -> Option<(usize, i64, i64)> {
    let offset = point - DVec3::from_array(cell.center_m());
    for depth in 1..=4 {
        let mut best = None;
        let mut nearest = f64::INFINITY;
        for axis in 0..3 {
            for sign in [-1, 1] {
                let distance = -offset[axis] * sign as f64;
                if distance < nearest && sample(shift(cell, axis, sign * depth)).is_none() {
                    nearest = distance;
                    best = Some((axis, sign, depth));
                }
            }
        }
        if best.is_some() {
            return best;
        }
    }
    None
}

fn shift(mut c: Cell, axis: usize, amount: i64) -> Cell {
    match axis {
        0 => c.x += amount,
        1 => c.y += amount,
        _ => c.z += amount,
    }
    c
}

fn relative_segment(shape: &FallingBody, from: DVec3, to: DVec3, p: Vec3) -> Option<Contact> {
    sampled_segment::<false>(|c| shape.local_material(c), from, to, p)
}

fn sampled_segment<const TERRAIN: bool>(
    mut sample: impl FnMut(Cell) -> Option<Material>,
    from: DVec3,
    to: DVec3,
    p: Vec3,
) -> Option<Contact> {
    let hit = destruction::sweep_segment(from, to, 0, p, &mut sample)?;
    if hit.hit.normal != [0; 3] || !crate::physics::enabled() {
        return Some(hit);
    }
    let start = hit.hit.cell;
    let Some((axis, sign, depth)) = exit_face(&mut sample, start, from) else {
        return Some(hit);
    };
    let outward = (to[axis] - from[axis]) * sign as f64;
    if TERRAIN {
        // Only a shallow opening contact can result from one pair projection.
        // Preserve the terrain landing manifold on inward motion. Choosing
        // the nearest side of each stair can alternate opposing normals and
        // pin a falling trunk above the ground.
        let distance = (depth as f64 - 0.5) * voxel_size()
            - (from[axis] - start.center_m()[axis]) * sign as f64;
        if outward <= 0. || distance > voxel_size() / 16. + 1e-6 {
            return Some(hit);
        }
    }
    if outward < 0. {
        let mut normal = Vec3::ZERO;
        normal[axis] = sign as f32;
        return Some(Contact { normal, ..hit });
    }
    // Follow the same surface across seams only while tangential or
    // separating. A step above the supporting face or the first solid
    // after an air gap must still stop motion at its exact entry time.
    let mut separated = false;
    let outside = shift(start, axis, sign * depth);
    destruction::sweep_segment(from, to, 0, p, |c| {
        let material = sample(c);
        if material.is_none() {
            separated = true;
        }
        if separated {
            return material;
        }
        let mut surface = c;
        match axis {
            0 => surface.x = outside.x,
            1 => surface.y = outside.y,
            _ => surface.z = outside.z,
        }
        sample(surface).and(material)
    })
}

// Use the same overlap policy when the target has gone to sleep. Keep
// the native arc segments and deterministic first-probe tie breaking.
pub(super) fn support_sweep(
    shape: &FallingBody,
    before: Pose,
    after: Pose,
    segments: usize,
    probes: impl Iterator<Item = (usize, Vec3)> + Clone,
) -> Option<Contact> {
    let bounds = moving_bounds::Region::whole(shape);
    sweep_probes(before, after, segments, probes, |from, to, p| {
        if !meets_box(from, to, bounds.lo, bounds.hi) {
            return None;
        }
        relative_segment(shape, from, to, p)
    })
}

// Depenetrating one pair can push a corner slightly into the terrain.
// Apply the same opening-face test there, too, or a retreating corner
// becomes a new obstacle with its normal opposite the attempted motion.
pub(in crate::falling_body) fn sampled_sweep<const TERRAIN: bool>(
    before: Pose,
    after: Pose,
    segments: usize,
    probes: impl Iterator<Item = (usize, Vec3)> + Clone,
    ceiling: f64,
    mut sample: impl FnMut(Cell) -> Option<Material>,
) -> Option<Contact> {
    sweep_probes(before, after, segments, probes, |from, to, p| {
        // These are the actual endpoints of each interpolated chord.
        // A full arc can dip lower than the initial and final pose.
        if TERRAIN && from.y > ceiling && to.y > ceiling {
            return None;
        }
        sampled_segment::<TERRAIN>(&mut sample, from, to, p)
    })
}

fn sweep_probes(
    before: Pose,
    after: Pose,
    segments: usize,
    probes: impl Iterator<Item = (usize, Vec3)> + Clone,
    mut segment: impl FnMut(DVec3, DVec3, Vec3) -> Option<Contact>,
) -> Option<Contact> {
    let mut a = before;
    for i in 0..segments {
        let b = rigid_rotation::interpolate(before, after, (i + 1) as f32 / segments as f32);
        let mut first = None;
        for (node, local) in probes.clone() {
            let from = a.center + (a.orientation * local).as_dvec3();
            let to = b.center + (b.orientation * local).as_dvec3();
            if let Some(mut hit) = segment(from, to, local) {
                if first.is_none_or(|prior: Contact| hit.fraction < prior.fraction) {
                    hit.node = node;
                    first = Some(hit);
                    if hit.fraction == 0. {
                        break;
                    }
                }
            }
        }
        if let Some(mut hit) = first {
            hit.fraction = (i as f64 + hit.fraction) / segments as f64;
            return Some(hit);
        }
        a = b;
    }
    None
}

fn sweep(mover: &FallingBody, from: State, shape: &FallingBody, previous: State) -> Option<Hit> {
    sweep_to(mover, from, State::from_body(mover), shape, previous, State::from_body(shape))
}

fn sweep_to(
    mover: &FallingBody, from: State, to: State,
    shape: &FallingBody, previous: State, target: State,
) -> Option<Hit> {
    sweep_chords::<true>(mover, from, to, shape, previous, target)
}

fn sweep_chords<const CULL: bool>(
    mover: &FallingBody, from: State, to: State,
    shape: &FallingBody, previous: State, target: State,
) -> Option<Hit> {
    let origin = shape.center_local.as_dvec3() + DVec3::splat(voxel_size() / 2.);
    let local = |p: Pose, s: Pose| {
        let inverse = s.orientation.conjugate();
        Pose {
            center: origin + (inverse * (p.center - s.center).as_vec3()).as_dvec3(),
            orientation: inverse * p.orientation,
        }
    };
    let shape_from = previous.pose();
    let shape_to = target.pose();
    let mover_from = from.pose();
    let mover_to = to.pose();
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
    let bounds = moving_bounds::Region::whole(shape);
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
        let [offset, half] = shape.solid_box.map(|v| v.as_dvec3());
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
        let clip = if CULL && probes.len() >= 32 {
            moving_bounds::Clip::new(shape, bounds, start, end)
        } else {
            None
        };
        // Simultaneous corners make one face impulse at their centroid.
        for &p in probes {
            if clip.as_ref().is_some_and(|clip| !clip.contains(p)) {
                continue;
            }
            let from = start.center + (start.orientation * p).as_dvec3();
            let to = end.center + (end.orientation * p).as_dvec3();
            if !meets_box(from, to, bounds.lo, bounds.hi) {
                continue;
            }
            // An already interlocked corner is not an entering impact.
            // Reversing the delta as its normal would arrest *separation*
            // at t=0, repeatedly rewinding a whole crown onto its splinters.
            let Some(hit) = relative_segment(shape, from, to, p) else {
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
    // Only a probe already inside at the beginning has penetration.
    // Measure to a real exterior plane, not the internal cell boundary.
    let penetration = if contact.fraction == 0. && contact.hit.normal == [0; 3] {
        let cell = contact.hit.cell;
        exit_face(|c| shape.local_material(c), cell, contact.point).map_or(
            0.,
            |(axis, sign, depth)| {
                let offset = contact.point[axis] - cell.center_m()[axis];
                ((depth as f64 - 0.5) * voxel_size() - offset * sign as f64).max(0.)
            },
        )
    } else {
        0.
    };
    Some(Hit {
        samples,
        penetration,
        cells: [mover.impact_cell(contact.local), contact.hit.cell],
        fraction: contact.fraction,
        point: previous.center.lerp(shape_to.center, contact.fraction)
            + (rotation * (point - origin).as_vec3()).as_dvec3(),
        normal: rotation * contact.normal,
    })
}

// The trunk's trajectory has already been published. Resolve only the chip,
// against the earliest entering face along both relative paths. The impulse
// uses the prescribed velocity of that face and a fixed inverse mass.
pub(super) fn chip_sweep<'a>(
    chip: &mut FallingBody,
    before: State,
    targets: impl Iterator<Item = (&'a FallingBody, State)>,
) {
    use crate::physics::contact::Site;
    let Some((target, from, hit)) = targets
        .filter_map(|(b, from)| sweep(chip, before, b, from).map(|hit| (b, from, hit)))
        .min_by(|(a, _, left), (b, _, right)| {
            left.fraction
                .total_cmp(&right.fraction)
                .then_with(|| a.id.cmp(&b.id))
        })
    else {
        return;
    };
    let t = hit.fraction;
    let point = hit.point;
    let pose = rigid_rotation::interpolate(before.pose(), State::from_body(chip).pose(), t as f32);
    let support =
        rigid_rotation::interpolate(from.pose(), State::from_body(target).pose(), t as f32);
    let local = support.orientation.conjugate() * (point - support.center).as_vec3();
    let carried = target.center + (target.rotation * local).as_dvec3() - point;
    let mut motion = shared::Motion::of(chip);
    motion.angular = chip.spin_at(chip.rotation, pose.orientation);
    let site = motion.site(chip, pose, point);
    let fixed = Site {
        velocity: shared::Motion::of(target)
            .site(target, support, point)
            .velocity,
        ..Site::FIXED
    };
    let result = shared::exchange(site, fixed, hit.normal);
    // A support that stopped during this batch has zero final velocity.
    // Its last sweep can still displace a chip. Preserve that displacement
    // without inferring a launch velocity from an asynchronous snapshot.
    let swept_to_rest = target.resting && carried.dot(hit.normal.as_dvec3()) > 0.;
    if result.impulse != DVec3::ZERO || swept_to_rest {
        chip.rotation = pose.orientation;
        chip.center = pose.center + carried + hit.normal.as_dvec3() * 0.0005;
        motion.receive(site, result.impulse).apply(chip);
    }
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

// A zero-time contact can rewind both bodies to an already overlapping
// pose indefinitely, even after their relative closing speed is gone.
// Resolve position separately from restitution and fracture work. Inverse
// mass weighting leaves the centre of mass (and thus potential energy)
// unchanged. Bound this correction to 1/16 of a native cell.
fn overlap_gap(hit: Hit) -> f64 {
    (hit.penetration + voxel_size() * 0.002).min(voxel_size() / 16.)
}

fn overlap_shift(a: &FallingBody, b: &FallingBody, hit: Hit) -> [DVec3; 2] {
    let n = hit.normal.as_dvec3().normalize_or_zero();
    let length = overlap_gap(hit);
    let ma = f64::from(a.mass);
    let mb = f64::from(b.mass);
    let delta = n * (length / (ma + mb));
    [delta * mb, -delta * ma]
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
        let predicted = (State::from_body(a), State::from_body(b));
        let work = shared::moving_pair(
            a,
            pa.pose(),
            ca,
            b,
            pb.pose(),
            cb,
            hit.fraction as f32,
            hit.point,
            normal,
            hit.cells,
        );
        if hit.penetration > 0. && (State::from_body(a), State::from_body(b)) != predicted {
            let [da, db] = overlap_shift(a, b, hit);
            a.center += da;
            b.center += db;
        }
        return work;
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

/// Opt-in diagnostics distinguish a sleeping support from a repeatedly
/// rewound moving pair. Count only events that actually shortened a path.
#[derive(Default)]
pub(super) struct Trace {
    steps: usize,
    interrupted: HashMap<u64, (usize, usize, u64, f64, f32)>,
}

impl Trace {
    pub(super) fn record(&mut self, bodies: &[FallingBody], events: &[Event]) {
        static ENABLED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        if !*ENABLED.get_or_init(|| std::env::var("FRONTIER_CONTACT_TRACE").is_ok_and(|v| v == "1"))
        {
            return;
        }
        for e in events {
            for (a, after, b) in [(e.a, e.after_a, e.b), (e.b, e.after_b, e.a)] {
                let body = &bodies[a.index];
                if body.grids.cells.len() <= 20_000 || State::from_body(body) == after {
                    continue;
                }
                let record = self.interrupted.entry(body.id).or_default();
                record.0 += 1;
                record.1 += usize::from(e.hit.fraction < 0.05);
                record.2 = bodies[b.index].id;
                record.3 = e.hit.fraction;
                record.4 = e.hit.normal.y;
            }
        }
        self.steps += 1;
        if self.steps >= 30 {
            for b in bodies.iter().filter(|b| b.grids.cells.len() > 20_000) {
                let (hits, early, other, fraction, ny) =
                    self.interrupted.get(&b.id).copied().unwrap_or_default();
                let degrees = (b.rotation * Vec3::Y).y.clamp(-1., 1.).acos().to_degrees();
                eprintln!("contact_trace id={} tilt={degrees:.1} sleeping={} anchors={} y={:.3} vy={:.3} spin={:.3} hits={hits} early={early} other={other} toi={fraction:.3} ny={ny:.2}",
                    b.id, b.resting, b.anchors.len(), b.center.y, b.velocity.y, b.angular.length());
            }
            self.steps = 0;
            self.interrupted.clear();
        }
    }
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
    events.clear();
    if active.len() < 2 {
        return;
    }
    active.sort_unstable_by(|a, b| {
        a.min
            .x
            .total_cmp(&b.min.x)
            .then_with(|| bodies[a.index].id.cmp(&bodies[b.index].id))
    });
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
                if let Some(event) = resolve_pair(bodies, e, impacts) {
                    batch.record(event);
                }
            }
        }
    }
    // Later predictions can disappear when an earlier contact shortens
    // a path. Only applied contacts constrain residual motion or count
    // towards the contact trace.
    batch.publish(events);
}

// A blocking ground contact can still admit rotation. Over the unspent
// interval only, project a compact group onto common motion about the
// support. This keeps relative poses fixed. No permanent joint, second
// gravity kick or fracture impulse is introduced by the continuation.
fn pivot_island<I: Iterator<Item = (usize, Option<State>)>>(
    bodies: &mut [FallingBody],
    nearby: impl Fn(DVec3, DVec3) -> I,
    members: &[usize],
    begin: f64,
    pivot: DVec3,
    world: &World,
    cells: &mut destruction::CollisionCells,
) -> bool {
    use crate::physics::parallel_axis;
    let mut tensor = glam::DMat3::ZERO;
    let mut angular = DVec3::ZERO;
    let mut linear = DVec3::ZERO;
    let mut energy = 0.;
    let mut reach = 0f64;
    let mut max_spin = 0f64;
    for &i in members {
        let b = &bodies[i];
        let m = f64::from(b.mass);
        let r = b.center - pivot;
        let v = b.velocity.as_dvec3();
        let w = b.angular.as_dvec3();
        let inertia = b.inertia.world(b.rotation);
        tensor += (inertia + parallel_axis(r)) * m;
        angular += (inertia * w + r.cross(v)) * m;
        linear += v * m;
        energy += (v.length_squared() + w.dot(inertia * w)) * m;
        reach = reach.max(r.length() + f64::from(b.radius));
        max_spin = max_spin.max(w.length());
    }
    let spin = tensor.inverse() * angular;
    let speed = spin.length();
    if !speed.is_finite() || speed <= 1e-6 || max_spin <= 1e-6 {
        return false;
    }
    // Never move a tip more than half a cell or rotate faster than the
    // incoming fastest member. Limit chord deviation on long pivot arms.
    let angle = ((1. - begin) * f64::from(STEP) * speed.min(max_spin))
        .min(0.5 * voxel_size() / reach)
        .min(0.025);
    let turn = glam::DQuat::from_scaled_axis(spin * (angle / speed));
    let mut next = Vec::with_capacity(members.len());
    let mut final_tensor = glam::DMat3::ZERO;
    let mut arm_sum = DVec3::ZERO;
    let mut rise = 0.;
    for &i in members {
        let b = &bodies[i];
        let start = State::from_body(b);
        let arm = turn * (start.center - pivot);
        let end = State {
            center: pivot + arm,
            rotation: (turn.as_quat() * start.rotation).normalize(),
        };
        let m = f64::from(b.mass);
        final_tensor += (b.inertia.world(end.rotation) + parallel_axis(arm)) * m;
        arm_sum += arm * m;
        rise += (end.center.y - start.center.y) * m;
        next.push(end);
    }
    // Preserve angular momentum about the support. A unilateral floor
    // cannot pull down or supply an arbitrary horizontal impulse.
    let omega = final_tensor.inverse() * angular;
    let reaction = omega.cross(arm_sum) - linear;
    if rise > 0. || !omega.is_finite() || omega.dot(angular) > energy * (1. + 1e-9)
        || reaction.y < 0. || reaction.x.hypot(reaction.z) > 0.65 * reaction.y
    {
        return false;
    }
    for (&i, &end) in members.iter().zip(&next) {
        let b = &bodies[i];
        let start = State::from_body(b);
        let probes = b.probes.iter().copied().enumerate().filter(|&(n, _)| !b.overlapping[n]);
        let (lo, hi) = b.swept_bounds(start.pose(), end.pose());
        let ceiling = b.terrain_ceiling(world, (lo, hi));
        if lo.y <= ceiling && sampled_sweep::<true>(start.pose(), end.pose(), 1, probes, ceiling, |cell| {
            cells.blocking_with(cell, |c| world.blocking_material(c))
        }).is_some() {
            return false;
        }
        for (j, before) in nearby(lo, hi) {
            let other = &bodies[j];
            let latest = State::from_body(other);
            let before = before.unwrap_or(latest);
            let pose = rigid_rotation::interpolate(before.pose(), latest.pose(), begin as f32);
            let prior = State { center: pose.center, rotation: pose.orientation };
            let (a, z) = other.swept_bounds(prior.pose(), latest.pose());
            if lo.cmpgt(z).any() || hi.cmplt(a).any() { continue; }
            if sweep_to(b, start, end, other, prior, latest).is_some()
                || sweep_to(other, prior, latest, b, start, end).is_some()
            {
                return false;
            }
        }
    }
    for (&i, end) in members.iter().zip(next) {
        let b = &mut bodies[i];
        b.center = end.center;
        b.rotation = end.rotation;
        b.angular = omega.as_vec3();
        b.velocity = omega.cross(end.center - pivot).as_vec3();
    }
    true
}

const MAX_CARRY_EVENTS: usize = 128;
const EARLY_CONTACT: f64 = 0.25;
const MAX_MEMBERS: usize = 8;

// An early collision constrains relative motion only. Rewinding both
// endpoints on every step can suspend an entire falling stack mid-air.
// Recover the common translation of a compact, fully rewound island, with
// no relative motion, new impulse, or additional gravity step. The overflow
// sentinel still disables continuation for an incomplete contact graph.
pub(super) fn carry_islands(
    bodies: &mut [FallingBody],
    active: &[Travel],
    events: &[Event],
    world: &World,
    cells: &mut destruction::CollisionCells,
) {
    if events.is_empty() || events.len() > MAX_CARRY_EVENTS
        || !crate::physics::enabled() || !events.iter().any(|e| e.hit.fraction <= EARLY_CONTACT)
    {
        return;
    }
    if bodies.len() > 64 {
        return crowded::carry(bodies, active, events, world, cells);
    }
    let mut links = [0u64; 64];
    let mut rejected = 0u64;
    let mut last = [0f64; 64];
    let mut omitted = [DVec3::ZERO; 64];
    for e in events {
        let pair = (1u64 << e.a.index) | (1u64 << e.b.index);
        if e.hit.fraction > EARLY_CONTACT {
            rejected |= pair;
            continue;
        }
        for (i, end) in [(e.a.index, e.after_a), (e.b.index, e.after_b)] {
            let body = &bodies[i];
            if body.resting || !body.anchors.is_empty() || State::from_body(body) == end {
                rejected |= pair;
            }
            links[i] |= pair;
            last[i] = last[i].max(e.hit.fraction);
            omitted[i] = end.center - body.center;
        }
    }
    let mut visited = 0u64;
    // Iterate in solver order, independent of storage slots. Re-swept
    // contacts can have a different fraction from the original prediction.
    for e in events.iter().filter(|e| e.hit.fraction <= EARLY_CONTACT) {
        let mut pending = links[e.a.index];
        if pending & visited != 0 {
            continue;
        }
        let mut group = 0u64;
        let mut members = Vec::new();
        while pending != 0 {
            let i = pending.trailing_zeros() as usize;
            group |= 1u64 << i;
            members.push(i);
            pending = (pending | links[i]) & !group;
        }
        visited |= group;
        if group & rejected != 0 || members.len() > MAX_MEMBERS {
            continue;
        }
        members.sort_unstable_by_key(|&i| bodies[i].id);
        let begin = members.iter().map(|&i| last[i]).fold(0., f64::max);
        let count = bodies.len();
        let nearby = move |_: DVec3, _: DVec3| {
            (0..count).filter(move |&i| group & (1u64 << i) == 0)
                .map(move |i| (i, active.iter().find(|t| t.index == i).map(|t| t.before)))
        };
        carry_group(bodies, &members, begin, members.iter().map(|&i| omitted[i]), nearby, world, cells);
    }
}

// Both paths use the same clipped native sweeps. Read the other body's
// latest state at query time, including any earlier accepted continuation.
fn carry_group<I: Iterator<Item = (usize, Option<State>)>>(
    bodies: &mut [FallingBody],
    members: &[usize],
    begin: f64,
    omitted: impl Iterator<Item = DVec3>,
    nearby: impl Fn(DVec3, DVec3) -> I,
    world: &World,
    cells: &mut destruction::CollisionCells,
) {
    let mut mass = 0.;
    let mut momentum = DVec3::ZERO;
    let mut missed = DVec3::ZERO;
    for (&i, delta) in members.iter().zip(omitted) {
        let m = f64::from(bodies[i].mass);
        mass += m;
        momentum += m * bodies[i].velocity.as_dvec3();
        missed += m * delta;
    }
    // Parallel to total momentum so orbital angular momentum is
    // unchanged. Never raise the centre of mass or spend more travel
    // than was actually discarded by the contact solver.
    let axis = momentum.normalize_or_zero();
    let length = (missed.dot(axis) / mass)
        .min(momentum.length() * (1. - begin) * f64::from(STEP) / mass)
        .min(voxel_size() * 0.5);
    if axis.y > 0. || length < 1e-6 {
        return;
    }
    // Clip against stationary obstacles first. Moving third bodies
    // must then be tested against the *shortened* trajectory. A shorter
    // path through a crossing is not necessarily collision free.
    let mut limit = length;
    for &i in members {
        let body = &bodies[i];
        let start = State::from_body(body);
        let end = State { center: start.center + axis * limit, ..start };
        // Match the primary terrain sweep's pre-existing overlap mask.
        let probes = body.probes.iter().copied().enumerate()
            .filter(|&(k, _)| !body.overlapping[k]);
        let swept = body.swept_bounds(start.pose(), end.pose());
        let ceiling = body.terrain_ceiling(world, swept);
        if swept.0.y > ceiling {
            continue;
        }
        if let Some(h) = sampled_sweep::<true>(start.pose(), end.pose(), 1, probes, ceiling, |cell| {
            cells.blocking_with(cell, |c| world.blocking_material(c))
        }) {
            limit = (limit * h.fraction - 0.00025).max(0.);
            // Use the landing skin of the primary terrain solver. The
            // continuation rechecks every member before committing.
            if limit <= 0.001 && h.normal.y > 0.99 && h.hit.normal != [0; 3]
                && pivot_island(bodies, &nearby, members, begin, h.point, world, cells)
            {
                limit = 0.;
            }
        }
        if limit <= 1e-6 { break; }
    }
    if limit <= 1e-6 { return; }
    // A fixed support can clip both members. A moving non-member
    // instead vetoes this optional continuation, keeping the primary
    // impulse and its original collision pose.
    for moving in [false, true] {
        for &i in members {
            let body = &bodies[i];
            let start = State::from_body(body);
            let end = State { center: start.center + axis * limit, ..start };
            let (lo, hi) = body.swept_bounds(start.pose(), end.pose());
            for (j, before) in nearby(lo, hi) {
                let other = &bodies[j];
                let latest = State::from_body(other);
                let mut prior = before.unwrap_or(latest);
                if (prior != latest) != moving { continue; }
                if moving && begin > 0. {
                    let pose = rigid_rotation::interpolate(prior.pose(), latest.pose(), begin as f32);
                    prior = State { center: pose.center, rotation: pose.orientation };
                }
                let (min, max) = other.swept_bounds(prior.pose(), latest.pose());
                if lo.cmpgt(max).any() || hi.cmplt(min).any() {
                    continue;
                }
                let hits = [
                    sweep_to(body, start, end, other, prior, latest),
                    sweep_to(other, prior, latest, body, start, end),
                ];
                for h in hits.into_iter().flatten() {
                    limit = if moving {
                        0.
                    } else {
                        limit.min(((end.center - start.center).length() * h.fraction - 0.00025).max(0.))
                    };
                }
                if limit <= 1e-6 { break; }
            }
            if limit <= 1e-6 { break; }
        }
        if limit <= 1e-6 { break; }
    }
    if limit > 1e-6 {
        for &i in members {
            bodies[i].center += axis * limit;
        }
    }
}

fn resolve_pair(
    bodies: &mut [FallingBody], e: &Event, impacts: &mut Vec<impact::CollisionWork>,
) -> Option<Event> {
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
    let hit = hit?;
    let previous = (State::from_body(a), State::from_body(b), a.velocity, b.velocity, a.angular, b.angular);
    if let Some(work) = impact(a, e.a.before, b, e.b.before, hit) {
        impacts.push(work);
    }
    let now = (State::from_body(a), State::from_body(b), a.velocity, b.velocity, a.angular, b.angular);
    (previous != now).then_some(Event { hit, ..*e })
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
    fn moving_trunk_sweeps_a_stationary_splinter_without_rewinding() {
        let cell = Cell {
            x: 100,
            y: 1000,
            z: 130,
        };
        let mut chip = block(cell, Material::Wood);
        let mut trunk = block(Cell { x: 97, ..cell }, Material::Stone);
        let from = State::from_body(&trunk);
        let start = State::from_body(&chip);
        trunk.center.x += voxel_size() * 6.;
        trunk.velocity = Vec3::X * 15.;
        let end = trunk.center;
        chip_sweep(&mut chip, start, [(&trunk, from)].into_iter());
        assert!(chip.center.x > end.x && chip.velocity.x > 0.);
        assert_eq!(trunk.center, end);
        assert_eq!(trunk.velocity, Vec3::X * 15.);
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
        assert!(relative_segment(&shape, start, start + dx, Vec3::ZERO).is_none());
        let hit = relative_segment(&shape, start, start - dx, Vec3::ZERO).unwrap();
        assert_eq!(hit.normal, Vec3::X);
        let next = start + 2. * dx;
        assert!(
            relative_segment(&shape, next, start, Vec3::ZERO)
                .unwrap()
                .fraction
                > 0.
        );
    }

    #[test]
    fn sliding_across_a_native_seam_preserves_motion_but_stops_at_the_next_wall() {
        if !crate::physics::enabled() {
            return;
        }
        let slab = FallingBody::new(
            DetachedVoxelBody {
                pivot: Cell::default(),
                module: None,
                voxels: [0, 1, 3]
                    .map(|x| PlantVoxel {
                        cell: Cell {
                            x,
                            ..Cell::default()
                        },
                        material: Material::Stone,
                        color: Material::Stone.color(),
                    })
                    .to_vec(),
            },
            Vec3::ZERO,
            7,
        );
        let edge = voxel_size();
        let start = DVec3::new(0.999, 0.98, 0.5) * edge;
        let sweep = |delta: DVec3| {
            let pose = |center| Pose {
                center,
                orientation: Quat::IDENTITY,
            };
            support_sweep(
                &slab,
                pose(start),
                pose(start + delta),
                1,
                [(0, Vec3::ZERO)].into_iter(),
            )
        };
        assert!(sweep(DVec3::X * edge).is_none());
        assert!(sweep(DVec3::new(1., 0.1, 0.) * edge).is_none());
        let closing = sweep(DVec3::new(1., -0.1, 0.) * edge).unwrap();
        assert_eq!(closing.normal, Vec3::Y);
        assert_eq!(closing.fraction, 0.);
        let wall = sweep(DVec3::X * 3. * edge).unwrap();
        assert_eq!(wall.normal, -Vec3::X);
        assert!((wall.point.x - 3. * edge).abs() < 1e-9);

        // A real support reaction can only remove kinetic energy.
        let mut slider = block(Cell::default(), Material::Wood);
        slider.center = closing.point + DVec3::Y * edge * 0.5;
        slider.velocity = Vec3::new(3., -1., 0.);
        let before = slider.kinetic_energy();
        let motion = shared::Motion::of(&slider);
        let site = motion.site(&slider, State::from_body(&slider).pose(), closing.point);
        let reaction = shared::exchange(site, crate::physics::contact::Site::FIXED, closing.normal);
        motion.receive(site, reaction.impulse).apply(&mut slider);
        assert!(slider.kinetic_energy() <= before);
        assert!(slider.velocity.y.abs() < 1e-5 && slider.velocity.x > 0.);
    }

    #[test]
    fn a_body_can_leave_a_shallow_terrain_overlap_after_pair_projection() {
        if !crate::physics::enabled() {
            return;
        }
        let cell = Cell {
            x: 10,
            y: 1900,
            z: 100,
        };
        let mut world = World::new(7);
        // A flat pad keeps all four bottom probes away from exposed
        // edges. The initial overlap is smaller than the pair correction.
        for x in -1..=1 {
            for z in -1..=1 {
                world.set(
                    Cell {
                        x: cell.x + x,
                        z: cell.z + z,
                        ..cell
                    },
                    Material::Stone,
                );
            }
        }
        let mut b = block(
            Cell {
                y: cell.y + 1,
                ..cell
            },
            Material::Wood,
        );
        b.center.y -= voxel_size() * 0.025;
        b.velocity = Vec3::Y * 2.;
        let start = b.center;
        b.tick(
            &world,
            &[],
            &mut destruction::CollisionCells::default(),
            &mut Vec::new(),
            STEP,
            None,
            0,
            1,
        );
        assert!(b.center.y > start.y + f64::from(STEP));
        assert!(b.velocity.y > 1. && b.velocity.y < 2.);
        assert!(b.anchors.is_empty());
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
    fn initial_overlap_relaxes_in_an_island_without_adding_momentum_or_energy() {
        if !crate::physics::enabled() {
            return;
        }
        let mut bodies =
            [Material::Wood, Material::Stone, Material::Wood].map(|m| block(Cell::default(), m));
        let gap = voxel_size() * 0.96;
        for (i, sign) in [(0, -1.), (2, 1.)] {
            bodies[i].center += DVec3::new(sign * gap, gap * 0.2, gap * 0.2);
            bodies[i].velocity.x = -sign as f32;
        }
        let before = bodies.each_ref().map(State::from_body);
        let totals = |bodies: &[FallingBody]| {
            let mut centre = DVec3::ZERO;
            let mut momentum = Vec3::ZERO;
            let mut energy = 0.;
            for b in bodies {
                centre += b.center * f64::from(b.mass);
                momentum += b.velocity * b.mass;
                energy += b.kinetic_energy();
            }
            (centre, momentum, energy)
        };
        let (centre, momentum, energy) = totals(&bodies);
        let mut active = Vec::new();
        for (i, b) in bodies.iter_mut().enumerate() {
            b.center += b.velocity.as_dvec3() * f64::from(STEP);
            active.push(Travel::new(i, before[i], b));
        }
        let mut events = Vec::new();
        collide(
            &mut bodies,
            &mut active,
            &mut events,
            &mut Vec::new(),
            &mut Batch::default(),
        );
        assert_eq!(events.len(), 2);
        assert!(events.iter().all(|e| e.hit.penetration > 0.));
        // Independent pair shifts leave both contacts interlocked.
        // Both sides must clear the inset native corner probes.
        let clearance = voxel_size() * 0.998;
        assert!(bodies[1].center.x - bodies[0].center.x > clearance);
        assert!(bodies[2].center.x - bodies[1].center.x > clearance);
        let (c, p, k) = totals(&bodies);
        assert!(c.distance(centre) < 1e-10 && p.distance(momentum) < 1e-5 && k <= energy);
    }

    #[test]
    fn interrupted_pair_can_tip_but_cannot_turn_through_a_floor() {
        if !crate::physics::enabled() {
            return;
        }
        let c = Cell { x: 1, y: 1900, z: 1 };
        let far = Cell { x: 17, ..c };
        for barrier in [false, true] {
            let mut world = World::new(7);
            let mut pair = [block(c, Material::Stone), block(far, Material::Stone)];
            let pivot = pair[0].center;
            let tip = pair[1].center;
            for b in &mut pair {
                b.angular = -Vec3::Z;
                b.velocity = -Vec3::Y;
            }
            if barrier {
                world.set(Cell { y: far.y - 1, ..far }, Material::Stone);
            }
            let energy = pair.iter().map(FallingBody::kinetic_energy).sum::<f32>();
            let moved = pivot_island(
                &mut pair, |_, _| std::iter::empty(), &[0, 1], 0., pivot, &world,
                &mut destruction::CollisionCells::default(),
            );
            assert_eq!(moved, !barrier);
            assert_eq!(pair[0].center, pivot);
            assert_eq!(pair[1].center.y < tip.y, moved);
            assert!((pair[1].center.distance(pivot) - tip.distance(pivot)).abs() < 1e-10);
            assert!(pair.iter().map(FallingBody::kinetic_energy).sum::<f32>() <= energy);
        }
    }

    #[test]
    fn a_zero_time_pair_can_descend_together_but_cannot_cross_a_floor() {
        if !crate::physics::enabled() { return; }
        let c = Cell { x: 1, y: 1900, z: 1 };
        let floor = Cell { y: c.y - 1, ..c };
        for (obstacle, fraction) in [(0, 0.), (0, 0.125), (1, 0.), (2, 0.), (1, 0.125), (2, 0.125)] {
            let mut world = World::new(7);
            let mut pair = vec![
                block(c, Material::Stone),
                block(Cell { x: 2, ..c }, Material::Wood),
            ];
            for b in &mut pair { b.velocity = -Vec3::Y; }
            if obstacle == 1 { world.set(floor, Material::Stone); }
            if obstacle == 2 { pair.push(block(floor, Material::Stone)); }
            let initial = [0, 1].map(|i| State::from_body(&pair[i]));
            let distance = f64::from(STEP).min(voxel_size() * 0.5);
            let predicted = initial.map(|p| State {
                center: p.center - DVec3::Y * distance, ..p
            });
            let travels = [0, 1].map(|i| Travel::new(i, initial[i], &pair[i]));
            let event = Event {
                a: travels[0], b: travels[1], after_a: predicted[0], after_b: predicted[1],
                hit: Hit {
                    samples: 1, penetration: 0., cells: [Cell::default(); 2], fraction,
                    point: (pair[0].center + pair[1].center) * 0.5, normal: -Vec3::X,
                },
            };
            // The prior positions no longer reach this predicted hit.
            // Such an event must not veto a different real interaction.
            assert!(resolve_pair(&mut pair, &event, &mut Vec::new()).is_none());
            carry_islands(&mut pair, &travels, &[event], &world,
                &mut destruction::CollisionCells::default());
            for i in 0..2 {
                let residual = if obstacle == 0 {
                    distance.min(f64::from(STEP) * (1. - fraction))
                } else {
                    0.
                };
                let expected = initial[i].center - DVec3::Y * residual;
                assert!(pair[i].center.distance(expected) < 1e-9);
                assert_eq!(pair[i].velocity, -Vec3::Y);
            }
        }
    }

    fn interrupted(bodies: &[FallingBody], pair: [usize; 2], fraction: f64) -> Event {
        let [a, b] = pair.map(|i| Travel::new(i, State::from_body(&bodies[i]), &bodies[i]));
        let [after_a, after_b] = [a, b].map(|t| State {
            center: t.before.center - DVec3::Y * f64::from(STEP),
            ..t.before
        });
        Event {
            a,
            b,
            after_a,
            after_b,
            hit: Hit {
                samples: 1,
                penetration: 0.,
                cells: [Cell::default(); 2],
                fraction,
                point: (a.before.center + b.before.center) * 0.5,
                normal: -Vec3::X,
            },
        }
    }

    #[test]
    fn crowded_carry_native_pairs_recover_their_fall_in_either_order() {
        if !crate::physics::enabled() {
            return;
        }
        let world = World::empty(44);
        let trial = |reverse| {
            let mut bodies = Vec::new();
            for x in 0..64 {
                for side in [0, 1] {
                    let mut b = block(
                        Cell {
                            x: 8 * x + side,
                            y: 200,
                            z: -47,
                        },
                        Material::Wood,
                    );
                    b.velocity = Vec3::new(if side == 0 { 1. } else { -1. }, -2., 0.);
                    bodies.push(b);
                }
            }
            if reverse {
                bodies.reverse();
            }
            let mut active: Vec<_> = bodies
                .iter_mut()
                .enumerate()
                .map(|(slot, b)| {
                    let before = State::from_body(b);
                    b.center += b.velocity.as_dvec3() * f64::from(STEP);
                    Travel::new(slot, before, b)
                })
                .collect();
            let mut events = Vec::new();
            collide(
                &mut bodies,
                &mut active,
                &mut events,
                &mut Vec::new(),
                &mut Batch::default(),
            );
            assert_eq!(events.len(), 64);
            assert!(events.iter().all(|e| e.hit.fraction < EARLY_CONTACT));
            let before: Vec<_> = bodies.iter().map(|b| (b.center, b.velocity, b.angular)).collect();
            carry_islands(
                &mut bodies,
                &active,
                &events,
                &world,
                &mut destruction::CollisionCells::default(),
            );
            for (b, (p, v, w)) in bodies.iter().zip(before) {
                assert!(p.y - b.center.y > f64::from(STEP));
                assert!((b.center - p).length() <= voxel_size() * 0.5 + 1e-10);
                assert_eq!((b.velocity, b.angular), (v, w));
            }
            if reverse {
                bodies.reverse();
            }
            bodies.into_iter().map(|b| b.center).collect::<Vec<_>>()
        };
        assert_eq!(trial(false), trial(true));
    }

    #[test]
    fn crowded_carry_matches_small_scene_for_floors_and_crossing_sweeps() {
        if !crate::physics::enabled() {
            return;
        }
        for obstacle in 0..=4 {
            let trial = |padding| {
                let mut world = World::empty(44);
                let c = Cell { x: -35, y: 90, z: 14 };
                let floor = Cell { y: c.y - 1, ..c };
                let mut bodies: Vec<_> = (0..padding)
                    .map(|i| {
                        let mut sleeper = block(Cell { x: 500 + i, ..c }, Material::Wood);
                        sleeper.resting = true;
                        sleeper
                    })
                    .collect();
                let i = bodies.len();
                bodies.push(block(c, Material::Wood));
                bodies.push(block(Cell { x: c.x + 1, ..c }, Material::Stone));
                for b in &mut bodies[i..] {
                    b.velocity = -Vec3::Y;
                }
                let event = interrupted(&bodies, [i, i + 1], 0.125);
                let mut active = vec![event.a, event.b];
                match obstacle {
                    1 => world.set(floor, Material::Stone),
                    2 => bodies.push(block(floor, Material::Stone)),
                    3 | 4 => {
                        // Both endpoints miss. Only the first sweep crosses
                        // at the pair's height. The second passes above it.
                        let extra = if obstacle == 3 { 0 } else { 2 };
                        let mut other = block(
                            Cell {
                                x: c.x - 80,
                                y: c.y + extra,
                                ..c
                            },
                            Material::Stone,
                        );
                        let start = State::from_body(&other);
                        other.center.x += 160. * voxel_size();
                        active.push(Travel::new(bodies.len(), start, &other));
                        bodies.push(other);
                    }
                    _ => {}
                }
                let start = bodies[i].center;
                carry_islands(
                    &mut bodies,
                    &active,
                    &[event],
                    &world,
                    &mut destruction::CollisionCells::default(),
                );
                start.y - bodies[i].center.y
            };
            let reference = trial(0);
            assert_eq!(trial(127), reference);
            if obstacle == 0 || obstacle == 4 {
                assert!((reference - 0.875 * f64::from(STEP)).abs() < 1e-9);
            } else {
                assert_eq!(reference, 0.);
            }
        }
    }

    #[test]
    fn crowded_carry_propagates_rejection_only_inside_a_connected_group() {
        if !crate::physics::enabled() {
            return;
        }
        let mut bodies: Vec<_> = (0..96)
            .map(|x| {
                let mut b = block(Cell { x, y: 110, z: 10 }, Material::Wood);
                b.velocity = -Vec3::Y;
                b
            })
            .collect();
        bodies[24].resting = true;
        let mut events: Vec<_> = (0..8).map(|i| interrupted(&bodies, [i, i + 1], 0.)).collect();
        for pair in [
            [23, 24],
            [21, 22],
            [22, 23],
            [30, 31],
            [31, 32],
            [91, 92],
            [89, 90],
            [90, 91],
        ] {
            events.push(interrupted(&bodies, pair, 0.125));
        }
        events.push(interrupted(&bodies, [32, 33], 0.75));
        let active: Vec<_> = events.iter().flat_map(|e| [e.a, e.b]).collect();
        let world = World::empty(44);
        let mut cells = destruction::CollisionCells::default();
        let start = bodies[0].center.y;
        // Never continue from a truncated graph, even when its visible
        // prefix consists entirely of otherwise valid early contacts.
        let clipped = vec![interrupted(&bodies, [91, 92], 0.); MAX_CARRY_EVENTS + 1];
        carry_islands(&mut bodies, &active, &clipped, &world, &mut cells);
        assert!(bodies.iter().all(|b| b.center.y == start));
        carry_islands(&mut bodies, &active, &events, &world, &mut cells);
        for (i, b) in bodies.iter().enumerate() {
            let drop = if (89..=92).contains(&i) {
                0.875 * f64::from(STEP)
            } else {
                0.
            };
            assert!((start - b.center.y - drop).abs() < 1e-9, "body {i}");
        }
    }

    #[test]
    fn crowded_carry_rechecks_motion_already_accepted_in_this_tick() {
        if !crate::physics::enabled() {
            return;
        }
        let mut bodies: Vec<_> = (0..64)
            .map(|x| block(Cell { x, y: 1900, z: 44 }, Material::Stone))
            .collect();
        for (side, speed) in [(0., 2.), (1., -2.)] {
            for z in [0, 1] {
                let mut b = block(Cell { x: -17, y: 1900, z }, Material::Wood);
                b.center.x += side * (voxel_size() + 0.030);
                b.velocity.x = speed;
                bodies.push(b);
            }
        }
        let events = [[64, 65], [66, 67]].map(|pair| {
            let mut event = interrupted(&bodies, pair, 0.);
            event.after_a.center =
                event.a.before.center + bodies[pair[0]].velocity.as_dvec3() * f64::from(STEP);
            event.after_b.center =
                event.b.before.center + bodies[pair[1]].velocity.as_dvec3() * f64::from(STEP);
            event
        });
        let active: Vec<_> = events.iter().flat_map(|e| [e.a, e.b]).collect();
        let start: Vec<_> = bodies.iter().map(|b| b.center).collect();
        carry_islands(
            &mut bodies,
            &active,
            &events,
            &World::empty(44),
            &mut destruction::CollisionCells::default(),
        );
        for i in 64..68 {
            let dx = if i < 66 { 2. * f64::from(STEP) } else { 0. };
            assert!((bodies[i].center.x - start[i].x - dx).abs() < 1e-9);
        }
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
#[path = "moving_bounds_tests.rs"]
mod bounds_tests;
#[cfg(test)]
#[path = "contact_scale.rs"]
mod scale;
