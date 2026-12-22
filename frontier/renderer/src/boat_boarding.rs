//! The walker and the vessel exchange ownership at the middle seat.
//! Walking to/from the gunwale is an external actuator. The eye is a
//! clearance and reach test, never a lever arm for an instantaneous shove.
use super::*;
use crate::physics::contact::{Exchange, Site};

#[path = "boat_swimmer.rs"]
mod swimmer;

pub(super) fn passenger() -> physics::Mass {
    let kg = crate::walking::PLAYER_KG;
    physics::Mass {
        kg,
        // Preserve the seat coordinate used by the original f32 model.
        center: (Vec3::Y * 0.69).as_dvec3(),
        inertia: glam::DMat3::from_diagonal(DVec3::new(0.08, 0.045, 0.06)) * kg,
    }
}

impl Boat {
    // Keep the voxel bag mass attached to the seated passenger. The
    // walker applies this same mass through contact after leaving.
    pub(super) fn pack(&self) -> physics::Mass {
        let center = passenger().center + DVec3::new(0., 0.075, -0.16);
        let mut bag = physics::Mass::point(self.carried_kg, center);
        bag.inertia = glam::DMat3::from_diagonal(
            crate::physics::cuboid(DVec3::new(0.3, 0.32, 0.125)) * self.carried_kg,
        );
        bag
    }
    fn rider(&self) -> physics::Mass {
        passenger().join(self.pack())
    }
    pub(crate) fn set_carried_kg(&mut self, kg: f64) {
        if !self.trial() || self.carried_kg == kg || !kg.is_finite() || kg < 0. {
            return;
        }
        self.carried_kg = kg;
        if self.aboard() {
            self.update_payload(self.hull.com);
        }
    }
    pub(crate) fn walk_speed_factor(&self) -> f64 {
        (passenger().kg / (passenger().kg + self.carried_kg)).sqrt()
    }
    pub(crate) fn standing_origin(&self) -> DVec3 {
        let (pivot, rot) = self.poses()[0];
        pivot + rot.as_dquat().normalize() * DVec3::Y * (5.5 * f64::from(E))
    }

    pub(crate) fn rewind_pose(&mut self, start: crate::destruction::Pose, fraction: f64) {
        let (rotation, spin) = crate::falling_body::rigid_rotation::rewind(
            self.hull.rigid,
            start.orientation,
            self.rot,
            self.rot * self.omega,
            fraction as f32,
        );
        self.center = start.center.lerp(self.center, fraction);
        self.rot = rotation;
        self.omega = self.rot.conjugate() * spin;
    }

    pub(crate) fn node(&self) -> physics::contact::graph::Node {
        let frame = glam::DMat3::from_quat(self.rot.as_dquat().normalize());
        physics::contact::graph::Node {
            id: self.runtime_id,
            center: self.center,
            velocity: self.vel.as_dvec3(),
            spin: frame * self.omega.as_dvec3(),
            inverse_mass: 1. / f64::from(self.hull.mass),
            inverse_inertia: frame * self.hull.rigid.inverse * frame.transpose(),
        }
    }

    pub(crate) fn contact_site(&self, point: DVec3) -> Site {
        self.node().site(point)
    }

    pub(crate) fn contact_reaction(&mut self, site: Site, j: DVec3) {
        let inv = self.rot.as_dquat().normalize().conjugate();
        self.vel += (j * site.inverse_mass).as_vec3();
        self.omega += (inv * (site.inverse_inertia * site.arm.cross(j))).as_vec3();
    }

    // Side contact allows sliding. Actual foot support admits friction
    // proportional to the normal impulse. The character stays upright.
    // Do not exchange momentum with a seat that is already in the hull.
    pub(crate) fn swimmer_contact(
        &mut self,
        cell: Cell,
        axis: usize,
        speed: f64,
        tangent: DVec3,
    ) -> Option<DVec3> {
        if self.aboard() || !physics::enabled() || speed == 0. {
            return None;
        }
        let mut n = DVec3::ZERO;
        n[axis] = speed.signum();
        let face = DVec3::from_array(cell.center_m()) - n * (0.5 * frontier_world::voxel_size());
        Some(self.exchange_swimmer(face, n, tangent + n * speed.abs()))
    }

    fn exchange_swimmer(&mut self, face: DVec3, n: DVec3, velocity: DVec3) -> DVec3 {
        let hull = self.contact_site(face);
        let walker = Site {
            velocity,
            inverse_mass: (passenger().kg + self.carried_kg).recip(),
            ..Site::FIXED
        };
        let friction = if n.y < -0.7 { 0.45 } else { 0. };
        let impulse = Exchange::stop(hull, walker, n, friction).impulse;
        self.contact_reaction(hull, impulse);
        -impulse * walker.inverse_mass
    }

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
        let rider = self.rider();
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
        let rider = self.rider();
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
        b.hull.holds.first_mut().unwrap().fluid.exchange(0.085);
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
    fn swimming_sweep_transfers_momentum_only_on_the_gunwale() {
        use crate::walking::WalkingCamera;
        if !physics::enabled() {
            return;
        }
        for blocked in [true, false] {
            let (mut boat, pieces) = Boat::configured(false, true);
            boat.rot = Quat::IDENTITY;
            boat.initialized = true;
            let eye = boat.center + DVec3::new(1.25, -0.1, 0.6);
            assert!(boat.disembark(eye).is_some());
            let mut models = crate::mining::Mining::default();
            models.ingest_detached(pieces, Vec3::ZERO, 7);
            let (pivot, rotation) = boat.poses()[0];
            let model = &mut models.detached[0];
            model.set_model_pose(pivot, rotation);
            let mut walker = WalkingCamera::default();
            walker.leave_seat(eye.to_array(), [0.; 3]);
            walker.water_input(Some(0.), false, [0.; 2]);
            let mut p = eye.to_array();
            let mut incoming = 0.;
            for _ in 0..60 {
                // At the waterline, buoyancy changes the stroke resistance.
                // Recover the actual incident speed from an unobstructed
                // controller tick with the same immersion and input.
                let mut free = WalkingCamera::default();
                free.leave_seat(p, [0.; 3]);
                free.water_input(Some(0.), false, [0.; 2]);
                free.advance_presented_sampled(p, [-3.3, 0.], false, 1. / 120., false, |_| {
                    Material::Air
                });
                incoming = free.velocity()[0];
                p = walker.advance_with_hull(
                    p,
                    [-3.3, 0.],
                    false,
                    1. / 120.,
                    false,
                    Some((&mut boat, model.model_collider())),
                    |cell| {
                        if blocked && cell.x == 14 {
                            Material::Stone
                        } else {
                            Material::Air
                        }
                    },
                );
                if boat.vel != Vec3::ZERO {
                    break;
                }
            }
            assert!(p[0] < eye.x);
            if blocked {
                assert_eq!(boat.vel, Vec3::ZERO);
                assert_eq!(boat.omega, Vec3::ZERO);
                continue;
            }
            assert!(boat.vel.x < 0. && boat.omega.y.abs() > 0.);
            let outgoing = walker.velocity()[0];
            assert!(outgoing > incoming && outgoing <= 0.);
            let balance = passenger().kg * (outgoing - incoming)
                + f64::from(boat.vel.x) * f64::from(boat.hull.mass);
            assert!(balance.abs() < 1e-4, "momentum residual {balance}");
        }
    }

    #[test]
    fn receding_hull_and_seated_rider_receive_no_extra_contact() {
        let mut boat = launch();
        let cell = Cell::from_meters(boat.center.to_array());
        assert_eq!(boat.swimmer_contact(cell, 0, 2., DVec3::ZERO), None);
        if !physics::enabled() {
            return;
        }
        boat.disembark(boat.exit_eye(1.)).unwrap();
        boat.vel = Vec3::X * 2.;
        boat.omega = Vec3::ZERO;
        assert_eq!(
            boat.swimmer_contact(cell, 0, 1., DVec3::ZERO),
            Some(DVec3::ZERO)
        );
        assert_eq!(boat.vel, Vec3::X * 2.);
        assert_eq!(boat.omega, Vec3::ZERO);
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
        b.hull.holds.first_mut().unwrap().fluid.exchange(0.015);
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
