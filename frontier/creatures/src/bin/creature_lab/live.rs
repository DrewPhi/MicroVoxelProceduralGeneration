//! Line-oriented controls for the same fixed-step solver as the recorded cases.
use super::{compact, serialize_pose, Study};
use frontier_creatures::{
    articulation::{GetUp, Handle, Scene},
    Animal, Drive, Terrain, TICK,
};
use frontier_world::{Cell, Material, VoxelGrid};
use glam::{DQuat as Q, DVec3 as V};
use std::io::{self, BufRead, Write};

struct Course(VoxelGrid);

// Send the same strip to the viewer. Outside this range it is plain sand.
pub(super) fn surface() -> Vec<[u8; 2]> {
    let ground = Course(VoxelGrid::DEFAULT);
    (0..64)
        .map(|x| {
            let y = if ground.material(Cell { x, y: 0, z: 0 }).is_blocking() {
                1
            } else {
                0
            };
            let m = ground.material(Cell { x, y: y - 1, z: 0 });
            [
                y as u8,
                match m {
                    Material::Stone => 1,
                    Material::Ice => 2,
                    _ => 0,
                },
            ]
        })
        .collect()
}

impl Terrain for Course {
    fn grid(&self) -> VoxelGrid {
        self.0
    }

    fn may_block(&self, lo: V, hi: V) -> bool {
        let s = self.0.size_m();
        lo.y <= 0. || (lo.y <= s && lo.x <= 23. * s && hi.x >= 10. * s)
    }

    fn material(&self, c: Cell) -> Material {
        match c.x {
            10..23 if c.y <= 0 => Material::Stone,
            42..64 if c.y < 0 => Material::Ice,
            _ if c.y < 0 => Material::Sand,
            _ => Material::Air,
        }
    }
}

// [ticks, forward, turn, shove, motors, reset]. Events apply once per
// request, even if no simulation time elapses on this display frame.
type Input = (u32, f64, f64, f64, bool, bool);

pub(super) fn play(study: &Study) {
    let rig = &study.rig;
    let ground = Course(VoxelGrid::new(rig.pitch).unwrap());
    let spawn = || Animal::new(rig.clone(), V::Y * rig.clearance).unwrap();
    let mut animal = spawn();
    let (mut heading, mut speed, mut yaw_rate) = (0., 0., 0.);
    let (mut passive, mut impulse) = (0u32, 0u32);
    let mut motors = true;
    let mut poses = Vec::new();
    let mut fall: Option<(Scene, Handle, GetUp)> = None;
    let mut cut = None;
    let mut output = io::stdout().lock();
    for line in io::stdin().lock().lines() {
        let Ok(line) = line else { break };
        // Keep request and response frames paired on bad input. A malformed
        // command polls the current state without advancing or resetting it.
        let (ticks, forward, turn, shove, enabled, reset) =
            serde_json::from_str::<Input>(&line).unwrap_or((0, 0., 0., 0., motors, false));
        motors = enabled;
        if reset {
            animal = spawn();
            fall = None;
            cut = None;
            (heading, speed, yaw_rate) = (0., 0., 0.);
            (passive, impulse) = (0, 0);
        }
        if matches!(shove, 4. | 5.) && fall.is_none() {
            let mut scene = Scene::default();
            let actor = scene.insert_animal(&animal).unwrap();
            fall = Some((scene, actor, GetUp::default()));
            (speed, yaw_rate) = (0., 0.);
        }
        if shove == 5. && cut.is_none() {
            if let Some((scene, h, _)) = fall.as_mut() {
                // Prefer the first arm if present. A biped can also have
                // just a tail or no secondary chains at all.
                let mut limb = 1;
                let mut next = 1 + 3 * rig.limbs.len();
                for chain in &rig.chains {
                    if chain.motion == frontier_creatures::ChainMotion::ArmSwing {
                        limb = next;
                        break;
                    }
                    next += chain.links.len();
                }
                if scene.sever(h.part(limb)) {
                    cut = Some(limb);
                }
            }
        }
        if shove == 1. || shove == 2. || shove == 3. {
            let (height, delta_v) = if shove == 2. {
                passive = ((5. / 6.) / TICK).round() as u32;
                (0.63 * rig.clearance, 1.7)
            } else if shove == 3. {
                impulse = (0.42 / TICK).round() as u32;
                (0.63 * rig.clearance, 1.7)
            } else {
                impulse = (0.42 / TICK).round() as u32;
                (0.04, 0.48)
            };
            let right = Q::from_rotation_y(heading) * V::Z;
            if let Some((scene, h, _)) = fall.as_mut() {
                let point = scene.pose(h.part(0)).at + V::Y * height;
                scene.push(h.part(0), point, right * scene.mass(*h) * delta_v);
            } else {
                animal.push(
                    animal.body().at + V::Y * height,
                    right * animal.mass() * delta_v,
                );
            }
        }
        for _ in 0..ticks.min(24) {
            let active = motors && passive == 0;
            if active && fall.is_none() && !animal.recovering() {
                // Smooth commands in simulation time, independent of how
                // many solver steps the browser batches into each request.
                let target = 0.70 * study.pace * forward.clamp(-1., 1.);
                speed += (target - speed) * (1. - (-7. * TICK).exp());
                yaw_rate += (1.6 * turn.clamp(-1., 1.) - yaw_rate) * (1. - (-10. * TICK).exp());
                heading += yaw_rate * TICK;
            } else {
                (speed, yaw_rate) = (0., 0.);
            }
            let gaze = Q::from_rotation_y(heading) * V::X;
            let drive = Drive {
                heading,
                velocity: gaze * speed,
                gaze,
                enabled: active,
            };
            if let Some((scene, h, get_up)) = fall.as_mut() {
                if get_up.step(scene, *h, &mut animal, &ground, drive) {
                    fall = None;
                }
            } else {
                animal.step(&ground, drive);
            }
            passive = passive.saturating_sub(1);
            impulse = impulse.saturating_sub(1);
        }
        let gathering = fall.as_ref().is_some_and(|(_, _, g)| g.gathering());
        let cue = if cut.is_some() {
            "Joint released"
        } else if gathering {
            "Gathering"
        } else if fall.is_some() {
            "Passive joints"
        } else if passive > 0 {
            "Lateral impact"
        } else if !motors {
            "Motors off"
        } else if animal.recovering() {
            "Righting"
        } else if impulse > 0 {
            "Lateral impulse"
        } else {
            ""
        };
        let (loads, speed) = if let Some((scene, h, _)) = fall.as_ref() {
            poses = scene.poses(*h);
            (
                (0..rig.limbs.len())
                    .map(|i| compact(scene.load(h.part(3 * i + 3)).y.max(0.)))
                    .collect::<Vec<_>>(),
                scene.center_velocity(*h).length(),
            )
        } else {
            animal.poses_into(&mut poses);
            (
                animal.feet().iter().map(|f| compact(f.load)).collect(),
                animal.velocity().length(),
            )
        };
        let frame = (
            poses
                .iter()
                .map(|p| serialize_pose(p, rig.pitch))
                .collect::<Vec<_>>(),
            loads,
            compact(speed),
            cue,
            compact(heading),
            motors && passive == 0 && (fall.is_none() || gathering),
            cut,
        );
        if serde_json::to_writer(&mut output, &frame).is_err()
            || writeln!(output).is_err()
            || output.flush().is_err()
        {
            break;
        }
    }
}
