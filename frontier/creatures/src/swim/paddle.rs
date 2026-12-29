//! Walking and paddling share the same floating base, paw masses and leg
//! motors. Only water pressure, drag and actual contacts supply external
//! forces. The terrain needn't contain a single continuous water surface.
use super::{Hull, Reaction, Water};
use crate::{Animal, Drive, Pose, Rig, Terrain, Q, TICK, V};

struct Leg {
    goal: V,
    force: V,
}
crate::checkpoint::fields!(Leg, goal, force);
crate::checkpoint::fields!(Paddling, previous, legs, swimming, displaced, strokes);

/// Water-capable wrapper around a reduced walking animal. The controller
/// assumes ventral legs and uses the rig's alternating limb groups.
pub struct Paddler {
    animal: Animal,
    stroke: Paddling,
}

/// Separate state for a population member, who already owns an Animal.
/// Never rebind to a different rig or reuse after a body reconstruction.
pub(crate) struct Paddling {
    hulls: Vec<Hull>,
    previous: Vec<Pose>,
    poses: Vec<Pose>,
    legs: Vec<Leg>,
    water: Water,
    swimming: bool,
    displaced: f64,
    strokes: u64,
}
impl Paddler {
    pub fn new(rig: Rig, at: V) -> Result<Self, &'static str> {
        Self::from_animal(Animal::new(rig, at)?)
    }
    pub fn from_animal(animal: Animal) -> Result<Self, &'static str> {
        Ok(Self {
            stroke: Paddling::new(&animal)?,
            animal,
        })
    }
    pub fn animal(&self) -> &Animal {
        &self.animal
    }
    pub fn into_animal(mut self) -> Animal {
        if self.stroke.swimming {
            self.animal.end_paddling();
        }
        self.animal
    }
    pub fn set_current(&mut self, current: V) {
        self.stroke.water.current = current;
    }
    /// Effective mass of water displaced by the current posture, in kg.
    pub fn displaced_mass(&self) -> f64 {
        self.stroke.displaced
    }
    pub fn swimming(&self) -> bool {
        self.stroke.swimming
    }
    /// Reversals triggered by paw travel, including both diagonal groups.
    pub fn strokes(&self) -> u64 {
        self.stroke.strokes
    }
    pub fn step(&mut self, terrain: &impl Terrain, drive: Drive) {
        self.step_with_reactions(terrain, drive, |_| {});
    }
    pub fn step_with_reactions(
        &mut self,
        terrain: &impl Terrain,
        drive: Drive,
        react: impl FnMut(Reaction),
    ) {
        self.stroke.step(
            &mut self.animal,
            terrain,
            drive,
            self.stroke.water.current,
            react,
        );
    }
}
impl Paddling {
    pub(crate) fn new(animal: &Animal) -> Result<Self, &'static str> {
        let rig = animal.rig();
        if rig.limbs.len() < 2 {
            return Err("expected a walking rig");
        }
        let mut hulls = Vec::new();
        for (i, part) in rig.parts().enumerate() {
            let cd = if i == 0 {
                V::new(0.37, 1.35, 1.1)
            } else if i <= 3 * rig.limbs.len() {
                if i % 3 == 0 {
                    V::new(1.72, 1., 0.98)
                } else {
                    V::new(0.23, 0.52, 0.52)
                }
            } else {
                V::new(0.28, 0.58, 0.56)
            };
            hulls.push(Hull::new(part, rig.pitch, cd)?);
        }
        let previous = animal.poses();
        let legs = rig
            .limbs
            .iter()
            .map(|leg| Leg {
                goal: leg.rest - leg.socket,
                force: V::ZERO,
            })
            .collect();
        Ok(Self {
            hulls,
            previous,
            poses: vec![],
            legs,
            water: Water::default(),
            swimming: false,
            displaced: 0.,
            strokes: 0,
        })
    }
    // A group may release this scratch state once it is dry. Use the
    // same initial stroke group next time, even when retaining allocations.
    pub(crate) fn reset_dry_stroke(&mut self) {
        if self.displaced == 0. {
            self.strokes = 0;
        }
    }

    pub(crate) fn swimming(&self) -> bool {
        self.swimming
    }
    pub(crate) fn step(
        &mut self,
        animal: &mut Animal,
        terrain: &impl Terrain,
        drive: Drive,
        current: V,
        mut react: impl FnMut(Reaction),
    ) {
        self.water.current = current;
        self.load(animal, terrain, &mut react);
        let supported = self.displaced / animal.mass();
        let active = drive.enabled && supported > if self.swimming { 0.43 } else { 0.70 };
        if self.swimming && !active {
            animal.end_paddling();
        }
        if active && !self.swimming {
            let q = animal.body().orientation.inverse();
            for (i, leg) in self.legs.iter_mut().enumerate() {
                leg.goal =
                    q * (animal.feet()[i].at - animal.body().at) - animal.rig().limbs[i].socket;
            }
        }
        self.swimming = active;
        self.paddle(animal, drive);
        animal.step(terrain, drive);
    }
    fn load(
        &mut self,
        animal: &mut Animal,
        terrain: &impl Terrain,
        react: &mut impl FnMut(Reaction),
    ) {
        animal.poses_into(&mut self.poses);
        let root = self.poses[0];
        let mut force = V::ZERO;
        let mut torque = V::ZERO;
        let previous_displaced = self.displaced;
        self.displaced = 0.;
        for (i, part) in animal.rig().parts().enumerate() {
            let pose = self.poses[i];
            let paw = i != 0 && i <= 3 * self.legs.len() && i % 3 == 0;
            let mut h = self.hulls[i];
            // Extend the lower leg during the power phase and fold it
            // during recovery. Upper limbs use the same drag both ways.
            if self.swimming
                && i <= 3 * self.legs.len()
                && i % 3 == 2
                && animal.rig().limbs[i / 3].group % 2 == self.strokes as usize % 2
            {
                h.drag_area.x *= 4.;
                h.drag_area.y *= 1.5;
            }
            let (v, w) = if i == 0 {
                (animal.velocity(), animal.spin())
            } else if paw {
                let k = i / 3 - 1;
                // A paw cupped on the power stroke presents more area than
                // an edge-on return. No explicit forward impulse is added.
                if self.swimming && animal.rig().limbs[k].group % 2 != self.strokes as usize % 2 {
                    h.drag_area.x *= 0.17;
                }
                (animal.feet()[k].velocity, V::ZERO)
            } else if previous_displaced == 0. {
                // No submerged history. Transport the segment with its
                // base, independently of when a broad phase activated it.
                (
                    animal.velocity() + animal.spin().cross(pose.at - root.at),
                    animal.spin(),
                )
            } else {
                let old = self.previous[i];
                // Equivalent q and -q can straddle a bend or yaw wrap.
                // A sign flip must not register as a full turn in one tick.
                let delta = pose.orientation * old.orientation.inverse();
                let shortest = if delta.w < 0. { -delta } else { delta };
                ((pose.at - old.at) / TICK, shortest.to_scaled_axis() / TICK)
            };
            let mut load = h.load(terrain, self.water, part, pose, v, w);
            // A low-density brush or ruff is porous. Displace the tissue,
            // not an airtight balloon around each decorative hair voxel.
            if i != 0 {
                let tissue = (part.density / 740.).min(1.);
                load.volume *= tissue;
                load.first_moment *= tissue;
                load.force *= tissue;
                load.torque *= tissue;
            }
            // Reduced paws integrate a point load with no spin DOF.
            if paw {
                load.torque = V::ZERO;
            }
            if let Some(r) = load.reaction(i, pose.at, self.water) {
                react(r);
            }
            self.displaced += load.volume * self.water.density;
            if paw {
                self.legs[i / 3 - 1].force = load.force;
            } else {
                force += load.force;
                torque += load.torque + (pose.at - root.at).cross(load.force);
            }
        }
        std::mem::swap(&mut self.poses, &mut self.previous);
        if self.displaced > 0. {
            // Wave-making loss at the free surface. Use change of displaced
            // mass as a measure of heave. Ignore changes that would add power,
            // such as newly filled cells around a rising animal.
            let rate = (self.displaced - previous_displaced) / TICK;
            let heave = animal.velocity().y - self.water.current.y;
            if previous_displaced > 0. && rate * heave < 0. {
                let limit = 0.5 * animal.base_mass() * heave.abs() / TICK;
                let loss = (rate * 0.72).clamp(-limit, limit);
                force.y += loss;
                react(Reaction {
                    part: 0,
                    at: root.at,
                    dynamic: -V::Y * (loss * TICK),
                    pressure: V::ZERO,
                    couple: V::ZERO,
                });
            }
            animal.water_load(force, torque);
        }
    }
    fn paddle(&mut self, animal: &mut Animal, drive: Drive) {
        let pose = animal.body();
        let spine = pose.orientation * V::X;
        let heading = Q::from_rotation_y(drive.heading) * V::X;
        let speed = (animal.velocity() - self.water.current).dot(spine);
        let requested = (drive.velocity - self.water.current).dot(heading).max(0.);
        let turn = (spine.cross(heading).y * 1.65 - animal.spin().y * 0.42).clamp(-1., 1.);
        let effort = if requested < 0.01 {
            turn.abs() * 0.45
        } else {
            (requested + 1.5 * (requested - speed)).clamp(0.2, 1.)
        };
        let mut travel = 0.;
        for (i, leg) in self.legs.iter_mut().enumerate() {
            let mut target = None;
            if self.swimming {
                let limb = &animal.rig().limbs[i];
                let hip = pose.point(limb.socket);
                let relative = animal.feet()[i].at - hip;
                let length = limb.max_length();
                let power = limb.group % 2 == self.strokes as usize % 2;
                let sign = if power { -1. } else { 1. };
                let side = limb.socket.z.signum();
                let stride = length * 0.34;
                travel += relative.dot(spine) * sign / stride;
                let goal = if effort < 0.05 {
                    V::new(0., -0.69, 0.16 * side) * length
                } else {
                    V::new(
                        sign * stride,
                        -length * if power { 0.84 } else { 0.53 },
                        0.16 * length * side,
                    )
                };
                let rate = 0.54 + 1.72 * effort * (1. + 0.45 * turn * side);
                leg.goal += (goal - leg.goal).clamp_length_max(TICK * rate);
                target = Some(hip + pose.orientation * leg.goal);
            }
            animal.wet_foot(i, leg.force, target);
        }
        if self.swimming && effort >= 0.05 && travel > 0.68 * self.legs.len() as f64 {
            self.strokes += 1;
        }
    }
}
/// Shallow native-cell steps continue under the surface of the test pool.
pub fn shore_height(x: i64) -> i64 {
    16 - (x.max(0) / 2).min(16)
}
struct Inlet;
impl Terrain for Inlet {
    fn grid(&self) -> crate::VoxelGrid {
        crate::VoxelGrid::DEFAULT
    }
    fn may_block(&self, lo: V, _hi: V) -> bool {
        lo.y <= 16. * self.grid().size_m()
    }
    fn material(&self, c: crate::Cell) -> crate::Material {
        if c.y < shore_height(c.x) {
            crate::Material::Sand
        } else if c.y < 16 {
            crate::Material::Water
        } else {
            crate::Material::Air
        }
    }
}
/// The fox receives a constant velocity request throughout the study.
/// There is no explicit timer for the transition to swimming.
pub fn shore_demo(seed: u32) -> Vec<crate::Sample> {
    let rig = crate::fox(seed);
    let at = V::new(-0.75, 1. + rig.clearance, 0.);
    let mut a = Paddler::new(rig, at).unwrap();
    let command = Drive {
        velocity: V::X * 0.55,
        ..Drive::default()
    };
    let mut out = Vec::with_capacity(240);
    for _ in 0..240 {
        for _ in 0..8 {
            a.step(&Inlet, command);
        }
        out.push(crate::Sample {
            poses: a.animal().poses(),
            loads: a.animal().feet().iter().map(|f| f.load).collect(),
            speed: a.animal().velocity().length(),
            cue: if a.swimming() {
                "Paddling"
            } else if a.displaced_mass() > 0.5 {
                "Wading"
            } else {
                "Walking"
            },
        });
    }
    out
}
