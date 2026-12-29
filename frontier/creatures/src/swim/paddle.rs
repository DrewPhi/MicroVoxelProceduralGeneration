//! Walking and paddling share the same floating base, paw masses and leg
//! motors. Only water pressure, drag and actual contacts supply external
//! forces. The terrain needn't contain a single continuous water surface.
use super::{Hull, Reaction, Water};
use crate::locomotion::paddles::Stroke;
use crate::{Animal, Drive, Pose, Rig, Terrain, Q, TICK, V};

// A rig part can include empty space inside a boot, fur or loose
// clothing. Estimate filled volume from its total mass, without reducing
// the frontal area of a flooded leg kicking through water.
pub(super) fn filled(density: f64, biped: bool, leg: bool) -> f64 {
    let solid = if biped {
        if leg {
            1800.
        } else {
            630.
        }
    } else {
        740.
    };
    (density / solid).min(1.)
}
struct Leg {
    goal: V,
    force: V,
}
crate::checkpoint::fields!(Leg, goal, force);
crate::checkpoint::fields!(Paddler, animal, stroke);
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
    commands: Vec<Stroke>,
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
    /// Apply an external world-space impulse in N s at a point on the body.
    pub fn push(&mut self, point: V, impulse: V) {
        self.animal.push(point, impulse);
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
        if rig.limbs.len() < 2 && !rig.is_crawler() {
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
            commands: vec![Stroke::default(); rig.limbs.len()],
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
        if animal.rig().is_crawler() {
            // Hydrodynamics act on the distributed spine. Feeding the sum
            // to a single head would turn the tail into a rigid lever.
            self.water.current = current;
            self.displaced = 0.;
            animal.poses_into(&mut self.poses);
            let mut impulses = [V::ZERO; 25];
            let speeds = std::iter::once(animal.velocity()).chain(animal.secondary_velocities());
            for (i, (part, v)) in animal.rig().parts().zip(speeds).enumerate() {
                let pose = self.poses[i];
                let mut load = self.hulls[i].load(terrain, self.water, part, pose, v, V::ZERO);
                // Point masses have no independent rotational DOF.
                load.torque = V::ZERO;
                if let Some(r) = load.reaction(i, pose.at, self.water) {
                    react(r);
                }
                self.displaced += load.volume * self.water.density;
                impulses[i] = load.force * TICK;
            }
            self.swimming = drive.enabled && self.displaced > animal.mass() * 0.7;
            animal.wet_spine(&impulses[..self.poses.len()]);
            animal.step(terrain, drive);
            return;
        }
        // The public Population::animal_mut supports removing a limb
        // between ticks. Part indices and the temporal differencing
        // history must change together when topology changes.
        if self.legs.len() != animal.feet().len() {
            if self.swimming {
                animal.end_paddling();
            }
            *self = Self::new(animal).expect("validated walker after limb removal");
        }
        self.water.current = current;
        let (force, moment) = self.load(animal, terrain, &mut react);
        for (i, leg) in self.legs.iter().enumerate() {
            animal.wet_paw(i, leg.force);
        }
        let supported = self.displaced / animal.mass();
        let onset = if self.legs.len() == 2 { 0.65 } else { 0.70 };
        let active = drive.enabled && supported > if self.swimming { 0.43 } else { onset };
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
        if !drive.enabled || self.displaced == 0. {
            animal.step(terrain, drive);
        } else {
            self.plan(animal, terrain, drive, supported);
            animal.step_with_controller(
                terrain,
                drive,
                Some(&mut |a, d| {
                    a.ford(
                        terrain,
                        d,
                        &self.commands,
                        supported,
                        self.swimming,
                        force,
                        moment,
                    );
                }),
            );
        }
    }
    fn load(
        &mut self,
        animal: &mut Animal,
        terrain: &impl Terrain,
        react: &mut impl FnMut(Reaction),
    ) -> (V, V) {
        animal.poses_into(&mut self.poses);
        let root = self.poses[0];
        let mut force = V::ZERO;
        let mut torque = V::ZERO;
        let biped = self.legs.len() == 2;
        let mut weight_moment = V::ZERO;
        let mut displaced_base = 0.;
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
                && (!biped || animal.propelling(i / 3))
                && animal.feet()[i / 3].strength() > 0.
                && animal.rig().limbs[i / 3].group % 2 == self.strokes as usize % 2
            {
                h.drag_area.x *= if biped { 7. } else { 4. };
                h.drag_area.z *= 3.;
                h.drag_area.y *= 1.5;
            }
            let (v, w) = if i == 0 {
                (animal.velocity(), animal.spin())
            } else if paw {
                let k = i / 3 - 1;
                // A paw cupped on the power stroke presents more area than
                // an edge-on return. No explicit forward impulse is added.
                if self.swimming
                    && (!biped || animal.propelling(k))
                    && animal.rig().limbs[k].group % 2 != self.strokes as usize % 2
                {
                    h.drag_area.x *= 0.17;
                    h.drag_area.z *= 0.17;
                }
                if biped && !animal.propelling(k) && animal.feet()[k].swinging() {
                    let drag = 0.17_f64;
                    h.drag_area.x *= drag;
                    h.drag_area.z *= drag;
                    h.drag_area.y *= drag.sqrt();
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
                // IK can choose an equivalent bend at full extension. A
                // projected shift is not an unbounded motor velocity.
                let inherited = animal.velocity() + animal.spin().cross(pose.at - root.at);
                let offset_rate = (pose.at - old.at) / TICK - inherited;
                let twist = shortest.to_scaled_axis() / TICK - animal.spin();
                (
                    inherited + offset_rate.clamp_length_max(5.),
                    animal.spin() + twist.clamp_length_max(24.),
                )
            };
            let mut load = h.load(terrain, self.water, part, pose, v, w);
            // A low-density brush or ruff is porous. Displace the tissue,
            // not an airtight balloon around each decorative hair voxel.
            if i != 0 {
                // Flooded boots and articulated lower bodies need not
                // enclose an airtight volume. Keep the torso buoyant.
                let tissue = filled(part.density, biped, i <= 6);
                if biped && i <= 6 {
                    let pressure = V::Y * (self.water.density * frontier_physics::GRAVITY as f64);
                    load.force += pressure * load.volume * (tissue - 1.);
                    load.torque += load.first_moment.cross(pressure) * (tissue - 1.);
                } else {
                    load.force *= tissue;
                    load.torque *= tissue;
                }
                load.volume *= tissue;
                load.first_moment *= tissue;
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
                if biped {
                    weight_moment += (pose.point(h.mass.center) - root.at) * h.mass.kg;
                    displaced_base += load.volume * self.water.density;
                }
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
            if biped {
                // Resolve buoyancy about the current proximal centre of
                // mass. In an upright rig the swinging thigh and shin
                // masses lie well below the floating pelvis pivot.
                let center = weight_moment / animal.base_mass();
                let pressure = displaced_base * frontier_physics::GRAVITY as f64;
                torque -= center.cross(V::Y * pressure);
            }
            animal.water_load(force, torque);
        }
        (force, torque)
    }
    fn plan(&mut self, animal: &Animal, terrain: &impl Terrain, drive: Drive, supported: f64) {
        let pose = animal.body();
        let rig = animal.rig();
        let spine = pose.orientation * V::X;
        let heading = Q::from_rotation_y(drive.heading) * V::X;
        let yaw = Q::from_rotation_y(pose.orientation.to_euler(glam::EulerRot::YXZ).0);
        let speed = (animal.velocity() - self.water.current).dot(spine);
        let requested = (drive.velocity - self.water.current).dot(heading).max(0.);
        let angle = spine.cross(heading).y.atan2(spine.dot(heading));
        let turn = (angle * 1.8 - animal.spin().y * 0.52).clamp(-1., 1.);
        let forward = if requested < 0.01 {
            0.
        } else {
            (requested + 1.5 * (requested - speed)).clamp(0.2, 1.) * angle.cos().max(0.)
        };
        let up = (pose.orientation * V::Y).y;
        let roll = (-(pose.orientation * V::Z).y).atan2(up);
        // Long immersed legs hung rigidly below a rolling torso can move
        // the centre of buoyancy to the wrong side of its centre of mass.
        // Pend the feet under gravity, independently of body roll. The
        // additional lateral scull only asks paw drag to oppose the roll.
        let biped = rig.limbs.len() == 2;
        let pitch = spine.y.atan2(up);
        let tilt = animal.spin().dot(yaw * V::Z);
        let level = if biped {
            pose.orientation.inverse() * yaw
        } else {
            Q::from_rotation_x(-roll)
        };
        let (gain, aft) = (3.4, 0.12);
        let trim = if biped {
            V::new(
                gain * pitch + 0.45 * tilt - aft,
                0.,
                -1.55 * roll - 0.32 * animal.spin().dot(spine),
            )
            .clamp_length_max(0.63)
        } else {
            V::ZERO
        };
        let forward = if biped {
            (forward - 4. * pitch - tilt).clamp(-1., 1.)
        } else {
            forward
        };
        let scull = (roll * 3. + animal.spin().dot(spine) * 0.72).clamp(-1., 1.);
        let effort = forward.abs().max(turn.abs()).max(scull.abs());
        let mut travel = 0.;
        let mut moving = 0.;
        let course = drive.velocity.with_y(0.).try_normalize().unwrap_or(heading);
        let grip = animal.feet().iter().any(|f| f.grounded && !f.swinging());
        let bank = self.swimming
            && terrain
                .floor(pose.at + course * rig.clearance * 0.65, 0., rig.clearance)
                .is_some_and(|h| h + rig.clearance >= pose.at.y);
        for (i, (leg, cmd)) in self.legs.iter_mut().zip(&mut self.commands).enumerate() {
            cmd.water = leg.force;
            let limb = &rig.limbs[i];
            let hip = pose.point(limb.socket);
            let relative = animal.feet()[i].at - hip;
            let length = limb.max_length();
            let radius = rig.pitch * 0.5;
            let nominal = (yaw * (limb.rest - limb.socket)).with_y(0.);
            let lead = drive.velocity.with_y(0.) * rig.swing_seconds * 0.65;
            let mut probe = hip + nominal + lead.clamp_length_max(0.25 * length);
            let reserve = 0.11;
            let reached = if biped && self.swimming && !grip {
                length * (1. - reserve)
            } else {
                length
            };
            let landing = |probe: V| {
                if biped && self.swimming && bank {
                    limb.pieces[2]
                        .cells
                        .iter()
                        .filter(|c| c.center.y.abs() < 0.01 * rig.pitch)
                        .filter_map(|c| {
                            terrain.floor(probe + yaw * c.center, 0., length + rig.pitch)
                        })
                        .max_by(f64::total_cmp)
                } else {
                    terrain.floor(probe, 0., length + rig.pitch)
                }
                .filter(|y| {
                    *y < hip.y
                        && hip.y - y <= 1.15 * rig.clearance
                        && (probe.with_y(*y + radius) - hip).length_squared() <= reached * reached
                })
            };
            if self.swimming && biped && bank {
                let stance = -0.16;
                probe = hip + nominal + course * length * stance;
            }
            let floor = landing(probe);
            cmd.height = floor.map_or_else(
                || {
                    pose.at.y.min(hip.y - limb.socket.y)
                        - rig.clearance * (1. - supported).clamp(0., 1.) * 0.30
                },
                |y| y + rig.clearance,
            );
            let leading = rig.limbs.len() == 2 || (yaw * limb.rest).with_y(0.).dot(course) >= 0.;
            cmd.shore = bank;
            cmd.paddle = self.swimming && ((!bank && !leading) || floor.is_none());
            if biped && self.swimming && !bank {
                cmd.paddle = true;
            }
            if cmd.paddle {
                let power = limb.group % 2 == self.strokes as usize % 2;
                let sign = if power { -1. } else { 1. };
                let side = limb.socket.z.signum();
                let stride = length * if biped { 0.24 } else { 0.34 };
                let tangent = V::Y.cross(limb.socket).normalize_or_zero();
                let axis = V::X * forward + tangent * turn + V::Z * scull;
                let axis = if biped {
                    axis.clamp_length_max(1.)
                } else {
                    axis.try_normalize().unwrap_or(V::X)
                };
                let depth = length.min(rig.clearance * 1.15);
                let splay = (limb.rest - limb.socket).with_y(0.);
                let center =
                    V::Z * (0.16 * depth * side) + splay * (1. - depth / length) + trim * depth;
                let frame = pose.orientation * level;
                let strength = animal.feet()[i].strength();
                travel += strength * (relative - frame * center).dot(frame * axis) * sign
                    / (stride
                        * if biped {
                            axis.length_squared().max(0.003)
                        } else {
                            1.
                        });
                moving += strength;
                let goal = if effort < 0.05 {
                    center - V::Y * (0.69 * depth)
                } else {
                    center + axis * (sign * stride) - V::Y * depth * if power { 0.84 } else { 0.53 }
                };
                let rate = if biped {
                    (1.45 * (length / 0.875).sqrt()).max(1.30) * (0.55 + 0.8 * effort)
                } else {
                    0.54 + 1.72 * effort
                };
                let goal = if biped {
                    goal.clamp_length_max(length)
                } else {
                    goal
                };
                leg.goal += (level * goal - leg.goal).clamp_length_max(TICK * rate);
                cmd.goal = hip + pose.orientation * leg.goal;
                if let Some(bed) = terrain.floor(cmd.goal.with_y(hip.y), 0., length + radius) {
                    cmd.goal.y = cmd.goal.y.max(bed + 1.2 * radius);
                }
            } else {
                let mut to = if let Some(h) = floor {
                    probe.with_y(h + 0.55 * radius)
                } else {
                    hip + yaw * (limb.rest - limb.socket).normalize() * length
                };
                if floor.is_some_and(|h| animal.feet()[i].at.y < h + 0.9 * radius) {
                    to = animal.feet()[i].at.with_y(to.y + rig.lift * 0.68);
                }

                cmd.goal = hip + (to - hip).clamp_length_max(length);
                if biped && self.swimming {
                    let p = animal.feet()[i].at;
                    cmd.goal = p + (cmd.goal - p).clamp_length_max(0.04);
                }
                leg.goal = pose.orientation.inverse() * relative;
            }
        }
        if self.swimming && effort >= 0.05 && travel > 0.66 * moving {
            self.strokes = self.strokes.wrapping_add(1);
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
