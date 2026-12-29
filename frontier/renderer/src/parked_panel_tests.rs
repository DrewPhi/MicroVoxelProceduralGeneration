use super::*;
use crate::aircraft_model::Part;
use frontier_world::{tree_felling::DetachedVoxelBody, vegetation::PlantVoxel, Cell, Material};

fn parked() -> (Aircraft, Camera) {
    let plane = Aircraft {
        dynamics: Dynamics::for_kind(ModelKind::Da62),
        grounded: true,
        ..Default::default()
    };
    let pose = Camera {
        position: DVec3::new(-2048., 5000., 1024.),
        yaw: 0., pitch: 0., roll: 0., ..Camera::fixture()
    };
    (plane, pose)
}

// Exact panel and the remaining hanger after a radius-100 cut. Keep the
// bore open. No launch, no terrain impulse and no pressure on the plane.
fn panel(i: i64, j: i64) -> FallingBody {
    let mut voxels = Vec::new();
    let mut wood = |x, y, z| voxels.push(PlantVoxel {
        cell: Cell { x, y, z }, material: Material::Wood, color: Material::Wood.color(),
    });
    for x in i - 7..=i + 7 {
        for z in j - 7..=j + 7 {
            if x != i - 4 || z != j {
                for y in 140..144 {
                    wood(x, y, z);
                }
            }
        }
    }
    for x in i..=i + 1 {
        for z in j..=j + 1 {
            for y in 144..256 {
                if x * x + z * z + (y - 256) * (y - 256) > 10000 {
                    wood(x, y, z);
                }
            }
        }
    }
    FallingBody::new(DetachedVoxelBody {
        pivot: Cell::default(), module: None, voxels,
    }, Vec3::ZERO, 44)
}

#[test]
fn highlands_clearance_parked_gravity_panel_has_measured_two_way_contact() {
    if !crate::physics::enabled() { return; }
    let (mut plane, mut pose) = parked();
    let grade = pose.position + DVec3::Y * f64::from(wheel_points(plane.kind())[0].y + 0.04);
    let mut bodies = [panel(56, -8)];
    bodies[0].set_model_pose(grade, Quat::IDENTITY);
    let world = World::empty(44);
    let mut contacts = SettledBodies::default();
    let mut scene = destruction::Scene::interactive();
    for _ in 0..180 {
        contacts.track_actors(true);
        contacts.advance(&mut bodies, &world, crate::physics::seconds(crate::physics::BODY));
        plane.strike_debris(pose, &mut pose, &mut bodies, &mut contacts, &mut scene);
        if scene.rubble_contacts.contacts != 0 { break; }
    }
    let hits = scene.rubble_contacts;
    assert_eq!(hits.two_way_groups, 1, "{hits:?}");
    assert!(hits.rubble_ns.y > 0. && hits.aircraft_ns.y < 0.);
    assert!(hits.normal_loss_j >= hits.damage_j && hits.damage_j > 0., "{hits:?}");
    assert!(hits.json()["strongest_residual"].as_f64().unwrap() < 1e-4);
    assert_eq!(scene.removed_cells, 0);
    assert!(plane.damage.as_ref().unwrap().impacts.is_empty());
}

type Contact = (usize, f64, DVec3, DVec3);

fn compare<const CULL: bool>(
    plane: &Aircraft, start: Camera, end: Camera, piece: &FallingBody, old: Pose, radius: f32,
) -> Option<Contact> {
    first_hit::<CULL>(plane, start, end, piece, old, radius)
        .map(|(station, hit)| (station, hit.t, hit.point, hit.normal))
}

#[test]
fn highlands_clearance_parked_rotating_cull_matches_full_sat() {
    let (mut plane, mut start) = parked();
    plane.dynamics.wing_flex = [0.21, -0.13];
    plane.door = 0.65;
    plane.gear_compression = [0.06, 0.1, 0.03];
    start.yaw = 1.57;
    let mut body = panel(-24, 8);
    let mut hits = 0;
    for (station, angle) in [(8, 0.001), (16, -0.024), (4, 0.09), (0, -0.16)] {
        let end = Camera {
            yaw: start.yaw - angle, roll: angle, pitch: angle * 0.5,
            position: start.position + DVec3::Z * 0.35, ..start
        };
        let (_, cell, _) = damage::asset_for(plane.kind()).cells[station].iter()
            .find(|(part, _, _)| *part == Part::Body).unwrap();
        let point = (cell.as_vec3() + 0.5) * damage::EDGE;
        let old = Pose {
            center: start.position + (axes(start) * point).as_dvec3() + DVec3::Y * 0.8,
            orientation: Quat::from_rotation_y(0.7),
        };
        let center = end.position + (axes(end) * point).as_dvec3() - DVec3::Y * 0.68;
        body.launch(center, Quat::from_rotation_x(2. * angle) * old.orientation,
            Vec3::NEG_Y * 8., Vec3::X);
        let radius = hull::Hull::new(&plane, end).radius_from(plane.dynamics.loading.center);
        let actual = compare::<true>(&plane, start, end, &body, old, radius);
        assert_eq!(actual, compare::<false>(&plane, start, end, &body, old, radius));
        hits += usize::from(actual.is_some());
    }
    assert!(hits > 0);
}

fn cube() -> FallingBody {
    FallingBody::new(DetachedVoxelBody {
        pivot: Cell::default(), module: None,
        voxels: vec![PlantVoxel {
            cell: Cell::default(), material: Material::Stone, color: Material::Stone.color(),
        }],
    }, Vec3::ZERO, 44)
}

fn identity((node, hit): (usize, sweep::Hit)) -> Contact {
    (node, hit.t, hit.point, hit.normal)
}

#[test]
fn highlands_clearance_parked_shared_query_matches_full_articulated_contacts() {
    let (mut plane, mut pose) = parked();
    pose.yaw = -1.55;
    pose.pitch = 0.05;
    plane.dynamics.wing_flex = [0.19, -0.15];
    plane.gear_compression = [0.09, 0.04, 0.07];
    plane.door = 0.65;
    let mut body = cube();
    let view = plane.presentation(pose);
    let joints = damage::pose_joints(view);
    let radius = hull::Hull::new(&plane, pose).radius_from(plane.dynamics.loading.center);
    let mut query = bounds::Query::new(&plane, pose, pose, radius);
    let mut parts = 0;
    for part in [
        Part::Body, Part::LeftStrut, Part::LeftWheel, Part::NoseGear,
        Part::LeftDoor, Part::LeftFlap, Part::RightAileron,
    ] {
        let sites = &damage::asset_for(view.kind).cells;
        let site = sites.iter().enumerate().find_map(|(node, cells)| {
            let (_, c, _) = cells.iter().find(|(p, ..)| *p == part)?;
            damage::live(plane.attached(), node).then_some((node, *c))
        });
        let Some((node, cell)) = site else { continue; };
        parts += 1;
        let p = (cell.as_vec3() + 0.5) * damage::EDGE;
        let mut local = joints[part as usize].transform_point3(p);
        if (1..17).contains(&node) {
            local = damage::flex_point(view.kind, local, p.x, view.wing_flex);
        }
        let center = pose.position + (axes(pose) * local).as_dvec3();
        body.launch(center, Quat::IDENTITY, Vec3::NEG_Y, Vec3::ZERO);
        let end = Pose { center, orientation: Quat::IDENTITY };
        for old in [end, Pose { center: center + DVec3::Y * 0.4, ..end }] {
            let full = query.first::<false>(&body, old).map(identity);
            assert!(full.is_some());
            assert_eq!(full, query.first::<true>(&body, old).map(identity));
        }
    }
    assert!(parts >= 4);
}

#[test]
fn highlands_clearance_parked_idle_pair_does_not_mask_an_incoming_cube() {
    if !crate::physics::enabled() { return; }
    let (mut plane, mut pose) = parked();
    let mut world = World::empty(44);
    let floor = Cell::from_meters((pose.position - DVec3::Y * 3.).to_array());
    world.set(floor, Material::Stone);
    let mut block = cube();
    let above = Cell { y: floor.y + 2, ..floor };
    block.launch(DVec3::from_array(above.center_m()), Quat::IDENTITY, Vec3::ZERO, Vec3::ZERO);
    let mut rocks = vec![block];
    let mut contacts = SettledBodies::default();
    let mut scene = destruction::Scene::interactive();
    let dt = crate::physics::seconds(crate::physics::BODY);
    for _ in 0..120 { contacts.advance(&mut rocks, &world, dt); }
    assert!(rocks[0].sleeping());
    plane.strike_debris(pose, &mut pose, &mut rocks, &mut contacts, &mut scene);
    assert_eq!(scene.rubble_contacts.contacts, 0);
    let (_, cell, _) = damage::asset_for(plane.kind()).cells[8].iter()
        .filter(|(part, _, _)| *part == Part::Body)
        .max_by_key(|(_, p, _)| p.y).unwrap();
    let p = (cell.as_vec3() + 0.5) * damage::EDGE;
    let point = pose.position + (axes(pose) * p).as_dvec3() + DVec3::Y * 0.18;
    let mut moving = cube();
    moving.launch(point, Quat::IDENTITY, Vec3::NEG_Y * (0.35 / dt), Vec3::ZERO);
    rocks.push(moving);
    contacts.track_actors(true);
    contacts.advance(&mut rocks, &world, dt);
    plane.strike_debris(pose, &mut pose, &mut rocks, &mut contacts, &mut scene);
    assert_eq!(scene.rubble_contacts.two_way_groups, 1);
    assert!(rocks[0].sleeping());
}

#[test]
#[ignore = "paired CPU comparison of 64 native panels against a parked DA62"]
fn parked_panel_pressure() {
    let (plane, pose) = parked();
    let radius = hull::Hull::new(&plane, pose).radius_from(plane.dynamics.loading.center);
    let grid = || (-56..=56).step_by(16);
    let mut panels: Vec<_> = grid().flat_map(|x| grid().map(move |z| panel(x, z))).collect();
    let mut ms = [0.; 2];
    let mut hits = 0;
    // Measure identical snapshots in free fall, near the hull and through
    // the wing. Keep asset loading and grid construction outside timing.
    let _ = bounds::Query::new(&plane, pose, pose, radius);
    for height in [6., 1.3, 0.005] {
        let origin = pose.position + DVec3::Y * (height - 140. * voxel_size());
        for body in &mut panels {
            body.set_model_pose(origin, Quat::IDENTITY);
        }
        let run = |cull| {
            let now = std::time::Instant::now();
            let mut query = bounds::Query::new(&plane, pose, pose, radius);
            let events: Vec<_> = panels.iter().map(|body| {
                let (center, orientation) = body.world_pose();
                let old = Pose { center: center + DVec3::Y * 0.14, orientation };
                if cull {
                    query.first::<true>(body, old).map(identity)
                } else {
                    query.first::<false>(body, old).map(identity)
                }
            }).collect();
            (events, now.elapsed().as_secs_f64() * 1e3)
        };
        let (all, baseline) = run(false);
        let (pruned, filtered) = run(true);
        assert_eq!(all, pruned);
        hits += all.iter().filter(|h| h.is_some()).count();
        ms[0] += baseline;
        ms[1] += filtered;
        eprintln!("panel_height={height} full_ms={baseline:.3} culled_ms={filtered:.3}");
    }
    assert!(hits > 0);
    eprintln!("parked_panel_pressure sweeps=192 hits={hits} full_ms={:.3} culled_ms={:.3}", ms[0], ms[1]);
}

#[test]
fn highlands_clearance_parked_tight_turns_keep_native_wingtip_contacts() {
    let (mut plane, mut start) = parked();
    plane.dynamics.wing_flex = [0.23, -0.12];
    start.yaw = 1.57;
    let (_, c, _) = damage::asset_for(plane.kind()).cells[8].iter()
        .filter(|(part, ..)| *part == Part::Body)
        .max_by_key(|(_, p, _)| (p.y, p.x.abs())).unwrap();
    let rest = (c.as_vec3() + 0.5) * damage::EDGE;
    let point = damage::flex_point(plane.kind(), rest, rest.x, plane.dynamics.wing_flex);
    let mut rock = cube();
    let mut hits = 0;
    for roll in [0., 0.02, -0.11, 0.219, -0.26] {
        let end = Camera { roll, position: start.position + DVec3::Z * 0.45, ..start };
        let radius = hull::Hull::new(&plane, end).radius_from(plane.dynamics.loading.center);
        let mut query = bounds::Query::new(&plane, start, end, radius);
        let old = Pose {
            center: start.position + (axes(start) * point).as_dvec3() + DVec3::Y * 0.15,
            orientation: Quat::from_rotation_x(roll * 0.8),
        };
        let center = end.position + (axes(end) * point).as_dvec3();
        rock.launch(center, Quat::IDENTITY, Vec3::ZERO, Vec3::ZERO);
        let full = query.first::<false>(&rock, old).map(identity);
        let clipped = query.first::<true>(&rock, old).map(identity);
        assert_eq!(clipped, full);
        hits += usize::from(full.is_some());
    }
    assert!(hits >= 3);
}

#[test]
fn highlands_clearance_parked_parallel_preserves_contact_order_after_rewind() {
    let (mut plane, start) = parked();
    plane.dynamics.wing_flex = [0.19, -0.13];
    let end = Camera { roll: 0.016, ..start };
    let mut bodies = Vec::new();
    let mut candidates = Vec::new();
    for i in 0..48 {
        let station = [8, 3, 13, 16][i % 4];
        let (_, c, _) = damage::asset_for(plane.kind()).cells[station].iter()
            .filter(|(part, ..)| *part == Part::Body)
            .max_by_key(|(_, p, _)| (p.y, p.x, p.z)).unwrap();
        let p = (c.as_vec3() + 0.5) * damage::EDGE;
        let q = damage::flex_point(plane.kind(), p, p.x, plane.dynamics.wing_flex);
        let mut body = cube();
        let center = end.position + (axes(end) * q).as_dvec3();
        body.launch(center, Quat::IDENTITY, Vec3::NEG_Y, Vec3::ZERO);
        let old = Pose {
            center: center + DVec3::Y * (0.25 + (i % 3) as f64 * 0.1),
            orientation: Quat::IDENTITY,
        };
        candidates.push((i, old));
        bodies.push(body);
    }
    let radius = hull::Hull::new(&plane, end).radius_from(plane.dynamics.loading.center);
    for stop in [None, Some(0.5)] {
        let run = |lanes| {
            let query = bounds::Query::new(&plane, if stop.is_some() { end } else { start }, end, radius);
            let at = std::time::Instant::now();
            let hits = query.hits(&bodies, &candidates, stop, &[1, 13, 22], lanes);
            let ms = at.elapsed().as_secs_f64() * 1e3;
            let values: Vec<_> = hits.into_iter().map(|(node, h, i, _)| (i, identity((node, h)))).collect();
            (values, ms)
        };
        let (serial, baseline) = run(1);
        let (parallel, measured) = run(5);
        assert!(!serial.is_empty());
        assert_eq!(parallel, serial);
        eprintln!("parked rewind={stop:?} serial_ms={baseline:.3} parallel_ms={measured:.3}");
    }
}
