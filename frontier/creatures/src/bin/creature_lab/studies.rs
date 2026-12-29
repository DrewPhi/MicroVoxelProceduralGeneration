use super::*;
use frontier_creatures::{articulation::Scene, climb, conure, dig, population, swim, Sample};
type Block = [i64; 5];
#[path = "crossing.rs"]
mod crossing;
#[path = "ecosystem.rs"]
mod ecosystem;
#[path = "route.rs"]
mod route;

fn sequence(
    rig: &Rig,
    title: &str,
    (angle, tilt, span): (f64, f64, f64),
    track: [f64; 3],
    samples: Vec<Sample>,
    blocks: Vec<Block>,
) -> Value {
    let count = rig.parts().count();
    let n = samples.first().map_or(1, |s| s.poses.len() / count);
    let members = vec![rig; n];
    group_sequence(
        &members,
        title,
        (angle, tilt, span),
        Some(track),
        samples,
        blocks,
    )
}
// A fixed tracking offset keeps the same lens throughout a motion test.
// Free-ranging groups can instead be framed from their projected bounds.
fn group_sequence(
    rigs: &[&Rig],
    title: &str,
    (angle, tilt, span): (f64, f64, f64),
    offset: Option<[f64; 3]>,
    samples: Vec<Sample>,
    blocks: Vec<Block>,
) -> Value {
    let rig = rigs[0];
    let mut low = f64::INFINITY;
    let mut high = f64::NEG_INFINITY;
    let mut end = V::ZERO;
    let mut peak = 0f64;
    let mut span = span;
    let track = offset.unwrap_or_default();
    let mut bounds = Vec::new();
    let right = V::new(angle.cos(), 0., -angle.sin());
    let up = V::new(
        -angle.sin() * tilt.sin(),
        tilt.cos(),
        -angle.cos() * tilt.sin(),
    );
    let mut centers = Vec::new();
    let mut roots = vec![];
    let mut parts = vec![];
    for r in rigs {
        roots.push(parts.len());
        parts.extend(r.parts());
    }
    let group = roots.len() > 1;
    let frames = samples
        .into_iter()
        .map(|s| {
            assert_eq!(s.poses.len(), parts.len());
            end = s.poses[0].at;
            low = low.min(end.y);
            high = high.max(end.y);
            peak = peak.max(s.speed);
            let mut center = end / rig.pitch + V::from_array(track);
            if group {
                center = roots.iter().map(|&i| s.poses[i].at).sum::<V>()
                    / (roots.len() as f64 * rig.pitch)
                    + V::from_array(track);
                centers.push(center.to_array().map(compact));
            }
            let mut lo = V::splat(f64::INFINITY);
            let mut hi = -lo;
            for (part, pose) in parts.iter().zip(&s.poses) {
                for v in &part.cells {
                    let d = pose.point(v.center) / rig.pitch - center;
                    let p = V::new(d.dot(right), d.dot(up), 0.);
                    lo = lo.min(p);
                    hi = hi.max(p);
                }
            }
            if offset.is_none() {
                let middle = center + (lo.x + hi.x) * 0.5 * right + (lo.y + hi.y) * 0.5 * up;
                bounds.push((middle, (hi - lo) * 0.5 + V::splat(0.87)));
            } else {
                let half = hi.max(-lo) + V::splat(0.87);
                span = span.max(half.x / 0.44).max(half.y / 0.247);
            }
            assert!(
                s.speed.is_finite()
                    && s.poses
                        .iter()
                        .all(|p| p.at.is_finite() && p.orientation.is_normalized())
            );
            let poses = s
                .poses
                .iter()
                .map(|p| serialize_pose(p, rig.pitch))
                .collect::<Vec<_>>();
            json!([poses, s.loads, compact(s.speed), s.cue])
        })
        .collect::<Vec<_>>();
    println!("{title}   height {low:.3} to {high:.3} m, end {end:.3} m, speed up to {peak:.2} m/s");
    let mut clip = json!({"title":title,"frames":frames,"angle":angle,"tilt":tilt,"span":span,"track":track,"blocks":blocks,"centers":centers,"dt":8.*TICK,"x0":0,"ground":[]});
    if offset.is_none() {
        ecosystem::frame_group(&mut clip, rigs, &bounds, span, right, up);
    }
    clip
}
pub(super) fn capture(name: &str, seed: u32, rig: &Rig) -> Option<Vec<Value>> {
    match name {
        "ecosystem" => Some(ecosystem::capture(seed)),
        "beetle" => Some(vec![route::capture(rig, false), route::capture(rig, true)]),
        "crossing" => Some(vec![crossing::capture(rig)]),
        "shore" => {
            let study = |title, frames, floor: fn(i64) -> i64| {
                let mut c = sequence(rig, title, (0.38, 0.37, 43.), [0., 0., 0.], frames, vec![]);
                c["water"] = json!(16);
                c["ground"] = json!((-128..192).map(|x| [floor(x), 0]).collect::<Vec<_>>());
                c["x0"] = json!(-128);
                c
            };
            Some(vec![
                study("Into the water", swim::shore_demo(seed), swim::shore_height),
                study("Across the inlet", swim::ford_demo(seed), swim::ford_height),
            ])
        }
        "pack" => Some(
            [
                "Forage together",
                "Scatter from danger",
                "Route around a wall",
            ]
            .into_iter()
            .enumerate()
            .map(|(i, title)| {
                let group = population::demo_rigs(seed);
                let mut c = group_sequence(
                    &group.iter().collect::<Vec<_>>(),
                    title,
                    [(0.5, 0.6, 106.), (0.35, 1.0, 135.), (0.32, 1.1, 108.)][i],
                    Some([if i == 2 { 0. } else { -2. }, 0., 0.]),
                    population::demo(seed, i),
                    if i == 2 {
                        population::wall_blocks()
                    } else {
                        vec![]
                    },
                );
                c["aerial"] = json!(true);
                c
            })
            .collect(),
        ),
        "climber" => Some(vec![
            pull_up(seed, rig),
            brace(seed, rig),
            traverse(seed, rig),
            weighed(seed, rig),
            drift(seed, rig),
            fall_and_walk(rig),
        ]),
        "injury" => Some(vec![injury(rig, false), injury(rig, true)]),
        "collision" => Some(vec![impact(rig)]),
        "koi" => Some(
            ["Tail propulsion", "Dive and rise", "Across the current"]
                .into_iter()
                .enumerate()
                .map(|(i, title)| {
                    let camera = [(0.35, 0.42, 30.), (0.20, 0.06, 38.), (0.55, 1.00, 35.)][i];
                    let mut c = sequence(
                        rig,
                        title,
                        camera,
                        [-2., 0., 0.],
                        swim::demo_rig(rig, i),
                        vec![],
                    );
                    c["water"] = json!(32);
                    c
                })
                .collect(),
        ),
        "conure" => Some(
            [
                "Launch and land",
                "Bank and glide",
                "Perch and release",
                "Wing injury",
            ]
            .into_iter()
            .enumerate()
            .map(|(i, title)| {
                let mut blocks = vec![];
                if i == 2 {
                    for x in -1..=1 {
                        for z in -16..=16 {
                            let base = if (-12..=-10).contains(&z) { 0 } else { 8 };
                            for y in base..=8 {
                                blocks.push([x, y, z, 0x936449, 60]);
                            }
                        }
                    }
                }
                let mut flight = sequence(
                    rig,
                    title,
                    [
                        (0.39, 0.41, 40.),
                        (0.65, 0.94, 51.),
                        (0.56, 0.31, 40.),
                        (0.42, 0.52, 44.),
                    ][i],
                    [-1., 1.5, 0.],
                    conure::demo_rig(rig, i),
                    blocks,
                );
                flight["aerial"] = json!(true);
                flight
            })
            .collect(),
        ),
        "burrow" => {
            let mut b = dig::Burrow::new(seed);
            let mut samples = vec![];
            let mut end = std::collections::BTreeMap::new();
            let mut removed = Vec::new();
            let mut done = 0;
            for frame in 0..360 {
                let start = b.removed.len();
                for _ in 0..8 {
                    b.step();
                }
                for c in &b.removed[start..] {
                    end.insert((c.x, c.y, c.z), frame);
                }
                let a = &b.animal;
                removed.push(b.removed.len());
                samples.push(Sample {
                    poses: a.poses(),
                    loads: a.feet().iter().map(|f| f.load).collect(),
                    speed: a.velocity().length(),
                    cue: b.cue(),
                });
                if b.finished() {
                    done += 1;
                    if done > 18 {
                        break;
                    }
                }
            }
            println!(
                "Burrow {} cells removed, finished {}",
                b.removed.len(),
                b.finished()
            );
            let blocks = b
                .bank
                .iter()
                .filter(|(c, _)| c.z < 0)
                .map(|(c, m)| {
                    // Deep interior faces become visible through a real cut.
                    let color = if c.z < -1 && end.contains_key(&(c.x, c.y, c.z + 1)) {
                        0x503733
                    } else {
                        match m {
                            Material::Grass => 0x899953,
                            Material::Sand => 0xd49b63,
                            _ => 0xa66e4a,
                        }
                    };
                    [
                        c.x,
                        c.y,
                        c.z,
                        color,
                        *end.get(&(c.x, c.y, c.z)).unwrap_or(&999),
                    ]
                })
                .collect();
            let mut clip = sequence(
                rig,
                "Tunnel cutaway",
                (0.125, 0.12, 40.),
                [1., 3., 0.],
                samples,
                blocks,
            );
            clip["removed"] = json!(removed);
            Some(vec![clip, bent_tunnel(seed, rig)])
        }
        _ => None,
    }
}

fn bent_tunnel(seed: u32, rig: &Rig) -> Value {
    let mut b = dig::BentBurrow::new(seed);
    let mut samples = vec![];
    let mut removed = vec![];
    let mut ends = std::collections::BTreeMap::new();
    let mut done = 0;
    for frame in 0..900 {
        for _ in 0..8 {
            if let Some((cell, _)) = b.path.step(&mut b.world, &mut b.animal) {
                ends.insert(cell, frame);
            }
        }
        let a = &b.animal;
        removed.push(ends.len());
        samples.push(Sample {
            poses: a.poses(),
            loads: a.feet().iter().map(|f| f.load).collect(),
            speed: a.velocity().length(),
            cue: match b.path.cue() {
                "Advance" if b.path.waypoint() == 2 => "Diagonal exit",
                "Turn" => "Turning",
                "Brace" | "Dig" | "Reach" | "Occluded" => "Excavating",
                cue => cue,
            },
        });
        if b.path.finished() {
            done += 1;
            if done >= 15 {
                break;
            }
        }
    }
    println!(
        "Bent tunnel {} cells removed, finished {}",
        ends.len(),
        b.path.finished()
    );
    // Section at headroom. The full bank and its roof remain collidable.
    let height = b.path.opening_cells()[1];
    let blocks = b
        .bank
        .iter()
        .filter(|(c, _)| c.y < height)
        .map(|(c, m)| {
            let top = c.y == height - 1;
            let color = match m {
                Material::Stone => {
                    if top {
                        0x897a81
                    } else {
                        0x675365
                    }
                }
                Material::Soil => {
                    if top {
                        0xb86b43
                    } else {
                        0x884930
                    }
                }
                Material::Snow => 0xe0e5f2,
                _ => {
                    if top {
                        0xe49445
                    } else {
                        0xac5829
                    }
                }
            };
            [c.x, c.y, c.z, color, *ends.get(c).unwrap_or(&9999)]
        })
        .collect();
    let mut clip = sequence(
        rig,
        "Around a bend",
        (-0.90, 1.26, 56.),
        [0., 0., 0.],
        samples,
        blocks,
    );
    clip["removed"] = json!(removed);
    clip["aerial"] = json!(true);
    clip
}

fn fall_and_walk(rig: &Rig) -> Value {
    use frontier_creatures::articulation::GetUp;
    let mut a = Animal::new(rig.clone(), V::Y * rig.clearance).unwrap();
    let ground = climb::Rack { intact: false };
    let mut scene = Scene::default();
    let mut get_up = GetUp::default();
    let mut actor = None;
    let mut samples = vec![];
    let mut centers = vec![];
    let mut walking = 0;
    for frame in 0..260 {
        if frame == 18 {
            actor = Some(scene.insert_animal(&a).unwrap());
        }
        for _ in 0..8 {
            if let Some(h) = actor {
                if get_up.step(&mut scene, h, &mut a, &ground, Drive::default()) {
                    actor = None;
                }
            } else {
                let speed = if frame < 18 {
                    0.8
                } else if a.recovering() {
                    0.
                } else {
                    walking += 1;
                    0.80 * (1. - (-7. * TICK * walking as f64).exp())
                };
                a.step(
                    &ground,
                    Drive {
                        velocity: V::X * speed,
                        ..Drive::default()
                    },
                );
            }
        }
        let sample = if let Some(h) = actor {
            Sample {
                poses: scene.poses(h),
                loads: (0..rig.limbs.len())
                    .map(|i| scene.load(h.part(3 * i + 3)).y.max(0.))
                    .collect(),
                speed: scene.center_velocity(h).length(),
                cue: if get_up.gathering() {
                    "Gathering"
                } else {
                    "Passive joints"
                },
            }
        } else {
            Sample {
                poses: a.poses(),
                loads: a.feet().iter().map(|f| f.load).collect(),
                speed: a.velocity().length(),
                cue: if a.recovering() {
                    "Righting"
                } else {
                    "Walking"
                },
            }
        };
        let p = sample.poses[0].at / rig.pitch;
        centers.push([compact(p.x), 0.90 * rig.clearance / rig.pitch, compact(p.z)]);
        samples.push(sample);
        if walking >= 360 {
            break;
        }
    }
    println!("Walking ticks after physical fall {walking}");
    let mut clip = sequence(
        rig,
        "Fall and get up",
        (0.48, 0.19, 75.),
        [0., 0., 0.],
        samples,
        vec![],
    );
    clip["centers"] = json!(centers);
    clip
}

fn pull_up(seed: u32, rig: &Rig) -> Value {
    let mut h = climb::Hang::new(seed);
    let mut peak = 0f64;
    let mut low = 0f64;
    let mut gap = 0f64;
    let mut samples = Vec::new();
    for frame in 0..150 {
        h.rack.intact = frame < 100;
        let pull = ((frame as f64 - 26.) / 24.).clamp(0., 1.);
        for _ in 0..8 {
            h.step(if h.rack.intact { pull } else { 0. });
            gap = gap.max(h.scene.stats.max_joint_error);
        }
        let y = h.scene.center(h.actor).y;
        if frame == 25 {
            low = y
        }
        if (26..100).contains(&frame) {
            peak = peak.max(y)
        }
        samples.push(Sample {
            poses: h.scene.poses(h.actor),
            loads: h.loads().to_vec(),
            speed: h.scene.center_velocity(h.actor).length(),
            cue: match frame {
                0..=25 => "Hanging",
                26..=99 => "Pulling up",
                _ => "Bar removed",
            },
        });
    }
    println!("Lift {:.3} m, largest joint gap {:.4} m", peak - low, gap);
    let bar = (-10..=10)
        .map(|z| [0, climb::BAR, z, 0x6c4f41, 100])
        .collect();
    let mut clip = sequence(
        rig,
        "Pull-up and release",
        (0.67, 0.19, 84.),
        [0., 2., 0.],
        samples,
        bar,
    );
    clip["hands"] = json!([11, 14]);
    clip["fixed"] = json!([0., 21., 0.]);
    clip
}
fn impact(rig: &Rig) -> Value {
    let mut scene = Scene::default();
    let mut left = Animal::new(rig.clone(), V::Y * rig.clearance)
        .unwrap()
        .poses();
    let mut right = left.clone();
    for p in &mut left {
        p.at += V::new(-0.86, 0.35, 0.07)
    }
    for p in &mut right {
        let q = Q::from_rotation_y(std::f64::consts::PI);
        p.at = q * p.at + V::new(0.86, 0.35, -0.07);
        p.orientation = q * p.orientation;
    }
    let a = scene.insert(rig, &left).unwrap();
    let b = scene.insert(rig, &right).unwrap();
    scene.boost(a, V::X * 3.);
    scene.boost(b, -V::X * 3.);
    let mut met = false;
    let mut samples = vec![];
    let mut contacts = 0;
    let mut internal = 0;
    let mut gap = 0f64;
    for frame in 0..130 {
        if frame < 18 {
            scene.follow(a, &left, 60.);
            scene.follow(b, &right, 60.);
        } else {
            scene.follow(a, &left, 0.);
            scene.follow(b, &right, 0.);
        }
        // Slow motion for impact. The simulation always runs at 240 Hz.
        for _ in 0..if frame < 65 { 2 } else { 8 } {
            scene.step(&climb::Rack { intact: false });
            contacts += scene.stats.between;
            internal += scene.stats.self_contacts;
            met |= scene.stats.between > 0;
            gap = gap.max(scene.stats.max_joint_error);
        }
        let mut poses = scene.poses(a);
        poses.extend(scene.poses(b));
        samples.push(Sample {
            poses,
            loads: vec![],
            speed: scene.center_velocity(a).length(),
            cue: if frame >= 65 {
                "Free fall"
            } else if met {
                "Contact   /   ¼ speed"
            } else {
                "Approach   /   ¼ speed"
            },
        });
    }
    println!("Impact {contacts} cross contacts, {internal} self contacts, largest gap {gap:.4} m");
    assert!(met);
    let mut c = sequence(
        rig,
        "Two moving bodies",
        (0.34, 0.37, 83.),
        [0., 1., 0.],
        samples,
        vec![],
    );
    c["aerial"] = json!(true);
    c
}

fn brace(seed: u32, rig: &Rig) -> Value {
    let mut b = climb::Brace::new(seed);
    let ground = climb::Rack { intact: false };
    let mut samples = vec![];
    let mut extension = 0_f64;
    let mut raising = true;
    let mut load = 0.;
    let weight = b.scene.mass(b.actor) * frontier_physics::GRAVITY as f64;
    for frame in 0..140 {
        for _ in 0..8 {
            if frame > 15 {
                extension =
                    (extension + if raising { 1.2 * TICK } else { -1.1 * TICK }).clamp(0., 1.);
                if extension >= 1. {
                    raising = false
                }
                if extension <= 0. {
                    raising = true
                }
            }
            b.step(&ground, extension);
            load += b.hands_load().iter().sum::<f64>() / weight;
        }
        samples.push(Sample {
            poses: b.scene.poses(b.actor),
            loads: b.hands_load().to_vec(),
            speed: b.scene.center_velocity(b.actor).length(),
            cue: if frame <= 15 {
                "Bracing"
            } else if raising {
                "Extending arms"
            } else {
                "Lowering"
            },
        });
    }
    println!(
        "Bracing hands supported {:.0}% of body weight on average",
        load * 100. / (140. * 8.)
    );
    let mut c = sequence(
        rig,
        "Hands on ground",
        (0.47, 0.29, 50.),
        [1., 1.5, 0.],
        samples,
        vec![],
    );
    c["hands"] = json!(b.hands);
    c
}

fn traverse(seed: u32, rig: &Rig) -> Value {
    let mut a = climb::Traverse::new(seed);
    let mut samples = vec![];
    let mut blocks = vec![];
    for x in -3..=26 {
        for z in -5..=4 {
            if (-2..=1).contains(&z) {
                continue;
            }
            blocks.push([x, climb::BAR, z, 0x684c46, 999]);
        }
    }
    for _ in 0..180 {
        for _ in 0..8 {
            a.step();
        }
        let h = &a.body;
        samples.push(Sample {
            poses: h.scene.poses(h.actor),
            loads: h.loads().to_vec(),
            speed: h.scene.center_velocity(h.actor).length(),
            cue: match h.loads().map(|x| x > 0.) {
                [false, false] => "Released",
                [true, true] => "Both hands",
                [false, true] => "Right reaching",
                [true, false] => "Left reaching",
            },
        });
    }
    println!("Rail catches {}", a.catches);
    let mut c = sequence(
        rig,
        "Hand over hand",
        (0.89, 0.12, 84.),
        [1., 1., 0.],
        samples,
        blocks,
    );
    c["hands"] = json!([11, 14]);
    c
}

fn injury(rig: &Rig, detach: bool) -> Value {
    let mut animal = Animal::new(rig.clone(), V::Y * rig.clearance).unwrap();
    let mut loose = Scene::default();
    let mut bridge = frontier_creatures::articulation::bridge::ContactBridge::default();
    let mut touches = 0;
    let mut limb = None;
    let mut samples = vec![];
    let ground = climb::Rack { intact: false };
    for frame in 0..111 {
        if frame == 21 {
            if detach {
                limb = Some(loose.detach_leg(&mut animal, 0).unwrap());
            } else {
                animal.set_leg_strength(0, 0.035).unwrap();
            }
        }
        for _ in 0..8 {
            if limb.is_some() {
                touches += bridge.resolve(&mut animal, &mut loose).contacts;
            }
            animal.step(
                &ground,
                Drive {
                    velocity: 0.42 * V::X,
                    ..Drive::default()
                },
            );
            if limb.is_some() {
                loose.step(&ground);
            }
        }
        let mut poses = animal.poses();
        let mut loads: Vec<_> = animal.feet().iter().map(|f| f.load).collect();
        if let Some(h) = limb {
            poses.splice(1..1, loose.poses(h));
            loads.insert(0, 0.);
        }
        samples.push(Sample {
            poses,
            loads,
            speed: animal.velocity().length(),
            cue: if frame < 21 {
                "Four legs"
            } else if detach {
                "Limb detached"
            } else {
                "3.5% strength"
            },
        });
    }
    let mut c = sequence(
        rig,
        if detach {
            "Three-legged gait"
        } else {
            "Weak leg"
        },
        (0.35, 0.19, 25.),
        [-1., 0., 0.],
        samples,
        vec![],
    );
    if detach {
        println!("Walker and loose limb contact pairs over the study {touches}");
        c["cut"] = json!([21, 1])
    }
    c
}

fn weighed(seed: u32, rig: &Rig) -> Value {
    let mut a = frontier_creatures::balance::Lift::new(seed);
    let mut samples = vec![];
    let mut motion = vec![];
    let start = a.scene.center(a.object).y;
    let mut peak = start;
    let ground = climb::Rack { intact: false };
    for frame in 0..132 {
        if frame == 90 {
            a.release();
        }
        for tick in 0..8 {
            let e = ((frame * 8 + tick) as f64 - 130.) / 195.;
            a.step(
                &ground,
                if frame < 90 {
                    e
                } else {
                    1. - (frame - 90) as f64 / 15.
                },
            );
        }
        let height = a.scene.center(a.object).y;
        peak = peak.max(height);
        motion.push(serialize_pose(&a.scene.pose(a.object.part(0)), rig.pitch));
        samples.push(Sample {
            poses: a.scene.poses(a.actor),
            loads: a.loads().to_vec(),
            speed: a.scene.center_velocity(a.object).length(),
            cue: if frame >= 90 {
                "Released"
            } else if frame < 16 {
                "Two-hand grip"
            } else if frame < 43 {
                "Raising weight"
            } else {
                "Holding"
            },
        });
    }
    println!(
        "Lift {:.3} m with {:.2} kg",
        peak - start,
        a.scene.mass(a.object)
    );
    let cells = a
        .weight
        .cells
        .iter()
        .map(|b| {
            let [x, y, z] = (b.center / rig.pitch).to_array();
            json!([x, y, z, b.rgb])
        })
        .collect::<Vec<_>>();
    let mut c = sequence(
        rig,
        "Lifting a weight",
        (0.92, 0.19, 73.),
        [0., 0., 0.],
        samples,
        vec![],
    );
    c["hands"] = json!(a.hands);
    c["prop"] = json!({"cells":cells,"motion":motion});
    c
}

fn drift(seed: u32, rig: &Rig) -> Value {
    let (platform, poses, samples) = frontier_creatures::balance::drift_demo(seed);
    let motion = poses
        .iter()
        .map(|p| serialize_pose(p, rig.pitch))
        .collect::<Vec<_>>();
    let cells = platform
        .cells
        .iter()
        .map(|b| {
            let [x, y, z] = (b.center / rig.pitch).to_array();
            json!([x, y, z, b.rgb])
        })
        .collect::<Vec<_>>();
    let travel = poses.iter().map(|p| p.at.x).fold(0., f64::max);
    let drift = poses
        .iter()
        .zip(&samples)
        .map(|(a, b)| (b.poses[0].at - a.at).with_y(0.).length())
        .fold(0., f64::max);
    println!("Mobile support {travel:.3} m downstream, maximum lateral displacement {drift:.3} m");
    let mut c = sequence(
        rig,
        "A floating deck",
        (0.69, 0.54, 86.),
        [0., 0., 0.],
        samples,
        vec![],
    );
    c["water"] = json!(16);
    c["prop"] = json!({"cells":cells,"motion":motion});
    c
}
