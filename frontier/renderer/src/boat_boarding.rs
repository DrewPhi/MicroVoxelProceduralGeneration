//! The walker and the vessel exchange ownership at the middle seat.
//! Walking to/from the gunwale is an external actuator. The eye is a
//! clearance and reach test, never a lever arm for an instantaneous shove.
use super::*;

pub(super) fn passenger() -> physics::Mass {
    let kg = 85.;
    physics::Mass {
        kg,
        // Preserve the seat coordinate used by the original f32 model.
        center: (Vec3::Y * 0.69).as_dvec3(),
        inertia: glam::DMat3::from_diagonal(DVec3::new(0.08, 0.045, 0.06)) * kg,
    }
}

impl Boat {
    pub fn aboard(&self) -> bool {
        self.ashore_spin.is_none()
    }

    fn seat(&self) -> DVec3 {
        self.center
            + self.rot.as_dquat().normalize() * (passenger().center - self.hull.com.as_dvec3())
    }

    /// Suggested standing eye position outside the plank and ahead of
    /// the oarlock. Caller must check terrain and body clearance.
    pub fn exit_eye(&self, side: f64) -> DVec3 {
        let frame = self.rot.as_dquat().normalize();
        let lateral = (frame * DVec3::X).with_y(0.).normalize_or_zero();
        self.seat()
            + lateral * side.signum() * 1.25
            + lateral.cross(DVec3::Y) * 0.95
            + DVec3::Y * (crate::walking::EYE_HEIGHT - 0.82)
    }

    fn reachable(&self, eye: DVec3) -> bool {
        if !self.initialized
            || !self.trial()
            || !eye.is_finite()
            || self.capsize.is_some()
            || (self.rot * Vec3::Y).y < 0.6
        {
            return false;
        }
        let d = eye - self.seat();
        d.x.hypot(d.z) <= 2.15 && d.y.abs() <= 1.85
    }

    /// Detach without a launch impulse. Both the unloaded boat and the
    /// passenger inherit their own point velocity in the old rigid frame.
    pub fn disembark(&mut self, eye: DVec3) -> Option<DVec3> {
        if !self.aboard() || !self.reachable(eye) {
            return None;
        }
        let rider = passenger();
        let rot = self.rot.as_dquat().normalize();
        let omega = self.omega.as_dvec3();
        let v = self.vel.as_dvec3() + rot * omega.cross(rider.center - self.hull.com.as_dvec3());
        // Walking has no rotational degree of freedom. Keep the rider's
        // intrinsic angular momentum separate from the hull while away.
        self.ashore_spin = Some(rot * (rider.inertia * omega));
        self.update_payload(self.hull.com);
        self.bail = false;
        Some(v)
    }

    /// Inelastic capture at the seat. Combine linear momentum and angular
    /// momentum about the new common centre, including the orbital term.
    pub fn reboard(&mut self, eye: DVec3, velocity: DVec3) -> bool {
        let Some(spin) = self.ashore_spin else {
            return false;
        };
        if !self.reachable(eye) || !velocity.is_finite() {
            return false;
        }
        let relative = velocity - self.vel.as_dvec3();
        if relative.length_squared() > 8. * 8. {
            return false;
        }
        let rider = passenger();
        let mass = f64::from(self.hull.mass);
        let fraction = rider.kg / (rider.kg + mass);
        let inv = self.rot.as_dquat().normalize().conjugate();
        let r = rider.center - self.hull.com.as_dvec3();
        let momentum = self.hull.rigid.tensor * self.omega.as_dvec3()
            + inv * spin
            + r.cross(inv * relative) * (mass * fraction);
        let v = self.vel.as_dvec3() + fraction * relative;
        self.ashore_spin = None;
        self.update_payload(self.hull.com);
        self.vel = v.as_vec3();
        self.omega = (self.hull.rigid.inverse * momentum).as_vec3();
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn launch() -> Boat {
        let mut b = Boat::configured(false, true).0;
        b.initialized = true;
        b.center = DVec3::new(1800., 145., -5700.);
        b.rot = Quat::from_rotation_y(0.6) * Quat::from_rotation_z(0.24);
        b.omega = Vec3::new(-0.3, 0.44, 0.25);
        b.vel = Vec3::new(-0.25, 0.8, -1.3);
        b.hull.hold.as_mut().unwrap().fluid.exchange(0.085);
        b.update_payload(b.hull.com);
        b
    }
    // Compare about a common nearby fixed point to avoid subtracting
    // large orbital terms at kilometre-scale world positions.
    fn momentum(b: &Boat, origin: DVec3) -> (DVec3, DVec3) {
        let p = b.vel.as_dvec3() * f64::from(b.hull.mass);
        let l = b.rot.as_dquat().normalize() * (b.hull.rigid.tensor * b.omega.as_dvec3());
        (p, l + (b.center - origin).cross(p))
    }
    fn check(b: &Boat, seat: DVec3, velocity: DVec3, origin: DVec3, full: (DVec3, DVec3)) {
        let (p, l) = momentum(b, origin);
        let rider = passenger().kg * velocity;
        assert!((p + rider - full.0).length() < 1e-4);
        assert!(
            (l + b.ashore_spin.unwrap() + (seat - origin).cross(rider) - full.1).length() < 1e-4
        );
    }
    #[test]
    fn rolling_flooded_boat_releases_and_recaptures_seat_momentum() {
        let mut b = launch();
        let pivot = b.poses()[0].0;
        let seat = b.seat();
        let eye = b.exit_eye(-1.);
        let old = momentum(&b, pivot);
        let old_mass = b.hull.mass;
        let v = b.disembark(eye).unwrap();
        assert_eq!(b.hull.mass, old_mass - 85.);
        assert!(b.poses()[0].0.distance(pivot) < 1e-6);
        assert!(v.distance(b.vel.as_dvec3()) > 0.01);
        check(&b, seat, v, pivot, old);
        assert!(b.disembark(eye).is_none());
        assert!(b.reboard(eye, v));
        assert_eq!(b.hull.mass, old_mass);
        let new = momentum(&b, pivot);
        assert!((old.0 - new.0).length() < 1e-4 && (old.1 - new.1).length() < 1e-4);
        assert!(b.poses()[0].0.distance(pivot) < 1e-6);
        assert!(!b.reboard(eye, v));
    }
    #[test]
    fn swimmer_momentum_and_wet_payload_are_booked_once() {
        let mut b = launch();
        let eye = b.exit_eye(1.);
        b.disembark(eye).unwrap();
        assert!(b.encode(&crate::ocean::Ocean::default()).is_err());
        b.hull.hold.as_mut().unwrap().fluid.exchange(0.015);
        b.update_payload(b.hull.com);
        let seat = b.seat();
        let origin = b.center;
        let (p, l) = momentum(&b, origin);
        let v = DVec3::new(1., -0.3, 0.2);
        let rider = v * passenger().kg;
        let full = (
            p + rider,
            l + b.ashore_spin.unwrap() + (seat - origin).cross(rider),
        );
        assert!(!b.reboard(eye + 5. * DVec3::X, v));
        assert!(!b.reboard(eye, DVec3::NAN));
        assert!(!b.reboard(eye, 100. * DVec3::X));
        assert!(!b.aboard());
        assert!(b.reboard(eye, v));
        let final_state = momentum(&b, origin);
        assert!(
            (final_state.0 - full.0).length() < 1e-4 && (final_state.1 - full.1).length() < 1e-4
        );
        assert!((b.carried_water() - 0.1).abs() < 1e-12);
    }
}
