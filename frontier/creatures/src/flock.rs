//! Local steering in three dimensions for free-flying and swimming groups.
//! The only outputs are motor requests. Every body still integrates air or
//! water loads and contacts against the same current terrain as a lone animal.
//!
//! The fixed roster gives each member a stable slot. If gameplay takes over
//! a member (e.g. an injury), deactivate its slot and keep it for checkpoints.
//! Restore into a fresh group of the same type, seed, size and rig order.
use crate::{
    checkpoint::{self, Motion},
    conure::{Bird, Flight, Mode},
    individual_seed,
    swim::{self, Swimmer},
    Drive, Flow, Material, Terrain, Q, TICK, V,
};

mod local;
mod steering;
pub use local::LocalTerrain;
pub use steering::circulation;
use steering::Steering;
#[cfg(test)]
mod tests;

#[derive(Clone, Copy)]
struct Habitat {
    aquatic: bool,
    /// Nearest comfortable neighbour distance, metres.
    spacing: f64,
    /// Metres per second in undisturbed, level travel.
    cruise: f64,
    /// Preferred radius of the home range.
    radius: f64,
    /// Desired distance from a floor, waterline or ceiling.
    margin: f64,
    /// Maximum vertical velocity request.
    climb: f64,
}
const AIR: Habitat = Habitat {
    aquatic: false,
    spacing: 2.15,
    cruise: 4.1,
    radius: 6.8,
    margin: 1.35,
    climb: 2.5,
};
const WATER: Habitat = Habitat {
    aquatic: true,
    spacing: 1.04,
    cruise: 0.68,
    radius: 1.9,
    margin: 0.39,
    climb: 0.35,
};

fn variation(seed: u64, index: usize) -> f64 {
    individual_seed(seed, index as u64) as f64 * (2. / u32::MAX as f64) - 1.
}

/// Initial position for a member, useful for testing the real habitat
/// before instantiating the whole group. The first is at the supplied point.
/// Subsequent members fill a disc. No one seeks their spawn slot after birth.
pub fn spawn(seed: u64, index: usize, at: V, heading: f64, aquatic: bool) -> V {
    if index == 0 {
        return at;
    }
    let habitat = if aquatic { WATER } else { AIR };
    let angle = 2.399963229728653 * index as f64 + variation(seed, 0) * std::f64::consts::PI;
    let radius = 0.595 * habitat.spacing * (index as f64 + 1.7).sqrt();
    let height = (if aquatic { 0.21 } else { 0.58 }) * variation(seed, index);
    at + Q::from_rotation_y(heading + angle) * V::X * radius + V::Y * height
}

// Both group types expose the same stable-slot interface. Hosts can either
// call step directly, or call steer once and consume the commands in their
// own contact, wind and water feedback passes.
macro_rules! group {
    ($name:ident, $field:ident, $body:ty, $habitat:expr) => {
        pub struct $name {
            /// Live physical controllers, in stable slot order. Keep the
            /// roster length and order fixed, using set_active for removals.
            pub $field: Vec<$body>,
            steering: Steering,
        }
        impl $name {
            /// Spawn a group around a point in a suitable volume of air
            /// or water. Heading is in radians about +Y, zero along +X.
            pub fn new(seed: u64, count: usize, at: V, heading: f64) -> Self {
                let make = |i| {
                    let p = spawn(seed, i, at, heading, $habitat.aquatic);
                    Self::member(individual_seed(seed, i as u64), p, heading)
                };
                Self::from_members(seed, (0..count).map(make).collect(), at, heading)
            }
            /// Use existing physical controllers, including custom rigs. The
            /// supplied point and heading define the reference course only.
            /// No member is moved or reoriented. Default spacing and speed
            /// assume animals of a similar scale to the built-in example.
            pub fn from_members(seed: u64, members: Vec<$body>, at: V, heading: f64) -> Self {
                let count = members.len();
                Self {
                    $field: members,
                    steering: Steering::new(seed, count, at, heading, $habitat),
                }
            }
            pub fn set_active(&mut self, index: usize, active: bool) {
                self.steering.set_active(index, active);
            }
            pub fn active(&self, index: usize) -> bool {
                self.steering.active(index)
            }
            pub fn elapse_unobserved(&mut self, ticks: u64) {
                self.steering.elapse_unobserved(ticks);
            }
            pub fn fleeing(&self) -> usize {
                self.steering.fleeing()
            }
            /// Report a confirmed visible disturbance to one observer. The
            /// host checks occlusion. Other members learn of the alarm only
            /// through normal neighbour sensing. Returns true on escalation.
            pub fn notice(&mut self, index: usize, at: V, radius: f64) -> bool {
                let Some(member) = self.$field.get(index) else {
                    return false;
                };
                self.steering.notice(index, member.body().at - at, radius)
            }
            /// Apply a one-shot sound between perception ticks. The radius
            /// is an audible distance in metres. Unlike a sighting this does
            /// not require a clear ray, or impart a physical impulse.
            pub fn startle(&mut self, at: V, radius: f64) -> Result<(), &'static str> {
                let members = &self.$field;
                self.steering.startle(at, radius, |i| members[i].body().at)
            }
            /// The last command for this slot. Inactive slots are disabled.
            pub fn drive(&self, index: usize) -> Drive {
                self.steering.commands[index]
            }
            /// Optionally take over this tick after steering. Keep the
            /// actuator's last command so release starts from the actual
            /// heading and speed, still subject to the normal turn limits.
            pub fn command(&mut self, index: usize, manual: Option<Drive>) -> Drive {
                if let Some(d) = manual.filter(|_| self.active(index)) {
                    let motor = &mut self.steering.commands[index];
                    motor.heading = d.heading;
                    motor.gaze = d.gaze;
                    motor.velocity = d.velocity;
                    return d;
                }
                self.drive(index)
            }
            /// Advance only the controller by one creature tick. Call before
            /// integrating *any* body. A threat is a real disturbance in
            /// metres, not a render camera or a persistent group destination.
            pub fn steer(&mut self, terrain: &impl Terrain, threat: Option<V>) -> &[Drive] {
                let members = &self.$field;
                self.steering.steer(terrain, threat, |i| {
                    (members[i].body().at, members[i].velocity())
                })
            }
            /// Advance controls and physics by one creature tick.
            pub fn step(&mut self, terrain: &impl Terrain, threat: Option<V>, flow: Flow) {
                self.steer(terrain, threat);
                for (member, d) in self.$field.iter_mut().zip(&self.steering.commands) {
                    if d.enabled {
                        Self::move_member(member, terrain, *d, flow);
                    }
                }
            }
        }
        checkpoint::fields!($name, steering, $field);
    };
}

group!(Flock, birds, Bird, AIR);
impl Flock {
    fn member(seed: u32, at: V, heading: f64) -> Bird {
        let mut bird = Bird::new(seed, at).facing(heading);
        // Already airborne at spawn. The wings still have to unfold.
        let forward = Q::from_rotation_y(heading) * V::X;
        bird.push((forward * (AIR.cruise * 0.78) + V::Y * 0.84) * bird.mass());
        bird
    }
    fn move_member(bird: &mut Bird, terrain: &impl Terrain, d: Drive, flow: Flow) {
        bird.step(
            terrain,
            Flight {
                velocity: d.velocity,
                heading: d.heading,
                mode: Mode::Flap,
                wind: flow.wind,
            },
        );
    }
}

group!(School, fish, Swimmer, WATER);
impl School {
    fn member(seed: u32, at: V, heading: f64) -> Swimmer {
        Swimmer::new(swim::rig(seed), at)
            .expect("generated koi")
            .facing(heading)
    }
    fn move_member(fish: &mut Swimmer, terrain: &impl Terrain, d: Drive, flow: Flow) {
        fish.set_current(flow.current);
        fish.step(terrain, d);
    }
}
