//! Partial leg drive loss and whole-limb removal for reduced legged rigs.
//! Limbs change capacity or topology. The ordinary contact solver continues
//! to provide all support and propulsion.
use super::*;

#[derive(Clone, Copy, Debug)]
pub(super) struct Stance {
    initial_legs: usize,
    center: V,
    pub(super) shift: V,
    pub(super) tripod: bool,
    pub(super) speed_limit: Option<f64>,
}
impl Stance {
    pub(super) fn new(rig: &Rig) -> Self {
        let initial_legs = rig.limbs.len();
        let center = rig.limbs.iter().map(|l| flat(l.rest)).sum::<V>() / initial_legs.max(1) as f64;
        Self {
            initial_legs,
            center,
            shift: V::ZERO,
            speed_limit: None,
            tripod: false,
        }
    }
}

impl Foot {
    /// Available fraction of the nominal force limit. This does not change
    /// passive contact, gravity, mass or mechanical extension stops.
    pub fn strength(&self) -> f64 {
        self.strength
    }
    // A severely weakened foot may still push or drag against the ground,
    // but it cannot reliably complete an independent powered step.
    pub(super) fn can_step(&self) -> bool {
        self.strength > 0.1
    }
}
impl Animal {
    /// Set the fraction of original motor capacity, including zero for a
    /// passive leg or one for full recovery. Values never compound. The
    /// nominal force limit on the underlying Rig remains unchanged.
    /// At ten percent or less a leg no longer initiates transfers. Bipedal
    /// rigs retain their normal gait and may fall without support.
    pub fn set_leg_strength(&mut self, leg: usize, fraction: f64) -> Result<(), &'static str> {
        if !(0.0..=1.0).contains(&fraction) {
            return Err("leg strength must be in [0,1]");
        }
        let f = self.feet.get_mut(leg).ok_or("unknown leg")?;
        f.strength = fraction;
        self.adapt_support();
        Ok(())
    }

    /// Remove the upper leg, lower leg and foot, returning their last
    /// world poses in that order. Remaining limbs and feet keep their
    /// relative order, so each index greater than `leg` decreases by one.
    /// All surviving poses and velocities are continuous. This reduced rig
    /// does not simulate a detached body or impart a separation impulse.
    /// At least three legs must remain. Use the articulated solver for
    /// arbitrary severing.
    pub fn detach_leg(&mut self, leg: usize) -> Result<[Pose; 3], &'static str> {
        if leg >= self.feet.len() {
            return Err("unknown leg");
        }
        if self.feet.len() <= 3 {
            return Err("fewer than three legs would remain");
        }
        let at = 1 + 3 * leg;
        let poses = self.poses();
        let removed = [poses[at], poses[at + 1], poses[at + 2]];
        // Inertia in this model is frozen at rest. Evaluate the reduced
        // geometry at that same configuration, never at the current knee
        // angles. Keep all surviving foot and chain dynamics in place.
        let mut rig = self.rig.clone();
        rig.limbs.remove(leg);
        let nominal = Self::new(rig, V::ZERO)?;
        self.mass = nominal.mass;
        self.inertia = nominal.inertia;
        self.rig = nominal.rig;
        self.feet.remove(leg);
        self.last_group = None;
        self.double_support = if self.feet.iter().all(|f| f.supporting()) {
            self.rig.swing_seconds * 0.2
        } else {
            0.
        };
        self.adapt_support();
        Ok(removed)
    }

    fn adapt_support(&mut self) {
        self.rebuild_support(true);
    }

    pub(super) fn rebuild_support(&mut self, retarget: bool) {
        let legs = self.feet.len();
        let capacity = self.feet.iter().map(|f| f.strength).sum::<f64>();
        let lost = self.stance.initial_legs as f64 - capacity;
        self.stance.tripod = lost > 0. && self.feet.iter().filter(|f| f.can_step()).count() == 3;
        if legs < 3 || lost <= 0. {
            self.stance.shift = V::ZERO;
            self.stance.speed_limit = None;
            return;
        }
        // Prioritize a feasible support polygon over nominal symmetry.
        // Shift future landing targets toward the missing corner without
        // sliding planted feet or modifying the static skeleton.
        let mut center = V::ZERO;
        for (limb, f) in self.rig.limbs.iter().zip(&self.feet) {
            center += flat(limb.rest) * f.strength;
        }
        let shift = self.stance.center - center / capacity.max(1.);
        let before = self.stance.shift;
        self.stance.shift = shift.clamp_length_max(self.rig.stride * 0.4);
        // A paw already in flight can help catch the loss. Retarget
        // its pending landing, keeping the same bounded motor response.
        if retarget {
            let yaw = Q::from_rotation_y(self.body.orientation.to_euler(glam::EulerRot::YXZ).0);
            for f in &mut self.feet {
                if let Some(sw) = &mut f.swing {
                    sw.to += yaw * (self.stance.shift - before);
                }
            }
        }
        // Serial transfers need enough time for each paw to land before
        // the farthest trailing leg runs out of reach.
        let speed = self.rig.stride / self.rig.swing_seconds;
        // A minor strain can still use the ordinary gait. Switch to
        // single-paw transfers once half a leg's capacity is gone.
        self.stance.speed_limit = (lost >= 0.5).then_some(speed * (1.05 / legs as f64).min(0.24));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    struct Flat;
    impl Terrain for Flat {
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
    fn animal(make: fn(u32) -> Rig, seed: u32) -> Animal {
        let rig = make(seed);
        let at = V::Y * rig.clearance;
        Animal::new(rig, at).unwrap()
    }

    #[test]
    fn removing_one_limb_preserves_survivors_and_subtracts_its_exact_mass() {
        let mut a = animal(meerkat::rig, 68);
        for _ in 0..96 {
            a.step(
                &Flat,
                Drive {
                    velocity: 0.6 * V::X,
                    ..Drive::default()
                },
            );
        }
        let mass = a.mass();
        let v = a.velocity;
        let spin = a.spin;
        let foot_v = a.feet[2].velocity;
        let mut before = a.poses();
        let leg_mass = a.rig.limbs[1]
            .pieces
            .iter()
            .map(|part| part.mass(a.rig.pitch))
            .sum::<f64>();
        assert!(a.detach_leg(4).is_err());
        let gone = a.detach_leg(1).unwrap();
        assert!((mass - a.mass() - leg_mass).abs() < 1e-10);
        assert_eq!(a.velocity, v);
        assert_eq!(a.spin, spin);
        assert_eq!(a.feet[1].velocity, foot_v);
        assert_eq!(a.feet.len(), 3);
        let same = |p: Pose, q: Pose| {
            assert_eq!(p.at, q.at);
            assert_eq!(p.orientation, q.orientation);
        };
        for (p, q) in gone.into_iter().zip(before.drain(4..7)) {
            same(p, q);
        }
        assert_eq!(a.rig.parts().count(), before.len());
        for (p, q) in a.poses().into_iter().zip(before) {
            same(p, q);
        }
        assert!(a.detach_leg(1).is_err());
        assert!(animal(humanoid::rig, 68).detach_leg(0).is_err());
    }

    #[test]
    fn passive_limb_has_no_motor_force_and_restores_full_capacity() {
        let mut a = animal(meerkat::rig, 68);
        let mut b = animal(meerkat::rig, 68);
        for f in [f64::NAN, -0.001, 1.01, f64::INFINITY] {
            assert!(a.set_leg_strength(0, f).is_err());
        }
        assert!(a.set_leg_strength(4, 0.5).is_err());
        let limit = a.rig().limbs[0].force_limit;
        a.set_leg_strength(0, 0.15).unwrap();
        a.set_leg_strength(0, 0.15).unwrap();
        assert_eq!(a.feet()[0].strength(), 0.15);
        a.set_leg_strength(0, 1.).unwrap();
        assert_eq!(a.rig().limbs[0].force_limit, limit);
        for _ in 0..80 {
            a.step(&Flat, Drive::default());
            b.step(&Flat, Drive::default());
            assert_eq!(a.body.at, b.body.at);
            assert_eq!(a.body.orientation, b.body.orientation);
        }
        a.set_leg_strength(0, 0.).unwrap();
        for _ in 0..160 {
            a.step(
                &Flat,
                Drive {
                    velocity: 0.36 * V::X,
                    ..Drive::default()
                },
            );
            assert_eq!(a.feet()[0].force, V::ZERO);
            assert_eq!(a.feet()[0].ankle_moment, V::ZERO);
        }
        a.set_leg_strength(0, 1.).unwrap();
        assert!(a.stance.speed_limit.is_none());
    }

    fn walk_with_damage(build: fn(u32) -> Rig, seed: u32, leg: usize, onset: usize, removed: bool) {
        let mut a = animal(build, seed);
        let drive = Drive {
            velocity: 0.42 * V::X,
            ..Drive::default()
        };
        for _ in 0..onset {
            a.step(&Flat, drive);
        }
        let before = a.body.at;
        let initial_legs = a.feet.len();
        if removed {
            a.detach_leg(leg).unwrap();
        } else {
            a.set_leg_strength(leg, 0.035).unwrap();
        }
        let landings = |a: &Animal| a.feet.iter().map(|f| f.landings).sum::<u64>();
        let start = landings(&a);
        let mut up = 1.0_f64;
        for _ in 0..720 {
            a.step(&Flat, drive);
            up = up.min((a.body.orientation * V::Y).y);
            if !removed {
                assert!(a.feet[leg].force.length() <= a.rig.limbs[leg].force_limit * 0.035 + 1e-9);
            }
        }
        let d = a.body.at - before;
        assert_eq!(a.feet.len(), initial_legs - usize::from(removed));
        assert!(landings(&a) > start + 3);
        assert!(
            up > 0.81 && d.x > 0.4 && d.z.abs() < a.rig.clearance.max(0.25),
            "seed {seed} leg {leg} {} at {onset} lost {removed} travel {d:?} up {up}",
            a.rig.trunk.name
        );
    }

    #[test]
    fn tripod_and_seven_legged_walks_after_mid_stride_damage() {
        // Opposite loss sides and different reach, mass and stance groups.
        for build in [meerkat::rig as fn(u32) -> Rig, spider, fox] {
            let n = build(68).limbs.len();
            for leg in 0..n {
                for removed in [true, false] {
                    walk_with_damage(build, 68, leg, 168, removed);
                }
            }
        }
        for removed in [true, false] {
            walk_with_damage(fox, 0, 0, 168, removed);
        }
        for seed in [0, 179] {
            walk_with_damage(meerkat::rig, seed, 3, 0, true);
            walk_with_damage(spider, seed, 6, 245, false);
            walk_with_damage(fox, seed, 1, 245, true);
        }
    }
}
