//! A blast is measured in the immutable cell frame at detonation. Walk
//! the actual owner geometry, never the empty cube surrounding a large cut.
//! Counts are applied only when the original owner is successfully replaced.
use super::*;
use std::sync::Mutex;

type Counts = [u64; Material::ALL.len()];

#[derive(Clone, Default)]
pub(crate) struct Receipt(Arc<Mutex<Counts>>);

impl Receipt {
    pub(crate) fn counts(&self) -> Counts {
        *self.0.lock().unwrap()
    }

    pub(super) fn record(&self, exported: Counts) {
        let mut out = self.0.lock().unwrap();
        for (sum, n) in out.iter_mut().zip(exported) {
            *sum += n;
        }
    }
}

#[derive(Clone)]
pub(super) struct Volume {
    center: DVec3,
    squared: f64,
    pub(super) receipt: Receipt,
}

impl Fractures {
    pub(crate) fn carve_ball(
        &mut self,
        bodies: &[FallingBody],
        center: Cell,
        squared: i64,
        receipt: &Receipt,
    ) {
        let origin = DVec3::from_array(center.center_m());
        let r2 = squared as f64;
        let edge = voxel_size();
        for b in bodies {
            // Use a local-space AABB over all material including leaves.
            // A sphere is invariant under rotation. Compute the transform
            // once per owner, before the body can move to its next pose.
            let (pivot, q) = b.model_pose();
            let mut c = (q.as_dquat().normalize().conjugate() * (origin - pivot)) / edge;
            if !c.is_finite() {
                continue;
            }
            // Subtracting the native center after a large translation can
            // lose a few bits. Recover exact lattice tangencies only at
            // integral centers, within 1e-8 cells.
            if (c - c.round()).abs().max_element() < 1e-8 {
                c = c.round();
            }
            let (_, lo, hi) = b.contact_grid();
            if c.distance_squared(c.clamp(lo.as_dvec3(), hi.as_dvec3())) > r2 {
                continue;
            }
            let cuts = self.volumes.entry(b.id).or_default();
            cuts.push(Volume {
                center: c,
                squared: r2,
                receipt: receipt.clone(),
            });
            if cuts.len() == 1 && self.worker.as_ref().is_none_or(|job| job.id != b.id) {
                self.enqueue(b.id);
            }
        }
    }
}

impl Source {
    pub(super) fn prepare_with_volumes(
        &self,
        joint: Option<rock_runs::Joint>,
        cuts: &[Volume],
    ) -> Prepared {
        if cuts.is_empty() {
            return self.prepare(joint);
        }
        let (mut pieces, counts) = if let Some(spans) = &self.stone {
            let spheres: Vec<_> = cuts.iter().map(|v| (v.center, v.squared)).collect();
            rock_runs::carve_spheres(spans, &self.cracks, self.direction, &spheres)
        } else {
            let mut counts = vec![[0; Material::ALL.len()]; cuts.len()];
            let mut removed = HashSet::new();
            for grid in &self.grids.grid {
                let (low, [nx, ny, nz, offset]) = grid.block();
                let high = low + IVec3::new(nx as i32, ny as i32, nz as i32) - IVec3::ONE;
                let mut lo = high + IVec3::ONE;
                let mut hi = low - IVec3::ONE;
                for v in cuts {
                    let r = v.squared.sqrt();
                    lo = lo.min((v.center - DVec3::splat(r)).floor().as_ivec3());
                    hi = hi.max((v.center + DVec3::splat(r)).ceil().as_ivec3());
                }
                lo = lo.max(low);
                hi = hi.min(high);
                for z in lo.z..=hi.z {
                    for y in lo.y..=hi.y {
                        let row = offset + nx * ((y - low.y) as u32 + ny * (z - low.z) as u32);
                        for x in lo.x..=hi.x {
                            let p = IVec3::new(x, y, z);
                            let word = self.grids.cells[(row + (x - low.x) as u32) as usize];
                            if word == 0 {
                                continue;
                            }
                            if let Some(i) = cuts
                                .iter()
                                .position(|v| v.center.distance_squared(p.as_dvec3()) <= v.squared)
                            {
                                counts[i][(word >> 24) as usize] += 1;
                                removed.insert(p);
                            }
                        }
                    }
                }
            }
            if removed.is_empty() {
                return self.prepare(joint);
            }
            (self.rebuild(None, Some(&removed)), counts)
        };
        if counts.iter().flatten().all(|&n| n == 0) {
            return self.prepare(joint);
        }
        FallingBody::share_payloads(&mut pieces);
        // A real hole invalidates any proposal to break the old section.
        // Existing native cracks still split surviving connected regions.
        Prepared {
            pieces,
            joint: None,
            exports: counts,
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;

    fn beam(n: i64) -> FallingBody {
        FallingBody::new(
            DetachedVoxelBody {
                pivot: Cell::default(),
                module: None,
                voxels: (-n..=n)
                    .map(|x| PlantVoxel {
                        cell: Cell {
                            x,
                            ..Cell::default()
                        },
                        material: if x < 0 {
                            Material::Wood
                        } else {
                            Material::Stone
                        },
                        color: [0.18, 0.33, 0.49],
                    })
                    .collect(),
            },
            Vec3::ZERO,
            12,
        )
    }

    #[test]
    fn rotating_owners_use_detonation_positions_but_latest_motion_and_keep_native_appearance() {
        let root = Cell {
            x: -3_999_901,
            y: 17,
            z: 2_400_133,
        };
        let mut bodies = vec![beam(9)];
        let origin = DVec3::from_array(root.center_m());
        // Local X maps to world Y. Aim two cells up the beam.
        bodies[0].set_model_pose(origin, Quat::from_rotation_z(std::f32::consts::FRAC_PI_2));
        bodies[0].pigment_frame = Some(([42, 7, -1], u32::MAX));
        let mut jobs = Fractures::default();
        let receipt = Receipt::default();
        jobs.carve_ball(
            &bodies,
            Cell {
                y: root.y + 2,
                ..root
            },
            4,
            &receipt,
        );
        assert!(jobs.active());
        assert_eq!(receipt.counts().iter().sum::<u64>(), 0);
        bodies[0].set_model_pose(origin + DVec3::X * 3., Quat::from_rotation_z(0.4));
        bodies[0].angular = Vec3::new(-0.5, 3., 5.);
        bodies[0].velocity = Vec3::new(2., 3., -1.);
        let parent = bodies[0].clone();
        jobs.finish(&mut bodies);
        assert!(!jobs.active());
        assert_eq!(bodies.len(), 2);
        assert_eq!(receipt.counts()[Material::Stone as usize], 5);
        assert_eq!(receipt.counts()[Material::Wood as usize], 0);
        for x in -9..=9 {
            let p = Cell {
                x,
                ..Cell::default()
            };
            let owners: Vec<_> = bodies
                .iter()
                .filter(|b| b.local_material(p).is_some())
                .collect();
            if (0..=4).contains(&x) {
                assert!(owners.is_empty());
                continue;
            }
            assert_eq!(owners.len(), 1);
            let b = owners[0];
            assert_eq!(b.pigment_frame, parent.pigment_frame);
            assert_eq!(b.word(coord(p)), parent.word(coord(p)));
            let at = parent.face_pose(p).0;
            assert!(b.face_pose(p).0.distance(at) < 1e-6);
            assert!(b.world_velocity(at).distance(parent.world_velocity(at)) < 1e-5);
        }
    }

    #[test]
    fn overlapping_charges_supersede_an_older_worker_and_export_each_cell_once() {
        let mut bodies = vec![beam(1300)];
        assert!(bodies[0].grids.cells.len() > 2048);
        let mut jobs = Fractures::default();
        let a = Receipt::default();
        let b = Receipt::default();
        let root = Cell::default();
        bodies[0].set_model_pose(DVec3::from_array(root.center_m()), Quat::IDENTITY);
        jobs.carve_ball(&bodies, root, 16, &a);
        assert!(!jobs.drive(&mut bodies, false));
        assert!(jobs.worker.is_some());
        jobs.carve_ball(&bodies, Cell { x: 3, ..root }, 16, &b);
        jobs.finish(&mut bodies);
        assert_eq!(a.counts().iter().sum::<u64>(), 9);
        assert_eq!(b.counts().iter().sum::<u64>(), 3);
        assert_eq!(
            bodies.iter().map(FallingBody::native_cells).sum::<usize>(),
            2601 - 12
        );
        assert!(jobs.volumes.is_empty());
        let all = Receipt::default();
        jobs.carve_ball(&bodies, root, 2000 * 2000, &all);
        jobs.finish(&mut bodies);
        assert!(bodies.is_empty() && jobs.volumes.is_empty());
        assert_eq!(all.counts().iter().sum::<u64>(), 2601 - 12);
    }

    #[test]
    fn grazing_an_empty_corner_neither_creates_an_owner_nor_consumes_an_id() {
        let origin = Cell::default();
        let mut b = beam(10);
        b.set_model_pose(DVec3::from_array(origin.center_m()), Quat::IDENTITY);
        let id = b.id;
        let mut bodies = vec![b];
        let mut jobs = Fractures::default();
        let receipt = Receipt::default();
        jobs.carve_ball(&bodies, Cell { y: 2, ..origin }, 1, &receipt);
        jobs.finish(&mut bodies);
        assert_eq!(bodies[0].id, id);
        assert_eq!(receipt.counts().iter().sum::<u64>(), 0);
    }
}
