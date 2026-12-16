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
