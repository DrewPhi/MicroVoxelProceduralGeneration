//! Contact-driven handoff from a jointed fall to the walking controller.
use super::*;

impl Scene {
    /// Checkpoint a fall from insert_animal or insert, after a completed
    /// tick. Restore into the same rig and original bind poses. This covers
    /// passive and GetUp motion, without external grips or custom motors.
    pub fn write_fall(&self, h: Handle, out: &mut Vec<u8>) {
        use crate::checkpoint::Motion;
        for i in h.indices() {
            let b = &self.bodies[i];
            self.attached(i).write_motion(out);
            // Persist the actual solved COM. Reconstructing it from a
            // visual pivot introduces a rounding error at every reload.
            b.node.center.write_motion(out);
            b.rotation.write_motion(out);
            b.node.velocity.write_motion(out);
            b.node.spin.write_motion(out);
            b.load.write_motion(out);
        }
    }

    /// Read into a fresh articulation and discard the candidate on error.
    /// GetUp reissues its own drive torques and reach goals every tick.
    pub fn read_fall(&mut self, h: Handle, input: &mut &[u8]) -> Result<(), &'static str> {
        use crate::checkpoint::take;
        for i in h.indices() {
            let attached = take::<bool>(input)?;
            if i == h.first && attached {
                return Err("root cannot have an attached parent");
            }
            if i != h.first && !attached {
                self.sever(i);
            }
            let b = &mut self.bodies[i];
            b.node.center = take(input)?;
            b.rotation = take(input)?;
            b.node.velocity = take(input)?;
            b.node.spin = take(input)?;
            b.load = take(input)?;
            if b.node.velocity.length() > 1e4 || b.node.spin.length() > 1e6 {
                return Err("invalid fall velocity");
            }
            b.refresh();
        }
        // A mounted hip may precede its parent vertebra in part order.
        // Validate anchors after every stored pose is in place.
        for i in h.indices() {
            if let Some(j) = self.joints[i].as_ref().filter(|j| j.attached) {
                let a = &self.bodies[i];
                let b = &self.bodies[j.parent];
                let p = a.node.center + a.rotation * j.anchors[0];
                let q = b.node.center + b.rotation * j.anchors[1];
                // Allow ordinary solver drift, but never reconstruct a
                // joint that would drag links together across the world.
                if p.distance(q) > a.radius + b.radius {
                    return Err("inconsistent fall anchors");
                }
            }
        }
        Ok(())
    }

    fn can_resume(&self, h: Handle, animal: &Animal) -> bool {
        h.first > 0
            && h.first + h.count <= self.bodies.len()
            && h.count == animal.rig().parts().count()
            && h.indices().all(|i| {
                self.bodies[i].owner == h.first
                    && (i == h.first || self.attached(i))
                    && self.bodies[i].grip.is_none()
            })
            && self
                .bodies
                .iter()
                .all(|b| !b.grip.is_some_and(|g| h.indices().contains(&g.other)))
    }

    /// Copy an intact articulation back into the original suspended animal.
    /// All segment poses are preserved at transfer. Linear momentum is
    /// conserved and angular momentum is retained up to the kinetic energy
    /// budget of the new inertia. Omit the old scene actor from future ticks.
    /// Release external grips first. Use GetUp for automatic timing.
    pub fn resume_animal(&self, h: Handle, animal: &mut Animal) -> Result<(), &'static str> {
        if !self.can_resume(h, animal) {
            return Err("requires the original intact animal and no active grips");
        }
        let pitch = animal.rig().pitch;
        for (i, part) in h.indices().zip(animal.rig().parts()) {
            let b = &self.bodies[i];
            if b.pitch != pitch
                || (part.mass(pitch) * b.node.inverse_mass - 1.).abs() > 1e-10
                || b.local.len() != part.cells.len()
                || b.local
                    .iter()
                    .zip(&part.cells)
                    .any(|(&p, c)| (p + b.com).distance_squared(c.center) > 1e-18 * pitch * pitch)
            {
                return Err("different segment geometry");
            }
        }
        // Compute energy in the moving centre-of-mass frame to avoid
        // subtracting two large, nearly equal energies at speed.
        let velocity = self.center_velocity(h);
        let budget: f64 = h
            .indices()
            .map(|i| {
                let b = &self.bodies[i];
                let spin = b.rotation.inverse() * b.node.spin;
                (b.node.velocity - velocity).length_squared() / b.node.inverse_mass
                    + spin.dot(b.inertia * spin)
            })
            .sum();
        animal.inherit_fall(self, h, budget.max(0.));
        Ok(())
    }
}

/// Drives a single fallen walker in its own Scene. Start a fresh GetUp
/// on each fall. The passive interval allows impact and joint folding.
/// Gathering needs a real supporting reaction and working actuators.
/// Rising and replanting then use Animal's normal contact solver.
#[derive(Default)]
pub struct GetUp {
    elapsed: f64,
    effort: f64,
}
crate::checkpoint::fields!(GetUp => GetUp::validate_motion; elapsed, effort);
impl GetUp {
    fn validate_motion(&self) -> Result<(), &'static str> {
        if self.effort < 0. || self.effort > self.elapsed {
            return Err("invalid get-up timing");
        }
        Ok(())
    }

    pub fn gathering(&self) -> bool {
        self.effort > 0.
    }

    /// Advance the scene by one fixed tick. On true the state is already
    /// in the animal. Discard this scene and start Animal::step NEXT tick.
    /// Leave drive.enabled off to stay limp. A severed rig stays physical.
    #[must_use]
    pub fn step(
        &mut self,
        scene: &mut Scene,
        h: Handle,
        animal: &mut Animal,
        terrain: &impl Terrain,
        drive: Drive,
    ) -> bool {
        let g = f64::from(GRAVITY);
        let tau = (animal.rig().clearance / g).sqrt();
        self.elapsed += TICK;
        let ready = drive.enabled
            && self.elapsed >= 0.40 + tau
            && (animal.rig().is_crawler()
                || animal.feet().iter().filter(|f| f.strength() > 0.).count() >= 2)
            && scene.can_resume(h, animal)
            && supported(scene, h, tau);
        if ready {
            self.effort += TICK;
            let ramp = (self.effort / (0.4 * tau)).min(1.);
            gather(scene, h, animal, terrain, drive.heading, ramp);
        } else if self.gathering() {
            // Joint targets persist between scene steps. Turning off
            // the motors must release even the last requested torque.
            for i in h.indices().skip(1) {
                scene.drive(i, Q::IDENTITY, 0.);
            }
            // A single tick without a reaction is common when a limb
            // changes contacts. It supplies no work and cannot trigger
            // transfer, but need not erase a whole planting attempt.
            self.effort = if drive.enabled && scene.can_resume(h, animal) {
                (self.effort - 2. * TICK).max(0.)
            } else {
                0.
            };
        }
        scene.step(terrain);
        ready
            && self.effort >= 0.14 + 0.62 * tau
            && supported(scene, h, tau)
            && scene.resume_animal(h, animal).is_ok()
    }
}

fn supported(scene: &Scene, h: Handle, tau: f64) -> bool {
    // Self contact contributes equal and opposite reactions to this sum.
    let load: f64 = h.indices().map(|i| scene.load(i).y).sum();
    let g = f64::from(GRAVITY);
    load > 0.06 * scene.mass(h) * g
        && scene.center_velocity(h).length() < 0.72 * tau * g
        && scene.spin(h.first).length() * tau < 1.45
}

fn gather(
    scene: &mut Scene,
    h: Handle,
    animal: &Animal,
    terrain: &impl Terrain,
    heading: f64,
    ramp: f64,
) {
    let rig = animal.rig();
    let body = scene.pose(h.first);
    let yaw = Q::from_rotation_y(heading);
    let half = 0.5 * rig.pitch;
    let weight = scene.mass(h) * f64::from(GRAVITY) * ramp;
    let load = weight / rig.limbs.len().max(1) as f64;
    let mut k = 1;
    for (leg, f) in rig.limbs.iter().zip(animal.feet()) {
        let hip = if rig.leg_parent(leg) == 0 {
            body.point(leg.socket)
        } else {
            scene.pose(h.part(k)).at
        };
        let reach = leg.max_length();
        let mut offset = leg.rest.with_y(0.);
        if rig.limbs.len() == 2 {
            offset.z = offset.z.abs().max(0.31 * reach).copysign(offset.z);
        }
        let mut goal = (body.at + yaw * offset).with_y(hip.y);
        let tip = h.part(k + 2);
        let strength = f.strength();
        let cap = (0.55 * load).min(leg.force_limit) * strength;
        // Plant where there is a reachable support surface. Level the
        // sole with an ankle torque, also on limbs still moving in air.
        if let Some(y) = terrain.floor(goal, half, reach + half) {
            goal.y = y + 0.85 * half;
            let delta = goal - hip;
            let d = delta.length().clamp(leg.min_length(), reach);
            let target = hip + delta.try_normalize().unwrap_or(-V::Y) * d;
            scene.reach(tip, scene.pose(tip).at, target, cap);
        }
        let relative = scene.pose(h.part(k + 1)).orientation.inverse() * yaw;
        scene.drive(tip, relative, cap * 0.11 * reach);
        k += 3;
    }
    // An arm can push against nearby terrain. Reach reacts on the trunk
    // through the intact chain, with no kinematic pin or world torque.
    for c in &rig.chains {
        let arm = c.motion == ChainMotion::ArmSwing;
        let mut reach = 0.;
        for (_, rest) in &c.links {
            reach += rest.length();
            let torque = if arm { 0.010 } else { 0.025 };
            scene.drive(h.part(k), Q::IDENTITY, torque * weight * rig.clearance);
            k += 1;
        }
        if arm {
            let socket = body.point(c.socket);
            let tip = h.part(k - 1);
            let mut goal = socket + yaw * V::Z * (0.26 * reach).copysign(c.socket.z);
            if let Some(y) = terrain.floor(goal, half, reach) {
                goal.y = y + half;
                if goal.distance(socket) <= reach {
                    scene.reach(tip, scene.pose(tip).at, goal, 0.21 * weight);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Ground(bool);
    impl Terrain for Ground {
        fn grid(&self) -> VoxelGrid {
            VoxelGrid::DEFAULT
        }
        fn may_block(&self, lo: V, _: V) -> bool {
            self.0 && lo.y <= 0.
        }
        fn material(&self, c: Cell) -> Material {
            if self.0 && c.y < 0 {
                Material::Sand
            } else {
                Material::Air
            }
        }
    }

    fn check_transfer(s: &Scene, h: Handle, a: &Animal) {
        for (x, y) in s.poses(h).iter().zip(a.poses()) {
            assert_eq!(x.at, y.at);
            assert_eq!(x.orientation, y.orientation);
        }
        let input: f64 = h
            .indices()
            .map(|i| {
                let b = &s.bodies[i];
                let w = b.rotation.inverse() * b.node.spin;
                b.node.velocity.length_squared() / b.node.inverse_mass + w.dot(b.inertia * w)
            })
            .sum();
        let mut p = a.base_mass() * a.velocity();
        let mut output = p.dot(a.velocity()) + a.spin().dot(a.world_inertia() * a.spin());
        for (leg, f) in a.rig().limbs.iter().zip(a.feet()) {
            let m = leg.pieces[2].mass(a.rig().pitch);
            p += m * f.velocity;
            output += m * f.velocity.length_squared();
        }
        assert!(s.momentum(h, a.body().at).0.distance(p) < 1e-8);
        assert!(
            output <= input + 1e-8,
            "introduced energy: {output} vs {input}"
        );
    }

    #[test]
    fn solved_motion_survives_a_reverse_handoff_and_incompatible_rigs_are_rejected() {
        let mut s = Scene::default();
        let mut a = Animal::new(humanoid::rig(68), V::new(-300., 8., 2200.)).unwrap();
        let h = s.insert_animal(&a).unwrap();
        s.boost(h, V::new(1., -2., 0.4));
        s.push(h.part(0), a.body().at + V::Y * 0.45, V::Z * 30.);
        for _ in 0..24 {
            s.step(&Ground(false));
        }
        // A post-solve impulse has not moved any pose yet.
        s.push(h.part(6), s.pose(h.part(6)).at, V::X * 0.8);
        s.resume_animal(h, &mut a).unwrap();
        check_transfer(&s, h, &a);
        assert!(a.spin().length() > 0.05 && a.velocity().y < -2.);
        let mut other = Animal::new(meerkat::rig(68), V::ZERO).unwrap();
        assert!(s.resume_animal(h, &mut other).is_err());
        assert_eq!(other.body().at, V::ZERO);
    }

    #[test]
    fn unsupported_disabled_or_severed_walkers_cannot_get_up() {
        let mut a = Animal::new(meerkat::rig(68), V::Y).unwrap();
        let mut s = Scene::default();
        let h = s.insert_animal(&a).unwrap();
        let mut get_up = GetUp {
            elapsed: 3.,
            ..GetUp::default()
        };
        for _ in 0..4 {
            assert!(!get_up.step(&mut s, h, &mut a, &Ground(false), Drive::default()));
        }
        assert!(!get_up.gathering());
        let limp = Drive {
            enabled: false,
            ..Drive::default()
        };
        for _ in 0..200 {
            assert!(!get_up.step(&mut s, h, &mut a, &Ground(true), limp));
        }
        assert!(!get_up.gathering());
        assert!(s.sever(h.part(1)));
        assert!(s.resume_animal(h, &mut a).is_err());
        assert!(!get_up.step(&mut s, h, &mut a, &Ground(true), Drive::default()));
        assert!(!get_up.gathering());
    }

    #[test]
    fn physical_fall_gathers_under_load_then_stands_and_walks() {
        let floor = Ground(true);
        let mut failures = vec![];
        for (r, speed) in [
            (humanoid::rig(68), 0.),
            (humanoid::rig(68), 0.8),
            (meerkat::rig(68), 0.25),
        ] {
            let clearance = r.clearance;
            let mut a = Animal::new(r, V::Y * clearance).unwrap();
            let forward = Drive {
                velocity: V::X * speed,
                ..Drive::default()
            };
            for _ in 0..144 {
                a.step(&floor, forward);
            }
            let mut s = Scene::default();
            let h = s.insert_animal(&a).unwrap();
            let mut get_up = GetUp::default();
            let mut low = clearance;
            let mut active = false;
            let mut handed = false;
            for _ in 0..720 {
                let ready = get_up.step(&mut s, h, &mut a, &floor, Drive::default());
                low = low.min(s.pose(h.first).at.y);
                active |= get_up.gathering();
                if ready {
                    check_transfer(&s, h, &a);
                    handed = true;
                    break;
                }
            }
            let base = a.body();
            if handed {
                for _ in 0..1440 {
                    a.step(&floor, Drive::default());
                }
            }
            let upright = (a.body().orientation * V::Y).y;
            let height = a.body().at.y / clearance;
            let planted = a.feet().iter().any(|f| f.grounded);
            let start = a.body().at;
            if !(handed
                && active
                && low < 0.9 * clearance
                && !a.recovering()
                && planted
                && height > 0.88
                && upright > 0.95
                && a.velocity().length() < 0.35)
            {
                failures.push(format!(
                    "{} speed {speed}: active={active}, low={low:.3}, handed={handed}, \
                    handoff={base:.3?}, planted={planted}, height={height:.3}, up={upright:.3}, \
                    velocity={:.3?}, recovering={}, effort={:.3}",
                    a.rig().trunk.name,
                    a.velocity(),
                    a.recovering(),
                    get_up.effort
                ));
                continue;
            }
            for _ in 0..360 {
                a.step(
                    &floor,
                    Drive {
                        velocity: V::X * 0.26,
                        ..Drive::default()
                    },
                );
            }
            assert!(a.body().at.x - start.x > 0.16 && !a.recovering());
        }
        assert!(failures.is_empty(), "{}", failures.join("\n"));
    }

    #[test]
    fn held_walk_resumes_forward_after_a_loaded_double_stance() {
        let rig = humanoid::rig(68);
        let clearance = rig.clearance;
        let mut a = Animal::new(rig, V::Y * clearance).unwrap();
        let walk = Drive {
            velocity: V::X * 0.80,
            ..Drive::default()
        };
        let ground = Ground(true);
        for _ in 0..144 {
            a.step(&ground, walk);
        }
        let mut s = Scene::default();
        let h = s.insert_animal(&a).unwrap();
        let mut up = GetUp::default();
        assert!((0..720).any(|_| up.step(&mut s, h, &mut a, &ground, walk)));
        assert!(a.recovering());
        for _ in 0..1440 {
            a.step(&ground, walk);
            if !a.recovering() {
                break;
            }
        }
        assert!(!a.recovering(), "still replanting at {:?}", a.body());
        assert!(a.velocity().length() < 0.3 && a.body().at.y > 0.85 * clearance);
        let from = a.body().at;
        for _ in 0..360 {
            a.step(&ground, walk);
        }
        assert!(
            a.body().at.x - from.x > 0.25 && !a.recovering(),
            "held walk displaced {:?} at {:?}",
            a.body().at - from,
            a.velocity()
        );
    }
}
