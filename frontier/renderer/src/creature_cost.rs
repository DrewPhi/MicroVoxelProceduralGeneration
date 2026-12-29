//! Exercise the real Earth actor update with native occupancy. Use the
//! optimized renderer crate via ./eval perf --wildlife. Excludes drawing,
//! wake publication and simulation outside the wildlife actors.
use super::*;
use std::{cell::Cell as Flag, time::Instant};
thread_local! {
    pub(super) static TRAVEL:Flag<(usize,f64)>=const {Flag::new((0,0.))};
    pub(super) static REFERENCE:Flag<bool>=const {Flag::new(false)};
}

fn fixture(name: &str) -> (World, Camera, Trial) {
    let mut c = Camera::fixture();
    let lake = name == "school";
    let hunt = name == "hunt";
    let (seed, eye, aim) = if lake {
        (44, [-12976., -0.56, 45056.], [-12976., -0.97, 45059.5])
    } else if hunt {
        (
            1270969192,
            [-10531.1308, 122.8, -10001.26379],
            [-10525.1308, 121.2, -9995.26379],
        )
    } else if name == "flock" {
        (3744885251, [11150., 6.15, 19104.], [11157., 7.7, 19111.])
    } else {
        (
            3744885251,
            [11151.8271, 6.3125, 19224.0745],
            [11155.5142, 5.0125, 19228.5517],
        )
    };
    c.set_explicit_pose(Some(eye), Some(aim));
    let w = frontier_habitat::world(seed);
    let t = if name == "expedition" {
        let mut e = expedition::Expedition::default();
        e.stream(&w, c, 16. / 9.);
        Trial {
            expedition: Some(Box::new(e)),
            ..Default::default()
        }
    } else {
        let roster = match name {
            "herd" | "nature" => vec![Species::Deer; 6],
            "hunt" => vec![
                Species::Fox,
                Species::Meerkat,
                Species::Meerkat,
                Species::Meerkat,
                Species::Meerkat,
            ],
            _ => vec![],
        };
        let scene = Scene::spawn_with(
            &w,
            c,
            matches!(name, "nature" | "flock"),
            &roster,
            lake,
            true,
        )
        .expect("populated habitat");
        Trial {
            scene: Some(Box::new(scene)),
            ..Default::default()
        }
    };
    (w, c, t)
}

fn advance(world: &mut World, camera: Camera, t: &mut Trial) {
    let air = Air {
        frame: None,
        fraction: 0.,
        fallback: Vec3::ZERO,
    };
    if let Some(e) = &mut t.expedition {
        e.advance(world, camera, 1. / 60., air, None, None);
        return;
    }
    for scene in t.scenes_mut() {
        scene.advance(world, camera, 1. / 60., air, None);
        scene.consume(world);
    }
}
fn record(t: &Trial, w: &World) -> Vec<u8> {
    let mut data = vec![];
    t.write(&mut data, Some(w)).unwrap();
    data
}

#[test]
#[ignore = "optimized CPU timing via ./eval perf --wildlife"]
fn earth_wildlife_cost() {
    assert!(frontier_world::volume_fbm::earth::enabled());
    for name in ["herd", "hunt", "flock", "school", "nature", "expedition"] {
        let (mut w1, c, mut a) = fixture(name);
        let mut w2 = w1.clone();
        let actors: usize = a.scenes().map(|s| s.actors.len()).sum();
        assert!(actors > 0);
        let mut b = Trial::read(&w2, &mut record(&a, &w1).as_slice()).unwrap();
        let (mut baseline, mut candidate) = (Vec::new(), Vec::new());
        for i in 0..360 {
            // Alternate which pass gets the warmest source data. Compare
            // checkpoints outside the timed interval, including all motors.
            for first in [true, false] {
                // Invert every six frames too, so either run can be first
                // on the 24-tick sensing boundary.
                let reference = first == ((i + i / 6) % 2 == 0);
                REFERENCE.set(reference);
                let (w, t, samples) = if reference {
                    (&mut w1, &mut a, &mut baseline)
                } else {
                    (&mut w2, &mut b, &mut candidate)
                };
                let start = Instant::now();
                advance(w, c, t);
                let elapsed = start.elapsed().as_secs_f64() * 1e3;
                if i >= 30 {
                    samples.push(elapsed);
                }
            }
            if i % 12 == 11 {
                assert!(
                    record(&a, &w1) == record(&b, &w2),
                    "motion mismatch at {name} frame {i}"
                );
                assert!(
                    w1.terrain_edits().eq(w2.terrain_edits()),
                    "edit mismatch at {name} frame {i}"
                );
            }
        }
        REFERENCE.set(false);
        let stats = |s: &mut Vec<f64>| {
            s.sort_by(f64::total_cmp);
            (
                s[s.len() / 2],
                s[s.len() * 95 / 100],
                s.iter().sum::<f64>() / s.len() as f64,
            )
        };
        let (m0, p0, u0) = stats(&mut baseline);
        let (m1, p1, u1) = stats(&mut candidate);
        println!("Earth wildlife {name} ({actors} actors, 4 ticks/frame)  median/p95/mean ms  reference {m0:.3}/{p0:.3}/{u0:.3}  candidate {m1:.3}/{p1:.3}/{u1:.3}  matched 30 checkpoints");
    }
    residency_pass(1., true);
    background_pass();
}

// Measure a full round of time slices, including cold handoffs. Keep
// initial terrain placement and fixture I/O outside the timed interval.
fn background_pass() {
    use frontier_creatures::territory::nearby;
    let (mut w, c, _) = fixture("expedition");
    let mut e = expedition::Expedition::default();
    TRAVEL.set((0, 0.));
    let mut actors = 0;
    for anchor in nearby(w.seed(), c.position, 1000.) {
        if anchor.distance(c.position) < 300. {
            continue;
        }
        let Some(scene) = habitat::populate(&w, anchor) else {
            continue;
        };
        actors += scene.actors.len();
        e.live.insert(anchor.key, scene);
        assert!(e.park(anchor.key, &w));
        if e.sleeping.len() == 32 {
            break;
        }
    }
    assert_eq!(e.sleeping.len(), 32);
    let frames = e.sleeping.len() * 15;
    let air = Air {
        frame: None,
        fraction: 0.,
        fallback: Vec3::ZERO,
    };
    let mut times = Vec::with_capacity(frames);
    for _ in 0..frames {
        let start = Instant::now();
        e.advance(&mut w, c, 1. / 60., air, None, None);
        times.push(start.elapsed().as_secs_f64() * 1e3);
    }
    let (ticks, bites) = e.background_counts();
    assert_eq!(ticks, 4 * frames as u64);
    let mut bytes = vec![];
    e.write(&mut bytes, Some(&w)).unwrap();
    let start = Instant::now();
    let restored = expedition::Expedition::read(&w, &mut bytes.as_slice()).unwrap();
    let restore_ms = start.elapsed().as_secs_f64() * 1e3;
    let mut second = vec![];
    restored.write(&mut second, Some(&w)).unwrap();
    assert!(second == bytes);
    times.sort_by(f64::total_cmp);
    let (moves, metres) = TRAVEL.get();
    println!("Earth wildlife queued movement {moves} group sweeps totalling {metres:.2} m");
    println!("Earth wildlife background (32 groups, {actors} actors, {ticks} group ticks, {bites} cuts) median/p95/p99/max ms {:.3}/{:.3}/{:.3}/{:.3}, {} KiB, reload {restore_ms:.2} ms", times[frames/2],times[frames*95/100],times[frames*99/100],times[frames-1],bytes.len()/1024);
}

#[test]
fn expedition_flybys_do_not_add_or_drop_projected_body_parts() {
    if frontier_world::volume_fbm::earth::enabled() {
        // 60 and 360 m/s at 60 Hz. Exercise both sides of the 6 m
        // scheduling threshold, with reversals and camera turns.
        residency_pass(1., false);
        residency_pass(6., false);
    }
}

// Isolate residency, including placement and cold restores. Freeze
// poses across each scheduling call so that any visible change in the
// set must come from streaming, never locomotion or camera motion.
fn residency_pass(metres_per_frame: f64, timing: bool) {
    let (w, mut camera, mut trial) = fixture("expedition");
    let e = trial.expedition.as_mut().unwrap();
    let origin = camera.position + DVec3::Y * 25.;
    let mut times = Vec::new();
    let mut entered = 0;
    for i in 0..1200 {
        let direction = if i < 600 { 1. } else { -1. };
        let along = if i < 600 { i } else { 1200 - i };
        let p = origin + DVec3::X * (along as f64 * metres_per_frame);
        let side = ((i / 75) % 3) as f64 - 1.;
        camera.set_explicit_pose(
            Some(p.to_array()),
            Some((p + DVec3::new(direction, -0.35, side)).to_array()),
        );
        let before: Vec<_> = e.live.keys().copied().collect();
        // Independently project the native model pivots with the actual
        // renderer matrix, without using the streaming sphere tests.
        let projected = |e: &expedition::Expedition| {
            let view = camera.matrix(p, 16. / 9.);
            e.live
                .iter()
                .flat_map(|(key, scene)| {
                    scene
                        .models
                        .iter()
                        .enumerate()
                        .filter_map(move |(slot, b)| {
                            let q = view * (b.model_pose().0 - p).as_vec3().extend(1.);
                            (q.w > 0.
                                && q.x.abs() < q.w
                                && q.y.abs() < q.w
                                && q.z >= 0.
                                && q.z <= q.w)
                                .then_some((*key, slot))
                        })
                })
                .collect::<Vec<_>>()
        };
        let visible = (!timing).then(|| projected(e));
        let start = timing.then(Instant::now);
        e.stream(&w, camera, 16. / 9.);
        if let Some(start) = start {
            times.push(start.elapsed().as_secs_f64() * 1e3);
        }
        if let Some(visible) = visible {
            assert_eq!(
                visible,
                projected(e),
                "visible wildlife changed on frame {i}"
            );
        }
        let added = e.live.keys().filter(|k| !before.contains(k)).count();
        assert!(added <= 1, "placement burst on frame {i}");
        entered += added;
    }
    assert!(entered > 0 && !e.sleeping.is_empty());
    if !timing {
        return;
    }
    times.sort_by(f64::total_cmp);
    println!("Earth wildlife residency (1200 frames, 60 m/s, {entered} admissions, {} sleeping) p95/p99/max ms {:.3}/{:.3}/{:.3}, total {:.1} ms",
        e.sleeping.len(), times[1140],times[1188],times[1199],times.iter().sum::<f64>());
}
