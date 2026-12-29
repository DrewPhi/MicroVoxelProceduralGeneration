use super::*;
use super::tests::{shot, stone};
use crate::{
    aircraft::{axes, Aircraft},
    aircraft_damage as damage,
    aircraft_model::Part,
    destruction::{Fragment, Pose, Scene},
    physics::contact::graph::Node,
    rowboat::Boat,
};

fn pose() -> Camera {
    Camera {
        position: DVec3::new(-4_201., 172., 1_001.),
        yaw: 0.51, roll: -0.33, pitch: 0.14, ..Camera::fixture()
    }
}

fn tip(plane: &Aircraft, pose: Camera) -> DVec3 {
    let (_, cell, _) = damage::asset_for(plane.kind()).cells[8].iter()
        .filter(|(part, _, _)| *part == Part::Body)
        .max_by_key(|(_, c, _)| (c.x.abs(), c.y, c.z)).unwrap();
    let p = (cell.as_vec3() + 0.5) * damage::EDGE;
    pose.position + (axes(pose) * p).as_dvec3()
}

fn flake(center: DVec3) -> Fragment {
    let pose = Pose { center, orientation: Quat::IDENTITY };
    let mut body = Fragment::voxel(pose, Vec3::ZERO, Vec3::ZERO, damage::EDGE, 0.14, [0.8; 3]);
    body.sleep = 1.2;
    body
}

fn check_balance(origin: DVec3, report: PulseReport, nodes: impl IntoIterator<Item = Node>) {
    let mut linear = report.reaction_ns;
    let mut angular = DVec3::ZERO;
    let mut energy = 0.;
    for node in nodes {
        let p = node.velocity / node.inverse_mass;
        let l = node.inverse_inertia.inverse() * node.spin;
        linear += p;
        angular += l + (node.center - origin).cross(p);
        energy += 0.5 * (node.velocity.dot(p) + node.spin.dot(l));
    }
    let tolerance = 0.00005 * report.impulse_ns.max(1.);
    assert!(linear.length() <= tolerance, "{linear:?} {report:?}");
    assert!(angular.length() <= tolerance, "{angular:?} {report:?}");
    assert!(energy <= report.budget_j && report.work_j + report.damage_j <= report.budget_j);
    if report.damage_j == 0. {
        assert!((energy - report.work_j).abs() <= 0.00001 * report.budget_j);
    }
}

#[test]
fn remote_and_fuse_hit_the_same_posed_wing_and_its_shadow_once() {
    let pulse = |remote: bool| {
        let mut world = World::empty(8);
        let mut parked = (Aircraft::default(), pose());
        let mut scene = Scene::interactive();
        let p = tip(&parked.0, parked.1);
        let up = (axes(parked.1) * Vec3::Y).as_dvec3();
        let origin = p + up * 0.81;
        scene.bodies.push(flake(p - up * 0.32));
        scene.bodies.push(flake(origin + up * 0.35));
        let mut mining = shot(origin, DVec3::ZERO, vec![]);
        let eye = Camera::fixture();
        if remote {
            let mut flight = FlightScene {
                parked: Some(&mut parked), pilot: None, wreckage: &mut scene,
            };
            mining.throw_or_detonate_in(&mut world, eye, Some(&mut flight), None);
        } else {
            // A pilot can board before the fuse expires. Use the physical
            // aircraft pose, even if the viewer is at a different point.
            if let State::Armed { left, .. } = &mut mining.bomb {
                *left = 0.;
            }
            let flight = FlightScene {
                parked: None, pilot: Some((&mut parked.0, parked.1)), wreckage: &mut scene,
            };
            mining.advance_in_scene(&mut world, eye, false, 1. / 120., None, None, None, Some(flight));
        }
        let report = mining.last_blast.json();
        assert_eq!(report["impacted_aircraft"], 1);
        assert_eq!(report["impacted_wreckage"], 1);
        assert_eq!(report["removed"], 0);
        assert_eq!(scene.rubble_contacts.contacts, 0);
        assert_eq!(scene.bodies[0].sleep, 1.2);
        assert_eq!(scene.bodies[0].velocity, Vec3::ZERO);
        assert_eq!(scene.bodies[1].sleep, 0.);
        assert!(scene.bodies[1].velocity.dot(up.as_vec3()) > 0.);
        let before = parked.0.node(parked.1);
        assert!(before.velocity.dot(up) < 0. && before.spin.length() > 0.);
        let mut flight = FlightScene { parked: Some(&mut parked), pilot: None, wreckage: &mut scene };
        mining.advance_bomb_in(&mut world, 0.03, None, Some(&mut flight), None);
        assert_eq!(parked.0.node(parked.1).velocity, before.velocity);
        (before.velocity, before.spin, scene.bodies[1].velocity)
    };
    assert_eq!(pulse(true), pulse(false));
}

#[test]
fn solid_wall_shields_plane_and_the_wreck_it_becomes() {
    let mut world = World::empty(8);
    let mut parked = (Aircraft::default(), Camera { yaw: 0., pitch: 0., roll: 0., ..pose() });
    let mut scene = Scene::interactive();
    let p = tip(&parked.0, parked.1);
    let origin = p + DVec3::Y * 0.6;
    let mid = Cell::from_meters((p + DVec3::Y * 0.32).to_array());
    let wall = || (-5..=5).flat_map(|x| (-5..=5).map(move |z| offset(mid, IVec3::new(x, 0, z))));
    world.set_batch(wall().map(|c| (c, Material::Stone)));
    let mut m = shot(origin, DVec3::ZERO, vec![]);
    let mut flight = FlightScene { parked: Some(&mut parked), pilot: None, wreckage: &mut scene };
    let report = m.strike_bomb_pieces_in(&mut world, origin, 1, Some(&mut flight), None);
    assert_eq!((report.impacted_aircraft, report.impulse_ns, report.damage_j), (0, 0., 0.));
    assert!(parked.0.damage.is_none());
    parked.0.enable_damage();
    parked.0.wreck(parked.1);
    scene.receive(&mut world, parked.0.damage.as_mut().unwrap());
    assert_eq!(scene.bodies.len(), 1);
    let mut flight = FlightScene { parked: None, pilot: None, wreckage: &mut scene };
    let report = m.strike_bomb_pieces_in(&mut world, origin, 1, Some(&mut flight), None);
    assert_eq!((report.impacted_wreckage, report.impulse_ns, report.damage_j), (0, 0., 0.));
    world.set_batch(wall().map(|c| (c, Material::Air)));
    let report = m.strike_bomb_pieces_in(&mut world, origin, 1, Some(&mut flight), None);
    assert_eq!(report.impacted_wreckage, 1);
    assert!(report.work_j > 0.);
    check_balance(origin, report, scene.bodies.iter().map(Fragment::node));
}

#[test]
fn moving_wreck_breaks_once_without_replaying_the_old_water_sweep() {
    let mut world = World::empty(5);
    let mut plane = Aircraft::default();
    let camera = pose();
    let origin = tip(&plane, camera) + (axes(camera) * Vec3::Y).as_dvec3() * 0.15;
    let mut scene = Scene::interactive();
    plane.enable_damage();
    plane.wreck(camera);
    scene.receive(&mut world, plane.damage.as_mut().unwrap());
    scene.bodies[0].angular = Vec3::new(0.21, -0.13, 0.17);
    scene.bodies[0].velocity = Vec3::new(-0.4, -2., 0.2);
    scene.advance(&mut world, camera.position, 1. / 120., |_| Vec3::ZERO);
    assert_eq!(scene.falling_fragments().count(), 1);
    let old = scene.bodies[0].node();
    let mut flight = FlightScene { parked: None, pilot: None, wreckage: &mut scene };
    let mut m = shot(origin, DVec3::ZERO, vec![]);
    let report = m.strike_bomb_pieces_in(&mut world, origin, 125, Some(&mut flight), None);
    assert_eq!(report.impacted_wreckage, 1);
    assert!(report.damage_j > 0. && report.work_j + report.damage_j <= report.budget_j);
    assert_ne!(old.id, scene.bodies[0].runtime_id);
    assert!(scene.bodies.len() > 1);
    assert_eq!(scene.falling_fragments().count(), 0);
    let p = old.velocity / old.inverse_mass;
    let mut dp = report.reaction_ns - p;
    let mut dl = -old.inverse_inertia.inverse() * old.spin - (old.center - origin).cross(p);
    let mut mass = -old.inverse_mass.recip();
    for node in scene.bodies.iter().map(Fragment::node) {
        let p = node.velocity / node.inverse_mass;
        dp += p;
        dl += node.inverse_inertia.inverse() * node.spin + (node.center - origin).cross(p);
        mass += node.inverse_mass.recip();
    }
    assert!(mass.abs() < 0.005);
    assert!(dp.length() < 0.01 && dl.length() < 0.01, "{dp:?} {dl:?}");
}

#[test]
fn station_split_transfers_once_and_restores_before_second_pulse() {
    if !crate::physics::enabled() { return; }
    let mut world = World::empty(19);
    let mut parked = (Aircraft::default(), pose());
    let mut scene = Scene::interactive();
    let p = tip(&parked.0, parked.1);
    let origin = p + (axes(parked.1) * Vec3::Y).as_dvec3() * 0.13;
    let mut m = shot(origin, DVec3::ZERO, vec![]);
    let mass = parked.0.node(parked.1).inverse_mass.recip();
    let mut flight = FlightScene { parked: Some(&mut parked), pilot: None, wreckage: &mut scene };
    let report = m.strike_bomb_pieces_in(&mut world, origin, 125, Some(&mut flight), None);
    assert_eq!((report.impacted_aircraft, report.impacted_wreckage), (1, 0));
    assert!(report.damage_j > 0.);
    assert_eq!(scene.removed_cells, 0);
    assert!(!damage::live(parked.0.attached(), 8));
    assert!(parked.0.damage.as_ref().unwrap().fragments.is_empty());
    assert!(scene.bodies.iter().any(|b| b.source.is_some()));
    let plane = parked.0.node(parked.1);
    let moved: f64 = scene.bodies.iter().map(|b| f64::from(b.shape.mass)).sum();
    assert!((mass - moved - plane.inverse_mass.recip()).abs() < 0.005);
    check_balance(origin, report, std::iter::once(plane).chain(scene.bodies.iter().map(Fragment::node)));

    let plane_record = parked.0.encode_checkpoint(parked.1, 19).unwrap();
    let mut restored = Aircraft::decode_checkpoint(&plane_record, 19).unwrap();
    let mut data = Vec::new();
    scene.write_scene(&world, &mut data).unwrap();
    let mut copy = Scene::read_scene(&mut data.as_slice(), &world).unwrap();
    let mut repeat = |plane: &mut (Aircraft, Camera), scene: &mut Scene| {
        let mut flight = FlightScene { parked: Some(plane), pilot: None, wreckage: scene };
        let r = m.strike_bomb_pieces_in(&mut world, origin, 1, Some(&mut flight), None);
        assert!(r.impacted_wreckage > 0);
        assert!(r.work_j + r.damage_j <= r.budget_j);
        (r.impacted_aircraft, r.impacted_wreckage, r.impulse_ns, r.reaction_ns, r.damage_j)
    };
    assert_eq!(repeat(&mut parked, &mut scene), repeat(&mut restored, &mut copy));
}

#[test]
fn a_loaded_boat_is_one_owner_even_before_its_models_are_drawn() {
    let mut world = World::empty(9);
    let (mut boat, pieces) = Boat::configured(false, true);
    boat.set_carried_kg(3.);
    let (pivot, q) = boat.poses()[0];
    let origin = pivot + (q * Vec3::new(0.45, 1., 0.55)).as_dvec3();
    let mut models = Mining::new(false);
    models.ingest_detached(pieces, Vec3::ZERO, 9);
    let poses: Vec<_> = models.detached.iter().map(FallingBody::world_pose).collect();
    let mut vessel = (boat, models);
    let mut scene = Scene::interactive();
    scene.bodies.push(flake(origin + DVec3::Y * 0.44));
    let mut m = shot(origin, DVec3::ZERO, vec![stone(origin + DVec3::Z * 0.4, Vec3::ZERO)]);
    let mut flight = FlightScene { parked: None, pilot: None, wreckage: &mut scene };
    let report = m.strike_bomb_pieces_in(&mut world, origin, 1, Some(&mut flight), Some(&mut vessel));
    assert_eq!((report.impacted_boats, report.impacted_wreckage, report.impacted), (1, 1, 1));
    let boat = vessel.0.node();
    assert!(boat.velocity.y < 0. && boat.spin.length() > 0.);
    assert_eq!(poses, vessel.1.detached.iter().map(FallingBody::world_pose).collect::<Vec<_>>());
    check_balance(origin, report, [boat, m.detached[0].node(), scene.bodies[0].node()]);
}
