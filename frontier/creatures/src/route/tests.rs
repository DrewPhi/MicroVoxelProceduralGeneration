use super::*;
use crate::{fox, humanoid, meerkat, Material, VoxelGrid};
use std::cell::Cell as Counter;

#[derive(Default)]
struct Court {
    calls: Counter<usize>,
    gate: bool,
    blocked: bool,
}
impl Terrain for Court {
    fn grid(&self) -> VoxelGrid {
        VoxelGrid::DEFAULT
    }
    fn material(&self, c: Cell) -> Material {
        self.calls.set(self.calls.get() + 1);
        // A U opens to the west. Reaching the east side requires walking
        // away from the destination first. Both wings are one cell thick.
        if c.y < 0
            || (c.y < 24
                && ((c.x == 12 && c.z.abs() <= 14 && (!self.gate || c.z.abs() > 6))
                    || (c.z.abs() == 14 && (-13..=12).contains(&c.x))
                    || (self.blocked && c.x == 20)))
        {
            Material::Stone
        } else {
            Material::Air
        }
    }
}

fn hull() -> Clearance {
    Clearance {
        half_width: 0.03125,
        height: 0.5,
        up: 0.0625,
        down: 0.0625,
    }
}
#[test]
fn native_route_handles_layers_narrow_corners_and_ceilings() {
    struct Cave;
    impl Terrain for Cave {
        fn grid(&self) -> VoxelGrid {
            VoxelGrid::DEFAULT
        }
        fn material(&self, c: Cell) -> Material {
            if c.y < 0
                || c.y == 12
                || (c.y == 6 && c.x == 0)
                || (c.x == 2 && c.z == 3 && c.y < 12)
                || (c.x == 3 && c.z == 2 && c.y < 12)
            {
                Material::Stone
            } else {
                Material::Air
            }
        }
    }
    let x = V::X;
    let mut upper = Search::new(&Cave, hull(), -x + V::Y * 0.8125, x + V::Y * 0.8125).unwrap();
    assert_eq!(upper.advance(&Cave, 48), State::Ready);
    assert!(upper.path().unwrap().iter().all(|p| p.y == 0.8125));
    let mut lower = Search::new(&Cave, hull(), -x, x).unwrap();
    assert_eq!(lower.advance(&Cave, 128), State::Searching);
    let mut corner =
        Search::new(&Cave, hull(), V::new(0.13, 0., 0.13), V::new(0.2, 0., 0.2)).unwrap();
    assert_eq!(corner.advance(&Cave, 50), State::Ready);
    assert!(corner.path().unwrap().len() > 2, "cut a blocked diagonal");
    let mut levels = Search::new(&Cave, hull(), x, x + V::Y * 0.8125).unwrap();
    assert_eq!(levels.advance(&Cave, 128), State::Searching);
    assert!(levels.path().is_none());
}

#[test]
fn respects_budget_and_repeats_the_same_route_with_any_slice_size() {
    let terrain = Court::default();
    let body = Clearance::walking(&fox(68));
    let plan = |slice| {
        let mut s = Search::new(&terrain, body, V::ZERO, V::X * 2.).unwrap();
        let n = terrain.calls.get();
        assert_eq!(s.advance(&terrain, 0), State::Searching);
        assert_eq!(n, terrain.calls.get());
        loop {
            let old = s.expanded();
            let phase = s.advance(&terrain, slice);
            assert!(s.expanded() - old <= slice);
            if phase != State::Searching {
                assert_eq!(phase, State::Ready);
                break;
            }
        }
        let path = s.path().unwrap();
        assert!(path.iter().any(|p| p.x < -0.82));
        assert!(path.iter().all(|p| p.y == 0.));
        assert!(s.expanded() < 3500);
        path
    };
    let a = plan(1);
    assert_eq!(a, plan(257));
    let mut changed = Search::new(
        &Court {
            gate: true,
            ..Court::default()
        },
        body,
        V::ZERO,
        V::X * 2.,
    )
    .unwrap();
    assert_eq!(
        changed.advance(
            &Court {
                gate: true,
                ..Court::default()
            },
            42
        ),
        State::Ready
    );
    assert!(changed.path().unwrap().len() < a.len() / 2);
}

#[test]
fn steps_and_support_follow_actual_world_pitch() {
    struct Stairs;
    impl Terrain for Stairs {
        fn grid(&self) -> VoxelGrid {
            VoxelGrid::new(0.1).unwrap()
        }
        fn material(&self, c: Cell) -> Material {
            if c.y < (c.x.div_euclid(3)).clamp(0, 6) {
                Material::Stone
            } else {
                Material::Air
            }
        }
    }
    let mut body = hull();
    body.up = 0.11;
    let mut s = Search::new(&Stairs, body, -V::X, V::new(2., 0.6, 0.)).unwrap();
    assert_eq!(s.advance(&Stairs, 100), State::Ready);
    let path = s.path().unwrap();
    assert_eq!(path.len(), 31);
    assert!((path.last().unwrap().y - 0.6).abs() < 1e-12);
    let mut down = Search::new(&Stairs, body, V::new(2., 0.6, 0.), -V::X).unwrap();
    assert_eq!(down.advance(&Stairs, 100), State::Searching);
    assert!(Search::new(&Stairs, body, V::NAN, V::ZERO).is_err());
}

#[test]
fn plans_and_follows_a_detour_with_physical_feet() {
    let t = Court::default();
    let end = V::X * 2.;
    for r in [fox(68), meerkat::rig(68), humanoid::rig(68)] {
        let mut a = Animal::new(r.clone(), V::Y * r.clearance).unwrap();
        let mut job = Journey::new(end);
        let mut west = 0f64;
        let mut north = 0f64;
        for tick in 0..9600 {
            let d = job.tick(&t, &a, 6);
            a.step(&t, d);
            west = west.min(a.body().at.x);
            north = north.max(a.body().at.z.abs());
            if tick % 1152 == 0 {
                let mut data = Vec::new();
                job.write(&mut data);
                let mut input = data.as_slice();
                let mut resumed = Journey::read(&t, &a, &mut input).unwrap();
                assert!(input.is_empty());
                let mut roundtrip = Vec::new();
                resumed.write(&mut roundtrip);
                assert_eq!(data, roundtrip);
                let d1 = job.tick(&t, &a, 6);
                let d2 = resumed.tick(&t, &a, 6);
                assert_eq!((d1.velocity, d1.heading), (d2.velocity, d2.heading));
                a.step(&t, d2);
                job = resumed;
            }
            if !matches!(job.status(), Progress::Planning | Progress::Walking) {
                break;
            }
        }
        assert_eq!(
            job.status(),
            Progress::Arrived,
            "{} limbs at {:?}, minimum x {west}, side {north}",
            r.limbs.len(),
            a.body().at
        );
        assert!(west < -0.8 && north > 0.86);
        assert!((a.body().at - end).with_y(0.).length() < r.stride);
        assert!(a.feet().iter().any(|p| p.landings > 5));
    }
}

#[test]
fn a_walker_under_its_goal_sets_off_for_the_stairs() {
    struct Bridge;
    impl Terrain for Bridge {
        fn grid(&self) -> VoxelGrid {
            VoxelGrid::DEFAULT
        }
        fn material(&self, c: Cell) -> Material {
            // Climb east, then come back west on a parallel deck that
            // turns across the starting cell, twelve cells overhead.
            let stairs = c.z <= 6 && c.y < (c.x.div_euclid(4) - 2).clamp(0, 12);
            let deck = (c.x <= 4 || c.z > 6) && c.y == 11;
            if (-6..=64).contains(&c.x) && (-4..=18).contains(&c.z) && (stairs || deck) {
                Material::Stone
            } else {
                Material::Air
            }
        }
    }
    let rig = meerkat::rig(68);
    let s = Bridge.grid().size_m();
    let start = V::new(0.5, 0., 0.5) * s;
    let a = Animal::new(rig.clone(), start + V::Y * rig.clearance).unwrap();
    let mut job = Journey::new(start + V::Y * (12. * s));
    let d = job.tick(&Bridge, &a, NODES * 8);
    assert_eq!(job.status(), Progress::Walking);
    assert!(job.remaining().iter().any(|p| p.x > 50. * s));
    assert!(d.velocity.x > 0., "no departure command: {d:?}");
}

#[test]
fn editing_a_stalled_route_still_wakes_it_after_reload() {
    let mut t = Court {
        gate: true,
        ..Court::default()
    };
    let rig = fox(68);
    let a = Animal::new(rig.clone(), V::Y * rig.clearance).unwrap();
    let mut job = Journey::new(V::X * 2.);
    // Withhold movement to exhaust all three attempts on a valid path.
    for _ in 0..2200 {
        job.tick(&t, &a, 100);
    }
    assert_eq!(job.status(), Progress::Blocked);
    let mut data = Vec::new();
    job.write(&mut data);
    let mut job = Journey::read(&t, &a, &mut data.as_slice()).unwrap();
    t.gate = false;
    if job.may_depend_on(Cell { x: 12, y: 0, z: 0 }) {
        job.invalidate();
    }
    job.tick(&t, &a, 5000);
    assert_eq!(job.status(), Progress::Walking);
    assert!(job.remaining().iter().any(|p| p.x < -0.82));
}

#[test]
fn changing_the_ground_invalidates_a_finished_plan() {
    let mut t = Court {
        gate: true,
        ..Court::default()
    };
    let rig = fox(68);
    let a = Animal::new(rig.clone(), V::Y * rig.clearance).unwrap();
    let mut j = Journey::new(V::X * 2.);
    j.tick(&t, &a, 100);
    let direct = j.remaining().len();
    assert_eq!(j.status(), Progress::Walking);
    t.gate = false;
    j.invalidate();
    assert!(j.remaining().is_empty());
    j.tick(&t, &a, 5000);
    assert_eq!(j.status(), Progress::Walking);
    assert!(j.remaining().len() > direct);
    t.blocked = true;
    j.invalidate();
    // An unreachable target on an infinite floor may leave superseded
    // entries in the heap. Budget for every relaxation, not just nodes.
    assert_eq!(j.tick(&t, &a, NODES * 8 + 1).velocity, V::ZERO);
    assert_eq!(j.status(), Progress::Exhausted);
}

#[test]
fn a_flooded_cut_requires_both_a_water_column_and_a_paddling_walker() {
    use crate::swim::Paddler;
    struct Channel(bool);
    impl Terrain for Channel {
        fn grid(&self) -> VoxelGrid {
            VoxelGrid::DEFAULT
        }
        fn material(&self, c: Cell) -> Material {
            let bottom = -((21 - c.x.max(-1 - c.x)).max(0) / 2);
            if c.y < bottom {
                Material::Sand
            } else if c.y < 0 && (self.0 || c.x.abs() > 3) {
                Material::Water
            } else {
                Material::Air
            }
        }
    }
    let wet = Channel(true);
    let rig = fox(68);
    let start = -V::X * 2.;
    let end = V::X * 2.;
    let mut s = Search::crossing(&wet, &rig, start, end).unwrap();
    assert_eq!(s.advance(&wet, 5000), State::Ready);
    assert!(s.path().unwrap().iter().any(|p| p.y < -0.2));
    let mut gap = Search::crossing(&Channel(false), &rig, start, end).unwrap();
    assert_ne!(gap.advance(&Channel(false), 500), State::Ready);
    let mut animal = Paddler::new(rig.clone(), start + V::Y * rig.clearance).unwrap();
    let mut job = Journey::crossing(end);
    let mut paddled = false;
    for _ in 0..20 * 240 {
        let d = job.tick(&wet, animal.animal(), 4);
        animal.step(&wet, d);
        paddled |= animal.swimming();
        if job.status() == Progress::Arrived {
            break;
        }
    }
    assert!(paddled && !animal.swimming());
    assert_eq!(
        job.status(),
        Progress::Arrived,
        "at {:?}",
        animal.animal().body().at
    );
}
