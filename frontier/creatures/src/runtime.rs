//! A single actor driven by game intent. Applications that already group
//! walkers in a Population can continue to use the individual solvers.
use crate::{
    blueprint::{Blueprint, Controller},
    checkpoint::{self, Motion},
    conure::{Bird, Flight, Mode},
    swim::{Paddler, Reaction, Swimmer},
    Drive, Pose, Rig, Terrain, V,
};

/// Velocities in the world frame in metres per second, sampled at the body.
#[derive(Clone, Copy, Debug, Default)]
pub struct Flow {
    pub wind: V,
    pub current: V,
}

/// One authority over the moving parts. The controller can be inspected or
/// taken back by a host for specialized actions, contacts and damage.
pub enum Creature {
    Walker(Box<Paddler>),
    Flyer(Box<Bird>),
    Swimmer(Box<Swimmer>),
}

impl Flight {
    /// Interpret a common drive as a flight command. Negative climb asks
    /// for a landing, releasing the controls in the air asks for a glide.
    pub fn from_drive(d: Drive, wind: V, grounded: bool) -> Self {
        let mode = if !d.enabled {
            Mode::Fall
        } else if d.velocity.y < 0. || (grounded && d.velocity == V::ZERO) {
            Mode::Perch
        } else if d.velocity != V::ZERO {
            Mode::Flap
        } else {
            Mode::Glide
        };
        Self {
            heading: d.heading,
            velocity: d.velocity,
            mode,
            wind,
        }
    }
}

impl Blueprint {
    /// Generate one individual. Supply the same seed and pitch to rebuild
    /// a controller before reading its motion. The origin is the trunk's
    /// reference point in the world, not the position of its feet.
    pub fn spawn(&self, seed: u32, pitch: f64, origin: V) -> Result<Creature, String> {
        Creature::new(self.controller(), self.generate(seed, pitch)?, origin).map_err(String::from)
    }
}

impl Creature {
    pub fn new(kind: Controller, rig: Rig, origin: V) -> Result<Self, &'static str> {
        if !origin.is_finite() {
            return Err("invalid creature origin");
        }
        Ok(match kind {
            Controller::Walk => Self::Walker(Box::new(Paddler::new(rig, origin)?)),
            Controller::Fly => Self::Flyer(Box::new(Bird::from_blueprint(rig, origin)?)),
            Controller::Swim => Self::Swimmer(Box::new(Swimmer::from_blueprint(rig, origin)?)),
        })
    }
    pub fn rig(&self) -> &Rig {
        match self {
            Self::Walker(p) => p.animal().rig(),
            Self::Flyer(b) => b.rig(),
            Self::Swimmer(s) => s.rig(),
        }
    }
    pub fn body(&self) -> Pose {
        match self {
            Self::Walker(p) => p.animal().body(),
            Self::Flyer(b) => b.body(),
            Self::Swimmer(s) => s.body(),
        }
    }
    pub fn velocity(&self) -> V {
        match self {
            Self::Walker(p) => p.animal().velocity(),
            Self::Flyer(b) => b.velocity(),
            Self::Swimmer(s) => s.velocity(),
        }
    }
    /// Reuse caller memory, one transform per Rig::parts() entry.
    pub fn poses_into(&self, out: &mut Vec<Pose>) {
        match self {
            Self::Walker(p) => p.animal().poses_into(out),
            Self::Flyer(b) => b.poses_into(out),
            Self::Swimmer(s) => s.poses_into(out),
        }
    }
    /// World-space impulse at a world position. The reduced flyer only
    /// models the linear part of externally applied impulses.
    pub fn push(&mut self, point: V, impulse: V) {
        match self {
            Self::Walker(p) => p.push(point, impulse),
            Self::Flyer(b) => b.push(impulse),
            Self::Swimmer(s) => s.push(point, impulse),
        }
    }
    /// Advance one 1/240 second tick. For water feedback, collect impulses
    /// with step_with_reactions and apply after all actors have advanced.
    pub fn step(&mut self, terrain: &impl Terrain, drive: Drive, flow: Flow) {
        self.step_with_reactions(terrain, drive, flow, |_| {});
    }
    pub fn step_with_reactions(
        &mut self,
        terrain: &impl Terrain,
        drive: Drive,
        flow: Flow,
        react: impl FnMut(Reaction),
    ) {
        match self {
            Self::Walker(p) => {
                p.set_current(flow.current);
                p.step_with_reactions(terrain, drive, react);
            }
            Self::Flyer(b) => b.step(terrain, Flight::from_drive(drive, flow.wind, b.grounded())),
            Self::Swimmer(s) => {
                s.set_current(flow.current);
                s.step_with_reactions(terrain, drive, react);
            }
        }
    }
    fn tag(&self) -> u8 {
        match self {
            Self::Walker(_) => 1,
            Self::Flyer(_) => 2,
            Self::Swimmer(_) => 3,
        }
    }
}

/// As for all Motion records the host supplies the definition and seed.
/// Restore into a fresh instance and discard it on error.
impl Motion for Creature {
    fn write_motion(&self, out: &mut Vec<u8>) {
        out.push(self.tag());
        match self {
            Self::Walker(p) => p.write_motion(out),
            Self::Flyer(b) => b.write_motion(out),
            Self::Swimmer(s) => s.write_motion(out),
        }
    }
    fn read_motion(&mut self, input: &mut &[u8]) -> checkpoint::Result<()> {
        if checkpoint::take::<u8>(input)? != self.tag() {
            return Err("creature controller changed");
        }
        match self {
            Self::Walker(p) => p.read_motion(input),
            Self::Flyer(b) => b.read_motion(input),
            Self::Swimmer(s) => s.read_motion(input),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        blueprint::{ADDER, BEETLE, KINGFISHER, NEWT, TROUT},
        Cell, Material, VoxelGrid,
    };

    struct Course(bool);
    impl Terrain for Course {
        fn grid(&self) -> VoxelGrid {
            VoxelGrid::DEFAULT
        }
        fn material(&self, c: Cell) -> Material {
            if c.y < 0 {
                Material::Sand
            } else if self.0 && c.y < 32 {
                Material::Water
            } else {
                Material::Air
            }
        }
    }
    fn snapshot(a: &Creature) -> Vec<u8> {
        let mut data = vec![];
        a.write_motion(&mut data);
        data
    }

    #[test]
    fn one_host_loop_for_different_bodies_and_exact_mid_motion_resume() {
        let mut out = Vec::new();
        let flow = Flow {
            wind: V::Z * 0.22,
            current: V::Z * 0.05,
        };
        for (text, at, speed, wet) in [
            (ADDER, 0.5 / 16., 0.41, false),
            (NEWT, 2.8 / 16., 0.36, false),
            (BEETLE, 3.6 / 16., 0.41, false),
            (KINGFISHER, 1.8, 4., false),
            (TROUT, 1., 0.62, true),
        ] {
            let model = Blueprint::parse(text).unwrap();
            let spawn = || model.spawn(68, 0.0625, V::Y * at).unwrap();
            let mut a = spawn();
            let command = Drive {
                velocity: V::X * speed,
                ..Drive::default()
            };
            let mut reactions = 0;
            for _ in 0..240 {
                a.step_with_reactions(&Course(wet), command, flow, |r| {
                    assert!(r.impulse().is_finite());
                    reactions += 1;
                });
            }
            assert_eq!(reactions > 0, wet);
            let p = a.body().at;
            assert!(p.is_finite() && p.x > 0.1, "{} at {p:?}", model.name());
            let v = a.velocity();
            a.push(p, V::Z * 0.01);
            assert!(a.velocity().z > v.z);
            let data = snapshot(&a);
            // A loader need not remember the original spawn point.
            let mut b = model
                .spawn(68, 0.0625, V::new(34567.123, 295.87, -12987.45))
                .unwrap();
            let mut input = data.as_slice();
            b.read_motion(&mut input).unwrap();
            assert!(input.is_empty());
            assert_eq!(snapshot(&b), data);
            for _ in 0..96 {
                a.step(&Course(wet), command, flow);
                b.step(&Course(wet), command, flow);
            }
            assert_eq!(snapshot(&a), snapshot(&b), "{}", model.name());
            a.poses_into(&mut out);
            assert_eq!(out.len(), a.rig().parts().count());
            assert!(out
                .iter()
                .all(|p| p.at.is_finite() && p.orientation.is_normalized()));
            assert!(spawn().read_motion(&mut &data[..data.len() - 1]).is_err());
            let mut invalid = data;
            invalid[0] = 0;
            assert!(spawn().read_motion(&mut invalid.as_slice()).is_err());
        }
    }
}
