use super::*;
use crate::{Cell, VoxelGrid};

struct Sky(bool);
impl Terrain for Sky {
    fn grid(&self) -> VoxelGrid {
        VoxelGrid::DEFAULT
    }
    fn material(&self, cell: Cell) -> Material {
        if cell.y < 0 || self.0 && cell.x == 0 {
            Material::Stone
        } else {
            Material::Air
        }
    }
}

fn snapshot(group: &impl Motion) -> Vec<u8> {
    let mut data = Vec::new();
    group.write_motion(&mut data);
    data
}

#[test]
fn confirmed_sightings_are_local_and_do_not_replace_a_drive() {
    let mut school = School::new(68, 3, -V::Y * 3., 0.);
    let at = school.fish[0].body().at + 0.3 * V::X;
    school.set_active(1, false);
    let before = snapshot(&school);
    assert!(!school.notice(1, at, 10.));
    assert!(!school.notice(3, at, 10.));
    assert!(!school.notice(0, at, 0.1));
    assert!(!school.notice(0, at, f64::NAN));
    assert!(!school.notice(0, V::NAN, 1.));
    assert_eq!(snapshot(&school), before);
    assert!(school.notice(0, at, 10.));
    assert_eq!(school.fleeing(), 1);
    assert!(!school.notice(0, at, 1.));
    let manual = Drive {
        velocity: V::Z,
        ..Drive::default()
    };
    assert_eq!(school.command(0, Some(manual)).velocity, V::Z);
}

#[test]
fn visible_alarm_spreads_one_social_link_at_a_time_and_dies_away() {
    let at = V::new(-2., 4., 0.);
    let mut controller = Steering::new(10, 3, at, 0., AIR);
    let states = |i: usize| (at - V::X * (8. * i as f64), V::ZERO);
    let threat = Some(at + V::X * 2.4);
    for _ in 0..12 {
        controller.steer(&Sky(true), threat, states);
    }
    assert_eq!(controller.fleeing(), 0, "solid wall should hide threat");
    for expected in 1..=3 {
        for _ in 0..12 {
            controller.steer(&Sky(false), threat, states);
        }
        assert_eq!(controller.fleeing(), expected);
    }
    for _ in 0..480 {
        controller.steer(&Sky(false), None, states);
    }
    assert_eq!(controller.fleeing(), 0);
}

#[test]
fn releasing_manual_control_respects_turn_and_acceleration_limits() {
    let mut birds = Flock::new(9, 2, V::Y * 4., 0.);
    birds.steer(&Sky(false), None);
    let manual = Drive {
        heading: std::f64::consts::PI,
        velocity: -V::X * 4.,
        gaze: -V::X,
        enabled: true,
    };
    birds.command(0, Some(manual));
    birds.steer(&Sky(false), None);
    let next = birds.command(0, None);
    assert!((next.heading - manual.heading).abs() < 0.01);
    assert!(next.velocity.distance(manual.velocity) < 0.31);

    birds.set_active(1, false);
    assert!(!birds.command(1, Some(manual)).enabled);
    birds.startle(birds.birds[1].body().at, 0.5).unwrap();
    assert_eq!(birds.fleeing(), 0);
}

#[test]
fn obstacle_changes_course_before_contact() {
    let mut group = Flock::new(68, 1, V::new(-2., 3., 0.), 0.);
    for _ in 0..36 {
        group.step(&Sky(true), None, Flow::default());
    }
    assert!(group.birds[0].body().at.x < -1.);
    assert!(group.drive(0).heading.abs() > 0.24);
}

#[test]
fn school_detects_one_dry_cell_at_custom_pitch_and_resumes_after_flooding() {
    struct Channel(bool);
    impl Terrain for Channel {
        fn grid(&self) -> VoxelGrid {
            VoxelGrid::new(0.03125).unwrap()
        }
        fn material(&self, cell: Cell) -> Material {
            if self.0 && cell.x == 13 {
                Material::Air
            } else {
                Material::Water
            }
        }
    }
    // The gap is only 40.625 cm ahead. Traversing with the default pitch
    // instead would place it outside the stationary fish's sensor range.
    let new = || School::new(42, 1, V::Y, 0.);
    let (mut open, mut blocked) = (new(), new());
    for _ in 0..120 {
        open.steer(&Channel(false), None);
        blocked.steer(&Channel(true), None);
    }
    assert!((open.drive(0).heading - blocked.drive(0).heading).abs() > 0.5);
    for _ in 0..240 {
        open.steer(&Channel(false), None);
        blocked.steer(&Channel(false), None);
    }
    assert!(open.drive(0).velocity.distance(blocked.drive(0).velocity) < 0.01);
}

#[test]
fn mid_alarm_checkpoint_restores_controllers_and_inactive_slots() {
    let at = V::new(2., 3., -5.);
    let mut a = Flock::new(41, 4, at, 0.6);
    let mut b = Flock::new(41, 4, V::ZERO, 0.);
    let mut c = School::new(17, 3, V::Y, -0.87);
    let mut d = School::new(17, 3, V::ZERO, 0.);
    a.set_active(1, false);
    c.set_active(2, false);
    for _ in 0..53 {
        a.step(&Sky(false), Some(at + V::Z), Flow::default());
        c.step(&swim::Pond, Some(V::Y + V::X), Flow::default());
    }
    assert!(a.fleeing() > 0 && c.fleeing() > 0);
    let bytes = snapshot(&a);
    b.read_motion(&mut &bytes[..]).unwrap();
    d.read_motion(&mut &snapshot(&c)[..]).unwrap();
    assert!(!b.active(1) && !d.active(2));
    assert!(!b.drive(1).enabled && !d.drive(2).enabled);
    for _ in 0..140 {
        let flow = Flow {
            wind: V::Z * 0.52,
            current: V::Z * 0.14,
        };
        for group in [&mut a, &mut b] {
            group.step(&Sky(false), None, flow);
        }
        for group in [&mut c, &mut d] {
            group.step(&swim::Pond, None, flow);
        }
    }
    assert_eq!(snapshot(&a), snapshot(&b));
    assert_eq!(snapshot(&c), snapshot(&d));
    assert!(b.read_motion(&mut &bytes[..bytes.len() - 1]).is_err());
    assert!(Flock::new(42, 4, at, 0.6)
        .read_motion(&mut &bytes[..])
        .is_err());
}

fn nearest<const N: usize>(points: &[V; N]) -> (f64, f64) {
    let mut near = f64::INFINITY;
    let mut far: f64 = 0.;
    for (i, p) in points.iter().enumerate() {
        let mut d = f64::INFINITY;
        for (j, q) in points.iter().enumerate() {
            if i != j {
                d = d.min(p.distance(*q));
            }
        }
        near = near.min(d);
        far = far.max(d);
    }
    (near, far)
}

fn diameter(points: &[V]) -> f64 {
    points
        .iter()
        .flat_map(|p| points.iter().map(move |q| p.distance(*q)))
        .fold(0., f64::max)
}

#[test]
fn free_flight_and_swimming_keep_neighbours_without_position_constraints() {
    let mut birds = Flock::new(68, 7, 4. * V::Y, 0.);
    let mut fish = School::new(68, 8, V::Y, 0.);
    let mut bird_span: (f64, f64) = (f64::INFINITY, 0.);
    let mut fish_span: (f64, f64) = (f64::INFINITY, 0.);
    for t in 0..1440 {
        birds.step(&Sky(false), None, Flow::default());
        fish.step(&swim::Pond, None, Flow::default());
        let flying: [_; 7] = std::array::from_fn(|i| birds.birds[i].body().at);
        let swimming: [_; 8] = std::array::from_fn(|i| fish.fish[i].center());
        let b = nearest(&flying);
        let f = nearest(&swimming);
        bird_span = (bird_span.0.min(b.0), bird_span.1.max(b.1));
        fish_span = (fish_span.0.min(f.0), fish_span.1.max(f.1));
        assert!(
            flying.iter().all(|p| (1.5..6.5).contains(&p.y)),
            "tick {t}, {flying:?}"
        );
        assert!(
            fish.fish.iter().all(|f| f.wet() > 0.99),
            "tick {t}, {swimming:?}"
        );
    }
    assert!(
        bird_span.0 > 1.4 && bird_span.1 < 4.2 && fish_span.0 > 0.65 && fish_span.1 < 2.,
        "nearest neighbour distances {bird_span:?} and {fish_span:?}"
    );
    assert!(birds.birds[0].body().at.distance(4. * V::Y) > 6.);
    assert!(fish.fish[0].center().distance(V::Y) > 1.);
}

#[test]
fn threat_scatter_and_rejoin() {
    let mut results = Vec::new();
    for seed in [68, 11, 867] {
        let mut birds = Flock::new(seed, 7, V::Y * 4., 0.);
        let mut near: f64 = f64::INFINITY;
        let mut when = 0;
        let mut threat = None;
        let mut peak = 0;
        for tick in 0..2400 {
            if tick == 600 {
                let lead = birds
                    .birds
                    .iter()
                    .map(|b| b.body().at)
                    .max_by(|a, b| a.x.total_cmp(&b.x))
                    .unwrap();
                threat = Some(lead + V::new(1.62, 0., 0.9));
            } else if tick == 776 {
                threat = None;
            }
            birds.step(&Sky(false), threat, Flow::default());
            peak = peak.max(birds.fleeing());
            let positions: [_; 7] = std::array::from_fn(|i| birds.birds[i].body().at);
            let d = nearest(&positions);
            if d.0 < near {
                near = d.0;
                when = tick;
            }
            if tick == 2399 {
                results.push((
                    seed,
                    near,
                    when,
                    d.1,
                    diameter(&positions),
                    peak,
                    birds.fleeing(),
                ));
            }
        }
    }
    assert!(
        results.iter().all(|&(_, n, _, d, span, peak, end)| n > 1.3
            && d < 5.
            && span < 11.
            && peak > 3
            && end == 0),
        "{results:?}"
    );
}

#[test]
fn evading_school_stays_submerged_and_regroups() {
    let mut school = School::new(68, 8, V::Y, 0.);
    let mut threat = None;
    let mut peak = 0;
    let mut near = f64::INFINITY;
    let mut final_span = 0.;
    for t in 0..2040 {
        if t == 600 {
            let lead = school
                .fish
                .iter()
                .map(|f| f.center())
                .max_by(|a, b| a.x.total_cmp(&b.x))
                .unwrap();
            threat = Some(lead + V::new(0.81, 0., 0.45));
        } else if t == 776 {
            threat = None;
        }
        school.step(&swim::Pond, threat, Flow::default());
        let positions: [_; 8] = std::array::from_fn(|i| school.fish[i].center());
        peak = peak.max(school.fleeing());
        near = near.min(nearest(&positions).0);
        final_span = diameter(&positions);
        assert!(school.fish.iter().all(|f| f.wet() > 0.95));
    }
    assert!(peak > 4 && school.fleeing() == 0);
    assert!(
        near > 0.6 && final_span < 5.5,
        "min {near}, span {final_span}"
    );
}

#[test]
fn repeated_disturbances_at_waterline_reach_both_groups_and_expire() {
    // Hold the bodies fixed to isolate the extent and lifetime of sensing.
    // The second disturbance comes from the opposite side, in the water.
    let mut birds = Flock::new(317, 3, V::Y * 4., 0.);
    let mut fish = School::new(317, 4, V::Y, 0.);
    for source in [V::new(0., 2.15, 1.), V::new(0., 1.5, -1.)] {
        for _ in 0..36 {
            birds.steer(&swim::Pond, Some(source));
            fish.steer(&swim::Pond, Some(source));
        }
        assert_eq!((birds.fleeing(), fish.fleeing()), (3, 4));
        for _ in 0..480 {
            birds.steer(&swim::Pond, None);
            fish.steer(&swim::Pond, None);
        }
        assert_eq!((birds.fleeing(), fish.fleeing()), (0, 0));
    }
}

#[test]
fn sound_between_ticks_is_local_and_checkpointed() {
    let at = V::Y * 4.;
    let mut g = Flock::new(317, 4, at, 0.);
    g.steer(&Sky(false), None);
    assert!(g.startle(at, f64::NAN).is_err());
    g.startle(at + V::Z * 0.09, 0.5).unwrap();
    assert_eq!(g.fleeing(), 1);
    let mut restored = Flock::new(317, 4, V::ZERO, 0.);
    restored.read_motion(&mut &snapshot(&g)[..]).unwrap();
    for _ in 0..36 {
        g.steer(&Sky(false), None);
        restored.steer(&Sky(false), None);
    }
    assert_eq!(restored.fleeing(), 4);
    assert_eq!(snapshot(&g), snapshot(&restored));

    // Isolate the motor response from the other birds' spacing forces.
    // Give the bird time to turn, keeping its body fixed for this probe.
    for side in [1., -1.] {
        let mut bird = Flock::new(317, 1, at, 0.);
        bird.startle(at + V::Z * (side * 0.09), 0.5).unwrap();
        for _ in 0..120 {
            bird.steer(&Sky(false), None);
        }
        assert!(bird.drive(0).velocity.z * side < -0.5);
    }
}
