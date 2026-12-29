//! CPU simulation costs only, exercised through ./eval perf --creatures.
//! Include all worker startup and synchronization in the frame budget.
use super::*;
use frontier_creatures::{
    balance::FloatingDeck,
    climb::Hang,
    conure::{self, Bird, Flight, Mode},
    population, swim,
};
use frontier_world::VoxelGrid;
use std::{hint::black_box, time::Instant};
const TICKS: usize = 4;
const N: usize = 80;
const SEED: u32 = 68;
struct Plane(bool);
impl Terrain for Plane {
    fn grid(&self) -> VoxelGrid {
        VoxelGrid::DEFAULT
    }
    fn may_block(&self, lo: V, _hi: V) -> bool {
        lo.y <= 0.
    }
    fn material(&self, c: Cell) -> Material {
        if c.y < 0 {
            Material::Sand
        } else if self.0 && c.y < 32 {
            Material::Water
        } else {
            Material::Air
        }
    }
}
fn measure(label: &str, mut frame: impl FnMut(usize) -> V) -> V {
    let mut times = [0f64; N];
    let mut checksum = V::ZERO;
    for i in 0..N + 12 {
        let t = Instant::now();
        let state = black_box(frame(i));
        let ms = t.elapsed().as_secs_f64() * 1e3;
        assert!(state.is_finite(), "{label} diverged");
        checksum += state;
        if i >= 12 {
            times[i - 12] = ms
        }
    }
    times.sort_by(f64::total_cmp);
    println!(
        "{label:<31} {:7.3} {:8.3} {:8.3} ms",
        times[N / 2],
        times[N * 95 / 100 - 1],
        times[N - 1]
    );
    checksum
}
pub(super) fn run() {
    println!("Seed {SEED}, {N} CPU samples of {TICKS} x {TICK:.6} s per frame. No drawing or terrain streaming.");
    println!("{:<31}     p50      p95    worst", "Scenario");
    // One caller can update several different body plans without knowing
    // the concrete motor types. Include pose extraction and water feedback.
    // Each actor has a separate lane. Population contact costs appear below.
    {
        use frontier_creatures::{
            blueprint::{Blueprint, BEETLE, KINGFISHER, TROUT},
            individual_seed, Flow,
        };
        let mut group = Vec::new();
        for (text, y, speed, water) in [
            (BEETLE, 3.6 / 16., 0.4, false),
            (KINGFISHER, 2., 4.5, false),
            (TROUT, 1., 0.65, true),
        ] {
            let model = Blueprint::parse(text).unwrap();
            for _ in 0..8 {
                let id = group.len() as u64 + 1;
                let key = individual_seed(SEED.into(), id);
                let actor = model
                    .spawn(key, 0.0625, V::new(0., y, id as f64 * 3.))
                    .unwrap();
                group.push((
                    actor,
                    Plane(water),
                    Drive {
                        velocity: V::X * speed,
                        ..Drive::default()
                    },
                    Vec::new(),
                ));
            }
        }
        measure("24 JSON rigs, separate lanes", |_| {
            let mut sum = V::ZERO;
            for (actor, ground, drive, poses) in &mut group {
                for _ in 0..TICKS {
                    actor.step_with_reactions(ground, *drive, Flow::default(), |r| {
                        sum += r.impulse()
                    });
                }
                actor.poses_into(poses);
                sum += black_box(&poses)[0].at;
            }
            sum
        });
    }
    // A 10 m wall forces the route to turn. Charge four heap pops per
    // tick, including the discarded obsolete entries. A warmup follows
    // the same schedule. Restart only if a search reaches a terminal state.
    {
        use frontier_creatures::route::{Search, State};
        struct Wall;
        impl Terrain for Wall {
            fn grid(&self) -> VoxelGrid {
                VoxelGrid::DEFAULT
            }
            fn material(&self, c: Cell) -> Material {
                if c.y < 0 || c.x == 30 && (-80..80).contains(&c.z) {
                    Material::Stone
                } else {
                    Material::Air
                }
            }
        }
        let r = fox(SEED);
        let begin = || Search::crossing(&Wall, &r, V::ZERO, V::X * 5.).unwrap();
        let mut search = begin();
        measure("Fox, route planning only", |_| {
            for _ in 0..TICKS {
                if search.advance(&Wall, 4) != State::Searching {
                    search = begin();
                }
            }
            V::splat(search.expanded() as f64)
        });
    }
    let mut bird = Bird::new(SEED, V::Y * conure::rig(SEED).clearance);
    measure("Sun conure, ascent", |_| {
        for _ in 0..TICKS {
            bird.step(
                &Plane(false),
                Flight {
                    velocity: V::new(6., 1.25, 0.),
                    mode: Mode::Flap,
                    ..Flight::default()
                },
            );
        }
        bird.body().at
    });
    let mut fish = swim::Swimmer::new(swim::rig(SEED), V::Y).unwrap();
    measure("Koi, tail propulsion", |_| {
        for _ in 0..TICKS {
            fish.step(
                &Plane(true),
                Drive {
                    velocity: V::X * 0.95,
                    gaze: V::X,
                    heading: 0.,
                    enabled: true,
                },
            );
        }
        fish.body().at
    });
    let mut h = Hang::new(SEED);
    measure("Humanoid, 15 rigid bodies", |i| {
        for _ in 0..TICKS {
            h.step(((i as f64 - 10.) / 50.).clamp(0., 1.));
        }
        h.scene.center(h.actor)
    });
    let mut deck = FloatingDeck::new(SEED);
    measure("Humanoid on a floating deck", |i| {
        let current = V::X * if i < 60 { 0.92 } else { -0.41 };
        for _ in 0..TICKS {
            deck.step(current);
        }
        deck.scene.center(deck.actor) + deck.scene.center(deck.deck)
    });
    assert!(deck.scene.center(deck.actor).y > deck.scene.center(deck.deck).y + 0.60);
    let workers = std::thread::available_parallelism()
        .map_or(1, usize::from)
        .min(4);
    let mut initial = population::herd(SEED, 128);
    let mut alone: Vec<_> = (0..128).map(|i| initial.remove(i).unwrap()).collect();
    measure("128 foxes, walk only, serial", |_| {
        for _ in 0..TICKS {
            for a in &mut alone {
                a.step(
                    &Plane(false),
                    Drive {
                        velocity: V::X * 0.63,
                        ..Default::default()
                    },
                );
            }
        }
        alone.iter().map(|a| a.body().at).sum()
    });
    for n in [1, 8, 32, 64, 128] {
        let run = |w: usize| {
            let mut herd = population::herd(SEED, n);
            herd.set_workers(w);
            let species = if n == 1 { "fox" } else { "foxes" };
            measure(&format!("{n} {species}, {w} worker(s)"), |i| {
                herd.advance(
                    &Plane(false),
                    (20..55).contains(&i).then_some(V::new(2., 0.5, 1.)),
                    TICKS,
                );
                herd.animals().map(|(_, a)| a.body().at).sum()
            })
        };
        let serial = run(1);
        if n >= 32 && workers > 1 {
            assert_eq!(
                serial,
                run(workers),
                "worker count changed position checksum"
            );
        }
    }
    // Counter-flow on a narrow strip exercises actual contact costs, in
    // contrast to the scattered roaming run above. Manually commanded.
    let mut crowd = population::Population::new(SEED as u64);
    for id in 0..64u64 {
        let rig = fox(frontier_creatures::individual_seed(SEED as u64, id));
        let side = if id % 2 == 0 { 1. } else { -1. };
        let p = V::new(-0.62 * side, rig.clearance, (id / 2) as f64 * 0.42);
        let heading = if side > 0. { 0. } else { std::f64::consts::PI };
        crowd.insert(id, Animal::new(rig, p).unwrap()).unwrap();
        crowd
            .set_drive(
                id,
                Some(Drive {
                    velocity: V::X * side * 0.85,
                    heading,
                    gaze: V::X * side,
                    enabled: true,
                }),
            )
            .unwrap();
    }
    let mut pairs = 0;
    let mut peak = 0;
    measure("64 foxes, counterflow, serial", |_| {
        for _ in 0..TICKS {
            crowd.step(&Plane(false), None);
            peak = peak.max(crowd.contacts());
            pairs += crowd.contacts();
        }
        crowd.animals().map(|(_, a)| a.body().at).sum()
    });
    println!("Counterflow pairs in contact, {peak} peak and {pairs} summed over all ticks including warmup");
    assert!(pairs > 0, "counterflow did not exercise any collisions");
    population::profile_serial(SEED, &Plane(false), TICKS, N);
}
