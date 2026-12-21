//! In-memory game save. Besides prognostic cells, retain the presentation
//! samples from before a recenter and any unpublished forecast. Scratch
//! arrays are overwritten by the next solve. GPU volumes are derived.
use super::checkpoint::{
    bytes, doubles, floats, invalid, read_cells, write_cells, write_doubles, write_floats,
};
use super::*;
use std::io;

impl SolarClock {
    pub fn length_seconds(self) -> f64 {
        self.length
    }

    pub fn write_epoch(self, out: &mut Vec<u8>) -> io::Result<()> {
        write_doubles(out, [self.anchor, self.day, self.length])
    }
    pub fn read_epoch(input: &mut &[u8]) -> io::Result<Self> {
        let [anchor, day, length] = doubles(input)?;
        if !(300. ..=SOLAR_DAY_SECONDS).contains(&length) || anchor.abs() > 1e16 || day.abs() > 1e14
        {
            return Err(invalid("invalid solar clock"));
        }
        Ok(Self {
            anchor,
            day,
            length,
        })
    }
}

impl Simulation {
    /// Save the final solver epoch after the older interpolation endpoints.
    /// Adjacent two-second frames normally share their regional grid pair.
    pub fn write_session(&self, out: &mut Vec<u8>, older: &[&Snapshot]) -> io::Result<()> {
        out.extend(self.climate.seed.to_le_bytes());
        out.push(self.climate.regime as u8);
        write_floats(out, self.climate.prevailing_wind.to_array())?;
        write_doubles(out, self.center.to_array())?;
        let current = self.snapshot();
        let mut previous_epoch = None;
        for sample in older.iter().copied().chain(std::iter::once(&current)) {
            write_doubles(out, [sample.time])?;
            write_doubles(out, sample.origin.to_array())?;
            write_doubles(out, sample.gust_shift.to_array())?;
            write_floats(out, sample.gust_advection.to_array())?;
            sample
                .solar
                .ok_or_else(|| invalid("missing solar clock"))?
                .write_epoch(out)?;
            for &ground in sample.surface.iter() {
                write_floats(out, [ground])?;
            }
            write_cells(out, &sample.cells)?;
            if let Some(region) = &self.regional {
                let frame = sample
                    .regional
                    .as_ref()
                    .ok_or_else(|| invalid("missing regional frame"))?;
                let epoch = frame.current.time;
                let offset = out.len();
                out.extend(0u32.to_le_bytes());
                if previous_epoch != Some(epoch) {
                    region.write_frame(frame, &mut *out)?;
                    let len = (out.len() - offset - 4) as u32;
                    out[offset..offset + 4].copy_from_slice(&len.to_le_bytes());
                    previous_epoch = Some(epoch);
                }
            }
        }
        for &p in &self.pressure {
            write_floats(out, [p])?;
        }
        if let Some(surface) = &self.surface_weather {
            for s in surface {
                write_floats(out, [s.warmth, s.moisture, s.water, s.roughness])?;
            }
        }
        Ok(())
    }

    /// Decode on a detached solver. Terrain forcing, the regime, and the
    /// reference atmosphere belong to the receiving session.
    pub fn read_session(
        &self,
        input: &mut &[u8],
        older: usize,
    ) -> io::Result<(Self, Vec<Arc<Snapshot>>)> {
        if older > 3
            || u64::from_le_bytes(bytes(input)?) != self.climate.seed
            || bytes::<1>(input)? != [self.climate.regime as u8]
            || floats::<3>(input)? != self.climate.prevailing_wind.to_array()
        {
            return Err(invalid("incompatible atmosphere"));
        }
        let mut sim = self.clone();
        sim.center = DVec3::from_array(doubles(input)?);
        if sim.center.abs().max_element() > 2e9 {
            return Err(invalid("invalid weather center"));
        }
        let mut frames = Vec::with_capacity(older + 1);
        for index in 0..=older {
            let [time] = doubles(input)?;
            sim.time = time;
            sim.origin = DVec3::from_array(doubles(input)?);
            sim.gust_shift = DVec3::from_array(doubles(input)?);
            let advection = Vec3::from_array(floats(input)?);
            sim.solar = Some(SolarClock::read_epoch(input)?);
            if time.abs() > 1e16 || sim.origin.y != 0. || sim.origin.abs().max_element() > 2e9 {
                return Err(invalid("invalid weather epoch"));
            }
            let mut surface = Vec::with_capacity(SIZE[0] * SIZE[2]);
            for _ in 0..SIZE[0] * SIZE[2] {
                surface.push(floats::<1>(input)?[0]);
            }
            sim.surface = surface.into();
            sim.now = read_cells(input)?;
            if let Some(region) = &mut sim.regional {
                let n = u32::from_le_bytes(bytes(input)?) as usize;
                if n != 0 {
                    let (record, rest) = input
                        .split_at_checked(n)
                        .ok_or_else(|| invalid("truncated regional frame"))?;
                    region.read_checkpoint(record, time)?;
                    *input = rest;
                } else if index == 0
                    || !(region.frame().previous.time..region.frame().current.time).contains(&time)
                {
                    return Err(invalid("invalid shared regional frame"));
                }
            }
            let mut snapshot = sim.snapshot();
            // The older frame may precede a change of simulation center.
            if index == older && snapshot.gust_advection != advection {
                return Err(invalid("incompatible weather advection"));
            }
            snapshot.gust_advection = advection;
            frames.push(Arc::new(snapshot));
        }
        for p in &mut sim.pressure {
            *p = floats::<1>(input)?[0];
        }
        if let Some(surface) = &mut sim.surface_weather {
            for (s, &ground) in surface.iter_mut().zip(sim.surface.iter()) {
                let attrs = floats(input)?;
                if attrs.iter().any(|v| !(0. ..=1.).contains(v)) {
                    return Err(invalid("invalid weather surface"));
                }
                let [warmth, moisture, water, roughness] = attrs;
                *s = regional::Surface {
                    ground,
                    warmth,
                    moisture,
                    water,
                    roughness,
                };
            }
        }
        sim.solid = solid_mask(&sim.surface);
        sim.neighbors = grid_neighbors(&sim.solid);
        sim.scratch_pressure.fill(0.);
        Ok((sim, frames))
    }
}
