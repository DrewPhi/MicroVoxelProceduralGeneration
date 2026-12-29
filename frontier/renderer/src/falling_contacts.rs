//! A settled body supplies exact native collision to pieces above it. Changes
//! to that set invalidate sleeping supports and propagate down a collapsing stack.
use super::*;
use destruction::Contact;

#[path = "actor_sweeps.rs"]
mod actors;
#[path = "moving_contacts.rs"]
mod moving;
pub(super) use moving::sampled_sweep;
#[path = "splinter_contacts.rs"]
mod splinter;
#[path = "rigid_exchange.rs"]
mod shared;

pub(super) struct SolidBody<'a> {
    collider: BodyCollider<'a>,
    index: usize,
    recoil: std::cell::Cell<Option<shared::Motion>>,
    // Native cell coordinates in this body's rest frame are measured from
    // the lower corner of the pivot cell. The model pivots at its center.
    origin: DVec3,
    bounds: (DVec3, DVec3),
    point_pad: f64,
}

impl<'a> SolidBody<'a> {
    fn new(index: usize, body: &'a FallingBody) -> Self {
        Self {
            collider: body.collider(),
            index,
            recoil: Default::default(),
            origin: body.center_local.as_dvec3() + DVec3::splat(voxel_size() / 2.),
            bounds: body.pose_bounds(Pose { center: body.center, orientation: body.rotation }),
            // The inverse point query and forward bounds both round in
            // f32. Include the allowed checkpoint quaternion tolerance.
            point_pad: f64::from(0.001 * (1. + body.radius)
                + 64. * f32::EPSILON * body.center_local.abs().max_element()),
        }
    }

    pub(super) fn body_id(&self) -> u64 {
        self.collider.tree.id
    }

    fn local_point(&self, point: DVec3) -> DVec3 {
        let local = self.collider.axes.inverse * (point - self.collider.tree.center).as_vec3();
        self.origin + local.as_dvec3()
    }

    fn material(&self, cell: Cell) -> Option<Material> {
        self.collider.tree.local_material(cell)
    }

    pub(super) fn contains(&self, point: DVec3) -> bool {
        if !self.overlaps((point - self.point_pad, point + self.point_pad)) {
            return false;
        }
        self.material(Cell::from_meters(self.local_point(point).to_array()))
            .is_some()
    }

    pub(super) fn overlaps(&self, (min, max): (DVec3, DVec3)) -> bool {
        min.cmple(self.bounds.1).all() && max.cmpge(self.bounds.0).all()
    }

    pub(super) fn impact_site(&self, contact: Contact) -> impact::BodySite {
        let body = self.collider.tree;
        let point = contact.point - contact.normal.as_dvec3() * 0.0003;
        let cell = Cell::from_meters(self.local_point(point).to_array());
        impact::BodySite::at(body, cell, contact.point)
    }

    pub(super) fn sweep(
        &self,
        before: Pose,
        after: Pose,
        segments: usize,
        probes: impl Iterator<Item = (usize, Vec3)> + Clone,
    ) -> Option<Contact> {
        let local = |p: Pose| Pose {
            center: self.local_point(p.center),
            orientation: self.collider.axes.inverse * p.orientation,
        };
        let mut contact = moving::support_sweep(
            self.collider.tree,
            local(before),
            local(after),
            segments,
            probes,
        )?;
        let rotation = self.collider.axes.inverse.conjugate();
        contact.normal = rotation * contact.normal;
        contact.point = self.collider.tree.center
            + (rotation * (contact.point - self.origin).as_vec3()).as_dvec3();
        contact.hit.cell =
            Cell::from_meters((contact.point - contact.normal.as_dvec3() * 0.0003).to_array());
        Some(contact)
    }
}

#[derive(Default)]
pub(crate) struct SettledBodies {
    buckets: HashMap<[i64; 2], Vec<usize>>,
    ids: Vec<u64>,
    awake: Vec<moving::Travel>,
    starts: Vec<(usize, u64, Pose)>,
    track_actors: bool,
    pub(crate) walker: Option<crate::walking::impact::Walker>,
    pub(crate) split_timber: bool,
    terrain_only: bool,
    shields: splinter::Scene,
    work: Vec<usize>,
    water_motion: Vec<(usize, Pose, Pose, usize, Vec3, Option<DVec3>)>,
    collisions: Vec<moving::Event>,
    batch: moving::Batch,
    trace: moving::Trace,
    pub(crate) impacts: Vec<impact::CollisionWork>,
    epoch: u64,
    lost_supports: Vec<(DVec3, f32)>,
    collision_cells: destruction::CollisionCells,
    cursor: Option<frontier_world::EditCursor>,
    revision: Option<u64>,
    pub(crate) motion_revision: u64,
}

impl SettledBodies {
    // Keep the published spatial index available to walking, aiming and
    // rendering while advancing the next tick on an independent snapshot.
    pub(crate) fn fork_step(&mut self) -> Self {
        self.water_motion.clear();
        Self {
            buckets: self.buckets.clone(),
            ids: self.ids.clone(),
            epoch: self.epoch,
            lost_supports: self.lost_supports.clone(),
            revision: self.revision,
            cursor: self.cursor.clone(),
            motion_revision: self.motion_revision,
            collision_cells: std::mem::take(&mut self.collision_cells),
            batch: std::mem::take(&mut self.batch),
            ..Default::default()
        }
    }

    pub(crate) fn publish_chips(
        &mut self,
        bodies: &mut [FallingBody],
        slots: &[usize],
        next: Vec<FallingBody>,
        computed: &mut Self,
    ) {
        for (&i, body) in slots.iter().zip(next) {
            let old = &bodies[i];
            if old.resting != body.resting && self.ids.get(i) == Some(&body.id) {
                self.update(
                    i,
                    if body.resting {
                        body.center
                    } else {
                        old.center
                    },
                    body.radius,
                    body.resting,
                );
            }
            bodies[i] = body;
        }
        self.motion_revision = self.motion_revision.wrapping_add(1);
        self.impacts.append(&mut computed.impacts);
        for (i, a, b, step, reaction, contact) in computed.water_motion.drain(..) {
            self.water_motion
                .push((slots[i], a, b, step, reaction, contact));
        }
    }

    pub(crate) fn clear_sweeps(&mut self) {
        self.water_motion.clear();
    }

    fn buckets(center: DVec3, radius: f32) -> impl Iterator<Item = [i64; 2]> {
        let interval = |c: f64| {
            ((c - f64::from(radius)) / 2.).floor() as i64
                ..=((c + f64::from(radius)) / 2.).floor() as i64
        };
        let z = interval(center.z);
        interval(center.x).flat_map(move |x| z.clone().map(move |z| [x, z]))
    }

    fn update(&mut self, i: usize, center: DVec3, radius: f32, resting: bool) {
        // A vessel or tool can transfer momentum to an already moving
        // body. Only removal of an actual support invalidates sleepers.
        let mut removed = false;
        for bucket in Self::buckets(center, radius) {
            if resting {
                self.buckets.entry(bucket).or_default().push(i);
            } else if let Some(ids) = self.buckets.get_mut(&bucket) {
                let old = ids.len();
                ids.retain(|&id| id != i);
                removed |= ids.len() != old;
                if ids.is_empty() {
                    self.buckets.remove(&bucket);
                }
            }
        }
        if removed {
            self.lost_supports.push((center, radius));
            self.epoch = self.epoch.wrapping_add(1);
        }
    }

    pub(crate) fn track_actors(&mut self, active: bool) {
        self.starts.clear();
        self.track_actors = active;
    }

    pub(crate) fn vessel_candidates(
        &mut self,
        bodies: &[FallingBody],
        start: DVec3,
        end: DVec3,
    ) -> Vec<(usize, Pose)> {
        let result = self.swept_candidates(bodies, start, end, 6.);
        self.starts.clear();
        self.track_actors = false;
        result
    }

    pub(crate) fn swept_candidates(
        &self,
        bodies: &[FallingBody],
        start: DVec3,
        end: DVec3,
        radius: f32,
    ) -> Vec<(usize, Pose)> {
        let mid = (start + end) * 0.5;
        let reach = radius + (end - start).length() as f32 * 0.5;
        // An aircraft can cover hundreds of empty 2 m buckets. For a
        // shorter stationary list, reject directly and allocate only hits.
        // Moving bodies still need their recorded start priority below.
        if self.starts.is_empty() && bodies.len() <= (reach * reach) as usize {
            return bodies.iter().enumerate().filter_map(|(i, b)| {
                sweep::reaches(start - b.center, end - b.center, f64::from(radius + b.radius))
                    .then(|| (i, moving::State::from_body(b).pose()))
            }).collect();
        }
        let indices = if reach > 64. {
            (0..bodies.len()).collect()
        } else {
            self.near(bodies, mid, reach)
        };
        // A moving rock can have an endpoint in the actor's swept volume
        // without ever sharing that space at the same time. Always prefer
        // its actual start over a stationary endpoint, including on misses.
        // Also gather crossings outside both endpoint queries.
        let intersects = |b: &FallingBody, p: Pose| {
            sweep::reaches(start - p.center, end - b.center, f64::from(radius + b.radius))
        };
        let mut result: Vec<_> = self.starts.iter().filter_map(|&(i, id, p)| {
            let b = bodies.get(i)?;
            (b.id == id && (intersects(b, p) || indices.binary_search(&i).is_ok()))
                .then_some((i, p))
        }).collect();
        for i in indices {
            result.push((i, moving::State::from_body(&bodies[i]).pose()));
        }
        // Stable sort keeps the earlier snapshot when an index occurs twice.
        result.sort_by_key(|&(i, _)| i);
        result.dedup_by_key(|(i, _)| *i);
        result.retain(|&(i, p)| intersects(&bodies[i], p));
        result
    }

    pub(crate) fn edited(&mut self) {
        self.starts.clear();
        self.ids.clear();
        self.buckets.clear();
        self.awake.clear();
        self.lost_supports.clear();
        self.epoch = self.epoch.wrapping_add(1);
        self.motion_revision = self.motion_revision.wrapping_add(1);
    }

    pub(crate) fn wake(&mut self, index: usize, body: &FallingBody) {
        self.wake_at(index,body,body.center);
    }
    pub(crate) fn wake_at(&mut self, index: usize, body:&FallingBody, indexed_center:DVec3) {
        if self.ids.get(index) != Some(&body.id) {
            return;
        }
        self.update(index, indexed_center, body.radius, false);
        if !self.awake.iter().any(|entry| entry.index == index) {
            self.awake.push(moving::Travel::new(
                index,
                moving::State::from_body(body),
                body,
            ));
        }
        self.motion_revision = self.motion_revision.wrapping_add(1);
    }

    pub(crate) fn near(&self, bodies: &[FallingBody], eye: DVec3, reach: f32) -> Vec<usize> {
        let mut result = Vec::new();
        if bodies.is_empty() {
            return result;
        }
        for bucket in Self::buckets(eye, reach) {
            if let Some(ids) = self.buckets.get(&bucket) {
                result.extend_from_slice(ids);
            }
        }
        result.extend(self.awake.iter().map(|t| t.index));
        if self.split_timber {
            result.extend(
                bodies
                    .iter()
                    .enumerate()
                    .filter_map(|(i, b)| (b.splinter && !b.resting).then_some(i)),
            );
        }
        result.extend(self.ids.len()..bodies.len());
        result.sort_unstable();
        result.dedup();
        result.retain(|&i| {
            bodies.get(i).is_some_and(|b| {
                eye.distance_squared(b.center) < f64::from((b.radius + reach).powi(2))
            })
        });
        result
    }

    // Hold a read-only pose for one character sweep. No slot or transform
    // survives another physics update, fracture or worker publication.
    pub(crate) fn active_walk<'a>(
        &'a self,
        bodies: &'a [FallingBody],
    ) -> Option<impl FnMut(Cell) -> Option<Material> + 'a> {
        if self.awake.is_empty() && !self.split_timber && self.ids.len() == bodies.len() {
            return None;
        }
        let mut origin: Option<DVec3> = None;
        let mut nearby = Vec::new();
        let edge = voxel_size() as f32;
        Some(move |cell: Cell| {
            let p = DVec3::from_array(cell.center_m());
            // Query actual swept cells so a long fall or a step-up probe
            // can leave the first neighbourhood. Include the query cube.
            const RANGE: f32 = 2.;
            if origin.is_none_or(|q| q.distance_squared(p) > f64::from(RANGE).powi(2)) {
                origin = Some(p);
                nearby.clear();
                for i in self.near(bodies, p, RANGE + 2. * edge) {
                    let body = &bodies[i];
                    if !body.resting {
                        nearby.push((body, body.collider_axes()));
                    }
                }
            }
            nearby.iter().find_map(|(tree, axes)| {
                BodyCollider { tree, axes }.material_at(p, edge)
            })
        })
    }

    pub(crate) fn walking_material(&self, bodies: &[FallingBody], cell: Cell) -> Option<Material> {
        let point = DVec3::from_array(cell.center_m());
        let key = [
            (point[0] / 2.).floor() as i64,
            (point[2] / 2.).floor() as i64,
        ];
        let edge = voxel_size() as f32;
        self.buckets.get(&key)?.iter().find_map(|&id| {
            let body = &bodies[id];
            body.collider().material_at(point, edge)
        })
    }

    pub(crate) fn water_impacts<'a>(
        &'a self,
        bodies: &'a [FallingBody],
    ) -> impl Iterator<Item = crate::play_water::WaterSweep<'a>> {
        self.water_motion
            .iter()
            .filter_map(|&(i, before, after, step, reaction, contact)| {
                let b = bodies.get(i)?;
                Some(crate::play_water::WaterSweep {
                    reaction,
                    contact,
                    before,
                    after,
                    seconds: STEP,
                    step,
                    mass: b.mass,
                    radius: b.radius,
                    probes: &b.probes,
                })
            })
    }

    pub(crate) fn advance(&mut self, bodies: &mut [FallingBody], world: &World, dt: f32) {
        self.advance_observed(bodies, world, dt, None);
    }

    pub(crate) fn advance_observed(
        &mut self,
        bodies: &mut [FallingBody],
        world: &World,
        dt: f32,
        eye: Option<DVec3>,
    ) {
        self.advance_with_surface(bodies, world, dt, eye, None);
    }

    pub(crate) fn advance_with_surface(
        &mut self,
        bodies: &mut [FallingBody],
        world: &World,
        dt: f32,
        eye: Option<DVec3>,
        surface: Option<&crate::voxel_waves::Surface>,
    ) {
        self.advance_in_air(bodies, world, dt, eye, surface, None);
    }

    pub(crate) fn advance_in_air(
        &mut self,
        bodies: &mut [FallingBody],
        world: &World,
        dt: f32,
        eye: Option<DVec3>,
        surface: Option<&crate::voxel_waves::Surface>,
        air: Option<crate::aircraft::Air<'_>>,
    ) {
        self.water_motion.clear();
        self.impacts.clear();
        if bodies.is_empty() && self.ids.is_empty() {
            return;
        }
        if self.revision != Some(world.revision())
            || self.cursor.as_ref().is_none_or(|c| !world.matches_edit_source(c))
        {
            let changed = self.cursor.as_ref().and_then(|c| world.edit_candidates(c));
            if let Some(edits) = changed {
                let columns = edits.iter().map(|c| [c.x, c.z]).collect();
                self.collision_cells.invalidate_columns(&columns);
                self.retain_remote_sleepers(bodies, columns.iter().copied(), Some(world.revision()));
            } else {
                self.collision_cells.invalidate();
                // Different worlds may have the same numeric revision.
                if self.revision == Some(world.revision()) {
                    self.lost_supports.clear();
                    self.epoch = self.epoch.wrapping_add(1);
                }
            }
            self.cursor = Some(world.edit_cursor());
            self.revision = Some(world.revision());
        }
        self.collision_cells.reserve_contacts(bodies.len());
        let substeps = (dt / STEP).ceil().max(1.) as usize;
        if self.terrain_only {
            self.shields.index();
        }
        for step in 0..substeps {
            if let Some(walker) = &mut self.walker {
                walker.slice(step, substeps);
            }
            if self.terrain_only {
                self.shields.next(step, substeps);
            }
            self.advance_one(bodies, world, dt / substeps as f32, eye, step, surface, air);
            // With an empty ordered worklist, all bodies passed the sleep,
            // wave and support checks. Those inputs are immutable during
            // substeps. Preserve the trace cadence without another scan.
            if !self.terrain_only && crate::physics::enabled() && bodies.len() > 1
                && self.work.is_empty() && self.awake.is_empty() && self.lost_supports.is_empty()
            {
                for _ in step+1..substeps { self.trace.record(bodies, &[]); }
                break;
            }
        }
    }

    // Expand changed columns through the persistent index of sleeping
    // bodies. Include each whole stack before the bottom-up ordered sweep.
    // Never promote a stale slot, an unindexed body or a new body.
    fn retain_remote_sleepers(&self, bodies: &mut [FallingBody], columns: impl Iterator<Item = [i64; 2]>, next: Option<u64>) {
        if self.terrain_only || self.ids.len() != bodies.len() || bodies.len() < 2
            || self.ids.iter().zip(bodies.iter()).any(|(id, b)| *id != b.id) { return; }
        let Some(prev) = self.revision else { return; };
        let mut regions = HashSet::new();
        let mut pending = Vec::new();
        // The support index is two-dimensional. A deep cut visits each
        // affected column once, regardless of its vertical extent.
        for [x,z] in columns {
            let point = DVec3::from_array(Cell { x, y: 0, z }.center_m());
            // Include a halo for contact skin and a supporting cell's face.
            for k in Self::buckets(point, 2.0 * voxel_size() as f32) {
                if regions.insert(k) { pending.push(k); }
            }
        }
        let old_epoch = self.epoch.wrapping_sub(self.lost_supports.len() as u64);
        for &(center, radius) in &self.lost_supports {
            for k in Self::buckets(center, radius + 2.0 * voxel_size() as f32) {
                if regions.insert(k) { pending.push(k); }
            }
        }
        let mut touched = HashSet::new();
        while let Some(k) = pending.pop() {
            let Some(slots) = self.buckets.get(&k) else { continue; };
            for &i in slots {
                if !touched.insert(i) { continue; }
                let b = &bodies[i];
                for key in Self::buckets(b.center, b.radius + 2.0 * voxel_size() as f32) {
                    if regions.insert(key) { pending.push(key); }
                }
            }
        }
        for (i, b) in bodies.iter_mut().enumerate() {
            if b.resting && !touched.contains(&i) {
                if next.is_some() && b.revision == Some(prev) { b.revision = next; }
                if b.contacts_revision == old_epoch { b.contacts_revision = self.epoch; }
            }
        }
    }

    fn collect_supports(
        &self,
        bodies: &[FallingBody],
        i: usize,
        reach: f32,
        ordered: bool,
        candidates: &mut Vec<usize>,
    ) {
        candidates.clear();
        if self.terrain_only {
            self.shields.candidates(&bodies[i], reach, candidates);
            return;
        }
        if self.buckets.is_empty() {
            return;
        }
        // The buckets cover whole vertical columns. Reject distant occupants
        // before sorting, especially falling debris above a pile. Read live
        // poses because earlier sweeps in this step can wake a support.
        let center = bodies[i].center;
        let close = |&j: &usize| {
            let other = &bodies[j];
            j != i && other.resting && !(self.split_timber && other.splinter)
                && center.distance_squared(other.center)
                    <= f64::from((other.radius + reach).powi(2))
        };
        // For a fast sweep, a single scan costs less than looking up mostly
        // empty buckets. The scan visits each slot exactly once, in order.
        if reach * reach > bodies.len() as f32 {
            candidates.extend((0..bodies.len()).filter(close));
        } else {
            for bucket in Self::buckets(center, reach) {
                if let Some(occupants) = self.buckets.get(&bucket) {
                    candidates.extend(occupants.iter().copied().filter(close));
                }
            }
            candidates.sort_unstable();
            candidates.dedup();
        }
        if ordered && candidates.len() > 1 {
            // Exact TOI ties against two sleepers choose by identity,
            // independent of storage slots and bucket insertion order.
            candidates.sort_unstable_by_key(|&j| self.ids[j]);
        }
    }

    fn advance_one(
        &mut self,
        bodies: &mut [FallingBody],
        world: &World,
        dt: f32,
        eye: Option<DVec3>,
        step: usize,
        surface: Option<&crate::voxel_waves::Surface>,
        air: Option<crate::aircraft::Air<'_>>,
    ) {
        let contact_start = crate::mining::Mining::profile_physics();
        if bodies.len() < self.ids.len()
            || self
                .ids
                .iter()
                .zip(bodies.iter())
                .any(|(id, b)| *id != b.id)
        {
            self.buckets.clear();
            self.ids.clear();
            self.lost_supports.clear();
            self.epoch = self.epoch.wrapping_add(1);
        }
        if !self.lost_supports.is_empty() {
            self.retain_remote_sleepers(bodies, std::iter::empty(), None);
            self.lost_supports.clear();
        }
        for (i, b) in bodies.iter_mut().enumerate().skip(self.ids.len()) {
            self.ids.push(b.id);
            if b.resting {
                if b.contact_axes.is_none() {
                    b.refresh_axes();
                }
                self.update(i, b.center, b.radius, true);
            }
        }
        self.awake.clear();
        let mut candidates = Vec::new();
        let bodies_count = bodies.len();
        // Resolve a falling stack from the bottom up. A lower body may
        // lose support or land this tick. The next course needs that new
        // state regardless of the storage order of the bodies. Leave the
        // slots intact because collision events reference their indices.
        let ordered = crate::physics::enabled() && bodies_count > 1;
        let revision = Some(world.revision());
        let split_timber = self.split_timber;
        let idle = |body: &FallingBody, epoch| {
            (split_timber && body.splinter)
                || body.resting
                    && body.revision == revision
                    && body.contacts_revision == epoch
                    && !body.touched_by_wave(surface)
        };
        let mut work = std::mem::take(&mut self.work);
        work.clear();
        if ordered {
            for (i, body) in bodies.iter_mut().enumerate() {
                if idle(body, self.epoch) {
                    continue;
                }
                // A struck sleeper invalidates neighbouring support buckets.
                // Recheck independent terrain bearings before building all
                // neighbouring colliders. A single missing bearing still
                // requires the ordered stack sweep, as does potential lift.
                if !self.terrain_only && body.resting && body.revision.is_some()
                    && (!body.can_float() || body.dry_at_pose(world, surface))
                    && body.anchors.iter().all(|p| {
                        self.collision_cells.blocking_with(p.cell, |c| world.blocking_material(c)).is_some()
                    })
                {
                    body.immersion.hydro.clear();
                    body.revision = revision;
                    body.contacts_revision = self.epoch;
                    continue;
                }
                work.push(i);
            }
            // Equal-height load ramps already have a valid order. Tie
            // breaks use stable IDs for reproducible impact sequences.
            work.sort_unstable_by(|&a, &b| {
                bodies[a].center.y.total_cmp(&bodies[b].center.y)
                    .then_with(|| bodies[a].id.cmp(&bodies[b].id))
            });
        }
        let count = if ordered { work.len() } else { bodies_count };
        // Reactions go live before the next sweep. A sleeper struck partway
        // through a tick must not also receive a full tick of integration.
        let mut reactions = Vec::new();
        let mut struck = HashSet::new();
        for slot in 0..count {
            let i = if ordered { work[slot] } else { slot };
            if !struck.is_empty() && struck.contains(&i) {
                continue;
            }
            if !ordered && idle(&bodies[i], self.epoch) {
                continue;
            }
            let body = &bodies[i];
            let center = body.center;
            let was_resting = body.resting;
            let reach = body.radius + body.velocity.length() * dt + 0.1;
            self.collect_supports(bodies, i, reach, ordered, &mut candidates);
            let (left, tail) = bodies.split_at_mut(i);
            let (body, right) = tail.split_first_mut().unwrap();
            let nearby: Vec<_> = candidates
                .iter()
                .filter_map(|&j| {
                    if self.terrain_only {
                        return self.shields.support(j);
                    }
                    let other = if j < i { &left[j] } else { &right[j - i - 1] };
                    Some(SolidBody::new(j, other))
                })
                .collect();
            let before = moving::State::from_body(body);
            body.advance_near(
                world, dt, &nearby, self.epoch, &mut self.collision_cells,
                &mut self.impacts, surface, air, self.walker.as_mut(),
            );
            // Supports in the chip scene are kinematic, so their recoil
            // cannot index into the worker's unrelated chip array.
            if self.terrain_only {
                drop(nearby);
                moving::chip_sweep(
                    body,
                    before,
                    candidates.iter().filter_map(|&j| self.shields.moving(j)),
                );
            } else {
                for other in nearby {
                    if let Some(motion) = other.recoil.get() {
                        reactions.push((other.index, motion));
                    }
                }
            }
            if !was_resting || !body.resting {
                if self.track_actors && dt > 0. && (step == 0 || was_resting) {
                    self.starts.push((i, body.id, before.pose()));
                }
                self.awake.push(moving::Travel::new(i, before, body));
            }
            if body.resting != was_resting {
                self.update(
                    i,
                    if body.resting { body.center } else { center },
                    body.radius,
                    body.resting,
                );
            }
            for (j, motion) in reactions.drain(..) {
                if self.track_actors {
                    self.starts.push((j, bodies[j].id, moving::State::from_body(&bodies[j]).pose()));
                }
                motion.apply(&mut bodies[j]);
                self.wake(j, &bodies[j]);
                struck.insert(j);
            }
        }
        self.work = work;
        if !self.terrain_only {
            let pairs = crate::mining::Mining::profile_physics();
            moving::collide(
                bodies,
                &mut self.awake,
                &mut self.collisions,
                &mut self.impacts,
                &mut self.batch,
            );
            let group = crate::mining::Mining::profile_physics();
            moving::carry_islands(
                bodies, &self.awake, &self.collisions, world, &mut self.collision_cells,
            );
            self.trace.record(bodies, &self.collisions);
            if let (Some(a), Some(b), Some(c)) = (contact_start, pairs, group) {
                eprintln!("physics_contacts awake={} collisions={} static_us={} pair_us={} carry_us={}",
                    self.awake.len(), self.collisions.len(), (b-a).as_micros(), (c-b).as_micros(), c.elapsed().as_micros());
            }
        }
        if let Some(eye) = eye {
            for t in &self.awake {
                let body = &bodies[t.index];
                let after = moving::State::from_body(body);
                if after != t.before {
                    let from = t.before.pose();
                    let to = after.pose();
                    let reaction = body.immersion.hydro.reaction + body.immersion.hydro.drag;
                    if reaction != Vec3::ZERO || crate::play_water::near_eye(from.center, to.center, body.radius, eye) {
                        self.water_motion.push((t.index, from, to, step, reaction, body.immersion.hydro.contact()));
                    }
                }
            }
        }
        if !self.awake.is_empty() {
            self.motion_revision = self.motion_revision.wrapping_add(1);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn walking_sweep_stops_at_current_airborne_cells_without_kicking_them() {
        let cell = Cell { x: -8, y: 11, z: 0 };
        let stone = |pivot| FallingBody::new(
            DetachedVoxelBody {
                pivot,
                module: None,
                voxels: vec![PlantVoxel {
                    cell: pivot,
                    material: Material::Stone,
                    color: Material::Stone.color(),
                }],
            },
            Vec3::ZERO,
            7,
        );
        let edge = voxel_size();
        let mut bodies = vec![stone(cell)];
        let mut scene = SettledBodies::default();
        let neighbour = Cell { x: cell.x - 1, ..cell };
        bodies[0].rotation = Quat::from_rotation_y(std::f32::consts::FRAC_PI_4);
        bodies[0].velocity = -Vec3::Y;
        {
            // A fresh body has no settled bucket or cached axes. Its
            // rotated corner occupies the cell beside its centre.
            let mut active = scene.active_walk(&bodies).unwrap();
            assert_eq!(active(Cell { x: 150, ..cell }), None);
            let mut walk = crate::walking::WalkingCamera::default();
            let eye = walk.advance_presented_sampled(
                [-20. * edge, crate::walking::EYE_HEIGHT, 0.5 * edge],
                [4., 0.], false, 0.25, false,
                |c| active(c).unwrap_or(if c.y < 0 { Material::Stone } else { Material::Air }),
            );
            assert!((eye[0] + 0.225 - neighbour.x as f64 * edge).abs() < 1e-6);
        }
        assert_eq!(bodies[0].velocity, -Vec3::Y);
        assert!(bodies[0].contact_axes.is_none());

        // Same ID, new pose. Then a different body reuses the slot.
        bodies[0].rotation = Quat::IDENTITY;
        scene.ids.push(bodies[0].id);
        scene.wake(0, &bodies[0]);
        assert_eq!(scene.active_walk(&bodies).unwrap()(neighbour), None);
        assert_eq!(scene.active_walk(&bodies).unwrap()(cell), Some(Material::Stone));
        bodies[0] = stone(Cell { x: 100, ..cell });
        scene.edited();
        assert_eq!(scene.active_walk(&bodies).unwrap()(cell), None);
    }

    #[test]
    fn sleeper_point_bounds_preserve_rotated_native_cells_and_seams() {
        let pivot = Cell { x: -720_000, y: 14, z: -32 };
        let mut body = FallingBody::new(crate::voxel_waves::raft(pivot), Vec3::ZERO, 44);
        body.resting = true;
        for i in 0..8 {
            body.rotation = Quat::from_rotation_y(0.71 * i as f32)
                * Quat::from_rotation_z(-0.32 * i as f32);
            body.refresh_axes();
            let solid = SolidBody::new(0, &body);
            let mut hits = 0;
            for x in -22..=22 {
                for z in -12..=12 {
                    for y in [-1., -0.9999, 0., 0.9999, 1.] {
                        let local = Vec3::new(x as f32, y, z as f32) * (voxel_size() as f32 / 2.);
                        let point = body.center + (body.rotation * local).as_dvec3();
                        let c = Cell::from_meters(solid.local_point(point).to_array());
                        let expected = body.local_material(c).is_some();
                        assert_eq!(solid.contains(point), expected, "{local:?}");
                        hits += usize::from(expected);
                    }
                }
            }
            assert!(hits > 0);
        }
    }

    #[test]
    fn supports_match_live_sphere_scan_after_removal_and_reordering() {
        let pivot = Cell::default();
        let stone = FallingBody::new(
            DetachedVoxelBody {
                pivot,
                module: None,
                voxels: vec![PlantVoxel {
                    cell: pivot,
                    material: Material::Stone,
                    color: Material::Stone.color(),
                }],
            },
            Vec3::ZERO,
            7,
        );
        let mut scene = SettledBodies::default();
        let mut bodies = vec![stone; 48];
        for (i, body) in bodies.iter_mut().enumerate() {
            body.id = 100 - i as u64;
            // Many of these overlap several buckets across the negative
            // coordinate seam. Higher layers share those buckets.
            body.center = DVec3::new(
                -2. + (i % 4) as f64 / 8.,
                (i / 16) as f64 * 4.,
                (i / 4 % 4) as f64 / 8.,
            );
            body.resting = true;
            body.splinter = i % 5 == 2;
            scene.ids.push(body.id);
            scene.update(i, body.center, body.radius, true);
        }
        let mut got = Vec::new();
        for split in [false, true] {
            scene.split_timber = split;
            for ordered in [false, true] {
                for i in [0, 11, 18, 47] {
                    for reach in [0.0625, 0.25, 4., 10.] {
                        scene.collect_supports(&bodies, i, reach, ordered, &mut got);
                        let mut expected: Vec<_> = (0..bodies.len()).filter(|&j| {
                            let b = &bodies[j];
                            i != j && b.resting && !(split && b.splinter)
                                && bodies[i].center.distance_squared(b.center)
                                    <= f64::from((b.radius + reach).powi(2))
                        }).collect();
                        if ordered {
                            expected.sort_unstable_by_key(|&j| bodies[j].id);
                        }
                        assert_eq!(got, expected);
                    }
                }
            }
            bodies[1].resting = false;
            scene.wake(1, &bodies[1]);
        }
    }

    #[test]
    fn a_local_recoil_keeps_independent_bearings_and_rechecks_stacked_sleepers() {
        let mut world = World::empty(7);
        let floor = |i: i64| Cell { x: 1 + 3 * i, y: 520, z: 8 };
        let stone = |i, dy: i64| {
            let pivot = Cell { y: 520 + dy, ..floor(i) };
            FallingBody::new(DetachedVoxelBody {
                pivot, module: None, voxels: vec![PlantVoxel {
                    cell: pivot, material: Material::Stone, color: Material::Stone.color(),
                }],
            }, Vec3::ZERO, 7)
        };
        world.set_batch((0..8).map(|i| (floor(i), Material::Wood)));
        let mut bodies: Vec<_> = (0..8).map(|i| stone(i, 2)).collect();
        bodies.push(stone(7, 6));
        let mut scene = SettledBodies::default();
        for _ in 0..180 {
            scene.advance(&mut bodies, &world, STEP);
        }
        assert!(bodies.iter().all(|b| b.resting));
        let lifted = bodies[0].center.y;
        shared::Motion { velocity: Vec3::Y * 3., angular: Vec3::ZERO }.apply(&mut bodies[0]);
        scene.wake(0, &bodies[0]);
        scene.advance(&mut bodies, &world, STEP);
        assert!(bodies[0].center.y > lifted);
        assert!(bodies[1..].iter().all(|b| b.resting));
        if crate::physics::enabled() {
            assert_eq!(scene.work, [0, 8]);
        }
        // Removing the actual floor must still release both layers.
        world.set(floor(7), Material::Air);
        for _ in 0..4 {
            scene.advance(&mut bodies, &world, STEP);
        }
        assert!(!bodies[7].resting && !bodies[8].resting);
        assert!(bodies[1..7].iter().all(|b| b.resting));
    }

    #[test]
    fn local_cut_retains_two_thousand_remote_sleepers() {
        let mut world = World::new(7);
        let floor = |i:i64| Cell { x: 64*(i%64)+16, y: 520, z: 64*(i/64)+16 };
        let mut bodies:Vec<_> = (0..2049).map(|i| {
            world.set(floor(i), Material::Stone);
            let pivot = Cell {y:522,..floor(i)};
            FallingBody::new(DetachedVoxelBody {
                pivot, module:None,
                voxels:vec![PlantVoxel { cell:pivot, material:Material::Stone, color:Material::Stone.color() }],
            }, Vec3::ZERO, 7)
        }).collect();
        let mut scene = SettledBodies::default();
        for _ in 0..120 { scene.advance(&mut bodies, &world, STEP); }
        assert!(bodies.iter().all(|b| b.resting));
        let start = bodies[0].center;
        scene.advance(&mut bodies, &world, 5.0 * STEP);
        assert!(scene.work.is_empty() && scene.awake.is_empty());
        assert_eq!(bodies[0].center, start);
        world.set(floor(0), Material::Air);
        for _ in 0..2 {
            scene.advance(&mut bodies, &world, STEP);
            if crate::physics::enabled() { assert_eq!(scene.work.len(), 1); }
            assert!(bodies[1..].iter().all(|b| b.resting));
        }
        assert!(bodies[0].center.y < start.y);
    }

    #[test]
    fn removing_the_ground_or_a_detached_support_releases_a_stack() {
        let mut world = World::new(7);
        let floor = Cell {
            x: -123,
            y: 520,
            z: 18,
        };
        let ground = Cell {
            y: floor.y - 10,
            ..floor
        };
        world.set(ground, Material::Stone);
        world.set(floor, Material::Wood);
        let stone = |dy| {
            let pivot = Cell {
                y: floor.y + dy,
                ..floor
            };
            FallingBody::new(
                DetachedVoxelBody {
                    pivot,
                    module: None,
                    voxels: vec![PlantVoxel {
                        cell: pivot,
                        material: Material::Stone,
                        color: Material::Stone.color(),
                    }],
                },
                Vec3::ZERO,
                7,
            )
        };
        let mut bodies = vec![stone(2), stone(6)];
        let mut scene = SettledBodies::default();
        let settle = |scene: &mut SettledBodies, bodies: &mut Vec<FallingBody>, world: &World| {
            for _ in 0..240 {
                scene.advance(bodies, world, STEP);
            }
            assert!(bodies.iter().all(|b| b.resting));
        };
        settle(&mut scene, &mut bodies, &world);
        let y = bodies[0].center.y;
        assert!((bodies[1].center.y - y - voxel_size()).abs() < 0.003);
        world.set(floor, Material::Air);
        settle(&mut scene, &mut bodies, &world);
        assert!((bodies[0].center.y - y + 10. * voxel_size()).abs() < 0.003);
        assert!((bodies[1].center.y - bodies[0].center.y - voxel_size()).abs() < 0.003);
        let bottom = bodies.remove(0).center.y;
        settle(&mut scene, &mut bodies, &world);
        assert!((bodies[0].center.y - bottom).abs() < 0.003);
    }
    #[test]
    #[ignore = "deterministic CPU physics/occupied walking stress profile"]
    fn settled_and_moving_voxel_groups_with_a_walker() {
        use std::time::Instant;
        let edge = voxel_size();
        for (count, awake) in [(128, 32), (1024, 64)] {
            let mut world = World::new(7);
            let anchor = Cell {
                x: -1200,
                y: 520,
                z: -400,
            };
            let stone = |i: usize, raised: i64| {
                let pivot = Cell {
                    x: anchor.x + ((i % 32) as i64) * 5,
                    y: anchor.y + 2 + raised,
                    z: anchor.z + ((i / 32) as i64) * 5,
                };
                let mut voxels = Vec::new();
                for y in 0..2 {
                    for x in 0..2 {
                        for z in 0..2 {
                            voxels.push(PlantVoxel {
                                cell: Cell {
                                    x: pivot.x + x,
                                    y: pivot.y + y,
                                    z: pivot.z + z,
                                },
                                material: Material::Stone,
                                color: Material::Stone.color(),
                            });
                        }
                    }
                }
                FallingBody::new(
                    DetachedVoxelBody {
                        pivot,
                        module: None,
                        voxels,
                    },
                    Vec3::ZERO,
                    7,
                )
            };
            let mut bodies: Vec<_> = (0..count).map(|i| stone(i, 0)).collect();
            world.set_batch((0..count).flat_map(|i| {
                (0..2).flat_map(move |x| {
                    (0..2).map(move |z| {
                        (
                            Cell {
                                x: anchor.x + (i % 32) as i64 * 5 + x,
                                y: anchor.y,
                                z: anchor.z + (i / 32) as i64 * 5 + z,
                            },
                            Material::Soil,
                        )
                    })
                })
            }));
            let mut scene = SettledBodies::default();
            for _ in 0..120 {
                scene.advance(&mut bodies, &world, STEP);
            }
            assert!(bodies.iter().all(|b| b.resting));
            let mut walker = crate::walking::WalkingCamera::default();
            let mut eye = DVec3::from_array(anchor.center_m())
                + DVec3::Y * (crate::walking::EYE_HEIGHT + 4. * edge);
            for phase in ["settled", "mixed"] {
                if phase == "mixed" {
                    bodies.extend((0..awake).map(|i| {
                        let mut b = stone(i, 80);
                        // Opposing rows make contact at staggered times.
                        let speed = 0.18 + 0.045 * (i / 2) as f32;
                        b.velocity.x = if i % 2 == 0 { speed } else { -speed };
                        b
                    }));
                }
                let mut times = Vec::new();
                let mut walking = Vec::new();
                let mut occupied = 0;
                let steps = if phase == "settled" { 600 } else { 74 };
                for j in 0..steps {
                    let start = Instant::now();
                    scene.advance(&mut bodies, &world, STEP);
                    let t = start.elapsed().as_secs_f64() * 1e3;
                    let start = Instant::now();
                    // Walk back and forth across supporting native blocks.
                    let line = if j % 80 < 40 { 0.35 } else { -0.35 };
                    let mut active = scene.active_walk(&bodies);
                    eye = DVec3::from_array(walker.advance_presented_sampled(
                        eye.to_array(),
                        [line, 0.],
                        false,
                        f64::from(STEP),
                        false,
                        |c| {
                            if let Some(m) = scene.walking_material(&bodies, c)
                                .or_else(|| active.as_mut().and_then(|sample| sample(c)))
                            {
                                occupied += 1;
                                m
                            } else {
                                world.blocking_material(c)
                            }
                        },
                    ));
                    walking.push(start.elapsed().as_secs_f64() * 1e3);
                    times.push(t);
                }
                times.sort_by(f64::total_cmp);
                walking.sort_by(f64::total_cmp);
                let i = times.len() * 95 / 100;
                eprintln!("{count} settled groups, {} falling, {phase}: physics p50/p95 {:.4}/{:.4} ms, walking p50/p95 {:.4}/{:.4} ms, {occupied} occupied collision queries",bodies.iter().filter(|b|!b.resting).count(),times[times.len()/2],times[i],walking[walking.len()/2],walking[i]);
                assert!(occupied > 0);
                if phase == "mixed" {
                    assert_eq!(bodies.iter().filter(|b| !b.resting).count(), awake);
                    assert!(
                        bodies[count..].iter().all(|b| b.velocity.x.abs() < 0.12),
                        "opposing airborne rows must exchange momentum"
                    );
                }
            }
        }
    }
}
