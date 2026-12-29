//! Flight controls on an infinite native-cell sand plane.
//! Same 240 Hz drive as the recorded studies. One output per input line.
use super::{compact, serialize_pose};
use frontier_creatures::{
    conure::{Bird, Flight, Mode},
    Rig, Terrain, TICK,
};
use frontier_world::{Cell, Material, VoxelGrid};
use glam::{DQuat as Q, DVec3 as V};
use std::io::{self, BufRead, Write};

struct Sand(VoxelGrid);
impl Terrain for Sand {
    fn grid(&self) -> VoxelGrid {
        self.0
    }
    fn material(&self, c: Cell) -> Material {
        if c.y < 0 {
            Material::Sand
        } else {
            Material::Air
        }
    }
}

type Input = (u32, f64, f64, f64, bool, bool, bool, bool, bool);

pub(super) fn play(rig: &Rig) {
    let sand = Sand(VoxelGrid::new(rig.pitch).expect("valid flight model pitch"));
    let spawn =
        || Bird::from_rig(rig.clone(), V::Y * rig.clearance).expect("validated flight model");
    let mut bird = spawn();
    let (mut heading, mut rate) = (0_f64, 0_f64);
    let mut airborne = false;
    let mut motors = true;
    let mut mode = Mode::Perch;
    let mut impulse = 0_u32;
    let mut out = io::stdout().lock();
    for line in io::stdin().lock().lines() {
        let Ok(line) = line else { break };
        let (ticks, forward, turn, shove, enabled, reset, climb, glide, land) =
            serde_json::from_str::<Input>(&line)
                .unwrap_or((0, 0., 0., 0., motors, false, false, false, false));
        motors = enabled;
        if reset {
            bird = spawn();
            (heading, rate) = (0., 0.);
            airborne = false;
            mode = Mode::Perch;
            impulse = 0;
        }
        if shove == 3. || shove == 2. {
            bird.push(Q::from_rotation_y(heading) * V::Z * (bird.mass() * 1.8));
            impulse = (0.35 / TICK).round() as u32;
        }
        for _ in 0..ticks.min(24) {
            if motors {
                if climb {
                    airborne = true;
                }
                if land || (!climb && bird.grounded() && bird.velocity().y < 0.01) {
                    airborne = false;
                }
                rate += (turn.clamp(-1., 1.) * if airborne { 1.1 } else { 2.1 } - rate)
                    * (1. - (-9. * TICK).exp());
                heading += TICK * rate;
            }
            mode = if !motors {
                Mode::Fall
            } else if !airborne {
                Mode::Perch
            } else if glide && !climb {
                Mode::Glide
            } else {
                Mode::Flap
            };
            let speed = forward.clamp(-1., 1.) * if airborne { 7.2 } else { 0.37 };
            let rise = if climb {
                2.2
            } else if mode == Mode::Perch {
                -1.45
            } else {
                0.
            };
            let velocity = Q::from_rotation_y(heading) * V::X * speed + V::Y * rise;
            bird.step(
                &sand,
                Flight {
                    velocity,
                    heading,
                    mode,
                    wind: V::ZERO,
                },
            );
            impulse = impulse.saturating_sub(1);
        }
        let cue = match mode {
            Mode::Fall => "Motors off",
            _ if impulse > 0 => "Lateral push",
            Mode::Perch if bird.grounded() && forward.abs() > 0.01 => "Step",
            Mode::Perch if bird.grounded() => "Perched",
            Mode::Perch => "Approach",
            Mode::Flap if climb => "Climb",
            Mode::Flap => "Powered flight",
            Mode::Glide => "Glide",
        };
        let frame = (
            bird.poses()
                .iter()
                .map(|p| serialize_pose(p, bird.rig().pitch))
                .collect::<Vec<_>>(),
            bird.loads().map(compact),
            compact(bird.velocity().length()),
            cue,
            compact(heading),
            motors,
        );
        if serde_json::to_writer(&mut out, &frame).is_err()
            || writeln!(out).is_err()
            || out.flush().is_err()
        {
            break;
        }
    }
}
