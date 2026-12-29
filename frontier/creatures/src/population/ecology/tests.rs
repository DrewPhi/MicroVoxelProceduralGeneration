use super::*;
use crate::{checkpoint::Motion, deer, fox, meerkat, Animal, VoxelGrid};

#[derive(Default)]
struct Habitat {
    wall: bool,
    plants: bool,
}
impl Terrain for Habitat {
    fn grid(&self) -> VoxelGrid {
        VoxelGrid::DEFAULT
    }
    fn material(&self, c: Cell) -> Material {
        if c.y < 0 || self.wall && c.x == 0 {
            Material::Stone
        } else {
            Material::Air
        }
    }
    // Exercise the collision-only terrain provider.
    fn forage(&self, c: Cell) -> Material {
        if self.plants && c.y == 0 {
            Material::Leaf
        } else {
            self.material(c)
        }
    }
}

fn add(pack: &mut Population, id: u64, role: Role, x: f64, z: f64) {
    let seed = individual_seed(pack.scene.seed, id);
    let rig = match role {
        Role::Grazer => deer(seed),
        Role::Hunter => fox(seed),
        Role::Prey => meerkat::rig(seed),
    };
    let at = V::new(x, rig.clearance, z);
    pack.insert(id, Animal::new(rig, at).unwrap()).unwrap();
    pack.set_ecology(id, role, at).unwrap();
}

fn snapshot(p: &Population) -> Vec<u8> {
    let mut bytes = vec![];
    for (_, a) in p.animals() {
        a.write_motion(&mut bytes);
    }
    p.write_motion(&mut bytes);
    bytes
}

struct Tree {
    cell: Cell,
    removed: bool,
    wall: bool,
}
impl Terrain for Tree {
    fn grid(&self) -> VoxelGrid {
        VoxelGrid::DEFAULT
    }
    fn material(&self, c: Cell) -> Material {
        if c.y < 0 || self.wall && c.x == self.cell.x - 4 {
            Material::Stone
        } else if c.z == self.cell.z
            && (c.x == self.cell.x + 5
                || c.y == self.cell.y && (1..=5).contains(&(c.x - self.cell.x)))
        {
            Material::Wood
        } else {
            Material::Air
        }
    }
    fn forage(&self, c: Cell) -> Material {
        if c == self.cell && !self.removed {
            Material::Leaf
        } else {
            self.material(c)
        }
    }
}

fn browsing_deer(direction: V) -> (Population, Tree) {
    let mut p = Population::new(68);
    add(&mut p, 1, Role::Grazer, -4., -1.);
    p.members[0].mind.as_mut().unwrap().scan_after = 0;
    let animal = &p.members[0].animal;
    let (neck, _, nose) = animal.neck().unwrap();
    let length = neck.links.iter().map(|(_, d)| d.length()).sum::<f64>() + nose.length();
    let at = animal.body().point(neck.socket + 0.99 * length * direction);
    let cell = VoxelGrid::DEFAULT.checked_cell(at.to_array()).unwrap();
    (
        p,
        Tree {
            cell,
            wall: false,
            removed: false,
        },
    )
}

#[test]
fn deer_browse_elevated_foliage_at_the_physical_muzzle_and_replay() {
    for (i, direction) in [V::new(0.88, 0.475, 0.), V::new(0.81, 0.4, -0.425)]
        .into_iter()
        .enumerate()
    {
        let (mut p, tree) = browsing_deer(direction);
        let (mut restored, _) = browsing_deer(direction);
        let cell = tree.cell;
        assert!(cell.y > 10);
        if i == 1 {
            p.set_browse_target(1, Some(cell)).unwrap();
        }
        p.advance(&tree, None, 48);
        assert_eq!(p.browse_target(1), Some(cell));
        assert_eq!(p.activity(1), Some(Activity::Graze));
        let snap = snapshot(&p);
        let mut input = &snap[..];
        restored.members[0].animal.read_motion(&mut input).unwrap();
        restored.read_motion(&mut input).unwrap();
        assert!(input.is_empty());
        assert_eq!(restored.browse_target(1), Some(cell));
        let mut distance = f64::INFINITY;
        for _ in 0..ticks(1.3) {
            p.step(&tree, None);
            restored.step(&tree, None);
            let tip = p.members[0].animal.muzzle().unwrap();
            distance = tip.distance(V::from_array(cell.center_m()));
            if !p.scene.events.is_empty() {
                break;
            }
        }
        assert_eq!(snapshot(&p), snapshot(&restored));
        assert_eq!(
            p.pop_event(),
            Some(Event::Bite { actor: 1, cell }),
            "tip {distance}m, {direction:?}"
        );
        assert!(distance < 1.4 * p.members[0].animal.rig().pitch);
        assert_eq!(p.browse_target(1), None);
        assert_eq!(p.activity(1), Some(Activity::Rest));
    }
}

#[test]
fn tree_bites_require_live_foliage_in_reach_and_an_unobstructed_path() {
    for mode in 0..4 {
        let (mut p, mut tree) = browsing_deer(V::new(0.88, 0.475, 0.));
        if mode == 3 {
            tree.cell.y += 12;
        }
        p.set_browse_target(1, Some(tree.cell)).unwrap();
        p.advance(&tree, None, 48);
        if mode != 3 {
            assert_eq!(p.browse_target(1), Some(tree.cell));
        }
        match mode {
            0 => tree.removed = true,
            1 => tree.wall = true,
            2 => p.set_drive(1, Some(Drive::default())).unwrap(),
            _ => {}
        }
        p.advance(&tree, None, ticks(1.3) as usize);
        assert_eq!(p.browse_target(1), None);
        assert_eq!(p.pop_event(), None);
    }
}

#[test]
fn foreign_signals_prioritize_a_hunter_without_stealing_capture_ownership() {
    let mut a = Population::new(9);
    let mut b = Population::new(9);
    add(&mut a, 1, Role::Prey, 0., 0.);
    add(&mut b, 1, Role::Hunter, 1., 0.);
    let field = Habitat::default();
    assert!(a.notice(1, V::X, Role::Hunter));
    assert!(!a.notice(1, V::X * 0.1, Role::Prey));
    assert!(b.notice(1, V::ZERO, Role::Prey));
    assert!(!b.notice(1, V::NAN, Role::Prey));
    let mut bytes = vec![];
    b.write_motion(&mut bytes);
    b.members[0].mind.as_mut().unwrap().foreign = None;
    b.read_motion(&mut bytes.as_slice()).unwrap();
    a.step(&field, None);
    b.step(&field, None);
    assert_eq!(a.activity(1), Some(Activity::Flee));
    assert_eq!(b.behavior(1), Some(Behavior::Seek));
    assert_eq!(b.pop_capture(), None);
    b.set_drive(1, Some(Drive::default())).unwrap();
    assert!(!b.notice(1, V::ZERO, Role::Prey));
    assert!(!a.exchange(&mut b, 1, 1));
}

#[test]
fn external_meals_require_a_committed_chase_contact_and_successful_transfer() {
    let field = Habitat::default();
    let mut hunter = Population::new(68);
    add(&mut hunter, 1, Role::Hunter, 0., 0.);
    let mut other = Population::new(68);
    add(&mut other, 1, Role::Prey, 1.4, 0.);
    let at = other.members[0].animal.body().at;
    assert!(hunter.notice(1, at, Role::Prey));
    hunter.step(&field, None);
    assert_eq!(hunter.activity(1), Some(Activity::Chase));
    let never = |_: &mut Population, _: u64| -> bool { panic!("spurious capture") };
    assert!(!hunter.capture_neighbor(&mut other, 1, 1, &field, never));
    let tip = hunter.members[0].animal.muzzle().unwrap();
    let rig = meerkat::rig(68);
    let at = tip - rig.trunk.cells[0].center;
    other.remove(1).unwrap();
    other.insert(1, Animal::new(rig, at).unwrap()).unwrap();
    other.set_ecology(1, Role::Prey, at).unwrap();
    let mut attempted = false;
    assert!(!hunter.capture_neighbor(&mut other, 1, 1, &field, |_, _| {
        attempted = true;
        false
    }));
    assert!(attempted);
    assert_eq!(hunter.activity(1), Some(Activity::Chase));
    other.set_drive(1, Some(Drive::default())).unwrap();
    assert!(!hunter.capture_neighbor(&mut other, 1, 1, &field, never));
    other.set_drive(1, None).unwrap();
    hunter.set_drive(1, Some(Drive::default())).unwrap();
    assert!(!hunter.capture_neighbor(&mut other, 1, 1, &field, never));
    hunter.set_drive(1, None).unwrap();
    assert!(!hunter.capture_neighbor(&mut other, 1, 1, &field, never));
    assert_eq!(hunter.activity(1), Some(Activity::Roam));
}

#[test]
fn exchange_preserves_pair_momentum_across_population_boundaries() {
    let mut a = Population::new(18);
    let mut b = Population::new(18);
    add(&mut a, 4, Role::Hunter, 0., 0.);
    add(&mut b, 4, Role::Hunter, 0.08, 0.);
    assert!(a.exchange(&mut b, 4, 4));
    let va = a.animal_mut(4).unwrap().velocity();
    let vb = b.animal_mut(4).unwrap().velocity();
    assert!(va.length() > 0.);
    assert!((va + vb).length() < 1e-10);
}

#[test]
fn grazing_reaches_real_food_and_respects_edits() {
    let mut field = Habitat {
        plants: true,
        ..Habitat::default()
    };
    let mut p = Population::new(68);
    for i in 0..4 {
        add(&mut p, i, Role::Grazer, -4., i as f64 * 2.);
    }
    let mut ate = [false; 4];
    let mut min_up = [1_f64; 4];
    let mut turned = false;
    for _ in 0..ticks(3.) {
        p.step(&field, None);
        for (id, a) in p.animals() {
            let q = a.body().orientation;
            min_up[id as usize] = min_up[id as usize].min((q * V::Y).y);
            turned |= (q * V::X).x < 0.8;
        }
        while let Some(event) = p.pop_event() {
            let Event::Bite { actor, cell } = event else {
                panic!("unexpected event")
            };
            assert_eq!(cell.y, 0);
            let a = p.animal_mut(actor).unwrap();
            let mouth = a.muzzle().unwrap();
            assert!(
                mouth.distance(V::from_array(cell.center_m())) < 0.22,
                "{mouth:?}"
            );
            assert!((a.body().orientation * V::Y).y > 0.8);
            ate[actor as usize] = true;
        }
    }
    assert!(turned);
    assert!(
        min_up.iter().all(|u| *u > 0.80),
        "meals {ate:?} tilt {min_up:?}"
    );
    assert_eq!(ate, [true; 4]);

    let mut p = Population::new(68);
    add(&mut p, 1, Role::Grazer, 0., 0.);
    for _ in 0..ticks(2.) {
        p.step(&field, None);
        if p.activity(1) == Some(Activity::Graze) {
            break;
        }
    }
    assert_eq!(p.activity(1), Some(Activity::Graze));
    field.plants = false;
    p.advance(&field, None, ticks(2.) as usize);
    assert_eq!(p.pop_event(), None);
    assert_eq!(p.activity(1), Some(Activity::Roam));
}

#[test]
fn alarm_spreads_one_hop_per_sample_then_expires() {
    let mut p = Population::new(10);
    for i in 0..3 {
        add(&mut p, i, Role::Prey, i as f64 * 3.55, 0.);
    }
    let field = Habitat::default();
    p.advance(&field, Some(V::new(-1., 0.4, 0.)), SENSE_PERIOD as usize);
    assert_eq!(p.activity(0), Some(Activity::Flee));
    assert_eq!(p.activity(1), Some(Activity::Herd));
    p.advance(&field, None, SENSE_PERIOD as usize);
    assert_eq!(p.activity(1), Some(Activity::Flee));
    assert_eq!(p.activity(2), Some(Activity::Herd));
    p.step(&field, None);
    assert_eq!(p.activity(2), Some(Activity::Flee));
    p.advance(&field, None, ticks(1.5) as usize);
    for i in 0..3 {
        assert_ne!(p.activity(i), Some(Activity::Flee));
    }
}

#[test]
fn pursuit_requires_sight_and_contact_then_yields_to_host() {
    let mut field = Habitat {
        wall: true,
        ..Habitat::default()
    };
    let mut p = Population::new(68);
    add(&mut p, 0, Role::Hunter, -1.8, -0.18);
    add(&mut p, 1, Role::Prey, 1.8, 0.2);
    p.advance(&field, None, SENSE_PERIOD as usize);
    assert_eq!(p.activity(0), Some(Activity::Roam));
    field.wall = false;
    let mut chase = false;
    let mut escape = false;
    let mut caught = None;
    let mut closest = f64::INFINITY;
    for _ in 0..ticks(12.) {
        p.step(&field, None);
        chase |= p.activity(0) == Some(Activity::Chase);
        escape |= p.activity(1) == Some(Activity::Flee);
        closest = closest.min(
            p.members[0]
                .animal
                .body()
                .at
                .distance(p.members[1].animal.body().at),
        );
        caught = p.pop_event();
        if caught.is_some() {
            break;
        }
    }
    assert!(chase && escape, "closest {closest}");
    assert_eq!(
        caught,
        Some(Event::Capture { hunter: 0, prey: 1 }),
        "closest {closest}"
    );
    assert_eq!(p.activity(0), Some(Activity::Rest));
    assert!(p.remove(1).is_some());
    p.advance(&field, None, ticks(3.) as usize);
    assert_eq!(p.pop_event(), None);
    assert_eq!(p.activity(0), Some(Activity::Roam));
}

#[test]
fn checkpoints_preserve_mid_graze_pending_bites_and_worker_order() {
    let field = Habitat {
        plants: true,
        ..Habitat::default()
    };
    let mut a = Population::new(18);
    let mut b = Population::new(18);
    for i in 0..8 {
        add(&mut a, i, Role::Grazer, -2., i as f64 * 2.);
        add(&mut b, 7 - i, Role::Grazer, -2., (7 - i) as f64 * 2.);
    }
    a.advance(&field, None, ticks(1.7) as usize);
    let saved = snapshot(&a);
    let mut input = &saved[..];
    for m in &mut b.members {
        m.animal.read_motion(&mut input).unwrap();
    }
    b.read_motion(&mut input).unwrap();
    assert!(input.is_empty());
    assert_eq!(snapshot(&b), saved);
    b.set_workers(2);
    for n in [17, 29, 210] {
        a.advance(&field, None, n);
        b.advance(&field, None, n);
        assert_eq!(snapshot(&a), snapshot(&b));
    }
    assert!(!a.scene.events.is_empty());
    assert_eq!(a.scene.events, b.scene.events);
}

#[test]
fn dormant_packs_keep_the_legacy_wire_format() {
    let mut p = Population::new(3);
    p.insert(9, Animal::new(fox(0), V::ZERO).unwrap()).unwrap();
    let mut old = vec![];
    for v in [0_u64, 1, 9] {
        v.write_motion(&mut old);
    }
    p.members[0].write_motion(&mut old);
    false.write_motion(&mut old);
    let mut new = vec![];
    p.write_motion(&mut new);
    assert_eq!(new, old);
    p.set_ecology(9, Role::Hunter, V::ZERO).unwrap();
    p.read_motion(&mut old.as_slice()).unwrap();
    assert_eq!(p.activity(9), None);
}

#[test]
fn perception_stays_local_and_manual_drives_take_precedence() {
    let mut p = Population::new(83);
    for id in 0..64 {
        add(
            &mut p,
            id,
            Role::Prey,
            (id % 8) as f64 * 7.,
            (id / 8) as f64 * 7.,
        );
    }
    let mut batch = super::super::Batch {
        size: 64,
        groups: &mut [&mut p.members[..]],
    };
    p.scene.prepare(&mut batch, &Habitat::default(), None);
    assert!(p.scene.pairs.len() < 64 * 6);
    assert!(p
        .members
        .iter()
        .all(|m| m.mind.as_ref().unwrap().activity == Activity::Roam));
    let drive = Drive {
        gaze: V::Z,
        ..Drive::default()
    };
    p.set_drive(0, Some(drive)).unwrap();
    p.step(&Habitat::default(), Some(V::X));
    assert_eq!(p.behavior(0), Some(Behavior::Controlled));
    assert_eq!(p.members[0].drive.gaze, V::Z);
    assert!(p.set_ecology(0, Role::Prey, V::NAN).is_err());
    assert!(p.set_ecology(81, Role::Prey, V::ZERO).is_err());
}

#[test]
fn sound_between_samples_alerts_the_correct_herd() {
    let mut p = Population::new(93);
    for i in 0..3 {
        add(&mut p, i, Role::Prey, i as f64 * 1.8, 0.);
    }
    p.set_herd(2, 15).unwrap();
    let field = Habitat::default();
    p.step(&field, None);
    assert_eq!(p.role(2), Some(Role::Prey));
    assert_eq!(p.activity(2), Some(Activity::Roam));
    assert_eq!(p.activity(1), Some(Activity::Herd));
    p.startle(V::new(-1., 0.2, 0.), 1.6).unwrap();
    p.advance(&field, None, SENSE_PERIOD as usize);
    assert_eq!(p.activity(0), Some(Activity::Flee));
    assert_eq!(p.activity(1), Some(Activity::Flee));
    assert_eq!(p.activity(2), Some(Activity::Roam));
    assert!(p.startle(V::NAN, 1.).is_err());
    assert!(p.startle(V::ZERO, f64::INFINITY).is_err());
}

#[test]
fn recovery_precedes_feeding_even_on_a_meadow() {
    let field = Habitat {
        plants: true,
        ..Habitat::default()
    };
    let a = Animal::fallen(deer(68), V::ZERO, crate::Q::from_rotation_x(1.57)).unwrap();
    let mut p = Population::new(68);
    p.insert(1, a).unwrap();
    p.set_ecology(1, Role::Grazer, V::ZERO).unwrap();
    p.members[0].mind.as_mut().unwrap().scan_after = 0;
    p.step(&field, None);
    assert!(p.members[0].animal.recovering());
    for _ in 0..ticks(2.) {
        if !p.members[0].animal.recovering() {
            break;
        }
        assert_ne!(p.activity(1), Some(Activity::Graze));
        assert_eq!(p.pop_event(), None);
        p.step(&field, None);
    }
}

#[test]
fn idle_scan_moves_the_head_without_yawing_the_stance() {
    let mut p = Population::new(68);
    add(&mut p, 1, Role::Prey, 0., 0.);
    let mind = p.members[0].mind.as_mut().unwrap();
    mind.activity = Activity::Rest;
    mind.until = ticks(5.);
    let field = Habitat::default();
    let mut min_z = f64::INFINITY;
    let mut max_z = -min_z;
    for _ in 0..ticks(4.) {
        p.step(&field, None);
        let m = &p.members[0];
        let neck = m.animal.muzzle().unwrap() - m.animal.body().at;
        min_z = min_z.min(neck.z);
        max_z = max_z.max(neck.z);
        assert!(m.drive.heading.abs() < 1e-9);
        assert_eq!(m.drive.velocity, V::ZERO);
    }
    assert!(max_z - min_z > 0.01, "muzzle range {min_z}..{max_z}");
}

#[test]
fn turf_survey_defers_full_vegetation_until_bite() {
    struct Turf(std::cell::Cell<usize>);
    impl Terrain for Turf {
        fn grid(&self) -> VoxelGrid {
            VoxelGrid::DEFAULT
        }
        fn material(&self, c: Cell) -> Material {
            if c.y < 0 {
                Material::Grass
            } else {
                Material::Air
            }
        }
        fn forage(&self, c: Cell) -> Material {
            self.0.set(self.0.get() + 1);
            if c.y == 1 {
                Material::Flower
            } else {
                self.material(c)
            }
        }
    }
    let field = Turf(std::cell::Cell::new(0));
    let mut p = Population::new(68);
    add(&mut p, 1, Role::Grazer, 0., 0.);
    p.members[0].mind.as_mut().unwrap().scan_after = 0;
    p.step(&field, None);
    assert_eq!(p.activity(1), Some(Activity::Graze));
    assert_eq!(field.0.get(), 0);
    for _ in 0..ticks(1.5) {
        p.step(&field, None);
    }
    let Some(Event::Bite { cell, actor: 1 }) = p.pop_event() else {
        panic!("missed flowers")
    };
    assert_eq!(cell.y, 1);
    assert!((1..=16).contains(&field.0.get()));
}

#[test]
fn transfer_on_contact_preserves_pending_vegetation_edits_in_order() {
    let mut p = Population::new(68);
    for (id, role) in [
        Role::Grazer,
        Role::Hunter,
        Role::Prey,
        Role::Grazer,
        Role::Hunter,
        Role::Prey,
    ]
    .into_iter()
    .enumerate()
    {
        add(&mut p, id as u64, role, id as f64, 0.);
    }
    let first = Event::Bite {
        actor: 0,
        cell: Cell { x: -4, y: 9, z: 0 },
    };
    let second = Event::Bite {
        actor: 3,
        cell: Cell { x: 38, y: 1, z: -5 },
    };
    p.scene.events.extend([
        first,
        Event::Capture { hunter: 1, prey: 2 },
        second,
        Event::Capture { hunter: 4, prey: 5 },
    ]);
    let mut bytes = vec![];
    p.write_motion(&mut bytes);
    p.scene.events.clear();
    p.read_motion(&mut bytes.as_slice()).unwrap();
    assert_eq!(p.pop_capture(), Some((1, 2)));
    p.remove(2).unwrap();
    assert_eq!(p.pop_capture(), Some((4, 5)));
    p.remove(5).unwrap();
    assert_eq!(p.pop_capture(), None);
    assert_eq!(p.pop_event(), Some(first));
    assert_eq!(p.pop_event(), Some(second));
    assert_eq!(p.pop_event(), None);
}

#[test]
fn control_release_and_removal_cancel_pending_pursuits() {
    let field = Habitat::default();
    let mut p = Population::new(68);
    add(&mut p, 1, Role::Hunter, 0., 0.);
    add(&mut p, 2, Role::Prey, 2., 0.);
    p.step(&field, None);
    assert_eq!(p.activity(1), Some(Activity::Chase));
    p.remove(2).unwrap();
    assert_eq!(p.activity(1), Some(Activity::Roam));
    let rig = meerkat::rig(68);
    let at = V::new(2., rig.clearance, 0.);
    p.insert(2, Animal::new(rig, at).unwrap()).unwrap();
    p.set_drive(
        1,
        Some(Drive {
            enabled: false,
            ..Drive::default()
        }),
    )
    .unwrap();
    p.step(&field, None);
    assert!(!p.members[0].drive.enabled);
    p.set_drive(1, None).unwrap();
    p.advance(&field, None, SENSE_PERIOD as usize);
    assert!(p.members[0].drive.enabled);
    assert_eq!(p.activity(1), Some(Activity::Roam));
    assert_eq!(p.behavior(2), Some(Behavior::Forage));
    assert_eq!(p.pop_capture(), None);
}

#[test]
fn queued_time_advances_needs_without_inventing_a_meal() {
    let mut p = Population::new(79);
    add(&mut p, 1, Role::Grazer, 0., 0.);
    p.startle(V::X, 12.).unwrap();
    let before = p.animals().next().unwrap().1.body().at;
    let expiry = p.members[0].fleeing_until;
    assert!(expiry > 0);
    p.members[0].mind.as_mut().unwrap().hunger = 0.;
    p.elapse_unobserved(10 * 240);
    let mind = p.members[0].mind.as_ref().unwrap();
    assert!((mind.hunger - 10. / 21.).abs() < 1e-10);
    assert!(p.scene.tick > expiry);
    assert_eq!(p.animals().next().unwrap().1.body().at, before);
    assert!(p.pop_event().is_none());
    p.elapse_unobserved(120 * 240);
    assert_eq!(p.members[0].mind.as_ref().unwrap().hunger, 1.);
    assert!(p.pop_event().is_none());
}
