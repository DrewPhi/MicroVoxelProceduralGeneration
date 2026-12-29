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

/// Wall time and active simulation modes for one frame. A scripted step
/// overrides shared deadlines. Control traces change only the shared clock.
#[derive(Clone, Copy, Debug, Default)]
pub struct FrameRequest {
    pub interval: Duration,
    pub fixed_seconds: Option<f64>,
    pub shared_world: bool,
    pub control_trace: bool,
    pub timed_physics: bool,
}

/// Run `steps` scene slices of duration `dt`. Consumers advancing once per
/// frame use the precise total before rounding each slice to f32.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FrameAdmission {
    pub steps: u32,
    pub dt: f32,
    pub simulation_seconds: f64,
}

impl SceneTime {
    const UNIT: u128 = 1_000_000_000;
    const STEP: u128 = crate::VEHICLE as u128 * Self::UNIT;
    pub const DT: f32 = crate::seconds(crate::VEHICLE);

    pub fn admit_frame(&mut self, stats: &mut Presentation, request: FrameRequest) -> FrameAdmission {
        if request.shared_world && request.fixed_seconds.is_none() {
            let steps = if request.control_trace {
                self.advance_ticks(crate::HZ / 30)
            } else {
                self.advance(request.interval)
            };
            // Derive both totals from the authoritative clock, including any
            // restored debt. Fractional slices alone never mark a frame late.
            let duration = |units: u128| {
                let nanos = units / u128::from(crate::HZ);
                Duration::new((nanos / Self::UNIT) as u64, (nanos % Self::UNIT) as u32)
            };
            let elapsed = u128::from(self.tick) * Self::UNIT;
            stats.admitted = duration(elapsed);
            stats.requested = duration(elapsed + self.pending);
            stats.peak_debt = stats.peak_debt.max(stats.outstanding());
            stats.delayed += u64::from(self.pending >= Self::STEP);
            return FrameAdmission {
                steps,
                dt: Self::DT,
                simulation_seconds: f64::from(steps) * crate::VEHICLE as f64 / crate::HZ as f64,
            };
        }
        let seconds = if let Some(fixed) = request.fixed_seconds {
            fixed
        } else if request.timed_physics {
            stats.advance(request.interval).as_secs_f64()
        } else {
            request.interval.as_secs_f64().min(0.1)
        };
        FrameAdmission {
            steps: 1,
            dt: seconds as f32,
            simulation_seconds: seconds,
        }
    }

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
    fn frame_admission_counts_only_complete_debt_after_a_restart() {
        let mut scene = SceneTime::default();
        let mut stats = Presentation::default();
        let shared = |millis| FrameRequest {
            shared_world: true,
            interval: Duration::from_millis(millis),
            ..Default::default()
        };
        let first = scene.admit_frame(&mut stats, shared(8));
        assert_eq!(first.steps, 0);
        assert_eq!(first.dt, SceneTime::DT);
        assert_eq!(first.simulation_seconds, 0.);
        assert_eq!(stats.outstanding(), Duration::from_millis(8));
        assert_eq!(stats.delayed, 0);
        let hitch = scene.admit_frame(&mut stats, shared(245));
        assert_eq!(hitch.steps, 12);
        assert_eq!(hitch.simulation_seconds, 0.1);
        assert_eq!(stats.requested, Duration::from_millis(253));
        assert_eq!(stats.peak_debt, Duration::from_millis(153));
        assert_eq!(stats.delayed, 1);

        let (tick, pending) = scene.parts();
        let mut restored = SceneTime::restore(tick, pending).unwrap();
        let mut fresh = Presentation::default();
        assert_eq!(restored.admit_frame(&mut fresh, shared(0)), hitch);
        assert_eq!(fresh.requested, Duration::from_millis(253));
        assert_eq!(fresh.admitted, Duration::from_millis(200));
        assert_eq!(fresh.peak_debt, Duration::from_millis(53));
        assert_eq!(restored.admit_frame(&mut fresh, shared(0)).steps, 6);
        assert_eq!(fresh.outstanding(), Duration::from_millis(3));
        assert_eq!(fresh.delayed, 1);
    }

    #[test]
    fn fixed_replay_overrides_controller_and_standalone_modes() {
        let mut scene = SceneTime::default();
        let mut stats = Presentation::default();
        let mut request = FrameRequest {
            interval: Duration::from_millis(250),
            fixed_seconds: Some(1. / 59.),
            shared_world: true,
            control_trace: true,
            timed_physics: true,
        };
        let replay = scene.admit_frame(&mut stats, request);
        assert_eq!(replay.steps, 1);
        assert_eq!(replay.simulation_seconds, 1. / 59.);
        assert_eq!(replay.dt, replay.simulation_seconds as f32);
        assert_eq!(scene.parts(), (0, 0));
        assert_eq!(stats.requested, Duration::ZERO);

        request.fixed_seconds = None;
        let trace = scene.admit_frame(&mut stats, request);
        assert_eq!(trace.steps, 4);
        assert_eq!(trace.simulation_seconds, 1. / 30.);
        assert_eq!(stats.requested, Duration::from_nanos(33_333_333));
        assert_eq!(scene.parts(), (crate::HZ / 30, 0));

        request.shared_world = false;
        let timed = scene.admit_frame(&mut stats, request);
        assert_eq!(timed.steps, 1);
        assert_eq!(timed.simulation_seconds, 0.1);
        assert_eq!(stats.outstanding(), Duration::from_millis(150));
        request.timed_physics = false;
        assert_eq!(scene.admit_frame(&mut stats, request), timed);
        request.interval = Duration::ZERO;
        let classic = scene.admit_frame(&mut stats, request);
        assert_eq!(classic.steps, 1);
        assert_eq!(classic.dt, 0.);
        assert_eq!(stats.outstanding(), Duration::from_millis(150));
        assert_eq!(scene.parts(), (crate::HZ / 30, 0));
    }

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
