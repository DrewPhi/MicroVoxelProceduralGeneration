//! Standalone ocean and river trials. No player-world data lives in this file.
//! Persist the load, hull edits and ocean. Camera and keys are transient.
use super::*;
use crate::{mining::Mining, ocean::Ocean, spillway::checkpoint::fingerprint, Result};
use std::{
    io::{Read, Write},
    path::Path,
};

const SESSION: &[u8; 8] = b"FVHULL04";
const MAX_SESSION: usize = 1 << 20;
const MAGIC: &[u8; 8] = b"FVHULL03";

impl Boat {
    pub(crate) fn encode(&self, ocean: &Ocean) -> Result<Vec<u8>> {
        if !self.initialized || ocean.field.limit() == 0 {
            return Err("Wait for the first ocean tick".into());
        }
        let hold = self.hull.hold.as_ref().ok_or("No trial hold")?;
        let mut out = MAGIC.to_vec();
        out.push((self.layout.cargo + 1) as u8);
        out.push(self.layout.breach as u8);
        out.push(((self.start_rot * Vec3::Z).x.abs() > 0.5) as u8);
        out.push(self.moored as u8);
        for d in self.start.to_array() {
            out.extend(d.to_le_bytes());
        }
        for f in self
            .center
            .to_array()
            .into_iter()
            .chain([hold.fluid.water(), self.timeline.fraction])
        {
            out.extend(f.to_le_bytes());
        }
        out.extend(self.timeline.tick.to_le_bytes());
        out.extend(self.timeline.debt.to_le_bytes());
        for f in self
            .rot
            .to_array()
            .into_iter()
            .chain(self.vel.to_array())
            .chain(self.omega.to_array())
            .chain(self.stroke)
            .chain([
                self.phase,
                self.elapsed,
                self.peak_roll,
                self.peak_pitch,
                self.peak_tilt,
                self.capsize.unwrap_or(-1.),
            ])
        {
            out.extend(f.to_le_bytes());
        }
        ocean.write_state(&mut out);
        out.extend(fingerprint(&out).to_le_bytes());
        Ok(out)
    }

    pub(crate) fn decode(bytes: &[u8]) -> Result<(Self, Mining, Ocean)> {
        let (payload, check) = bytes
            .split_at_checked(bytes.len().saturating_sub(8))
            .ok_or("Missing trial state")?;
        if fingerprint(payload).to_le_bytes() != check {
            return Err("Trial checksum mismatch".into());
        }
        let mut data = payload.strip_prefix(MAGIC).ok_or("Unknown trial version")?;
        let mut flags = [0; 4];
        data.read_exact(&mut flags)?;
        if flags[0] > 2 || flags[1] > 1 || flags[2] > 1 || flags[3] > 1 {
            return Err("Invalid boat layout".into());
        }
        let (mut boat, pieces) = Self::configured(flags[2] != 0, true);
        boat.moored = flags[3] != 0;
        let mut start = [0f64; 3];
        for d in &mut start {
            let mut bytes = [0; 8];
            data.read_exact(&mut bytes)?;
            *d = f64::from_le_bytes(bytes);
        }
        let start = DVec3::from_array(start);
        let seed = if start.y > 0. { 19 } else { 7 };
        if start != START {
            let river =
                seed == 19 && (start - DVec3::new(1844., 159., 3640.)).abs().max_element() < 90.;
            let beach = start.y == 0. && start.x == -1051. && (-1075. ..=-984.).contains(&start.z);
            if !start.is_finite() || !(river || beach) || flags[2] != 0 {
                return Err("Invalid launch".into());
            }
            boat.set_launch(start, Quat::IDENTITY);
        }
        let mut models = Mining::default();
        models.ingest_detached(pieces, Vec3::ZERO, seed);
        boat.refit(
            Layout {
                cargo: i32::from(flags[0]) - 1,
                breach: flags[1] != 0,
            },
            &mut models,
        );
        let mut word = || -> std::io::Result<[u8; 8]> {
            let mut b = [0; 8];
            data.read_exact(&mut b)?;
            Ok(b)
        };
        let p = DVec3::new(
            f64::from_le_bytes(word()?),
            f64::from_le_bytes(word()?),
            f64::from_le_bytes(word()?),
        );
        let stored = f64::from_le_bytes(word()?);
        let fraction = f64::from_le_bytes(word()?);
        let tick = u64::from_le_bytes(word()?);
        let debt = u64::from_le_bytes(word()?);
        if !p.is_finite()
            || p.abs().max_element() > 1e7
            || !(0. ..1.).contains(&fraction)
            || tick % physics::VEHICLE != 0
            || stored < 0.
            || !stored.is_finite()
            || boat.hull.hold.as_mut().unwrap().fluid.exchange(stored) != stored
        {
            return Err("Invalid boat mass or time".into());
        }
        boat.timeline = physics::Clock {
            tick,
            debt,
            fraction,
        };
        boat.update_payload(boat.hull.com);
        boat.center = p;
        let mut f = [0f32; 18];
        for v in &mut f {
            let mut buf = [0; 4];
            data.read_exact(&mut buf)?;
            *v = f32::from_le_bytes(buf);
            if !v.is_finite() || v.abs() > 1e7 {
                return Err("Invalid boat motion".into());
            }
        }
        boat.rot = Quat::from_xyzw(f[0], f[1], f[2], f[3]);
        if !boat.rot.is_normalized() {
            return Err("Invalid boat frame".into());
        }
        boat.vel = Vec3::from_slice(&f[4..]);
        boat.omega = Vec3::from_slice(&f[7..]);
        boat.stroke = [f[10], f[11]];
        boat.phase = f[12];
        boat.elapsed = f[13];
        boat.peak_roll = f[14];
        boat.peak_pitch = f[15];
        boat.peak_tilt = f[16];
        boat.capsize = (f[17] >= 0.).then_some(f[17]);
        boat.initialized = true;
        let ocean = Ocean::read_state(&mut data, seed)?;
        if !data.is_empty() {
            return Err("Trailing trial bytes".into());
        }
        Ok((boat, models, ocean))
    }

    pub(crate) fn encode_session(
        &self,
        world: &frontier_world::World,
        surface: &mut crate::voxel_waves::Surface,
    ) -> Result<Vec<u8>> {
        let body = self.encode(&surface.ocean)?;
        let mut bytes = SESSION.to_vec();
        bytes.extend((body.len() as u64).to_le_bytes());
        bytes.extend(body);
        surface.write_wakes(world, &mut bytes)?;
        bytes.extend(fingerprint(&bytes).to_le_bytes());
        if bytes.len() > MAX_SESSION {
            return Err("Oversized trial checkpoint".into());
        }
        Ok(bytes)
    }

    pub(crate) fn decode_session(
        world: &frontier_world::World,
        bytes: &[u8],
    ) -> Result<(Self, Mining, crate::voxel_waves::Surface)> {
        if bytes.len() > MAX_SESSION {
            return Err("Oversized trial checkpoint".into());
        }
        let (boat, models, mut surface, ocean) = if bytes.starts_with(MAGIC) {
            let (boat, models, ocean) = Self::decode(bytes)?;
            (boat, models, crate::voxel_waves::Surface::default(), ocean)
        } else {
            let (payload, sum) = bytes.split_at(bytes.len().saturating_sub(8));
            if fingerprint(payload).to_le_bytes() != sum {
                return Err("Hull session checksum mismatch".into());
            }
            let mut input = payload
                .strip_prefix(SESSION)
                .ok_or("Unsupported hull session")?;
            let n = usize::try_from(crate::spillway::checkpoint::word(&mut input)?)?;
            let (body, mut tail) = input.split_at_checked(n).ok_or("Missing hull payload")?;
            let (boat, models, ocean) = Self::decode(body)?;
            let surface = crate::voxel_waves::Surface::read_wakes(world, &mut tail)?;
            if !tail.is_empty() {
                return Err("Unexpected wake data".into());
            }
            (boat, models, surface, ocean)
        };
        if world.seed() != if boat.stage() > 0. { 19 } else { 7 } {
            return Err("Wrong trial seed".into());
        }
        surface.ocean = ocean;
        Ok((boat, models, surface))
    }

    pub fn checkpoint(
        &mut self,
        models: &mut Mining,
        surface: &mut crate::voxel_waves::Surface,
        world: &frontier_world::World,
        restore: bool,
    ) -> Result<()> {
        let path = Path::new(if self.stage() > 0. {
            "output/play64/channel.bin"
        } else {
            "output/play64/hull.bin"
        });
        if restore {
            let mut bytes = Vec::new();
            std::fs::File::open(path)?
                .take(MAX_SESSION as u64 + 1)
                .read_to_end(&mut bytes)?;
            let (next, bodies, mut restored) = Self::decode_session(world, &bytes)?;
            if (next.stage() > 0.) != (self.stage() > 0.) {
                return Err("Wrong trial seed".into());
            }
            *self = next;
            *models = bodies;
            restored.invalidate_uploads(surface);
            restored.shore = surface.shore.take();
            *surface = restored;
        } else {
            let bytes = self.encode_session(world, surface)?;
            std::fs::create_dir_all(path.parent().unwrap())?;
            let tmp = path.with_extension(format!("{}.tmp", std::process::id()));
            let mut f = std::fs::File::create_new(&tmp)?;
            f.write_all(&bytes)?;
            f.sync_all()?;
            drop(f);
            std::fs::rename(tmp, path)?;
        }
        Ok(())
    }
}
