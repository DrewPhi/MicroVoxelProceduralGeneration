use super::*;

impl Scene {
    fn bird(&self) -> &Bird {
        &self.flyer.as_ref().unwrap().bird
    }
}
fn calm() -> Air<'static> {
    Air {
        frame: None,
        fraction: 0.,
        fallback: Vec3::ZERO,
    }
}

#[test]
fn cache_sees_construction_then_removal() {
    let mut world = World::empty(12);
    let mut cache = CollisionCache::default();
    let p = Cell {
        x: 7,
        y: 42,
        z: -19,
    };
    for m in [Material::Air, Material::Stone, Material::Air] {
        world.set(p, m);
        let ground = Ground(RefCell::new(cache.begin(&world)), &world);
        assert_eq!(ground.material(p), m);
    }
}

#[test]
fn admitted_ticks_preserve_the_fractional_replay_remainder() {
    let world = World::empty(23);
    let camera = Camera::fixture();
    for (dt, expected) in [(0.033333333_f32, 255), (1. / 30., 256)] {
        let mut flight = Scene::spawn(&world, camera, true, 0, false).unwrap();
        for _ in 0..32 {
            flight.advance(&world, camera, dt, calm(), None);
        }
        assert_eq!(flight.ticks(), expected);
        assert_eq!(flight.ticks() * PERIOD, flight.clock.tick);
        let elapsed = flight.ticks() as f64 * TICK + flight.clock.pending_seconds();
        assert!((elapsed - 32. * f64::from(dt)).abs() < 1e-9);
    }
}

#[test]
fn walking_flyby_passes_within_reach() {
    let world = World::empty(56);
    let mut camera = Camera::fixture();
    camera.set_explicit_pose(Some([1., 4., 1.]), Some([1., 4., 4.]));
    let mut walker = crate::walking::WalkingCamera::default();
    walker.leave_seat(camera.position.to_array(), [0.; 3]);
    let mut flight = Scene::spawn(&world, camera, true, 0, false).unwrap();
    let mut nearest = f64::INFINITY;
    for _ in 0..160 {
        flight.advance(&world, camera, 1. / 30., calm(), Some(&mut walker));
        nearest = nearest.min(flight.bird().body().at.distance(camera.position));
    }
    assert!(nearest > 0.55 && nearest < HAND_REACH, "nearest {nearest}");
}

#[test]
fn body_proxies_preserve_voxel_offsets_and_pigments() {
    let world = World::empty(68);
    let mut flight = Scene::spawn(&world, Camera::fixture(), true, 0, false).unwrap();
    let ids: Vec<_> = flight.models.iter().map(|b| b.id).collect();
    for _ in 0..24 {
        flight.advance(&world, Camera::fixture(), 1. / 30., calm(), None);
    }
    assert_eq!(flight.models.len(), flight.bird().poses().len());
    let s = flight.bird().rig().pitch;
    for (i, (part, t)) in flight
        .bird()
        .rig()
        .parts()
        .zip(flight.bird().poses())
        .enumerate()
    {
        let model = &flight.models[i];
        assert_eq!(model.id, ids[i]);
        let (origin, q) = model.model_pose();
        for cell in &part.cells {
            let local = ((cell.center - flight.offsets[i]) / s).round().as_ivec3();
            let w = origin + q.as_dquat() * (local.as_dvec3() * s);
            assert!(w.distance(t.point(cell.center)) < 1e-6);
            let word = model
                .grids
                .grid
                .iter()
                .find_map(|g| g.address(local))
                .unwrap();
            let [r, g, b] = linear_rgb(linear(cell.rgb)).0;
            assert_eq!(cell.rgb, u32::from_be_bytes([0, r, g, b]));
            assert_eq!(
                model.grids.cells[word] & 0xffffff,
                linear_rgb(linear(cell.rgb)).packed() & 0xffffff
            );
        }
    }
}

#[test]
fn flowers_flight_stays_in_view_and_never_warps() {
    if !frontier_world::volume_fbm::earth::enabled() {
        return;
    }
    let world = frontier_habitat::world(3744885251);
    let mut camera = Camera::fixture();
    camera.set_explicit_pose(
        Some([11150., 6.15, 19104.]),
        Some([11219.840115, -9.493448, 19173.840115]),
    );
    let mut flight = Scene::spawn(&world, camera, true, 0, false).unwrap();
    let mut seen = 0;
    for _ in 0..180 {
        flight.advance(&world, camera, 1. / 30., calm(), None);
        let at = flight.bird().body().at - camera.position;
        assert!(at.length() < 8. && at.length() > 1.);
        if at.normalize().dot(camera.direction().as_dvec3()) > 0.82 {
            seen += 1;
        }
    }
    assert!(seen > 150, "visible {seen}/180");
    let before = flight.bird().body().at;
    camera.position += DVec3::X * 350.;
    flight.advance(&world, camera, 1. / 30., calm(), None);
    assert!(flight.bird().body().at.distance(before) < 0.5);
}
fn contact_fixture(pick: bool) -> (Mining, World, Camera) {
    let world = World::empty(71);
    let mut scene = Mining::new(pick);
    let mut camera = Camera::fixture();
    let mut flight = Scene::spawn(&world, camera, true, 0, false).unwrap();
    let p = flight.bird().body().at;
    let b = &mut flight.flyer.as_mut().unwrap().bird;
    b.push(-b.velocity() * b.mass());
    flight.publish();
    camera.set_explicit_pose(Some((p - DVec3::Z * 1.3).to_array()), Some(p.to_array()));
    scene.companion.scene = Some(Box::new(flight));
    (scene, world, camera)
}

#[test]
fn hand_and_pick_impulses_use_the_native_bird_without_mining_it() {
    for pick in [false, true] {
        let (mut scene, mut world, camera) = contact_fixture(pick);
        scene.aim_at(&world, camera);
        let aim = scene.current_aim(&world, camera).unwrap();
        assert!(scene.creature_site(aim.body, aim.point).is_some());
        let now = Instant::now();
        scene.press(now);
        scene.release(
            &mut world,
            camera,
            now + std::time::Duration::from_millis(650),
        );
        for _ in 0..80 {
            scene.advance(&mut world, camera, true, 1. / 120.);
        }
        assert_eq!(scene.impacts, 1, "pick={pick}");
        assert!(
            scene
                .companion
                .scene
                .as_ref()
                .unwrap()
                .bird()
                .velocity()
                .length()
                > 0.1
        );
        assert!(scene.ledger.peak_excess_j < 1e-3);
        assert!(scene.detached.is_empty() && scene.fractures.is_empty());
        assert_eq!(world.revision(), 0);
    }
}

#[test]
fn solid_cover_occludes_a_hand_ray_and_the_blast() {
    let (mut scene, mut world, camera) = contact_fixture(false);
    let wall = Cell::from_meters((camera.position + DVec3::Z * 0.6).to_array());
    world.set(wall, Material::Stone);
    scene.aim_at(&world, camera);
    let aim = scene.current_aim(&world, camera).unwrap();
    assert_eq!(aim.body, None);
    assert_eq!(aim.hit.cell, wall);
    let before = scene.companion.scene.as_ref().unwrap().bird().velocity();
    scene.blast_creature(&world, camera.position, 1.25);
    assert_eq!(
        scene.companion.scene.as_ref().unwrap().bird().velocity(),
        before
    );
    world.set(wall, Material::Air);
    scene.blast_creature(&world, camera.position, 1.25);
    assert!(scene.companion.scene.as_ref().unwrap().bird().velocity().z > 2.);
}

#[test]
fn walker_push_has_an_equal_reaction() {
    use crate::walking::{WalkingCamera, PLAYER_KG};
    let (mut scene, _, _) = contact_fixture(false);
    let flight = scene.companion.scene.as_mut().unwrap();
    let mut walker = WalkingCamera::default();
    let p = flight.bird().body().at - DVec3::Z * 0.31 + DVec3::Y * 0.8;
    let v = DVec3::Z * 2.5;
    walker.leave_seat(p.to_array(), v.to_array());
    let initial = flight.bird().velocity() * flight.bird().mass() + v * PLAYER_KG;
    assert!(flight.contact_walker(&mut walker).is_some());
    let final_p = flight.bird().velocity() * flight.bird().mass()
        + DVec3::from_array(walker.velocity()) * PLAYER_KG;
    assert!((initial - final_p).length() < 1e-8);
    assert!(flight.bird().velocity().z > 0.2);
}

fn fox_fixture() -> (World, Camera) {
    let mut world = World::empty(7);
    let mut camera = Camera::fixture();
    camera.set_explicit_pose(Some([0., 1.6, 0.]), Some([0., 0.4, 4.]));
    assert!(Scene::spawn(&world, camera, false, 3, false).is_none());
    world.set_batch(
        (-58..=58).flat_map(|x| (12..=116).map(move |z| (Cell { x, y: -1, z }, Material::Soil))),
    );
    (world, camera)
}

#[test]
fn population_responds_to_the_walker_and_off_center_impulses() {
    let (world, camera) = fox_fixture();
    let mut s = Scene::spawn(&world, camera, false, 3, false).unwrap();
    assert_eq!(s.pack.len(), 3);
    let at = s.animal(1).body().at;
    let mut walker = crate::walking::WalkingCamera::default();
    walker.leave_seat((at - DVec3::Z * 1.75 + DVec3::Y * 1.15).to_array(), [0.; 3]);
    s.advance(&world, camera, 1. / 30., calm(), Some(&mut walker));
    assert_eq!(s.pack.behavior(1), Some(Behavior::Flee));
    let p = s.animal(1).body().at + DVec3::Z * 0.15;
    let site = s.site(Owner::Walker(1), p);
    let prior = s.animal(1).spin();
    let other = s.animal(2).velocity();
    let j = DVec3::X * 3.;
    s.push(site, j);
    let after = s.site(Owner::Walker(1), p);
    assert!(s.animal(1).spin().y > prior.y);
    assert!(
        after
            .velocity
            .distance(site.velocity + site.response(j.as_vec3()))
            < 1e-5
    );
    assert_eq!(s.animal(2).velocity(), other);
}

#[test]
fn native_bird_fox_contact_is_reciprocal_and_off_center() {
    let (world, camera) = fox_fixture();
    let mut s = Scene::spawn(&world, camera, true, 1, false).unwrap();
    let fox = s.animal(1);
    let at = fox.body().at + DVec3::new(0.18, 0.08, 0.);
    let fox_mass = fox.base_mass();
    let seed = world.seed() as u32 ^ 0x1de8_97ad;
    let mut touch = None;
    // The part proxies deliberately remain at their launch locations.
    // Contact must follow the current solver poses between presentations.
    for step in (0..=100).rev() {
        let p = at + DVec3::Z * (step as f64 * 0.01);
        let mut bird = Bird::new(seed, p);
        let before = -DVec3::Z * 3. * bird.mass();
        bird.push(before);
        if !pair::exchange(&mut bird, &mut s.pack, &s.actors) {
            assert_eq!(s.animal(1).velocity(), DVec3::ZERO);
            continue;
        }
        let fox = s.animal(1);
        let after = fox.velocity() * fox_mass + bird.velocity() * bird.mass();
        let kinetic = fox_mass * fox.velocity().length_squared()
            + fox.spin().dot(fox.world_inertia() * fox.spin())
            + bird.mass() * bird.velocity().length_squared();
        assert!(before.distance(after) < 1e-10);
        assert!(kinetic < 9. * bird.mass());
        assert!(fox.velocity().z < 0. && fox.spin().length() > 1e-5);
        assert!(step > 10 && step < 75, "first contact at {step} cm");
        touch = Some(p);
        break;
    }
    let p = touch.expect("missed the fox flank");
    let mut s = Scene::spawn(&world, camera, true, 1, false).unwrap();
    let b = &mut s.flyer.as_mut().unwrap().bird;
    *b = Bird::new(seed, p);
    b.push(-DVec3::Z * 3. * b.mass());
    s.advance(&world, camera, 1. / 120., calm(), None);
    assert!(s.disturbance.is_some());
    assert!(s.flyer.as_ref().unwrap().alert > 0.);
}

#[test]
fn flowers_supports_air_and_ground_on_one_clock() {
    if !frontier_world::volume_fbm::earth::enabled() {
        return;
    }
    let world = frontier_habitat::world(3744885251);
    let mut camera = Camera::fixture();
    camera.set_explicit_pose(
        Some([11150., 6.15, 19104.]),
        Some([11219.840115, -9.493448, 19173.840115]),
    );
    let revision = world.revision();
    let mut s = Scene::spawn(&world, camera, true, 1, false).unwrap();
    assert_eq!(s.pack.len(), 1);
    let first = s.animal(1).body().at;
    let fparts = s.animal(1).rig().parts().count();
    let bparts = s.bird().rig().parts().count();
    assert_eq!(s.models.len(), bparts + fparts);
    let mut loaded = 0;
    for _ in 0..32 {
        s.advance(&world, camera, 0.033333333, calm(), None);
        if s.animal(1).feet().iter().any(|f| f.load > 0.) {
            loaded += 1;
        }
    }
    assert!(loaded > 12, "only {loaded} supported frames");
    let end = s.animal(1).body().at;
    assert!(
        (end - first).with_y(0.).length() > 0.02 && (end - first).y.abs() < 0.9,
        "{first} to {end}"
    );
    assert_eq!(world.revision(), revision);
    let mut mining = Mining::default();
    assert!(mining.creature_positions(Species::Fox).is_empty());
    let bird_at = s.bird().body().at;
    mining.companion.scene = Some(Box::new(s));
    assert_eq!(
        mining.creature_positions(Species::Conure),
        vec![bird_at.to_array()]
    );
    assert_eq!(
        mining.creature_positions(Species::Fox),
        vec![end.to_array()]
    );
    assert_eq!(mining.creature_stats(Species::Conure), (bparts, 255));
    assert_eq!(mining.creature_stats(Species::Fox), (fparts, 255));
}

#[test]
fn erg_keeps_the_air_and_ground_actors_visible() {
    if !frontier_world::volume_fbm::earth::enabled() {
        return;
    }
    let world = frontier_habitat::world(1270969192);
    let mut camera = Camera::fixture();
    let eye = [-10531.1308, 122.8, -10001.26379];
    camera.set_explicit_pose(Some(eye), Some([-10461.1308, 101.8, -9931.26379]));
    let mut s = Scene::spawn(&world, camera, true, 1, false).unwrap();
    for _ in 0..32 {
        s.advance(&world, camera, 0.033333333, calm(), None);
    }
    // Use optical rays including nonblocking grass and flowers.
    let sight = |p: DVec3| {
        let d = p - camera.position;
        camera.direction().as_dvec3().dot(d.normalize()) > 0.91
            && frontier_world::raycast(&world, eye, d.to_array(), d.length()).is_none()
    };
    let fox = s.animal(1);
    let clear = [-0.3, 0., 0.3]
        .into_iter()
        .flat_map(|x| [-0.12, 0., 0.12].map(|y| fox.body().at + DVec3::new(x, y, 0.)))
        .filter(|p| sight(*p))
        .count();
    assert!(fox.feet().iter().any(|f| f.load > 0.));
    assert!(clear >= 9, "only {clear}/9 visible fox probes");
    assert!(sight(s.bird().body().at));
}

fn snapshot(t: &Trial) -> Vec<u8> {
    let mut buf = Vec::new();
    t.write(&mut buf, None).unwrap();
    buf
}
fn same_motion(a: &Trial, b: &Trial) {
    let (a, b) = (snapshot(a), snapshot(b));
    assert_eq!(a.len(), b.len());
    if let Some(i) = a.iter().zip(&b).position(|(x, y)| x != y) {
        panic!(
            "creature trajectories diverged at record offset {i}: {:?} vs {:?}",
            &a[i..(i + 12).min(a.len())],
            &b[i..(i + 12).min(b.len())]
        );
    }
}

#[test]
fn native_play_checkpoint_rejoins_mixed_actors_after_construction_and_damage() {
    use crate::{mining::session, play_water::Interactions};
    let (world, camera) = fox_fixture();
    let mut s = Scene::spawn(&world, camera, true, 3, false).unwrap();
    assert_eq!(s.pack.len(), 3);
    for _ in 0..14 {
        s.advance(&world, camera, 0.033333333, calm(), None);
    }
    let p = s.animal(2).body().at;
    damage::impact(&mut s, Owner::Walker(2), 1, p, 12., 100.);
    assert_eq!(s.pack.len(), 2);
    let p = s.animal(3).body().at;
    damage::impact(&mut s, Owner::Walker(3), 2, p, 1., 1.);
    s.advance(&world, camera, 0.013, calm(), None);
    let mut m = Mining::new(false);
    m.companion.scene = Some(Box::new(s));
    let data = session::encode(&world, &m, &mut Interactions::default()).unwrap();
    let (w, mut r, _) = session::load(World::empty(7), false, vec![], Some(&data)).unwrap();
    assert_eq!(w.material(Cell { x: 0, y: -1, z: 48 }), Material::Soil);
    same_motion(&m.companion, &r.companion);
    assert_eq!(r.creature_positions(Species::Fox).len(), 3);
    assert!(session::load(World::empty(8), false, vec![], Some(&data)).is_err());
    let mut corrupt = data;
    let i = corrupt.len() - 120;
    corrupt[i] ^= 1;
    assert!(session::load(World::empty(7), false, vec![], Some(&corrupt)).is_err());
    for _ in 0..12 {
        m.companion
            .scene
            .as_mut()
            .unwrap()
            .advance(&world, camera, 0.02, calm(), None);
        r.companion
            .scene
            .as_mut()
            .unwrap()
            .advance(&w, camera, 0.02, calm(), None);
        same_motion(&m.companion, &r.companion);
    }
}
#[test]
fn swimming_and_flying_continue_with_their_own_motor_phase() {
    let mut world = World::empty(44);
    let mut camera = Camera::fixture();
    camera.set_explicit_pose(Some([0., 2., 0.]), Some([0., 1.9, 3.2]));
    world.set_fluid_occupancy((-17..=21).flat_map(|x| {
        (21..=39).flat_map(move |y| (24..=53).map(move |z| (Cell { x, y, z }, true)))
    }));
    let mut a = Trial {
        scene: Scene::spawn(&world, camera, true, 0, true).map(Box::new),
        ..Default::default()
    };
    assert_eq!(a.scene.as_ref().unwrap().actors.len(), 2);
    for _ in 0..17 {
        a.scene
            .as_mut()
            .unwrap()
            .advance(&world, camera, 0.017, calm(), None);
    }
    let data = snapshot(&a);
    let mut b = Trial::read(&world, &mut data.as_slice()).unwrap();
    for _ in 0..10 {
        same_motion(&a, &b);
        for s in [&mut a, &mut b] {
            s.scene
                .as_mut()
                .unwrap()
                .advance(&world, camera, 0.013, calm(), None);
        }
    }
}
#[test]
fn legacy_worlds_skip_creatures_and_invalid_records_fail_closed() {
    let world = World::empty(68);
    let mut legacy = b"FVREACH1".as_slice();
    assert!(Trial::read(&world, &mut legacy).unwrap().scene.is_none());
    assert_eq!(legacy, b"FVREACH1");
    assert!(snapshot(&Trial::default()).is_empty());
    let a = Trial {
        scene: Scene::spawn(&world, Camera::fixture(), true, 0, false).map(Box::new),
        ..Default::default()
    };
    let mut bytes = snapshot(&a);
    for end in 8..bytes.len() {
        assert!(Trial::read(&world, &mut &bytes[..end]).is_err());
    }
    bytes[32..40].copy_from_slice(&f64::NAN.to_le_bytes());
    assert!(Trial::read(&world, &mut bytes.as_slice()).is_err());
    bytes[8..16].copy_from_slice(&u64::MAX.to_le_bytes());
    assert!(Trial::read(&world, &mut bytes.as_slice()).is_err());
}

#[test]
fn sixteen_walkers_share_one_native_ground_and_keep_separate_identities() {
    let (mut world, camera) = fox_fixture();
    world.set_batch(
        (-180..=180).flat_map(|x| (12..=295).map(move |z| (Cell { x, y: -1, z }, Material::Soil))),
    );
    let mut s = Scene::spawn(&world, camera, false, MAX_WALKERS, false).unwrap();
    assert_eq!(s.pack.len(), 16);
    let ids: std::collections::HashSet<_> = s.models.iter().map(|m| m.id).collect();
    assert_eq!(ids.len(), s.models.len());
    for _ in 0..6 {
        s.advance(&world, camera, 1. / 30., calm(), None);
    }
    assert_eq!(s.ticks(), 48);
    assert!(s.pack.animals().all(|(_, a)| a.body().at.y > 0.1));
}

#[test]
fn different_ground_rigs_share_contacts_and_keep_their_identity_after_loading() {
    let (mut w, c) = fox_fixture();
    w.set_batch(
        (-180..=180).flat_map(|x| (12..=295).map(move |z| (Cell { x, y: -1, z }, Material::Soil))),
    );
    let roster = WALKERS.map(|(s, _, _)| s);
    let mut s = Scene::spawn_roster(&w, c, true, &roster, false).unwrap();
    assert_eq!(s.pack.len(), roster.len());
    for _ in 0..25 {
        s.advance(&w, c, 0.025, calm(), None);
    }
    let spider = s
        .actors
        .iter()
        .find(|a| a.species == Species::Spider)
        .unwrap();
    let (owner, at) = (spider.owner, spider.home);
    damage::impact(&mut s, owner, 24, at, 1., 1.);
    let mut a = Trial {
        scene: Some(Box::new(s)),
        ..Default::default()
    };
    let bytes = snapshot(&a);
    let mut b = Trial::read(&w, &mut bytes.as_slice()).unwrap();
    assert_eq!(
        b.scene
            .as_ref()
            .unwrap()
            .actors
            .iter()
            .skip(1)
            .map(|a| a.species)
            .collect::<Vec<_>>(),
        roster
    );
    for _ in 0..5 {
        same_motion(&a, &b);
        for t in [&mut a, &mut b] {
            t.scene
                .as_mut()
                .unwrap()
                .advance(&w, c, 0.025, calm(), None);
        }
    }
}

#[test]
fn legacy_creature_section_without_orders_still_restores() {
    let (world, camera) = fox_fixture();
    let a = Trial {
        scene: Scene::spawn(&world, camera, true, 1, false).map(Box::new),
        ..Default::default()
    };
    let mut bytes = snapshot(&a);
    assert_eq!(bytes.split_off(bytes.len() - 3), [0, 0, 0]);
    bytes[..8].copy_from_slice(b"FVMOBS01");
    let n = (bytes.len() - 16) as u64;
    bytes[8..16].copy_from_slice(&n.to_le_bytes());
    let mut input = bytes.as_slice();
    let b = Trial::read(&world, &mut input).unwrap();
    assert!(input.is_empty());
    same_motion(&a, &b);
}

#[test]
fn player_orders_survive_replanning_and_save_with_their_body() {
    use winit::keyboard::KeyCode::{F1, F2, F3};
    let (mut world, mut c) = fox_fixture();
    let mut m = Mining::new(false);
    m.companion.scene = Scene::spawn(&world, c, false, 1, false).map(Box::new);
    let start = m.companion.scene.as_ref().unwrap().animal(1).body().at;
    let goal = DVec3::new(start.x + 2.1, 0., start.z);
    c.set_explicit_pose(
        Some((goal + DVec3::Y * 2. - DVec3::Z * 2.).to_array()),
        Some(goal.to_array()),
    );
    assert!(m.creature_overlay(c, 1.5).is_none());
    assert!(m.creature_order(&world, c, F2));
    assert!(m.creature_overlay(c, 1.5).is_some());
    assert!(m.creature_order(&world, c, F3));
    // Save twice, once with an unfinished search and again during locomotion.
    for ticks in [1, 25] {
        for _ in 0..ticks {
            m.companion
                .scene
                .as_mut()
                .unwrap()
                .advance(&world, c, 0.01, calm(), None);
        }
        let bytes = snapshot(&m.companion);
        let mut other = Trial::read(&world, &mut bytes.as_slice()).unwrap();
        same_motion(&m.companion, &other);
        for _ in 0..10 {
            for t in [&mut m.companion, &mut other] {
                t.scene
                    .as_mut()
                    .unwrap()
                    .advance(&world, c, 0.01, calm(), None);
            }
            same_motion(&m.companion, &other);
        }
    }
    // Distant water must not starve planning. Flooding a previously
    // examined cell should restart it even with unchanged solid terrain.
    {
        use frontier_creatures::route::Progress;
        let s = m.companion.scene.as_mut().unwrap();
        assert_eq!(s.orders.progress(), Some(Progress::Walking));
        let soil = world.solid_snapshot();
        world.set_fluid_occupancy([(
            Cell {
                x: 500,
                y: 0,
                z: 500,
            },
            true,
        )]);
        s.advance(&world, c, 0.005, calm(), None);
        assert_eq!(s.orders.progress(), Some(Progress::Walking));
        let near = voxel_grid().checked_cell(goal.to_array()).unwrap();
        world.set_fluid_occupancy([(near, true)]);
        assert!(world.matches_solid_snapshot(&soil));
        s.advance(&world, c, 0.005, calm(), None);
        assert_eq!(s.orders.progress(), Some(Progress::Planning));
        world.set_fluid_occupancy([(near, false)]);
        for _ in 0..10 {
            s.advance(&world, c, 0.01, calm(), None);
        }
        assert_eq!(s.orders.progress(), Some(Progress::Walking));
    }
    // Construct a new wall across the original direct path after walking
    // has started. The actor should continue under its own power.
    let wall = voxel_grid()
        .checked_cell((start + DVec3::X * 1.25).to_array())
        .unwrap();
    world.set_batch((0..=15).flat_map(|y| {
        (-6..=6).map(move |dz| {
            (
                Cell {
                    x: wall.x,
                    y,
                    z: wall.z + dz,
                },
                Material::Stone,
            )
        })
    }));
    let s = m.companion.scene.as_mut().unwrap();
    let mut side = 0f64;
    for _ in 0..420 {
        s.advance(&world, c, 1. / 30., calm(), None);
        let at = s.animal(1).body().at;
        side = side.max((at.z - start.z).abs());
        if (at - goal).with_y(0.).length() < 0.2 {
            break;
        }
    }
    let at = s.animal(1).body().at;
    assert!(
        side > 0.4 && (at - goal).with_y(0.).length() < 0.25,
        "from {start:?} to {goal:?}, got {at:?}, detour {side}"
    );
    assert!(m.creature_order(&world, c, F1));
    assert!(m.creature_overlay(c, 1.5).is_none());
}

#[test]
fn saving_between_a_terrain_edit_and_the_next_creature_tick_preserves_replanning() {
    use crate::{mining::session, play_water::Interactions};
    use frontier_creatures::route::Progress;
    use winit::keyboard::KeyCode::F3;
    let (mut world, mut camera) = fox_fixture();
    let mut m = Mining::new(false);
    let scene = Scene::spawn(&world, camera, false, 1, false).unwrap();
    let start = scene.animal(1).body().at.with_y(0.);
    let goal = start + DVec3::X * 2.1;
    camera.set_explicit_pose(
        Some((goal + DVec3::Y * 2. - DVec3::Z * 2.).to_array()),
        Some(goal.to_array()),
    );
    m.companion.scene = Some(Box::new(scene));
    assert!(m.creature_order(&world, camera, F3));
    let step = |m: &mut Mining, w: &World| {
        m.companion
            .scene
            .as_mut()
            .unwrap()
            .advance(w, camera, 0.01, calm(), None);
    };
    for _ in 0..24 {
        step(&mut m, &world);
    }
    let progress = |m: &Mining| m.companion.scene.as_ref().unwrap().orders.progress();
    let near = voxel_grid()
        .checked_cell((start + DVec3::X).to_array())
        .unwrap();
    for (edit, expected) in [
        (Cell { x: 500, ..near }, Progress::Walking),
        (near, Progress::Planning),
    ] {
        world.set_batch((0..16).map(|y| (Cell { y, ..edit }, Material::Stone)));
        let data = session::encode(&world, &m, &mut Interactions::default()).unwrap();
        let (w, mut resumed, _) =
            session::load(World::empty(7), false, vec![], Some(&data)).unwrap();
        assert_eq!(progress(&m), Some(Progress::Walking));
        assert_eq!(progress(&resumed), Some(expected));
        step(&mut m, &world);
        step(&mut resumed, &w);
        same_motion(&m.companion, &resumed.companion);
    }
}

#[test]
fn blueprint_is_embedded_and_restored_without_file_access() {
    let (w, c) = fox_fixture();
    let seed = individual_seed(w.seed(), 1);
    let text = frontier_creatures::blueprint::BEETLE.replace("Jewel beetle", "Dune beetle");
    let rig = frontier_creatures::blueprint::Blueprint::parse(&text)
        .unwrap()
        .build(seed, voxel_size())
        .unwrap();
    let mut scene = Scene::empty(&w);
    let at = DVec3::new(0., rig.clearance, 3.);
    scene.register(Owner::Walker(1), Species::Custom, &rig, at, w.seed());
    scene.actors[0].definition = Some(text.clone());
    scene.pack.insert(1, Animal::new(rig, at).unwrap()).unwrap();
    scene.advance(&w, c, 1. / 30., calm(), None);
    let mut a = Trial {
        scene: Some(Box::new(scene)),
        ..Default::default()
    };
    let mut bytes = snapshot(&a);
    let mut b = Trial::read(&w, &mut bytes.as_slice()).unwrap();
    assert_eq!(
        b.scene.as_ref().unwrap().animal(1).rig().trunk.name,
        "Dune beetle"
    );
    for _ in 0..10 {
        for t in [&mut a, &mut b] {
            t.scene.as_mut().unwrap().advance(&w, c, 0.02, calm(), None);
        }
        same_motion(&a, &b);
    }
    let i = bytes
        .windows(text.len())
        .position(|w| w == text.as_bytes())
        .unwrap();
    bytes[i..i + 2].copy_from_slice(b"[]");
    assert!(Trial::read(&w, &mut bytes.as_slice()).is_err());
    bytes[i - 8..i].copy_from_slice(&u64::MAX.to_le_bytes());
    assert!(Trial::read(&w, &mut bytes.as_slice()).is_err());
}

#[test]
fn tenth_leg_weakness_does_not_alias_another_actuator_or_break_reload() {
    let (w, c) = fox_fixture();
    let mut template: serde_json::Value =
        serde_json::from_str(frontier_creatures::blueprint::BEETLE).unwrap();
    let legs = template["legs"].as_array_mut().unwrap();
    for x in [-1, 1] {
        let mut leg = legs[1].clone();
        leg["socket"][0] = x.into();
        leg["foot"][0] = (x * 3).into();
        legs.push(leg);
    }
    let text = template.to_string();
    let r = frontier_creatures::blueprint::Blueprint::parse(&text)
        .unwrap()
        .build(individual_seed(w.seed(), 1), voxel_size())
        .unwrap();
    assert_eq!(r.limbs.len(), 10);
    let at = DVec3::new(0., r.clearance, 3.);
    let mut s = Scene::empty(&w);
    s.register(Owner::Walker(1), Species::Custom, &r, at, w.seed());
    s.actors[0].definition = Some(text);
    s.pack.insert(1, Animal::new(r, at).unwrap()).unwrap();
    damage::impact(&mut s, Owner::Walker(1), 30, at, 1., 1.);
    s.advance(&w, c, 0.017, calm(), None);
    let a = Trial {
        scene: Some(Box::new(s)),
        ..Default::default()
    };
    let b = Trial::read(&w, &mut snapshot(&a).as_slice()).unwrap();
    same_motion(&a, &b);
    let feet = b.scene.as_ref().unwrap().animal(1).feet();
    assert_eq!(feet[9].strength(), 0.08);
    assert!(feet[..9].iter().all(|f| f.strength() == 1.));
}

#[test]
fn arrow_controls_change_walk_flight_and_release_without_teleporting() {
    use winit::keyboard::KeyCode::*;
    let (w, c) = fox_fixture();
    let mut m = Mining::new(false);
    m.companion.scene = Scene::spawn(&w, c, true, 1, false).map(Box::new);
    let start = m.companion.scene.as_ref().unwrap().animal(1).body().at;
    assert!(!m.creature_motor_key(ArrowUp, true));
    assert!(m.creature_order(&w, c, F2));
    assert!(m.creature_motor_key(ArrowUp, true));
    assert_eq!(
        m.companion.scene.as_ref().unwrap().animal(1).body().at,
        start
    );
    for _ in 0..30 {
        m.companion
            .scene
            .as_mut()
            .unwrap()
            .advance(&w, c, 1. / 30., calm(), None);
    }
    assert!(m.companion.scene.as_ref().unwrap().animal(1).body().at.x > start.x + 0.23);
    // Held keys belong to the current window. Saves preserve the controller
    // and heading but never synthesize a key press on load.
    let mut restored = Trial::read(&w, &mut snapshot(&m.companion).as_slice()).unwrap();
    m.release_creature_keys();
    for _ in 0..10 {
        for t in [&mut restored, &mut m.companion] {
            t.scene.as_mut().unwrap().advance(&w, c, 0.01, calm(), None);
        }
        same_motion(&m.companion, &restored);
    }
    assert!(m.creature_order(&w, c, F2));
    assert!(m.creature_motor_key(ArrowUp, true));
    assert!(m.creature_motor_key(PageUp, true));
    assert!(m.creature_motor_key(ArrowLeft, true));
    let f = m.companion.scene.as_ref().unwrap().flyer.as_ref().unwrap();
    let (start, h) = (f.bird.body().at, f.heading);
    for _ in 0..18 {
        m.companion
            .scene
            .as_mut()
            .unwrap()
            .advance(&w, c, 1. / 30., calm(), None);
    }
    let f = m.companion.scene.as_ref().unwrap().flyer.as_ref().unwrap();
    assert!(f.heading - h > 1. && f.bird.body().at.distance(start) > 0.1);
    assert!(m.creature_order(&w, c, F1));
    assert!(!m.creature_motor_key(ArrowUp, true));
}
#[test]
fn a_selected_koi_uses_the_solved_swimmer_and_can_be_released() {
    use winit::keyboard::KeyCode::*;
    let mut w = World::empty(44);
    let mut c = Camera::fixture();
    c.set_explicit_pose(Some([0., 2., 0.]), Some([0., 1.9, 3.2]));
    w.set_fluid_occupancy((-25..=25).flat_map(|x| {
        (13..=45).flat_map(move |y| (18..=72).map(move |z| (Cell { x, y, z }, true)))
    }));
    let mut m = Mining::new(false);
    m.companion.scene = Scene::spawn(&w, c, false, 0, true).map(Box::new);
    assert!(m.creature_order(&w, c, F2));
    assert!(!m.creature_order(&w, c, F3));
    assert!(m.creature_motor_key(PageDown, true));
    assert!(m.creature_motor_key(ArrowRight, true));
    assert!(m.creature_motor_key(ArrowUp, true));
    let s = m.companion.scene.as_mut().unwrap();
    let k = s.koi.as_ref().unwrap();
    let (start, h) = (k.swimmer.body().at, k.heading);
    for _ in 0..18 {
        s.advance(&w, c, 1. / 30., calm(), None);
    }
    let k = s.koi.as_ref().unwrap();
    assert!(k.heading < h - 0.6 && k.swimmer.body().at.distance(start) > 0.03);
    let b = Trial::read(&w, &mut snapshot(&m.companion).as_slice()).unwrap();
    same_motion(&m.companion, &b);
    assert!(m.creature_order(&w, c, F1));
}

#[test]
fn custom_flight_and_swimming_models_round_trip_without_external_files() {
    use frontier_creatures::{
        blueprint::{Controller, KINGFISHER, TROUT},
        swim::Swimmer,
    };
    let (w, camera) = fox_fixture();
    let mut s = Scene::empty(&w);
    let seed = w.seed();
    let at = camera.position + DVec3::Y * 4.;
    let rig = blueprint::model(Controller::Fly, KINGFISHER, seed as u32 ^ 0x1de8_97ad).unwrap();
    s.register(Owner::Flyer, Species::Conure, &rig, at, seed);
    s.actors[0].definition = Some(KINGFISHER.into());
    s.flyer = Some(Flyer {
        bird: Bird::from_rig(rig, at).unwrap(),
        heading: 0.,
        floor: None,
        alert: 0.,
    });
    let at = at + DVec3::Z * 5.;
    let rig = blueprint::model(Controller::Swim, TROUT, individual_seed(seed, 0x6b6f69)).unwrap();
    s.register(Owner::Koi, Species::Koi, &rig, at, seed);
    s.actors[1].definition = Some(TROUT.into());
    s.koi = Some(fish::Koi {
        swimmer: Swimmer::new(rig, at).unwrap(),
        birth: 0,
        center: at,
        right: DVec3::X,
        forward: DVec3::Z,
        heading: 0.,
        flees: 0.,
    });
    s.publish();
    let mut a = Trial {
        scene: Some(Box::new(s)),
        ..Default::default()
    };
    let bytes = snapshot(&a);
    let mut input = bytes.as_slice();
    let mut b = Trial::read(&w, &mut input).unwrap();
    assert!(input.is_empty());
    same_motion(&a, &b);
    for t in [&mut a, &mut b] {
        t.scene
            .as_mut()
            .unwrap()
            .advance(&w, camera, 0.025, calm(), None);
    }
    same_motion(&a, &b);
    assert!(blueprint::model(Controller::Walk, TROUT, 0).is_err());
    assert!(blueprint::model(Controller::Fly, TROUT, 0).is_err());
    assert!(blueprint::model(Controller::Swim, KINGFISHER, 0).is_err());
    let mut broken = bytes;
    let i = broken
        .windows(KINGFISHER.len())
        .position(|x| x == KINGFISHER.as_bytes())
        .unwrap();
    broken[i] = b']';
    assert!(Trial::read(&w, &mut broken.as_slice()).is_err());
}

#[test]
fn wild_flock_and_school_restore_every_motor_after_damage_and_camera_departure() {
    use winit::keyboard::KeyCode;
    for lake in [false, true] {
        let mut world = World::empty(44);
        let mut camera = Camera::fixture();
        camera.set_explicit_pose(Some([0., 2., 0.]), Some([0., 1.9, 3.2]));
        if lake {
            world.set_fluid_occupancy((-52..=52).flat_map(|x| {
                (6..=47).flat_map(move |y| (4..=104).map(move |z| (Cell { x, y, z }, true)))
            }));
        }
        let scene = Scene::spawn_with(&world, camera, !lake, &[], lake, true).unwrap();
        let n = scene.actors.len();
        assert!(n >= 6);
        let mut mine = Mining::default();
        mine.companion.scene = Some(Box::new(scene));
        for i in 0..n {
            assert!(mine.creature_order(&world, camera, KeyCode::F2));
            assert!(mine.creature_motor_key(KeyCode::ArrowRight, true));
            let s = mine.companion.scene.as_mut().unwrap();
            let who = if lake {
                Owner::School(i)
            } else {
                Owner::Flock(i)
            };
            assert!(s.orders.drive(who, 1.).is_some());
            assert!(mine.creature_motor_key(KeyCode::ArrowRight, false));
        }
        assert!(mine.creature_order(&world, camera, KeyCode::F1));
        let s = mine.companion.scene.as_mut().unwrap();
        for _ in 0..6 {
            s.advance(&world, camera, 1. / 30., calm(), None);
        }
        let who = s.actors[2].owner;
        let at = s.models[s.actors[2].parts.start].model_pose().0;
        let before = s.models.len();
        damage::impact(s, who, 1, at, 10., 0.001);
        assert!(s.actors[2].damage.active());
        assert!(s
            .actors
            .iter()
            .enumerate()
            .all(|(i, a)| i == 2 || !a.damage.active()));
        s.advance(&world, camera, 1. / 30., calm(), None);
        let mut a = mine.companion;
        let buf = snapshot(&a);
        assert!(buf.starts_with(b"FVMOBS03"));
        let mut b = Trial::read(&world, &mut buf.as_slice()).unwrap();
        same_motion(&a, &b);
        let mut far = camera;
        far.position += DVec3::X * 1000.;
        for _ in 0..8 {
            a.scene
                .as_mut()
                .unwrap()
                .advance(&world, camera, 1. / 30., calm(), None);
            b.scene
                .as_mut()
                .unwrap()
                .advance(&world, far, 1. / 30., calm(), None);
            same_motion(&a, &b);
        }
        assert_eq!(b.scene.as_ref().unwrap().models.len(), before);
    }
}

#[test]
fn wild_hunt_and_native_grazing_are_real_world_interactions() {
    if !frontier_world::volume_fbm::earth::enabled() {
        return;
    }
    for hunt in [true, false] {
        let mut camera = Camera::fixture();
        let (mut world, roster) = if hunt {
            camera.set_explicit_pose(
                Some([-10531.1308, 122.8, -10001.26379]),
                Some([-10525.1308, 121.2, -9995.26379]),
            );
            (
                frontier_habitat::world(1270969192),
                vec![
                    Species::Fox,
                    Species::Meerkat,
                    Species::Meerkat,
                    Species::Meerkat,
                    Species::Meerkat,
                ],
            )
        } else {
            camera.set_explicit_pose(
                Some([11151.8271, 6.3125, 19224.0745]),
                Some([11155.5142, 5.0125, 19228.5517]),
            );
            (frontier_habitat::world(3744885251), vec![Species::Deer; 6])
        };
        let mut s = Scene::spawn_with(&world, camera, false, &roster, false, true)
            .expect("wildlife in surveyed habitat");
        assert!(
            s.actors.len() >= 3,
            "found only {} actors hunt={hunt}",
            s.actors.len()
        );
        let n = s.actors.len();
        let mut grazed = Vec::new();
        let mut twice =
            hunt.then(|| Scene::spawn_with(&world, camera, false, &roster, false, true).unwrap());
        for _ in 0..180 {
            s.advance(&world, camera, 1. / 30., calm(), None);
            grazed.extend(s.consume(&mut world));
            if let Some(t) = &mut twice {
                for _ in 0..2 {
                    t.advance(&world, camera, 1. / 60., calm(), None);
                    assert!(t.consume(&mut world).is_empty());
                }
            }
        }
        if let Some(t) = twice {
            let (mut slow, mut fast) = (vec![], vec![]);
            s.write_record(&mut slow, Some(&world)).unwrap();
            t.write_record(&mut fast, Some(&world)).unwrap();
            assert!(slow == fast, "frame batching changed the hunt");
            assert!(s.actors.iter().any(|a| a.caught && a.damage.active()));
        }
        let mut a = Trial {
            scene: Some(Box::new(s)),
            ..Default::default()
        };
        let mut m = Mining::default();
        m.companion = a;
        let report = m.wildlife_report().unwrap();
        if hunt {
            assert!(
                report["pursuit_actor_ticks"].as_u64().unwrap() > 0
                    && report["flee_actor_ticks"].as_u64().unwrap() > 0
                    && report["captures"].as_u64().unwrap() > 0,
                "{report}"
            );
            assert!(grazed.is_empty());
        } else {
            assert!(!grazed.is_empty(), "{report}");
            assert!(grazed.iter().all(|&c| world.material(c) == Material::Air));
            world.set(grazed[0], Material::Leaf);
            assert_eq!(wildlife::forage(&world, grazed[0]), Material::Air);
        }
        a = m.companion;
        let mut b = Trial::read(&world, &mut snapshot(&a).as_slice()).unwrap();
        same_motion(&a, &b);
        for t in [&mut a, &mut b] {
            let s = t.scene.as_mut().unwrap();
            assert_eq!(s.actors.len(), n);
            s.advance(&world, camera, 1. / 30., calm(), None);
        }
        same_motion(&a, &b);
    }
}
