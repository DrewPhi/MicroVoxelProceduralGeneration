//! Common SI conventions. Keep 6.3 gameplay calibrations explicit while comparing
//! against the frozen binary. No render or terrain resource belongs to this module.
use glam::{DMat3, DVec3, Vec3};
pub mod air;
pub mod contact;
pub mod hinge;
mod hold;
pub mod liquid;
pub mod machine;
mod mass;
mod presentation;
pub use hold::Hold;
pub use presentation::{FrameAdmission, FrameRequest, Presentation, SceneTime};
mod rotation;
pub use mass::Mass;
pub use rotation::{point_inertia, Rotation};
pub const GRAVITY: f32 = 9.80665;
pub const ROUNDED_GRAVITY: f32 = 9.81;
pub const CHARACTER_GRAVITY: f64 = 20.;
pub const PLANK_DENSITY: f32 = 355.;
pub const HZ: u64 = 720;
pub const BODY: u64 = 8;
pub const VEHICLE: u64 = 6;
pub const TOOL: u64 = 3;
pub const fn seconds(period: u64) -> f32 {
    period as f32 / HZ as f32
}

/// Integer deadlines and a fractional input remainder. A frame can deliver at
/// most 100 ms of work. Longer stalls leave debt for subsequent frames.
#[derive(Default, Clone, Copy, Debug)]
pub struct Clock {
    pub tick: u64,
    pub debt: u64,
    pub fraction: f64,
}

impl Clock {
    pub fn advance(&mut self, seconds: f32, period: u64) -> u64 {
        self.accrue(seconds);
        self.take(period)
    }

    /// Workers accrue time even while the previous request is in flight.
    pub fn accrue(&mut self, seconds: f32) {
        // A 120 Hz scene slice represents exactly six integer deadlines.
        // Counting the rounded f32 as elapsed time adds phantom ticks on long runs.
        if seconds == SceneTime::DT {
            self.debt = self.debt.saturating_add(VEHICLE);
        } else if seconds.is_finite() && seconds > 0. {
            let ticks = seconds as f64 * HZ as f64 + self.fraction;
            self.fraction = ticks.fract();
            self.debt = self.debt.saturating_add(ticks as u64);
        }
    }

    /// Commit up to one admission window of complete ticks.
    pub fn take(&mut self, period: u64) -> u64 {
        assert!(period > 0 && period <= HZ / 10);
        let jobs = self.debt.min(HZ / 10) / period;
        self.debt -= jobs * period;
        self.tick = self.tick.saturating_add(jobs * period);
        jobs
    }
    pub fn pending_seconds(self) -> f64 {
        (self.debt as f64 + self.fraction) / HZ as f64
    }
}

/// Second moment of a point translated from the rotation origin, per kg.
pub fn parallel_axis(r: DVec3) -> DMat3 {
    DMat3::from_diagonal(DVec3::splat(r.length_squared()))
        - DMat3::from_cols(r * r.x, r * r.y, r * r.z)
}

/// Diagonal principal moments of an axis-aligned homogeneous box, per kg.
pub fn cuboid(size: DVec3) -> DVec3 {
    let square = size * size;
    (DVec3::splat(square.element_sum()) - square) / 12.
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Load {
    pub force: Vec3,
    pub moment: Vec3,
}
impl Load {
    pub fn apply(&mut self, force: Vec3, arm: Vec3) {
        self.force += force;
        self.moment += arm.cross(force);
    }
}

/// Inclusive swept broad phase. Touching a face or a corner remains a
/// candidate. Exact hit ownership stays with the native narrow phase.
#[inline]
pub fn meets_box(start: DVec3, end: DVec3, min: DVec3, max: DVec3) -> bool {
    if start.max(end).cmplt(min).any() || start.min(end).cmpgt(max).any() {
        return false;
    }
    let delta = end - start;
    let mut near: f64 = 0.;
    let mut far: f64 = 1.;
    for axis in 0..3 {
        if delta[axis] == 0. {
            continue;
        }
        let (a, b) = (
            (min[axis] - start[axis]) / delta[axis],
            (max[axis] - start[axis]) / delta[axis],
        );
        near = near.max(a.min(b));
        far = far.min(a.max(b));
    }
    near <= far
}

/// Work in the normal coordinate for an impulse stopping relative motion.
/// The closing speed and impulse are positive magnitudes.
#[inline]
pub fn stopping_work(closing: f32, impulse: f32) -> f32 {
    0.5 * closing.max(0.) * impulse.max(0.)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn half_hour_with_stall_has_no_lost_work() {
        for period in [BODY, VEHICLE, TOOL] {
            let mut c = Clock::default();
            let mut jobs = 0;
            for i in 0..(1800 * 60) {
                if (601..615).contains(&i) {
                    continue;
                }
                jobs += c.advance(if i == 600 { 0.25 } else { 1. / 60. }, period);
                if i == 600 {
                    assert!(c.pending_seconds() >= 0.15);
                }
                if i == 6100 {
                    assert!(c.pending_seconds() < seconds(period) as f64);
                }
            }
            assert_eq!(jobs * period, 1800 * HZ);
            assert_eq!(c.tick, 1800 * HZ);
            assert!(c.pending_seconds() < 0.0001);
        }
    }

    #[test]
    fn cuboid_equals_native_cells_at_offset() {
        for edge in [0.0625, 0.2] {
            let offset = DVec3::new(-5., 3., 1.);
            let mut sum = DMat3::ZERO;
            for x in -2..=2 {
                for y in -1..=1 {
                    let r = offset + DVec3::new(x as f64, y as f64, 0.) * edge;
                    sum += parallel_axis(r) + DMat3::from_diagonal(cuboid(DVec3::splat(edge)));
                }
            }
            let reference =
                parallel_axis(offset) + DMat3::from_diagonal(cuboid(DVec3::new(5., 3., 1.) * edge));
            assert!((sum * (1. / 15.)).abs_diff_eq(reference, 1e-11));
        }
    }
}
