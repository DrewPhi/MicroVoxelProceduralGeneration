use super::*;
struct Course(fn(Cell) -> Material);
impl Terrain for Course {
    fn grid(&self) -> VoxelGrid {
        VoxelGrid::DEFAULT
    }
    fn material(&self, c: Cell) -> Material {
        self.0(c)
    }
}
const FLAT: Course = Course(|c| {
    if c.y < 0 {
        Material::Sand
    } else {
        Material::Air
    }
});
const STEPS: Course = Course(|c| {
    if c.y < i64::from((10..23).contains(&c.x)) {
        Material::Stone
    } else {
        Material::Air
    }
});
fn start() -> Animal {
    let r = meerkat::rig(68);
    let y = r.clearance;
    Animal::new(r, V::Y * y).unwrap()
}

fn shape_seeds() -> impl Iterator<Item = u32> {
    (0..32).chain([68, 179, u32::MAX])
}

#[test]
fn example_parts_are_face_connected_without_duplicate_cells() {
    use std::collections::BTreeSet;
    for make in [meerkat::rig, fox, deer, spider, humanoid::rig] {
        for seed in shape_seeds() {
            let rig = make(seed);
            for part in rig.parts() {
                // A bone can start between cells. Measure its own lattice.
                let origin = part.cells[0].center;
                let mut remaining = BTreeSet::new();
                for b in &part.cells {
                    let d = (b.center - origin) / rig.pitch;
                    assert_eq!(d, d.round(), "{}", part.name);
                    assert!(remaining.insert(d.as_ivec3().to_array()), "{}", part.name);
                }
                let mut stack = vec![remaining.pop_first().unwrap()];
                while let Some(cell) = stack.pop() {
                    for axis in 0..3 {
                        for sign in [-1, 1] {
                            let mut next = cell;
                            next[axis] += sign;
                            if remaining.remove(&next) {
                                stack.push(next);
                            }
                        }
                    }
                }
                assert!(
                    remaining.is_empty(),
                    "detached cells on {} for {seed}: {remaining:?}",
                    part.name
                );
            }
        }
    }
}

#[test]
fn limb_cells_cover_the_joints() {
    // Two cubes contain inscribed balls of radius pitch/2. If the two
    // distances to a shared pivot sum to at most pitch, the cubes touch
    // or overlap for every joint angle, including a tightly folded knee.
    for make in [meerkat::rig, fox, deer, spider, humanoid::rig] {
        for seed in shape_seeds() {
            let rig = make(seed);
            for leg in &rig.limbs {
                let [upper, lower, foot] = &leg.pieces;
                let gap = |part: &Part, pivot: V| {
                    part.cells
                        .iter()
                        .map(|b| b.center.distance(pivot))
                        .fold(f64::INFINITY, f64::min)
                };
                let inside = rig
                    .trunk
                    .cells
                    .iter()
                    .any(|b| (b.center - leg.socket).abs().max_element() <= 0.5 * rig.pitch);
                let knee = gap(upper, -V::Y * leg.reach[0]) + gap(lower, V::ZERO);
                let ankle = gap(lower, -V::Y * leg.reach[1]) + gap(foot, V::ZERO);
                assert!(
                    inside && gap(upper, V::ZERO) <= 0.5 * rig.pitch,
                    "{} seed {seed}, socket {}",
                    rig.trunk.name,
                    leg.socket
                );
                assert!(
                    knee <= rig.pitch && ankle <= rig.pitch,
                    "{} seed {seed}, knee {knee}, ankle {ankle}",
                    rig.trunk.name
                );
            }
        }
    }
}

#[test]
fn trunk_sections_have_a_waist_and_bilateral_symmetry() {
    for (make, stations) in [
        (meerkat::rig as fn(u32) -> Rig, [-2, 0, 2]),
        (fox, [-4, -1, 3]),
        (deer, [-6, -2, 3]),
        (spider, [-5, -2, 1]),
    ] {
        for seed in shape_seeds() {
            let r = make(seed);
            let cells = &r.trunk.cells;
            let [rear, waist, front] = stations.map(|x| {
                cells
                    .iter()
                    .filter(|b| b.center.x == x as f64 * r.pitch)
                    .count()
            });
            assert!(
                waist > 0 && waist < rear && waist < front,
                "{}: {rear}, {waist}, {front}",
                r.trunk.name
            );
            for cell in cells {
                let other = cell.center * V::new(1., 1., -1.);
                assert!(cells.iter().any(|b| b.center == other), "{}", r.trunk.name);
            }
        }
    }
}

#[test]
fn passive_head_and_tail_stay_on_their_side_of_the_body() {
    // The body alone passed the old drop test while the tail flipped
    // through the chest. Check the actual rendered endpoints at impact.
    for make in [meerkat::rig, fox, deer] {
        let rig = make(68);
        let mut a = Animal::new(rig.clone(), V::Y * (rig.clearance + 6. * rig.pitch)).unwrap();
        let mut poses = Vec::new();
        let head = 3 * rig.limbs.len() + rig.chains[0].links.len();
        for _ in 0..480 {
            a.step(
                &FLAT,
                Drive {
                    enabled: false,
                    ..Drive::default()
                },
            );
            a.poses_into(&mut poses);
            let q = a.body().orientation.inverse();
            let local_head = q * (poses[head].at - a.body().at);
            let local_tail = q * (poses.last().unwrap().at - a.body().at);
            assert!(local_head.x > rig.chains[0].socket.x, "head {local_head}");
            assert!(local_tail.x < rig.chains[1].socket.x, "tail {local_tail}");
            assert!(poses
                .iter()
                .all(|p| p.at.is_finite() && p.orientation.is_normalized()));
        }
        assert!(a.velocity().length() < 0.01);
    }
}

#[test]
fn wildlife_crosses_a_ridge_on_native_cells() {
    for (make, speed) in [
        (fox as fn(u32) -> Rig, 0.8436),
        (deer, 0.912),
        (spider, 0.8436),
    ] {
        for seed in [0, 68, 179, u32::MAX] {
            let rig = make(seed);
            assert_eq!(rig.pitch, VoxelGrid::DEFAULT.size_m());
            let h = rig.clearance;
            let mut a = Animal::new(rig, V::Y * h).unwrap();
            let mut peak = 0_f64;
            for _ in 0..960 {
                a.step(
                    &STEPS,
                    Drive {
                        velocity: V::X * speed,
                        ..Drive::default()
                    },
                );
                assert!(
                    (a.body().orientation * V::Y).y > 0.80,
                    "seed {seed} {:?}",
                    a.body()
                );
                peak = peak.max(a.body().at.y);
            }
            assert!(
                peak > h + 0.025 && a.body().at.x > speed * 3.5,
                "seed {seed} peak {peak} {:?}",
                a.body()
            );
            assert!(a.feet().iter().all(|f| f.landings >= 5));
        }
    }
}

#[test]
fn biped_steps_up_down_and_turns_without_losing_stance() {
    let mut issues = vec![];
    for seed in [
        0,
        68,
        179,
        u32::MAX,
        individual_seed(68, 5),
        individual_seed(70, 18),
    ] {
        for (speed, turn) in [(0.912, false), (1.248, false), (0.736, true)] {
            let rig = humanoid::rig(seed);
            let h = rig.clearance;
            let mut a = Animal::new(rig, V::Y * h).unwrap();
            let mut support = [0usize; 2];
            let mut single = [0usize; 2];
            let mut upright = 1.0_f64;
            let mut climbed = false;
            let mut descended = false;
            let terrain = if turn { &FLAT } else { &STEPS };
            for i in 0..960 {
                let heading = if turn {
                    -0.94 * (i as f64 * 0.049 / 8.).sin()
                } else {
                    0.
                };
                let forward = Q::from_rotation_y(heading) * V::X;
                a.step(
                    terrain,
                    Drive {
                        velocity: forward * speed,
                        heading,
                        gaze: forward,
                        ..Drive::default()
                    },
                );
                upright = upright.min((a.body().orientation * V::Y).y);
                for (j, f) in a.feet().iter().enumerate() {
                    if f.load > 0. {
                        support[j] += 1;
                        if a.feet()[1 - j].load <= 0. {
                            single[j] += 1;
                        }
                        if f.at.y > 0.08 {
                            climbed = true;
                        }
                        if climbed && f.at.y < 0.04 && f.at.x > 1.45 {
                            descended = true;
                        }
                    }
                }
            }
            let end = a.body().at;
            if !(end.x > speed * if turn { 2.35 } else { 3.2 }
                && upright > 0.93
                && (turn || descended)
                && single.iter().all(|n| *n >= 30)
                && support.iter().all(|n| *n > 240))
            {
                issues.push(format!("seed {seed} at {speed}: end {end:.2} up {upright:.3} single {single:?} support {support:?} descended {descended}"));
            }
        }
    }
    assert!(issues.is_empty(), "{}", issues.join("\n"));
}

#[test]
fn biped_handles_shove_stops_and_can_disable_motors() {
    let mut issues = vec![];
    for seed in [0, 68, 179, u32::MAX] {
        for direction in [-V::Z, V::Z, V::X, -V::X] {
            let rig = humanoid::rig(seed);
            let h = rig.clearance;
            let mut a = Animal::new(rig, V::Y * h).unwrap();
            for _ in 0..216 {
                a.step(&FLAT, Drive::default());
            }
            a.push(a.body().at + V::Y * 0.04, direction * a.mass() * 0.48);
            let mut upright = 1.0_f64;
            for _ in 0..960 {
                a.step(&FLAT, Drive::default());
                upright = upright.min((a.body().orientation * V::Y).y);
            }
            let v = a.velocity().length();
            if !(upright > 0.90 && v < 0.025 && a.body().at.y > 0.96 * h) {
                issues.push(format!(
                    "seed {seed} {direction}: up {upright:.3}, v {v:.3} pos {:.2}",
                    a.body().at
                ));
            }
            for _ in 0..160 {
                a.step(
                    &FLAT,
                    Drive {
                        enabled: false,
                        ..Drive::default()
                    },
                );
            }
            assert!(a.body().at.y < 0.6 * h);
        }
    }
    assert!(issues.is_empty(), "{}", issues.join("\n"));
}

#[test]
fn boot_can_land_on_just_its_toe_then_lose_the_contact_to_an_edit() {
    let toe = Course(|c| {
        if c.y < 0 && c.x == 2 {
            Material::Stone
        } else {
            Material::Air
        }
    });
    let air = Course(|_| Material::Air);
    let rig = humanoid::rig(68);
    let s = rig.pitch;
    let mut a = Animal::new(rig.clone(), V::new(s * 0.5, rig.clearance, 0.)).unwrap();
    a.step(&toe, Drive::default());
    assert!(a
        .feet()
        .iter()
        .all(|f| f.grounded && f.load > 0. && f.at.x < s));
    // Empty out the actual toe cell. The ankle was over air throughout.
    a.step(&air, Drive::default());
    assert!(a.feet().iter().all(|f| !f.grounded && f.load == 0.));
}

#[test]
fn biped_can_walk_backwards_and_turn_in_place() {
    for seed in [0, 68, 179, u32::MAX] {
        let rig = humanoid::rig(seed);
        let h = rig.clearance;
        let mut a = Animal::new(rig, V::Y * h).unwrap();
        for i in 0..720 {
            let speed = (-1.12) * (1. - (-7. * i as f64 * TICK).exp());
            a.step(
                &FLAT,
                Drive {
                    velocity: V::X * speed,
                    ..Drive::default()
                },
            );
            assert!(
                (a.body().orientation * V::Y).y > 0.9,
                "seed {seed} at tick {i} {:?}",
                a.body()
            );
        }
        assert!(a.body().at.x < -2.0, "seed {seed} {:?}", a.body());
        for _ in 0..480 {
            a.step(&FLAT, Drive::default());
        }
        let before = a.body().at;
        for i in 0..960 {
            let heading = (i as f64 * TICK * 1.6).min(std::f64::consts::PI);
            a.step(
                &FLAT,
                Drive {
                    heading,
                    gaze: Q::from_rotation_y(heading) * V::X,
                    ..Drive::default()
                },
            );
        }
        let forward = a.body().orientation * V::X;
        assert!(
            forward.x < -0.95 && before.distance(a.body().at) < 0.55,
            "seed {seed} forward {forward:.2} before {before:.2} end {:.2}",
            a.body().at
        );
    }
}

#[test]
fn active_impact_and_return_to_walking() {
    // The eight-foot stance resists a 1.7 m/s impact. Use a stronger
    // perturbation there to exercise getup with motors always engaged.
    let mut failures = vec![];
    for make in [meerkat::rig, fox, deer, spider, humanoid::rig] {
        for side in [-1., 1.] {
            let rig = make(68);
            let h = rig.clearance;
            let mut a = Animal::new(rig, V::Y * h).unwrap();
            for _ in 0..144 {
                a.step(&FLAT, Drive::default());
            }
            let speed = if a.feet().len() == 8 { 3.4 } else { 1.7 };
            a.push(
                a.body().at + V::Y * h * 0.63,
                V::Z * side * a.mass() * speed,
            );
            let mut min_up = 1.0_f64;
            let mut righted = false;
            for _ in 0..1800 {
                a.step(&FLAT, Drive::default());
                min_up = min_up.min((a.body().orientation * V::Y).y);
                righted |= a.recovering();
            }
            let x = a.body().at.x;
            let stand = (a.body().orientation * V::Y).y;
            for _ in 0..480 {
                a.step(
                    &FLAT,
                    Drive {
                        velocity: V::X * 0.37,
                        ..Drive::default()
                    },
                );
            }
            let dx = a.body().at.x - x;
            if !(min_up < 0.6
                && righted
                && stand > 0.95
                && dx > 0.45
                && (a.body().orientation * V::Y).y > 0.9
                && !a.recovering())
            {
                failures.push(format!(
                    "{} {side} min up {min_up:.2} righting {righted} stand {stand:.2} dx {dx:.2}",
                    a.rig().trunk.name
                ));
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn spider_uses_both_diagonal_groups() {
    let rig = spider(68);
    assert_eq!(rig.limbs.len(), 8);
    let mut a = Animal::new(rig.clone(), V::Y * rig.clearance).unwrap();
    let mut lifted = [0, 0];
    for _ in 0..480 {
        a.step(
            &FLAT,
            Drive {
                velocity: V::X * 0.55,
                ..Drive::default()
            },
        );
        let mut count = [0, 0];
        for (leg, f) in rig.limbs.iter().zip(a.feet()) {
            if f.swinging() {
                count[leg.group] += 1;
            }
        }
        assert!(count[0] == 0 || count[1] == 0);
        for i in 0..2 {
            if count[i] == 4 {
                lifted[i] += 1
            }
        }
    }
    assert!(lifted[0] > 20 && lifted[1] > 20);
}

#[test]
fn wildlife_turns_with_the_target() {
    for (rig, pace) in [(fox(68), 1.48), (deer(68), 1.6), (spider(68), 1.48)] {
        let h = rig.clearance;
        let mut a = Animal::new(rig, V::Y * h).unwrap();
        for frame in 0..102 {
            let heading = -0.94 * (frame as f64 * 0.049).sin();
            let forward = V::new(heading.cos(), 0., -heading.sin());
            for _ in 0..8 {
                a.step(
                    &FLAT,
                    Drive {
                        velocity: forward * 0.46 * pace,
                        heading,
                        gaze: forward,
                        enabled: true,
                    },
                );
            }
            assert!((a.body().orientation * V::Y).y > 0.90);
        }
        assert!(
            a.body().at.x > 1.4 && a.body().at.z.abs() < 0.7,
            "{:?}",
            a.body()
        );
    }
}

#[test]
fn engine_clock_and_reused_poses() {
    let run = |frames, dt| {
        let mut a = start();
        let mut clock = frontier_physics::Clock::default();
        let mut p = Vec::new();
        for _ in 0..frames {
            for _ in 0..clock.advance(dt, PERIOD) {
                a.step(
                    &FLAT,
                    Drive {
                        velocity: V::X * 0.49,
                        ..Drive::default()
                    },
                );
            }
            a.poses_into(&mut p);
            assert_eq!(p.len(), a.rig().parts().count());
        }
        assert_eq!(clock.tick, frontier_physics::HZ);
        p
    };
    for (a, b) in run(30, 1. / 30.).iter().zip(run(60, 1. / 60.)) {
        assert_eq!(a.at, b.at);
        assert_eq!(a.orientation, b.orientation);
    }
}

#[test]
fn walk_and_trot_use_different_contact_patterns() {
    let peak = |speed| {
        let mut a = start();
        let mut peak = 0;
        for _ in 0..480 {
            a.step(
                &FLAT,
                Drive {
                    velocity: V::X * speed,
                    ..Drive::default()
                },
            );
            peak = peak.max(a.feet().iter().filter(|f| f.swinging()).count());
        }
        peak
    };
    assert_eq!(peak(0.37), 1);
    assert_eq!(peak(0.78), 2);
}

#[test]
fn turning_tracks_the_command_and_retains_balance() {
    let mut a = start();
    for i in 0..102 {
        let heading = -0.94 * (i as f64 * 0.049).sin();
        let forward = Q::from_rotation_y(heading) * V::X;
        for _ in 0..8 {
            a.step(
                &FLAT,
                Drive {
                    velocity: forward * 0.46,
                    gaze: forward,
                    heading,
                    enabled: true,
                },
            );
        }
        let q = a.body().orientation;
        assert!((q * V::Y).y > 0.98);
        assert!((q * V::X).dot(forward) > 0.9);
    }
}

#[test]
fn brakes_on_an_ice_patch_then_balances() {
    let patch = Course(|c| {
        if c.y >= 0 {
            Material::Air
        } else if (9..32).contains(&c.x) {
            Material::Ice
        } else {
            Material::Sand
        }
    });
    let mut problems = Vec::new();
    for (make, pace) in [
        (meerkat::rig as fn(u32) -> Rig, 1.0),
        (fox, 1.48),
        (deer, 1.6),
        (spider, 1.48),
        (humanoid::rig, 1.6),
    ] {
        for seed in [0, 68, 179, u32::MAX] {
            let rig = make(seed);
            let y = rig.clearance;
            let mut a = Animal::new(rig, V::Y * y).unwrap();
            for _ in 0..336 {
                a.step(
                    &patch,
                    Drive {
                        velocity: V::X * (0.62 * pace),
                        ..Drive::default()
                    },
                );
            }
            let begin = a.body().at;
            let mut upright = 1.0_f64;
            for _ in 0..912 {
                a.step(&patch, Drive::default());
                upright = upright.min((a.body().orientation * V::Y).y);
            }
            let stop = a.body().at;
            let dx = stop.x - begin.x;
            let speed = a.velocity().length();
            let level = (a.body().orientation * V::Y).y;
            for _ in 0..240 {
                a.step(&patch, Drive::default());
            }
            let drift = (a.body().at - stop).length();
            if !(upright > 0.75 && dx > 0.4 && speed < 0.01 && level > 0.99 && drift < 0.01) {
                problems.push(format!(
                    "{} {seed}: lean {:.1} degrees, coast {dx:.3} m, speed {speed:.3} m/s, drift {drift:.3} m",
                    a.rig().trunk.name,
                    upright.acos().to_degrees()
                ));
            }
        }
    }
    assert!(problems.is_empty(), "{}", problems.join("\n"));
}

#[test]
fn stand_then_release() {
    let mut a = start();
    for _ in 0..600 {
        a.step(&FLAT, Drive::default())
    }
    assert!(
        (a.body().at.y - a.rig().clearance).abs() < 0.003,
        "{:?}",
        a.body()
    );
    assert!(a.feet().iter().all(|f| f.grounded));
    for _ in 0..480 {
        a.step(
            &FLAT,
            Drive {
                enabled: false,
                ..Drive::default()
            },
        )
    }
    assert!((0.085..0.105).contains(&a.body().at.y), "{:?}", a.body());
}

fn travel(course: &Course, speed: f64) {
    let mut a = start();
    let d = Drive {
        velocity: V::X * speed,
        ..Drive::default()
    };
    for t in 0..960 {
        a.step(course, d);
        assert!(a.body().at.y > 0.158, "{t} {:?}", a.body());
    }
    assert!(a.body().at.x > speed * 3.2, "{:?}", a.body());
    assert!(a.feet().iter().all(|f| f.landings > 4));
}

#[test]
fn voxel_edit_under_forefeet_and_recovery() {
    let mut a = start();
    let mut w = World::empty(2);
    w.set_batch((-10..30).flat_map(|x| {
        (-5..5).flat_map(move |z| (-2..0).map(move |y| (Cell { x, y, z }, Material::Sand)))
    }));
    for _ in 0..208 {
        a.step(&w, Drive::default())
    }
    w.set_batch((0..6).flat_map(|x| (-5..5).map(move |z| (Cell { x, y: -1, z }, Material::Air))));
    for t in 0..560 {
        a.step(
            &w,
            Drive {
                velocity: if t < 80 { V::ZERO } else { V::X * 0.36 },
                ..Drive::default()
            },
        );
        if t == 0 {
            assert!(a.feet()[..2].iter().all(|f| f.load == 0. && !f.grounded))
        }
        assert!((a.body().orientation * V::Y).y > 0.8, "{t} {:?}", a.body());
    }
    assert!(a.body().at.x > 0.5 && a.body().at.y > 0.20);
}

#[test]
fn knee_limits_and_invalid_rigs() {
    let mut r = meerkat::rig(68);
    let leg = &mut r.limbs[0];
    leg.flexion = [0.5, 2.3];
    for (d, angle) in [(leg.max_length(), 0.5), (leg.min_length(), 2.3)] {
        let end = -V::Y * d;
        let knee = leg.knee(V::ZERO, end, Q::IDENTITY);
        assert!((knee.angle_between(end - knee) - angle).abs() < 1e-8);
    }
    leg.flexion = [2., 1.];
    assert!(Animal::new(r, V::ZERO).is_err());
}

#[test]
fn floor_below_bridge_at_negative_coordinates() {
    let mut w = World::empty(7);
    for y in [-3, 4] {
        w.set(Cell { x: -1, y, z: -1 }, Material::Stone)
    }
    let p = V::new(-0.01, 0., -0.01);
    assert_eq!(w.floor(p, 0.15, 0.4), Some(-0.125));
    assert_eq!(w.floor(p, 0.45, 0.4), Some(0.3125));
    w.set(
        Cell {
            x: -1,
            y: -3,
            z: -1,
        },
        Material::Air,
    );
    assert_eq!(w.floor(p, 0.15, 0.4), None);
}

#[test]
fn passive_impact_settles_without_launching_from_a_corner() {
    let mut a = Animal::new(meerkat::rig(68), V::Y * 0.65).unwrap();
    for _ in 0..240 {
        a.step(
            &FLAT,
            Drive {
                enabled: false,
                ..Drive::default()
            },
        )
    }
    assert!(
        a.velocity().length() < 0.01 && a.spin().length() < 0.02,
        "{:?} {:?}",
        a.velocity(),
        a.spin()
    );
    assert!((a.body().at - V::Y * 0.09375).length() < 0.001);
}

#[test]
fn seeded_anatomy_is_stable_and_varies() {
    let shape = |seed| {
        meerkat::rig(seed)
            .parts()
            .flat_map(|p| p.cells.iter().map(|b| (b.center, b.rgb)))
            .collect::<Vec<_>>()
    };
    assert_eq!(shape(68), shape(68));
    assert_ne!(shape(68), shape(69));
    for i in [0, 1, 2, 5, 87, 934, u32::MAX] {
        let r = meerkat::rig(i);
        let y = r.clearance;
        let mut a = Animal::new(r, V::Y * y).unwrap();
        for _ in 0..720 {
            a.step(
                &STEPS,
                Drive {
                    velocity: V::X * 0.57,
                    ..Drive::default()
                },
            );
        }
        assert!(
            a.body().at.x > 1.45 && a.body().at.y > 0.185,
            "seed {i} {:?}",
            a.body()
        );
    }
}
#[test]
fn walk() {
    travel(&FLAT, 0.37)
}
#[test]
fn trot() {
    travel(&FLAT, 0.78)
}
#[test]
fn ridge() {
    travel(&STEPS, 0.57)
}

#[test]
fn recover_from_shove() {
    let mut a = start();
    for _ in 0..120 {
        a.step(&FLAT, Drive::default())
    }
    a.push(a.body().at + V::Y * 0.04, V::Z * a.mass() * 0.48);
    for _ in 0..720 {
        a.step(&FLAT, Drive::default())
    }
    assert!(
        a.body().at.z > 0.01
            && a.velocity().length() < 0.01
            && a.body().orientation.to_scaled_axis().length() < 0.04,
        "{:?} {:?}",
        a.body(),
        a.velocity()
    );
}

#[test]
fn ice_does_not_act_like_sand() {
    let ice = Course(|c| {
        if c.y < 0 {
            Material::Ice
        } else {
            Material::Air
        }
    });
    let coast = |t: &Course| {
        let mut a = start();
        for _ in 0..60 {
            a.step(t, Drive::default())
        }
        a.push(a.body().at, V::X * 0.38 * a.mass());
        for _ in 0..100 {
            a.step(t, Drive::default())
        }
        a.body().at.x
    };
    let (dry, slip) = (coast(&FLAT), coast(&ice));
    assert!(slip > dry * 1.7, "{dry} vs {slip}");
}

#[test]
fn support_removed_cannot_propel_the_body() {
    let mut a = start();
    for _ in 0..240 {
        a.step(&FLAT, Drive::default())
    }
    let empty = Course(|_| Material::Air);
    let momentum = |a: &Animal| {
        let m = a.rig().limbs[0].pieces[2].mass(a.rig().pitch);
        a.velocity() * (a.mass() - 4. * m) + a.feet().iter().map(|f| f.velocity * m).sum::<V>()
    };
    let initial = momentum(&a);
    for _ in 0..60 {
        a.step(
            &empty,
            Drive {
                velocity: V::X,
                ..Drive::default()
            },
        );
        assert!(a.feet().iter().all(|f| !f.grounded && f.load == 0.));
    }
    let fall = V::Y * frontier_physics::GRAVITY as f64 * TICK * 60. * a.mass();
    assert!((momentum(&a) - initial + fall).length() < 1e-7);
}

#[test]
fn replay_and_part_order() {
    let (mut a, mut b) = (start(), start());
    for _ in 0..480 {
        let d = Drive {
            velocity: V::X * 0.52,
            ..Drive::default()
        };
        a.step(&STEPS, d);
        b.step(&STEPS, d);
        let poses = a.poses();
        assert_eq!(poses.len(), a.rig().parts().count());
        for (p, q) in poses.iter().zip(b.poses()) {
            assert_eq!(p.at, q.at);
            assert_eq!(p.orientation, q.orientation);
        }
        for (i, l) in a.rig().limbs.iter().enumerate() {
            for j in 0..2 {
                let k = 3 * i + j + 1;
                assert!((poses[k].at.distance(poses[k + 1].at) - l.reach[j]).abs() < 0.001);
            }
        }
    }
}
#[test]
fn six_limbs_no_secondary_chains() {
    let mut rig = meerkat::rig(9);
    rig.chains.clear();
    for i in 0..2 {
        let mut middle = rig.limbs[i].clone();
        middle.group = 1 - middle.group;
        middle.rest.x = 0.;
        middle.socket.x = 0.;
        rig.limbs.push(middle);
    }
    let y = rig.clearance;
    let mut a = Animal::new(rig, V::Y * y).unwrap();
    for _ in 0..720 {
        a.step(
            &FLAT,
            Drive {
                velocity: V::X * 0.34,
                ..Drive::default()
            },
        )
    }
    assert!(
        a.body().at.x > 0.8 && a.body().at.y > 0.18,
        "{:?}",
        a.body()
    );
    assert!(a.feet().iter().all(|f| f.landings >= 4));
}
