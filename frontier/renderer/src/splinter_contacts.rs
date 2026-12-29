//! Overloaded standalone timber. A worker can collide against published
//! supports, but must never feed an old trunk pose back into the main clock.
use super::*;

#[derive(Default)]
pub(super) struct Scene {
    targets: Vec<FallingBody>,
    wake: Option<(DVec3, DVec3)>,
    previous: HashMap<u64, moving::State>,
    buckets: HashMap<[i64; 3], Vec<usize>>,
    broad: Vec<usize>,
    sweeps: Vec<(DVec3, DVec3)>,
    motion: Vec<(usize, Pose, Pose)>,
}

// Only voxel grids, sparse address tables and pose are needed by the DDA.
// Do not copy hydraulic pressure faces, native probe clouds or GPU payloads.
fn collider_snapshot(body: &FallingBody) -> FallingBody {
    FallingBody {
        pigment_frame: body.pigment_frame,
        stone: body.stone.clone(),
        immersion: Immersion {
            hydro: Default::default(),
            pockets: None,
            samples: Vec::new(),
            cache: Vec::new(),
            revision: None,
            volume: 0.,
        },
        id: body.id,
        grids: body.grids.clone(),
        upload: None,
        cracks: body.cracks.clone(),
        mass: body.mass,
        center_local: body.center_local,
        center: body.center,
        radius: body.radius,
        local_box: body.local_box,
        solid_box: body.solid_box,
        splinter: false,
        direction: body.direction,
        rotation: body.rotation,
        angular: body.angular,
        velocity: body.velocity,
        inertia: body.inertia,
        probes: Vec::new(),
        pair_probes: Vec::new(),
        unprobed: 0,
        overlapping: Vec::new(),
        anchors: Vec::new(),
        resting: body.resting,
        bricks: body.bricks.clone(),
        page_index: body.page_index.clone(),
        revision: body.revision,
        contacts_revision: body.contacts_revision,
        contact_axes: body.contact_axes.clone(),
        #[cfg(test)]
        isolated_cells: Default::default(),
        timeline: Default::default(),
        clock: 0.,
    }
}

fn visit((a, b): (DVec3, DVec3), mut f: impl FnMut([i64; 3])) -> bool {
    // Two-meter buckets. A large slab goes into the separate broad list
    // instead of expanding every bucket in its swept bounding box.
    let lo = (a * 0.5).floor().as_i64vec3();
    let hi = (b * 0.5).floor().as_i64vec3();
    if (0..3).any(|i| hi[i].saturating_sub(lo[i]) >= 10) {
        return false;
    }
    for x in lo.x..=hi.x {
        for y in lo.y..=hi.y {
            for z in lo.z..=hi.z {
                f([x, y, z]);
            }
        }
    }
    true
}

impl SettledBodies {
    pub(crate) fn chip_geometry_matches(&self, bodies: &[FallingBody]) -> bool {
        let mut current = bodies.iter().filter(|b| !b.splinter);
        self.shields.targets.iter().all(|old| {
            current
                .next()
                .is_some_and(|new| old.id == new.id && Arc::ptr_eq(&old.grids, &new.grids))
        }) && current.next().is_none()
    }

    pub(crate) fn touches_moving_support(&self, body: &FallingBody) -> bool {
        let Some((lo, hi)) = self.shields.wake else {
            return false;
        };
        let half = DVec3::splat(f64::from(body.radius) + 0.01);
        (body.center + half).cmpge(lo).all() && (body.center - half).cmple(hi).all()
    }

    pub(crate) fn chip_targets(&mut self, bodies: &[FallingBody]) -> bool {
        self.terrain_only = true;
        let rebuild = !self.chip_geometry_matches(bodies);
        let scene = &mut self.shields;
        scene.previous.clear();
        scene.wake = None;
        if rebuild {
            // Edits can remove a support anywhere. Retain old poses by ID
            // across insertion/removal, but only carry new collision grids.
            scene.previous.extend(
                scene
                    .targets
                    .iter()
                    .map(|b| (b.id, moving::State::from_body(b))),
            );
            scene.targets.clear();
            scene
                .targets
                .extend(bodies.iter().filter(|b| !b.splinter).map(collider_snapshot));
        } else {
            // Pose-only refresh. No grids or hydrodynamic samples copied.
            for (old, new) in scene
                .targets
                .iter_mut()
                .zip(bodies.iter().filter(|b| !b.splinter))
            {
                if old.resting != new.resting || old.world_pose() != new.world_pose() {
                    let before = moving::State::from_body(old);
                    scene.previous.insert(old.id, before);
                    let (a, b) =
                        new.swept_bounds(before.pose(), moving::State::from_body(new).pose());
                    scene.wake = Some(scene.wake.map_or((a, b), |(lo, hi)| (lo.min(a), hi.max(b))));
                    old.center = new.center;
                    old.rotation = new.rotation;
                    old.resting = new.resting;
                    old.contact_axes = new.contact_axes.clone();
                }
                old.velocity = new.velocity;
                old.angular = new.angular;
            }
        }
        if rebuild || scene.wake.is_some() {
            self.epoch = self.epoch.wrapping_add(1);
        }
        rebuild
    }
}

impl Scene {
    pub(super) fn index(&mut self) {
        self.sweeps.clear();
        self.motion.clear();
        self.buckets.clear();
        self.broad.clear();
        for (i, b) in self.targets.iter_mut().enumerate() {
            if b.resting && b.contact_axes.is_none() {
                b.refresh_axes();
            }
            let to = moving::State::from_body(b);
            let from = self.previous.get(&b.id).copied().unwrap_or(to);
            if from != to {
                self.motion.push((i, from.pose(), to.pose()));
            }
            let bounds = b.swept_bounds(from.pose(), to.pose());
            self.sweeps.push(bounds);
            if !visit(bounds, |cell| self.buckets.entry(cell).or_default().push(i)) {
                self.broad.push(i);
            }
        }
    }

    pub(super) fn next(&mut self, step: usize, total: usize) {
        for (index, before, after) in &self.motion {
            let b = &mut self.targets[*index];
            let start = rigid_rotation::interpolate(*before, *after, step as f32 / total as f32);
            let end =
                rigid_rotation::interpolate(*before, *after, (step + 1) as f32 / total as f32);
            b.center = start.center;
            b.rotation = start.orientation;
            self.previous.insert(b.id, moving::State::from_body(b));
            b.center = end.center;
            b.rotation = end.orientation;
        }
    }

    pub(super) fn candidates(&self, body: &FallingBody, reach: f32, found: &mut Vec<usize>) {
        if self.targets.is_empty() {
            return;
        }
        let radius = DVec3::splat(f64::from(reach));
        let bounds = (body.center - radius, body.center + radius);
        if visit(bounds, |key| {
            if let Some(group) = self.buckets.get(&key) {
                found.extend_from_slice(group);
            }
        }) {
            found.extend_from_slice(&self.broad);
            found.sort_unstable();
            found.dedup();
        } else {
            found.extend(0..self.targets.len());
        }
        found.retain(|&i| {
            let (a, b) = self.sweeps[i];
            a.cmple(bounds.1).all() && b.cmpge(bounds.0).all()
        });
    }

    pub(super) fn support(&self, i: usize) -> Option<SolidBody<'_>> {
        let b = &self.targets[i];
        // A trunk can finish falling between two worker publications.
        // Until that last motion has been swept, its final pose cannot
        // serve as a static support for the entire interval.
        let stationary = self.previous.get(&b.id)
            .is_none_or(|from| *from == moving::State::from_body(b));
        (b.resting && stationary).then(|| SolidBody::new(i, b))
    }

    pub(super) fn moving(&self, i: usize) -> Option<(&FallingBody, moving::State)> {
        let b = &self.targets[i];
        let from = self
            .previous
            .get(&b.id)
            .copied()
            .unwrap_or_else(|| moving::State::from_body(b));
        (!b.resting || from != moving::State::from_body(b)).then_some((b, from))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn block(y: i64, material: Material) -> FallingBody {
        let pivot = Cell { x: 100, y, z: 140 };
        FallingBody::new(
            DetachedVoxelBody {
                pivot,
                module: None,
                voxels: vec![PlantVoxel {
                    cell: pivot,
                    material,
                    color: material.color(),
                }],
            },
            Vec3::ZERO,
            7,
        )
    }

    #[test]
    fn last_sweep_before_sleep_still_carries_a_splinter() {
        let world = World::new(7);
        let mut support = block(1000, Material::Stone);
        let mut chips = [block(1000, Material::Wood)];
        let mut solver = SettledBodies::default();
        support.center.x -= 3. * voxel_size();
        solver.chip_targets(std::slice::from_ref(&support));
        support.center.x += 6. * voxel_size();
        support.resting = true;
        solver.chip_targets(std::slice::from_ref(&support));
        solver.advance(&mut chips, &world, STEP * 2.);
        assert!(chips[0].center.x > support.center.x);
        assert_eq!(chips[0].velocity.x, 0.);
        solver.chip_targets(&[support]);
        assert!(solver.shields.support(0).is_some());
    }

    #[test]
    fn timber_worker_lands_on_detached_support_then_wakes_when_removed() {
        let world = World::new(7);
        let mut support = block(1000, Material::Stone);
        support.resting = true;
        let mut chips = [block(1003, Material::Wood)];
        let mut solver = SettledBodies::default();
        assert!(solver.chip_targets(std::slice::from_ref(&support)));
        for _ in 0..90 {
            solver.advance(&mut chips, &world, STEP);
        }
        assert!(chips[0].resting);
        let y = chips[0].center.y;
        assert!((y - support.center.y - voxel_size()).abs() < 0.003);
        assert!(solver.chip_targets(&[]));
        solver.advance(&mut chips, &world, STEP);
        assert!(!chips[0].resting && chips[0].center.y < y);
    }
}
