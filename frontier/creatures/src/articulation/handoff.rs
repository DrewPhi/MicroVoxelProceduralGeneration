//! Transfer solved rigid-base and paw velocities into a full articulation.
//! Pose differences would include overlap correction and miss any impulse
//! delivered after the last position update.
use super::{parallel_axis, Animal, Handle, Pose, Scene, M, V};

#[derive(Clone, Copy)]
struct Base {
    origin: V,
    velocity: V,
    spin: V,
    mass: f64,
    inertia: M,
}
impl Base {
    fn new(animal: &Animal) -> Self {
        Self {
            origin: animal.body().at,
            velocity: animal.velocity(),
            spin: animal.spin(),
            mass: animal.base_mass(),
            inertia: animal.world_inertia(),
        }
    }
    fn at(self, point: V) -> V {
        self.velocity + self.spin.cross(point - self.origin)
    }
}

#[derive(Clone, Copy)]
struct Paw {
    point: V,
    velocity: V,
    mass: f64,
}
fn paws(a: &Animal) -> impl Iterator<Item = Paw> + Clone + '_ {
    a.feet().iter().zip(&a.rig().limbs).map(move |(f, l)| Paw {
        point: f.at,
        velocity: f.velocity,
        mass: l.pieces[2].mass(a.rig().pitch),
    })
}

impl Scene {
    /// Copy an animal into a passive articulation at its current pose.
    /// Stop advancing the reduced animal if the articulation takes over.
    /// The source's linear momentum is preserved. If the new inertia
    /// cannot carry all its angular momentum within the original kinetic
    /// energy, spin is reduced. Internal motion uses any remaining energy.
    pub fn insert_animal(&mut self, a: &Animal) -> Result<Handle, &'static str> {
        let base = Base::new(a);
        let poses = a.poses();
        let h = self.insert(a.rig(), &poses)?;
        if a.rig().is_crawler() {
            // The crawler already solves an independent point mass per
            // part. Carry those momenta directly into the segment COMs.
            let velocities = std::iter::once(a.velocity()).chain(a.secondary_velocities());
            for (i, v) in h.indices().zip(velocities) {
                self.bodies[i].node.velocity = v;
            }
            return Ok(h);
        }
        self.seed_twist(h.first, base.origin, base.velocity, base.spin);

        let mut k = 1;
        for paw in paws(a) {
            self.seed_leg(h.part(k), &poses[k..k + 3], base, paw);
            k += 3;
        }

        // Each chain exposes the solved speed at its distal pivot. Fit
        // the transverse component, inheriting twist about the bone.
        let mut velocities = a.secondary_velocities();
        for chain in &a.rig().chains {
            let mut root = a.body().point(chain.socket);
            let mut v = base.at(root);
            for (_, rest) in &chain.links {
                let end = poses[k].at;
                let arm = end - root;
                let dv = velocities.next().unwrap() - v - base.spin.cross(arm);
                let spin = base.spin
                    + arm.cross(dv) / arm.length_squared().max(0.04 * rest.length_squared());
                self.seed_twist(h.part(k), root, v, spin);
                root = end;
                v += spin.cross(arm);
                k += 1;
            }
        }
        self.reconcile(h, base, paws(a));
        Ok(h)
    }

    /// Move one leg into a separate three-part articulation, leaving
    /// the remaining animal under its reduced controller. Indices shift
    /// as in Animal::detach_leg. The two systems share terrain only.
    pub fn detach_leg(&mut self, a: &mut Animal, leg: usize) -> Result<Handle, &'static str> {
        let paw = paws(a).nth(leg).ok_or("unknown leg")?;
        let mut base = Base::new(a);
        let poses = a.poses();
        let start = 1 + 3 * leg;
        let h = self.insert_chain(
            a.rig().pitch,
            &a.rig().limbs[leg].pieces,
            &poses[start..start + 3],
        )?;
        if let Err(e) = a.detach_leg(leg) {
            // The chain has just been appended and is not yet published.
            self.bodies.truncate(h.first);
            self.joints.truncate(h.first);
            return Err(e);
        }
        // The reduced rig accounts for upper and lower leg mass in
        // the base. Only their share and this paw are leaving it.
        base.mass -= a.base_mass();
        base.inertia -= a.world_inertia();
        self.seed_leg(h.first, &poses[start..start + 3], base, paw);
        self.reconcile(h, base, std::iter::once(paw));
        Ok(h)
    }

    fn seed_twist(&mut self, i: usize, point: V, velocity: V, spin: V) {
        let n = &mut self.bodies[i].node;
        n.velocity = velocity + spin.cross(n.center - point);
        n.spin = spin;
    }

    fn seed_leg(&mut self, i: usize, poses: &[Pose], base: Base, paw: Paw) {
        let hip = poses[0].at;
        let knee = poses[1].at;
        let u = knee - hip;
        let v = paw.point - knee;
        // Minimum-norm angular rates for du × u + dv × v = paw slip
        // relative to rigid base motion. Damping regularizes a straight
        // knee, where no instantaneous bend can provide axial motion.
        let damping = 1e-4 * (u.length_squared() + v.length_squared()).max(1e-12);
        let gram = parallel_axis(u) + parallel_axis(v) + M::IDENTITY * damping;
        let w = gram.inverse() * (paw.velocity - base.at(paw.point));
        let upper = base.spin + u.cross(w);
        let lower = base.spin + v.cross(w);
        let hip_v = base.at(hip);
        let knee_v = hip_v + upper.cross(u);
        self.seed_twist(i, hip, hip_v, upper);
        self.seed_twist(i + 1, knee, knee_v, lower);
        self.seed_twist(
            i + 2,
            paw.point,
            knee_v + lower.cross(v),
            V::Y * base.spin.y,
        );
    }

    fn reconcile(&mut self, h: Handle, base: Base, feet: impl Iterator<Item = Paw> + Clone) {
        // Spatial momentum in world axes about the same base origin.
        // The reduced system has one frozen proximal inertia plus point
        // masses at each paw. Secondary chains are already in the base.
        let mut linear = base.mass * base.velocity;
        let mut angular = base.inertia * base.spin;
        for f in feet.clone() {
            let p = f.mass * f.velocity;
            linear += p;
            angular += (f.point - base.origin).cross(p);
        }

        // Work in relative coordinates for distant world positions.
        let mass = self.mass(h);
        let center = h
            .indices()
            .map(|i| {
                let n = self.bodies[i].node;
                (n.center - base.origin) / n.inverse_mass
            })
            .sum::<V>()
            / mass;
        let mut inertia = M::ZERO;
        for i in h.indices() {
            let b = &self.bodies[i];
            let r = M::from_quat(b.rotation);
            inertia += r * b.inertia * r.transpose()
                + parallel_axis(b.node.center - base.origin - center) / b.node.inverse_mass;
        }
        let inverse = inertia.inverse();
        let velocity = linear / mass;
        let mut spin = inverse * (angular - center.cross(linear));

        // All energy terms here are doubled. Remove translation first,
        // then reserve the minimum energy for the requested angular
        // momentum. Holding the visible poses fixed changes the mass
        // distribution, so even the rigid solution can exceed the budget.
        let budget = base.spin.dot(base.inertia * base.spin)
            + base.mass * (base.velocity - velocity).length_squared()
            + feet
                .map(|f| f.mass * (f.velocity - velocity).length_squared())
                .sum::<f64>();
        let cost = spin.dot(inertia * spin);
        if cost > budget.max(0.) {
            spin *= (budget.max(0.) / cost).sqrt();
        }

        // Remove the common rigid motion from the seed. This leaves
        // zero net momentum and preserves velocity continuity at each
        // joint. Scaling those relative rates cannot disturb either.
        let (p, l) = self.momentum(h, base.origin);
        let seed_spin = inverse * (l - center.cross(p));
        let mut relative = 0.;
        for i in h.indices() {
            let b = &mut self.bodies[i];
            let n = &mut b.node;
            n.velocity -= p / mass + seed_spin.cross(n.center - base.origin - center);
            n.spin -= seed_spin;
            let local = b.rotation.inverse() * n.spin;
            relative += n.velocity.length_squared() / n.inverse_mass + local.dot(b.inertia * local);
        }
        let left = (budget - cost).max(0.);
        let scale = if relative > left {
            (left / relative).sqrt()
        } else {
            1.
        };
        for i in h.indices() {
            let n = &mut self.bodies[i].node;
            n.velocity =
                velocity + spin.cross(n.center - base.origin - center) + n.velocity * scale;
            n.spin = spin + n.spin * scale;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{fox, humanoid, meerkat, spider, Cell, Drive, Material, Rig, Terrain, VoxelGrid};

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

    fn moving(rig: Rig) -> Animal {
        let at = V::Y * rig.clearance;
        let mut a = Animal::new(rig, at).unwrap();
        for _ in 0..168 {
            a.step(
                &Flat,
                Drive {
                    velocity: V::X * 0.42,
                    ..Drive::default()
                },
            );
        }
        a
    }

    fn source(a: &Animal) -> (V, f64) {
        let mut linear = a.base_mass() * a.velocity();
        let mut twice = a.base_mass() * a.velocity().length_squared()
            + a.spin().dot(a.world_inertia() * a.spin());
        for f in paws(a) {
            linear += f.mass * f.velocity;
            twice += f.mass * f.velocity.length_squared();
        }
        (linear, 0.5 * twice)
    }

    fn energy(scene: &Scene, h: Handle) -> f64 {
        h.indices()
            .map(|i| {
                let b = &scene.bodies[i];
                let local = b.rotation.inverse() * b.node.spin;
                0.5 * (b.node.velocity.length_squared() / b.node.inverse_mass
                    + local.dot(b.inertia * local))
            })
            .sum()
    }

    fn check_joints(s: &Scene, h: Handle) {
        for i in h.indices() {
            if let Some(j) = &s.joints[i] {
                let child = &s.bodies[i];
                let p = child.node.center + child.rotation * j.anchors[0];
                let slip = s.point_velocity(i, p) - s.point_velocity(j.parent, p);
                assert!(slip.length() < 1e-8, "pin velocity mismatch {i}: {slip:?}");
            }
        }
    }

    #[test]
    fn zero_tick_shove_preserves_linear_and_angular_impulse() {
        // Exact inertia match. Neither position nor orientation has
        // changed when we switch systems, so a pose derivative is zero.
        let mut rig = meerkat::rig(68);
        rig.limbs.clear();
        rig.chains.clear();
        rig.trunk.cells.truncate(1);
        rig.trunk.cells[0].center = V::ZERO;
        let origin = V::new(-3200., 3., 1024.);
        let mut a = Animal::new(rig, origin).unwrap();
        let impulse = V::X * 0.2;
        let point = origin + 0.02 * V::Y;
        a.push(point, impulse);
        let mut s = Scene::default();
        let h = s.insert_animal(&a).unwrap();
        let (p, l) = s.momentum(h, origin);
        assert!(p.distance(impulse) < 1e-10);
        assert!(l.distance((point - origin).cross(impulse)) < 1e-10);
        assert!((energy(&s, h) - source(&a).1).abs() < 1e-10);
    }

    #[test]
    fn positional_paw_correction_does_not_become_launch_velocity() {
        let rig = meerkat::rig(68);
        let at = V::Y * (rig.clearance - 0.01);
        let mut a = Animal::new(rig, at).unwrap();
        let y = a.feet()[0].at.y;
        a.step(
            &Flat,
            Drive {
                enabled: false,
                ..Drive::default()
            },
        );
        assert!(a.feet()[0].at.y - y > 0.009);
        let mut s = Scene::default();
        let h = s.insert_animal(&a).unwrap();
        let (p, e) = source(&a);
        assert!(s.momentum(h, a.body().at).0.distance(p) < 1e-9);
        assert!(energy(&s, h) <= e + 1e-9);
        check_joints(&s, h);
    }

    #[test]
    fn switching_mid_stride_is_continuous_and_within_the_energy_budget() {
        for rig in [meerkat::rig(68), fox(0), humanoid::rig(68), spider(179)] {
            let a = moving(rig);
            let mut s = Scene::default();
            let h = s.insert_animal(&a).unwrap();
            for (before, after) in a.poses().iter().zip(s.poses(h)) {
                assert!(before.at.distance(after.at) < 1e-9);
                assert_eq!(before.orientation, after.orientation);
            }
            let (p, e) = source(&a);
            assert!(p.length() > 0.01);
            assert!(s.momentum(h, a.body().at).0.distance(p) < 1e-9);
            assert!(energy(&s, h) <= e + 1e-9);
            check_joints(&s, h);
        }
    }

    #[test]
    fn severed_leg_only_receives_departing_mass_and_motion() {
        let mut a = moving(meerkat::rig(68));
        let (before, e) = source(&a);
        let mass = a.mass();
        let mut s = Scene::default();
        let h = s.detach_leg(&mut a, 0).unwrap();
        let (after, remaining) = source(&a);
        assert!((mass - a.mass() - s.mass(h)).abs() < 1e-9);
        assert!(s.momentum(h, a.body().at).0.distance(before - after) < 1e-9);
        assert!(remaining + energy(&s, h) <= e + 1e-9);
        check_joints(&s, h);
        let count = s.bodies.len();
        assert!(s.detach_leg(&mut a, 1).is_err());
        assert!(s.detach_leg(&mut a, 99).is_err());
        assert_eq!(s.bodies.len(), count);
        assert_eq!(s.joints.len(), count);
    }
}
