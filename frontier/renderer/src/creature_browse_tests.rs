//! A real Earth crown, native animal motors, and the manual save/load path.
//! The test ledge fixes the grazer's stance without manufacturing foliage.
use super::*;
use crate::{
    highland_edits::Edits, mining::session, play_water::Interactions, save_file::Atmosphere,
    settings::VisualSettings, world_weather::Clock,
};
use frontier_habitat::{atlas, climate, edited_crowns, Audit};
use frontier_runtime::weather::SolarClock;
use frontier_world::{highlands, raycast, volume_fbm};

const FOREST: u64 = 2715813613;

// Find an exposed leaf on the west edge of a tree. A shadow ray arriving
// from -X has this very leaf as its first occupied sample.
fn crown_leaf(world: &World) -> Cell {
    let (x, z) = (-109264, -591344);
    let y = world.column(x, z).ground_height_cells();
    let p = IVec3::from_array(crate::highland_edits::point(Cell { x, y, z }).unwrap());
    let origin = ((p >> 10u32) - IVec3::splat(112)).with_y(-24);
    let mut weather = Vec::new();
    climate(origin, &mut weather, FOREST as u32);
    let recipe = highlands::recipe(FOREST);
    let audit = Audit {
        atlas: atlas(),
        origin,
        recipe,
        climate: &weather,
    };
    let mut sampler = volume_fbm::Sampler::new(recipe);
    let key = audit.site_key(p);
    for dx in -8..=8 {
        for dz in -8..=8 {
            for dy in [0, -1, 1, -2, 2] {
                let Some(tree) = audit
                    .site(key + IVec3::new(dx, dy, dz), &mut sampler)
                    .filter(|t| t.is_tree())
                else {
                    continue;
                };
                let mut edge = None;
                tree.visit_occupied(audit.atlas, |q| {
                    if q.y >= 32 && edge.is_none_or(|e: IVec3| (q.x, -q.y) < (e.x, -e.y)) {
                        edge = Some(q);
                    }
                });
                let Some(edge) = edge else { continue };
                let q = tree.root + edge;
                let leaf = Cell {
                    x: q.x.into(),
                    y: (q.y + highlands::DATUM).into(),
                    z: q.z.into(),
                };
                if world.material(leaf) == Material::Leaf
                    && world.material(offset(leaf, -IVec3::X)) == Material::Air
                    && world.column(leaf.x - 16, leaf.z).ground_height_cells() < leaf.y - 28
                {
                    return leaf;
                }
            }
        }
    }
    panic!("missing exposed Earth canopy");
}

fn ray(world: &World, c: Cell) -> Option<Cell> {
    let eye = center(c) - DVec3::X * voxel_size();
    raycast(world, eye.to_array(), DVec3::X.to_array(), voxel_size()).map(|hit| hit.cell)
}

fn shadow(world: &World, c: Cell) -> Vec<u8> {
    let crowns = edited_crowns(world, [c], 1, usize::MAX, || false).unwrap();
    assert_eq!(crowns.len(), 1);
    crowns[0].shadow_depths(-Vec3::X)
}

#[test]
fn simultaneous_bites_protect_player_owned_and_replaced_cells() {
    if !volume_fbm::earth::enabled() {
        return;
    }
    let mut world = frontier_habitat::world(FOREST);
    let c = crown_leaf(&world);
    let mut player = world.clone();
    let flower = offset(c, -IVec3::X);
    // A player-owned replacement can have exactly the source material.
    player.set(c, Material::Air);
    player.set_batch([(c, Material::Leaf), (flower, Material::Flower)]);
    let revision = player.revision();
    assert!(wildlife::validated_bites(&player, [c, flower, c]).is_empty());
    assert_eq!(player.revision(), revision);
    assert_eq!(player.cell_overrides(c).0, Some(Material::Leaf));
    assert_eq!(player.material(flower), Material::Flower);
    let cursor = world.edit_cursor();
    let bites = wildlife::validated_bites(&world, [c, flower, c]);
    assert_eq!(bites, [c]);
    wildlife::apply_bites(&mut world, &bites);
    assert!(wildlife::validated_bites(&world, [c]).is_empty());
    assert_eq!(world.edit_candidates(&cursor).unwrap(), [c]);
    assert_eq!(world.material(c), Material::Air);
}

fn browser(world: &mut World, c: Cell, seed: u64, count: usize) -> Box<Scene> {
    let rig = frontier_creatures::deer(individual_seed(seed, 1));
    let neck = &rig.chains[0];
    let snout = neck
        .links
        .last()
        .unwrap()
        .0
        .cells
        .iter()
        .map(|v| v.center.x)
        .fold(0f64, f64::max);
    let reach = 0.98 * (neck.links.iter().map(|(_, d)| d.length()).sum::<f64>() + snout);
    let p = center(c) - neck.socket;
    let level = ((p.y - 0.475 * reach - rig.clearance) / voxel_size()).round() as i64;
    let y = level as f64 * voxel_size() + rig.clearance;
    let at = DVec3::new(p.x - (reach * reach - (p.y - y).powi(2)).sqrt(), y, p.z);
    let floor = Cell::from_meters(at.with_y(y - rig.clearance - 0.5 * voxel_size()).to_array());
    let base = world.column(floor.x, floor.z).ground_height_cells();
    let post = (base..floor.y).map(|y| Cell { y, ..floor });
    let ledge = (-13..=11).flat_map(|x| (-7..=7).map(move |z| offset(floor, IVec3::new(x, 0, z))));
    world.set_batch(post.chain(ledge).map(|c| (c, Material::Stone)));
    let mut s = Box::new(Scene::seeded(seed));
    s.wild.enabled = true;
    s.register(Owner::Walker(1), Species::Deer, &rig, at, seed);
    s.pack.insert(1, Animal::new(rig, at).unwrap()).unwrap();
    wildlife::assign(&mut s.pack, 1, Species::Deer, at);
    s.pack.set_browse_target(1, Some(c)).unwrap();
    // A territory must have its complete seeded roster to pass validation.
    for id in 2..=count as u64 {
        let rig = frontier_creatures::deer(individual_seed(seed, id));
        let rest = offset(floor, IVec3::new(-(id as i32 - 1) * 36, 0, 0));
        let at = center(rest) + DVec3::Y * (rig.clearance + 0.5 * voxel_size());
        let pad = (-13..=11).flat_map(|x| (-7..=7).map(move |z| offset(rest, IVec3::new(x, 0, z))));
        world.set_batch(pad.map(|c| (c, Material::Stone)));
        s.register(Owner::Walker(id), Species::Deer, &rig, at, seed);
        s.pack.insert(id, Animal::new(rig, at).unwrap()).unwrap();
        wildlife::assign(&mut s.pack, id, Species::Deer, at);
    }
    s.publish();
    s
}

fn advance(m: &mut Mining, w: &mut World) -> Vec<Cell> {
    let s = m.companion.scene.as_mut().unwrap();
    let air = Air {
        frame: None,
        fraction: 0.,
        fallback: Vec3::ZERO,
    };
    s.advance(w, Camera::fixture(), 1. / 30., air, None);
    s.consume(w)
}

#[test]
fn earth_tree_bite_updates_optics_shadows_and_manual_checkpoint() {
    if !volume_fbm::earth::enabled() {
        return;
    }
    let mut world = frontier_habitat::world(FOREST);
    let leaf = crown_leaf(&world);
    let mut m = Mining::new(false);
    m.companion.scene = Some(browser(&mut world, leaf, FOREST, 1));
    assert_eq!(world.cell_overrides(leaf), (None, None));
    assert_eq!(ray(&world, leaf), Some(leaf));
    let crown = shadow(&world, leaf);
    let mut journal = Edits::new(&world);
    journal.take_queued_edit_bytes();
    let mut changed = vec![];
    for _ in 0..45 {
        changed = advance(&mut m, &mut world);
        if !changed.is_empty() {
            break;
        }
    }
    assert_eq!(changed, [leaf], "native muzzle lost target {leaf:?}");
    assert_eq!(m.wildlife_report().unwrap()["grazed_cells"], 1);
    assert!(world.vegetation_voxel(leaf).is_none());
    assert_eq!(ray(&world, leaf), None);
    assert!(journal.update(&world));
    journal.assert_terrain_edit(leaf, Material::Air);
    assert!(journal.take_queued_edit_bytes() > 0);
    assert!(!journal.update(&world));
    assert!(
        shadow(&world, leaf) != crown,
        "west-facing crown depth did not change"
    );
    m.terrain_changed(&world, changed, Vec3::ZERO);

    let path = std::env::temp_dir().join(format!("frontier-browse-{}.bin", std::process::id()));
    let mut clock = Clock::new(45., SolarClock::new(45., 600.));
    let mut settings = VisualSettings::default();
    let mut water = Interactions::default();
    session::save_play(
        &path,
        &mut world,
        &mut m,
        &mut water,
        Some(Atmosphere {
            session: None,
            clock: &mut clock,
            settings: &mut settings,
        }),
        None,
        None,
    )
    .unwrap();
    let fresh = frontier_habitat::world(FOREST);
    assert_eq!(ray(&fresh, leaf), Some(leaf));
    // The terrain-only variant has the very same seed, source and native
    // pitch. Restoring there would silently erase all remaining browse.
    let bytes = std::fs::read(&path).unwrap();
    let (payload, _) = crate::save_file::split_play(&bytes).unwrap();
    let mismatch = session::load(World::highlands(FOREST), false, vec![], Some(payload));
    assert!(matches!(mismatch, Err(e) if e.to_string().contains("matching Highlands vegetation")));
    // A previous file had no marker. Rebuild the original inner checksum
    // and require it to still restore the same edit and animal motion.
    let mut old = payload[..payload.len() - 8].to_vec();
    let pos = old.windows(8).rposition(|b| b == b"FVHABT01").unwrap();
    old.drain(pos..pos + 9);
    old.extend(crate::spillway::checkpoint::fingerprint(&old).to_le_bytes());
    let (legacy, prior, _) = session::load(fresh.clone(), false, vec![], Some(&old)).unwrap();
    assert_eq!(ray(&legacy, leaf), None);
    assert_eq!(
        session::trace_state(&prior).unwrap(),
        session::trace_state(&m).unwrap()
    );
    let (mut reloaded, mut other, _, _) = session::start(
        &path,
        &fresh,
        false,
        center(leaf),
        true,
        false,
        Atmosphere {
            session: None,
            clock: &mut clock,
            settings: &mut settings,
        },
    )
    .unwrap();
    std::fs::remove_file(path).unwrap();
    assert_eq!(ray(&reloaded, leaf), None);
    assert_eq!(reloaded.cell_overrides(leaf).0, Some(Material::Air));
    assert!(world.terrain_edits().eq(reloaded.terrain_edits()));
    Edits::new(&reloaded).assert_terrain_edit(leaf, Material::Air);
    assert!(shadow(&reloaded, leaf) == shadow(&world, leaf));
    assert_eq!(
        session::trace_state(&m).unwrap(),
        session::trace_state(&other).unwrap()
    );
    for _ in 0..24 {
        assert_eq!(
            advance(&mut m, &mut world),
            advance(&mut other, &mut reloaded)
        );
    }
    assert!(world.terrain_edits().eq(reloaded.terrain_edits()));
    assert_eq!(
        session::trace_state(&m).unwrap(),
        session::trace_state(&other).unwrap()
    );
}

#[test]
fn parked_herd_browses_a_native_crown_then_wakes_with_the_same_bite() {
    use frontier_creatures::territory::{nearby, Habitat};
    if !volume_fbm::earth::enabled() {
        return;
    }
    let mut world = frontier_habitat::world(FOREST);
    let leaf = crown_leaf(&world);
    let anchor = nearby(FOREST, center(leaf), 256.)
        .into_iter()
        .filter(|a| a.key.habitat == Habitat::Herd)
        .min_by_key(|a| a.count)
        .unwrap();
    let mut e = Box::<expedition::Expedition>::default();
    e.live.insert(
        anchor.key,
        browser(&mut world, leaf, anchor.seed, anchor.count),
    );
    assert!(e.park(anchor.key, &world));
    let mut changed = Vec::new();
    for _ in 0..45 {
        let air = Air {
            frame: None,
            fraction: 0.,
            fallback: Vec3::ZERO,
        };
        changed = e.advance(&mut world, Camera::fixture(), 1. / 30., air, None, None);
        if !changed.is_empty() {
            break;
        }
    }
    assert!(e.live.is_empty() && e.sleeping.contains_key(&anchor.key));
    let counts = e.background_counts();
    assert_eq!(changed, [leaf], "parked herd counts {counts:?}");
    assert!(counts.0 > 0);
    assert_eq!(counts.1, 1);
    assert_eq!(ray(&world, leaf), None);
    // Lose the entire warm cache before returning to the herd.
    let mut bytes = Vec::new();
    Trial {
        expedition: Some(e),
        ..Default::default()
    }
    .write(&mut bytes, Some(&world))
    .unwrap();
    let mut src = bytes.as_slice();
    let mut t = Trial::read(&world, &mut src).unwrap();
    assert!(src.is_empty());
    let e = t.expedition.as_mut().unwrap();
    assert_eq!(e.background_counts(), counts);
    let mut camera = Camera::fixture();
    camera.position = center(leaf);
    e.stream(&world, camera, 16. / 9.);
    let awake = &e.live[&anchor.key];
    assert!(!e.sleeping.contains_key(&anchor.key));
    assert_eq!(awake.ticks(), counts.0);
    assert!(!awake.models.is_empty());
    let mut m = Mining::new(false);
    m.companion = t;
    assert_eq!(m.wildlife_report().unwrap()["grazed_cells"], 1);
    assert_eq!(world.cell_overrides(leaf).0, Some(Material::Air));
}

#[test]
fn deer_finds_a_tree_leaf_on_unmodified_earth() {
    if !volume_fbm::earth::enabled() {
        return;
    }
    let mut world = frontier_habitat::world(FOREST);
    let mut camera = Camera::fixture();
    camera.set_explicit_pose(
        Some([-6944.911559279994, 106.11875, -36847.89375]),
        Some([-6944.911559279994, 105.74875, -36851.34375]),
    );
    let mut scene =
        Scene::spawn_with(&world, camera, false, &[Species::Deer], false, true).unwrap();
    // Keep the visual check aimed at the actual visible cell. A change
    // buried behind another layer of needles cannot prove a screen edit.
    let expected = Cell {
        x: -111107,
        y: 1694,
        z: -589623,
    };
    let first = |w: &World| {
        let direction = center(expected) - camera.position;
        raycast(
            w,
            camera.position.to_array(),
            direction.normalize().to_array(),
            direction.length(),
        )
        .map(|hit| hit.cell)
    };
    assert_eq!(first(&world), Some(expected));
    assert_eq!(scene.pack.browse_target(1), None);
    let mut selected = None;
    let mut changed = Vec::new();
    for _ in 0..50 {
        let air = Air {
            frame: None,
            fraction: 0.,
            fallback: Vec3::ZERO,
        };
        scene.advance(&world, camera, 1. / 30., air, None);
        if let Some(c) = scene.pack.browse_target(1) {
            assert_eq!(world.material(c), Material::Leaf);
            selected = Some(c);
        }
        changed = scene.consume(&mut world);
        if !changed.is_empty() {
            break;
        }
    }
    let leaf = selected.expect("deer never selected an elevated leaf");
    assert_eq!(leaf, expected);
    assert_eq!(first(&world), None);
    assert_eq!(changed, [leaf]);
    assert_eq!(
        world.terrain_edits().collect::<Vec<_>>(),
        [(leaf, Material::Air)]
    );
    // Verify a native tree rather than ground cover or a synthetic target.
    let crowns = edited_crowns(&world, [leaf], 1, usize::MAX, || false).unwrap();
    assert_eq!(crowns.len(), 1);
    assert_eq!(crowns[0].root, IVec3::new(-111100, 237, -589626));
}
