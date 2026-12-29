//! A floating support with all six degrees of freedom. Nothing fixes its
//! height or attitude once it has been placed at the estimated draft.
use super::*;
use crate::swim::{Hydrodynamics, Water};

const LEVEL: i64 = 16;
const X: i32 = 14;
const Z: i32 = 11;
const Y: i32 = 3;
struct Bay;
impl Terrain for Bay {
    fn grid(&self) -> VoxelGrid {
        VoxelGrid::DEFAULT
    }
    fn may_block(&self, lo: V, _: V) -> bool {
        lo.y <= 0.
    }
    fn material(&self, c: Cell) -> Material {
        if c.y < 0 {
            Material::Sand
        } else if c.y < LEVEL {
            Material::Water
        } else {
            Material::Air
        }
    }
}

pub struct FloatingDeck {
    pub scene: Scene,
    pub actor: Handle,
    pub deck: Handle,
    pub platform: Part,
    water: Hydrodynamics,
    motion: SupportMotion,
    rest: Vec<Pose>,
    offset: V,
}
impl FloatingDeck {
    pub fn new(seed: u32) -> Self {
        let rig = humanoid::rig(seed);
        let s = rig.pitch;
        let mut cells = vec![];
        for z in -Z..=Z {
            for y in 0..Y {
                for x in -X..=X {
                    let rgb = if (x.abs() == X - 1 || z.abs() == Z - 1) && y == Y - 1 {
                        0xffcf62
                    } else if y == 0 || z.rem_euclid(4) == 1 {
                        0x613726
                    } else if x.abs() == X - 2 && z.rem_euclid(4) == 3 {
                        0x473748
                    } else {
                        [0xc87e49, 0xb56b40, 0xe49a60][((z + Z) / 4) as usize % 3]
                    };
                    cells.push(Block {
                        center: V::new(x as f64, y as f64 - 1., z as f64) * s,
                        rgb,
                    });
                }
            }
        }
        let platform = Part {
            name: "Cedar raft".into(),
            cells,
            density: 405.,
        };
        let mut scene = Scene::default();
        let area = f64::from((2 * X + 1) * (2 * Z + 1)) * s * s;
        let mass = platform.mass(s) + rig.parts().map(|p| p.mass(s)).sum::<f64>();
        let draft = mass / (Water::default().density * area);
        let surface = LEVEL as f64 * s + Y as f64 * s - draft;
        let deck = scene
            .insert_chain(
                s,
                std::slice::from_ref(&platform),
                &[Pose {
                    at: V::Y * (surface - Y as f64 * s * 0.5),
                    orientation: Q::IDENTITY,
                }],
            )
            .unwrap();
        let mut rest = Animal::new(rig.clone(), V::Y * (rig.clearance + surface))
            .unwrap()
            .poses();
        // Keep the hands away from the hip and thigh while the deck
        // rocks. The shoulder reach follows the individual's arm span.
        let mut start = 1 + 3 * rig.limbs.len();
        for chain in &rig.chains {
            let end = start + chain.links.len();
            if chain.motion == ChainMotion::ArmSwing {
                let side = chain.socket.z.signum();
                let reach: f64 = chain.links.iter().map(|(_, r)| r.length()).sum();
                let tip = rest[0].point(chain.socket) + V::new(0.24, -0.46, 0.78 * side) * reach;
                climb::reach(
                    chain,
                    rest[0],
                    tip,
                    V::new(-1., -0.5, 0.),
                    &mut rest[start..end],
                );
            }
            start = end;
        }
        let actor = scene.insert(&rig, &rest).unwrap();
        let mut water = Hydrodynamics::default();
        water.register(&scene, deck, V::splat(1.2)).unwrap();
        water.register(&scene, actor, V::ONE).unwrap();
        let mut motion = SupportMotion::default();
        motion.observe(&scene, deck.part(0));
        let offset = V::X * (scene.center(actor).x - rest[3].at.x);
        Self {
            scene,
            actor,
            deck,
            platform,
            water,
            motion,
            rest,
            offset,
        }
    }
    pub fn step(&mut self, current: V) {
        self.water.apply(
            &mut self.scene,
            &Bay,
            Water {
                current,
                ..Water::default()
            },
        );
        self.scene.follow(self.actor, &self.rest, 185.);
        balance_moving(
            &mut self.scene,
            self.actor,
            &[3, 6],
            self.offset,
            None,
            &self.motion,
        );
        self.scene.step(&Bay);
        self.motion.observe(&self.scene, self.deck.part(0));
    }
    pub fn motion(&self) -> &SupportMotion {
        &self.motion
    }
    pub fn support(&self) -> [f64; 2] {
        [3, 6].map(|k| self.scene.load(self.actor.part(k)).y)
    }
    pub fn deck_pose(&self) -> Pose {
        self.scene.pose(self.deck.part(0))
    }
    pub fn poses(&self) -> Vec<Pose> {
        self.scene.poses(self.actor)
    }
}

fn flow(tick: usize) -> V {
    if tick < 96 {
        V::ZERO
    } else if tick < 760 {
        V::X * 0.92
    } else {
        V::new(-0.41, 0., 0.31)
    }
}
/// Stand on a moving deck. The only prescribed input is water velocity.
pub fn drift_demo(seed: u32) -> (Part, Vec<Pose>, Vec<Sample>) {
    let mut deck = FloatingDeck::new(seed);
    let mut boards = vec![];
    let mut frames = vec![];
    for frame in 0..165 {
        for sub in 0..8 {
            deck.step(flow(frame * 8 + sub));
        }
        boards.push(deck.deck_pose());
        frames.push(Sample {
            poses: deck.poses(),
            loads: deck.support().to_vec(),
            speed: deck.scene.center_velocity(deck.deck).length(),
            cue: match frame {
                0..=11 => "Still water",
                12..=94 => "Following current",
                _ => "Flow reversal",
            },
        });
    }
    (deck.platform, boards, frames)
}

#[test]
fn mobile_support_is_loaded_and_carries_a_passenger() {
    for seed in [68, 0, 179, 12, 8, 71, 73, 102, 1234] {
        let mut deck = FloatingDeck::new(seed);
        let mut top = 0f64;
        let mut minimum = 1f64;
        let mut reaction = 0.;
        let mut traveled = 0f64;
        let mut drift = 0f64;
        let weight = deck.scene.mass(deck.actor) * frontier_physics::GRAVITY as f64;
        for t in 0..1320 {
            deck.step(flow(t));
            let base = deck.deck_pose();
            let trunk = deck.scene.pose(deck.actor.part(0));
            minimum = minimum.min((trunk.orientation * V::Y).y);
            top = top.max(base.at.y);
            drift = drift.max((trunk.at - base.at).with_y(0.).length());
            traveled = traveled.max(base.at.x);
            reaction += deck.support().iter().sum::<f64>() / 1320.;
        }
        let end = deck.scene.center_velocity(deck.deck);
        assert!(
            minimum > 0.90
                && traveled > 0.75
                && drift < 0.19
                && end.x < 0.1
                && (reaction / weight - 1.).abs() < 0.04
                && (top - 1.).abs() < 0.08,
            "{seed} dot {minimum:.3} travel {traveled:.3} drift {drift:.3} end {end:.3} support {reaction:.2}/{weight:.2}, height {top:.3}"
        );
    }
}
#[test]
fn measured_motion_follows_the_solved_deck_through_reversal() {
    let mut deck = FloatingDeck::new(68);
    let id = deck.deck.part(0);
    let local = V::new(0.55, 0.09375, -0.4);
    let mut old = V::ZERO;
    let mut first = V::ZERO;
    let mut second = V::ZERO;
    for i in 0..360 {
        deck.step(if i < 180 { V::X * 0.92 } else { -V::X * 0.92 });
        let at = deck.deck_pose().point(local);
        let current = deck.scene.point_velocity(id, at);
        let observed = deck.motion().sample(at).unwrap();
        assert!(observed.velocity.distance(current) < 1e-11);
        assert!(observed.raw_acceleration.distance((current - old) / TICK) < 1e-9);
        old = current;
        if i == 179 {
            first = deck
                .motion()
                .sample(deck.deck_pose().at)
                .unwrap()
                .acceleration;
        }
        if i == 359 {
            second = deck
                .motion()
                .sample(deck.deck_pose().at)
                .unwrap()
                .acceleration;
        }
    }
    assert!(
        first.x > 0. && second.x < 0.,
        "accelerations {first} and {second}"
    );
}
