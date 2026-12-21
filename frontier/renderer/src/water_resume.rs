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

    /// Discover once when creating a world. The selected reaches are part
    /// of that world, independent of future camera positions or headings.
    pub(crate) fn survey_anchors(
        world: &World,
        spawn: DVec3,
        limit: usize,
    ) -> crate::Result<Vec<DVec3>> {
        let terrain = world
            .fbm_terrain()
            .filter(|t| t.physical_waterfalls())
            .ok_or("Automatic spillways need native physical terrain")?;
        if !(1..=MAX_SOURCES).contains(&limit) {
            return Err("Use auto or auto:1 through auto:16 for waterfall discovery".into());
        }
        // One large terrain query can exceed the watershed coverage bound.
        // Tile the view, deduplicate shared channels, then verify each key
        // against a survey at the actual upper lip before allocating a bed.
        const RANGE: f64 = 6000.;
        let side = 2400. * terrain.params().horizontal_scale / 1800.;
        let divisions = (2. * RANGE / side).ceil().clamp(1., 64.) as usize;
        let mut candidates = std::collections::BTreeMap::new();
        let step = 2. * RANGE / divisions as f64;
        for x in 0..divisions {
            for z in 0..divisions {
                let a = spawn.x - RANGE + x as f64 * step;
                let b = spawn.z - RANGE + z as f64 * step;
                for reach in terrain.waterfall_reaches([a, b], [a + step, b + step]) {
                    let p = DVec3::from_array(reach.upstream);
                    let distance = (p.x - spawn.x).hypot(p.z - spawn.z);
                    if distance <= RANGE {
                        candidates.insert(Cell::from_meters(reach.upstream), (distance, p));
                    }
                }
            }
        }
        let mut ordered: Vec<_> = candidates.into_iter().collect();
        ordered.sort_by(|a, b| a.1 .0.total_cmp(&b.1 .0));
        let mut selected = Vec::new();
        for (key, (_, p)) in ordered {
            if terrain
                .waterfall_reaches([p.x - 1., p.z - 1.], [p.x + 1., p.z + 1.])
                .iter()
                .any(|r| Cell::from_meters(r.upstream) == key)
            {
                selected.push(p);
                if selected.len() == limit {
                    break;
                }
            }
        }
        if selected.is_empty() {
            return Err("No physical waterfall found within 6 km of spawn".into());
        }
        Ok(selected)
    }

    pub(crate) fn requested_anchors() -> crate::Result<Vec<DVec3>> {
        let anchors = water_anchors();
        let requested = std::env::var("FRONTIER_WATER_ANCHORS").unwrap_or_default();
        if requested.split(';').count() != anchors.len() {
            return Err("Expected one to sixteen world-space waterfall anchors".into());
        }
        Ok(anchors)
    }

    pub(crate) fn fixed_reaches(world: &World, anchors: Vec<DVec3>) -> crate::Result<Self> {
        if !(1..=MAX_SOURCES).contains(&anchors.len()) {
            return Err("Expected one to sixteen physical waterfall anchors".into());
        }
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
