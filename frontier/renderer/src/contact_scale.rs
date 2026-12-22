//! Independent broad-phase oracle and laptop capacity probes.
//! Detection is compared before any impulses are resolved.
use super::*;
use std::time::Instant;

fn piece(pivot: Cell, length: i64) -> FallingBody {
    FallingBody::new(
        DetachedVoxelBody {
            pivot,
            module: None,
            voxels: (0..length)
                .map(|x| PlantVoxel {
                    cell: Cell {
                        x: pivot.x + x,
                        ..pivot
                    },
                    material: Material::Stone,
                    color: Material::Stone.color(),
                })
                .collect(),
        },
        Vec3::ZERO,
        7,
    )
}

#[test]
fn moving_index_matches_all_native_pairs() {
    let mut seed = 6415_u32;
    let mut draw = || {
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        ((seed >> 8) as f32 / 16777216.) * 2. - 1.
    };
    let mut hits = 0;
    for scene in 0..32 {
        let mut bodies = Vec::new();
        let mut active = Vec::new();
        let mut previous = Vec::new();
        for i in 0..16 {
            let mut body = piece(
                Cell {
                    x: -100_000 + scene,
                    y: 850,
                    z: -55,
                },
                1 + i as i64 % 4,
            );
            let offset = Vec3::new(draw(), draw(), draw());
            body.center += offset.as_dvec3() * 0.25;
            body.rotation = Quat::from_rotation_y(draw() * 3.);
            let before = State::from_body(&body);
            body.center +=
                Vec3::new(draw(), draw(), draw()).as_dvec3() * if i % 3 == 0 { 1.1 } else { 0.12 };
            body.rotation = Quat::from_rotation_x(draw() * 1.2) * body.rotation;
            previous.push(before);
            active.push(Travel::new(i, before, &body));
            bodies.push(body);
        }
        let mut expected = Vec::new();
        for (i, a) in bodies.iter().enumerate() {
            for (j, b) in bodies.iter().enumerate().skip(i + 1) {
                if let Some(hit) = contact(a, previous[i], b, previous[j]) {
                    expected.push((i, j, hit.fraction.to_bits()));
                }
            }
        }
        active.sort_unstable_by(|a, b| a.min.x.total_cmp(&b.min.x));
        let mut events = Vec::new();
        detect(&bodies, &active, 0..active.len(), &mut events);
        let mut actual: Vec<_> = events
            .iter()
            .map(|e| (e.a.index, e.b.index, e.hit.fraction.to_bits()))
            .collect();
        actual.sort_unstable();
        assert_eq!(expected, actual, "scene {scene}");
        hits += actual.len();
    }
    assert!(hits > 32);
    eprintln!("moving index all-pairs oracle tested=3840 hits={hits}");
}

fn rss_kib() -> u64 {
    std::fs::read_to_string("/proc/self/status")
        .unwrap_or_default()
        .lines()
        .find_map(|r| {
            r.strip_prefix("VmRSS:")?
                .split_whitespace()
                .next()?
                .parse()
                .ok()
        })
        .unwrap_or_default()
}

#[test]
#[ignore = "CPU load ramp, measure without other tests"]
fn sleeper_capacity_and_recovery() {
    let mut saturation = None;
    for count in [0, 1, 8, 32, 100, 128, 256, 512, 1024, 2048, 4096, 8192, 10_000] {
        let mut world = World::new(7);
        let mut scene = SettledBodies::default();
        let floors: Vec<_> = (0..count)
            .map(|i| Cell {
                x: (i % 100 - 50) * 8,
                y: 1000,
                z: (i / 100 - 50) * 8,
            })
            .collect();
        world.set_batch(floors.iter().map(|&c| (c, Material::Stone)));
        let start = Instant::now();
        let mut bodies: Vec<_> = floors
            .iter()
            .map(|&floor| {
                piece(
                    Cell {
                        y: floor.y + 2,
                        ..floor
                    },
                    1,
                )
            })
            .collect();
        let build = start.elapsed().as_secs_f64() * 1000.;
        let mut cold = Vec::new();
        let mut debt = 0.;
        for _ in 0..120 {
            let frame = Instant::now();
            scene.advance(&mut bodies, &world, STEP);
            let ms = frame.elapsed().as_secs_f64() * 1000.;
            cold.push(ms);
            debt = (debt + ms - STEP as f64 * 1000.).max(0.);
            if scene.awake.is_empty() {
                break;
            }
        }
        assert!(bodies.iter().all(|b| b.resting));
        let rev = scene.motion_revision;
        let mut warm = Vec::new();
        let residual = debt;
        if residual > 0. {
            saturation.get_or_insert(count);
        }
        let mut recovery_ticks = 0;
        for i in 0..240 {
            let eye = DVec3::new(if i % 2 == 0 { 6000. } else { -25. }, 62.5, -25.);
            let frame = Instant::now();
            scene.advance_observed(&mut bodies, &world, STEP, Some(eye));
            warm.push(frame.elapsed().as_secs_f64() * 1000.);
            if debt > 0. {
                debt = (debt + warm[i] - STEP as f64 * 1000.).max(0.);
                recovery_ticks += 1;
            }
            assert_eq!(scene.motion_revision, rev);
            assert!(scene.awake.is_empty() && scene.water_motion.is_empty());
        }
        let mut exact = 0;
        for (i, b) in bodies.iter().enumerate() {
            let indices = scene.near(&bodies, b.center, 0.12);
            assert_eq!(indices, [i]);
            assert_eq!(
                scene.walking_material(&bodies, Cell::from_meters(b.center.to_array())),
                Some(Material::Stone)
            );
            exact += 1;
        }
        let mut recovery_ms = 0.;
        if let Some(&floor) = floors.first() {
            world.set(floor, Material::Air);
            let start = Instant::now();
            scene.advance(&mut bodies, &world, STEP);
            recovery_ms = start.elapsed().as_secs_f64() * 1000.;
            assert!(!bodies[0].resting);
            assert!(bodies[1..].iter().all(|b| b.resting));
            assert!(scene.buckets.values().flatten().all(|&id| id > 0));
        }
        warm.sort_by(f64::total_cmp);
        cold.sort_by(f64::total_cmp);
        eprintln!("sleep ramp bodies={count} build_ms={build:.3} settle_ticks={} cold_p95_ms={:.4} cold_max_ms={:.4} residual_ms={residual:.3} recovery_ticks={recovery_ticks} outstanding_ms={debt:.3} idle_p95_ms={:.4} one_edit_ms={recovery_ms:.4} exact_queries={exact} inline_bytes={} process_rss_kib={}",
            cold.len(), cold[cold.len()*95/100], cold.last().unwrap(), warm[warm.len()*95/100],
            std::mem::size_of::<FallingBody>(), rss_kib());
        assert_eq!(debt, 0., "settled load never recovered at {count} bodies");
    }
    eprintln!("first load carrying debt into idle {saturation:?}");
}

#[test]
#[ignore = "ten simulated minutes of stacked supports and ground removal"]
fn ten_minute_stack_drift() {
    for reverse in [false, true] {
        let mut world = World::new(7);
        let mut scene = SettledBodies::default();
        let floors: Vec<_> = (0..16)
            .map(|i| Cell {
                x: (i % 4 - 2) * 8,
                z: (i / 4 - 2) * 8,
                y: 1000,
            })
            .collect();
        for &floor in &floors {
            world.set(floor, Material::Wood);
            world.set(
                Cell {
                    y: floor.y - 10,
                    ..floor
                },
                Material::Stone,
            );
        }
        let mut bodies = Vec::new();
        // Build each course on the settled course below it.
        for layer in 0..4 {
            for &floor in &floors {
                bodies.push(piece(
                    Cell {
                        y: floor.y + layer + 2,
                        ..floor
                    },
                    1,
                ));
            }
            for _ in 0..240 {
                scene.advance(&mut bodies, &world, STEP);
            }
            assert!(bodies.iter().all(|b| b.resting), "layer {layer}");
        }
        if reverse {
            bodies.reverse();
            scene = SettledBodies::default();
        }
        scene.advance(&mut bodies, &world, STEP);
        let initial: Vec<_> = bodies.iter().map(State::from_body).collect();
        let mut times = Vec::new();
        let mut worst = (0, 0.);
        let ticks = (600. / STEP).round() as usize;
        for i in 0..ticks {
            let start = Instant::now();
            scene.advance(&mut bodies, &world, STEP);
            let us = start.elapsed().as_secs_f64() * 1e6;
            if us > worst.1 {
                worst = (i, us);
            }
            times.push(us);
            for (b, p) in bodies.iter().zip(&initial) {
                assert!(b.resting && State::from_body(b) == *p, "drift at tick {i}");
            }
        }
        times.sort_by(f64::total_cmp);
        world.set(floors[0], Material::Air);
        let mut release = [None; 4];
        for i in 0..360 {
            scene.advance(&mut bodies, &world, STEP);
            for (j, (b, p)) in bodies.iter().zip(&initial).enumerate() {
                let k = if reverse { bodies.len() - 1 - j } else { j };
                if k % 16 != 0 {
                    assert!(
                        b.resting && State::from_body(b) == *p,
                        "unrelated motion at {i} body {k}"
                    );
                } else if !b.resting {
                    release[k / 16].get_or_insert(i);
                }
            }
        }
        eprintln!("stack drift ticks={ticks} bodies=64 reverse={reverse} drift=0 p95_us={:.3} worst_tick_us={worst:?} release={release:?}",times[ticks*95/100]);
        assert!(release.iter().all(Option::is_some));
        if crate::physics::enabled() {
            assert_eq!(release, [Some(0); 4]);
        }
        assert!(bodies.iter().all(|b| b.resting));
        let mut support_top = (floors[0].y as f64 - 9.) * voxel_size();
        for layer in 0..4 {
            let k = layer * 16;
            let i = if reverse { bodies.len() - 1 - k } else { k };
            let b = &bodies[i];
            let drop = initial[i].center.y - b.center.y;
            let gap = b.center.y - 0.5 * voxel_size() - support_top;
            eprintln!(
                "course={layer} gap_mm={:.4} drop_mm={:.4}",
                gap * 1000.,
                drop * 1000.
            );
            // The contact solver offsets each landing by a 1 mm skin.
            assert!((-1e-6..=0.00101).contains(&gap));
            assert!((drop - 10. * voxel_size()).abs() < 0.003);
            support_top = b.center.y + 0.5 * voxel_size();
        }
    }
}
