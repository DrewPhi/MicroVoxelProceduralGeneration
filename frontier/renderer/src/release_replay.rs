// End-to-end native play tests with deliberately constructed cuts.
use super::*;
use crate::falling_body::FallingBody;
use frontier_world::{tree_felling::DetachedVoxelBody, vegetation::PlantVoxel};

fn mountain() -> World {
    let terrain = FbmTerrain::new(
        19,
        FbmParams {
            recipe: FbmRecipe::Eroded,
            ..Default::default()
        },
    )
    .unwrap()
    .with_native_detail()
    .with_physical_waterfalls();
    World::from_fbm_terrain(terrain)
        .with_vegetation()
        .with_module_flora(true)
}

#[test]
#[ignore = "generated mountain, last support, pinned fall and native play reload"]
fn quarry_release_with_a_running_river() {
    let base = mountain();
    let mut source = base.clone();
    let lip = DVec3::new(1850.48, 151.05, 3660.75);
    let site = Cell {
        x: 30000,
        y: 8000,
        z: -4000,
    };
    let at = |x: i64, y: i64, z: i64| Cell {
        x: site.x + x,
        y: site.y + y,
        z: site.z + z,
    };
    // 25 by 10 by 5 m. Cut into existing native stone, with a shallow
    // excavation below and one pillar. Leave the upper and lower strata.
    let mut cuts = Vec::new();
    let mut roof = Vec::new();
    for x in -201..=200 {
        for z in -41..=40 {
            if x == -201 || x == 200 || z == -41 || z == 40 {
                cuts.push((at(x, -16, z), site.y + 160));
            } else {
                if (x, z) != (0, 0) {
                    cuts.push((at(x, -16, z), site.y - 1));
                }
                roof.push((at(x, 160, z), Material::Air));
            }
        }
    }
    source.cut_stone_columns(&cuts).unwrap();
    source.set_batch(roof);
    let prop = at(0, -1, 0);
    assert_eq!(source.material(prop), Material::Stone);
    let (mut world, mut m, mut w) = load(source, true, vec![lip], None).unwrap();
    for _ in 0..150 {
        flow(&world, &m, &mut w, lip, 1. / 30.);
    }
    assert!(
        w.voxels.counts()[1] > 0,
        "the river must be running before the cut"
    );
    world.cut_stone_columns(&[(at(0, -16, 0), prop.y)]).unwrap();
    m.support.request(&world, vec![prop], Vec3::ZERO);
    m.finish_pending(&mut world).unwrap();
    assert_eq!(m.detached.len(), 1);
    assert_eq!(m.detached[0].native_cells(), 5120000);
    assert_eq!(world.material(at(0, 80, 0)), Material::Air);
    assert_eq!(base.material(at(0, 80, 0)), Material::Stone);
    assert_eq!(world.material(at(0, 161, 0)), Material::Stone);
    let y = m.detached[0].world_pose().0.y;
    for _ in 0..10 {
        m.advance(&mut world, Camera::fixture(), false, 1. / 60.);
        flow(&world, &m, &mut w, lip, 1. / 60.);
    }
    let bytes = encode(&world, &m, &mut w).unwrap();
    let (mut other, mut n, mut v) = load(base, true, vec![lip], Some(&bytes)).unwrap();
    assert!(encode(&other, &n, &mut v).unwrap() == bytes);
    assert_eq!(other.material(at(-199, 100, 39)), Material::Air);
    assert_eq!(other.material(at(201, 100, 39)), Material::Stone);
    assert_eq!(n.detached[0].native_cells(), 5120000);
    for _ in 0..40 {
        for (world, mining, water, eye) in [
            (&mut world, &mut m, &mut w, lip),
            (&mut other, &mut n, &mut v, lip + DVec3::Y * 5999.),
        ] {
            mining.advance(world, Camera::fixture(), false, 1. / 60.);
            mining.finish_pending(world).unwrap();
            flow(world, mining, water, eye, 1. / 60.);
        }
    }
    let travel = y - m.detached[0].world_pose().0.y;
    eprintln!("generated quarry {} bytes, support/build {:?} ms, {} bodies after {:.3} m of travel, water {:?}",bytes.len(),m.support.times_ms,m.detached.len(),travel,w.voxels.counts());
    assert!(travel > 0.85);
    assert!(w.voxels.counts()[0] > 0);
    assert!(encode(&world, &m, &mut w).unwrap() == encode(&other, &n, &mut v).unwrap());
}

#[test]
#[ignore = "rubble across the entire seed 19 inlet"]
fn many_falling_stones_close_the_inlet() {
    let base = mountain();
    let lip = DVec3::new(1850.48, 151.05, 3660.75);
    let far = lip + DVec3::X * 5999.;
    let (mut world, mut m, mut w) = load(base.clone(), true, vec![lip], None).unwrap();
    for _ in 0..150 {
        flow(&world, &m, &mut w, far, 1. / 30.);
    }
    let before = w.voxels.upstream_faces();
    assert!(
        w.voxels.counts()[1] > 0,
        "the river must be running before impact"
    );
    let mut rubble = std::collections::BTreeMap::new();
    for &(p, head, _) in &before {
        let y = world.column(p.x, p.z).ground_height_cells();
        rubble
            .entry(Cell { y, ..p })
            .and_modify(|top: &mut i64| *top = (*top).max(head))
            .or_insert(head);
    }
    for (&p, &head) in &rubble {
        let pivot = Cell { y: p.y + 2, ..p };
        let voxels = (pivot.y..=head + 3)
            .map(|y| PlantVoxel {
                cell: Cell { y, ..p },
                material: Material::Stone,
                color: Material::Stone.color(),
            })
            .collect();
        m.detached.push(FallingBody::new(
            DetachedVoxelBody {
                pivot,
                voxels,
                module: None,
            },
            Vec3::ZERO,
            world.seed(),
        ));
    }
    let mass = m
        .detached
        .iter()
        .map(FallingBody::native_cells)
        .sum::<usize>();
    for _ in 0..60 {
        m.advance(&mut world, Camera::fixture(), false, 1. / 60.);
        m.finish_pending(&mut world).unwrap();
        flow(&world, &m, &mut w, far, 1. / 60.);
        if m.detached.iter().all(|b| b.sleeping()) {
            break;
        }
    }
    let closed = w.voxels.upstream_faces();
    eprintln!(
        "{} native cells, {} resting of {} pieces, {} -> {} open faces, water {:?}",
        mass,
        m.detached.iter().filter(|b| b.sleeping()).count(),
        m.detached.len(),
        before.len(),
        closed.len(),
        w.voxels.counts()
    );
    assert_eq!(
        mass,
        m.detached
            .iter()
            .map(FallingBody::native_cells)
            .sum::<usize>()
    );
    assert!(closed.is_empty());
    let supply = w.voxels.spillway_counts()[0];
    let save = encode(&world, &m, &mut w).unwrap();
    let (mut other, mut n, mut v) = load(base, true, vec![lip], Some(&save)).unwrap();
    assert_eq!(v.voxels.upstream_faces(), closed);
    assert!(encode(&other, &n, &mut v).unwrap() == save);
    for _ in 0..30 {
        flow(&world, &m, &mut w, far, 1. / 30.);
        flow(&other, &n, &mut v, lip, 1. / 30.);
    }
    assert!(encode(&world, &m, &mut w).unwrap() == encode(&other, &n, &mut v).unwrap());
    assert_eq!(v.voxels.spillway_counts()[0], supply);
    let (&p, &head) = rubble.iter().max_by_key(|(c, h)| **h - c.y).unwrap();
    let top = Cell { y: head, ..p };
    assert_eq!(n.settled_material(top), Some(Material::Stone));
    let eye = center(top) + DVec3::Y;
    let (id, hit) = n
        .detached
        .iter()
        .find_map(|b| b.ray(eye, -Vec3::Y, 1.5).map(|hit| (b.id, hit)))
        .unwrap();
    n.strike_body(
        id,
        hit.cell,
        eye - DVec3::Y * hit.distance,
        Vec3::X * 80.,
        &mut 500.,
    );
    n.finish_pending(&mut other).unwrap();
    flow(&other, &n, &mut v, lip, 0.);
    eprintln!(
        "{} faces reopened by mining after restart",
        v.voxels.upstream_faces().len()
    );
    assert!(!v.voxels.upstream_faces().is_empty());
}

// A playable, authored overhang at a real river. Save both sides of the key
// press so the exact same setup can be tried manually or filmed headlessly.
#[test]
#[ignore = "standing stone at a running river, vertical quarry cut, impact and restart"]
fn cut_the_river_ledge_from_a_camera() {
    let base = mountain();
    let lip = DVec3::new(1850.48, 151.05, 3660.75);
    let (mut world, mut m, mut w) = load(base.clone(), true, vec![lip], None).unwrap();
    let (c, head, _) = *w
        .voxels
        .upstream_faces()
        .iter()
        .min_by_key(|(p, h, _)| h - p.y)
        .unwrap();
    let at = |x: i64, y: i64, z: i64| Cell {
        x: c.x + x,
        y: head + y,
        z: c.z + z,
    };
    let mut changes = Vec::new();
    let mut expected = 0usize;
    // 97-cell pillar. The top of the blade just clears the roof. The cut
    // has a bounded depth, so keep the far side isolated by an air gap.
    for x in -40i64..=40 {
        for z in -36i64..=36 {
            let bed = world.column(c.x + x, c.z + z).ground_height_cells() - head;
            let top =
                189 - (x + 10).abs() - (z - 7).abs() / 2 + (x + z).div_euclid(7).rem_euclid(4) * 2;
            let inside = x.abs() <= 38 && z.abs() <= 34 && (x - z).abs() < 57 && (x + z).abs() < 63;
            for y in bed.min(-2)..=203.max(bed) {
                let ledge = inside && (96..=top).contains(&y);
                expected += usize::from(ledge);
                let material = if ledge || y < -1 || (x == 0 && z == 0 && y < 96) {
                    Material::Stone
                } else {
                    Material::Air
                };
                let p = at(x, y, z);
                if world.material_without_fluid(p) != material {
                    changes.push((p, material));
                }
            }
        }
    }
    world.set_batch(changes);
    // The constructed scene is the initial terrain. Only later play edits
    // should wake the local cellular solver on first launch.
    w.read_local(&world, &mut &[][..]).unwrap();
    for _ in 0..150 {
        flow(&world, &m, &mut w, lip, 1. / 30.);
    }
    let eye = center(at(288, 47, 0));
    let camera = Camera {
        position: eye,
        yaw: -std::f32::consts::FRAC_PI_2,
        pitch: 0.,
        ..Camera::fixture()
    };
    let export = |name: &str, world: &World, m: &Mining, w: &mut Interactions| {
        if let Some(dir) = std::env::var_os("FRONTIER_EXPORT_LEDGE_DIR") {
            let bytes = encode(world, m, w).unwrap();
            std::fs::File::create_new(std::path::Path::new(&dir).join(name))
                .unwrap()
                .write_all(&bytes)
                .unwrap();
        }
    };
    eprintln!(
        "ledge camera {eye:?} toward {:?}, {expected} cells, water {:?}",
        center(at(0, 47, 0)),
        w.voxels.counts()
    );
    assert!(w.voxels.counts()[1] > 0);
    export("standing.bin", &world, &m, &mut w);
    assert_eq!(m.quarry_cut(&mut world, camera, true), 97);
    m.finish_pending(&mut world).unwrap();
    assert_eq!(m.detached.len(), 1);
    assert_eq!(m.detached[0].native_cells(), expected);
    flow(&world, &m, &mut w, lip, 0.);
    let open = w.voxels.upstream_faces().len();
    let start = m.detached[0].world_pose().0.y;
    export("release.bin", &world, &m, &mut w);
    for _ in 0..180 {
        m.advance(&mut world, camera, false, 1. / 60.);
        m.finish_pending(&mut world).unwrap();
        flow(&world, &m, &mut w, lip, 1. / 60.);
    }
    let closed = w.voxels.upstream_faces().len();
    let main = m.detached.iter().max_by_key(|b| b.native_cells()).unwrap();
    let drop = start - main.world_pose().0.y;
    eprintln!(
        "ledge {drop:.3} m drop, {open} -> {closed} inlet faces, {} bodies, {} asleep, {:?} water",
        m.detached.len(),
        m.detached.iter().filter(|b| b.sleeping()).count(),
        w.voxels.counts()
    );
    assert!(drop > 4.);
    assert_eq!(
        m.detached
            .iter()
            .map(FallingBody::native_cells)
            .sum::<usize>(),
        expected
    );
    // The live projector must reject a result if the body disappears.
    // A synchronous checkpoint waits for the replacement and gets exactly
    // the same hydraulic overrides as the fixed-step projector.
    let mut live = RubbleBed { enabled: true, ..Default::default() };
    live.update_frame(&world, Some(&m), &w.voxels, true);
    assert!(live.pending.is_some());
    let empty = live.update(&world, None, &w.voxels);
    assert!(empty.rubble.is_none());
    live.update_frame(&world, Some(&m), &w.voxels, true);
    let synced = live.update(&world, Some(&m), &w.voxels);
    let expected_bed = w.rubble.update(&world, Some(&m), &w.voxels);
    assert_eq!(synced.rubble, expected_bed.rubble);
    let contacts = synced.rubble.unwrap().clone();
    assert!(!synced.rubble.unwrap().is_empty());
    assert!(synced.world.shares_terrain_edits(&world));
    let mut edited = world.clone();
    edited.set(at(500, 500, 0), Material::Stone);
    let after = live.update_frame(&edited, Some(&m), &w.voxels, true);
    assert!(after.rubble.unwrap().same(&contacts));
    assert_eq!(after.world.changed_override_cells(expected_bed.world), vec![at(500, 500, 0)]);
    let bytes = encode(&world, &m, &mut w).unwrap();
    let (mut other, mut n, mut v) = load(base, true, vec![lip], Some(&bytes)).unwrap();
    assert!(encode(&other, &n, &mut v).unwrap() == bytes);
    for _ in 0..12 {
        for (scene, mining, water, viewer) in [
            (&mut world, &mut m, &mut w, lip),
            (&mut other, &mut n, &mut v, lip + DVec3::Y * 5999.),
        ] {
            mining.advance(scene, camera, false, 1. / 60.);
            mining.finish_pending(scene).unwrap();
            flow(scene, mining, water, viewer, 1. / 60.);
        }
    }
    assert!(encode(&other, &n, &mut v).unwrap() == encode(&world, &m, &mut w).unwrap());
}

#[test]
#[ignore = "migrate the protected 6.3 river fixture, including interrupted publication"]
fn migrate_legacy_ledge_and_recover() {
    let fixture = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../reference/fixtures/river-ledge-63.bin.gz");
    let gzip = std::process::Command::new("gzip")
        .arg("-dc")
        .arg(&fixture)
        .output()
        .unwrap();
    assert!(gzip.status.success());
    let old = gzip.stdout;
    let base = mountain();
    let lip = DVec3::new(1850.48, 151.05, 3660.75);
    let restore = |bytes: &[u8]| load(base.clone(), true, vec![lip], Some(bytes));
    let start = Instant::now();
    let (mut world, mut mining, mut water) = restore(&old).unwrap();
    let load_time = start.elapsed();
    let counts = water.voxels.counts();
    assert!(counts[1] > 0);
    let dir = std::env::temp_dir().join(format!(
        "frontier-migration-{}-{}",
        std::process::id(),
        std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()
    ));
    std::fs::create_dir(&dir).unwrap();
    let path = dir.join("copy.bin");
    std::fs::write(&path, &old).unwrap();
    let tmp = dir.join(format!("copy.bin.{}.tmp", std::process::id()));
    // A process stopped partway through writing the sibling, before rename.
    std::fs::write(&tmp, &old[..old.len()/2]).unwrap();
    assert!(save(&path, &mut world, &mut mining, &mut water).is_err());
    assert!(std::fs::read(&path).unwrap() == old);
    std::fs::remove_file(tmp).unwrap();
    let start = Instant::now();
    save(&path, &mut world, &mut mining, &mut water).unwrap();
    let save_time = start.elapsed();
    let migrated = std::fs::read(&path).unwrap();
    let start = Instant::now();
    let (mut world, mut mining, mut water) = restore(&migrated).unwrap();
    let resume_time = start.elapsed();
    assert_eq!(water.voxels.counts(), counts);
    save(&path, &mut world, &mut mining, &mut water).unwrap();
    let again = std::fs::read(&path).unwrap();
    assert!(migrated == again, "noncanonical reload at byte {:?}, lengths {} and {}",
        migrated.iter().zip(&again).position(|(a,b)| a != b), migrated.len(), again.len());
    assert!(restore(&again[..again.len() - 1]).is_err());
    assert!(load(World::new(20), true, vec![lip], Some(&again)).is_err());
    assert!(load(base.clone(), true, vec![], Some(&again)).is_err());
    let mut damaged = again.clone();
    damaged[120] ^= 1;
    assert!(restore(&damaged).is_err());
    assert!(std::fs::read(&path).unwrap() == again);
    std::fs::remove_file(path).unwrap();
    std::fs::remove_dir(dir).unwrap();
    eprintln!("legacy river migration old_bytes={} new_bytes={} old_read={load_time:?} commit={save_time:?} new_read={resume_time:?} counts={counts:?}", old.len(), again.len());
}
