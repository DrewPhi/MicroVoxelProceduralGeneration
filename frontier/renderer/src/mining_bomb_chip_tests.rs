use super::*;
use super::tests::{shot, stone};

fn chip(at: DVec3, rotation: Quat, cells: impl IntoIterator<Item = IVec3>) -> Loose {
    let voxels: Vec<_> = cells.into_iter().map(|cell| Voxel {
        cell, pinned: false, color: Rgb([93, 78, 67]),
    }).collect();
    let materials = vec![Material::Stone; voxels.len()].into_boxed_slice();
    Loose::from_cells(voxels, Some(materials), at, rotation, Vec3::ZERO, Vec3::ZERO,
        voxel_size() as f32)
}

fn flake(at: DVec3) -> Loose {
    chip(at, Quat::IDENTITY, [IVec3::ZERO])
}

#[test]
fn rotated_open_chip_and_rigid_body_cast_native_pressure_shadows() {
    let mut world = World::empty(31);
    let mut m = shot(DVec3::ZERO, DVec3::ZERO, vec![
        stone(DVec3::X * 0.9, Vec3::ZERO),
        stone(DVec3::Y * 0.3, Vec3::ZERO),
        stone(-DVec3::Z * 0.9, Vec3::ZERO),
    ]);
    let cells = (-1..=1).flat_map(|y| (-1..=1).filter_map(move |z| {
        (y != 0 || z != 0).then_some(IVec3::new(0, y, z))
    }));
    m.fractures.push(chip(DVec3::X * 0.35, Quat::from_rotation_x(0.56), cells));
    m.fractures.push(flake(DVec3::Y * 0.9));
    m.fractures.push(flake(-DVec3::Z * 0.3));
    let pulse = m.strike_bomb_pieces(&mut world, DVec3::ZERO, 1);
    assert_eq!((pulse.impacted, pulse.impacted_chips), (2, 2));
    assert!(m.detached[0].node().velocity.x > 0. && m.detached[1].node().velocity.y > 0.);
    assert_eq!(m.detached[2].node().velocity, DVec3::ZERO);
    assert!(m.fractures[0].body.velocity.x > 0. && m.fractures[2].body.velocity.z < 0.);
    assert_eq!(m.fractures[1].body.velocity, Vec3::ZERO);
}

#[test]
fn pressure_wakes_only_exposed_chips_after_salvage_reuses_a_slot() {
    let mut world = World::empty(71);
    let root = Cell { x: -23, y: 16, z: 9 };
    let origin = center(root);
    let mut m = shot(origin, DVec3::ZERO, vec![]);
    for x in [4, -8, 8] {
        let c = offset(root, IVec3::X * x);
        let floor = offset(c, -IVec3::Y);
        world.set(floor, Material::Stone);
        let mut chip = flake(center(c));
        chip.support_cell = Some(floor);
        chip.quiet = 0.5;
        m.fractures.push(chip);
    }
    world.set(offset(root, -IVec3::X * 4), Material::Wood);
    let step = |m: &mut Mining, world: &World| {
        m.debris.advance(&mut m.fractures, world, 1. / 120.,
            &mut m.fracture_clearance, &mut m.fracture_cells);
    };
    step(&mut m, &world);
    assert!(m.debris.active.is_empty());
    let visible = m.fractures[2].body.runtime_id;
    m.bag.pieces.push(m.debris.extract(&mut m.fractures, 0));
    assert_eq!(m.fractures[0].body.runtime_id, visible);
    // A fresh unindexed chip shares the event with the indexed sleepers.
    m.fractures.push(flake(origin + DVec3::Z * 0.42));
    let pulse = m.strike_bomb_pieces(&mut world, origin, 1);
    assert_eq!((pulse.impacted_chips, pulse.damage_j), (2, 0.));
    assert_eq!(m.debris.active, [0]);
    assert_eq!(m.fractures[0].support_cell, None);
    assert!(m.fractures[0].body.velocity.x > 0. && m.fractures[2].body.velocity.z > 0.);
    assert_eq!(m.fractures[1].quiet, 0.5);
    assert_eq!(m.bag.pieces[0].body.velocity, Vec3::ZERO);
    step(&mut m, &world);
    assert_eq!(m.debris.stepped, [0, 2]);
}

#[test]
fn dense_chip_cloud_and_detached_piece_share_energy_and_reaction() {
    let mut world = World::empty(63);
    let mut m = shot(DVec3::ZERO, DVec3::ZERO, vec![stone(DVec3::X * 0.25, Vec3::ZERO)]);
    for z in [-0.75, 0.75] {
        for x in -8..=8 {
            for y in -8..=8 {
                let spacing = voxel_size() * 1.1;
                let at = DVec3::new(f64::from(x) * spacing, f64::from(y) * spacing, z);
                m.fractures.push(flake(at));
            }
        }
    }
    let pulse = m.strike_bomb_pieces(&mut world, DVec3::ZERO, 1);
    assert_eq!((pulse.impacted, pulse.impacted_chips), (1, 578));
    assert!(pulse.impulse_ns <= MASS * SEPARATION_SPEED + 1e-6);
    assert!(pulse.damage_j > 0. && pulse.work_j + pulse.damage_j <= pulse.budget_j);
    let mut linear = pulse.reaction_ns;
    let mut angular = DVec3::ZERO;
    let mut kinetic = 0.;
    for b in m.detached.iter().map(FallingBody::node)
        .chain(m.fractures.iter().map(|piece| piece.body.node()))
    {
        let p = b.velocity / b.inverse_mass;
        let l = b.inverse_inertia.inverse() * b.spin;
        linear += p;
        angular += l + b.center.cross(p);
        kinetic += 0.5 * (b.velocity.dot(p) + b.spin.dot(l));
    }
    assert!(m.fractures.iter().any(|p| p.body.angular.length() > 0.1));
    assert!(linear.length() < 1e-4 && angular.length() < 1e-4);
    assert!((kinetic - pulse.work_j).abs() < 1e-4);
}

#[test]
fn new_cut_chips_get_only_launch_work_and_can_be_hit_after_restore() {
    use crate::play_water::Interactions;
    let root = Cell { x: 4, y: 7, z: -22 };
    let origin = center(root);
    let mut world = World::empty(4);
    world.set(offset(root, IVec3::Z * 4), Material::Stone);
    let mut m = shot(origin, DVec3::ZERO, vec![]);
    m.fractures.push(flake(origin - DVec3::X * 0.4));
    m.throw_or_detonate(&mut world, Camera::fixture());
    m.finish_pending(&mut world).unwrap();
    let report = m.last_blast.json();
    assert_eq!(report["impacted_chips"], 1);
    assert_eq!(report["chips"], 1);
    assert_eq!(m.fractures.len(), 2);
    let speeds: Vec<_> = m.fractures.iter().map(|p| p.body.velocity).collect();
    let kinetic = |i: usize| {
        0.5 * f64::from(m.fractures[i].body.shape.mass) * speeds[i].as_dvec3().length_squared()
    };
    assert!((kinetic(0) - report["pressure_work_j"].as_f64().unwrap()).abs() < 1e-4);
    assert!((kinetic(1) - report["chip_motion_j"].as_f64().unwrap()).abs() < 1e-4);
    assert!(kinetic(0) + kinetic(1) <= pulse_budget_j(1));
    m.advance_bomb(&mut world, 1., None);
    let data = session::encode(&world, &m, &mut Interactions::default()).unwrap();
    let (mut scene, mut restored, _) =
        session::load(World::empty(4), false, vec![], Some(&data)).unwrap();
    assert_eq!(restored.fractures.len(), 2);
    for (piece, speed) in restored.fractures.iter().zip(speeds) {
        assert_eq!(piece.body.velocity, speed);
    }
    let next = restored.strike_bomb_pieces(&mut scene, origin, 1);
    assert_eq!(next.impacted_chips, 2);
    assert!(next.work_j > 0. && next.work_j <= next.budget_j);
}
