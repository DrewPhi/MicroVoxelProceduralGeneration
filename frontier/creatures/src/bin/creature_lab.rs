//! Solve segment transforms from recorded or interactive drive inputs.
//! The HTML viewer cannot adjust foot placement or balance.
#[path = "creature_lab/aquarium.rs"]
mod aquarium;
#[path = "creature_lab/aviary.rs"]
mod aviary;
#[path = "creature_lab/live.rs"]
mod live;
#[path = "creature_lab/profile.rs"]
mod profile;
#[path = "creature_lab/studies.rs"]
mod studies;
use frontier_creatures::{deer, fox, meerkat, spider, Animal, Drive, Rig, Terrain, TICK};
use frontier_world::{Cell, Material, World};
use glam::{DQuat as Q, DVec3 as V};
use serde_json::{json, Value};
use std::{env, fs, path::PathBuf};

#[derive(Clone, Copy, PartialEq)]
enum Case {
    Walk,
    Trot,
    Ridge,
    Shove,
    Slide,
    Drop,
    Support,
    Turn,
    Side,
    Back,
    Knockdown,
}
impl Case {
    fn surface(self, x: i64) -> (i64, Material) {
        match self {
            Case::Ridge if (10..23).contains(&x) => (1, Material::Stone),
            Case::Slide if (9..32).contains(&x) => (0, Material::Ice),
            _ => (0, Material::Sand),
        }
    }
}

fn compact(a: f64) -> f64 {
    (a * 100000.).round() / 100000.
}
fn serialize_pose(p: &frontier_creatures::Pose, s: f64) -> [f64; 7] {
    let [x, y, z] = (p.at / s).to_array();
    let [i, j, k, w] = p.orientation.to_array();
    [x, y, z, i, j, k, w].map(compact)
}
struct Study {
    name: &'static str,
    rig: Rig,
    scale: f64,
    focus: [f64; 2],
    pace: f64,
    elevation: f64,
}
fn capture(case: Case, seed: u32, study: &Study) -> Value {
    use Case::*;
    let (label, n, speed, angle, tilt, span) = match case {
        Walk => ("Sand walk", 105, 0.37, 0.38, 0.17, 25.),
        Trot if study.rig.limbs.len() == 2 => ("Brisk walk", 99, 0.78, 0.15, 0.125, 27.),
        Trot => ("Fast trot", 99, 0.78, 0.15, 0.125, 27.),
        Ridge => ("Up and over", 120, 0.57, 0.32, 0.22, 27.),
        Shove => ("Balance recovery", 108, 0., 1.02, 0.30, 23.),
        Slide => ("Braking on ice", 156, 0.62, 0.48, 0.23, 29.),
        Drop => ("Motors off", 66, 0., 0.36, 0.16, 30.),
        Support => ("Lost footing", 96, 0.36, 0.55, 0.29, 26.),
        Turn => ("Following a turn", 102, 0.46, 0.25, 0.36, 26.),
        Side => ("On one side", 150, 0.37, 0.81, 0.24, 26.),
        Back => ("On the back", 150, 0.37, 0.51, 0.25, 26.),
        Knockdown => ("Knockdown", 180, 0.37, 0.92, 0.26, 27.),
    };
    let rig = &study.rig;
    let speed = speed * study.pace;
    let mut span = span * study.scale;
    let tilt = tilt + study.elevation;
    let angle: f64 = angle;
    let right = V::new(angle.cos(), 0., -angle.sin());
    let up = V::new(
        -angle.sin() * tilt.sin(),
        tilt.cos(),
        -angle.cos() * tilt.sin(),
    );
    let s = rig.pitch;
    let mut world = World::empty(seed as u64);
    assert_eq!(world.grid().size_m(), s);
    let recovery = matches!(case, Side | Back | Knockdown);
    let lane = if recovery { -112..128 } else { -24..120 };
    let half = if recovery { 128 } else { 48 };
    world.set_batch(lane.flat_map(|x| {
        let (h, mat) = case.surface(x);
        (-half..half).flat_map(move |z| (-2..h).map(move |y| (Cell { x, y, z }, mat)))
    }));
    let change = if case == Support {
        Some([
            26,
            if rig.limbs.len() == 2 { -3 } else { 0 },
            if rig.limbs.len() == 2 {
                4
            } else {
                2 + rig
                    .limbs
                    .iter()
                    .map(|l| (l.rest.x / s).ceil() as i64)
                    .max()
                    .unwrap_or(0)
            },
        ])
    } else {
        None
    };
    let mut a = match case {
        Side => Animal::fallen(
            rig.clone(),
            V::ZERO,
            Q::from_rotation_x(std::f64::consts::FRAC_PI_2),
        ),
        Back if rig.limbs.len() == 2 => Animal::fallen(
            rig.clone(),
            V::ZERO,
            Q::from_rotation_z(std::f64::consts::FRAC_PI_2),
        ),
        Back => Animal::fallen(
            rig.clone(),
            V::ZERO,
            Q::from_rotation_x(std::f64::consts::PI),
        ),
        _ => Animal::new(
            rig.clone(),
            V::Y * (rig.clearance + if case == Drop { 6. * s } else { 0. }),
        ),
    }
    .unwrap();
    let resume = if case == Knockdown { 43 } else { 15 };
    let mut frames = vec![];
    let mut max_lean: f64 = 0.;
    let mut low: f64 = 10.;
    let mut max_slide: f64 = 0.;
    let mut brake_x = 0.;
    let ticks = if case == Drop { 2 } else { 8 };
    let mut max_speed: f64 = 0.;
    for i in 0..n {
        if let Some([frame, first, end]) = change {
            if i == frame {
                world.set_batch(
                    (first..end).flat_map(|x| {
                        (-48..48).map(move |z| (Cell { x, y: -1, z }, Material::Air))
                    }),
                );
            }
        }
        let braking = case == Slide && i >= 42;
        if i == 42 {
            brake_x = a.body().at.x
        }
        if case == Shove && i == 27 {
            a.push(a.body().at + V::Y * 0.04, V::Z * a.mass() * 0.48);
        }
        if case == Knockdown && i == 18 {
            a.push(
                a.body().at + V::Y * rig.clearance * 0.63,
                V::Z * a.mass() * 1.7,
            );
        }
        let cue = match case {
            Knockdown if i < 18 => "",
            Knockdown if i < resume => "Lateral impact",
            Side | Back if i < resume => "Motors off",
            _ if recovery && a.recovering() => "Righting",
            _ if recovery && i >= resume + 80 => "Walk requested",
            _ if recovery => "Balance requested",
            Shove if (27..40).contains(&i) => "Lateral impulse",
            Shove if i >= 40 => "Rebalancing",
            Slide if braking => "Stop requested",
            Support if (26..55).contains(&i) => "Support removed",
            Drop => "Quarter speed",
            _ => "",
        };
        let heading = if case == Turn {
            -0.94 * (i as f64 * 0.049).sin()
        } else {
            0.
        };
        let forward = V::new(heading.cos(), 0., -heading.sin());
        let drive = Drive {
            velocity: if braking || (case == Support && i < 36) || (recovery && i < resume + 80) {
                V::ZERO
            } else {
                forward * speed
            },
            gaze: if case == Shove && i >= 27 {
                V::new(1., 0.18, -0.65)
            } else {
                forward
            },
            enabled: case != Drop && !(recovery && i < resume && (case != Knockdown || i >= 18)),
            heading,
        };
        for _ in 0..ticks {
            a.step(&world, drive);
            let up = a.body().orientation * V::Y;
            max_lean = max_lean.max(up.y.clamp(-1., 1.).acos().to_degrees());
            low = low.min(a.body().at.y);
            max_speed = max_speed.max(a.velocity().length());
            if braking {
                max_slide = max_slide.max(a.body().at.x - brake_x)
            }
        }
        // Fit every projected voxel to one fixed lens per case, allowing
        // room for antlers and widely splayed legs without zoom pumping.
        let [dx, dy] = study.focus;
        let center = a.body().at / s;
        let focus = match case {
            Shove => V::new(dx * 0.6, dy, 1.),
            Drop => V::new(dx, dy + 2.3, 0.),
            _ => V::new(
                center.x + dx,
                dy + (center.y - rig.clearance / s) * 0.46,
                center.z,
            ),
        };
        let transforms = a.poses();
        for (p, t) in rig.parts().zip(&transforms) {
            for b in &p.cells {
                let delta = t.point(b.center) / s - focus;
                span = span
                    .max((delta.dot(right).abs() + 0.87) / 0.44)
                    .max((delta.dot(up).abs() + 0.87) / 0.25);
            }
        }
        let poses: Vec<_> = transforms.iter().map(|p| serialize_pose(p, s)).collect();
        let force: Vec<_> = a.feet().iter().map(|f| compact(f.load)).collect();
        frames.push(json!([poses, force, compact(a.velocity().length()), cue]));
    }
    println!("{label:18} end {:.3} m, speed {:.3} m/s, peak {:.2} m/s, min Y {low:.3} m, lean {max_lean:.1}°, coast {max_slide:.3} m",a.body().at,a.velocity().length(),max_speed);
    let ground: Vec<_> = (-60..120)
        .map(|x| {
            let (h, m) = case.surface(x);
            [
                h,
                match m {
                    Material::Stone => 1,
                    Material::Ice => 2,
                    _ => 0,
                },
            ]
        })
        .collect();
    let label = match case {
        Walk if rig.is_crawler() => "Sand crawl",
        Trot if rig.is_crawler() => "Fast crawl",
        Trot if rig.limbs.len() == 8 => "Fast scuttle",
        _ => label,
    };
    json!({"title":label,"frames":frames,"angle":angle,"tilt":tilt,"span":span,"ground":ground,"x0":-60,"change":change,"dt":ticks as f64*TICK})
}
fn specimen(name: &str, seed: u32) -> Study {
    match name {
        "beetle" => {
            use frontier_creatures::blueprint::{Blueprint, BEETLE};
            Study {
                name: "Jewel beetle",
                rig: Blueprint::parse(BEETLE)
                    .unwrap()
                    .build(seed, frontier_world::voxel_size())
                    .unwrap(),
                scale: 1.12,
                focus: [0., 3.8],
                pace: 1.25,
                elevation: 0.,
            }
        }
        "conure" => Study {
            name: "Sun conure",
            rig: frontier_creatures::conure::rig(seed),
            scale: 1.36,
            focus: [-1., 4.],
            pace: 1.,
            elevation: 0.,
        },
        "burrow" | "injury" => Study {
            name: "Meerkat",
            rig: meerkat::rig(seed),
            scale: 1.,
            focus: [-1.6, 3.35],
            pace: 1.,
            elevation: 0.,
        },
        "koi" => Study {
            name: "Koi",
            rig: frontier_creatures::swim::rig(seed),
            scale: 1.22,
            focus: [-2., 4.],
            pace: 1.,
            elevation: 0.,
        },
        "humanoid" | "climber" | "crossing" | "collision" => Study {
            name: "Humanoid",
            rig: frontier_creatures::humanoid::rig(seed),
            scale: 2.65,
            focus: [0., 15.5],
            pace: 1.6,
            elevation: 0.,
        },
        "pack" => Study {
            name: "Foxes",
            rig: fox(frontier_creatures::individual_seed(seed as u64, 0)),
            scale: 1.43,
            focus: [-2., 5.3],
            pace: 1.48,
            elevation: 0.,
        },
        "fox" | "shore" => Study {
            name: "Fox",
            rig: fox(seed),
            scale: 1.43,
            focus: [-2., 5.3],
            pace: 1.48,
            elevation: 0.,
        },
        "deer" | "ecosystem" => Study {
            name: if name == "ecosystem" {
                "Wildlife"
            } else {
                "Deer"
            },
            rig: deer(if name == "ecosystem" {
                frontier_creatures::individual_seed(seed as u64, 0)
            } else {
                seed
            }),
            scale: 2.38,
            focus: [1., 12.4],
            pace: 1.60,
            elevation: 0.,
        },
        "spider" => Study {
            name: "Spider",
            rig: spider(seed),
            scale: 1.11,
            focus: [-0.8, 2.8],
            pace: 1.48,
            elevation: 0.40,
        },
        "meerkat" => Study {
            name: "Meerkat",
            rig: meerkat::rig(seed),
            scale: 1.,
            focus: [-1.6, 3.35],
            pace: 1.,
            elevation: 0.,
        },
        _ => panic!("unknown creature"),
    }
}
fn rig_edges(rig: &Rig) -> Vec<[usize; 2]> {
    let mut edges = vec![];
    for (i, limb) in rig.limbs.iter().enumerate() {
        let j = 1 + 3 * i;
        edges.extend([[rig.leg_parent(limb), j], [j, j + 1], [j + 1, j + 2]]);
    }
    let mut k = 1 + 3 * rig.limbs.len();
    for c in &rig.chains {
        for j in 0..c.links.len() {
            edges.push([if j == 0 { 0 } else { k - 1 }, k]);
            k += 1;
        }
    }
    edges
}
fn model_parts(rig: &Rig) -> Vec<Value> {
    rig.parts()
        .map(|p| {
            let blocks: Vec<_> = p
                .cells
                .iter()
                .map(|b| {
                    let [x, y, z] = (b.center / rig.pitch).to_array();
                    json!([x, y, z, b.rgb])
                })
                .collect();
            json!({"name":p.name,"cells":blocks})
        })
        .collect()
}
fn rest_parts(rig: &Rig) -> Value {
    let parts = model_parts(rig);
    let animal = Animal::new(rig.clone(), V::Y * rig.clearance).unwrap();
    let rest: Vec<_> = animal
        .poses()
        .iter()
        .map(|p| serialize_pose(p, rig.pitch))
        .collect();
    json!({"mass":compact(animal.mass()),"rest":rest,"parts":parts})
}
fn main() {
    let mut args = env::args().skip(1);
    let folder = PathBuf::from(args.next().unwrap());
    if folder.as_os_str() == "perf" {
        return profile::run();
    }
    let seed = args.next().unwrap().parse::<u32>().unwrap();
    let name = args.next().unwrap();
    let mode = args.next();
    let herd = mode.as_deref() == Some("herd");
    use frontier_creatures::blueprint::{Blueprint, Controller, KINGFISHER, TROUT};
    let source = match name.as_str() {
        "kingfisher" => Some(KINGFISHER.to_owned()),
        "trout" => Some(TROUT.to_owned()),
        "custom" => Some(env::var("CREATURE_MODEL_JSON").expect("use ./eval visual --model FILE")),
        _ => None,
    };
    let invalid = |e: String| -> ! {
        eprintln!("Invalid model: {e}");
        std::process::exit(2)
    };
    let blueprint = source
        .as_deref()
        .map(|s| Blueprint::parse(s).unwrap_or_else(|e| invalid(e)));
    let kind = match blueprint.as_ref().map(Blueprint::controller) {
        Some(Controller::Fly) => "conure",
        Some(Controller::Swim) => "koi",
        _ => &name,
    };
    let build = |seed| {
        let Some(model) = &blueprint else {
            return specimen(&name, seed);
        };
        let rig = model
            .build(seed, frontier_world::voxel_size())
            .unwrap_or_else(|e| invalid(e));
        let (scale, focus) = match model.controller() {
            Controller::Fly => (1.36, [-1., 4.]),
            Controller::Swim => (1.22, [-2., 4.]),
            Controller::Walk if rig.is_crawler() => {
                let cells = rig.chains[0]
                    .links
                    .iter()
                    .map(|(_, d)| -d.x / rig.pitch)
                    .sum::<f64>();
                (
                    (cells / 16.).max(1.),
                    [-0.45 * cells, rig.clearance / rig.pitch],
                )
            }
            Controller::Walk => {
                let h = rig.clearance / rig.pitch;
                ((h / 6.).max(1.), [0., 0.85 * h])
            }
        };
        Study {
            name: "Custom",
            elevation: if rig.is_crawler() { 0.38 } else { 0. },
            rig,
            scale,
            focus,
            pace: 1.,
        }
    };
    let study = build(seed);
    if mode.as_deref() == Some("play") {
        if kind == "conure" {
            return aviary::play(&study.rig);
        }
        if kind == "koi" {
            return aquarium::play(&study.rig);
        }
        return live::play(&study);
    }
    let rig = &study.rig;
    let edges = rig_edges(rig);
    let mut skeleton = edges.clone();
    if name == "pack" {
        skeleton.clear();
        let mut offset = 0;
        for member in frontier_creatures::population::demo_rigs(seed) {
            skeleton.extend(
                rig_edges(&member)
                    .into_iter()
                    .map(|[a, b]| [a + offset, b + offset]),
            );
            offset += member.parts().count();
        }
    } else if name == "collision" {
        let offset = rig.parts().count();
        skeleton.extend(edges.iter().map(|[a, b]| [a + offset, b + offset]));
    }
    use Case::*;
    let mut data = json!({"edges":edges,"skeleton":skeleton,"seed":seed,"cases":[],"pitch":rig.pitch,"name":blueprint.as_ref().map_or(study.name, Blueprint::name),
        "focus":study.focus,"height":rig.clearance/rig.pitch,"legs":rig.limbs.len(),
        "scale":study.scale,"elevation":study.elevation,"kind":kind});
    if herd {
        let individuals: Vec<_> = (0..20)
            .map(|id| {
                let key = frontier_creatures::individual_seed(seed as u64, id);
                let mut animal = rest_parts(&build(key).rig);
                animal["seed"] = json!(key);
                animal["id"] = json!(id);
                animal
            })
            .collect();
        data["herd"] = Value::Array(individuals);
    } else {
        data["course"] = json!(live::surface());
        data["cases"] = if let Some(cases) = studies::capture(kind, seed, rig) {
            Value::Array(cases)
        } else {
            Value::Array(
                [
                    Walk, Trot, Ridge, Shove, Slide, Drop, Support, Turn, Side, Back, Knockdown,
                ]
                .into_iter()
                .map(|c| capture(c, seed, &study))
                .collect(),
            )
        };
        let mut animal = rest_parts(rig);
        let rest = match kind {
            "conure" => Some(
                frontier_creatures::conure::Bird::from_rig(rig.clone(), V::Y * rig.clearance)
                    .unwrap()
                    .poses(),
            ),
            "koi" => Some(
                frontier_creatures::swim::Swimmer::new(rig.clone(), V::Y * rig.clearance)
                    .unwrap()
                    .poses(),
            ),
            _ => None,
        };
        if let Some(rest) = rest {
            animal["rest"] = json!(rest
                .iter()
                .map(|p| serialize_pose(p, rig.pitch))
                .collect::<Vec<_>>());
        }
        data["parts"] = animal["parts"].take();
        data["rest"] = animal["rest"].take();
        if name == "pack" {
            let mut parts = vec![];
            for member in frontier_creatures::population::demo_rigs(seed) {
                parts.extend(model_parts(&member));
            }
            data["parts"] = Value::Array(parts);
        }
    }
    let template = fs::read_to_string("creatures/viewer.html").unwrap();
    fs::write(
        folder.join(if herd { "herd.html" } else { "index.html" }),
        // Model names in the JSON are user input, including possible HTML.
        template.replace("__DATA__", &data.to_string().replace('<', "\\u003c")),
    )
    .unwrap();
}
