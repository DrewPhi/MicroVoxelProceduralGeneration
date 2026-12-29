use super::*;
use frontier_world::{tree_felling::DetachedVoxelBody, vegetation::PlantVoxel, voxel_size};

fn column(tip: DVec3, speed: f32) -> FallingBody {
    let voxels = (-15..=15).map(|y| PlantVoxel {
        cell: Cell { x: 0, y, z: 0 },
        material: Material::Stone,
        color: Material::Stone.color(),
    }).collect();
    let mut body = FallingBody::new(
        DetachedVoxelBody { pivot: Cell::default(), module: None, voxels }, Vec3::ZERO, 44,
    );
    // Overlap the top of exactly the last occupied column of the outer tip.
    let center = tip + DVec3::Y * (15.875 * voxel_size());
    body.launch(center, Quat::IDENTITY, -Vec3::Y * speed, Vec3::ZERO);
    body
}

fn cells(scene: &Scene) -> Vec<[i32; 3]> {
    let mut out = Vec::new();
    for part in &scene.bodies {
        part.any_contact_group(|pose, _, points, _| {
            for &point in points {
                let center = pose.center + (pose.orientation * point).as_dvec3();
                out.push((center / voxel_size()).floor().as_ivec3().to_array());
            }
            false
        });
    }
    out.sort_unstable();
    out
}

fn totals(scene: &Scene, stone: &FallingBody, origin: DVec3) -> (f64, DVec3, DVec3, f64) {
    let mut mass = 0.;
    let mut momentum = DVec3::ZERO;
    let mut angular = DVec3::ZERO;
    let mut energy = 0.;
    for n in scene.bodies.iter().map(Fragment::node).chain([stone.node()]) {
        let p = n.velocity / n.inverse_mass;
        mass += n.inverse_mass.recip();
        momentum += p;
        angular += n.inverse_inertia.inverse() * n.spin + (n.center - origin).cross(p);
        energy += kinetic(n);
    }
    (mass, momentum, angular, energy)
}

#[test]
fn highlands_clearance_wreckage_rebreaks_on_native_contact_once_without_a_phantom_wing() {
    if !crate::physics::enabled() {
        return;
    }
    let origin = DVec3::new(-36_000., 141., -11_355.);
    let (mut wing, tip) = crate::aircraft_damage::paired_wing(origin);
    wing.sleep = 1.2;
    wing.clock = 0.003;
    let id = wing.runtime_id;
    let marker = Fragment::voxel(
        Pose { center: tip + DVec3::Z * 16., orientation: Quat::IDENTITY },
        Vec3::ZERO, Vec3::ZERO, voxel_size() as f32, 1., [0.; 3],
    );
    let other = marker.runtime_id;
    let mut scene = Scene::interactive();
    scene.bodies.extend([wing, marker]);
    for (i, part) in scene.bodies.iter().enumerate() {
        scene.contact_starts.push(part.pose);
        scene.falling.push((i, part.pose, part.pose, 0.01, 0, Exchange::default()));
    }
    let occupied = cells(&scene);
    let mut stones = [column(tip, 480.)];
    let before = totals(&scene, &stones[0], origin);
    scene.resolve_actors(&mut stones, &mut SettledBodies::default(), None);
    let after = totals(&scene, &stones[0], origin);

    assert_ne!(scene.bodies[0].runtime_id, id);
    assert_eq!(scene.bodies[0].clock, 0.003);
    assert_eq!(scene.bodies[0].sleep, 0.);
    assert_eq!(scene.bodies[1].runtime_id, other);
    assert!(scene.contact_starts.is_empty());
    assert_eq!(scene.falling.len(), 1);
    assert_eq!(scene.falling[0].0, 1);
    assert_eq!(cells(&scene), occupied);
    assert!(scene.bodies[0].pair_contact(&stones[0]).is_none());
    assert!(scene.bodies[2..].iter().any(|b| b.pair_contact(&stones[0]).is_some()));
    assert!((before.0 - after.0).abs() < 1e-4);
    assert!(before.1.distance(after.1) < before.1.length() * 1e-5);
    assert!(before.2.distance(after.2) < before.2.length() * 1e-5);
    assert!(scene.pair_joints_j > 0.);
    let debits = scene.pair_joints_j + scene.pair_launch_j;
    assert!(debits <= scene.pair_loss_j);
    let receipt: serde_json::Value = serde_json::from_str(&scene.report()).unwrap();
    let heat = receipt["wreckage_pair_heat_j"].as_f64().unwrap();
    assert!((heat + debits - scene.pair_loss_j).abs() < 1e-7);
    assert!((before.3 - after.3 - scene.pair_joints_j - heat).abs() < before.3 * 1e-5);

    let world = World::empty(44);
    let mut bytes = Vec::new();
    scene.write_scene(&world, &mut bytes).unwrap();
    let restored = Scene::read_scene(&mut bytes.as_slice(), &world).unwrap();
    assert_eq!(cells(&restored), occupied);
    assert!(restored.bodies[0].pair_contact(&stones[0]).is_none());
}

#[test]
fn highlands_clearance_wreckage_ignores_glancing_loss_and_expired_station_handles() {
    if !crate::physics::enabled() {
        return;
    }
    let origin = DVec3::new(4., 800., -11.);
    let (wing, tip) = crate::aircraft_damage::paired_wing(origin);
    let mut contact = Resultant {
        impulse: -DVec3::Y * 1_200.,
        loss: 50_000.,
        normal_loss: 5.,
        ..Default::default()
    };
    assert!(Strike::capture(0, &wing, tip, &contact).is_none());
    contact.normal_loss = 5_000.;
    let strike = Strike::capture(0, &wing, tip, &contact).unwrap();
    assert_eq!(strike.station, 8);
    assert_eq!(strike.work, 5_000.);
    let mut scene = Scene::interactive();
    let (replacement, _) = crate::aircraft_damage::paired_wing(origin);
    let new_id = replacement.runtime_id;
    scene.bodies.push(replacement);
    scene.break_pairs(vec![strike]);
    assert_eq!(scene.bodies.len(), 1);
    assert_eq!(scene.bodies[0].runtime_id, new_id);
    assert_eq!(scene.pair_joints_j + scene.pair_launch_j, 0.);
    let mut stones = [column(tip, 2.)];
    scene.resolve_actors(&mut stones, &mut SettledBodies::default(), None);
    assert!(scene.pair_loss_j > 0. && scene.pair_loss_j < 280.);
    assert_eq!(scene.bodies[0].runtime_id, new_id);
    assert_eq!(scene.pair_joints_j + scene.pair_launch_j, 0.);
}

#[test]
fn highlands_clearance_wreckage_never_replays_the_impact_that_detached_it() {
    if !crate::physics::enabled() {
        return;
    }
    let origin = DVec3::new(-300., 5100., 400.);
    let points = [origin - DVec3::X, origin + DVec3::X];
    let pieces = points.map(|center| Fragment::voxel(
        Pose { center, orientation: Quat::IDENTITY },
        Vec3::ZERO, Vec3::ZERO, voxel_size() as f32, 1., [0.; 3],
    ));
    let [existing, newborn] = pieces;
    let mut scene = Scene::interactive();
    scene.bodies.push(existing);
    let mut stones = points.map(|center| {
        let mut body = FallingBody::new(DetachedVoxelBody {
            pivot: Cell::default(), module: None,
            voxels: vec![PlantVoxel {
                cell: Cell::default(), material: Material::Stone, color: Material::Stone.color(),
            }],
        }, Vec3::ZERO, 44);
        body.launch(center + DVec3::Y, Quat::IDENTITY, -Vec3::Y * 145., Vec3::ZERO);
        body
    });
    let mut contacts = SettledBodies::default();
    contacts.track_actors(true);
    contacts.advance(&mut stones, &World::empty(44), 1. / 60.);
    let end = stones[1].world_pose().0;
    assert!(end.y < origin.y - voxel_size());
    scene.separate_on_contact(&mut vec![newborn]);
    assert_eq!(scene.bodies.len(), 2);
    scene.resolve_actors(&mut stones, &mut contacts, None);
    assert!(scene.bodies[0].velocity.y < 0.);
    assert_eq!(scene.bodies[1].velocity, Vec3::ZERO);
    assert_eq!(stones[1].world_pose().0, end);

    // The same slot must have ordinary contact response on its next pass.
    stones[1].launch(
        points[1] + DVec3::Y * (voxel_size() * 0.9), Quat::IDENTITY, -Vec3::Y * 2., Vec3::ZERO,
    );
    scene.resolve_actors(&mut stones[1..], &mut SettledBodies::default(), None);
    assert!(scene.bodies[1].velocity.y < 0.);
}
