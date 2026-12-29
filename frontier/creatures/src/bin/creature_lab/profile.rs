//! CPU simulation costs only, exercised through ./eval perf --creatures.
//! Include all worker startup and synchronization in the frame budget.
use super::*;
use frontier_creatures::{
    balance::FloatingDeck,
    climb::Hang,
    conure::{self, Bird, Flight, Mode},
    flock::{Flock, School},
    population, swim, Flow,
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

// Open air and a two-metre-deep pond. Include sensing, steering, motor
// physics and terrain contacts. Earth's actor contacts, wave feedback and
// terrain generation are outside these lab timings.
fn flight_and_swimming() {
    let alarm = |i: usize, at| (28..48).contains(&i).then_some(at);
    for n in [8, 32] {
        let mut group = Flock::new(SEED.into(), n, V::Y * 4., 0.);
        let mut alerts = 0;
        measure(&format!("{n} conures, flock flight"), |i| {
            for _ in 0..TICKS {
                group.step(&Plane(false), alarm(i, V::new(4., 4., 0.)), Flow::default());
            }
            alerts = alerts.max(group.fleeing());
            group.birds.iter().map(|b| b.body().at).sum()
        });
        assert!(
            alerts > 0
                && group
                    .birds
                    .iter()
                    .all(|b| !b.grounded() && b.body().at.y > 1.)
        );
    }
    let mut school = School::new(SEED.into(), 7, V::Y, 0.);
    let mut alerts = 0;
    measure("7 koi, schooling", |i| {
        for _ in 0..TICKS {
            school.step(&Plane(true), alarm(i, V::new(1., 1., 0.)), Flow::default());
        }
        alerts = alerts.max(school.fleeing());
        school.fish.iter().map(|f| f.center()).sum()
    });
    assert!(alerts > 0 && school.fish.iter().all(|f| f.wet() > 0.9));

    // Isolate the controller on one fixed configuration. The p95 includes
    // a full perception sweep, while most frames only update the motors.
    let mut group = Flock::new(SEED.into(), 32, V::Y * 4., 0.);
    measure("32 conures, steering only", |i| {
        for _ in 0..TICKS {
            black_box(group.steer(&Plane(false), alarm(i, V::new(4., 4., 0.))));
        }
        group.drive(0).velocity
    });
}

// Probe counts are separate from timing. The plane is deliberately cheap,
// so only count source lookups here. Earth has its own lower-level caches.
fn material_demand() {
    use frontier_creatures::{checkpoint::Motion, flock::LocalTerrain};
    struct Counter(Plane, std::cell::Cell<usize>);
    impl Terrain for Counter {
        fn grid(&self) -> VoxelGrid {
            self.0.grid()
        }
        fn material(&self, c: Cell) -> Material {
            self.1.set(self.1.get() + 1);
            self.0.material(c)
        }
    }
    const STEPS: usize = 48;
    let run = |cached: bool| {
        let sky = Counter(Plane(false), Default::default());
        let tank = Counter(Plane(true), Default::default());
        let mut flock = Flock::new(SEED.into(), 8, V::Y * 4., 0.);
        let mut school = School::new(SEED.into(), 7, V::Y, 0.);
        let mut totals = [0; 4];
        for _ in 0..STEPS {
            flock.steer(&sky, None);
            school.steer(&tank, None);
            totals[0] += sky.1.replace(0);
            totals[1] += tank.1.replace(0);
            for i in 0..flock.birds.len() {
                let drive = flock.drive(i);
                let command = Flight {
                    velocity: drive.velocity,
                    heading: drive.heading,
                    mode: Mode::Flap,
                    wind: V::ZERO,
                };
                let bird = &mut flock.birds[i];
                if cached {
                    let local = LocalTerrain::new(&sky, bird.body().at);
                    bird.step(&local, command);
                } else {
                    bird.step(&sky, command);
                }
            }
            for i in 0..school.fish.len() {
                let d = school.drive(i);
                let fish = &mut school.fish[i];
                if cached {
                    let local = LocalTerrain::new(&tank, fish.center());
                    fish.step(&local, d);
                } else {
                    fish.step(&tank, d);
                }
            }
            totals[2] += sky.1.replace(0);
            totals[3] += tank.1.replace(0);
        }
        let mut state = Vec::new();
        flock.write_motion(&mut state);
        school.write_motion(&mut state);
        (state, totals)
    };
    let (direct, before) = run(false);
    let (via_cache, after) = run(true);
    assert_eq!(direct, via_cache, "local probes changed creature motion");
    for (i, (label, count)) in [("conure", 8), ("koi", 7)].into_iter().enumerate() {
        let rate = |n: usize| n as f64 / (STEPS * count) as f64;
        println!(
            "Mean source material queries per {label} per tick, {:.1} sensing, {:.1} physics, {:.1} physics with local cache.",
            rate(before[i]), rate(before[i + 2]), rate(after[i + 2])
        );
    }
}

fn pasture() {
    use frontier_creatures::population::ecology::{Event, Role};
    // A shallow layer of native forage on turf. Apply real bites before
    // the next tick and remove successful quarry from the population.
    #[derive(Default)]
    struct Field(std::collections::BTreeSet<Cell>);
    impl Terrain for Field {
        fn grid(&self) -> VoxelGrid {
            VoxelGrid::DEFAULT
        }
        fn material(&self, c: Cell) -> Material {
            match c.y {
                ..=-1 => Material::Grass,
                0 if !self.0.contains(&c) => Material::Leaf,
                _ => Material::Air,
            }
        }
        fn may_block(&self, lo: V, _: V) -> bool {
            lo.y <= 0.
        }
    }
    let mut field = Field::default();
    let mut pack = population::Population::new(SEED.into());
    let mut add = |id, role, x, z| {
        let seed = frontier_creatures::individual_seed(SEED.into(), id);
        let rig = match role {
            Role::Grazer => deer(seed),
            Role::Hunter => fox(seed),
            Role::Prey => meerkat::rig(seed),
        };
        let at = V::new(x, rig.clearance, z);
        pack.insert(id, Animal::new(rig, at).unwrap()).unwrap();
        pack.set_ecology(id, role, at).unwrap();
    };
    add(0, Role::Grazer, -3., 0.);
    add(1, Role::Grazer, -2., 1.4);
    add(2, Role::Grazer, -2., -1.4);
    add(3, Role::Hunter, 2., 0.);
    add(4, Role::Prey, 5.2, 0.3);
    add(5, Role::Prey, 5.5, -0.5);
    let mut advance = |i| {
        for _ in 0..TICKS {
            let threat = (63..75).contains(&i).then_some(V::new(-4., 0.45, 0.));
            pack.step(&field, threat);
            while let Some(event) = pack.pop_event() {
                match event {
                    Event::Bite { cell, .. } => {
                        field.0.insert(cell);
                    }
                    Event::Capture { prey, .. } => {
                        pack.remove(prey);
                    }
                }
            }
        }
        pack.animals().map(|(_, a)| a.body().at).sum()
    };
    // Wait for the first staggered forage scans so the active window
    // includes lowered heads, actual bites, then the disturbance.
    for _ in 0..60 {
        advance(0);
    }
    measure("Pasture, 3 deer 1 fox 2 prey", advance);
    println!(
        "Pasture events including warmup, {} unique bites and {} captures.",
        field.0.len(),
        6 - pack.animals().len()
    );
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
            individual_seed,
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
    flight_and_swimming();
    material_demand();
    pasture();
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
