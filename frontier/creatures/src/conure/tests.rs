use super::*;

struct Sand;
impl Terrain for Sand {
    fn grid(&self) -> VoxelGrid {
        VoxelGrid::DEFAULT
    }
    fn material(&self, c: Cell) -> Material {
        if c.y < 0 {
            Material::Sand
        } else {
            Material::Air
        }
    }
}
#[test]
fn launch_bank_support_removal_and_weak_wing() {
    for seed in [68, 0, 1, 179, u32::MAX] {
        let rig = rig(seed);
        for k in 0..4 {
            let frames = demo(seed, k);
            let end = frames.last().unwrap();
            assert_eq!(frames.len(), 150);
            assert!(frames.iter().any(|f| f.poses[0].at.y > 1.));
            for (i, f) in frames.iter().enumerate() {
                assert!(f.speed.is_finite() && f.speed < 12.);
                assert_eq!(f.poses.len(), rig.parts().count());
                for (part, t) in rig.parts().zip(&f.poses) {
                    assert!(t.orientation.is_normalized());
                    assert!(
                        part.cells.iter().all(|c| t.point(c.center).y >= -0.001),
                        "seed {seed}, study {k}, frame {i}: {} buried",
                        part.name
                    );
                }
            }
            if k == 1 {
                assert!(end.poses[0].at.x > 15. && end.poses[0].at.z < -8.);
                assert!(frames[10..].iter().all(|f| f.loads == [0., 0.]));
            } else {
                assert!(end.speed < 0.1 && end.loads.iter().sum::<f64>() > 0.);
            }
            if k == 2 {
                assert!(frames[59].loads.iter().all(|v| *v > 0.));
                assert_eq!(frames[60].loads, [0., 0.]);
                assert!(frames[63].poses[0].at.y < frames[59].poses[0].at.y - 0.05);
            }
        }
    }
}

#[test]
fn resting_load_and_launch() {
    let mut b = Bird::new(68, V::Y * rig(68).clearance);
    for _ in 0..120 {
        b.step(&Sand, Flight::default());
    }
    assert!((b.loads().iter().sum::<f64>() - b.mass() * G).abs() < 1e-6);
    assert_eq!(b.power(), 0.);
    for _ in 0..880 {
        b.step(
            &Sand,
            Flight {
                velocity: V::X * 6.,
                mode: Mode::Flap,
                ..Flight::default()
            },
        );
        assert!(b.power() <= 950. * b.mass() && b.wingbeat_hz() <= 7.25);
    }
    assert!(b.at.y > 1. && b.at.x > 15.);
}

#[test]
fn ice_under_the_toes_reduces_traction_even_when_the_center_is_air() {
    struct Ledge(Material);
    impl Terrain for Ledge {
        fn grid(&self) -> VoxelGrid {
            VoxelGrid::DEFAULT
        }
        fn material(&self, c: Cell) -> Material {
            if c.y < 0 && (c.z == 1 || c.z == -2) {
                self.0
            } else {
                Material::Air
            }
        }
    }
    let drift = |mat| {
        let mut b = Bird::new(68, V::Y * rig(68).clearance);
        b.push(V::X * b.mass());
        for _ in 0..96 {
            b.step(&Ledge(mat), Flight::default());
        }
        assert!(b.grounded());
        b.body().at.x
    };
    assert!(drift(Material::Ice) > 3. * drift(Material::Stone));
}

#[test]
fn bill_stops_at_a_head_height_obstacle() {
    struct Lintel;
    impl Terrain for Lintel {
        fn grid(&self) -> VoxelGrid {
            VoxelGrid::DEFAULT
        }
        fn material(&self, c: Cell) -> Material {
            if c.x >= 16 && c.y >= 5 {
                Material::Stone
            } else {
                Sand.material(c)
            }
        }
    }
    let mut b = Bird::new(68, V::Y * rig(68).clearance);
    let mut stopped = false;
    for _ in 0..576 {
        b.step(
            &Lintel,
            Flight {
                velocity: V::X * 0.4,
                ..Flight::default()
            },
        );
        stopped |= b.obstructed();
        let head = b.head();
        assert!(b.rig.chains[0].links[0]
            .0
            .cells
            .iter()
            .all(|c| head.point(c.center).x < 1.));
    }
    assert!(stopped && b.at.x > 0.3 && b.at.x < 0.8);
}

#[test]
fn drag_responds_to_wind_with_disabled_motors() {
    let mut b = Bird::new(68, V::Y * 10.);
    for _ in 0..120 {
        b.step(
            &Sand,
            Flight {
                wind: V::X * 10.,
                mode: Mode::Fall,
                ..Flight::default()
            },
        );
        assert_eq!(b.power(), 0.);
    }
    assert!(b.velocity().x > 0.3 && b.velocity().y < -4.);
}

#[test]
fn custom_rig_and_repeatable_morphology() {
    let mut counts = std::collections::BTreeSet::new();
    for seed in 0..64 {
        let a = rig(seed);
        a.validate().unwrap();
        let b = rig(seed);
        let geometry = |r: &Rig| {
            r.parts()
                .flat_map(|p| p.cells.iter().map(|b| (b.center, b.rgb)))
                .collect::<Vec<_>>()
        };
        assert_eq!(geometry(&a), geometry(&b));
        counts.insert(geometry(&a).len());
        let mut custom = a.clone();
        custom.trunk.density *= 1.5;
        let heavier = Bird::from_rig(custom, V::Y).unwrap();
        let normal = Bird::from_rig(a, V::Y).unwrap();
        assert!(heavier.mass() > normal.mass());
        assert_eq!(normal.wing_area(Side::Right), normal.wing_area(Side::Left));
    }
    assert!(counts.len() > 3);
    let mut reversed = rig(68);
    reversed.chains.swap(2, 3);
    assert!(Bird::from_rig(reversed, V::Y).is_err());
    let mut missing = rig(68);
    missing.chains.pop();
    assert!(Bird::from_rig(missing, V::Y).is_err());
}

#[test]
fn removal_conserves_mass_and_changes_lift() {
    let mut b = Bird::new(68, V::Y * 8.);
    b.push(V::X * 3.);
    let mass = b.mass();
    let inertia = b.roll_inertia();
    let area = b.wing_area(Side::Right);
    let out = b.clip_wing(Side::Right, 0.31);
    let clipped = b.roll_inertia();
    assert!(clipped < inertia);
    let (partial, poses) = b.physical_rig();
    partial.validate().unwrap();
    assert_eq!(partial.parts().count(), poses.len());
    assert!(!out.is_empty());
    assert!(out
        .iter()
        .all(|t| t.pose.at.is_finite() && t.velocity == b.velocity() && t.mass > 0.));
    let debris = out.iter().map(|t| t.mass).sum::<f64>();
    assert!((mass - b.mass() - debris).abs() < 1e-10);
    assert!(b.wing_area(Side::Right) < area);
    assert_eq!(b.wing_area(Side::Left), area);
    assert!(b.clip_wing(Side::Right, 0.31).is_empty());
    b.clip_wing(Side::Right, 0.);
    b.clip_wing(Side::Left, 0.);
    assert!(b.roll_inertia() > 0. && b.roll_inertia() < clipped);
    let (trimmed, poses) = b.physical_rig();
    trimmed.validate().unwrap();
    assert_eq!(trimmed.chains.len(), 2);
    assert_eq!(trimmed.parts().count(), poses.len());
    assert!((Bird::extended_moment(&trimmed) - b.roll_inertia()).abs() < 1e-12);
    assert_eq!(b.poses().len(), b.rig().parts().count());
    for _ in 0..120 {
        b.step(
            &Sand,
            Flight {
                mode: Mode::Flap,
                ..Flight::default()
            },
        );
        assert_eq!(b.power(), 0.);
        assert_eq!(b.wingbeat_hz(), 0.);
    }
    assert!(b.velocity().y < -4.);
}

#[test]
fn injury_rolls_toward_weak_side() {
    let bank = |side| {
        let mut b = Bird::new(68, V::Y * 10.);
        b.set_strength(side, 0.08);
        for _ in 0..75 {
            b.step(
                &Sand,
                Flight {
                    mode: Mode::Flap,
                    ..Flight::default()
                },
            );
        }
        b.bank.angle
    };
    let a = bank(Side::Right);
    let b = bank(Side::Left);
    assert!(
        a > 0.06 && b < -0.06 && (a + b).abs() < 1e-8,
        "roll {a} {b}"
    );
}

#[test]
fn passive_gliding_loses_energy_in_still_air() {
    let mut b = Bird::new(68, V::Y * 20.);
    b.push(V::X * 8. * b.mass());
    let energy = |b: &Bird| 0.5 * b.velocity().length_squared() + G * b.body().at.y;
    for _ in 0..600 {
        let before = energy(&b);
        b.step(
            &Sand,
            Flight {
                mode: Mode::Glide,
                ..Flight::default()
            },
        );
        assert_eq!(b.power(), 0.);
        assert!(energy(&b) <= before);
    }
    assert!(b.body().at.x > 10. && b.body().at.y > 10.);
}
#[test]
fn broadside_gust_loses_lift_continuously_and_catches_the_open_wing() {
    let load = |forward: f64, open: bool| {
        let mut bird = Bird::new(68, V::Y * 12.);
        bird.spread = if open { 1. } else { 0. };
        let command = Flight {
            mode: if open { Mode::Glide } else { Mode::Fall },
            wind: V::new(-forward, 10., 0.),
            ..Flight::default()
        };
        let f = bird.air_load(&Sand, command, false);
        assert_eq!(bird.power(), 0.);
        f
    };
    let up = load(0., true);
    let below = load(-1e-6, true);
    let above = load(1e-6, true);
    assert!(up.y > 2. * load(0., false).y && up.x.abs() < 1e-8);
    assert!(
        above.distance(below) < up.length() * 1e-5,
        "{below:?} {above:?}"
    );
    let lateral = |x| {
        load(x, true)
            .reject_from_normalized(V::new(x, -10., 0.).normalize())
            .length()
    };
    assert!(lateral(0.5) < 0.02 * lateral(8.));
}

#[test]
fn passive_air_impulses_do_not_add_energy_in_a_gust_even_for_light_custom_rigs() {
    let mut r = rig(68);
    r.trunk.density *= 0.01;
    for l in &mut r.limbs {
        for p in &mut l.pieces {
            p.density *= 0.01;
        }
    }
    for c in &mut r.chains {
        for (p, _) in &mut c.links {
            p.density *= 0.01;
        }
    }
    let mut bird = Bird::from_rig(r, V::Y * 20.).unwrap();
    bird.spread = 1.;
    for flow in [
        V::X * 35.,
        -V::Y * 29.,
        V::Z * 23.,
        V::new(42., -12., 13.),
        V::new(-27., 2., 9.),
        V::ZERO,
    ] {
        let f = bird.air_load(
            &Sand,
            Flight {
                mode: Mode::Glide,
                wind: -flow,
                ..Flight::default()
            },
            false,
        );
        let after = flow + f * (TICK / bird.mass());
        assert!(after.is_finite());
        assert!(
            after.length_squared() <= flow.length_squared() + 1e-10,
            "{flow:?} -> {after:?}"
        );
        assert!(after.dot(flow) >= -1e-9, "overshot incident air");
        assert_eq!(bird.power(), 0.);
    }
}
