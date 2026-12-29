//! Interactive koi in the same 32-cell-deep water as the recorded studies.
//! Requests share the bird's input tuple, with rise, coast and dive keys.
use super::{compact, serialize_pose};
use frontier_creatures::{
    swim::{self, Pond, Swimmer},
    Drive, TICK,
};
use glam::{DQuat as Q, DVec3 as V};
use std::io::{self, BufRead, Write};

type Input = (u32, f64, f64, f64, bool, bool, bool, bool, bool);

pub(super) fn play(seed: u32) {
    let spawn = || Swimmer::new(swim::rig(seed), V::Y).unwrap();
    let mut fish = spawn();
    let (mut heading, mut rate, mut speed, mut rise) = (0., 0., 0., 0.);
    let mut motors = true;
    let mut pushed = 0_u32;
    let mut out = io::stdout().lock();
    let mut poses = vec![];
    for line in io::stdin().lock().lines() {
        let Ok(line) = line else { break };
        let (ticks, forward, turn, shove, enabled, reset, up, coast, down) =
            serde_json::from_str::<Input>(&line)
                .unwrap_or((0, 0., 0., 0., motors, false, false, false, false));
        motors = enabled;
        if reset {
            fish = spawn();
            (heading, rate, speed, rise) = (0., 0., 0., 0.);
            pushed = 0;
        }
        if matches!(shove, 1. | 2. | 3.) {
            let right = Q::from_rotation_y(heading) * V::Z;
            let shoulder = fish.center() + V::Y * 0.05;
            fish.push(shoulder, right * (fish.mass() * 0.85));
            pushed = (0.4 / TICK).round() as u32;
        }
        let active = motors && !coast;
        for _ in 0..ticks.min(24) {
            if active {
                let k = 1. - (-9. * TICK).exp();
                rate += (turn.clamp(-1., 1.) * 1.65 - rate) * k;
                heading += rate * TICK;
                // The tail supplies forward thrust. Releasing the throttle
                // lets drag slow the body. Vertical motion uses the fins.
                speed += (forward.clamp(0., 1.) * 0.95 - speed) * k;
                rise += ((i32::from(up) - i32::from(down)) as f64 * 0.42 - rise) * k;
            } else {
                (rate, speed, rise) = (0., 0., 0.);
            }
            let gaze = Q::from_rotation_y(heading) * V::X;
            fish.step(
                &Pond,
                Drive {
                    velocity: gaze * speed + V::Y * rise,
                    heading,
                    gaze,
                    enabled: active,
                },
            );
            pushed = pushed.saturating_sub(1);
        }
        let cue = if !motors {
            "Motors off"
        } else if pushed > 0 {
            "Lateral push"
        } else if coast {
            "Gliding"
        } else if up != down {
            if up {
                "Rising"
            } else {
                "Diving"
            }
        } else if turn.abs() > 0.01 {
            "Turning"
        } else if forward > 0.01 {
            "Tail strokes"
        } else if fish.velocity().length() > 0.12 {
            "Gliding"
        } else {
            "Hovering"
        };
        fish.poses_into(&mut poses);
        let frame = (
            poses
                .iter()
                .map(|p| serialize_pose(p, fish.rig().pitch))
                .collect::<Vec<_>>(),
            [0_f64; 0],
            compact(fish.velocity().length()),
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
