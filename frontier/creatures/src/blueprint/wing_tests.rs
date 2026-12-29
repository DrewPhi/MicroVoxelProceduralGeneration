use super::{Blueprint, Controller, KINGFISHER, S};
use crate::{
    conure::{demo_rig, Bird, Flight, Mode, Side},
    Cell, Material, Terrain, VoxelGrid, V,
};

struct Bank;
impl Terrain for Bank {
    fn grid(&self) -> VoxelGrid {
        VoxelGrid::DEFAULT
    }
    fn material(&self, c: Cell) -> Material {
        if c.y < 0 {
            Material::Sand
        } else {
            Material::Air
        }
    }
}

fn kingfisher(seed: u32, altitude: f64) -> Bird {
    let model = Blueprint::parse(KINGFISHER).unwrap();
    assert_eq!(model.controller(), Controller::Fly);
    let rig = model.build(seed, S).unwrap();
    let at = V::Y * (rig.clearance + altitude);
    Bird::from_rig(rig, at).unwrap()
}

#[test]
fn lifting_panels_extend_outwards_and_claim_area_only_once() {
    use serde_json::json;
    let mut model: serde_json::Value = serde_json::from_str(KINGFISHER).unwrap();
    let build = |spec: &serde_json::Value| {
        Blueprint::parse(&spec.to_string()).unwrap().build(68, 0.04)
    };
    // The shoulder is on the correct side but the wrist was mirrored.
    // Its area and unsigned span moments alone would still be positive.
    model["chains"][2]["links"][1]["offset"] = json!([0, 0, -5]);
    assert!(build(&model).unwrap_err().contains("outwards"));
    // Swept, partially overlapping panels, including a raised wrist. Both
    // links claim the shared area even when their local Y=0 layers differ.
    for y in [0., 1.] {
        model["chains"][2]["links"][1]["offset"] = json!([-0.25, y, 4.75]);
        assert!(build(&model).unwrap_err().contains("overlapping"));
    }
    // An asymmetric swept panel meeting the inner link at its edge works.
    model["chains"][2]["links"][1]["offset"] = json!([-0.25, 0, 5]);
    let bird = Bird::from_blueprint(build(&model).unwrap(), V::Y).unwrap();
    assert_eq!(bird.wing_area(Side::Right), bird.wing_area(Side::Left));
}

#[test]
fn custom_plumage_is_load_bearing_and_can_launch_from_rest() {
    let mut sizes = std::collections::BTreeSet::new();
    for seed in [0, 1, 4, 13, 68, 179, u32::MAX] {
        let mut bird = kingfisher(seed, 0.);
        let rig = bird.rig();
        sizes.insert(rig.parts().map(|part| part.cells.len()).sum::<usize>());
        let inner = &rig.chains[2].links[0].0;
        let outer = &rig.chains[2].links[1].0;
        assert!(outer.density < inner.density && inner.density < rig.trunk.density);
        let area = bird.wing_area(Side::Left);
        assert_eq!(area, bird.wing_area(Side::Right));
        assert!(area > 0.1);
        for _ in 0..60 {
            bird.step(&Bank, Flight::default());
        }
        assert!(bird.grounded() && bird.power() == 0.);
        let mut work = 0.;
        for t in 0..600 {
            bird.step(
                &Bank,
                Flight {
                    velocity: V::new(5.5, 1.4, 0.),
                    mode: Mode::Flap,
                    ..Flight::default()
                },
            );
            work += bird.power() * crate::TICK;
            if t % 8 == 0 {
                for (part, pose) in bird.rig().parts().zip(bird.poses()) {
                    assert!(
                        part.cells.iter().all(|c| pose.point(c.center).y >= -1e-3),
                        "seed {seed} tick {t} buried {}",
                        part.name
                    );
                }
            }
        }
        let p = bird.body().at;
        assert!(
            !bird.grounded() && work > 0. && p.x > 6. && p.y > 1.5,
            "seed {seed} at {p:?}, {work} J"
        );
    }
    assert!(sizes.len() > 1);
    // The branch in the recorded study must use the submitted model and
    // pitch as well. A pre-generated native conure would start elsewhere.
    let half = Blueprint::parse(KINGFISHER)
        .unwrap()
        .build(68, S * 0.5)
        .unwrap();
    let perch = demo_rig(&half, 2);
    assert_eq!(perch.len(), 150);
    assert!((perch[0].poses[0].at.y - half.clearance - 9. * half.pitch).abs() < 1e-9);
    assert!(perch[59].loads.iter().all(|load| *load > 0.));
    assert_eq!(perch[60].loads, [0., 0.]);
}

#[test]
fn flapping_turns_change_the_velocity_as_well_as_the_gaze() {
    for sign in [-1., 1.] {
        let mut bird = kingfisher(68, 7.);
        bird.push(V::X * 5.5 * bird.mass());
        let heading = std::f64::consts::FRAC_PI_2 * sign;
        let forward = -V::Z * sign;
        let mut bank = 0_f64;
        for _ in 0..720 {
            bird.step(
                &Bank,
                Flight {
                    velocity: forward * 5.5,
                    mode: Mode::Flap,
                    heading,
                    ..Flight::default()
                },
            );
            bank = bank.max((bird.body().orientation * V::Z).y.abs());
            assert!(!bird.grounded());
        }
        let body = bird.body();
        assert!(bank > 0.12 && (body.orientation * V::X).dot(forward) > 0.90);
        assert!(
            body.at.dot(forward) > 6. && bird.velocity().dot(forward) > 3.,
            "{body:?} {:?}",
            bird.velocity()
        );
    }
}

#[test]
fn deployed_wings_carry_the_bird_without_motor_power() {
    let coast = |mode| {
        let mut bird = kingfisher(179, 12.);
        bird.push(V::X * (7. * bird.mass()));
        for _ in 0..240 {
            bird.step(
                &Bank,
                Flight {
                    mode,
                    ..Flight::default()
                },
            );
            assert_eq!(bird.power(), 0.);
            assert!(!bird.grounded());
        }
        bird.body().at
    };
    let glide = coast(Mode::Glide);
    let folded = coast(Mode::Fall);
    assert!(
        glide.x > 4. && glide.y > folded.y + 1.5,
        "glide {glide:?}, folded {folded:?}"
    );
}
