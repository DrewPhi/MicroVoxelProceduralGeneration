//! Admission at the presentation boundary. Duration keeps the full elapsed
//! wall interval before conversion to the individual solver's time step.
use std::time::Duration;

#[derive(Default)]
pub struct Presentation {
    pub requested: Duration,
    pub admitted: Duration,
    pub peak_debt: Duration,
    pub delayed: u64,
}

impl Presentation {
    pub fn outstanding(&self) -> Duration {
        self.requested - self.admitted
    }

    pub fn advance(&mut self, elapsed: Duration) -> Duration {
        self.requested += elapsed;
        let step = self.outstanding().min(Duration::from_millis(100));
        self.admitted += step;
        let debt = self.outstanding();
        self.peak_debt = self.peak_debt.max(debt);
        self.delayed += u64::from(!debt.is_zero());
        step
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Clock, BODY, TOOL, VEHICLE};
    #[test]
    fn recovering_from_a_quarter_second_hitch_delivers_the_full_interval() {
        for period in [BODY, VEHICLE, TOOL] {
            let mut scheduler = Presentation::default();
            let mut clock = Clock::default();
            for dt in [250, 25, 25, 50, 50, 100] {
                let step = scheduler.advance(Duration::from_millis(dt));
                assert!(step <= Duration::from_millis(100));
                clock.advance(step.as_secs_f32(), period);
            }
            assert_eq!(scheduler.peak_debt, Duration::from_millis(150));
            assert_eq!(scheduler.delayed, 2);
            assert!(scheduler.outstanding().is_zero());
            assert_eq!(clock.tick, 360);
        }
    }
}

/// One scene publication for each vehicle deadline. Downstream 90 Hz bodies
/// and 240 Hz tools keep their own phase, but may never run a whole video
/// frame ahead of the other participants. Remainders use nanoseconds times
/// HZ, so splitting a wall interval cannot change the number of deadlines.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SceneTime {
    tick: u64,
    pending: u128,
}

impl SceneTime {
    const UNIT: u128 = 1_000_000_000;
    const STEP: u128 = crate::VEHICLE as u128 * Self::UNIT;
    pub const DT: f32 = crate::seconds(crate::VEHICLE);

    pub fn advance(&mut self, elapsed: Duration) -> u32 {
        self.admit(elapsed.as_nanos() * crate::HZ as u128)
    }

    pub fn advance_ticks(&mut self, ticks: u64) -> u32 {
        self.admit(ticks as u128 * Self::UNIT)
    }

    fn admit(&mut self, units: u128) -> u32 {
        self.pending += units;
        let steps = (self.pending / Self::STEP).min((crate::HZ / 10 / crate::VEHICLE) as u128);
        self.pending -= steps * Self::STEP;
        self.tick += steps as u64 * crate::VEHICLE;
        steps as u32
    }

    pub fn tick(self) -> u64 {
        self.tick
    }
    pub fn pending_seconds(self) -> f64 {
        self.pending as f64 / (Self::UNIT as f64 * crate::HZ as f64)
    }
    pub fn parts(self) -> (u64, u128) {
        (self.tick, self.pending)
    }
    pub fn restore(tick: u64, pending: u128) -> Option<Self> {
        // Leave headroom for arithmetic on untrusted save records.
        (tick % crate::VEHICLE == 0
            && tick < u64::MAX / 2
            && pending < (u64::MAX as u128 / 2) * Self::UNIT)
            .then_some(Self { tick, pending })
    }
}

#[cfg(test)]
mod scene_tests {
    use super::*;
    #[test]
    fn scene_deadlines_survive_a_stall_and_restart_between_ticks() {
        let mut scene = SceneTime::default();
        assert_eq!(scene.advance(Duration::from_millis(253)), 12);
        let (tick, rem) = scene.parts();
        let mut copy = SceneTime::restore(tick, rem).unwrap();
        assert_eq!(copy.advance(Duration::ZERO), 12);
        assert_eq!(copy.advance(Duration::ZERO), 6);
        for _ in 0..747 {
            copy.advance(Duration::from_millis(1));
        }
        assert_eq!(copy.parts(), (720, 0));
        let mut trace = SceneTime::default();
        for _ in 0..30 {
            assert_eq!(trace.advance_ticks(24), 4);
        }
        assert_eq!(trace, copy);
        assert!(SceneTime::restore(1, 0).is_none());
        assert!(SceneTime::restore(0, u128::MAX).is_none());
    }
}
