//! Swept collision between the detached native world and a free wreck.
//! A bounds query selects work only. SAT tests real occupied cells.
use super::*;
use crate::{
    falling_body::{contacts::SettledBodies, sweep, FallingBody},

};
use glam::Mat4;

#[path = "wreckage_broad.rs"]
mod broad;

/// One rigid part of a detached airframe. Positions already include its
/// joint displacement and wing flex. Rebuilt with the shape on every split
/// and checkpoint restore, including the exclusion of ejected cells.
#[derive(Debug, PartialEq)]
pub(crate) struct CellGroup {
    rotation: Quat,
    edge: Vec3,
    points: Box<[Vec3]>,
    index: broad::Index,
    radius: f32,
}
impl CellGroup {
    pub(crate) fn new(joint: Mat4, edge: f32, centers: &[Vec3]) -> Option<Self> {
        let frame = Mat3::from_mat4(joint);
        let [x, y, z] = [frame.x_axis, frame.y_axis, frame.z_axis];
        let scale = Vec3::new(x.length(), y.length(), z.length());
        if scale.min_element() < 1e-6 || !scale.is_finite() || centers.is_empty() {
            return None;
        }
        let axes = Mat3::from_cols(x / scale.x, y / scale.y, z / scale.z);
        // Only orthogonal articulated axes (including compressed struts)
        // describe oriented boxes. Do not invent a volume for a sheared part.
        if (axes.determinant() - 1.).abs() > 1e-5 {
            return None;
        }
        let rotation = Quat::from_mat3(&axes).normalize();
        let edge = scale * edge;
        let radius = centers
            .iter()
            .map(|p| p.length_squared())
            .fold(0., f32::max)
            .sqrt()
            + edge.length() * 0.5;
        let points: Box<[_]> = centers.iter().map(|p| rotation.conjugate() * *p).collect();
        let index = broad::Index::new(&points);
        Some(Self { rotation, edge, radius, points, index })
    }
}

impl Fragment {
    /// Query the same posed, occupied cells as wreckage contacts. A
    /// detached aircraft can have holes and separately scaled parts.
    pub(crate) fn any_contact_group(
        &self, mut test: impl FnMut(Pose, Vec3, &[Vec3], f32) -> bool,
    ) -> bool {
        if self.source.is_none() && self.shape.collision_points.is_empty() {
            return test(self.pose, self.shape.size, &[Vec3::ZERO], self.shape.size.length() * 0.5);
        }
        self.shape.collision_points.iter().any(|group| {
            let pose = Pose {
                center: self.pose.center,
                orientation: (self.pose.orientation * group.rotation).normalize(),
            };
            test(pose, group.edge, &group.points, group.radius)
        })
    }

    fn pair_contact(&self, body: &FallingBody) -> Option<(DVec3, DVec3, f32)> {
        self.overlap::<true>(&sweep::Candidate::new(body))
    }

    fn overlap<const CULL: bool>(
        &self, rock: &sweep::Candidate<'_>,
    ) -> Option<(DVec3, DVec3, f32)> {
        self.overlap_in::<CULL>(rock, u64::MAX)
    }

    fn overlap_in<const CULL: bool>(
        &self, rock: &sweep::Candidate<'_>, endpoints: u64,
    ) -> Option<(DVec3, DVec3, f32)> {
        let body = rock.body;
        if self.source.is_none() && self.shape.collision_points.is_empty() {
            // Single ejected cell. Scene never owns mining chip templates.
            return body.lattice_overlap_depth(
                self.pose,
                self.shape.size,
                std::iter::once(Vec3::ZERO),
            );
        }
        let (center, orientation) = body.world_pose();
        let rest = Pose { center, orientation };
        self.shape
            .collision_points
            .iter()
            .enumerate()
            .filter_map(|(i, group)| {
                if endpoints & (1u64 << i.min(63)) == 0 { return None; }
                let pose = Pose {
                    center: self.pose.center,
                    orientation: (self.pose.orientation * group.rotation).normalize(),
                };
                let mut points = group.candidates::<CULL>(body, rest, pose, pose).peekable();
                points.peek()?;
                let cells = if CULL { rock.lattice() } else { sweep::Lattice::raw(body) };
                cells.overlap_depth(pose, group.edge, points)
            })
            .max_by(|a, b| a.2.total_cmp(&b.2))
    }

    fn first_hit(&self, body: &FallingBody, from: Pose, old: Pose) -> Option<sweep::Hit> {
        self.first_in::<true>(&sweep::Candidate::new(body), from, old)
    }

    fn first_in<const CULL: bool>(
        &self, rock: &sweep::Candidate<'_>, from: Pose, old: Pose,
    ) -> Option<sweep::Hit> {
        let body = rock.body;
        let (center, rotation) = body.world_pose();
        let start = from.center - old.center;
        let end = self.pose.center - center;
        let mut endpoints = u64::MAX;
        if start.distance_squared(end) > 1e-14
            || rotation != old.orientation
            || from.orientation != self.pose.orientation
        {
            let hit = if self.source.is_none() && self.shape.collision_points.is_empty() {
                sweep::lattice(
                    body,
                    from,
                    self.pose,
                    old,
                    self.shape.size.length() * 0.5,
                    self.shape.size,
                    std::iter::once(Vec3::ZERO),
                )
            } else {
                // A swept window covers its endpoint too. Revisit only
                // groups that could contain cells there. Any groups past
                // 63 share a conservative bit, preserving source order.
                if CULL { endpoints = 0; }
                self.shape
                    .collision_points
                    .iter()
                    .enumerate()
                    .filter_map(|(i, group)| {
                        let bit = 1u64 << i.min(63);
                        let reach = group.radius + body.contact_radius();
                        let guard = body.contact_roundoff(
                            old.orientation, start.as_vec3(), end.as_vec3(), group.radius,
                        );
                        let near_end = end.length_squared() <= f64::from(reach * 1.0001 + guard + 0.003).powi(2);
                        if !sweep::reaches(start, end, f64::from(reach)) {
                            if near_end { endpoints |= bit; }
                            return None;
                        }
                        let local = |pose: Pose| Pose {
                            center: pose.center,
                            orientation: (pose.orientation * group.rotation).normalize(),
                        };
                        let (a, b) = (local(from), local(self.pose));
                        let mut points = group.candidates::<CULL>(body, old, a, b).peekable();
                        points.peek()?;
                        if near_end { endpoints |= bit; }
                        let cells = if CULL { rock.lattice() } else { sweep::Lattice::raw(body) };
                        sweep::lattice_in(cells, a, b, old, group.radius, group.edge, points)
                    })
                    .min_by(|a, b| a.t.total_cmp(&b.t))
            };
            if hit.is_some() || endpoints == 0 {
                return hit;
            }
        }
        self.overlap_in::<CULL>(rock, endpoints)
            .map(|(point, normal, _)| sweep::Hit {
                point,
                normal,
                t: 1.,
            })
    }

    pub(crate) fn node(&self) -> crate::physics::contact::graph::Node {
        let axes = glam::DMat3::from_quat(self.pose.orientation.as_dquat());
        crate::physics::contact::graph::Node {
            id: self.runtime_id,
            center: self.pose.center,
            velocity: self.velocity.as_dvec3(),
            spin: self.angular.as_dvec3(),
            inverse_mass: f64::from(self.shape.mass).recip(),
            inverse_inertia: axes * self.shape.inverse_inertia.as_dmat3() * axes.transpose(),
        }
    }

    #[cfg(test)]
    fn pair_site(&self, point: DVec3) -> crate::physics::contact::Site {
        self.node().site(point)
    }
}

#[path = "actor_contacts.rs"]
mod actors;
#[cfg(test)]
pub(crate) use actors::test_hull;

#[cfg(test)]
mod tests {
    use super::*;
    use frontier_world::{tree_felling::DetachedVoxelBody, vegetation::PlantVoxel, voxel_size};

    fn rock(p: DVec3, velocity: Vec3) -> FallingBody {
        let c = Cell::default();
        let material = Material::Stone;
        let mut b = FallingBody::new(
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
        );
        b.launch(p, Quat::IDENTITY, velocity, Vec3::ZERO);
        b
    }

    fn cube(p: DVec3, velocity: Vec3) -> Fragment {
        Fragment::voxel(
            Pose {
                center: p,
                orientation: Quat::IDENTITY,
            },
            velocity,
            Vec3::ZERO,
            voxel_size() as f32,
            1.25,
            [1.; 3],
        )
    }

    #[test]
    fn moving_and_parked_wreckage_exchange_one_point_impulse_with_native_stones() {
        if !crate::physics::enabled() {
            return;
        }
        let origin = DVec3::new(6000., 93., -6000.);
        for parked in [false, true] {
            let mut scene = Scene::interactive();
            let (v, w) = if parked {
                (Vec3::ZERO, Vec3::new(4., 1., 0.))
            } else {
                (Vec3::new(-4., -1., 0.), Vec3::ZERO)
            };
            let mut part = cube(origin + DVec3::new(0.88, 0.12, 0.) * voxel_size(), v);
            if parked {
                part.sleep = 1.2;
            }
            scene.bodies.push(part);
            let mut bodies = [rock(origin, w)];
            let (point, _, _) = scene.bodies[0].pair_contact(&bodies[0]).unwrap();
            let measure = |part: &Fragment, b: &FallingBody| {
                let a = part.pair_site(point);
                let r = b.contact_site(point);
                let va = part.velocity.as_dvec3();
                let vr = b.world_velocity(origin).as_dvec3();
                let pa = va / a.inverse_mass;
                let pr = vr / r.inverse_mass;
                let wa = part.angular.as_dvec3();
                let spin = |axis: DVec3| b.world_velocity(origin + axis).as_dvec3() - vr;
                let wr = (DVec3::X.cross(spin(DVec3::X))
                    + DVec3::Y.cross(spin(DVec3::Y))
                    + DVec3::Z.cross(spin(DVec3::Z)))
                    * 0.5;
                let la = a.inverse_inertia.inverse() * wa;
                let lr = r.inverse_inertia.inverse() * wr;
                (
                    pa + pr,
                    la + lr - a.arm.cross(pa) - r.arm.cross(pr),
                    0.5 * (pa.dot(va) + pr.dot(vr) + la.dot(wa) + lr.dot(wr)),
                )
            };
            let before = measure(&scene.bodies[0], &bodies[0]);
            scene.resolve_actors(&mut bodies, &mut SettledBodies::default(), None);
            let after = measure(&scene.bodies[0], &bodies[0]);
            assert!(scene.pair_loss_j > 0.);
            assert_eq!(scene.bodies[0].sleep, 0.);
            assert!(!bodies[0].sleeping());
            assert!(before.0.distance(after.0) < 1e-5);
            assert!(before.1.distance(after.1) < 1e-5);
            assert!((before.2 - after.2 - scene.pair_loss_j).abs() < 1e-5);
        }
    }


    #[test]
    fn highlands_clearance_wreckage_windows_match_full_rotating_sweeps() {
        let origin = DVec3::new(-36_220., 120., 11_355.);
        let edge = voxel_size() as f32;
        let joint = Mat4::from_scale_rotation_translation(
            Vec3::new(1., 0.72, 1.), Quat::from_rotation_z(0.25), Vec3::ZERO,
        );
        let mut points = Vec::new();
        for x in -38i32..=38 {
            for z in -5i32..=5 {
                if x.abs() <= 3 && z.abs() <= 3 { continue; }
                points.push(joint.transform_point3(Vec3::new(x as f32, 0., z as f32) * edge));
            }
        }
        let mut part = cube(origin, Vec3::ZERO);
        let group = CellGroup::new(joint, edge, &points).unwrap();
        Arc::get_mut(&mut part.shape).unwrap().collision_points = vec![group].into_boxed_slice();
        let identity = |h: sweep::Hit| (h.t, h.normal, h.point);
        let mut hits = 0;
        let mut misses = 0;
        for (angle, spin) in [
            (0., 0.), (0.022, -0.022), (-0.143, 0.143), (0.48, -0.48),
            (0., 1.25), (0.11, 2.98),
        ] {
            let from = Pose { center: origin, orientation: Quat::from_rotation_y(angle) };
            for x in [-35., 0., 34., 41.] {
                let local = joint.transform_point3(Vec3::X * (x * edge));
                let center = origin + local.as_dvec3();
                let body = rock(center, Vec3::ZERO);
                let old = Pose {
                    center: center + DVec3::Y * 0.37,
                    orientation: Quat::from_rotation_x(spin),
                };
                let candidate = sweep::Candidate::new(&body);
                let full = part.first_in::<false>(&candidate, from, old).map(identity);
                let fast = part.first_in::<true>(&candidate, from, old).map(identity);
                assert_eq!(fast, full);
                assert_eq!(part.overlap::<true>(&candidate), part.overlap::<false>(&candidate));
                hits += usize::from(full.is_some());
                misses += usize::from(full.is_none());
            }
        }
        assert!(hits > 0 && misses > 0);
    }

    #[test]
    fn highlands_clearance_wreckage_sparse_rotating_native_tip_matches_full_sweep() {
        let origin = DVec3::new(-36_220., 120., 11_355.);
        let edge = voxel_size() as f32;
        let joint = Mat4::from_scale_rotation_translation(
            Vec3::new(1., 0.35, 1.), Quat::from_rotation_z(0.56), Vec3::ZERO,
        );
        let mut points = Vec::new();
        for x in -20..=20 {
            for z in -2..=2 {
                points.push(joint.transform_point3(Vec3::new(x as f32, 0., z as f32) * edge));
            }
        }
        let mut part = cube(origin, Vec3::ZERO);
        let group = CellGroup::new(joint, edge, &points).unwrap();
        Arc::get_mut(&mut part.shape).unwrap().collision_points = vec![group].into_boxed_slice();
        let mut body = FallingBody::new(DetachedVoxelBody {
            pivot: Cell::default(), module: None,
            voxels: (-13..=13).map(|z| PlantVoxel {
                cell: Cell { x: 0, y: 0, z }, material: Material::Wood,
                color: Material::Wood.color(),
            }).collect(),
        }, Vec3::ZERO, 7);
        let identity = |h: sweep::Hit| (h.t, h.normal, h.point);
        let mut hits = 0;
        for angle in [-0.31, -0.153, -0.012, 0., 0.14, 0.31] {
            let from = Pose {
                center: origin + DVec3::X * 0.25,
                orientation: Quat::from_rotation_z(angle),
            };
            for lift in [-0.12, 0.02, 0.19] {
                let center = origin + DVec3::new(-0.5, lift - 0.31, 0.8);
                let old = Pose {
                    center: center + DVec3::new(-0.2, 0.24, 0.03),
                    orientation: Quat::from_rotation_x(angle),
                };
                body.launch(center, Quat::IDENTITY, Vec3::NEG_Y, Vec3::ZERO);
                let candidate = sweep::Candidate::new(&body);
                let full = part.first_in::<false>(&candidate, from, old).map(identity);
                let fast = part.first_in::<true>(&candidate, from, old).map(identity);
                assert_eq!(fast, full);
                assert_eq!(part.overlap::<true>(&candidate), part.overlap::<false>(&candidate));
                hits += usize::from(full.is_some());
            }
        }
        assert!(hits > 0);
    }

    #[test]
    fn highlands_clearance_wreckage_endpoint_keeps_the_deepest_existing_overlap() {
        let edge = voxel_size() as f32;
        let mut part = cube(DVec3::ZERO, Vec3::ZERO);
        let groups = [
            vec![Vec3::X, -Vec3::X],
            vec![Vec3::X * 0.02],
            vec![Vec3::Z * 0.35],
            vec![-Vec3::X * 0.01],
        ];
        Arc::get_mut(&mut part.shape).unwrap().collision_points = groups.iter()
            .map(|points| CellGroup::new(Mat4::IDENTITY, edge, points).unwrap())
            .collect();
        let body = rock(DVec3::ZERO, Vec3::ZERO);
        let candidate = sweep::Candidate::new(&body);
        let old = Pose { center: DVec3::ZERO, orientation: Quat::IDENTITY };
        let from = Pose { center: DVec3::Y * 0.002, ..old };
        let full = part.first_in::<false>(&candidate, from, old).unwrap();
        let fast = part.first_in::<true>(&candidate, from, old).unwrap();
        assert_eq!(full.t, 1.);
        assert!(full.point.x < 0.);
        assert_eq!((fast.t, fast.point, fast.normal), (full.t, full.point, full.normal));
    }

    #[test]
    fn highlands_clearance_wreckage_long_translation_matches_unfiltered_sweep() {
        let origin = DVec3::new(-36_220., 120., 11_355.);
        let edge = voxel_size() as f32;
        let points = [Vec3::ZERO, Vec3::X, -Vec3::X];
        let mut part = cube(origin, Vec3::ZERO);
        let group = CellGroup::new(Mat4::IDENTITY, edge, &points).unwrap();
        Arc::get_mut(&mut part.shape).unwrap().collision_points = vec![group].into_boxed_slice();
        let mut body = rock(origin, Vec3::ZERO);
        let orientation = Quat::from_rotation_y(0.42) * 0.99996;
        body.set_model_pose(origin, orientation);
        let candidate = sweep::Candidate::new(&body);
        let old = Pose { center: origin + DVec3::Y * 16_384., orientation };
        let full = part.first_in::<false>(&candidate, part.pose, old).unwrap();
        let fast = part.first_in::<true>(&candidate, part.pose, old).unwrap();
        assert_eq!((fast.t, fast.point, fast.normal), (full.t, full.point, full.normal));
    }

    #[test]
    fn sparse_rotated_wreckage_leaves_an_opening_between_its_cells() {
        if !crate::physics::enabled() {
            return;
        }
        let edge = voxel_size() as f32;
        let joint = Mat4::from_rotation_z(0.73);
        let mut part = cube(DVec3::ZERO, Vec3::X);
        let offset = joint.transform_vector3(Vec3::X * (3. * edge));
        let group = CellGroup::new(joint, edge, &[offset, -offset]).unwrap();
        Arc::get_mut(&mut part.shape).unwrap().collision_points = vec![group].into_boxed_slice();
        assert!(part.pair_contact(&rock(DVec3::ZERO, Vec3::ZERO)).is_none());
        let position = (offset * 0.8).as_dvec3();
        assert!(part.pair_contact(&rock(position, Vec3::ZERO)).is_some());
    }

    #[test]
    fn fast_rock_crosses_rotated_gap_but_hits_first_solid_wing_cell() {
        if !crate::physics::enabled() {
            return;
        }
        let world = frontier_world::World::new(7);
        let origin = DVec3::new(-90., 4000., 820.);
        let edge = voxel_size() as f32;
        let joint = Mat4::from_rotation_z(0.58);
        let offset = joint.transform_vector3(Vec3::X * (3. * edge));
        for through_gap in [true, false] {
            let mut scene = Scene::interactive();
            for z in [1., -1.] {
                let mut part = cube(origin + DVec3::Z * z, Vec3::ZERO);
                let group = CellGroup::new(joint, edge, &[offset, -offset]).unwrap();
                Arc::get_mut(&mut part.shape).unwrap().collision_points =
                    vec![group].into_boxed_slice();
                part.sleep = 1.2;
                scene.bodies.push(part);
            }
            let displacement = if through_gap {
                DVec3::ZERO
            } else {
                offset.as_dvec3()
            };
            let mut rocks = [rock(origin + displacement - DVec3::Z * 2., Vec3::Z * 120.)];
            let mut index = SettledBodies::default();
            index.track_actors(true);
            index.advance(&mut rocks, &world, 1. / 30.);
            assert!(rocks[0].world_pose().0.z > origin.z + 1.5);
            scene.resolve_actors(&mut rocks, &mut index, None);
            assert_eq!(scene.bodies[0].velocity, Vec3::ZERO);
            if through_gap {
                assert_eq!(scene.pair_loss_j, 0.);
                assert!(rocks[0].world_pose().0.z > origin.z + 1.5);
            } else {
                assert!(scene.bodies[1].velocity.z > 0.);
                assert!(scene.bodies[1].angular.length_squared() > 0.);
                assert!(scene.pair_loss_j > 0.);
                assert!(rocks[0].world_pose().0.z < origin.z - 1.);
            }
        }
    }
}
