use super::*;

const KEY: Key = Key {
    x: 2,
    z: -7,
    habitat: Habitat::Herd,
};

fn family(w: &World, species: Species, founders: u64, at: DVec3) -> Box<Scene> {
    let seed = KEY.anchor(w.seed()).seed;
    let mut s = Box::new(Scene::seeded(seed));
    s.wild.enabled = true;
    for id in 1..=founders {
        let rig = blueprint::build(species, individual_seed(seed, id))
            .unwrap()
            .0;
        let home = at + DVec3::new(0., rig.clearance, 2. * (id - 1) as f64);
        s.register(Owner::Walker(id), species, &rig, home, seed);
        s.pack.insert(id, Animal::new(rig, home).unwrap()).unwrap();
        wildlife::assign_actor(&mut s.pack, id, &s.actors[id as usize - 1], home);
        s.pack.set_goal(id, Some(home)).unwrap();
    }
    s.publish();
    for _ in 0..25 {
        let air = Air {
            frame: None,
            fraction: 0.,
            fallback: Vec3::ZERO,
        };
        s.advance(w, Camera::fixture(), 1. / 30., air, None);
        if (1..=founders).all(|i| ready(&s, w, i as u8)) {
            return s;
        }
    }
    panic!("founders never settled");
}

fn reload(s: &Scene, w: &World, p: Presentation) -> Box<Scene> {
    let mut bytes = vec![];
    s.write_record(&mut bytes, Some(w)).unwrap();
    let mut src = bytes.as_slice();
    let result = Scene::read_record(w, KEY.anchor(w.seed()).seed, &mut src, p).unwrap();
    assert!(src.is_empty());
    result
}

#[test]
fn feeding_gates_real_offspring_across_park_resume_and_replay() {
    let mut w = World::empty(68);
    w.set_batch(
        (-92..=92).flat_map(|x| (-92..=92).map(move |z| (Cell { x, y: -1, z }, Material::Grass))),
    );
    let mut s = family(&w, Species::Deer, 2, DVec3::ZERO);
    advance(&mut s, KEY, &w, 24 * SECOND, &[]);
    assert_eq!(s.life.pending, None);
    s.wild.bites = 1;
    advance(&mut s, KEY, &w, SECOND, &[]);
    assert_eq!(s.life.pending, Some([1, 2]));
    s.life.defer_time(75 * SECOND);
    let mut parked = reload(&s, &w, Presentation::PhysicsOnly);
    for a in [&mut s, &mut parked] {
        advance(a, KEY, &w, 1, &[]);
        assert_eq!(a.life.lineage, vec![[1, 2]]);
        assert_eq!(a.pack.len(), 3);
        assert_eq!(a.pack.role(3), Some(Role::Grazer));
        assert_ne!(a.animal(1).body().at, a.animal(3).body().at);
    }
    assert!(parked.models.is_empty());
    let mut restored = reload(&parked, &w, Presentation::Visible);
    assert_eq!(restored.models.len(), s.models.len());
    assert_eq!(restored.animal(3).body().at, s.animal(3).body().at);
    advance(&mut restored, KEY, &w, 100 * SECOND, &[]);
    assert!(restored.life.pending.is_none());
    restored.wild.bites = 5;
    for _ in 0..6 {
        advance(&mut restored, KEY, &w, 100 * SECOND, &[]);
    }
    assert_eq!(restored.life.births(), BROOD);
    assert_eq!(restored.pack.len(), 2 + BROOD);
    assert_eq!(
        reload(&restored, &w, Presentation::Visible).life.births(),
        BROOD
    );
}

#[test]
fn either_founder_can_be_the_one_near_the_shelter() {
    let mut w = World::empty(68);
    w.set_batch(
        (-32..=32).flat_map(|x| (-32..=160).map(move |z| (Cell { x, y: -1, z }, Material::Sand))),
    );
    let mut s = family(&w, Species::Meerkat, 2, DVec3::ZERO);
    // Founder 2 stands two metres closer to a completed scrape.
    s.life.site = Some(Site {
        builder: 2,
        anchor: cell(DVec3::Z * 9.).unwrap(),
        axis: 0,
        mask: (1 << 12) - 1,
        timeout: 0,
        building: false,
    });
    s.life.cuts = 12;
    assert!(!s.life.supplied(&s, &w, 1, &[]));
    assert!(s.life.supplied(&s, &w, 2, &[]));
    assert!(s.life.pair_ready(&s, &w, [2, 1], &[]));
    advance(&mut s, KEY, &w, 24 * SECOND, &[]);
    assert_eq!(s.life.pending, Some([1, 2]));
}

#[test]
fn blocked_delivery_waits_across_reload_without_losing_the_pair() {
    let mut w = World::empty(68);
    w.set_batch(
        (-92..=92).flat_map(|x| (-92..=92).map(move |z| (Cell { x, y: -1, z }, Material::Grass))),
    );
    let mut s = family(&w, Species::Deer, 2, DVec3::ZERO);
    s.wild.bites = 1;
    advance(&mut s, KEY, &w, 24 * SECOND, &[]);
    assert!(!s.life.delivery_due(SECOND));
    s.life.defer_time(75 * SECOND);
    assert!(s.life.delivery_due(1));
    let probes = std::cell::Cell::new(0);
    advance_avoiding(&mut s, KEY, &w, 1, &[], &|at, radius| {
        assert!(at.is_finite() && radius > 0. && radius.is_finite());
        probes.set(probes.get() + 1);
        true
    });
    assert!(probes.get() > 0);
    assert_eq!(s.life.pending, Some([1, 2]));
    assert_eq!(s.pack.len(), 2);
    let mut s = reload(&s, &w, Presentation::PhysicsOnly);
    advance_avoiding(&mut s, KEY, &w, SECOND, &[], &|_, _| false);
    assert_eq!(s.life.lineage, vec![[1, 2]]);
    assert_eq!(s.pack.len(), 3);
    assert!(!s.life.delivery_due(u64::MAX));
}

#[test]
fn corrupt_lineage_and_cross_species_pairs_are_refused() {
    let mut w = World::empty(68);
    w.set_batch(
        (-28..=28).flat_map(|x| (-22..=72).map(move |z| (Cell { x, y: -1, z }, Material::Grass))),
    );
    let mut s = family(&w, Species::Deer, 2, DVec3::ZERO);
    s.life.age = 20 * SECOND;
    for pair in [[0, 1], [1, 1], [1, 3], [2, 1], [1, 2]] {
        if pair == [1, 2] {
            s.actors[1].species = Species::Fox;
        }
        let mut bytes = vec![];
        s.life.pending = Some(pair);
        s.life.write(&mut bytes);
        assert!(Family::read(&s, &mut bytes.as_slice()).is_err());
    }
}

// Isolate the addressing and material-ownership tests from Earth climate
// changes with a repeatable, unedited highlands flora provider.
const LEVEL: i64 = 65536;
#[derive(Debug)]
struct Patch {
    plants: bool,
}
impl frontier_world::highlands::HighlandsFlora for Patch {
    fn voxel(&self, cell: Cell) -> Option<PlantVoxel> {
        let material = match cell.y - LEVEL {
            -3..=-1 => Material::Sand,
            1 if self.plants => Material::Leaf,
            _ => return None,
        };
        Some(PlantVoxel {
            cell,
            material,
            color: material.color(),
        })
    }
}

fn patch(species: Species) -> (World, Box<Scene>) {
    let w = World::highlands(19).with_highlands_flora(std::sync::Arc::new(Patch {
        plants: species == Species::Spider,
    }));
    let s = family(&w, species, 1, DVec3::Y * LEVEL as f64 * voxel_size());
    (w, s)
}

#[test]
fn fixed_posture_dig_schedule_preserves_frame_overrun() {
    // Isolate scheduling from changes to the paw poses. A 40-tick
    // stroke is exactly five 30 fps frames but spans 1 2/3 at 10 fps.
    let (world, family) = patch(Species::Meerkat);
    let run = |ticks| {
        let mut w = world.clone();
        let mut s = reload(&family, &w, Presentation::Visible);
        let mut edits = advance(&mut s, KEY, &w, 8 * SECOND, &[]).commit(&mut w);
        for _ in 0..SECOND / ticks {
            edits.extend(advance(&mut s, KEY, &w, ticks, &[]).commit(&mut w));
        }
        assert_eq!(edits.len(), 7);
        (edits, s.life.age, s.life.next)
    };
    assert_eq!(run(8), run(24));
}

#[test]
fn burrow_strokes_require_live_bracing_and_never_cut_construction() {
    let (mut w, mut s) = patch(Species::Meerkat);
    let revision = w.revision();
    let work = advance(&mut s, KEY, &w, 30 * SECOND, &[]);
    let Work::Excavate(c, Material::Sand) = work else {
        panic!("no soil stroke")
    };
    assert_eq!(w.revision(), revision, "planning mutated terrain");
    let mut authored = w.clone();
    authored.replay_terrain_edits([(c, Material::Sand)]);
    assert!(Work::Excavate(c, Material::Sand)
        .commit(&mut authored)
        .is_empty());
    assert_eq!(work.commit(&mut w), vec![c]);
    assert_eq!(w.material(c), Material::Air);
    let mut s = reload(&s, &w, Presentation::Visible);
    for _ in 0..11 {
        let changes = advance(&mut s, KEY, &w, SECOND / 6, &[]).commit(&mut w);
        assert_eq!(changes.len(), 1);
    }
    assert_eq!(s.life.stats(), (0, 12, 0));
    assert!(s.life.site.as_ref().unwrap().complete(Den::Burrow));
    w.set(c, Material::Wood);
    let site = s.life.site.as_mut().unwrap();
    site.inspect(&w, Den::Burrow);
    assert!(!site.complete(Den::Burrow));
}

#[test]
fn nests_move_natural_foliage_in_one_revision_without_stealing_bites() {
    let (mut w, mut s) = patch(Species::Spider);
    let mut controls = reload(&s, &w, Presentation::Visible);
    let Work::Transfer {
        source,
        dest,
        material,
    } = advance(&mut controls, KEY, &w, 8 * SECOND, &[])
    else {
        panic!("no gathering stroke")
    };
    assert_eq!(w.material(source), Material::Leaf);
    assert_eq!(w.material(dest), Material::Air);
    let mut replaced = w.clone();
    replaced.replay_terrain_edits([(source, material)]);
    assert!(Work::Transfer {
        source,
        dest,
        material
    }
    .commit(&mut replaced)
    .is_empty());
    assert_eq!(replaced.material(dest), Material::Air);
    let mut obstructed = w.clone();
    obstructed.set(dest, Material::Wood);
    assert!(Work::Transfer {
        source,
        dest,
        material
    }
    .commit(&mut obstructed)
    .is_empty());
    assert_eq!(obstructed.material(source), Material::Leaf);
    let mut first = None;
    for _ in 0..6 {
        let rev = w.revision();
        let before = w.edit_cursor();
        let changed = advance(
            &mut s,
            KEY,
            &w,
            if first.is_none() {
                8 * SECOND
            } else {
                SECOND / 6
            },
            &[source],
        )
        .commit(&mut w);
        assert_eq!(changed.len(), 2);
        // Counter allocation is shared with the two branches above.
        // Compare direct parent edits and every subsequent atomic step.
        let mut observed = w.edit_candidates(&before).unwrap();
        observed.sort_unstable();
        let mut expected = changed.clone();
        expected.sort_unstable();
        assert_eq!(observed, expected);
        if first.is_some() {
            assert_eq!(w.revision(), rev + 1);
        }
        assert!(!changed.contains(&source));
        assert_eq!(w.material(changed[0]), Material::Air);
        assert_eq!(w.material(changed[1]), Material::Leaf);
        first.get_or_insert(changed[1]);
    }
    assert_eq!(s.life.stats(), (0, 0, 6));
    let mut s = reload(&s, &w, Presentation::Visible);
    let site = s.life.site.as_mut().unwrap();
    assert!(site.complete(Den::Nest));
    w.set(first.unwrap(), Material::Air);
    site.inspect(&w, Den::Nest);
    assert!(!site.complete(Den::Nest));
}

#[test]
fn earth_dune_recognition_preserves_authored_stone_and_enables_native_strokes() {
    if !frontier_world::volume_fbm::earth::enabled() {
        return;
    }
    // The erg entrance from creature_burrow. Use actual Earth occupancy.
    let mut w = crate::highlands::world(1270969192);
    let bed = Cell {
        x: -168443,
        y: 1947,
        z: -160008,
    };
    let foot = center(bed) + DVec3::Y * voxel_size() * 0.5;
    assert_eq!(w.material(bed), Material::Stone);
    let p = IVec3::from_array(crate::highland_edits::point(bed).unwrap());
    assert_eq!(
        surface(&w, foot, Material::Stone),
        Material::Sand,
        "weather at site: {:?}",
        bed::weather(w.seed() as u32, p)
    );
    let at = DVec3::new(-168443., 1948., -160008.) * voxel_size();
    let mut s = family(&w, Species::Meerkat, 1, at);
    let work = advance(&mut s, KEY, &w, 8 * SECOND, &[]);
    let Work::Excavate(c, Material::Stone) = work else {
        panic!("no reachable dune stroke")
    };
    assert_eq!(work.commit(&mut w), [c]);
    assert_eq!(w.material(c), Material::Air);
    w.replay_terrain_edits([(bed, Material::Stone)]);
    assert_eq!(surface(&w, foot, Material::Stone), Material::Stone);
}

#[test]
fn grounded_legless_founders_use_embedded_definition_for_their_young() {
    let mut w = World::empty(68);
    w.set_batch(
        (-92..=92).flat_map(|x| (-92..=92).map(move |z| (Cell { x, y: -1, z }, Material::Grass))),
    );
    let seed = KEY.anchor(w.seed()).seed;
    let text = frontier_creatures::blueprint::ADDER.replacen(
        '{',
        r#"{"wildlife":{"habitat":"land","group":2,"diet":"plants","breed":true},"#,
        1,
    );
    let d = species::Definition::parse(text.clone()).unwrap();
    let mut s = Scene::seeded(seed);
    s.wild.enabled = true;
    s.profile = Some(d.spec);
    for id in 1..=2 {
        let rig = d
            .model
            .build(individual_seed(seed, id), voxel_size())
            .unwrap();
        let at = DVec3::new(0., rig.clearance, (id - 1) as f64 * 1.5);
        s.register(Owner::Walker(id), Species::Custom, &rig, at, seed);
        let a = &mut s.actors[id as usize - 1];
        a.definition = Some(text.clone());
        s.pack.insert(id, Animal::new(rig, at).unwrap()).unwrap();
        wildlife::assign_actor(&mut s.pack, id, a, at);
    }
    s.publish();
    assert!(!ready(&s, &World::empty(68), 1));
    assert!(ready(&s, &w, 1));
    s.wild.bites = 1;
    advance(&mut s, KEY, &w, 30 * SECOND, &[]);
    assert_eq!(s.life.pending, Some([1, 2]));
    advance(&mut s, KEY, &w, 61 * SECOND, &[]);
    let restored = reload(&s, &w, Presentation::Visible);
    assert_eq!(restored.life.births(), 1);
    assert_eq!(
        restored.actors[2].definition.as_deref(),
        Some(text.as_str())
    );
    assert!(restored.animal(3).feet().is_empty());
}

#[test]
fn a_parked_nest_edits_the_world_and_resumes_with_identical_cells() {
    let mut w =
        World::highlands(19).with_highlands_flora(std::sync::Arc::new(Patch { plants: true }));
    let n = KEY.anchor(w.seed()).count as u64;
    let mut s = family(
        &w,
        Species::Spider,
        n,
        DVec3::Y * LEVEL as f64 * voxel_size(),
    );
    s.life.defer_time(8 * SECOND);
    let mut e = expedition::Expedition::default();
    e.live.insert(KEY, s);
    assert!(e.park(KEY, &w));
    let step = |e: &mut expedition::Expedition, w: &mut World| {
        e.advance(
            w,
            Camera::fixture(),
            1. / 60.,
            Air {
                frame: None,
                fraction: 0.,
                fallback: Vec3::ZERO,
            },
            None,
            None,
        )
    };
    let first = step(&mut e, &mut w);
    assert_eq!(first.len(), 2);
    assert_eq!(
        first
            .iter()
            .filter(|&&c| w.material(c) == Material::Leaf)
            .count(),
        1
    );
    let save = |e: &expedition::Expedition, w: &World| {
        let mut bytes = vec![];
        e.write(&mut bytes, Some(w)).unwrap();
        bytes
    };
    let mut other = w.clone();
    let mut loaded = expedition::Expedition::read(&other, &mut save(&e, &w).as_slice()).unwrap();
    let mut changed = 0;
    for _ in 0..55 {
        let edits = step(&mut e, &mut w);
        assert_eq!(edits, step(&mut loaded, &mut other));
        for &c in &edits {
            assert_eq!(w.material(c), other.material(c));
        }
        changed += edits.len();
    }
    assert!(changed >= 2, "a parked builder never returned to its nest");
    assert!(save(&loaded, &other) == save(&e, &w));
}
