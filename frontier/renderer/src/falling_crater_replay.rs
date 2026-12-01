//! A bounded cut through a natural runway surface leaves a roof joined to
//! bedrock by one native cell. A real crash crater can remove that footing.
use super::*;
use crate::{
    mining::Mining,
    walking::{WalkingCamera, EYE_HEIGHT},
};
use std::collections::{BTreeMap, HashSet};

pub(crate) fn collapse_and_walk(
    mut world: World,
    anchor: Cell,
    crash: impl FnOnce(&mut World) -> Vec<Cell>,
) {
    let floor = anchor.y - 11;
    let mut cavity = Vec::new();
    for x in 0..=32 {
        for z in -8..=8 {
            if x == 0 && z == 0 {
                continue;
            }
            for y in floor + 1..=anchor.y {
                cavity.push(Cell {
                    x: anchor.x + x,
                    y,
                    z: anchor.z + z,
                });
            }
        }
    }
    world.set_batch(cavity.iter().copied().map(|c| (c, Material::Air)));
    let mut roof = BTreeMap::new();
    for x in 1..=31 {
        for z in -7..=7 {
            let m = match x % 5 {
                0 => Material::Wood,
                1 => Material::Soil,
                _ => Material::Stone,
            };
            roof.insert(
                Cell {
                    x: anchor.x + x,
                    y: anchor.y,
                    z: anchor.z + z,
                },
                m,
            );
        }
    }
    world.set_batch(roof.iter().map(|(&c, &m)| (c, m)));
    assert!(
        world.detach_unsupported_voxels(&cavity).is_empty(),
        "slab should remain connected before impact"
    );
    let canonical_counts = |materials: &[Material]| {
        let mut seen = [0; 11];
        for &m in materials {
            seen[m as usize] += 1;
        }
        [
            seen[Material::Stone as usize],
            seen[Material::Soil as usize],
            seen[Material::Wood as usize],
        ]
    };
    let original = canonical_counts(&roof.values().copied().collect::<Vec<_>>());
    let cuts = crash(&mut world);
    assert!(
        cuts.contains(&anchor),
        "the recorded crash must actually cut the keystone {:?}",
        anchor
    );
    let cut: HashSet<_> = cuts.iter().copied().collect();
    let survivors: BTreeMap<_, _> = roof
        .iter()
        .filter(|(c, _)| !cut.contains(c))
        .map(|(&p, &m)| (p, m))
        .collect();
    let delivered = canonical_counts(&survivors.values().copied().collect::<Vec<_>>());
    let destroyed = canonical_counts(
        &roof
            .iter()
            .filter(|(p, _)| cut.contains(p))
            .map(|(_, &m)| m)
            .collect::<Vec<_>>(),
    );
    let mut mining = Mining::new(false);
    mining.support.request(&world, cuts.clone(), Vec3::ZERO);
    mining.finish_pending(&mut world).unwrap();
    let mut recorded = BTreeMap::new();
    for b in &mining.detached {
        for g in &b.grids.grid {
            let (lo, [sx, sy, sz, offset]) = g.block();
            for x in 0..sx {
                for y in 0..sy {
                    for z in 0..sz {
                        let w = b.grids.cells[(offset + x + sx * (y + sy * z)) as usize];
                        if w == 0 {
                            continue;
                        }
                        let p = lo + IVec3::new(x as i32, y as i32, z as i32);
                        let local = Cell {
                            x: p.x as i64,
                            y: p.y as i64,
                            z: p.z as i64,
                        };
                        let c = Cell::from_meters(b.face_pose(local).0.to_array());
                        if let Some(&expected) = survivors.get(&c) {
                            assert!(recorded
                                .insert(c, Material::ALL[(w >> 24) as usize])
                                .is_none());
                            assert_eq!(expected, recorded[&c]);
                            assert_eq!(world.blocking_material(c), Material::Air);
                        }
                    }
                }
            }
        }
    }
    assert_eq!(survivors, recorded);
    assert!(survivors.len() > 250);
    let observer = Camera::fixture();
    for _ in 0..600 {
        mining.advance(&mut world, observer, false, STEP);
    }
    let largest = mining
        .detached
        .iter()
        .max_by_key(|b| b.grids.cells.iter().filter(|&&v| v != 0).count())
        .unwrap();
    assert!(largest.resting, "crater debris must reach its solid floor");
    let mut walk = WalkingCamera::default();
    let mut eye = largest.center + DVec3::Y * (EYE_HEIGHT + 0.36) - DVec3::X * 0.32;
    let start = eye;
    let mut support_hits = 0;
    for tick in 0..190 {
        let vx = if (60..155).contains(&tick) { 0.55 } else { 0. };
        eye = DVec3::from_array(walk.advance_presented_sampled(
            eye.to_array(),
            [vx, 0.],
            false,
            f64::from(STEP),
            false,
            |c| {
                mining
                    .settled_material(c)
                    .map(|m| {
                        support_hits += 1;
                        m
                    })
                    .unwrap_or_else(|| world.blocking_material(c))
            },
        ));
    }
    assert!(support_hits > 0);
    assert!(eye.x - start.x > 0.40, "walker should traverse the slab");
    let foot = eye.y - EYE_HEIGHT;
    assert!(
        foot > (floor + 1) as f64 * voxel_size() + 0.02 && foot < (anchor.y as f64) * voxel_size()
    );
    eprintln!("crater: {} directly excavated native cells; roof [Stone, Soil, Wood] {:?} before, {:?} directly excavated, {:?} on {} rigid groups; descended {:.3}m. Walker moved {:.3}m across the debris with {support_hits} occupied collision queries.",cuts.len(),original,destroyed,delivered,mining.detached.len(),anchor.center_m()[1]-largest.center.y,eye.x-start.x);
}

#[test]
fn a_wreckage_impact_releases_the_supported_roof_across_the_crater() {
    // The same replay is also called with an actual aircraft's recorded
    // contact below. This small case exercises a separate wreckage collision.
    let world = World::fbm(
        7,
        frontier_world::FbmParams {
            amplitude: 0.,
            ..Default::default()
        },
    )
    .unwrap();
    let anchor = Cell {
        x: -95,
        y: world.column(-95, 57).ground_height_cells() - 1,
        z: 57,
    };
    collapse_and_walk(world, anchor, |w| {
        let position = DVec3::from_array(anchor.center_m()) + DVec3::Y * 0.2;
        let mut piece = destruction::Fragment::voxel(
            Pose {
                center: position,
                orientation: Quat::IDENTITY,
            },
            Vec3::NEG_Y * 48.,
            Vec3::ZERO,
            0.03,
            240.,
            [0.3; 3],
        );
        for _ in 0..30 {
            if let Some(impact) = piece.advance(w, 1. / 120., &|_| Vec3::ZERO) {
                let mut cuts = Vec::new();
                destruction::excavate(w, impact, 0.8, |c| cuts.push(c));
                return cuts;
            }
        }
        panic!("expected wreckage collision");
    });
}
