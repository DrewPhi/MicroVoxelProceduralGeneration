//! Passive contact from a moving native assembly. This transient target
//! exists only between the character sweep and synchronous body updates.
use super::*;
use crate::{
    destruction::Pose,
    falling_body::{sweep, FallingBody},
    physics::contact::Site,
};
use glam::{DMat3, DQuat, IVec3};

#[path = "walking_impact_sweep.rs"]
mod narrow;
#[cfg(test)]
#[path = "walking_impact_tests.rs"]
mod tests;

pub(crate) fn enabled() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| crate::physics::enabled()
        && crate::flags::enabled("FRONTIER_WALKER_IMPACTS", false))
}

pub(crate) struct Walker {
    start: DVec3,
    end: DVec3,
    half: DVec3,
    crouch: f64,
    inverse: f64,
    initial: DVec3,
    velocity: DVec3,
    frame: (f64, f64),
}

pub(crate) struct Hit {
    pub fraction: f64,
    pub point: DVec3,
    /// Unit normal from the falling assembly into the player.
    pub normal: DVec3,
    center: DVec3,
}

impl WalkingCamera {
    pub(crate) fn rubble_target(&mut self, carried: f64) -> Option<Walker> {
        let eye = self.physical_eye()?;
        let previous = self.impact_start.take().unwrap_or(eye);
        let (lo, mut hi) = bounds(eye);
        hi[1] -= self.crouch;
        let half = (DVec3::from_array(hi) - DVec3::from_array(lo)) * 0.5;
        let end = DVec3::from_array(lo) + half;
        let start = end + (DVec3::from_array(previous) - DVec3::from_array(eye));
        let initial = DVec3::from_array(self.velocity());
        Some(Walker {
            start, end, half, crouch: self.crouch,
            inverse: (PLAYER_KG + carried).recip(),
            initial, velocity: initial, frame: (0., 1.),
        })
    }
}

impl Walker {
    pub(crate) fn publish(self, walker: &mut WalkingCamera) {
        let change = self.velocity - self.initial;
        if change != DVec3::ZERO {
            walker.hull_reaction(change);
        }
    }

    pub(crate) fn slice(&mut self, step: usize, total: usize) {
        let dt = 1. / total as f64;
        self.frame = (step as f64 * dt, dt);
    }

    pub(crate) fn sweep(
        &self, body: &FallingBody, before: Pose, after: Pose, step: usize, count: usize,
    ) -> Option<Hit> {
        if before.center == after.center && before.orientation == after.orientation {
            return None;
        }
        let t = |i: usize| self.frame.0 + self.frame.1 * (i as f64 / count as f64);
        let from = self.start.lerp(self.end, t(step));
        let to = self.start.lerp(self.end, t(step + 1));
        if !sweep::reaches(before.center - from, after.center - to,
            f64::from(body.contact_radius()) + self.half.length())
        {
            return None;
        }
        narrow::first(body, before, after, from, to, self.half)
    }

    // An immovable normal exists only at a touching, occupied terrain
    // face. A transient collider, a step probe or a gap is never a pin.
    fn walls(&self, world: &World, hit: &Hit) -> [bool; 3] {
        let eye = hit.center + DVec3::Y * (EYE_HEIGHT - self.half.y);
        std::array::from_fn(|i| {
            let n = hit.normal[i];
            if n.abs() < 1e-10 { return false; }
            let mut solid = |c| world.blocking_material(c).is_blocking();
            let delta = 0.000001 * n.signum();
            sweep_hit(eye.to_array(), self.crouch, i, delta, &mut solid).1.is_some()
        })
    }

    /// Simultaneous unilateral impact with static walls. Each active axis
    /// eliminates exactly that component of player mobility. Adding an
    /// opposing wall can only increase the panel impulse, so each of the
    /// three independent axes enters the active set at most once.
    pub(crate) fn resolve(&mut self, world: &World, site: Site, hit: &Hit) -> Option<DVec3> {
        let n = hit.normal;
        let v = n.dot(site.velocity);
        let u = self.velocity;
        let a = n.dot(site.response(n));
        let b = self.inverse;
        // This is a passive response. The character motor cannot supply a
        // fresh impulse just because an old probe stopped in front of wood.
        if !(v > 0. && a > 0.) { return None; }
        let walls = self.walls(world, hit);
        let mut free = n;
        loop {
            let j = ((v - u.dot(free)) / (a + b * free.length_squared())).max(0.);
            let mut next = u + n * (b * j);
            let mut added = false;
            for i in 0..3 {
                if walls[i] && next[i] * n[i] > 0. {
                    next[i] = 0.;
                    added |= free[i] != 0.;
                    free[i] = 0.;
                }
            }
            if !added {
                if j == 0. { return None; }
                self.velocity = next;
                return Some(-n * j);
            }
        }
    }
}
