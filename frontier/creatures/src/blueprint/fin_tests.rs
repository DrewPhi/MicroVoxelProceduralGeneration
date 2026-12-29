use super::{Blueprint, Controller, S, V};
use crate::{
    swim::{Pond, Swimmer},
    Drive, Q,
};
use std::collections::BTreeSet;

const TROUT: &str = include_str!("../../examples/trout.json");

#[test]
fn reject_reversed_strokes_and_double_counted_volume() {
    use serde_json::json;
    let source: serde_json::Value = serde_json::from_str(TROUT).unwrap();
    let build =
        |spec: &serde_json::Value| Blueprint::parse(&spec.to_string()).unwrap().build(68, S);
    let mut reversed = source.clone();
    reversed["chains"].as_array_mut().unwrap().swap(1, 2);
    assert!(build(&reversed).is_err());
    let mut inward = source.clone();
    inward["chains"][1]["links"][0]["offset"] = json!([0, 7, 1.5]);
    assert!(build(&inward).is_err());
    let mut forwards = source.clone();
    forwards["chains"][0]["links"][2]["offset"] = json!([4, 7, 0]);
    assert!(build(&forwards).is_err());
    // The innermost fin cell normally just touches the trunk. Move
    // inwards by a whole cell or by a quarter cell, retaining correct
    // winding and signs in both cases.
    for z in [-0.5, -1.25] {
        let mut overlapping = source.clone();
        overlapping["chains"][1]["socket"] = json!([2, -1, z]);
        assert!(build(&overlapping).unwrap_err().contains("overlapping"));
    }
    // A little sweep along X is legitimate. Neither the swimmer's
    // position nor its heading should enter the hydrostatic check.
    let mut swept = source;
    swept["chains"][1]["links"][0]["offset"] = json!([-0.25, 0, -1.5]);
    let at = V::new(-10520., 1., 34050.);
    let fish = Swimmer::new(build(&swept).unwrap(), at)
        .unwrap()
        .facing(2.1);
    assert!(fish.body().at.distance(at) < 1e-9);
}

#[test]
fn seeded_trout_form_one_connected_hull_and_float_without_motors() {
    let species = Blueprint::parse(TROUT).unwrap();
    assert_eq!(species.controller(), Controller::Swim);
    let mut counts = BTreeSet::new();
    for seed in (0..32).chain([u32::MAX]) {
        let rig = species.build(seed, S).unwrap();
        let mut fish = Swimmer::new(rig, V::Y).unwrap();
        // Each unit of displaced water is owned by exactly one part.
        let mut cells = BTreeSet::new();
        for (part, pose) in fish.rig().parts().zip(fish.poses()) {
            for b in &part.cells {
                let q = (pose.point(b.center) - V::Y) / S;
                assert!(q.distance(q.round()) < 1e-9);
                assert!(
                    cells.insert(q.round().as_ivec3().to_array()),
                    "seed {seed}: duplicate at {q}"
                );
            }
        }
        counts.insert(cells.len());
        assert!((fish.mass() - 1000. * S.powi(3) * cells.len() as f64).abs() < 1e-9);
        let mut front = vec![cells.pop_first().unwrap()];
        while let Some(p) = front.pop() {
            for axis in 0..3 {
                for sign in [-1, 1] {
                    let mut next = p;
                    next[axis] += sign;
                    if cells.remove(&next) {
                        front.push(next);
                    }
                }
            }
        }
        assert!(cells.is_empty(), "seed {seed}: detached cells at {cells:?}");
        let start = fish.center();
        for _ in 0..48 {
            fish.step(
                &Pond,
                Drive {
                    enabled: false,
                    ..Drive::default()
                },
            );
        }
        assert!((1. - fish.wet()).abs() < 1e-9);
        assert!(fish.center().distance(start) < 1e-9 && fish.velocity().length() < 1e-9);
    }
    assert!(counts.len() > 1, "growth must vary a trout's displacement");

    // A heavier tail changes the load without changing displaced volume.
    // Before drag develops, its excess weight is the only net force.
    let mut spec: serde_json::Value = serde_json::from_str(TROUT).unwrap();
    spec["chains"][0]["links"][2]["density"] = 1200.into();
    let heavy = Blueprint::parse(&spec.to_string())
        .unwrap()
        .build(68, S)
        .unwrap();
    let excess = 200. * S.powi(3) * heavy.chains[0].links[2].0.cells.len() as f64;
    let mut fish = Swimmer::new(heavy, V::Y).unwrap();
    fish.step(
        &Pond,
        Drive {
            enabled: false,
            ..Drive::default()
        },
    );
    let expected = -excess * frontier_physics::GRAVITY as f64 * crate::TICK;
    assert!((fish.velocity().y * fish.mass() - expected).abs() < 1e-10);
}

#[test]
fn caudal_propulsion_moves_forward_at_constant_depth() {
    let species = Blueprint::parse(TROUT).unwrap();
    for seed in [0, 68, u32::MAX] {
        let mut fish = Swimmer::new(species.build(seed, S).unwrap(), V::Y).unwrap();
        let start = fish.center();
        let mut wake = V::ZERO;
        let mut tail = 0.;
        let mut deviation = 0_f64;
        let drive = Drive {
            velocity: V::X * 0.88,
            ..Drive::default()
        };
        for _ in 0..960 {
            fish.step_with_reactions(&Pond, drive, |r| {
                wake += r.dynamic;
                if r.part == 3 {
                    tail -= r.dynamic.x;
                }
            });
            deviation = deviation.max((fish.center().y - start.y).abs());
            assert!(fish.wet() > 0.99 && fish.velocity().length() < 2.);
        }
        let delta = fish.center() - start;
        assert!(
            delta.x > 1.9 && delta.z.abs() < 0.25 && deviation < 0.14,
            "seed {seed}: {delta:?}, depth drift {deviation}"
        );
        assert!(tail > 0.1, "seed {seed}: tail impulse {tail}");
        // In a quiet pond gravity and hydrostatics supply no horizontal impulse.
        assert!((fish.velocity() * fish.mass() + wake).with_y(0.).length() < 1e-7);
    }
}

#[test]
fn paired_fins_recover_from_a_dive_and_turn() {
    let rig = Blueprint::parse(TROUT).unwrap().build(68, S).unwrap();
    // The aquarium study must use the model's own first hinge length.
    // The default koi and this trout have different tail proportions.
    let current = crate::swim::demo_rig(&rig, 2);
    let tail = &rig.chains[0];
    assert_eq!(current.len(), 150);
    for sample in &current {
        let pivot = sample.poses[0].point(tail.socket);
        let length = sample.poses[1].at.distance(pivot);
        assert!((length - tail.links[0].1.length()).abs() < 1e-9);
    }
    assert!(current[44].poses[0].at.z > 0.1 && current[149].poses[0].at.z < -0.35);
    let mut fish = Swimmer::new(rig, V::Y * 1.3).unwrap();
    let start = fish.center();
    let mut fins = [0.; 2];
    let mut dive = V::ZERO;
    for step in 0..1080 {
        let (heading, vertical) = if step < 480 {
            (0., -0.32)
        } else {
            (0.75, 0.35)
        };
        let direction = Q::from_rotation_y(heading) * V::X;
        let drive = Drive {
            heading,
            velocity: direction * 0.70 + V::Y * vertical,
            gaze: direction,
            ..Drive::default()
        };
        fish.step_with_reactions(&Pond, drive, |r| {
            if r.part >= 4 {
                fins[r.part - 4] += r.dynamic.length();
            }
        });
        if step == 479 {
            dive = fish.center();
        }
    }
    let end = fish.center();
    assert!(
        dive.y < start.y - 0.25 && end.y > dive.y + 0.45 && end.z < dive.z - 0.35,
        "{start:?} -> {dive:?} -> {end:?}"
    );
    assert!(fins.iter().all(|&i| i > 0.1) && (fish.body().orientation * V::Y).y > 0.75);
}
