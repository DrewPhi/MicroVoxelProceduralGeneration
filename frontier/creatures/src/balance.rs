//! Test a load-bearing stance under a moving weight. No external supports,
//! fixed torso, prescribed object trajectories or hidden floor anchors.
use crate::{
    articulation::{Handle, Scene},
    *,
};

mod raft;
pub use raft::{drift_demo, FloatingDeck};

/// Balance feedback for grounded limbs. The torque on the base reacts
/// against the current end effectors through the intact chain. Travel and
/// force are still bounded by ordinary nonslip/frictional contacts.
pub fn balance(
    scene: &mut Scene,
    actor: Handle,
    feet: &[usize],
    rest_offset: V,
    external: Option<Handle>,
) {
    balance_on(scene, actor, feet, rest_offset, external, None);
}

/// Kinematics at one material point of a moving support, in world axes.
/// The raw acceleration is the mean over the last solved tick. The filtered
/// value rejects single-sample velocity spikes before smoothing.
#[derive(Clone, Copy, Debug, Default)]
pub struct SupportSample {
    pub velocity: V,
    pub raw_acceleration: V,
    pub acceleration: V,
}
impl SupportSample {
    pub fn effective_gravity(self) -> V {
        -V::Y * (frontier_physics::GRAVITY as f64) - self.acceleration
    }
}

/// One tracker per moving platform. Observe consecutive solved poses once
/// per TICK, before applying the next frame's loads. Reset after teleports
/// and simulation gaps. All riders may query the same history independently.
#[derive(Default)]
pub struct SupportMotion {
    last: Option<(usize, Pose)>,
    velocity: [[V; 4]; 3],
    filtered: [V; 4],
}
impl SupportMotion {
    pub fn reset(&mut self) {
        *self = Self::default();
    }
    pub fn observe(&mut self, scene: &Scene, part: usize) {
        let pose = scene.pose(part);
        self.record(
            part,
            pose,
            scene.point_velocity(part, pose.at),
            scene.spin(part),
        );
    }

    fn record(&mut self, part: usize, pose: Pose, origin_velocity: V, spin: V) {
        // The velocity of the material point x is affine in local x.
        // Differencing all four coefficients retains centripetal and
        // angular acceleration even when the rider changes footholds.
        let axis = V::AXES.map(|v| spin.cross(pose.orientation * v));
        let current = [origin_velocity, axis[0], axis[1], axis[2]];
        if self.last.is_some_and(|(id, _)| id == part) {
            let [a, b, c] = self.velocity;
            let median = |x: V, y: V, z: V| x.min(y).max(z.min(x.max(y)));
            let gain = 1. - (-TICK / 0.14).exp();
            for i in 0..4 {
                let delta = median(current[i], a[i], b[i]) - median(a[i], b[i], c[i]);
                let old = self.filtered[i];
                self.filtered[i] = old + (delta / TICK - old) * gain;
            }
            self.velocity = [current, a, b];
        } else {
            self.velocity = [current; 3];
            self.filtered = [V::ZERO; 4];
        }
        self.last = Some((part, pose));
    }

    /// Query the deck point currently at p. Historical samples use this
    /// same material coordinate, never the rider's previous foot position.
    pub fn sample(&self, p: V) -> Option<SupportSample> {
        let (_, pose) = self.last?;
        let d = pose.orientation.inverse() * (p - pose.at);
        let eval = |field: [V; 4]| field[0] + field[1] * d.x + field[2] * d.y + field[3] * d.z;
        let [a, b, _] = self.velocity;
        Some(SupportSample {
            velocity: eval(a),
            raw_acceleration: eval(std::array::from_fn(|i| a[i] - b[i])) / TICK,
            acceleration: eval(self.filtered),
        })
    }
}

/// Stateless support-relative velocity feedback. For accelerating supports
/// pass a persistent SupportMotion to balance_moving.
pub fn balance_on(
    scene: &mut Scene,
    actor: Handle,
    feet: &[usize],
    rest_offset: V,
    external: Option<Handle>,
    support_part: Option<usize>,
) {
    control(scene, actor, feet, rest_offset, external, |scene, p| {
        Some(SupportSample {
            velocity: support_part
                .map(|part| scene.point_velocity(part, p + rest_offset))
                .unwrap_or_default(),
            ..SupportSample::default()
        })
    });
}

/// Compensate for the moving support's acceleration. As with balance(),
/// the only output is an internal torque at each loaded foot.
pub fn balance_moving(
    scene: &mut Scene,
    actor: Handle,
    feet: &[usize],
    rest_offset: V,
    external: Option<Handle>,
    support: &SupportMotion,
) {
    control(scene, actor, feet, rest_offset, external, |_, p| {
        support.sample(p)
    });
}

fn correction(mass: f64, offset: V, velocity: V, motion: SupportSample) -> Option<V> {
    let g = frontier_physics::GRAVITY as f64;
    let down = -motion.effective_gravity().y;
    // Reject a sudden loss of support before the low-pass filter settles.
    if down < 0.15 * g || g + motion.raw_acceleration.y < 0.15 * g {
        return None;
    }
    let down = down.min(1.8 * g);
    let height = offset.y.clamp(0.1, 3.);
    let horizon = (height / down).sqrt();
    // Equilibrium lies along -effective_gravity through the feet. Limit
    // the lean request during a sharp impact to keep a usable stance.
    let lean = (motion.acceleration.with_y(0.) * (height / down)).clamp_length_max(0.14 * height);
    let relative = velocity - motion.velocity;
    Some(((offset - lean) * 1.8 + relative * (1.7 * horizon)).cross(V::Y) * (mass * down))
}

fn control(
    scene: &mut Scene,
    actor: Handle,
    feet: &[usize],
    rest_offset: V,
    external: Option<Handle>,
    sample: impl FnOnce(&Scene, V) -> Option<SupportSample>,
) {
    let mut support = V::ZERO;
    let mut n = 0.;
    for &i in feet {
        let j = actor.part(i);
        if scene.load(j).y > 0. {
            support += scene.pose(j).at;
            n += 1.;
        }
    }
    if n == 0. {
        return;
    }
    let foot_center = support / n;
    let Some(motion) = sample(scene, foot_center) else {
        return;
    };
    let mut mass = scene.mass(actor);
    let mut center = scene.center(actor) * mass;
    let mut velocity = scene.center_velocity(actor) * mass;
    if let Some(object) = external {
        let m = scene.mass(object);
        mass += m;
        center += scene.center(object) * m;
        velocity += scene.center_velocity(object) * m;
    }
    let offset = center / mass - (foot_center + rest_offset);
    let Some(target) = correction(mass, offset, velocity / mass, motion) else {
        return;
    };
    for &i in feet {
        if scene.load(actor.part(i)).y > 0. {
            scene.couple(actor.part(i), target / n, 90.);
        }
    }
}

/// One independent voxel rigid body held between both hands.
pub struct Lift {
    pub scene: Scene,
    pub actor: Handle,
    pub object: Handle,
    pub weight: Part,
    pub hands: [usize; 2],
    rig: Rig,
    goals: Vec<Pose>,
}
impl Lift {
    fn grip_pose(rig: &Rig, goals: &mut [Pose], e: f64) -> [usize; 2] {
        let mut idx = 1 + 3 * rig.limbs.len();
        let mut hands = [0; 2];
        let mut arm = 0;
        for chain in &rig.chains {
            if chain.motion == ChainMotion::ArmSwing {
                let side = chain.socket.z.signum();
                let spread = 0.95 * side;
                let tip = goals[0].point(chain.socket)
                    + V::new(5.8 + 0.45 * e, -5.2 + 6.4 * e, spread) * rig.pitch;
                let pole = V::new(0., -1., side * 0.30);
                climb::reach(chain, goals[0], tip, pole, &mut goals[idx..idx + 3]);
                hands[arm] = idx + 2;
                arm += 1;
            }
            idx += chain.links.len();
        }
        hands
    }
    pub fn new(seed: u32) -> Self {
        let rig = humanoid::rig(seed);
        let pitch = rig.pitch;
        let mut goals = Animal::new(rig.clone(), V::Y * rig.clearance)
            .unwrap()
            .poses();
        let hands = Self::grip_pose(&rig, &mut goals, 0.);
        let mut scene = Scene::default();
        let actor = scene.insert(&rig, &goals).unwrap();
        let mut cells = vec![];
        for z in -7_i32..=7 {
            let r = if z.abs() == 7 { 1 } else { 0 };
            for x in -r..=r {
                for y in -r..=r {
                    cells.push(Block {
                        center: V::new(x as f64, y as f64, z as f64) * pitch,
                        rgb: if r == 0 {
                            0x9599ab
                        } else if x == 0 && y == 0 {
                            0xffcf60
                        } else {
                            0x363447
                        },
                    });
                }
            }
        }
        let weight = Part {
            name: "Barbell".into(),
            density: 640.,
            cells,
        };
        let h = hands[0];
        let q = goals[h].orientation;
        let mut p = rig
            .parts()
            .nth(h)
            .unwrap()
            .cells
            .iter()
            .map(|b| goals[h].point(b.center))
            .max_by(|a, b| a.x.total_cmp(&b.x))
            .unwrap();
        let n = q.inverse() * V::X;
        // Place the shaft just outside the forward supporting corner.
        p += q * (n.signum() * pitch * 0.5) + V::X * pitch * 0.5;
        p.z = 0.;
        let object = scene
            .insert_chain(
                pitch,
                std::slice::from_ref(&weight),
                &[Pose {
                    at: p,
                    orientation: Q::IDENTITY,
                }],
            )
            .unwrap();
        for hand in hands {
            let held = scene.grasp(actor.part(hand), object.part(0), 720.);
            assert!(held, "no initial bar contact at {seed}");
            scene.grip_radius(actor.part(hand), pitch * 0.35);
        }
        Self {
            scene,
            actor,
            object,
            weight,
            hands,
            goals,
            rig,
        }
    }
    pub fn release(&mut self) {
        for i in self.hands {
            self.scene.release(self.actor.part(i));
        }
    }
    pub fn loads(&self) -> [f64; 2] {
        self.hands
            .map(|i| self.scene.grip_load(self.actor.part(i)).unwrap_or(0.))
    }
    pub fn step(&mut self, terrain: &impl Terrain, effort: f64) {
        Self::grip_pose(&self.rig, &mut self.goals, effort.clamp(0., 1.));
        self.scene.follow(self.actor, &self.goals, 185.);
        for i in self.hands {
            self.scene.drive(self.actor.part(i), Q::IDENTITY, 7.);
        }
        let held = self
            .hands
            .iter()
            .any(|&i| self.scene.grip_load(self.actor.part(i)).is_some());
        balance(
            &mut self.scene,
            self.actor,
            &[3, 6],
            V::X * self.rig.pitch * 0.42,
            held.then_some(self.object),
        );
        self.scene.step(terrain);
    }
}
#[test]
fn weight_transfers_to_boots_and_falls_on_release() {
    for seed in [68, 0, 179, 12, 8, 71, 73, 102, 1234] {
        let mut lift = Lift::new(seed);
        let terrain = climb::Rack { intact: false };
        let y = lift.scene.center(lift.object).y;
        let mut load = 0.;
        let mut lowest = f64::INFINITY;
        let mut weight = 0.;
        let mut snag = 0;
        for i in 0..720 {
            lift.step(&terrain, ((i as f64 - 130.) / 195.).clamp(0., 1.));
            lowest = lowest.min(lift.scene.pose(lift.actor.part(0)).at.y);
            // Before the first floor contact all three bodies are in
            // free fall together and a closed grip can read zero force.
            if lift
                .hands
                .iter()
                .any(|&h| lift.scene.grip_load(lift.actor.part(h)).is_none())
                || (i > 0 && lift.loads().iter().any(|&v| v <= 0.))
            {
                snag += 1;
            }
            if i >= 480 {
                load += [3, 6]
                    .into_iter()
                    .map(|k| lift.scene.load(lift.actor.part(k)).y)
                    .sum::<f64>()
                    / 240.;
                weight = (lift.scene.mass(lift.actor) + lift.scene.mass(lift.object))
                    * frontier_physics::GRAVITY as f64;
            }
        }
        let height = lift.scene.center(lift.object).y;
        assert!(height>y+0.24&&snag==0&&lowest>0.78&&(load/weight-1.).abs()<0.06,
            "trial {seed} height {y:.3} to {height:.3}, low {lowest:.3} snag {snag} held {:?} load {load:.1}/{weight:.1}, root {:?}",lift.loads(),lift.scene.pose(lift.actor.part(0)));
        lift.release();
        for _ in 0..180 {
            lift.step(&terrain, 0.);
        }
        assert_eq!(lift.loads(), [0.; 2]);
        assert!(lift.scene.center(lift.object).y < height - 0.3);
    }
}
#[cfg(test)]
mod motion_tests {
    use super::*;
    fn pose(at: V) -> Pose {
        Pose {
            at,
            orientation: Q::IDENTITY,
        }
    }

    #[test]
    fn translation_and_velocity_noise_do_not_bias_lean() {
        let mut motion = SupportMotion::default();
        let speed = V::new(14., 1., -9.);
        for i in 0..80 {
            let v = if i == 41 {
                speed + V::new(22., -80., 7.)
            } else {
                speed
            };
            motion.record(1, pose(speed * (i as f64 * TICK)), v, V::ZERO);
            let p = motion.sample(V::X * (i as f64 * 0.1)).unwrap();
            assert_eq!(p.acceleration, V::ZERO);
            if i != 41 && i != 42 {
                assert_eq!(correction(75., V::Y, speed, p), Some(V::ZERO));
            }
        }
        motion.record(2, pose(V::ZERO), V::ZERO, V::ZERO);
        assert_eq!(motion.sample(V::ZERO).unwrap().raw_acceleration, V::ZERO);
        motion.reset();
        assert!(motion.sample(V::ZERO).is_none());
    }

    #[test]
    fn acceleration_uses_the_same_rotating_material_point_on_both_ticks() {
        let mut motion = SupportMotion::default();
        let a = Pose {
            at: -V::Z * 5.,
            orientation: Q::from_rotation_y(0.5),
        };
        let b = Pose {
            at: a.at + V::X * TICK,
            orientation: Q::from_rotation_y(0.5 + 2. * TICK),
        };
        let spin = V::Y * 2.;
        motion.record(1, a, V::X, spin);
        motion.sample(a.point(V::Z * 5.)).unwrap();
        motion.record(1, b, V::X, spin);
        for local in [V::X, -V::X, V::Z * 0.7, V::ZERO] {
            let sample = motion.sample(b.point(local)).unwrap();
            let previous = V::X + spin.cross(a.orientation * local);
            let current = V::X + spin.cross(b.orientation * local);
            assert!(sample.velocity.distance(current) < 1e-11);
            assert!(
                sample
                    .raw_acceleration
                    .distance((current - previous) / TICK)
                    < 1e-10
            );
        }
    }

    #[test]
    fn equilibrium_follows_effective_gravity_and_stops_on_release() {
        let mut motion = SupportMotion::default();
        let accel = V::new(0.42, -0.18, -0.12);
        for i in 0..480 {
            let t = i as f64 * TICK;
            motion.record(1, pose(0.5 * t * t * accel), t * accel, V::ZERO);
        }
        let sample = motion.sample(V::ZERO).unwrap();
        assert!(sample.acceleration.distance(accel) < 1e-5);
        let g = frontier_physics::GRAVITY as f64;
        let equilibrium = V::Y + accel.with_y(0.) / (g + accel.y);
        let torque = |offset, s| correction(75., offset, sample.velocity, s);
        assert!(torque(equilibrium, sample).unwrap().length() < 1e-3);
        assert!(torque(V::Y, sample).unwrap().z < 0.);
        let falling = -0.98 * g * V::Y;
        for (raw, filtered) in [(falling, V::ZERO), (V::ZERO, falling)] {
            assert!(torque(
                V::X,
                SupportSample {
                    raw_acceleration: raw,
                    acceleration: filtered,
                    ..sample
                }
            )
            .is_none());
        }
        let mut scene = Scene::default();
        let rig = humanoid::rig(68);
        let rest = Animal::new(rig.clone(), 3. * V::Y).unwrap().poses();
        let actor = scene.insert(&rig, &rest).unwrap();
        control(&mut scene, actor, &[3, 6], V::ZERO, None, |_, _| {
            panic!("sampled platform without foot support")
        });
    }
}
