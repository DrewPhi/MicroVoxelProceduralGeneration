//! Checkpoint the two local disturbance fields at a solver boundary.
//! Rebuild hydraulic geometry from the loaded terrain and verify it before
//! accepting saved flux. Scratch arrays and renderer upload IDs are transient.
use super::*;
use crate::{
    spillway::checkpoint::{fingerprint, word},
    Result,
};
use std::io::Read;

fn geometry(p: &Patch) -> u64 {
    let mut bytes = Vec::with_capacity(COUNT * 6 + 8);
    for c in &p.columns {
        bytes.extend(c.head.to_le_bytes());
        bytes.extend([c.depth, c.room]);
    }
    for v in p.current {
        bytes.extend(v.to_le_bytes());
    }
    fingerprint(&bytes)
}

fn byte(input: &mut &[u8]) -> Result<u8> {
    let mut b = [0];
    input.read_exact(&mut b)?;
    Ok(b[0])
}
fn flag(input: &mut &[u8]) -> Result<bool> {
    match byte(input)? {
        0 => Ok(false),
        1 => Ok(true),
        _ => Err("Invalid wake flag".into()),
    }
}
fn number(input: &mut &[u8]) -> Result<f32> {
    let mut b = [0; 4];
    input.read_exact(&mut b)?;
    let v = f32::from_le_bytes(b);
    if !v.is_finite() || v.abs() > 100_000. {
        return Err("Invalid wake scalar".into());
    }
    Ok(v)
}

impl Surface {
    pub(crate) fn write_wakes(&mut self, world: &World, out: &mut Vec<u8>) -> Result<()> {
        self.observe_regions(world, true);
        // A survey started before a terrain edit can be rejected during
        // observation. Its replacement now owns the same immutable world
        // as this save and must finish before we serialize its impulses.
        if self.pending.is_some() || self.satellites.iter().any(|s| s.pending.is_some()) {
            self.observe_regions(world, true);
        }
        out.extend(world.seed().to_le_bytes());
        out.extend(voxel_size().to_le_bytes());
        // Bits 0 and 1 indicate a second region and integer clocks.
        // Older records contain only the first flag and a float remainder.
        let timed = crate::physics::enabled();
        // Bit 2 extends the original region count without changing 1/2-region records.
        let n = self.satellites.len() as u8;
        out.push((n & 1) | ((timed as u8) << 1) | ((n & 2) << 1));
        for s in std::iter::once(&*self).chain(&self.satellites) {
            if s.pending.is_some() || !s.impulses.is_empty() {
                return Err("Wake survey still pending".into());
            }
            for v in [s.last_wind, s.waterfall_hold] {
                out.extend(v.to_le_bytes());
            }
            if timed {
                crate::physics::write_clock(s.timeline, out);
            } else {
                out.extend(s.clock.to_le_bytes());
            }
            for n in [s.transfers, s.contacts] {
                out.extend(n.to_le_bytes());
            }
            out.push(s.patch.is_some() as u8);
            let Some(p) = &s.patch else { continue };
            for n in p.origin {
                out.extend(n.to_le_bytes());
            }
            out.extend(p.stage.to_le_bytes());
            out.extend(geometry(p).to_le_bytes());
            out.push(p.weather_driven as u8);
            out.extend(p.through.to_le_bytes());
            for v in [
                p.age,
                p.target_wind.x,
                p.target_wind.y,
                p.wind.x,
                p.wind.y,
                p.phase.x,
                p.phase.y,
            ] {
                out.extend(v.to_le_bytes());
            }
            for i in 0..COUNT {
                out.push(p.occupied[i] as u8);
                out.extend(p.height[i].to_le_bytes());
                for e in p.edges[i] {
                    out.extend(e.speed.to_le_bytes());
                    out.extend(e.credit.to_le_bytes());
                }
            }
        }
        Ok(())
    }

    pub(crate) fn read_wakes(world: &World, input: &mut &[u8]) -> Result<Self> {
        if word(input)? != world.seed() || word(input)? != voxel_size().to_bits() {
            return Err("Wrong wake world".into());
        }
        let flags = byte(input)?;
        let timed = flags & 2 != 0;
        if flags > 7 || (flags >= 4 && !timed) || (timed && !crate::physics::enabled()) {
            return Err("Unsupported wake record flags".into());
        }
        let mut s = Self::read_region(world, input, timed)?;
        let n = (flags & 1) | ((flags & 4) >> 1);
        for _ in 0..n {
            s.satellites.push(Self::read_region(world, input, timed)?);
        }
        Ok(s)
    }

    fn read_region(world: &World, input: &mut &[u8], timed: bool) -> Result<Self> {
        let mut s = Self {
            source: Some(world.clone()),
            last_wind: number(input)?,
            waterfall_hold: number(input)?,
            clock: if timed { 0. } else { number(input)? },
            timeline: if timed {
                crate::physics::read_clock(input, crate::physics::VEHICLE)?
            } else {
                Default::default()
            },
            transfers: word(input)?,
            contacts: word(input)?,
            ..Self::default()
        };
        if !(0.0..=STEP).contains(&s.clock)
            || s.transfers > i64::MAX as u64
            || s.contacts > i64::MAX as u64
        {
            return Err("Invalid wake clock or counters".into());
        }
        if !timed && crate::physics::enabled() {
            s.timeline.accrue(s.clock);
            s.clock = 0.;
        }
        if !flag(input)? {
            return Ok(s);
        }
        let origin = [word(input)? as i64, word(input)? as i64];
        let stage = f64::from_bits(word(input)?);
        if !stage.is_finite()
            || stage.abs() > 1e7
            || origin.iter().any(|n| n.unsigned_abs() > 1 << 40)
        {
            return Err("Invalid wake origin".into());
        }
        let [x, z] = origin.map(|n| (n as f64 + SIDE as f64 * 0.5 + 0.5) * voxel_size());
        let mut p = Patch::build(world, DVec3::new(x, stage, z), stage);
        if origin != p.origin || word(input)? != geometry(&p) {
            return Err("Changed wake bed or flow".into());
        }
        p.weather_driven = flag(input)?;
        p.through = word(input)?;
        p.age = number(input)?;
        if p.through > i64::MAX as u64 || p.age < 0. {
            return Err("Invalid wake age or transfers".into());
        }
        p.target_wind = Vec2::new(number(input)?, number(input)?);
        p.wind = Vec2::new(number(input)?, number(input)?);
        p.phase = Vec2::new(number(input)?, number(input)?);
        for i in 0..COUNT {
            let n = byte(input)? as i8;
            let c = p.columns[i];
            if i32::from(n) > i32::from(c.room)
                || i32::from(n) < -i32::from(c.depth.saturating_sub(1)).min(MAX_LIFT)
            {
                return Err("Invalid wake occupancy".into());
            }
            p.occupied[i] = n;
            p.height[i] = number(input)?;
            for e in &mut p.edges[i] {
                e.speed = number(input)?;
                e.credit = number(input)?;
            }
        }
        p.build_basins();
        if p.basins
            .iter()
            .any(|b| b.iter().map(|&i| i32::from(p.occupied[i])).sum::<i32>() != 0)
        {
            return Err("Unbalanced wake basin".into());
        }
        s.positions.clone_from(&p.occupied);
        s.bounds = p.bounds();
        s.patch = Some(p);
        Ok(s)
    }

    pub(crate) fn invalidate_uploads(&mut self, previous: &Self) {
        self.generation = previous.generation.wrapping_add(1);
        for (i, region) in self.satellites.iter_mut().enumerate() {
            region.generation = previous.satellites.get(i).map_or(1,|s|s.generation.wrapping_add(1));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use frontier_world::{FbmParams, FbmRecipe, FbmTerrain};
    #[test]
    fn wake_hitch_saves_debt_and_replays_all_thirty_ticks() {
        if !crate::physics::enabled() { return; }
        let world = World::from_fbm_terrain(
            FbmTerrain::new(7, FbmParams { recipe: FbmRecipe::Eroded, ..Default::default() })
                .unwrap().with_native_detail(),
        );
        let mut live = Surface::default();
        live.contact(&world, DVec3::new(0., 0., -5500.), 0., 0.85, 0.22);
        live.finish_replay_patch(&world);
        live.advance(0.25);
        assert_eq!(live.timeline.tick, 72);
        assert_eq!(live.timeline.debt, 108);
        let encode = |s: &mut Surface| {
            let mut out = vec![];
            s.write_wakes(&world, &mut out).unwrap();
            out
        };
        let saved = encode(&mut live);
        let mut loaded = Surface::read_wakes(&world, &mut saved.as_slice()).unwrap();
        for tick in [144, 180] {
            live.advance(0.);
            loaded.advance(0.);
            assert_eq!(live.timeline.tick, tick);
            assert!(encode(&mut live) == encode(&mut loaded));
        }
        assert_eq!(loaded.timeline.debt, 0);
        assert!((loaded.patch.as_ref().unwrap().age - 0.25).abs() < 1e-6);

        let mut legacy = vec![];
        legacy.extend(world.seed().to_le_bytes());
        legacy.extend(voxel_size().to_le_bytes());
        legacy.push(0);
        legacy.extend([0; 8]);
        legacy.extend((0.5 * STEP).to_le_bytes());
        legacy.extend([0; 17]);
        let old = Surface::read_wakes(&world, &mut legacy.as_slice()).unwrap();
        assert_eq!(old.timeline.debt, 3);
    }

    #[test]
    fn four_wakes_resume_fractional_flux_and_reject_edited_beds() {
        if !crate::physics::enabled() {
            return;
        }
        let world = World::from_fbm_terrain(
            FbmTerrain::new(
                7,
                FbmParams {
                    recipe: FbmRecipe::Eroded,
                    ..Default::default()
                },
            )
            .unwrap()
            .with_native_detail(),
        );
        let mut s = Surface::default();
        let p = DVec3::new(-1., 0., -5500.);
        for point in [p, p + DVec3::X * 10., p - DVec3::X * 10., p + DVec3::Z * 10.] {
            s.contact(&world, point, 0., 0.85, 0.22);
        }
        s.finish_replay_patch(&world);
        for _ in 0..22 {
            s.advance(1. / 60.);
        }
        s.advance(STEP * 0.37);
        assert_eq!(s.regions().count(), 4);
        let encode = |s: &mut Surface| {
            let mut out = vec![];
            s.write_wakes(&world, &mut out).unwrap();
            out
        };
        let bytes = encode(&mut s);
        let mut input = &bytes[..];
        let mut copy = Surface::read_wakes(&world, &mut input).unwrap();
        assert!(input.is_empty());
        for step in 0..80 {
            if step % 10 == 0 {
                assert!(
                    encode(&mut copy) == encode(&mut s),
                    "divergence at step {step}"
                );
            }
            s.advance(STEP);
            copy.advance(STEP);
        }
        assert!(Surface::read_wakes(&world, &mut &bytes[..bytes.len() - 1]).is_err());
        let mut changed = world.clone();
        changed.set(Cell::from_meters(p.to_array()), Material::Stone);
        assert!(Surface::read_wakes(&changed, &mut bytes.as_slice()).is_err());
    }
}
