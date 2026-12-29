use super::*;
use crate::{Drive, Rig, VoxelGrid, Q};

/// Procedural steps down into and back out of a crossable flooded cut.
/// Every contact including the landings on both banks uses real cells.
struct Crossing {
    half: i64,
    run: i64,
}
impl Terrain for Crossing {
    fn grid(&self) -> VoxelGrid {
        VoxelGrid::DEFAULT
    }
    fn material(&self, c: Cell) -> Material {
        let floor = -((self.half - c.x.max(-1 - c.x)).max(0) / self.run);
        if c.y < floor {
            Material::Sand
        } else if c.y < 0 {
            Material::Water
        } else {
            Material::Air
        }
    }
}
fn traverse(name: &str, seed: u32, rig: Rig, run: i64, half: i64) {
    let channel = Crossing { half, run };
    let edge = half as f64 * channel.grid().size_m();
    let begin = V::new(-edge - 0.65, rig.clearance + 0.001, 0.);
    let mut a = Paddler::new(rig, begin).unwrap();
    let forward = Drive {
        velocity: V::X * 0.55,
        ..Drive::default()
    };
    let mut swim = 0;
    let mut switched = 0;
    let mut wet = false;
    let mut emerged = false;
    let mut kicks = 0;
    let mut low = 1_f64;
    let mut fastest = 0_f64;
    for _ in 0..(7. + 2. * (2. * edge + 1.25) / forward.velocity.x).max(19.) as i64 * 240 {
        a.step(&channel, forward);
        let body = a.animal().body();
        let upright = (body.orientation * V::Y).y;
        let speed = a.animal().velocity().length();
        low = low.min(upright);
        fastest = fastest.max(speed);
        if a.swimming() != wet {
            switched += 1;
            wet = a.swimming();
        }
        if wet {
            swim += usize::from(a.animal().feet().iter().all(|f| f.load == 0.));
            kicks = a.strokes();
        }
        if body.at.x > edge + 0.6
            && a.displaced_mass() == 0.
            && a.animal().feet().iter().any(|f| f.load > 0.)
        {
            emerged = true;
            break;
        }
    }
    assert!(emerged && swim > 48 && kicks >= 2 && switched <= 4 && low>0.65 && fastest<3., "{name} {seed} ended {:?} swim={swim} kicks={kicks} switches={switched} lowest upright={low} top speed={fastest}", a.animal().body());
}
#[test]
fn medium_fox() {
    traverse("fox", 68, crate::fox(68), 2, 21);
}
#[test]
fn small_fox() {
    traverse("fox", 0, crate::fox(0), 2, 21);
}
#[test]
fn tall_fox() {
    traverse("fox", 179, crate::fox(179), 2, 21);
}
#[test]
fn short_legs() {
    traverse("meerkat", 68, crate::meerkat::rig(68), 2, 19);
}
#[test]
fn long_legs() {
    traverse("deer", 68, crate::deer(68), 2, 32);
}
#[test]
fn wet_turn() {
    let mut a = Paddler::new(crate::fox(68), V::Y * 2.05).unwrap();
    let target = Q::from_rotation_y(std::f64::consts::PI) * V::X;
    for i in 0..2400 {
        let heading = if i < 240 { 0. } else { std::f64::consts::PI };
        a.step(
            &Pond,
            Drive {
                heading,
                velocity: Q::from_rotation_y(heading) * V::X * 0.5,
                ..Drive::default()
            },
        );
    }
    assert!(
        (a.animal().body().orientation * V::X).dot(target) > 0.85
            && a.animal().velocity().dot(target) > 0.06
    );
}
#[test]
fn automatic_waypoint_crosses() {
    use crate::{population::Population, Animal};
    let terrain = Crossing { half: 21, run: 2 };
    let mut p = Population::new(68);
    let rig = crate::fox(68);
    let at = V::new(-2., rig.clearance, 0.);
    p.insert(3, Animal::new(rig, at).unwrap()).unwrap();
    p.set_goal(3, Some(V::X * 2.4)).unwrap();
    let mut wet = false;
    for _ in 0..4800 {
        p.step_amphibious(&terrain, None, |_, _| V::ZERO, |_, _| {});
        wet |= p.swimming(3);
        let a = p.animals().next().unwrap().1;
        if wet && !p.swimming(3) && a.body().at.x > 2. && a.body().at.z.abs() < 0.45 {
            return;
        }
    }
    panic!("goal {:?} swim={wet}", p.animals().next().unwrap().1.body());
}
#[test]
fn wider_crossing() {
    traverse(
        "broad",
        crate::individual_seed(68, 1),
        crate::fox(crate::individual_seed(68, 1)),
        3,
        31,
    );
}
#[test]
fn tall_deer() {
    traverse("deer", 179, crate::deer(179), 2, 32);
}
#[test]
fn many_legs() {
    traverse("spider", 68, crate::spider(68), 2, 21);
}
#[test]
fn earth_fox_stays_on_course_from_the_known_shore() {
    struct Bank;
    impl Terrain for Bank {
        fn grid(&self) -> VoxelGrid {
            VoxelGrid::DEFAULT
        }
        fn material(&self, c: Cell) -> Material {
            if c.y < shore_height(c.x) {
                Material::Sand
            } else if c.y < 16 {
                Material::Water
            } else {
                Material::Air
            }
        }
    }
    let rig = crate::fox(crate::individual_seed(68, 1));
    let at = V::new(-0.75, 1. + rig.clearance + 0.1 * rig.pitch, 3.45);
    let mut a = Paddler::new(rig, at).unwrap();
    for _ in 0..3120 {
        a.step(
            &Bank,
            Drive {
                velocity: V::X * 0.55,
                ..Drive::default()
            },
        );
        if a.animal().body().at.x > 2.05 && a.swimming() {
            return;
        }
    }
    panic!("earth stalled {:?}", a.animal().body());
}
#[test]
fn long_and_splayed_legs_stay_upright_in_deep_water() {
    for (name, rig) in [("deer", crate::deer(68)), ("spider", crate::spider(68))] {
        let mut a = Paddler::new(rig, V::Y * 2.05).unwrap();
        let mut low = 1f64;
        for _ in 0..1440 {
            a.step(
                &Pond,
                Drive {
                    velocity: V::X * 0.55,
                    ..Drive::default()
                },
            );
            let upright = (a.animal().body().orientation * V::Y).y;
            low = low.min(upright);
        }
        assert!(
            low > 0.7 && a.animal().body().at.x > 0.5,
            "{name} low={low}"
        );
    }
}
#[test]
fn same_bank_return() {
    for seed in [0, 68] {
        let rig = crate::fox(seed);
        let bank = Crossing { half: 80, run: 2 };
        let edge = 80. * bank.grid().size_m();
        let at = V::new(-edge - 0.65, rig.clearance + 0.001, 0.);
        let mut a = Paddler::new(rig, at).unwrap();
        let mut turn = false;
        let mut low = 1_f64;
        let mut landed = false;
        for _ in 0..30 * 240 {
            let heading = if turn { std::f64::consts::PI } else { 0. };
            let course = Q::from_rotation_y(heading) * V::X;
            a.step(
                &bank,
                Drive {
                    velocity: course * 0.55,
                    heading,
                    gaze: course,
                    ..Drive::default()
                },
            );
            let pose = a.animal().body();
            low = low.min((pose.orientation * V::Y).y);
            turn |= pose.at.x > 1.6 - edge && a.swimming();
            if turn
                && pose.at.x < at.x - 0.3
                && a.displaced_mass() == 0.
                && a.animal().feet().iter().any(|f| f.load > 0.)
            {
                landed = true;
                break;
            }
        }
        assert!(
            landed && low > 0.65,
            "seed {seed} landed={landed} low={low}"
        );
    }
}

#[test]
fn humanoid_crosses() {
    traverse("biped", 68, crate::humanoid::rig(68), 4, 104);
}
#[test]
fn net_propulsion_equals_the_opposite_wake_even_during_a_turn() {
    use crate::TICK;
    let mut a = Paddler::new(crate::fox(68), V::Y * 2.07).unwrap();
    let linear = |a: &crate::Animal| {
        a.velocity() * a.base_mass()
            + a.feet()
                .iter()
                .zip(&a.rig().limbs)
                .map(|(f, l)| f.velocity * l.pieces[2].mass(a.rig().pitch))
                .sum::<V>()
    };
    for i in 0..1200 {
        let heading = (i as f64 * TICK * 0.5).min(1.6);
        let course = Q::from_rotation_y(heading) * V::X;
        let initial = linear(a.animal());
        let mut reaction = V::ZERO;
        a.step_with_reactions(
            &Pond,
            Drive {
                velocity: course * 0.55,
                heading,
                gaze: course,
                ..Drive::default()
            },
            |r| reaction += r.impulse(),
        );
        let residual = linear(a.animal()) - initial
            + reaction
            + V::Y * (a.animal().mass() * TICK * frontier_physics::GRAVITY as f64);
        assert!(
            residual.length() < 1e-10,
            "tick {i} unbalanced impulse {residual:?}"
        );
    }
}

#[test]
fn mid_swim_leg_loss_rebuilds_submerged_material_indices() {
    use crate::{population::Population, Animal};
    let mut p = Population::new(33);
    p.insert(1, Animal::new(crate::fox(18), V::Y * 2.1).unwrap())
        .unwrap();
    for t in 0..480 {
        if t == 120 {
            p.animal_mut(1).unwrap().detach_leg(2).unwrap();
        }
        let parts = p.animals().next().unwrap().1.rig().parts().count();
        p.step_amphibious(&Pond, None, |_, _| V::ZERO, |_, r| assert!(r.part < parts));
        let a = p.animals().next().unwrap().1;
        assert!(a.body().orientation.is_normalized() && a.velocity().length() < 2.);
    }
    assert!(p.swimming(1));
}
#[test]
fn unsupported_biped() {
    tread("biped", crate::humanoid::rig(68), 1.7);
}
fn tread(name: &str, rig: Rig, y: f64) {
    let mut a = Paddler::new(rig, V::Y * y).unwrap();
    let mut low = 1_f64;
    for _ in 0..1440 {
        a.step(
            &Pond,
            Drive {
                velocity: V::X * 0.55,
                ..Drive::default()
            },
        );
        let up = (a.animal().body().orientation * V::Y).y;
        low = low.min(up);
    }
    let foot = a.animal().body().at.y - a.animal().rig().clearance;
    let support = Shoreline::new(a.animal().rig(), Pond.grid()).advance(
        &Pond,
        Cell {
            x: 0,
            y: (foot / Pond.grid().size_m()).round() as i64,
            z: 0,
        },
    );
    assert!(
        support.is_some_and(|s| s.floating
            && (s.cell.y as f64 * Pond.grid().size_m() - foot).abs() <= a.animal().rig().lift),
        "{name} virtual foot {foot} got {support:?}"
    );
    assert!(
        a.swimming() && a.strokes() >= 2 && low > 0.67 && a.animal().body().at.x > 0.45,
        "{name} low={low} at {:?}, kicks={}",
        a.animal().body(),
        a.strokes()
    );
}
#[test]
fn six_legs() {
    use crate::blueprint::{Blueprint, BEETLE};
    let rig = Blueprint::parse(BEETLE).unwrap().build(68, 0.0625).unwrap();
    traverse("beetle", 68, rig, 2, 20);
}
#[test]
fn one_order_crosses_a_player_built_thin_inlet() {
    use crate::route::{Journey, Progress, Search, State};
    use frontier_world::World;
    let mut world = World::empty(68);
    let columns = || (-56..=56).flat_map(|x| (16..=94).map(move |z| (x, z)));
    world.set_batch(columns().map(|(x, z)| {
        (
            Cell {
                x,
                y: ford_height(x) - 1,
                z,
            },
            Material::Sand,
        )
    }));
    world.set_fluid_occupancy(
        columns().flat_map(|(x, z)| (ford_height(x)..16).map(move |y| (Cell { x, y, z }, true))),
    );
    let rig = crate::fox(crate::individual_seed(68, 1));
    let at = V::new(-2., 1. + rig.clearance + 0.1 * rig.pitch, 3.45);
    let end = V::new(2.25 + 0.5 * rig.pitch, 1., 3.46875);
    let mut search = Search::crossing(&world, &rig, at - V::Y * rig.clearance, end).unwrap();
    assert_eq!(
        search.advance(&world, 8000),
        State::Ready,
        "expanded {}",
        search.expanded()
    );
    let mut p = Paddler::new(rig, at).unwrap();
    let mut job = Journey::crossing(end);
    let mut wet = false;
    for _ in 0..4800 {
        let drive = job.tick(&world, p.animal(), 4);
        p.step(&world, drive);
        wet |= p.swimming();
        if job.status() == Progress::Arrived {
            break;
        }
    }
    assert!(
        wet && !p.swimming() && job.status() == Progress::Arrived,
        "status {:?} at {:?}",
        job.status(),
        p.animal().body()
    );
}
fn river_walker() -> Rig {
    crate::blueprint::Blueprint::parse(
        r##"{
        "version":1, "name":"River walker", "density":435,
        "clearance":5.9, "stride":2.5, "lift":1.45, "swing_seconds":0.17,
        "palette":{"body":["#67421e","#995542"]},
        "body":[{"center":[0,1,0],"radii":[1.8,3.1,2.4],"paint":"body"}],
        "legs":[{"pair":true,"socket":[0,0,1.6],"foot":[0,1.65],
            "pole":[1,0,0],"lengths":[3,3],"group":0,"paint":["body","body","body"]}]
    }"##,
    )
    .unwrap()
    .build(68, 0.0625)
    .unwrap()
}
#[test]
fn blueprint_biped() {
    tread("json", river_walker(), 1.98);
}
#[test]
fn river_walker_crosses() {
    traverse("walker", 68, river_ballast(), 4, 39);
}
#[test]
fn second_humanoid_treads_water() {
    tread("short", crate::humanoid::rig(0), 1.7);
}
#[test]
fn third_humanoid_treads_water() {
    tread("tall", crate::humanoid::rig(179), 1.7);
}
fn river_ballast() -> Rig {
    crate::blueprint::Blueprint::parse(r##"{
        "version":1, "name":"River guide", "density":435,
        "clearance":5.9, "stride":2.5, "lift":1.45, "swing_seconds":0.17,
        "palette":{"body":["#67421e","#995542"]},
        "body":[{"center":[0,0,0],"radii":[3.2,2.4,2.8],"paint":"body"}],
        "legs":[{"pair":true,"socket":[0,0,1.6],"foot":[0,1.65],
            "pole":[1,0,0],"lengths":[3,3],"group":0,"paint":["body","body","body"],
            "density":[640,1100,190],"boot":[{"center":[0,0,0],"radii":[1.5,0.5,1.5],"paint":"body"}]}]
    }"##).unwrap().build(68,0.0625).unwrap()
}

#[test]
fn second_humanoid_crosses() {
    traverse("biped", 0, crate::humanoid::rig(0), 4, 104);
}
#[test]
fn third_humanoid_crosses() {
    traverse("biped", 179, crate::humanoid::rig(179), 4, 104);
}

#[test]
fn a_tall_swimmer_can_brush_the_bed_and_keep_kicking() {
    traverse("biped", 42, crate::humanoid::rig(42), 4, 104);
}
#[test]
fn a_wader_can_right_itself_in_ankle_deep_water() {
    struct Puddle;
    impl Terrain for Puddle {
        fn grid(&self) -> VoxelGrid {
            VoxelGrid::DEFAULT
        }
        fn material(&self, c: Cell) -> Material {
            if c.y < 0 {
                Material::Sand
            } else if c.y == 0 {
                Material::Water
            } else {
                Material::Air
            }
        }
    }
    let fallen = crate::Animal::fallen(
        crate::fox(68),
        V::ZERO,
        Q::from_rotation_x(std::f64::consts::FRAC_PI_2),
    )
    .unwrap();
    let mut p = Paddler::from_animal(fallen).unwrap();
    let mut braced = false;
    for _ in 0..1200 {
        p.step(&Puddle, Drive::default());
        braced |= p.animal().recovering() && p.displaced_mass() > 0.;
    }
    let up = (p.animal().body().orientation * V::Y).y;
    assert!(
        braced && up > 0.9 && !p.animal().recovering(),
        "{braced} up={up}"
    );
}
