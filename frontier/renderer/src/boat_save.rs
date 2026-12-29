//! Standalone ocean and river trials. No player-world data lives in this file.
//! Persist the load, hull edits and ocean. Camera and keys are transient.
use super::*;
use crate::{mining::Mining, ocean::Ocean, spillway::checkpoint::fingerprint, Result};
use frontier_world::World;
use std::{io::Read, path::PathBuf};

// 06 prefixes the ordinary 03/05 body with both dynamic sweeps. One
// checksum covers the entire payload. Refuse to discard live motion when
// crossing back into a launcher without hinge support.
// 07 embeds the bounded source ahead of a normal trial record. A
// checkpoint never follows a filesystem path or trusts cached topology.
// 08 preserves the amount of trapped air across venting and patching.
// 09 stores four surface coordinates per compartment followed by water
// and gas for rooms after the first. Earlier fields retain room zero.
const PACK: &[u8; 8] = b"FVLOAD01";
const ROOMS: &[u8; 8] = b"FVHULL09";
const AIR: &[u8; 8] = b"FVHULL08";
const SHELL: &[u8; 8] = b"FVHULL07";
const HINGES: &[u8; 8] = b"FVHULL06";
const SESSION: &[u8; 8] = b"FVHULL04";
const MAGIC: &[u8; 8] = b"FVHULL03";
// Keep the original body bytes when no overflow has occurred. The wake
// envelope (04) carries a length-delimited body of either version.
const WITH_OVERFLOW: &[u8; 8] = b"FVHULL05";

#[derive(Clone, Copy)]
enum Launch {
    Trial,
    Shared,
    Earth { seed: u64, origin: DVec3 },
}

fn earth_ocean(world: &World) -> bool {
    world.is_highlands() && frontier_world::volume_fbm::earth::enabled()
}

fn session_limit(world: &World) -> usize {
    // Four separate wake regions occupy 4 × 128² × 21 bytes before
    // the hull and ocean state. Retain the original legacy file bound.
    if earth_ocean(world) { 2 << 20 } else { 1 << 20 }
}

impl Boat {
    fn checkpoint_path(&self, world: &World) -> PathBuf {
        if earth_ocean(world) {
            PathBuf::from("output/earth-rowboat").join(format!("{}.bin", world.seed()))
        } else if self.stage() > 0. {
            "output/play64/channel.bin".into()
        } else {
            "output/play64/hull.bin".into()
        }
    }

    pub(crate) fn encode(&self, ocean: &Ocean) -> Result<Vec<u8>> {
        // A stand-alone hull record has no walking-controller state. A
        // seated record would duplicate the detached passenger on reload.
        if !self.aboard() {
            return Err("Reboard before saving the hull".into());
        }
        if !self.initialized || ocean.field.limit() == 0 {
            return Err("Wait for the first ocean tick".into());
        }
        self.encode_record(Some(ocean))
    }

    // The shared world owns the surface and the walking controller. Record
    // passenger spin here only while the rider is outside the hull.
    pub(crate) fn world_record(&self) -> Result<Vec<u8>> {
        if !self.initialized {
            return Err("Wait for the first vessel tick".into());
        }
        self.encode_record(None)
    }

    fn encode_record(&self, ocean: Option<&Ocean>) -> Result<Vec<u8>> {
        let hold = self.hull.holds.first().ok_or("No trial hold")?;
        let mut out = Vec::new();
        if let Some(air) = &self.hull.air[0] {
            out.extend(AIR);
            out.extend(air.reference.to_le_bytes());
        }
        if let Some(shell) = &self.shell {
            out.extend(SHELL);
            out.extend((shell.source.len() as u32).to_le_bytes());
            out.extend(shell.source.as_bytes());
        }
        if self.carried_kg > 0. {
            out.extend(PACK);
            out.extend(self.carried_kg.to_le_bytes());
        }
        if self.hull.holds.len() > 1 || hold.motion() != [0.; 4] {
            out.extend(ROOMS);
            out.extend((self.hull.holds.len() as u16).to_le_bytes());
            for (i, h) in self.hull.holds.iter().enumerate() {
                for x in h.motion() {
                    out.extend(x.to_le_bytes());
                }
                if i > 0 {
                    out.extend(h.fluid.water().to_le_bytes());
                    out.extend(
                        self.hull.air[i]
                            .as_ref()
                            .map_or(-1., |a| a.reference)
                            .to_le_bytes(),
                    );
                }
            }
        }
        if let Some(oars) = &self.oars {
            out.extend(HINGES);
            for oar in oars {
                for f in oar.state() {
                    out.extend(f.to_le_bytes());
                }
            }
        }
        if self.refit_overflow > 0. {
            out.extend(WITH_OVERFLOW);
            out.extend(self.refit_overflow.to_le_bytes());
        } else {
            out.extend(MAGIC);
        }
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
        if let Some(ocean) = ocean {
            ocean.write_state(&mut out);
        } else if let Some(spin) = self.ashore_spin {
            if !spin.is_finite() {
                return Err("Invalid passenger spin".into());
            }
            out.push(1);
            for v in spin.to_array() {
                out.extend(v.to_le_bytes());
            }
        } else {
            out.push(0);
        }
        out.extend(fingerprint(&out).to_le_bytes());
        Ok(out)
    }

    pub(crate) fn decode(bytes: &[u8]) -> Result<(Self, Mining, Ocean)> {
        Self::decode_mode(bytes, oar_hinge::enabled())
    }

    pub(super) fn decode_mode(bytes: &[u8], allow_hinges: bool) -> Result<(Self, Mining, Ocean)> {
        Self::decode_record(bytes, allow_hinges, Launch::Trial)
    }

    pub(crate) fn from_world_record(bytes: &[u8], seed: u64) -> Result<(Self, Mining)> {
        let (boat, mut models, _) = Self::decode_record(bytes, oar_hinge::enabled(), Launch::Shared)?;
        let expected = if boat.start == Self::highlands_start() {8}
            else if boat.stage() > 0. {19} else {7};
        if seed != expected {
            return Err("Vessel launch differs from world seed".into());
        }
        for (model, (pivot, rotation)) in models.detached.iter_mut().zip(boat.poses()) {
            model.set_model_pose(pivot, rotation);
        }
        Ok((boat, models))
    }

    fn decode_record(
        bytes: &[u8],
        allow_hinges: bool,
        launch: Launch,
    ) -> Result<(Self, Mining, Ocean)> {
        let (payload, check) = bytes
            .split_at_checked(bytes.len().saturating_sub(8))
            .ok_or("Missing trial state")?;
        if fingerprint(payload).to_le_bytes() != check {
            return Err("Trial checksum mismatch".into());
        }
        let (payload, gas) = if let Some(mut body) = payload.strip_prefix(AIR) {
            let mut buf = [0; 8];
            body.read_exact(&mut buf)?;
            let volume = f64::from_le_bytes(buf);
            // A tank never starts with more atmospheric air than fits
            // inside the supported construction bounds.
            if !(0. ..=21. * 10. * 53. * f64::from(E).powi(3)).contains(&volume) {
                return Err("Invalid trapped air volume".into());
            }
            (body, Some(volume))
        } else {
            (payload, None)
        };
        let (payload, shell) = if let Some(mut body) = payload.strip_prefix(SHELL) {
            let mut length = [0; 4];
            body.read_exact(&mut length)?;
            let (source, data) = body
                .split_at_checked(u32::from_le_bytes(length) as usize)
                .ok_or("Missing embedded hull source")?;
            (
                data,
                Some(boat_shell::Shell::parse(std::str::from_utf8(source)?)?),
            )
        } else {
            (payload, None)
        };
        let (payload, carried) = if let Some(mut body) = payload.strip_prefix(PACK) {
            let mut b = [0; 8];
            body.read_exact(&mut b)?;
            let kg = f64::from_le_bytes(b);
            if !(0. ..=1024.).contains(&kg) {
                return Err("Invalid passenger payload".into());
            }
            (body, kg)
        } else {
            (payload, 0.)
        };
        let (payload, rooms) = if let Some(mut body) = payload.strip_prefix(ROOMS) {
            let mut buf = [0; 2];
            body.read_exact(&mut buf)?;
            let count = u16::from_le_bytes(buf) as usize;
            if count == 0 {
                return Err("Empty compartment list".into());
            }
            let (states, body) = body
                .split_at_checked(count * 48 - 16)
                .ok_or("Missing compartment state")?;
            (body, Some((count, states)))
        } else {
            (payload, None)
        };
        let (payload, oars) = if let Some(mut data) = payload.strip_prefix(HINGES) {
            if !allow_hinges {
                return Err(
                    "This save requires FRONTIER_PHYSICS_64=1 and FRONTIER_OAR_HINGES=1".into(),
                );
            }
            let mut pair = oar_hinge::pair();
            for oar in &mut pair {
                let mut state = [0.; 4];
                for v in &mut state {
                    let mut b = [0; 8];
                    data.read_exact(&mut b)?;
                    *v = f64::from_le_bytes(b);
                }
                if !oar.restore(state) {
                    return Err("Invalid oar motion".into());
                }
            }
            (data, Some(pair))
        } else {
            (payload, None)
        };
        let (mut data, overflow) = if let Some(mut body) = payload.strip_prefix(WITH_OVERFLOW) {
            let mut buf = [0; 8];
            body.read_exact(&mut buf)?;
            let value = f64::from_le_bytes(buf);
            if !value.is_finite() || value <= 0. || value > u64::MAX as f64 {
                return Err("Invalid refit overflow".into());
            }
            (body, value)
        } else {
            (
                payload.strip_prefix(MAGIC).ok_or("Unknown trial version")?,
                0.,
            )
        };
        let mut flags = [0; 4];
        data.read_exact(&mut flags)?;
        if flags[0] > 2 || flags[1] > 1 || flags[2] > 1 || flags[3] > 1 {
            return Err("Invalid boat layout".into());
        }
        let (mut boat, pieces) = Self::configured_shell(flags[2] != 0, true, shell);
        boat.oars = oars;
        boat.moored = flags[3] != 0;
        boat.refit_overflow = overflow;
        let mut start = [0f64; 3];
        for d in &mut start {
            let mut bytes = [0; 8];
            data.read_exact(&mut bytes)?;
            *d = f64::from_le_bytes(bytes);
        }
        let start = DVec3::from_array(start);
        let island = matches!(launch, Launch::Shared) && start == Self::highlands_start();
        let seed = match launch {
            // Compare the recorded launch, not the boat's current position,
            // against the location already surveyed when this game opened.
            Launch::Earth { seed, origin } => {
                if start != origin || start.y != 0. {
                    return Err("Wrong Earth ocean launch".into());
                }
                boat.launch_at_sea(start);
                seed
            }
            _ if island => 8,
            _ if start.y > 0. => 19,
            _ => 7,
        };
        if !matches!(launch, Launch::Earth { .. }) && start != START {
            let river =
                seed == 19 && (start - DVec3::new(1844., 159., 3640.)).abs().max_element() < 90.;
            let beach = start.y == 0. && start.x == -1051. && (-1075. ..=-984.).contains(&start.z);
            if !start.is_finite() || !(river || beach || island) || flags[2] != 0 {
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
            || boat.hull.holds.first_mut().unwrap().fluid.exchange(stored) != stored
        {
            return Err("Invalid boat mass or time".into());
        }
        if let Some(volume) = gas {
            boat.hull.air[0]
                .as_mut()
                .ok_or("Gas inventory requires a closed tank")?
                .reference = volume;
        } else if boat.hull.air[0].is_some() {
            // 07 treated all tanks as vented, including on resume.
            boat.hull.air[0] = Some(boat_air::Air::ambient(boat.hull.holds.first().unwrap()));
        }
        if let Some((count, mut states)) = rooms {
            if count != boat.hull.holds.len() {
                return Err("Compartment count changed".into());
            }
            let mut scalar = || -> std::io::Result<f64> {
                let mut b = [0; 8];
                states.read_exact(&mut b)?;
                Ok(f64::from_le_bytes(b))
            };
            for (i, h) in boat.hull.holds.iter_mut().enumerate() {
                if !h.restore_motion([scalar()?, scalar()?, scalar()?, scalar()?]) {
                    return Err("Invalid liquid motion".into());
                }
                if i > 0 {
                    let v = scalar()?;
                    if v < 0. || !v.is_finite() || h.fluid.exchange(v) != v {
                        return Err("Invalid water volume".into());
                    }
                    let gas = scalar()?;
                    match &mut boat.hull.air[i] {
                        Some(a)
                            if (0. ..=21. * 10. * 53. * f64::from(E).powi(3)).contains(&gas) =>
                        {
                            a.reference = gas
                        }
                        None if gas == -1. => (),
                        _ => return Err("Invalid gas inventory".into()),
                    }
                }
            }
        } else if boat.hull.holds.len() != 1 {
            return Err("Missing compartment inventory".into());
        }
        boat.carried_kg = carried;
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
        let ocean = if matches!(launch, Launch::Shared) {
            let mut tag = [0];
            data.read_exact(&mut tag)?;
            match tag[0] {
                0 => (),
                1 => {
                    let mut spin = DVec3::ZERO;
                    for i in 0..3 {
                        let mut b = [0; 8];
                        data.read_exact(&mut b)?;
                        spin[i] = f64::from_le_bytes(b);
                    }
                    if !spin.is_finite() || spin.abs().max_element() > 1e7 {
                        return Err("Invalid passenger spin".into());
                    }
                    boat.ashore_spin = Some(spin);
                    boat.update_payload(boat.hull.com);
                    // The record already uses the unloaded mass frame.
                    boat.center = p;
                    boat.vel = Vec3::from_slice(&f[4..]);
                }
                _ => return Err("Invalid passenger flag".into()),
            }
            Ocean::default()
        } else {
            Ocean::read_state(&mut data, seed)?
        };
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
        if bytes.len() > session_limit(world) {
            return Err("Oversized trial checkpoint".into());
        }
        Ok(bytes)
    }

    fn decode_session(
        &self,
        world: &World,
        bytes: &[u8],
    ) -> Result<(Self, Mining, crate::voxel_waves::Surface)> {
        if bytes.len() > session_limit(world) {
            return Err("Oversized trial checkpoint".into());
        }
        let (boat, models, mut surface, ocean) = if bytes.starts_with(MAGIC)
            || bytes.starts_with(WITH_OVERFLOW)
            || bytes.starts_with(HINGES)
            || bytes.starts_with(SHELL)
            || bytes.starts_with(AIR)
        {
            if earth_ocean(world) {
                return Err("Earth hull checkpoints require a seeded wake record".into());
            }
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
            let launch = if earth_ocean(world) {
                Launch::Earth { seed: world.seed(), origin: self.start }
            } else {
                Launch::Trial
            };
            let (boat, models, ocean) = Self::decode_record(body, oar_hinge::enabled(), launch)?;
            // This verifies the stored seed, even when two surveyed
            // worlds happen to share the same clear anchorage.
            let surface = crate::voxel_waves::Surface::read_wakes(world, &mut tail)?;
            if !tail.is_empty() {
                return Err("Unexpected wake data".into());
            }
            (boat, models, surface, ocean)
        };
        if !earth_ocean(world) && world.seed() != if boat.stage() > 0. { 19 } else { 7 } {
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
        mut sky: crate::save_file::Atmosphere,
    ) -> Result<()> {
        if !self.aboard() {
            return Err("Reboard before using the hull checkpoint".into());
        }
        let path = self.checkpoint_path(world);
        if restore {
            let bytes = crate::save_file::read_bounded(
                &path,
                (session_limit(world) + crate::save_file::EXTRA + 24) as u64,
            )?;
            let (payload, climate) = crate::save_file::split_play(&bytes)?;
            let (next, bodies, mut restored) = self.decode_session(world, payload)?;
            if (next.stage() > 0.) != (self.stage() > 0.) {
                return Err("Wrong trial seed".into());
            }
            sky.restore(climate)?;
            *self = next;
            *models = bodies;
            restored.invalidate_uploads(surface);
            restored.shore = surface.shore.take();
            *surface = restored;
        } else {
            let bytes = self.encode_session(world, surface)?;
            std::fs::create_dir_all(path.parent().unwrap())?;
            sky.publish(&path, &bytes)?;
        }
        Ok(())
    }
}

#[test]
#[ignore = "Earth-only native watercraft survey"]
fn earth_ocean_launch_round_trips_a_seeded_hull_and_rejects_other_worlds() {
    use crate::voxel_waves::Surface;
    use glam::Vec2;

    let world = frontier_habitat::world(44);
    let launch = crate::ocean_launch::survey(&world).unwrap();
    let (mut boat, _) = Boat::configured(false, true);
    let legacy = World::new(7);
    assert_eq!(boat.checkpoint_path(&legacy), PathBuf::from("output/play64/hull.bin"));
    boat.launch_at_sea(launch);
    assert_eq!(boat.checkpoint_path(&world), PathBuf::from("output/earth-rowboat/44.bin"));

    let mut water = Surface::default();
    water.ocean.advance(launch, world.seed(), 1. / 30., |_| Vec2::new(6., 9.));
    boat.advance(&water.ocean.field, Vec3::ZERO, 1. / 30., [1., 1.]);
    let bytes = boat.encode_session(&world, &mut water).unwrap();
    let (mut restored, mut models, sea) = boat.decode_session(&world, &bytes).unwrap();
    assert_eq!(restored.position(), boat.position());
    assert!(sea.ocean.field == water.ocean.field);
    restored.reset(&mut models);
    assert_eq!(restored.position(), launch);
    assert_eq!(restored.start_rot, boat.start_rot);

    let other = frontier_habitat::world(45);
    assert_ne!(boat.checkpoint_path(&world), boat.checkpoint_path(&other));
    assert!(boat.decode_session(&other, &bytes).is_err());
    assert!(boat.decode_session(&world, &boat.encode(&water.ocean).unwrap()).is_err());
    boat.launch_at_sea(launch + DVec3::X);
    assert!(boat.decode_session(&world, &bytes).is_err());
}
