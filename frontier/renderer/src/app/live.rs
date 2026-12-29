//! Optional wall-clock hangar workload. Use the shared 120 Hz deadlines and
//! normal asynchronous worker polling. Unlike the deterministic film, no
//! support barrier is inserted at the cut. Cap admitted *input* at 20 s
//! and retain all catch-up debt until the last physics tick has run.
use super::*;

const LENGTH: std::time::Duration = std::time::Duration::from_secs(20);
const SECOND: u64 = physics::HZ / physics::VEHICLE;
const END: u64 = 20 * SECOND;

#[derive(Default)]
pub(crate) struct LiveHangar {
    start: Option<Instant>,
    pub(super) done: bool,
    elapsed: f64,
    steps: u64,
    charge: Option<u64>,
    six: Option<u64>,
    drain_ms: f64,
}

impl LiveHangar {
    pub(super) fn open(hangar: bool, locked: bool, warmup: u64) -> Result<Option<Self>> {
        if std::env::var("FRONTIER_LIVE_HANGAR").as_deref() != Ok("1") {
            return Ok(None);
        }
        if !locked
            || !hangar
            || warmup == 0
            || !physics::enabled()
            || std::env::var("FRONTIER_FIXED_REPLAY").as_deref() == Ok("1")
        {
            return Err("Live collapse requires ./eval perf --hangar --live".into());
        }
        Ok(Some(Self::default()))
    }

    pub(super) fn report(&self) -> serde_json::Value {
        serde_json::json!({
            "wall_s": self.elapsed,
            "scene_steps": self.steps,
            "scene_hz": SECOND,
            "complete": self.done,
            "trigger_frame": self.charge,
            "six_second_frame": self.six,
            "final_drain_ms": self.drain_ms,
        })
    }

    pub(super) fn interval(
        &mut self,
        frame: u64,
        warmup: u64,
        now: Instant,
        dt: std::time::Duration,
        requested: std::time::Duration,
    ) -> std::time::Duration {
        if frame < warmup {
            return std::time::Duration::ZERO;
        }
        if self.start.is_none() {
            self.start = Some(now);
            return std::time::Duration::ZERO;
        }
        // Capture the last interval after submission and the final worker
        // drain. The extra redraw advances no simulation.
        if self.steps == END {
            self.done = true;
            self.elapsed = now.duration_since(self.start.unwrap()).as_secs_f64();
        }
        dt.min(LENGTH.saturating_sub(requested))
    }

    pub(super) fn slice(&mut self, frame: u64) -> u64 {
        let step = self.steps;
        if step == 2 * SECOND {
            self.charge = Some(frame);
        }
        if step == 6 * SECOND {
            self.six = Some(frame);
        }
        self.steps += 1;
        step
    }

    pub(super) fn finish(&mut self, game: &mut edit_cache::Session) -> Result<()> {
        if self.steps == END && !self.done {
            let now = Instant::now();
            let tools = game.mining.as_mut().ok_or("Missing hangar tools")?;
            tools.finish_pending(&mut game.world)?;
            self.drain_ms = now.elapsed().as_secs_f64() * 1000.;
            if tools.pending() {
                return Err("Unpublished final hangar edits".into());
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hangar_accounts_for_a_long_hitch_without_losing_time() {
        use std::time::Duration;
        let mut run = LiveHangar::default();
        let mut clock = physics::SceneTime::default();
        let mut stats = physics::Presentation::default();
        let mut now = Instant::now();
        for frame in 0..2000 {
            let delta = Duration::from_millis(if frame == 103 { 407 } else { 20 });
            now += delta;
            let interval = run.interval(frame, 2, now, delta, stats.requested);
            let parts = clock.admit_frame(
                &mut stats,
                physics::FrameRequest {
                    interval,
                    shared_world: true,
                    ..Default::default()
                },
            );
            for _ in 0..parts.steps {
                run.slice(frame);
            }
            if run.done {
                break;
            }
        }
        assert!(run.done);
        assert_eq!(run.steps, 2400);
        assert_eq!(run.charge, Some(103));
        assert!(run.six.unwrap() > run.charge.unwrap());
        assert!(stats.peak_debt >= Duration::from_millis(300));
        assert_eq!(stats.admitted, LENGTH);
        assert_eq!(stats.requested, LENGTH);
        assert!(stats.outstanding().is_zero());
        assert!((20. ..20.1).contains(&run.elapsed));
    }
}
