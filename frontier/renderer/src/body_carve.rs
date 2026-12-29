//! A local subtractive tool follows the struck model as it moves. Its worker
//! reads immutable geometry only. Replacing a body invalidates the stroke.
use super::*;

pub(super) fn inherit_motion(parent: &FallingBody, pieces: &mut [FallingBody]) {
    for piece in pieces {
        let arm = parent.rotation * (piece.center_local - parent.center_local);
        piece.center = parent.center + arm.as_dvec3();
        piece.rotation = parent.rotation;
        piece.angular = parent.angular;
        piece.velocity = parent.velocity + parent.angular.cross(arm);
        piece.pigment_frame = parent.pigment_frame;
        piece.clock = parent.clock;
        piece.timeline = parent.timeline;
    }
}

enum ResultSet {
    Inline(Vec<FallingBody>),
    Worker(JoinHandle<Vec<FallingBody>>),
}

pub(crate) struct Carve {
    owner: u64,
    source: Source,
    count: usize,
    result: ResultSet,
}

impl Carve {
    pub(crate) fn start(parent: &FallingBody, bounds: [Cell; 2]) -> Result<Self, &'static str> {
        let [lo, hi] = bounds;
        let mut cut = HashSet::new();
        for x in lo.x..=hi.x {
            for y in lo.y..=hi.y {
                for z in lo.z..=hi.z {
                    let at = coord(Cell { x, y, z });
                    if parent.word(at) != 0 {
                        cut.insert(at);
                    }
                }
            }
        }
        if cut.is_empty() {
            return Err("No occupied voxels in reach");
        }
        let count = cut.len();
        let source = Source::read(parent);
        let result = if source.stone.is_some() || source.grids.cells.len() > 2048 {
            let work = Source::read(parent);
            ResultSet::Worker(
                thread::Builder::new()
                    .name("frontier-carve".into())
                    .spawn(move || {
                        let mut pieces = work.rebuild(None, Some(&cut));
                        FallingBody::share_payloads(&mut pieces);
                        pieces
                    })
                    .map_err(|_| "Couldn't start the cutter")?,
            )
        } else {
            ResultSet::Inline(source.rebuild(None, Some(&cut)))
        };
        Ok(Self {
            owner: parent.id,
            source,
            count,
            result,
        })
    }

    pub(crate) fn count(&self) -> usize {
        self.count
    }

    pub(crate) fn ready(&self) -> bool {
        match &self.result {
            ResultSet::Inline(_) => true,
            ResultSet::Worker(w) => w.is_finished(),
        }
    }

    pub(crate) fn commit(
        self,
        bodies: &mut Vec<FallingBody>,
        fractures: &Fractures,
    ) -> Result<usize, &'static str> {
        let mut pieces = match self.result {
            ResultSet::Inline(parts) => parts,
            ResultSet::Worker(w) => w.join().map_err(|_| "Cutter interrupted")?,
        };
        // Contact work may have queued an already priced joint even if
        // the native crack set did not change. Never overwrite that work.
        let changed = "Structure changed during the cut. Aim again.";
        let index = bodies
            .iter()
            .position(|b| b.id == self.owner)
            .ok_or(changed)?;
        let parent = &bodies[index];
        if !Arc::ptr_eq(&self.source.cracks, &parent.cracks)
            || !Arc::ptr_eq(&self.source.grids, &parent.grids)
            || fractures.pending.iter().any(|&(id, _)| id == self.owner)
            || fractures
                .worker
                .as_ref()
                .is_some_and(|job| job.id == self.owner)
        {
            return Err(changed);
        }
        inherit_motion(parent, &mut pieces);
        // The removed volume leaves play with its instantaneous rigid
        // velocity, just as for the native terrain box cut. Its mass isn't
        // reassigned to the survivors or paid out again by a fracture.
        if pieces.is_empty() {
            bodies.remove(index);
        } else {
            let mut parts = pieces.into_iter();
            bodies[index] = parts.next().unwrap();
            bodies.extend(parts);
        }
        Ok(self.count)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn beam() -> FallingBody {
        let voxels = (-10..=10)
            .map(|x| PlantVoxel {
                cell: Cell { x, y: 0, z: 0 },
                material: Material::Wood,
                color: [0.12, 0.25, 0.99],
            })
            .collect();
        FallingBody::new(
            DetachedVoxelBody {
                pivot: Cell::default(),
                voxels,
                module: None,
            },
            Vec3::ZERO,
            0,
        )
    }

    #[test]
    fn cut_takes_the_latest_spin_and_each_surviving_voxel_once() {
        let mut bodies = vec![beam()];
        let cut = Carve::start(&bodies[0], [Cell::default(); 2]).unwrap();
        bodies[0].rotation = Quat::from_rotation_y(0.73);
        bodies[0].angular = Vec3::new(1., 2., -3.);
        bodies[0].center += DVec3::new(100., -4., 25.);
        bodies[0].velocity = Vec3::new(5., 7., 9.);
        let before: Vec<_> = (-10..=10)
            .filter(|&x| x != 0)
            .map(|x| {
                let p = Cell { x, y: 0, z: 0 };
                let center = bodies[0].face_pose(p).0;
                (
                    p,
                    center,
                    bodies[0].world_velocity(center),
                    bodies[0].word(coord(p)),
                )
            })
            .collect();
        let pending = Fractures::default();
        assert_eq!(cut.commit(&mut bodies, &pending), Ok(1));
        assert_eq!(bodies.len(), 2);
        assert_eq!(bodies.iter().map(|b| b.native_cells()).sum::<usize>(), 20);
        for (p, center, velocity, word) in before {
            let mut owners = bodies.iter().filter(|b| b.local_material(p).is_some());
            let body = owners.next().unwrap();
            assert!(owners.next().is_none());
            assert_eq!(word, body.word(coord(p)));
            assert!(body.face_pose(p).0.distance(center) < 1e-6);
            assert!(body.world_velocity(center).distance(velocity) < 1e-5);
        }
    }

    #[test]
    fn stale_carve_is_atomic_then_end_trim_and_full_removal_are_distinct() {
        let mut bodies = vec![beam()];
        let cut = Carve::start(&bodies[0], [Cell::default(); 2]).unwrap();
        let pending = Fractures::default();
        let last = Cell {
            x: 10,
            ..Default::default()
        };
        bodies[0].inherit_face([Cell { x: 9, ..last }, last]);
        assert!(cut.commit(&mut bodies, &pending).is_err());
        assert_eq!(bodies[0].native_cells(), 21);
        Carve::start(&bodies[0], [last; 2])
            .unwrap()
            .commit(&mut bodies, &pending)
            .unwrap();
        assert_eq!(bodies.len(), 1);
        assert_eq!(bodies[0].native_cells(), 20);
        assert!(bodies[0].cracks.is_empty());
        let all = [Cell { x: -10, ..last }, last];
        Carve::start(&bodies[0], all)
            .unwrap()
            .commit(&mut bodies, &pending)
            .unwrap();
        assert!(bodies.is_empty());
    }
}
