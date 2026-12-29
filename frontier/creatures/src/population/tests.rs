use super::*;
use crate::{Cell, Material, VoxelGrid};

struct Flat {
    wall: bool,
}
const SAND: Flat = Flat { wall: false };
impl Terrain for Flat {
    fn grid(&self) -> VoxelGrid {
        VoxelGrid::DEFAULT
    }
    fn material(&self, c: Cell) -> Material {
        if c.y < 0 || (self.wall && c.x == 11) {
            Material::Sand
        } else {
            Material::Air
        }
    }
}

#[test]
fn migration_policy_controls_both_walkers_and_herds_across_water_broad_phase() {
    struct Migration;
    impl HerdPolicy for Migration {
        fn roam(s: &HerdSense) -> HerdCourse {
            let course = if s.herd == 7 { -V::Z } else { V::Z };
            HerdCourse::new(course, 0.5 * s.cruise, s.neighbors > 0).unwrap()
        }
    }
    assert!(HerdCourse::new(V::Y, 1., false).is_none());
    assert!(HerdCourse::new(V::X, f64::NAN, false).is_none());
    for broad in [false, true] {
        let mut p = herd(68, 2);
        for id in 0..2 {
            p.set_ecology(id, ecology::Role::Prey, V::ZERO).unwrap();
            p.set_herd(id, 7).unwrap();
        }
        p.step_near_water_with::<Migration>(
            &SAND,
            &SAND,
            None,
            |_, _, _| broad,
            |_, _| V::ZERO,
            |_, _| {},
        );
        for m in &p.members {
            assert_eq!(m.destination, -V::Z);
            assert_eq!(m.pace, 0.5 * m.cruise);
            assert_eq!(p.activity(m.id), Some(ecology::Activity::Herd));
        }
    }
    let mut walkers = herd(68, 8);
    walkers.set_workers(2);
    walkers.advance_with::<Migration>(&SAND, None, 2);
    assert!(walkers.members.iter().all(|m| m.destination == V::Z));
}

#[test]
fn urgent_steering_precedes_custom_roaming() {
    struct Never;
    impl HerdPolicy for Never {
        fn roam(_: &HerdSense) -> HerdCourse {
            panic!("roaming must yield to explicit orders and threats")
        }
    }
    for ecological in [false, true] {
        let mut p = herd(68, 1);
        if ecological {
            p.set_ecology(0, ecology::Role::Prey, V::ZERO).unwrap();
        }
        p.set_goal(0, Some(V::X * 3.)).unwrap();
        p.advance_with::<Never>(&SAND, None, SENSE_PERIOD as usize);
        assert_eq!(p.behavior(0), Some(Behavior::Seek));
        p.step_with::<Never>(&SAND, Some(V::new(1., 0.35, 0.)));
        assert_eq!(p.behavior(0), Some(Behavior::Flee));
        p.set_drive(0, Some(Drive::default())).unwrap();
        p.advance_with::<Never>(&SAND, None, SENSE_PERIOD as usize);
        assert_eq!(p.behavior(0), Some(Behavior::Controlled));
    }
}

#[test]
fn decisions_and_poses_ignore_insertion_order_and_worker_count() {
    let mut original = herd(68, 13);
    let mut reorder = herd(68, 13);
    let mut threaded = Population::new(68);
    assert!(threaded.remove(10).is_none());
    threaded.step(&SAND, None);
    threaded = Population::new(68);
    for i in (0..13).rev() {
        threaded.insert(i, reorder.remove(i).unwrap()).unwrap();
    }
    assert!(reorder.is_empty());
    assert!(threaded
        .insert(5, Animal::new(fox(9), V::ZERO).unwrap())
        .is_err());
    threaded.set_workers(3);
    let threat = Some(V::new(1.1, 0.2, -0.3));
    for (t, n) in [(None, 19), (threat, 47), (None, 61)] {
        original.advance(&SAND, t, n);
        threaded.advance(&SAND, t, n);
        for ((id, a), (other, b)) in original.animals().zip(threaded.animals()) {
            assert_eq!(id, other);
            assert_eq!(original.behavior(id), threaded.behavior(id));
            assert_eq!(a.velocity(), b.velocity());
            assert_eq!(a.spin(), b.spin());
            for (a, b) in a.poses().iter().zip(b.poses()) {
                assert_eq!(a.at, b.at);
                assert_eq!(a.orientation, b.orientation);
            }
        }
    }
}

#[test]
fn sight_uses_current_terrain_and_escape_memory_expires() {
    let mut group = herd(68, 1);
    let threat = Some(V::new(1., 0.35, 0.));
    group.advance(&Flat { wall: true }, threat, SENSE_PERIOD as usize);
    assert_ne!(group.behavior(0), Some(Behavior::Flee));
    group.step(&SAND, threat);
    assert_eq!(group.behavior(0), Some(Behavior::Flee));
    group.advance(&SAND, None, 191);
    assert_eq!(group.behavior(0), Some(Behavior::Flee));
    group.step(&SAND, None);
    assert_eq!(group.behavior(0), Some(Behavior::Forage));
    group.set_drive(0, Some(Drive::default())).unwrap();
    group.step(&SAND, threat);
    assert_eq!(group.behavior(0), Some(Behavior::Controlled));
    assert!(group.set_drive(99, None).is_err());
}

fn totals(pop: &Population) -> (V, V, f64) {
    let (mut p, mut l, mut e) = (V::ZERO, V::ZERO, 0.);
    for (_, a) in pop.animals() {
        let m = a.velocity() * a.base_mass();
        let h = a.world_inertia() * a.spin();
        p += m;
        l += h + a.body().at.cross(m);
        e += 0.5 * (m.dot(a.velocity()) + h.dot(a.spin()));
    }
    (p, l, e)
}
#[test]
fn impact_across_grid_boundary_conserves_both_momenta() {
    let mut pop = Population::new(68);
    for (id, sign) in [(0, -1.), (1, 1.)] {
        let rig = fox(68);
        let width = Bounds::trunk(&rig).half.z;
        let at = V::new(-0.5, 1.8, sign * (width - 0.00001));
        let mut a = Animal::new(rig, at).unwrap();
        a.push(at, -V::Z * sign * 0.6 * a.base_mass());
        pop.insert(id, a).unwrap();
    }
    let (p0, l0, e0) = totals(&pop);
    pop.scene.contact(&mut Batch {
        size: 2,
        groups: &mut [&mut pop.members[..]],
    });
    assert_eq!(pop.candidates(), 1);
    assert_eq!(pop.contacts(), 1);
    let (p, l, e) = totals(&pop);
    assert!(p.distance(p0) < 1e-9 && l.distance(l0) < 1e-9);
    assert!(e < e0 && pop.members[0].animal.velocity().z < 0.59);
}

#[test]
fn broadphase_uses_local_neighborhoods() {
    let mut group = herd(68, 100);
    group.step(&SAND, None);
    assert!(
        group.candidates() < 6 * group.len(),
        "{} candidates",
        group.candidates()
    );
    assert_eq!(group.contacts(), 0);
}

#[test]
fn five_foxes_walk_then_scatter() {
    for seed in [68, 0] {
        let mut width = 0;
        let roots: Vec<_> = demo_rigs(seed)
            .into_iter()
            .map(|rig| {
                let offset = width;
                width += rig.parts().count();
                offset
            })
            .collect();
        let mut spans = [0.; 2];
        for case in 0..2 {
            let frames = demo(seed, case);
            assert_eq!(frames.len(), 150);
            let mut min_y: f64 = 1.;
            let mut min_up: f64 = 1.;
            let mut min_x: f64 = 0.;
            let mut max_x: f64 = 0.;
            let mut min_z: f64 = 0.;
            let mut max_z: f64 = 0.;
            for frame in &frames {
                assert_eq!(frame.poses.len(), width);
                assert!(frame.speed.is_finite());
                for &i in &roots {
                    let root = frame.poses[i];
                    min_y = min_y.min(root.at.y);
                    min_up = min_up.min((root.orientation * V::Y).y);
                    min_x = min_x.min(root.at.x);
                    max_x = max_x.max(root.at.x);
                    min_z = min_z.min(root.at.z);
                    max_z = max_z.max(root.at.z);
                }
            }
            let end = &frames[149];
            let travel = roots.iter().map(|&i| end.poses[i].at.x).sum::<f64>() / 5.;
            assert_eq!(frames.iter().any(|x| x.cue == "Fleeing"), case == 1);
            spans[case] = max_z - min_z;
            assert!(min_y > 0.2 && min_up > 0.8 && (case != 0 || travel > 1.5), "seed {seed} case {case} y={min_y:.3} up={min_up:.3} travel={travel:.2} x=[{min_x:.2},{max_x:.2}] z=[{min_z:.2},{max_z:.2}]");
        }
        assert!(spans[1] > spans[0] + 0.5, "{spans:?}");
    }
}
struct Obstacle(bool);
impl Terrain for Obstacle {
    fn grid(&self) -> VoxelGrid {
        VoxelGrid::DEFAULT
    }
    fn material(&self, c: Cell) -> Material {
        if (18..24).contains(&c.x) && (-9..9).contains(&c.z) {
            if self.0 {
                Material::Sand
            } else {
                Material::Air
            }
        } else {
            SAND.material(c)
        }
    }
}
#[test]
fn waypoint_avoids_walls_and_dropoffs() {
    for seed in [0, 68, 179, u32::MAX] {
        for wall in [true, false] {
            let mut group = herd(seed, 1);
            let target = V::X * 3.;
            assert!(group.set_goal(0, Some(V::splat(f64::NAN))).is_err());
            group.set_goal(0, Some(target)).unwrap();
            let mut bypass = false;
            let mut gap = f64::MAX;
            let mut low = f64::MAX;
            let mut path = vec![];
            for i in 0..144 {
                group.advance(&Obstacle(wall), None, SENSE_PERIOD as usize);
                let p = group.animals().next().unwrap().1.body().at;
                let state = group.behavior(0).unwrap();
                if i % 10 == 0 {
                    path.push((
                        i,
                        (p.x * 100.).round() as i32,
                        (p.z * 100.).round() as i32,
                        state,
                    ));
                }
                bypass |= state == Behavior::Avoid;
                low = low.min(p.y);
                if (18. / 16. ..24. / 16.).contains(&p.x) {
                    gap = gap.min(p.z.abs());
                }
                if state == Behavior::Arrived {
                    break;
                }
            }
            let end = group.animals().next().unwrap().1.body().at;
            assert!(
                bypass
                    && gap > 0.55
                    && gap < 2.
                    && low > 0.2
                    && flat(end - target).length() < 0.22
                    && group.behavior(0) == Some(Behavior::Arrived),
                "seed {seed} wall={wall}, low={low:.2} gap={gap:.2} end {end} path {path:?}"
            );
            group.set_goal(0, None).unwrap();
            group.step(&SAND, None);
            assert_eq!(group.behavior(0), Some(Behavior::Forage));
        }
    }
}
#[test]
fn removing_a_voxel_barrier_restores_the_route() {
    let mut group = herd(68, 1);
    group.set_goal(0, Some(V::X * 2.)).unwrap();
    group.advance(&Flat { wall: true }, None, 24);
    assert_eq!(group.behavior(0), Some(Behavior::Avoid));
    group.step(&SAND, None);
    assert_eq!(group.behavior(0), Some(Behavior::Seek));
}
#[test]
fn approaching_trunks_exchange_real_impulses_without_a_floor() {
    let mut scene = Population::new(0);
    let rig = fox(68);
    let width = Bounds::trunk(&rig).half.z * 2.;
    for (id, sign) in [(0, -1.), (1, 1.)] {
        let at = V::new(-0.5, 4., 0.5 * sign * (width + 0.045));
        let mut a = Animal::new(rig.clone(), at).unwrap();
        a.push(at, -V::Z * sign * a.base_mass() * 0.6);
        scene.insert(id, a).unwrap();
        scene
            .set_drive(
                id,
                Some(Drive {
                    enabled: false,
                    ..Drive::default()
                }),
            )
            .unwrap();
    }
    let mut active = 0;
    let mut minimum = f64::MAX;
    for _ in 0..28 {
        scene.step(&SAND, None);
        active += scene.contacts();
        let delta = (scene.members[1].animal.body().at - scene.members[0].animal.body().at).z;
        minimum = minimum.min(delta);
    }
    let delta = scene.members[1].animal.velocity().z - scene.members[0].animal.velocity().z;
    assert!(
        active > 0 && minimum > width - 0.009 && delta > -0.12,
        "contact active={active} depth={} speed={delta}",
        width - minimum
    );
}
#[test]
fn pack_navigates_around_visible_voxels() {
    let seed = 68;
    let f = demo(seed, 2);
    assert_eq!(f.len(), 240);
    assert_eq!(
        wall_blocks().len(),
        WALL_X.count() * WALL_Y.count() * WALL_Z.count()
    );
    assert!(f.iter().any(|s| s.cue == "Avoiding wall"));
    let mut index = 0;
    for rig in demo_rigs(seed) {
        let end = f[239].poses[index].at;
        let low = f
            .iter()
            .map(|s| s.poses[index].at.y)
            .fold(f64::INFINITY, f64::min);
        let mut gap = f64::INFINITY;
        for frame in &f {
            let p = frame.poses[index].at;
            if WALL_X.contains(&((p.x / rig.pitch).floor() as i64)) {
                gap = gap.min(p.z.abs());
            }
        }
        assert!(
            end.x > 2. && low > 0.2 && gap > 0.55 && gap < 3.,
            "seed {seed} wall actor {index} end {end:?} low={low:.2} gap={gap:.2}"
        );
        index += rig.parts().count();
    }
}
#[test]
fn one_wet_walker_does_not_promote_its_dry_neighbours() {
    struct Bay(bool);
    impl Terrain for Bay {
        fn grid(&self) -> VoxelGrid {
            VoxelGrid::DEFAULT
        }
        fn material(&self, c: Cell) -> Material {
            if self.0 && c.x < 0 && (0..32).contains(&c.y) {
                Material::Water
            } else {
                SAND.material(c)
            }
        }
    }
    let group = || {
        let mut g = Population::new(44);
        for id in 0..4 {
            let r = fox(68);
            let at = if id == 0 {
                V::new(-6., 2.11, -3.)
            } else {
                V::new(5., r.clearance, id as f64 * 3.)
            };
            g.insert(id, Animal::new(r, at).unwrap()).unwrap();
            g.set_drive(
                id,
                Some(Drive {
                    velocity: V::X * 0.47,
                    ..Drive::default()
                }),
            )
            .unwrap();
        }
        g
    };
    let mut gate = group();
    let mut all = group();
    let mut sampled = 0;
    let mut expected = 0;
    for tick in 0..360 {
        let water = Bay(!(180..220).contains(&tick));
        let collect = |id, r: crate::swim::Reaction| (id, r.part, r.at, r.impulse());
        let mut a = vec![];
        let mut b = vec![];
        gate.step_near_water(
            &water,
            &SAND,
            None,
            |_, lo, hi| water.0 && lo.x < 0. && lo.y < 2. && hi.y > 0.,
            |id, _| {
                assert_eq!(id, 0);
                sampled += 1;
                V::ZERO
            },
            |id, r| a.push(collect(id, r)),
        );
        all.step_amphibious(&water, None, |_, _| V::ZERO, |id, r| b.push(collect(id, r)));
        expected += usize::from(water.0);
        assert_eq!(a, b, "reaction changed on tick {tick}");
        for ((id, u), (_, v)) in gate.animals().zip(all.animals()) {
            assert_eq!(gate.swimming(id), all.swimming(id));
            assert_eq!(u.velocity(), v.velocity(), "tick {tick} actor {id}");
            assert_eq!(u.spin(), v.spin());
            assert_eq!(u.body().at, v.body().at);
            if tick % 24 == 0 {
                for (x, y) in u.poses().iter().zip(v.poses()) {
                    assert_eq!((x.at, x.orientation), (y.at, y.orientation));
                }
            }
        }
    }
    assert_eq!(sampled, expected);
    assert!(gate.swimming(0));
}

#[test]
fn water_bounds_include_every_cell_during_turns_and_falls() {
    for r in [fox(68), crate::spider(42), crate::humanoid::rig(7)] {
        let mut g = Population::new(44);
        let at = V::new(-12.7, r.clearance + 0.23, -95.3);
        let mut a = Animal::new(r, at).unwrap();
        a.push(at + V::Y * 0.25, V::X * a.mass() * 1.5);
        g.insert(3, a).unwrap();
        for _ in 0..180 {
            g.step(&SAND, None);
            let m = &g.members[0];
            let a = &m.animal;
            let (lo, hi) = a.water_bounds(m.water_radius, SAND.grid().size_m());
            let pad = V::splat(a.rig().pitch * 0.5);
            for (part, pose) in a.rig().parts().zip(a.poses()) {
                for block in &part.cells {
                    let p = pose.point(block.center);
                    assert!(lo.cmple(p - pad).all() && hi.cmpge(p + pad).all());
                }
            }
        }
    }
}
