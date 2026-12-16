//! Optional persistent physical reaches. A saved session owns a fixed list
//! of reaches, so changing cameras cannot allocate or evict simulation state.
use super::*;
use crate::spillway::checkpoint::{check, fingerprint, word};
use std::{
    io::{self, Write},
    path::Path,
};

const VERSION: &[u8; 8] = b"FVSPL001";

impl WaterVoxels {
    pub(crate) fn start_session(&mut self, world: &World, path: &Path) -> crate::Result<()> {
        let mut staged = Self::fixed_reaches(world, Self::requested_anchors()?)?;
        if path.try_exists()? {
            check(path.metadata()?.len() < 128 * 1024 * 1024)?;
            staged.resume(&std::fs::read(path)?, world.seed())?;
        }
        *self = staged;
        Ok(())
    }

    pub(crate) fn requested_anchors() -> crate::Result<Vec<DVec3>> {
        let anchors = water_anchors();
        let requested = std::env::var("FRONTIER_WATER_ANCHORS").unwrap_or_default();
        if requested.split(';').count() != anchors.len() {
            return Err("Expected one to five world-space waterfall anchors".into());
        }
        Ok(anchors)
    }

    pub(crate) fn fixed_reaches(world: &World, anchors: Vec<DVec3>) -> crate::Result<Self> {
        let sources = anchored_sources(world, &anchors);
        if sources.is_empty() || sources.len() != anchors.len() {
            return Err("Water save needs distinct physical FRONTIER_WATER_ANCHORS".into());
        }
        Ok(Self {
            pinned: sources.len(),
            sources,
            anchors,
            world: Some(world.clone()),
            fixed: true,
            ..Self::default()
        })
    }

    pub(crate) fn checkpoint(&self, world: &World) -> crate::Result<Vec<u8>> {
        check(
            self.fixed
                && self.pending.is_none()
                && self.world.as_ref().is_some_and(|w| {
                    w.shares_terrain_source_lineage(world) && w.shares_terrain_edits(world)
                }),
        )?;
        Ok(self.encode(world.seed())?)
    }

    pub(crate) fn save_session(&self, world: &World, path: &Path) -> crate::Result<()> {
        let bytes = self.checkpoint(world)?;
        let mut tmp = path.as_os_str().to_owned();
        tmp.push(format!(".{}.tmp", std::process::id()));
        let mut file = std::fs::File::create_new(&tmp)?;
        file.write_all(&bytes)?;
        file.sync_all()?;
        std::fs::rename(tmp, path)?;
        Ok(())
    }

    pub(super) fn encode(&self, seed: u64) -> io::Result<Vec<u8>> {
        let mut out = VERSION.to_vec();
        for n in [
            seed,
            voxel_size().to_bits(),
            self.time.to_bits(),
            self.ticks,
            self.supplied,
            self.returned,
            self.sources.len() as u64,
        ] {
            out.extend(n.to_le_bytes());
        }
        for s in &self.sources {
            check(s.pinned && s.spillway.is_some())?;
            for n in [s.key.x, s.key.y, s.key.z] {
                out.extend(n.to_le_bytes());
            }
            s.spillway.as_ref().unwrap().encode_state(&mut out);
        }
        out.extend((self.airborne.len() as u64).to_le_bytes());
        for p in &self.airborne {
            let index = self
                .sources
                .iter()
                .position(|s| Some(s.key) == p.owner)
                .ok_or(io::ErrorKind::InvalidData)?;
            out.extend((index as u64).to_le_bytes());
            for n in p
                .position
                .to_array()
                .into_iter()
                .chain(p.velocity.to_array())
                .chain([p.age])
            {
                out.extend(n.to_le_bytes());
            }
        }
        out.extend(fingerprint(&out).to_le_bytes());
        Ok(out)
    }

    // Decode only into a freshly surveyed, unpublished solver.
    pub(crate) fn resume(&mut self, bytes: &[u8], seed: u64) -> io::Result<()> {
        check(bytes.len() >= 16 && bytes.starts_with(VERSION))?;
        let (data, mut digest) = bytes.split_at(bytes.len() - 8);
        check(fingerprint(data) == word(&mut digest)?)?;
        let mut input = &data[8..];
        check(word(&mut input)? == seed && word(&mut input)? == voxel_size().to_bits())?;
        self.time = f64::from_bits(word(&mut input)?);
        check((0.0..STEP).contains(&self.time))?;
        self.ticks = word(&mut input)?;
        self.supplied = word(&mut input)?;
        self.returned = word(&mut input)?;
        check(word(&mut input)? == self.sources.len() as u64)?;
        for s in &mut self.sources {
            for n in [s.key.x, s.key.y, s.key.z] {
                check(word(&mut input)? == n as u64)?;
            }
            s.spillway
                .as_mut()
                .ok_or(io::ErrorKind::InvalidData)?
                .decode_state(&mut input)?;
        }
        let count = word(&mut input)?;
        check(
            count <= MAX_AIRBORNE as u64 && self.supplied.checked_sub(self.returned) == Some(count),
        )?;
        for _ in 0..count {
            let index = word(&mut input)? as usize;
            check(index < self.sources.len())?;
            let mut v = [0.; 7];
            for value in &mut v {
                *value = f64::from_bits(word(&mut input)?);
            }
            check(
                v.iter().all(|x| x.is_finite() && x.abs() < 1e11)
                    && (0.0..=PARCEL_LIFETIME + STEP).contains(&v[6]),
            )?;
            self.airborne.push(Parcel {
                position: DVec3::from_slice(&v),
                velocity: DVec3::from_slice(&v[3..]),
                age: v[6],
                owner: Some(self.sources[index].key),
            });
        }
        for s in &self.sources {
            let r = s.spillway.as_ref().unwrap();
            let [incoming, upper, pool, out] = r.balance();
            let airborne = self
                .airborne
                .iter()
                .filter(|p| p.owner == Some(s.key))
                .count() as u64;
            check(
                incoming + r.backwater + r.pool_imported == upper + pool + r.film + out + airborne,
            )?;
        }
        check(input.is_empty())
    }
}
