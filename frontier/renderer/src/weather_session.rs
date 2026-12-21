//! A save runs behind all queued solver commands. A speculative forecast
//! stays unpublished, including when its recenter changed the grid origin.
//! Static captures have no live worker. A rendered instrument image, wall
//! time measurements and GPU upload IDs are deliberately transient.
use super::*;
use crate::spillway::checkpoint::{fingerprint, word};
use std::io::Read;

const MAGIC: &[u8; 8] = b"FVCLIM01";
pub(crate) const WEATHER_LIMIT: usize = 64 * 1024 * 1024;

fn check(ok: bool) -> io::Result<()> {
    if ok {
        Ok(())
    } else {
        Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "incompatible weather session",
        ))
    }
}
fn scalar(input: &mut &[u8]) -> io::Result<f64> {
    let v = f64::from_bits(word(input)?);
    check(v.is_finite() && v.abs() <= 1e16)?;
    Ok(v)
}
fn flag(input: &mut &[u8]) -> io::Result<bool> {
    let mut b = [0];
    input.read_exact(&mut b)?;
    check(b[0] <= 1)?;
    Ok(b[0] == 1)
}
fn closed<T>(_: T) -> io::Error {
    io::Error::other("weather worker unavailable")
}

pub(crate) fn encode_weather(session: Option<&Session>, clock: &Clock) -> io::Result<Vec<u8>> {
    check(crate::physics::enabled())?;
    let mut out = MAGIC.to_vec();
    for v in [
        clock.seconds,
        clock.credit,
        clock.peak_credit,
        clock.cancelled,
        f64::from(clock.achieved),
    ] {
        out.extend(v.to_le_bytes());
    }
    clock.solar.write_epoch(&mut out)?;
    out.push(session.is_some() as u8);
    if let Some(session) = session {
        let (tx, rx) = mpsc::channel();
        let visible = session.forecast.as_ref().map(|_| session.frame());
        session
            .sender
            .as_ref()
            .ok_or_else(|| closed(()))?
            .send(Command::Save(visible, tx))
            .map_err(closed)?;
        out.extend(rx.recv().map_err(closed)??);
    }
    out.extend(fingerprint(&out).to_le_bytes());
    check(out.len() <= WEATHER_LIMIT)?;
    Ok(out)
}

/// Restore only after all other records have been validated. An invalid
/// payload leaves the old worker, presentation pair and forecast intact.
pub(crate) fn restore_weather(session: Option<&mut Session>, bytes: &[u8]) -> io::Result<Clock> {
    check(crate::physics::enabled() && (16..=WEATHER_LIMIT).contains(&bytes.len()))?;
    let (body, mut sum) = bytes.split_at(bytes.len() - 8);
    check(fingerprint(body) == word(&mut sum)? && body.starts_with(MAGIC))?;
    let mut input = &body[MAGIC.len()..];
    let seconds = scalar(&mut input)?;
    let credit = scalar(&mut input)?;
    let peak_credit = scalar(&mut input)?;
    let cancelled = scalar(&mut input)?;
    let achieved = scalar(&mut input)? as f32;
    let solar = SolarClock::read_epoch(&mut input)?;
    check(credit >= 0. && peak_credit >= credit && cancelled >= 0. && achieved >= 0.)?;
    check(flag(&mut input)? == session.is_some())?;
    if let Some(session) = session {
        check(session.replay_allowed || input.first() == Some(&0))?;
        let (tx, rx) = mpsc::channel();
        session
            .sender
            .as_ref()
            .ok_or_else(|| closed(()))?
            .send(Command::Restore(input.to_vec(), seconds, tx))
            .map_err(closed)?;
        let resume = rx.recv().map_err(closed)??;
        *session.frame.lock().unwrap() = resume.published;
        session.forecast = resume.forecast.map(|f| {
            let (tx, rx) = mpsc::channel();
            tx.send(f).expect("fresh forecast receiver");
            rx
        });
        session.requested_step = None;
        *session.instrument.lock().unwrap() = None;
        session.last_instrument = Instant::now() - Duration::from_secs(2);
    } else {
        check(input.is_empty())?;
    }
    Ok(Clock {
        seconds,
        credit,
        peak_credit,
        cancelled,
        achieved,
        solar,
    })
}

pub(super) struct Resume {
    published: Arc<Frame>,
    forecast: Option<Arc<Frame>>,
}

fn write_scan(out: &mut Vec<u8>, scan: Option<&radar::Datalink>) -> io::Result<()> {
    out.push(scan.is_some() as u8);
    if let Some(s) = scan {
        s.write_session(out)?;
    }
    Ok(())
}
fn read_scan(input: &mut &[u8]) -> io::Result<Option<radar::Datalink>> {
    flag(input)?
        .then(|| radar::Datalink::read_session(input))
        .transpose()
}

fn pair(
    previous: &Arc<Snapshot>,
    current: &Arc<Snapshot>,
    solar: SolarClock,
    mosaic: Option<Arc<radar::Datalink>>,
) -> io::Result<Arc<Frame>> {
    let gap = current.time - previous.time;
    check(
        previous.origin == current.origin
            && (gap == 0. || (gap - f64::from(STEP_SECONDS)).abs() < 1e-6)
            && mosaic.as_ref().is_none_or(|s| s.scan_time <= current.time),
    )?;
    Ok(Arc::new(Frame {
        previous: previous.clone(),
        current: current.clone(),
        packed_volume: [
            Arc::from(previous.volume_rg8()),
            Arc::from(current.volume_rg8()),
        ],
        mosaic,
        solar,
        solver_ms: 0.,
    }))
}

impl Worker {
    pub(super) fn encode_for_save(&self, visible: Option<&Frame>) -> io::Result<Vec<u8>> {
        let mut out = vec![visible.is_some() as u8];
        for v in self
            .station
            .to_array()
            .into_iter()
            .chain([self.next_scan, self.next_checkpoint])
        {
            out.extend(v.to_le_bytes());
        }
        write_scan(&mut out, self.pending.as_ref())?;
        write_scan(&mut out, self.mosaic.as_deref())?;
        let mut older = Vec::new();
        if let Some(f) = visible {
            f.solar.write_epoch(&mut out)?;
            write_scan(&mut out, f.mosaic.as_deref())?;
            older.extend([f.previous.as_ref(), f.current.as_ref()]);
        }
        older.push(self.previous.as_ref());
        self.simulation.write_session(&mut out, &older)?;
        Ok(out)
    }

    pub(super) fn restore_from_save(
        &mut self,
        mut input: &[u8],
        seconds: f64,
    ) -> io::Result<Resume> {
        let forecast = flag(&mut input)?;
        let station = DVec3::new(
            scalar(&mut input)?,
            scalar(&mut input)?,
            scalar(&mut input)?,
        );
        check(station == self.station)?;
        let next_scan = scalar(&mut input)?;
        let next_checkpoint = scalar(&mut input)?;
        let pending = read_scan(&mut input)?;
        let mosaic = read_scan(&mut input)?.map(Arc::new);
        let visible = if forecast {
            Some((
                SolarClock::read_epoch(&mut input)?,
                read_scan(&mut input)?.map(Arc::new),
            ))
        } else {
            None
        };
        let n = if forecast { 3 } else { 1 };
        let (simulation, frames) = self.simulation.read_session(&mut input, n)?;
        check(
            input.is_empty()
                && next_scan > simulation.time()
                && next_scan <= simulation.time() + radar::DATALINK_SWEEP_SECONDS + 1e-6
                && pending
                    .as_ref()
                    .is_none_or(|s| s.scan_time <= simulation.time()),
        )?;
        let latest = pair(
            &frames[n - 1],
            &frames[n],
            simulation.solar_clock().unwrap(),
            mosaic.clone(),
        )?;
        let published = if let Some((solar, scan)) = visible {
            check(
                frames[1].time == latest.previous.time
                    && latest.current.time > latest.previous.time,
            )?;
            pair(&frames[0], &frames[1], solar, scan)?
        } else {
            latest.clone()
        };
        check(
            seconds <= published.current.time
                && (seconds >= published.previous.time
                    || published.previous.time == published.current.time),
        )?;

        // No fallible reads or checks beyond this point.
        self.simulation = simulation;
        self.previous = latest.previous.clone();
        self.current = latest.current.clone();
        self.packed_volume = latest.packed_volume.clone();
        self.last_step_ms = 0.;
        self.pending = pending;
        self.mosaic = mosaic;
        self.next_scan = next_scan;
        self.next_checkpoint = next_checkpoint;
        Ok(Resume {
            published,
            forecast: forecast.then_some(latest),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn start(regime: Regime, age_seconds: f64) -> (Session, Clock) {
        let config = Config {
            regime,
            age_seconds,
            day: 7,
            hour: 15.,
            prevailing_wind: Vec3::new(-8.5, 0., 14.),
            center: None,
            day_length: 1200.,
            latitude_deg: 43.,
            checkpoint: None,
        };
        let session =
            Session::new(&frontier_world::World::new(7), config, DVec3::ZERO, true).unwrap();
        let frame = session.frame();
        let clock = Clock::new(frame.current.time, frame.solar);
        (session, clock)
    }

    #[test]
    fn clock_only_restores_solar_phase_and_debt() {
        if !crate::physics::enabled() {
            return;
        }
        let mut clock = Clock::new(14., SolarClock::new(0., 1200.));
        clock.tick(1., 8., 600., Some(14.));
        clock.tick(1., 0., 600., None);
        clock.tick(1., 12., 3600., Some(15.));
        let bytes = encode_weather(None, &clock).unwrap();
        let copy = restore_weather(None, &bytes).unwrap();
        assert_eq!(copy.solar_day(), clock.solar_day());
        assert_eq!(
            (copy.credit, copy.peak_credit, copy.cancelled),
            (11., 11., 8.)
        );
        assert_eq!(bytes, encode_weather(None, &copy).unwrap());
        for i in 0..bytes.len() {
            assert!(restore_weather(None, &bytes[..i]).is_err());
        }
    }

    fn measured_restore(session: &mut Session, saved: &[u8]) -> Clock {
        let start = Instant::now();
        let clock = restore_weather(Some(session), saved).unwrap();
        let frame = session.frame();
        eprintln!(
            "weather {} bytes, first CPU frame ready {:.2} ms, visible [{}, {}] at {} s, debt {} s",
            saved.len(),
            start.elapsed().as_secs_f64() * 1000.,
            frame.previous.time,
            frame.current.time,
            clock.seconds,
            clock.credit
        );
        clock
    }

    fn invalid_tail(session: &mut Session, bytes: &[u8]) {
        let mut bad = bytes[..bytes.len() - 9].to_vec();
        bad.extend(fingerprint(&bad).to_le_bytes());
        let previous = session.frame();
        assert!(restore_weather(Some(session), &bad).is_err());
        assert!(Arc::ptr_eq(&previous, &session.frame()));
    }

    #[test]
    fn live_worker_barrier_and_rejected_restore_preserve_state() {
        if !crate::physics::enabled() {
            return;
        }
        let (mut session, mut clock) = start(Regime::Rain, 60.);
        let frame = session.frame();
        assert!(frame.mosaic.is_some());
        clock.tick(1., 6., 300., Some(frame.current.time));
        session.request_step(&frame, &clock, 1., DVec3::ZERO);
        // Save immediately without waiting for the live step to publish.
        let saved = encode_weather(Some(&session), &clock).unwrap();
        assert_eq!(session.frame().current.time, frame.current.time + 2.);
        let advance = |s: &mut Session, c: &mut Clock| {
            let f = s.frame();
            c.tick(1., 1., 600., Some(f.current.time));
            s.request_step(&f, c, 1., DVec3::ZERO);
            encode_weather(Some(s), c).unwrap()
        };
        let expected = advance(&mut session, &mut clock);
        invalid_tail(&mut session, &saved);
        assert!(expected == encode_weather(Some(&session), &clock).unwrap());
        let mut resumed = measured_restore(&mut session, &saved);
        assert!(expected == advance(&mut session, &mut resumed));
    }

    #[test]
    fn regional_forecast_preserves_hidden_step_and_moving_origins() {
        if !crate::physics::enabled() {
            return;
        }
        let (mut session, mut clock) = start(Regime::Regional, 16.);
        let p = DVec3::new(3840., 900., 320.);
        let first = session.replay_frame(&clock, DVec3::ZERO).unwrap();
        clock.tick(2., 1., 600., Some(first.current.time));
        let frame = session.replay_frame(&clock, p).unwrap();
        clock.tick(0.75, 1., 600., Some(frame.current.time));
        let fraction = frame.fraction(clock.seconds);
        assert!(fraction > 0. && fraction < 1.);
        let wind = frame.interpolate_wind(p, fraction);
        let saved = encode_weather(Some(&session), &clock).unwrap();
        let advance = |s: &mut Session, c: &mut Clock| {
            for i in 0..4 {
                c.tick(2., 1., 600., Some(s.frame().current.time));
                let f = s.replay_frame(c, p).unwrap();
                if i == 0 {
                    assert_ne!(frame.current.origin, f.current.origin);
                }
            }
            encode_weather(Some(s), c).unwrap()
        };
        let expected = advance(&mut session, &mut clock);
        invalid_tail(&mut session, &saved);
        let mut resumed = measured_restore(&mut session, &saved);
        let visible = session.frame();
        assert_eq!(visible.fraction(resumed.seconds), fraction);
        assert_eq!(visible.interpolate_wind(p, fraction), wind);
        assert!(visible.packed_volume == frame.packed_volume);
        assert!(expected == advance(&mut session, &mut resumed));
        eprintln!(
            "regional weather {} bytes, unpublished forecast and four replay steps identical",
            saved.len()
        );
    }
}
