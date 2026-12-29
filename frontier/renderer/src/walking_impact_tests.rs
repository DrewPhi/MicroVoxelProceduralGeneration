use super::*;
use crate::falling_body::contacts::SettledBodies;
use frontier_world::{tree_felling::DetachedVoxelBody, vegetation::PlantVoxel};
use glam::{Quat, Vec3};

fn camera(x: f64) -> WalkingCamera {
    let mut camera = WalkingCamera::default();
    camera.leave_seat([x, EYE_HEIGHT, 0.], [0.; 3]);
    camera
}

fn piece(cells: impl IntoIterator<Item = Cell>) -> FallingBody {
    let voxels = cells.into_iter().map(|cell| PlantVoxel {
        cell, material: Material::Wood, color: Material::Wood.color(),
    }).collect();
    FallingBody::new(DetachedVoxelBody {
        pivot: Cell::default(), module: None, voxels,
    }, Vec3::ZERO, 3)
}

fn face(player: &Walker, normal: DVec3) -> Hit {
    Hit {
        fraction: 0., normal, center: player.end,
        point: player.end - normal * player.half,
    }
}

#[test]
fn centered_panel_shares_momentum_or_stops_completely_at_a_wall() {
    let site = Site { velocity: DVec3::X * 7., inverse_mass: 1. / 850., ..Site::FIXED };
    let mut world = World::empty(3);
    for load in [0., 42.] {
        let mut camera = camera(-HALF_WIDTH);
        let mut player = camera.rubble_target(load).unwrap();
        let hit = face(&player, DVec3::X);
        let impulse = player.resolve(&world, site, &hit).unwrap();
        let final_speed = site.velocity + site.response(impulse);
        assert!((final_speed - player.velocity).length() < 1e-10);
        assert!((impulse + player.velocity * (PLAYER_KG + load)).length() < 1e-10);
        player.publish(&mut camera);
        assert!((camera.inherited[0] - final_speed.x).abs() < 1e-10);
    }
    world.set(Cell { x: 0, y: 8, z: 0 }, Material::Stone);
    let mut player = camera(-HALF_WIDTH).rubble_target(0.).unwrap();
    let hit = face(&player, DVec3::X);
    let impulse = player.resolve(&world, site, &hit).unwrap();
    let wall = player.velocity * PLAYER_KG + impulse;
    assert!((impulse.x + 850. * 7.).abs() < 1e-10);
    assert_eq!(wall, impulse);
    assert_eq!(player.velocity, DVec3::ZERO);
    // Even a short gap has to close before the wall can take any load.
    let mut free = camera(-HALF_WIDTH - 0.001).rubble_target(0.).unwrap();
    let hit = face(&free, DVec3::X);
    free.resolve(&world, site, &hit).unwrap();
    assert!(free.velocity.x > 6.);
}

#[test]
fn wall_never_pulls_or_stops_an_oblique_tangent() {
    let mut world = World::empty(3);
    world.set(Cell { x: 0, y: 8, z: 0 }, Material::Stone);
    let mut player = camera(-HALF_WIDTH).rubble_target(0.).unwrap();
    let n = (DVec3::X + DVec3::Z).normalize();
    let hit = face(&player, n);
    let site = Site {
        velocity: n * 4., arm: DVec3::Y * 0.75,
        inverse_mass: 1. / 50., inverse_inertia: DMat3::IDENTITY * 0.3,
    };
    let j = player.resolve(&world, site, &hit).unwrap();
    assert_eq!(player.velocity.x, 0.);
    assert!(player.velocity.z > 0.);
    assert!(n.dot(site.velocity + site.response(j) - player.velocity).abs() < 1e-10);
    let mut player = camera(-HALF_WIDTH).rubble_target(0.).unwrap();
    let hit = face(&player, DVec3::X);
    player.velocity = DVec3::NEG_X * 2.;
    let before = player.velocity;
    let j = player.resolve(&world, site, &hit).unwrap();
    assert!(player.velocity.x < 0.);
    assert!(((player.velocity - before) * PLAYER_KG + j).length() < 1e-10);
    assert!(player.resolve(&world, Site::FIXED, &hit).is_none());
    player.velocity = DVec3::X * 10.;
    assert!(player.resolve(&World::empty(3), site, &hit).is_none());
}

#[test]
fn native_opening_and_crouch_ignore_empty_volume_and_render_easing() {
    let mut camera = camera(0.);
    let standing = camera.rubble_target(0.).unwrap();
    let sides = piece([-5, 5].into_iter().flat_map(|z| {
        (-15..=15).map(move |y| Cell { x: 0, y, z })
    }));
    let a = Pose { center: standing.end - DVec3::X, orientation: Quat::IDENTITY };
    let b = Pose { center: standing.end + DVec3::X, ..a };
    assert!(standing.sweep(&sides, a, b, 0, 1).is_none());
    let beam = piece([Cell::default()]);
    let a = Pose { center: a.center.with_y(1.5), ..a };
    let b = Pose { center: b.center.with_y(1.5), ..b };
    let hit = standing.sweep(&beam, a, b, 0, 1).unwrap();
    assert!((hit.fraction - (1. - HALF_WIDTH - voxel_size() * 0.5) * 0.5).abs() < 1e-10);
    assert!((hit.point - DVec3::new(-HALF_WIDTH, 1.5, 0.)).length() < 1e-10);
    camera.crouch = CROUCH_DEPTH;
    camera.last_eye.as_mut().unwrap()[1] -= CROUCH_DEPTH;
    camera.presented_eye = Some([0., EYE_HEIGHT + 1., 0.]);
    let ducking = camera.rubble_target(0.).unwrap();
    assert!(ducking.sweep(&beam, a, b, 0, 1).is_none());
}

#[test]
fn rotating_tip_hits_between_clear_endpoints_without_extending_across_a_gap() {
    let player = camera(0.).rubble_target(0.).unwrap();
    let beam = piece((-16..=16).map(|x| Cell { x, y: 0, z: 0 }));
    let sweep = |distance: f64| {
        let center = player.end + DVec3::X * distance;
        let pose = |angle: f32| Pose { center, orientation: Quat::from_rotation_y(angle) };
        player.sweep(&beam, pose(-1.), pose(1.), 0, 1)
    };
    let hit = sweep(1.).unwrap();
    assert!(hit.fraction > 0.25 && hit.fraction < 0.5);
    assert!((hit.point - player.end).abs().cmple(player.half + 1e-7).all());
    assert!(sweep(1.27).is_none());
}

#[test]
fn relative_sweep_uses_only_the_current_body_substep() {
    let mut camera = camera(0.);
    camera.impact_start = Some([0., EYE_HEIGHT, 1.]);
    let mut player = camera.rubble_target(0.).unwrap();
    let cube = piece([Cell::default()]);
    let a = Pose { center: player.end + DVec3::Y * 0.05, orientation: Quat::IDENTITY };
    let b = Pose { center: player.end, ..a };
    player.slice(0, 2);
    assert!(player.sweep(&cube, a, b, 0, 1).is_none());
    player.slice(1, 2);
    let hit = player.sweep(&cube, a, b, 0, 1).unwrap();
    assert_eq!(hit.normal, DVec3::Z);
    // This was sideways player motion past a falling cube.
    let site = Site { inverse_mass: 0.1, velocity: DVec3::NEG_Y, ..Site::FIXED };
    assert!(player.resolve(&World::empty(3), site, &hit).is_none());
}

#[test]
fn falling_piece_stays_on_a_grounded_player_then_drops_after_departure() {
    let dt = crate::physics::seconds(crate::physics::BODY);
    let mut world = World::empty(3);
    world.set(Cell { x: 0, y: -1, z: 0 }, Material::Stone);
    let mut camera = camera(0.);
    let mut scene = SettledBodies::default();
    let mut body = piece([Cell::default()]);
    body.launch(DVec3::new(0., 2., 0.), Quat::IDENTITY,
        Vec3::NEG_Y * (0.5 / dt), Vec3::ZERO);
    let y = BODY_HEIGHT + voxel_size() * 0.5;
    for _ in 0..3 {
        scene.walker = camera.rubble_target(0.);
        scene.advance(std::slice::from_mut(&mut body), &world, dt);
        scene.walker.take().unwrap().publish(&mut camera);
        assert_eq!(camera.velocity(), [0.; 3]);
        assert!((body.node().center.y - y).abs() < 1e-6);
        assert!(body.node().velocity.y.abs() < 1e-5);
    }
    scene.advance(std::slice::from_mut(&mut body), &world, dt);
    assert!(body.node().center.y < y);
}

#[test]
fn earliest_terrain_or_walker_contact_wins_before_work_is_committed() {
    let dt = crate::physics::seconds(crate::physics::BODY);
    for wall in [None, Some(-8), Some(8)] {
        let mut world = World::empty(3);
        if let Some(x) = wall {
            for z in -1..=0 {
                for y in 13..=14 {
                    world.set(Cell { x, y, z }, Material::Stone);
                }
            }
        }
        let mut camera = camera(0.);
        let mut scene = SettledBodies::default();
        scene.walker = camera.rubble_target(0.);
        let mut body = piece([Cell::default()]);
        body.launch(DVec3::new(-0.75, 0.875, 0.), Quat::IDENTITY,
            Vec3::X * (1.5 / dt), Vec3::ZERO);
        let initial = body.node();
        scene.advance(std::slice::from_mut(&mut body), &world, dt);
        scene.walker.take().unwrap().publish(&mut camera);
        let v = camera.velocity()[0];
        let final_body = body.node();
        if wall == Some(-8) {
            assert_eq!(v, 0.);
            assert!(final_body.center.x < -0.5);
        } else {
            assert!(v > 0. && final_body.center.x < -HALF_WIDTH);
            let recoil = (final_body.velocity.x - initial.velocity.x) / initial.inverse_mass;
            assert!((recoil + PLAYER_KG * v).abs() < 1e-4);
            assert!(scene.impacts.is_empty());
        }
    }
}
