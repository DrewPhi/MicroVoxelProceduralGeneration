//! Free aircraft fragments all query the same immutable rock poses.
//! Gather the moving starts once. The usual buckets still handle sleepers.
use super::*;

pub(crate) struct Sweeps<'a> {
    scene: &'a SettledBodies,
    bodies: &'a [FallingBody],
    paths: Vec<(usize, Pose, DVec3, f32)>,
    tracked: Vec<bool>,
    other: Vec<usize>,
}

impl SettledBodies {
    pub(crate) fn actor_sweeps<'a>(&'a self, bodies: &'a [FallingBody], queries: usize) -> Sweeps<'a> {
        let mut pass = Sweeps {
            scene: self,
            bodies,
            paths: Vec::new(),
            tracked: Vec::new(),
            other: Vec::new(),
        };
        if queries < 4 || self.starts.len() < 32 || bodies.len() > 4096 || self.split_timber {
            return pass;
        }
        pass.tracked.resize(bodies.len(), false);
        pass.paths.reserve(self.starts.len());
        for &(i, id, start) in &self.starts {
            let Some(b) = bodies.get(i).filter(|b| b.id == id) else {
                continue;
            };
            // Repeated wakeups can record several sweeps for one slot.
            // Keep the ordinary stable merge and tie rules in that case.
            if pass.tracked[i] {
                pass.paths.clear();
                return pass;
            }
            pass.tracked[i] = true;
            pass.paths.push((i, start, b.center, b.radius));
        }
        // Recently awakened or appended pieces can have just an endpoint.
        let awake = self.awake.iter().map(|t| t.index);
        pass.other.extend(
            awake
                .chain(self.ids.len()..bodies.len())
                .filter(|&i| pass.tracked.get(i) == Some(&false)),
        );
        pass
    }
}

impl Sweeps<'_> {
    pub(crate) fn candidates(&self, start: DVec3, end: DVec3, radius: f32) -> Vec<(usize, Pose)> {
        let reach = radius + (end - start).length() as f32 * 0.5;
        if self.paths.is_empty() || reach > 64. {
            return self.scene.swept_candidates(self.bodies, start, end, radius);
        }

        // A tracked start takes precedence over the endpoint, even if
        // only the latter intersects. Evaluate the relative sweep once.
        let mut found: Vec<_> = self
            .paths
            .iter()
            .filter_map(|&(i, old, center, r)| {
                sweep::reaches(start - old.center, end - center, f64::from(radius + r)).then_some((i, old))
            })
            .collect();
        let mid = (start + end) * 0.5;
        let mut endpoint = |&i: &usize| {
            let Some(b) = self.bodies.get(i) else { return };
            if !self.tracked[i]
                && mid.distance_squared(b.center) < f64::from((b.radius + reach).powi(2))
                && sweep::reaches(start - b.center, end - b.center, f64::from(radius + b.radius))
            {
                found.push((i, moving::State::from_body(b).pose()));
            }
        };
        for key in SettledBodies::buckets(mid, reach) {
            if let Some(ids) = self.scene.buckets.get(&key) {
                ids.iter().for_each(&mut endpoint);
            }
        }
        self.other.iter().for_each(endpoint);
        // All remaining duplicates are identical static snapshots.
        found.sort_unstable_by_key(|&(i, _)| i);
        found.dedup_by_key(|(i, _)| *i);
        found
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use frontier_world::{tree_felling::DetachedVoxelBody, vegetation::PlantVoxel};

    fn pile() -> (SettledBodies, Vec<FallingBody>) {
        let stone = FallingBody::new(
            DetachedVoxelBody {
                pivot: Cell::default(),
                module: None,
                voxels: vec![PlantVoxel {
                    cell: Cell::default(),
                    material: Material::Stone,
                    color: Material::Stone.color(),
                }],
            },
            Vec3::ZERO,
            44,
        );
        let mut bodies = vec![stone; 287];
        let mut scene = SettledBodies::default();
        for (i, b) in bodies.iter_mut().enumerate() {
            b.id = (i + 1) as u64;
            b.center = DVec3::new(
                (i % 17) as f64 * 0.25 - 2.,
                (i % 5) as f64 * 0.1,
                (i / 17) as f64 * 0.25 - 2.,
            );
            if i >= 281 {
                continue;
            }
            scene.ids.push(b.id);
            if i % 3 == 0 {
                let before = moving::State::from_body(b);
                scene.awake.push(moving::Travel::new(i, before, b));
                if i != 0 {
                    let old = Pose {
                        center: b.center + DVec3::Z * 0.35,
                        orientation: Quat::from_rotation_z(0.2),
                    };
                    scene.starts.push((i, b.id, old));
                }
            } else {
                b.resting = true;
                scene.update(i, b.center, b.radius, true);
            }
        }
        scene.starts.reverse();
        (scene, bodies)
    }

    #[test]
    fn batched_actor_queries_preserve_starts_and_sorted_stationary_slots() {
        let (mut scene, bodies) = pile();
        let crossing = Pose {
            center: DVec3::new(-6., 0., 0.),
            orientation: Quat::IDENTITY,
        };
        scene.starts.push((0, bodies[0].id, crossing));
        scene.starts.push((1, 99_999, crossing));
        // One actor moves through the rock's endpoint, but both sweeps
        // progress in parallel. Retain its original start on a miss.
        let after = bodies[3].center;
        let pass = scene.actor_sweeps(&bodies, 44);
        assert!(!pass
            .candidates(after, after - DVec3::Z * 0.35, 0.01)
            .iter()
            .any(|&(i, _)| i == 3));
        assert!(!pass.paths.is_empty());
        let same = |v: Vec<(usize, Pose)>| {
            v.into_iter()
                .map(|(i, p)| (i, p.center, p.orientation))
                .collect::<Vec<_>>()
        };
        let mid = (crossing.center + bodies[0].center) * 0.5;
        assert!(pass
            .candidates(mid, mid, 0.02)
            .iter()
            .any(|&(i, p)| i == 0 && p.center == crossing.center));
        for a in [mid, bodies[0].center, DVec3::ZERO, DVec3::X * 2.] {
            for b in [a, DVec3::ZERO, -a] {
                for r in [0.03, 0.15, 1.5, 70.] {
                    assert_eq!(
                        same(pass.candidates(a, b, r)),
                        same(scene.swept_candidates(&bodies, a, b, r))
                    );
                }
            }
        }
        assert!(scene.actor_sweeps(&bodies, 1).paths.is_empty());
        scene.starts.push((0, bodies[0].id, crossing));
        assert!(scene.actor_sweeps(&bodies, 44).paths.is_empty());
    }

    #[test]
    #[ignore = "Earth hangar workload, compare repeated and batched broad queries"]
    fn earth_hangar_wreckage_candidates_in_dense_pile() {
        let (scene, bodies) = pile();
        let mut elapsed = [0u128; 2];
        let mut counts = [0usize; 2];
        for frame in 0..48 {
            for k in [frame % 2, (frame + 1) % 2] {
                let start = std::time::Instant::now();
                let pass = scene.actor_sweeps(&bodies, if k == 0 { 1 } else { 44 });
                for i in 0..44 {
                    let x = (i % 8) as f64 * 0.37 - 1.4;
                    let z = (i / 8) as f64 * 0.47 - 1.;
                    let p = DVec3::new(x, frame as f64 / 90., z);
                    let radius = if i < 9 { 1.5 } else { 0.04 };
                    let hits = pass.candidates(p, p - DVec3::Y * 0.05, radius);
                    counts[k] += std::hint::black_box(hits).len();
                }
                elapsed[k] += start.elapsed().as_nanos();
            }
        }
        assert_eq!(counts[0], counts[1]);
        assert!(counts[1] > 0);
        eprintln!(
            "wreckage queries parts=44 rocks=287 steps=48 gathered={} \
             original_us_per_step={:.2} batched_us_per_step={:.2}",
            counts[1],
            elapsed[0] as f64 / 48000.,
            elapsed[1] as f64 / 48000.,
        );
    }
}
