//! Recorded observations of autonomous creatures. Supply food and a brief
//! disturbance, then sample the same controllers the game uses. No movement
//! orders or hand-authored paths. Distances in the film are trunk to trunk.
use super::*;
use frontier_creatures::{
    flock::{Flock, School},
    individual_seed,
    population::ecology::{Activity, Event, Role},
    Flow, Pose,
};
use frontier_world::VoxelGrid;
use std::collections::BTreeMap;

// Smooth the camera, never the simulation. Bound the lens *after* smoothing
// the target. A centred maximum followed by a shorter box filter anticipates
// a scattering group and keeps every occupied cell in frame through turns.
pub(super) fn frame_group(
    c: &mut Value,
    rigs: &[&Rig],
    bounds: &[(V, V)],
    min_span: f64,
    right: V,
    up: V,
) {
    let indices = |i: usize, r: usize| i.saturating_sub(r)..(i + r + 1).min(bounds.len());
    let mut centers = vec![];
    let mut required = vec![];
    for (i, &(mid, half)) in bounds.iter().enumerate() {
        let window = indices(i, 8);
        let center = window.clone().map(|j| bounds[j].0).sum::<V>() / window.len() as f64;
        let d = mid - center;
        required.push(
            min_span
                .max((half.x + d.dot(right).abs()) / 0.45)
                .max((half.y + d.dot(up).abs()) / 0.207),
        );
        centers.push(center.to_array().map(compact));
    }
    let envelope: Vec<_> = (0..bounds.len())
        .map(|i| indices(i, 35).map(|j| required[j]).fold(0., f64::max))
        .collect();
    let widths: Vec<_> = (0..bounds.len())
        .map(|i| {
            let window = indices(i, 23);
            compact(window.clone().map(|j| envelope[j]).sum::<f64>() / window.len() as f64)
        })
        .collect();
    let mut parts = vec![];
    let mut edges = vec![];
    for rig in rigs {
        let base = parts.len();
        edges.extend(rig_edges(rig).iter().map(|[a, b]| [a + base, b + base]));
        parts.extend(model_parts(rig));
    }
    c["parts"] = Value::Array(parts);
    c["skeleton"] = json!(edges);
    c["centers"] = json!(centers);
    c["widths"] = json!(widths);
    // One fixed shadow volume for the entire chapter. Include the receivers
    // on the ground under the airborne group as well as its moving wings.
    let shadow = widths
        .iter()
        .zip(&centers)
        .map(|(w, p)| 1.5 * w + 1.55 * p[1].abs())
        .fold(0., f64::max);
    c["lightSize"] = json!(shadow.ceil());
    c["aerial"] = json!(true);
}

#[derive(Default)]
struct Habitat {
    meadow: bool,
    water: i64,
    // Voxel colour and first frame absent. Exactly the same cells feed the
    // population's probes and the replay, including when seeking backwards.
    leaves: BTreeMap<Cell, (i64, i64)>,
}
impl Terrain for Habitat {
    fn grid(&self) -> VoxelGrid {
        VoxelGrid::DEFAULT
    }
    fn may_block(&self, lo: V, _: V) -> bool {
        lo.y <= 0.
    }
    fn material(&self, c: Cell) -> Material {
        if c.y < 0 {
            if self.meadow {
                Material::Grass
            } else {
                Material::Sand
            }
        } else if c.y < self.water {
            Material::Water
        } else if self.leaves.get(&c).is_some_and(|&(_, end)| end == i64::MAX) {
            Material::Leaf
        } else {
            Material::Air
        }
    }
}
impl Habitat {
    fn pasture(seed: u64) -> Self {
        let mut field = Self {
            meadow: true,
            ..Default::default()
        };
        for x in -95..172 {
            for z in -90..134 {
                let n = individual_seed(seed, ((x + 95) * 224 + z + 90) as u64);
                let patch = (x as f64 * 0.17 + z as f64 * 0.08).sin()
                    + (z as f64 * 0.12 - x as f64 * 0.043).cos();
                let radius = ((x as f64 - 38.) / 133.).hypot((z as f64 - 22.) / 112.);
                let coverage = (0.34 + 0.18 * patch) * (4. * (1. - radius)).clamp(0., 1.);
                if n as f64 / (u32::MAX as f64) < coverage {
                    let rgb = [0x829345, 0x99ae51, 0xa1ae4a, 0x687d3e][(n % 4) as usize];
                    field.leaves.insert(Cell { x, y: 0, z }, (rgb, i64::MAX));
                }
            }
        }
        field
    }
}

#[derive(Default)]
struct Recording {
    frames: Vec<Sample>,
    measures: Vec<String>,
    markers: Vec<Value>,
}
impl Recording {
    fn mark(&mut self, frame: usize, at: V, kind: &str) {
        let p = at / VoxelGrid::DEFAULT.size_m();
        self.markers
            .push(json!([frame, p.to_array().map(compact), kind]));
    }
    fn observe(
        &mut self,
        actors: impl ExactSizeIterator<Item = (Vec<Pose>, V)>,
        cue: &'static str,
        measure: String,
    ) {
        let mut poses = vec![];
        let mut speed = 0.;
        let n = actors.len();
        for (parts, v) in actors {
            poses.extend(parts);
            speed += v.length();
        }
        self.frames.push(Sample {
            poses,
            loads: vec![],
            speed: speed / n as f64,
            cue,
        });
        self.measures.push(measure);
    }
    fn finish(
        self,
        rigs: Vec<&Rig>,
        title: &str,
        members: &str,
        view: (f64, f64, f64),
        habitat: Habitat,
    ) -> Value {
        let mut phases = vec![];
        for s in &self.frames {
            if !phases.contains(&s.cue) {
                phases.push(s.cue);
            }
        }
        println!(
            "{title}  {members}  {phases:?}  {}",
            self.measures.last().unwrap()
        );
        let plants = habitat
            .leaves
            .into_iter()
            .map(|(p, (rgb, end))| [p.x, p.y, p.z, rgb, end.min(self.frames.len() as i64)])
            .collect();
        let mut clip = group_sequence(&rigs, title, view, None, self.frames, plants);
        clip["members"] = json!(members);
        clip["measures"] = json!(self.measures);
        clip["markers"] = Value::Array(self.markers);
        clip["meadow"] = json!(habitat.meadow);
        clip["water"] = json!(habitat.water);
        clip["attenuation"] = json!(0.32);
        clip
    }
}

fn ground(seed: u64, hunt: bool) -> Value {
    let mut field = if hunt {
        Habitat::default()
    } else {
        Habitat::pasture(seed)
    };
    let mut pack = population::Population::new(seed);
    let mut spawn = |id, role, x, z| {
        let key = individual_seed(seed, id);
        let rig = match role {
            Role::Grazer => deer(key),
            Role::Hunter => fox(key),
            Role::Prey => meerkat::rig(key),
        };
        let at = V::new(x, rig.clearance, z);
        pack.insert(id, Animal::new(rig, at).unwrap()).unwrap();
        pack.set_ecology(id, role, at).unwrap();
    };
    if hunt {
        spawn(0, Role::Hunter, -1.8, -0.18);
        spawn(1, Role::Prey, 1.8, 0.2);
    } else {
        spawn(0, Role::Grazer, 0.85, 0.88);
        spawn(1, Role::Grazer, 1.72, -0.7);
        spawn(2, Role::Grazer, -1.27, 0.24);
        spawn(3, Role::Grazer, -0.43, -1.45);
    }
    let mut tape = Recording::default();
    let mut danger = None;
    let mut eaten = 0;
    for i in 0..if hunt { 360 } else { 270 } {
        if !hunt && i == 123 {
            let flank = pack
                .animals()
                .map(|(_, a)| a.body().at)
                .min_by(|a, b| a.x.total_cmp(&b.x))
                .unwrap();
            let alarm = flank - V::X * 0.72;
            danger = Some(alarm);
            tape.mark(i, alarm, "alarm");
        } else if i == 144 {
            danger = None;
        }
        let mut caught = false;
        for _ in 0..8 {
            pack.step(&field, danger);
            while let Some(event) = pack.pop_event() {
                match event {
                    Event::Bite { cell, .. } => {
                        if let Some((_, end)) = field.leaves.get_mut(&cell) {
                            if *end == i64::MAX {
                                *end = i as i64;
                                eaten += 1;
                                tape.mark(i, V::from_array(cell.center_m()), "bite");
                            }
                        }
                    }
                    Event::Capture { .. } => caught = true,
                }
            }
            if caught {
                break;
            }
        }
        let (cue, measure) = if hunt {
            let cue = match pack.activity(0) {
                _ if caught => "Capture",
                Some(Activity::Stalk) => "Stalking",
                Some(Activity::Chase) => "Pursuit",
                _ => "Searching",
            };
            let mut pair = pack.animals().map(|(_, a)| a.body().at);
            let range = pair.next().unwrap().distance(pair.next().unwrap());
            (cue, format!("Separation   {range:.2} m"))
        } else {
            let any = |a| pack.animals().any(|(id, _)| pack.activity(id) == Some(a));
            let cue = if any(Activity::Flee) {
                "Fleeing"
            } else if any(Activity::Graze) {
                "Grazing"
            } else if any(Activity::Herd) {
                "Herding"
            } else {
                "Roaming"
            };
            (cue, format!("Leaves eaten   {eaten}"))
        };
        tape.observe(
            pack.animals().map(|(_, a)| (a.poses(), a.velocity())),
            cue,
            measure,
        );
        if caught {
            // End at the event. Hold the final observation for the reader.
            for _ in 0..23 {
                let last = tape.frames.last().unwrap();
                tape.frames.push(Sample {
                    poses: last.poses.clone(),
                    loads: vec![],
                    speed: last.speed,
                    cue: "Capture · paused",
                });
                tape.measures.push(tape.measures.last().unwrap().clone());
            }
            break;
        }
    }
    let rigs = pack.animals().map(|(_, a)| a.rig()).collect();
    if hunt {
        tape.finish(rigs, "The hunt", "Fox and meerkat", (0.21, 0.4, 39.), field)
    } else {
        tape.finish(rigs, "At pasture", "Four deer", (0.46, 0.48, 88.), field)
    }
}

// Place a short-lived disturbance in front of the leading animal. Leave it
// fixed in the world while the group moves past. Steering is never scripted.
fn record_group(
    aquatic: bool,
    mut advance: impl FnMut(Option<V>) -> (Vec<(Vec<Pose>, V)>, usize),
) -> Recording {
    let mut tape = Recording::default();
    let mut alert = None;
    for i in 0..222 {
        let (actors, fleeing) = advance(alert);
        let points: Vec<_> = actors.iter().map(|a| a.0[0].at).collect();
        if i == 74 {
            let lead = points.iter().max_by(|a, b| a.x.total_cmp(&b.x)).unwrap();
            let at = *lead + V::new(0.81, 0., 0.45) * if aquatic { 1. } else { 2. };
            tape.mark(i + 1, at, "alarm");
            alert = Some(at);
        } else if i == 96 {
            alert = None;
        }
        let nearest = points
            .iter()
            .enumerate()
            .map(|(j, p)| {
                points
                    .iter()
                    .enumerate()
                    .filter(|(k, _)| *k != j)
                    .map(|(_, q)| p.distance(*q))
                    .fold(f64::INFINITY, f64::min)
            })
            .sum::<f64>()
            / points.len() as f64;
        let cue = if fleeing > 0 {
            "Evasion"
        } else if aquatic {
            "Schooling"
        } else {
            "Flocking"
        };
        let measure = format!("Evading   {fleeing}       Mean nearest gap   {nearest:.2} m");
        tape.observe(actors.into_iter(), cue, measure);
    }
    tape
}

pub(super) fn capture(seed: u32) -> Vec<Value> {
    let seed = seed as u64;
    let mut clips = vec![ground(seed, false), ground(seed, true)];
    let meadow = Habitat {
        meadow: true,
        ..Default::default()
    };
    let mut flock = Flock::new(seed, 7, V::Y * 4., 0.);
    let birds = record_group(false, |alert| {
        for _ in 0..8 {
            flock.step(&meadow, alert, Flow::default());
        }
        (
            flock
                .birds
                .iter()
                .map(|b| (b.poses(), b.velocity()))
                .collect(),
            flock.fleeing(),
        )
    });
    let rigs = flock.birds.iter().map(|b| b.rig()).collect();
    clips.push(birds.finish(
        rigs,
        "Flight",
        "Seven sun conures",
        (0.48, 0.91, 87.),
        meadow,
    ));
    let pond = Habitat {
        water: 48,
        ..Default::default()
    };
    let mut school = School::new(seed, 8, V::Y * 1.5, 0.);
    let fish = record_group(true, |alert| {
        for _ in 0..8 {
            school.step(&pond, alert, Flow::default());
        }
        (
            school
                .fish
                .iter()
                .map(|f| (f.poses(), f.velocity()))
                .collect(),
            school.fleeing(),
        )
    });
    let rigs = school.fish.iter().map(|f| f.rig()).collect();
    clips.push(fish.finish(
        rigs,
        "Below the surface",
        "Eight koi",
        (0.36, 0.83, 69.),
        pond,
    ));
    clips
}
