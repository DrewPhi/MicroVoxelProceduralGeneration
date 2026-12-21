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
