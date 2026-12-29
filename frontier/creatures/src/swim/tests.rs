use super::*;
use crate::{Block, Drive, VoxelGrid, Q, TICK};
struct Tank(i64);
impl Terrain for Tank {
    fn grid(&self) -> VoxelGrid {
        VoxelGrid::DEFAULT
    }
    fn material(&self, c: Cell) -> Material {
        if c.y < 0 {
            Material::Sand
        } else if c.y < self.0 {
            Material::Water
        } else {
            Material::Air
        }
    }
}
#[test]
fn demos_make_progress_and_respond_to_vertical_commands() {
    for seed in [0, 68, u32::MAX] {
        for i in 0..3 {
            let f = demo(seed, i);
            assert_eq!(f.len(), 150);
            for x in &f {
                assert!(x.speed < 2.0 && x.poses.len() == 6);
                assert!(x
                    .poses
                    .iter()
                    .all(|p| p.at.is_finite() && p.orientation.is_normalized()));
            }
            let at = |j: usize| f[j].poses[0].at;
            match i {
                0 => assert!(
                    at(149).x > 2.
                        && f[149].speed < f[110].speed
                        && (at(149).y - at(0).y).abs() < 0.14,
                    "seed {seed} {:?} {} -> {}",
                    at(149),
                    f[110].speed,
                    f[149].speed
                ),
                1 => assert!(at(60).y < at(0).y - 0.25 && at(149).y > at(60).y + 0.5),
                _ => assert!(at(45).z > 0.10 && at(149).z < -0.45 && at(149).x > 0.6),
            }
        }
    }
}
fn cube() -> Part {
    Part {
        name: "Box".into(),
        cells: vec![Block {
            center: V::ZERO,
            rgb: 0xFFFFFF,
        }],
        density: 600.,
    }
}
#[test]
fn archimedes_uses_signed_coordinates_partial_cells_and_lever_arms() {
    let tank = Tank(16);
    let water = Water::default();
    for edge in [0.03125, 0.0625, 0.125] {
        let part = cube();
        let hull = Hull::new(&part, edge, V::ONE).unwrap();
        for wet in [0., 0.01, 0.25, 0.5, 0.99, 1.] {
            let at = V::new(-1.01, 1. + (0.5 - wet) * edge, -0.125);
            let load = hull.load(
                &tank,
                water,
                &part,
                Pose {
                    at,
                    orientation: Q::IDENTITY,
                },
                V::ZERO,
                V::ZERO,
            );
            assert!((load.volume - hull.volume * wet).abs() < 1e-12);
            let gravity = GRAVITY as f64;
            assert!((load.force.y - wet * edge.powi(3) * water.density * gravity).abs() < 1e-10);
            if wet > 0. {
                let center = load.buoyancy_center(at).unwrap();
                assert!(center.distance(at - V::Y * (edge * 0.5 * (1. - wet))) < 1e-12);
            } else {
                assert!(load.buoyancy_center(at).is_none());
            }
        }
    }
    let mut part = cube();
    part.cells[0].center = V::X * 0.5;
    let hull = Hull::new(&part, 0.0625, V::ONE).unwrap();
    let load = hull.load(
        &tank,
        water,
        &part,
        Pose {
            at: V::Y * 0.5,
            orientation: Q::IDENTITY,
        },
        V::ZERO,
        V::ZERO,
    );
    assert!(load.torque.distance(V::Z * 0.5 * load.force.y) < 1e-12);
}
#[test]
fn native_water_edits_immediately_change_the_load() {
    use frontier_world::World;
    let mut world = World::empty(21);
    let origin = Cell { x: -1, y: 0, z: 0 };
    let at = V::new(-0.5, 0.5, 0.5) * world.grid().size_m();
    let part = cube();
    let hull = Hull::new(&part, world.grid().size_m(), V::ONE).unwrap();
    let wet = |world: &World| {
        hull.load(
            world,
            Water::default(),
            &part,
            Pose {
                at,
                orientation: Q::IDENTITY,
            },
            V::ZERO,
            V::ZERO,
        )
        .volume
    };
    world.set_batch([(origin, Material::Water)]);
    assert!((wet(&world) - hull.volume).abs() < 1e-12);
    world.set_batch([
        (origin, Material::Air),
        (Cell { y: 1, ..origin }, Material::Water),
    ]);
    assert!(wet(&world) < 1e-12);
}
#[test]
fn currents_only_oppose_relative_motion() {
    let tank = Tank(16);
    let water = Water {
        current: V::new(0.2, 0., -0.3),
        ..Water::default()
    };
    let mut part = cube();
    part.cells[0].center = V::X * 0.1;
    part.cells.push(Block {
        center: -V::X * 0.1,
        rgb: 0x0,
    });
    let hull = Hull::new(&part, 0.0625, V::ONE).unwrap();
    let pose = Pose {
        at: V::Y * 0.5,
        orientation: Q::from_rotation_y(1.3),
    };
    let buoy = V::Y * (water.density * hull.volume * GRAVITY as f64);
    let same = hull.load(&tank, water, &part, pose, water.current, V::ZERO);
    assert!(same.force.distance(buoy) < 1e-10 && same.torque.length() < 1e-10);
    let v = V::new(0.8, 0.4, 0.3);
    let w = V::new(-0.1, 1., 3.);
    let load = hull.load(&tank, water, &part, pose, water.current + v, w);
    assert!(v.dot(load.force - buoy) + w.dot(load.torque) < 0.);
}

#[test]
fn a_drained_tank_drops_a_fish_without_creating_thrust() {
    let mut fish = Swimmer::new(rig(68), V::Y * 1.4).unwrap();
    let idle = Drive {
        enabled: false,
        ..Drive::default()
    };
    for _ in 0..60 {
        fish.step(&Tank(32), idle);
    }
    assert!((1. - fish.wet()).abs() < 1e-8 && fish.velocity().length() < 1e-9);
    for _ in 0..72 {
        fish.step(
            &Tank(0),
            Drive {
                velocity: V::X,
                heading: 1.,
                ..Drive::default()
            },
        );
    }
    assert_eq!(fish.wet(), 0.);
    assert!(
        fish.velocity()
            .distance(-V::Y * (GRAVITY as f64 * 72. * TICK))
            < 1e-9
    );
    for _ in 0..600 {
        fish.step(&Tank(0), idle);
    }
    assert!(
        (0.025..0.35).contains(&fish.center().y) && fish.velocity().length() < 0.08,
        "center {}, speed {}",
        fish.center(),
        fish.velocity()
    );
}

#[test]
fn rigs_do_not_overlap_at_rest() {
    use std::collections::BTreeSet;
    for seed in (0..256).chain([u32::MAX]) {
        let rig = rig(seed);
        let swimmer = Swimmer::new(rig.clone(), V::ZERO).unwrap();
        let mut seen = BTreeSet::new();
        let rest = crate::Animal::new(rig.clone(), V::ZERO).unwrap();
        for ((part, pose), baseline) in rig.parts().zip(swimmer.poses()).zip(rest.poses()) {
            assert!(
                pose.at.distance(baseline.at) < 1e-12 && pose.orientation == baseline.orientation
            );
            for cell in &part.cells {
                let at = pose.point(cell.center) / rig.pitch;
                assert!(
                    at.round().distance(at) < 1e-8 && seen.insert(at.round().as_ivec3().to_array()),
                    "{seed} {} {at}",
                    part.name
                );
            }
        }
    }
}
#[test]
fn sustained_rise_dive_and_recovery_with_real_contacts() {
    let mut fish = Swimmer::new(rig(68), V::Y).unwrap();
    let mut high: f64 = 0.;
    let mut low: f64 = 2.;
    for i in 0..3600 {
        let vertical = match i {
            0..960 => 0.42,
            960..2400 => -0.42,
            _ => 0.42,
        };
        if i == 2400 {
            fish.push(fish.center() + V::Y * 0.05, V::Z * fish.mass() * 0.85);
        }
        let drive = Drive {
            velocity: V::X * 0.75 + V::Y * vertical,
            ..Drive::default()
        };
        fish.step(&Pond, drive);
        let center = fish.center();
        assert!(
            center.is_finite()
                && fish.velocity().length() < 3.
                && fish.body().orientation.is_normalized()
        );
        high = high.max(center.y);
        low = low.min(center.y);
    }
    assert!(
        high > 1.75
            && high < 2.2
            && low > 0.08
            && low < 0.3
            && fish.center().y > 1.
            && (fish.body().orientation * V::Y).y > 0.6,
        "center y={} high={high} low={low}",
        fish.center().y
    );
}
#[test]
fn a_water_capable_walker_is_identical_on_dry_land() {
    let rig = crate::fox(68);
    let at = V::Y * rig.clearance;
    let mut dry = crate::Animal::new(rig.clone(), at).unwrap();
    let mut adapted = Paddler::new(rig, at).unwrap();
    let walk = Drive {
        velocity: V::X * 0.52,
        ..Drive::default()
    };
    for _ in 0..300 {
        dry.step(&Tank(0), walk);
        adapted.step(&Tank(0), walk);
    }
    assert_eq!(adapted.displaced_mass(), 0.);
    assert!(!adapted.swimming());
    assert_eq!(adapted.animal().body().at, dry.body().at);
    for (p, q) in adapted.into_animal().poses().iter().zip(dry.poses()) {
        assert_eq!(p.at, q.at);
        assert_eq!(p.orientation, q.orientation);
    }
}

#[test]
fn paddling_is_driven_by_submerged_paws() {
    for seed in [68, 0, 179] {
        let mut a = Paddler::new(crate::fox(seed), V::Y * 2.11).unwrap();
        let mut command = Drive {
            velocity: V::X * 0.55,
            ..Drive::default()
        };
        for tick in 0..1440 {
            if tick >= 1200 {
                command.velocity = V::ZERO;
            }
            a.step(&Pond, command);
            let p = a.animal().body();
            assert!(
                (p.orientation * V::Y).y > 0.75
                    && p.at.y > 1.65
                    && a.animal().velocity().length() < 2.,
                "seed {seed} at {tick} {p:?}"
            );
        }
        assert!(
            a.strokes() >= 10 && a.animal().body().at.x > 1.1,
            "seed {seed} strokes={} at {:?}",
            a.strokes(),
            a.animal().body().at
        );
    }
}

#[test]
fn shore_entry_transfers_weight_to_the_water() {
    for seed in [68, 0, 179] {
        let samples = shore_demo(seed);
        assert_eq!(samples.len(), 240);
        assert_eq!(samples[0].cue, "Walking");
        assert!(samples.iter().any(|frame| frame.cue == "Wading"));
        let end = &samples[239];
        let p = end.poses[0];
        assert!(
            end.cue == "Paddling"
                && p.at.x > 1.8
                && (p.orientation * V::Y).y > 0.8
                && end.loads.iter().all(|&load| load < 1e-8),
            "contact shore seed {seed} {} {p:?} {:?}",
            end.cue,
            end.loads
        );
    }
}

#[test]
fn passive_walker_drifts_with_the_current_and_loses_support_on_drain() {
    let mut a = Paddler::new(crate::fox(68), V::Y * 1.04).unwrap();
    a.set_current(V::Z * 0.34);
    let off = Drive {
        enabled: false,
        ..Drive::default()
    };
    for _ in 0..480 {
        a.step(&Tank(16), off);
    }
    let p = a.animal().body();
    assert!(
        p.at.z > 0.1 && p.at.y > 0.75 && a.strokes() == 0 && a.displaced_mass() > 0.,
        "contact drift {p:?}"
    );
    for _ in 0..90 {
        a.step(&Tank(0), off);
    }
    assert_eq!(a.displaced_mass(), 0.);
    assert!(a.animal().body().at.y < p.at.y - 0.32);
}
fn pose(at: V) -> Pose {
    Pose {
        at,
        orientation: Q::IDENTITY,
    }
}

#[test]
fn water_reaction_balances_partial_rotating_bodies_and_a_whole_rig() {
    use crate::{articulation::Scene, Animal};
    let mut scene = Scene::default();
    let rig = rig(68);
    let poses = Animal::new(rig.clone(), V::new(1., 1.95, 0.1))
        .unwrap()
        .poses();
    let h = scene.insert(&rig, &poses).unwrap();
    let mut block = cube();
    block.cells.push(Block {
        center: V::new(0.125, 0., 0.),
        rgb: 0xFFCC99,
    });
    let item = scene
        .insert_chain(
            0.125,
            std::slice::from_ref(&block),
            &[Pose {
                at: V::new(-0.92, 1.97, -0.84),
                orientation: Q::from_rotation_z(0.5),
            }],
        )
        .unwrap();
    scene.push(item.part(0), V::new(-0.97, 1.98, -0.86), V::Z * 0.08);
    let water = Water {
        current: V::new(-0.35, 0., 0.21),
        ..Water::default()
    };
    let mut wet = Hydrodynamics::default();
    assert!(wet.register(&scene, h, -V::ONE).is_err());
    wet.register(&scene, h, V::ONE).unwrap();
    wet.register(&scene, item, V::ONE).unwrap();
    wet.register(&scene, item, V::ONE).unwrap();
    let origin = V::new(-0.3, 0.27, 0.95);
    let momentum = |scene: &Scene| {
        let (p, l) = scene.momentum(h, origin);
        let (q, k) = scene.momentum(item, origin);
        (p + q, l + k)
    };
    let (p0, l0) = momentum(&scene);
    let mut p = V::ZERO;
    let mut l = V::ZERO;
    let mut volume = 0.;
    let mut count = 0;
    let n = wet.apply_with_reactions(&mut scene, &Pond, water, |sample| {
        assert_eq!(Pond.material(sample.cell), Material::Water);
        assert!(sample.volume > 0.);
        p += sample.impulse();
        l += sample.angular_about(origin);
        if sample.part == item.part(0) {
            count += 1;
            volume += sample.volume;
        }
    });
    assert!(n > 1 && count > 2);
    let (p1, l1) = momentum(&scene);
    assert!((p1 - p0 + p).length() < 1e-10 && (l1 - l0 + l).length() < 1e-10);
    assert!(volume > 0. && volume < 2. * 0.125_f64.powi(3));
    assert!((volume - wet.load(item.part(0)).unwrap().volume).abs() < 1e-12);
    wet.unregister(item);
    assert!(wet.load(item.part(0)).is_none());
    let v = scene.velocity(item.part(0));
    wet.apply(&mut scene, &Pond, water);
    assert_eq!(v, scene.velocity(item.part(0)));
}

#[test]
fn detached_segments_still_float_and_observe_current_cell_edits() {
    use crate::articulation::Scene;
    use frontier_world::World;
    let mut world = World::empty(68);
    let pitch = world.grid().size_m();
    let a = Cell { x: -5, y: 7, z: -1 };
    let b = Cell { x: 1, ..a };
    let at = |c: Cell| pose((V::new(c.x as f64, c.y as f64, c.z as f64) + V::splat(0.5)) * pitch);
    let mut block = cube();
    block.density = 1000.;
    let mut scene = Scene::default();
    let handle = scene
        .insert_chain(pitch, &[block.clone(), block], &[at(a), at(b)])
        .unwrap();
    let mut wet = Hydrodynamics::default();
    wet.register(&scene, handle, V::ONE).unwrap();
    assert!(scene.sever(handle.part(1)));
    world.set_batch([(b, Material::Water)]);
    assert_eq!(wet.apply(&mut scene, &world, Water::default()), 1);
    assert_eq!(wet.load(handle.part(0)).unwrap().volume, 0.);
    scene.step(&world);
    assert!(scene.velocity(handle.part(0)).y < -0.03);
    assert!(scene.velocity(handle.part(1)).length() < 1e-10);
    world.set_batch([(b, Material::Air), (a, Material::Water)]);
    assert_eq!(wet.apply(&mut scene, &world, Water::default()), 1);
    assert!(wet.load(handle.part(0)).unwrap().volume > 0.);
    assert_eq!(wet.load(handle.part(1)).unwrap().volume, 0.);
}

#[test]
fn drag_cannot_reverse_a_light_fragment_in_one_tick() {
    use crate::articulation::Scene;
    let mut block = cube();
    block.density = 5.;
    let mut scene = Scene::default();
    let id = scene.insert_chain(0.0625, &[block], &[pose(V::Y)]).unwrap();
    scene.boost(id, V::X * 40.);
    let mut wet = Hydrodynamics::default();
    wet.register(&scene, id, V::ONE).unwrap();
    wet.apply(&mut scene, &Pond, Water::default());
    assert!(scene.velocity(id.part(0)).x.abs() < 1e-10);
}
#[test]
fn population_navigation_swims_across_a_connected_lake_and_keeps_identity() {
    use crate::{population::Population, Animal};
    let rig = crate::fox(68);
    let id = 287;
    let mut group = Population::new(44);
    group
        .insert(id, Animal::new(rig, V::Y * 2.11).unwrap())
        .unwrap();
    group.set_goal(id, Some(V::X * 3.)).unwrap();
    let mut strokes = 0.;
    for _ in 0..1000 {
        group.step_amphibious(
            &Pond,
            None,
            |_, _| V::ZERO,
            |who, reaction| {
                assert_eq!(id, who);
                if [3, 6, 9, 12].contains(&reaction.part) {
                    strokes += reaction.dynamic.length();
                }
            },
        );
    }
    let at = group.animals().next().unwrap().1.body().at;
    assert!(
        group.swimming(id) && at.x > 0.65 && strokes > 0.1,
        "{at:?} paw impulse {strokes}"
    );
    // Draining the whole inlet immediately ends strokes and support.
    for _ in 0..80 {
        group.step_amphibious(&Tank(0), None, |_, _| V::ZERO, |_, _| panic!("dry impulse"));
    }
    assert!(!group.swimming(id));
    assert!(group.remove(id).unwrap().body().at.y < at.y - 0.3);
}
#[test]
fn severed_parts_sample_opposing_flows_independently() {
    use crate::articulation::Scene;
    let mut scene = Scene::default();
    let handle = scene
        .insert_chain(
            0.0625,
            &[cube(), cube()],
            &[pose(V::Y - V::X), pose(V::Y + V::X)],
        )
        .unwrap();
    assert!(scene.sever(handle.part(1)));
    let mut wet = Hydrodynamics::default();
    wet.register(&scene, handle, V::ONE).unwrap();
    let mut impulse = V::ZERO;
    let n = wet.apply_with_currents(
        &mut scene,
        &Pond,
        |_, center| Water {
            current: V::Z * center.x.signum(),
            ..Water::default()
        },
        |r| impulse += r.drag_impulse,
    );
    assert_eq!(n, 2);
    assert!(scene.velocity(handle.part(0)).z < -1e-5);
    assert!(scene.velocity(handle.part(1)).z > 1e-5);
    assert!(impulse.length() < 1e-10);
}
#[test]
fn first_immersion_and_turning_at_a_stepped_bank_stay_bounded() {
    struct Slope;
    impl Terrain for Slope {
        fn grid(&self) -> VoxelGrid {
            VoxelGrid::DEFAULT
        }
        fn material(&self, c: Cell) -> Material {
            if c.y < shore_height(c.x) {
                Material::Sand
            } else if c.y < 16 {
                Material::Water
            } else {
                Material::Air
            }
        }
    }
    for seed in [crate::individual_seed(68, 1), crate::individual_seed(44, 1)] {
        let rig = crate::fox(seed);
        let at = V::new(-0.75, 1. + rig.clearance + 0.1 * rig.pitch, 3.45);
        let mut p = Paddler::new(rig, at).unwrap();
        let mut last = V::ZERO;
        for tick in 0..1920 {
            let heading = ((tick as f64 - 1580.) * TICK).max(0.) * 1.2;
            p.step(
                &Slope,
                Drive {
                    heading,
                    velocity: Q::from_rotation_y(heading) * V::X * 0.55,
                    ..Drive::default()
                },
            );
            let a = p.animal();
            assert!(
                a.body().at.is_finite()
                    && a.body().orientation.is_normalized()
                    && a.velocity().length() < 4.
                    && a.spin().length() < 25.,
                "seed={seed} tick={tick} body={:?} last={last:?} v={:?} spin={:?}",
                a.body(),
                a.velocity(),
                a.spin()
            );
            last = a.velocity();
        }
    }
}
