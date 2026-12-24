use super::*;
use crate::{mining::Mining, play_water::Interactions};

#[test]
fn falling_native_log_tip_strikes_a_sheet_while_its_center_is_dry() {
    let mut world = World::new(51);
    let y = 800;
    world.set_fluid_occupancy(
        (16..=64).flat_map(|x| (-15..=15).map(move |z| (Cell { x, y, z }, true))),
    );
    let stage = (y + 1) as f64 * voxel_size();
    let pivot = Cell {
        x: 0,
        y: y + 12,
        z: 0,
    };
    let mut log = FallingBody::new(
        DetachedVoxelBody {
            pivot,
            module: None,
            voxels: (-40..=40)
                .map(|x| PlantVoxel {
                    cell: Cell { x, ..pivot },
                    material: Material::Wood,
                    color: Material::Wood.color(),
                })
                .collect(),
        },
        Vec3::ZERO,
        world.seed(),
    );
    log.angular = -Vec3::Z * 2.2;
    let mut mining = Mining::new(false);
    mining.detached.push(log);
    let mut water = Interactions::default();
    let mut camera = Camera::fixture();
    camera.position = DVec3::new(2., stage + 1., 2.);
    for _ in 0..30 {
        mining.advance(&mut world, camera, false, STEP);
        water.impacts(&world, camera.position, mining.water_impacts(STEP));
        if water.waves.contacts() > 0 {
            break;
        }
    }
    let body = &mining.detached[0];
    assert!(body.center.y > stage + 0.15 && body.tilt() > 0.08);
    assert_eq!(
        world.material(Cell::from_meters(body.center.to_array())),
        Material::Air
    );
    assert!(water.waves.contacts() > 0);
    water.waves.advance(1. / 60.);
    assert!(water.waves.values().iter().any(|h| h.abs() > 0.0001));
}

#[test]
fn separated_skyhawk_wingtip_hits_water_before_the_fragment_center() {
    use crate::{aircraft::Aircraft, aircraft_damage as damage};
    let mut world = World::new(51);
    let y = 800;
    let stage = (y + 1) as f64 * voxel_size();
    let mut camera = Camera::fixture();
    camera.position = DVec3::new(0., stage + 1.5, 2.);
    let airplane = Aircraft::default();
    let mut damage = damage::Damage::default();
    let presentation = airplane.presentation(camera);
    // The eight structural strips of one genuine Skyhawk wing.
    damage::separate(
        0x1fe,
        &mut damage,
        presentation,
        Vec3::ZERO,
        1100.,
        Vec3::ZERO,
        Vec3::ZERO,
    );
    let mut scene = destruction::Scene::default();
    scene.receive(&mut world, &mut damage);
    let wing = scene.bodies.last_mut().unwrap();
    assert!(wing.shape.size.x > 4. && wing.shape.probes.len() >= 32);
    wing.pose.center = DVec3::new(0., stage + 0.56, 0.);
    wing.pose.orientation = Quat::IDENTITY;
    wing.velocity = Vec3::ZERO;
    wing.angular = -Vec3::Z * 2.8;
    world.set_fluid_occupancy(
        (16..=64).flat_map(|x| (-24..=24).map(move |z| (Cell { x, y, z }, true))),
    );
    let mut water = Interactions::default();
    for _ in 0..25 {
        scene.advance(&mut world, camera.position, 1. / 120., |_| Vec3::ZERO);
        water.impacts(&world, camera.position, scene.falling_fragments());
        if water.waves.contacts() > 0 {
            break;
        }
    }
    assert!(scene.bodies.last().unwrap().pose.center.y > stage + 0.20);
    assert!(water.waves.contacts() > 0);
    water.waves.advance(1. / 60.);
    assert!(water.waves.values().iter().any(|h| h.abs() > 0.0001));
}

#[test]
#[ignore = "CPU cost of wave observation for 1024 native groups settled on actual supports"]
fn sleeping_native_bodies_skip_water_probes() {
    let mut world = World::new(19);
    let mut mining = Mining::new(false);
    let camera = Camera::fixture();
    let base = Cell { x: 0, y: 800, z: 0 };
    let cells: Vec<_> = (0..1024)
        .map(|i| Cell {
            x: 3 * (i % 32),
            z: 3 * (i / 32),
            ..base
        })
        .collect();
    world.set_batch(cells.iter().map(|&c| (c, Material::Stone)));
    for c in cells {
        let pivot = Cell { y: c.y + 2, ..c };
        mining.detached.push(FallingBody::new(
            DetachedVoxelBody {
                module: None,
                pivot,
                voxels: vec![PlantVoxel {
                    cell: pivot,
                    material: Material::Stone,
                    color: Material::Stone.color(),
                }],
            },
            Vec3::ZERO,
            19,
        ));
    }
    let camera = Camera { exact: None,
        position: DVec3::new(3., 52., 3.),
        ..camera
    };
    for _ in 0..120 {
        mining.advance(&mut world, camera, false, STEP);
    }
    assert!(mining.detached.iter().all(|b| b.resting));
    let mut water = Interactions::default();
    let start = std::time::Instant::now();
    for _ in 0..100_000 {
        let mining = std::hint::black_box(&mining);
        std::hint::black_box(&mut water).impacts(
            &world,
            camera.position,
            mining.water_impacts(STEP),
        );
    }
    eprintln!(
        "1,024 supported sleeping native bodies, water observation {:.6} ms/frame",
        start.elapsed().as_secs_f64() * 1000. / 100_000.
    );
    assert_eq!(water.waves.contacts(), 0);
    assert_eq!(mining.water_impacts(STEP).count(), 0);
}
