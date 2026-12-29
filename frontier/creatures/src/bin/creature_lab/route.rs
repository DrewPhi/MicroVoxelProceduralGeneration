//! The same JSON walker drives itself toward a target under two conditions.
//! The second trial adds a physical barrier after the first steps.
use super::*;
use frontier_creatures::route::{Journey, Progress};

struct Lane {
    fenced: bool,
}
impl Lane {
    fn wall(c: Cell) -> bool {
        c.x == 3 && (-10..=9).contains(&c.z) && (0..=7).contains(&c.y)
    }
}
impl Terrain for Lane {
    fn grid(&self) -> frontier_world::VoxelGrid {
        frontier_world::VoxelGrid::DEFAULT
    }
    fn material(&self, c: Cell) -> Material {
        if c.y < 0 {
            Material::Sand
        } else if self.fenced && Self::wall(c) {
            Material::Stone
        } else {
            Material::Air
        }
    }
}

pub(super) fn capture(rig: &Rig, edit: bool) -> Value {
    let mut lane = Lane { fenced: false };
    let goal = V::new(1.59, 0., 0.03);
    let mut a = Animal::new(rig.clone(), V::new(-1.64, rig.clearance, 0.03)).unwrap();
    let mut job = Journey::new(goal);
    let mut samples = vec![];
    let mut stopped = 0;
    let mut blocks = vec![];
    let change = 28;
    for frame in 0..510 {
        if edit && frame == change {
            lane.fenced = true;
            job.invalidate();
            for y in 0..8 {
                for z in -10..10 {
                    assert!(Lane::wall(Cell { x: 3, y, z }));
                    blocks.push([
                        3,
                        y,
                        z,
                        if y == 7 {
                            0xb2683f
                        } else if (y + z).rem_euclid(3) == 0 {
                            0x8e6759
                        } else {
                            0x9c7662
                        },
                        999,
                        change,
                    ]);
                }
            }
        }
        for _ in 0..8 {
            let drive = job.tick(&lane, &a, 4);
            a.step(&lane, drive);
        }
        let cue = match job.status() {
            Progress::Planning if lane.fenced => "Replanning",
            Progress::Planning => "Finding a route",
            Progress::Walking if lane.fenced => "Around the wall",
            Progress::Walking => "Walking",
            Progress::Arrived => "At the target",
            Progress::Blocked => "Blocked",
            Progress::Exhausted => "Search limit",
        };
        samples.push(Sample {
            poses: a.poses(),
            speed: a.velocity().length(),
            loads: a.feet().iter().map(|f| f.load).collect(),
            cue,
        });
        if job.status() == Progress::Arrived {
            stopped += 1;
            if stopped >= 23 {
                break;
            }
        }
    }
    let (title, view) = if edit {
        ("Wall added", (0., 1.26, 92.))
    } else {
        ("Six legs", (0.70, 0.43, 36.))
    };
    let mut c = sequence(rig, title, view, [0., 0., 0.], samples, vec![]);
    println!("Beetle {title}: {:?} end {:?}", job.status(), a.body().at);
    c["blocks"] = json!(blocks);
    c["goal"] = json!([goal.x / rig.pitch, goal.z / rig.pitch]);
    if edit {
        c["aerial"] = json!(true);
        c["fixed"] = json!([0., 3.0, 0.]);
    }
    c
}
