//! Publish a complete file from a synced sibling. Only the
//! process that created the temporary file may clean up a failed write.
use std::{
    fs::File,
    io::{self, Read, Write},
    path::Path,
};

pub(crate) fn publish(path: &Path, bytes: &[u8]) -> io::Result<()> {
    publish_with(path, |file| file.write_all(bytes))
}

pub(crate) fn publish_with(
    path: &Path,
    write: impl FnOnce(&mut File) -> io::Result<()>,
) -> io::Result<()> {
    stage(path, write, |tmp| std::fs::rename(tmp, path))
}

/// Publish into a free slot, including when another writer is racing us.
/// A hard link is atomic and never replaces an existing destination.
pub(crate) fn publish_new(path: &Path, bytes: &[u8]) -> io::Result<()> {
    stage(path, |file| file.write_all(bytes), |tmp| {
        std::fs::hard_link(tmp, path)?;
        std::fs::remove_file(tmp)
    })
}

fn stage(
    path: &Path,
    write: impl FnOnce(&mut File) -> io::Result<()>,
    publish: impl FnOnce(&Path) -> io::Result<()>,
) -> io::Result<()> {
    // A killed process can leave a partial sibling and its PID can be
    // reused. Never truncate a sibling we did not create, even on restart.
    let mut attempt = 0;
    let (tmp, mut file) = loop {
        let mut tmp = path.as_os_str().to_owned();
        tmp.push(format!(".{}.{attempt}.tmp", std::process::id()));
        match File::create_new(&tmp) {
            Ok(file) => break (tmp, file),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists && attempt < 128 => {
                attempt += 1;
            }
            Err(e) => return Err(e),
        }
    };
    let result = (|| {
        write(&mut file)?;
        file.sync_all()?;
        drop(file);
        publish(Path::new(&tmp))
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    result?;
    #[cfg(unix)]
    File::open(
        path.parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or(Path::new(".")),
    )?
    .sync_all()?;
    Ok(())
}

/// Limit the actual stream as well as the length on the opened descriptor.
/// A metadata check on a path followed by a separate read can race a rename.
pub(crate) fn read_bounded(path: &Path, limit: u64) -> io::Result<Vec<u8>> {
    let file = File::open(path)?;
    let metadata = file.metadata()?;
    if !metadata.is_file() || metadata.len() > limit {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "invalid checkpoint size or type",
        ));
    }
    let mut bytes = Vec::new();
    bytes
        .try_reserve_exact(metadata.len() as usize)
        .map_err(io::Error::other)?;
    file.take(limit.saturating_add(1)).read_to_end(&mut bytes)?;
    if bytes.len() as u64 != metadata.len() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "checkpoint changed during read",
        ));
    }
    Ok(bytes)
}

use crate::spillway::checkpoint::{check, fingerprint, word};

const SCENE_LIMIT: usize = crate::aircraft::Aircraft::FLIGHT_LIMIT + 2 * 1024 * 1024;
const LIMIT: usize = SCENE_LIMIT + crate::world_weather::WEATHER_LIMIT + 32;

pub(crate) struct Climate<'a> {
    speed: f32,
    day_night: bool,
    state: &'a [u8],
}

pub(crate) struct Atmosphere<'a> {
    pub session: Option<&'a mut crate::world_weather::Session>,
    pub clock: &'a mut crate::world_weather::Clock,
    pub settings: &'a mut crate::settings::VisualSettings,
}
pub(crate) const EXTRA: usize = crate::world_weather::WEATHER_LIMIT + 32;

impl Atmosphere<'_> {
    // The inner records validate their own versions, seed and length.
    // Only interactive sessions have a weather owner.
    pub fn publish(&self, path: &Path, scene: &[u8]) -> crate::Result<()> {
        if !crate::physics::enabled() {
            return Ok(publish(path, scene)?);
        }
        let weather = crate::world_weather::encode_weather(self.session.as_deref(), self.clock)?;
        let climate = Climate {
            state: &weather,
            speed: self.settings.time_speed,
            day_night: self.settings.day_night,
        };
        let header = pack_session(&[], climate)?;
        // Keep the envelope bounded regardless of mining world size.
        // A separate checksum connects the two records, without a second
        // allocation of every cell in a large mine.
        let mut tag = b"FVPLAYW1".to_vec();
        tag.extend((header.len() as u64).to_le_bytes());
        tag.extend(fingerprint(scene).to_le_bytes());
        tag.extend(header);
        publish_with(path, |file| {
            file.write_all(&tag)?;
            file.write_all(scene)
        })?;
        Ok(())
    }

    pub fn restore(&mut self, climate: Option<Climate<'_>>) -> crate::Result<()> {
        if let Some(climate) = climate {
            let clock =
                crate::world_weather::restore_weather(self.session.as_deref_mut(), climate.state)?;
            self.settings.time_speed = climate.speed;
            self.settings.day_night = climate.day_night;
            self.settings.day_length = clock.solar.length_seconds();
            *self.clock = clock;
        }
        Ok(())
    }
}

/// Select the generator before restore without copying a large climate or mine.
/// The normal loader still validates the full header, identity and checksum.
pub(crate) fn play_prefix(path: &Path, dst: &mut [u8]) -> io::Result<()> {
    use std::io::{Read, Seek, SeekFrom};
    let mut file = std::fs::File::open(path)?;
    let mut tag = [0; 16];
    file.read_exact(&mut tag)?;
    let offset = if tag.starts_with(b"FVPLAYW1") {
        let length = u64::from_le_bytes(tag[8..].try_into().unwrap());
        if length > EXTRA as u64 { return Err(io::ErrorKind::InvalidData.into()); }
        24 + length
    } else { 0 };
    file.seek(SeekFrom::Start(offset))?;
    file.read_exact(dst)
}

pub(crate) fn split_play(bytes: &[u8]) -> crate::Result<(&[u8], Option<Climate<'_>>)> {
    let Some(mut src) = bytes.strip_prefix(b"FVPLAYW1") else {
        return Ok((bytes, None));
    };
    let n = usize::try_from(word(&mut src)?)?;
    let sum = word(&mut src)?;
    check(n <= EXTRA && n < src.len())?;
    let (header, scene) = src.split_at(n);
    let (rest, climate) = unpack_session(header)?;
    check(climate.is_some() && rest.is_empty() && sum == fingerprint(scene))?;
    Ok((scene, climate))
}

fn pack_session(scene: &[u8], climate: Climate<'_>) -> crate::Result<Vec<u8>> {
    check(climate.state.len() <= crate::world_weather::WEATHER_LIMIT && !climate.state.is_empty())?;
    check((0.0..=64.).contains(&climate.speed) && scene.len() <= SCENE_LIMIT)?;
    let mut data = b"FVFLYW02".to_vec();
    data.extend(climate.speed.to_le_bytes());
    data.push(climate.day_night as u8);
    data.extend((climate.state.len() as u64).to_le_bytes());
    data.extend(climate.state);
    data.extend(scene);
    data.extend(fingerprint(&data).to_le_bytes());
    Ok(data)
}

fn unpack_session(bytes: &[u8]) -> crate::Result<(&[u8], Option<Climate<'_>>)> {
    if bytes.starts_with(b"FVFLYW01") {
        return Ok((bytes, None));
    }
    check((30..=LIMIT).contains(&bytes.len()))?;
    let (data, mut trailer) = bytes.split_at(bytes.len() - 8);
    check(fingerprint(data) == word(&mut trailer)?)?;
    let mut src = data
        .strip_prefix(b"FVFLYW02")
        .ok_or("Unknown atmosphere save")?;
    let mut controls = [0; 5];
    src.read_exact(&mut controls)?;
    let speed = f32::from_le_bytes(controls[..4].try_into()?);
    check((0.0..=64.).contains(&speed) && controls[4] <= 1)?;
    let n = usize::try_from(word(&mut src)?)?;
    check(n > 0 && n <= crate::world_weather::WEATHER_LIMIT && n <= src.len())?;
    let (state, scene) = src.split_at(n);
    Ok((
        scene,
        Some(Climate {
            speed,
            day_night: controls[4] != 0,
            state,
        }),
    ))
}

fn pack(plane: &[u8], motion: &[u8]) -> crate::Result<Vec<u8>> {
    let mut out = b"FVFLYW01".to_vec();
    out.extend((plane.len() as u64).to_le_bytes());
    out.extend(plane);
    out.extend(motion);
    out.extend(fingerprint(&out).to_le_bytes());
    check(out.len() <= SCENE_LIMIT)?;
    Ok(out)
}

fn unpack(bytes: &[u8]) -> crate::Result<(&[u8], &[u8])> {
    check((24..=SCENE_LIMIT).contains(&bytes.len()))?;
    let (data, mut checksum) = bytes.split_at(bytes.len() - 8);
    check(fingerprint(data) == word(&mut checksum)?)?;
    let mut src = data
        .strip_prefix(b"FVFLYW01")
        .ok_or("Unknown flight save")?;
    let length = usize::try_from(word(&mut src)?)?;
    check(length <= src.len())?;
    Ok(src.split_at(length))
}

fn flight_path(world: &frontier_world::World, model: &str, restore: bool) -> io::Result<std::path::PathBuf> {
    let seed = world.seed();
    let legacy = Path::new("output/play64").join(format!("flight-{seed}-{model}.bin"));
    if let Some(key) = crate::mining::session::earth_checkpoint_key(world) {
        let path = Path::new("output/earth-play").join(format!("flight-{seed}-{model}-{key:016x}.bin"));
        // Old saves are read-only fallbacks. decode_flight still checks the
        // complete terrain history before accepting any flight checkpoint.
        if !restore || path.try_exists()? {
            return Ok(path);
        }
    }
    Ok(legacy)
}

impl crate::Viewer {
    pub(super) fn flight_checkpoint(&mut self, restore: bool) -> crate::Result<()> {
        if let Some(mining) = &mut self.game.mining {
            mining.check_bomb_save()?;
        }
        let current = self.game.aircraft.as_ref().ok_or("Board an aircraft first")?;
        let path = flight_path(&self.game.world, &format!("{:?}", current.kind()), restore)?;
        if restore {
            if self
                .game.destruction
                .support_cuts
                .as_ref()
                .is_some_and(|cuts| !cuts.is_empty())
            {
                return Err("Wait for the terrain support cuts to drain".into());
            }
            let limit = LIMIT;
            let mut bytes = Vec::new();
            File::open(&path)?
                .take(limit as u64 + 1)
                .read_to_end(&mut bytes)?;
            if bytes.len() > limit {
                return Err("Oversized flight checkpoint".into());
            }
            let (flight, climate) = unpack_session(&bytes)?;
            let (plane, mut motion) = unpack(flight)?;
            let (next, camera, scene) =
                crate::aircraft::Aircraft::decode_flight(plane, &self.game.world)?;
            if next.kind() != current.kind() {
                return Err("Aircraft model differs from this flight checkpoint".into());
            }
            let staged = if self.game.play_water.is_some() {
                let mut staged = crate::play_water::Interactions::default();
                let len = motion.len();
                staged.read_motion(&self.game.world, &mut motion)?;
                check(len > 0 && motion.is_empty())?;
                Some(staged)
            } else {
                check(motion.is_empty())?;
                None
            };
            // Weather is the last fallible step. Only exchange the live
            // scene and surface once the worker accepts its checkpoint.
            Atmosphere {
                session: self.game.world_weather.as_mut(),
                clock: &mut self.game.weather_clock,
                settings: &mut self.visual_settings,
            }
            .restore(climate)?;
            if let Some((water, surface)) = self.game.play_water.as_mut().zip(staged) {
                water.replace_motion(surface);
            }
            self.game.destruction = scene;
            self.game.aircraft = Some(next);
            self.game.camera = camera;
            self.keys.clear();
            self.pointer = None;
            self.close_cockpit_cursor();
        } else {
            let bytes = current.encode_flight(self.game.camera, &self.game.world, &self.game.destruction)?;
            std::fs::create_dir_all(path.parent().unwrap())?;
            let mut motion = Vec::new();
            if let Some(water) = self.game.play_water.as_mut() {
                water.write_motion(&self.game.world, &mut motion)?;
            }
            let state = crate::world_weather::encode_weather(
                self.game.world_weather.as_ref(),
                &self.game.weather_clock,
            )?;
            let snapshot = pack_session(
                &pack(&bytes, &motion)?,
                Climate {
                    state: &state,
                    speed: self.visual_settings.time_speed,
                    day_night: self.visual_settings.day_night,
                },
            )?;
            publish(&path, &snapshot)?;
        }
        eprintln!(
            "Flight {} at {}",
            if restore { "restored" } else { "saved" },
            path.display()
        );
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    #[ignore = "run with FRONTIER_EARTH=1"]
    fn earth_flight_checkpoint_keeps_classic_slot_read_only() {
        let world = frontier_world::World::highlands(44);
        let key = crate::mining::session::earth_checkpoint_key(&world).unwrap();
        let path = flight_path(&world, "Da62", false).unwrap();
        assert_eq!(path, Path::new("output/earth-play").join(format!("flight-44-Da62-{key:016x}.bin")));
        let old = Path::new("output/play64/flight-44-Da62.bin");
        let expected = if path.try_exists().unwrap() { path.as_path() } else { old };
        assert_eq!(flight_path(&world, "Da62", true).unwrap(), expected);
    }

    #[test]
    fn flight_and_motion_are_one_record() {
        let mut bytes = pack(b"plane", b"waves").unwrap();
        assert_eq!(unpack(&bytes).unwrap(), (&b"plane"[..], &b"waves"[..]));
        for n in 0..bytes.len() {
            assert!(unpack(&bytes[..n]).is_err());
            bytes[n] ^= 1;
            assert!(unpack(&bytes).is_err());
            bytes[n] ^= 1;
        }
    }
    #[test]
    fn combined_session_retains_old_reader_and_rejects_partial_controls() {
        let scene = pack(b"plane", b"water").unwrap();
        assert!(unpack_session(&scene).unwrap().1.is_none());
        let mut data = pack_session(
            &scene,
            Climate {
                state: b"weather",
                speed: 2.5,
                day_night: true,
            },
        )
        .unwrap();
        let (flight, climate) = unpack_session(&data).unwrap();
        assert_eq!(flight, scene);
        let c = climate.unwrap();
        assert!(c.day_night && c.speed == 2.5 && c.state == b"weather");
        for i in 0..data.len() {
            assert!(unpack_session(&data[..i]).is_err());
            data[i] ^= 1;
            assert!(unpack_session(&data).is_err());
            data[i] ^= 1;
        }
    }

    #[test]
    fn play_file_rejects_torn_weather_or_scene_and_preserves_legacy_bytes() {
        use frontier_runtime::weather::SolarClock;
        let path =
            std::env::temp_dir().join(format!("frontier-play-envelope-{}", std::process::id()));
        let mut clock = crate::world_weather::Clock::new(400., SolarClock::new(400., 1200.));
        let mut settings = crate::settings::VisualSettings::default();
        settings.time_speed = 2.;
        let mut sky = Atmosphere {
            session: None,
            clock: &mut clock,
            settings: &mut settings,
        };
        sky.publish(&path, b"world").unwrap();
        let mut bytes = std::fs::read(&path).unwrap();
        std::fs::remove_file(&path).unwrap();
        let (scene, climate) = split_play(&bytes).unwrap();
        assert_eq!(scene, b"world");
        if !crate::physics::enabled() {
            assert!(climate.is_none());
            return;
        }
        sky.clock.seconds = 600.;
        sky.settings.time_speed = 0.;
        sky.restore(climate).unwrap();
        assert_eq!(sky.clock.seconds, 400.);
        assert_eq!(sky.settings.time_speed, 2.);
        for i in 8..bytes.len() {
            assert!(split_play(&bytes[..i]).is_err());
            bytes[i] ^= 1;
            assert!(split_play(&bytes).is_err());
            bytes[i] ^= 1;
        }
        assert!(split_play(b"world").unwrap().1.is_none());
    }
    #[test]
    fn interrupted_save_leaves_primary_and_unowned_sibling_intact() {
        let dir = std::env::temp_dir().join(format!("frontier-interrupt-{}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        let path = dir.join("play.bin");
        let sibling = dir.join(format!("play.bin.{}.0.tmp", std::process::id()));
        publish(&path, b"original").unwrap();
        std::fs::write(&sibling, b"interrupted").unwrap();
        assert!(publish_with(&path, |file| {
            file.write_all(b"partial")?;
            Err(io::Error::other("interrupted"))
        })
        .is_err());
        assert_eq!(read_bounded(&path, 8).unwrap(), b"original");
        assert!(read_bounded(&path, 7).is_err());
        publish(&path, b"new").unwrap();
        assert_eq!(read_bounded(&path, 3).unwrap(), b"new");
        assert_eq!(std::fs::read(&sibling).unwrap(), b"interrupted");
        std::fs::remove_file(sibling).unwrap();
        std::fs::remove_file(path).unwrap();
        std::fs::remove_dir(dir).unwrap();
    }

    #[test]
    fn failed_rename_releases_only_our_sibling() {
        let dir = std::env::temp_dir().join(format!("frontier-publication-{}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        let path = dir.join("state");
        std::fs::create_dir(&path).unwrap();
        assert!(publish(&path, b"bad").is_err());
        std::fs::remove_dir(&path).unwrap();
        publish(&path, b"old").unwrap();
        publish(&path, b"new").unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"new");
        std::fs::remove_file(&path).unwrap();
        std::fs::remove_dir(dir).unwrap();
    }
}

#[cfg(test)]
#[test]
#[ignore = "paired DA62 flight with a live forecasting worker"]
fn flight_replays_through_weather_and_ocean_epochs() -> crate::Result<()> {
    use crate::{
        aircraft::{Aircraft, FlightInput},
        aircraft_model::ModelKind,
        play_water::Interactions,
        world_weather::*,
        Camera,
    };
    use frontier_runtime::weather::Regime;
    use glam::{DVec3, Vec3};
    use std::time::Instant;
    assert!(crate::physics::enabled());
    let world = frontier_world::World::new(7);
    let mut camera = Camera::fixture();
    camera.position = DVec3::new(0., 500., 0.);
    let mut plane = Aircraft::enter_as(&world, &mut camera, ModelKind::Da62);
    let mut water = Interactions::default();
    let mut session = Session::new(
        &world,
        Config {
            regime: Regime::Rain,
            age_seconds: 60.,
            day: 7,
            hour: 15.,
            prevailing_wind: Vec3::new(-8.5, 0., 14.),
            center: None,
            day_length: 1200.,
            latitude_deg: 43.,
            checkpoint: None,
        },
        DVec3::ZERO,
        true,
    )?;
    let frame = session.frame();
    let mut clock = Clock::new(frame.current.time, frame.solar);
    let advance = |plane: &mut Aircraft,
                   camera: &mut Camera,
                   session: &mut Session,
                   clock: &mut Clock,
                   water: &mut Interactions|
     -> crate::Result<()> {
        let frame = session.replay_frame(clock, camera.position)?;
        clock.tick(1. / 30., 1., 1200., Some(frame.current.time));
        let f = frame.fraction(clock.seconds);
        let wind = |p| frame.interpolate_wind(p, f);
        water
            .motion
            .ocean
            .advance(camera.position, world.seed(), 1. / 30., |p| {
                let v = wind(p);
                glam::Vec2::new(v.x, v.z)
            });
        let density = frame.density_ratio(camera.position, f);
        assert!(plane.advance_coupled(
            camera,
            &world,
            FlightInput {
                roll: 0.04,
                ..Default::default()
            },
            1. / 30.,
            wind,
            density,
            Some(&mut water.motion)
        ));
        Ok(())
    };
    for _ in 0..31 {
        advance(
            &mut plane,
            &mut camera,
            &mut session,
            &mut clock,
            &mut water,
        )?;
    }
    let scene = crate::destruction::Scene::default();
    let encode = |plane: &Aircraft,
                  camera: Camera,
                  scene: &crate::destruction::Scene,
                  water: &mut Interactions|
     -> crate::Result<Vec<u8>> {
        let mut motion = Vec::new();
        water.write_motion(&world, &mut motion)?;
        pack(&plane.encode_flight(camera, &world, scene)?, &motion)
    };
    let t = Instant::now();
    let epoch = encode_weather(Some(&session), &clock)?;
    let bytes = pack_session(
        &encode(&plane, camera, &scene, &mut water)?,
        Climate {
            speed: 1.,
            day_night: true,
            state: &epoch,
        },
    )?;
    let encode_time = t.elapsed();
    let mut history = Vec::new();
    for _ in 0..180 {
        advance(
            &mut plane,
            &mut camera,
            &mut session,
            &mut clock,
            &mut water,
        )?;
        history.push(encode(&plane, camera, &scene, &mut water)?);
    }
    let final_weather = encode_weather(Some(&session), &clock)?;
    let t = Instant::now();
    let (data, climate) = unpack_session(&bytes)?;
    let (flight, mut motion) = unpack(data)?;
    let (mut plane, mut camera, scene) = Aircraft::decode_flight(flight, &world)?;
    let mut water = Interactions::default();
    water.read_motion(&world, &mut motion)?;
    assert!(motion.is_empty());
    let mut clock = restore_weather(Some(&mut session), climate.unwrap().state)?;
    let restore_time = t.elapsed();
    for (i, expected) in history.into_iter().enumerate() {
        advance(
            &mut plane,
            &mut camera,
            &mut session,
            &mut clock,
            &mut water,
        )?;
        assert!(
            expected == encode(&plane, camera, &scene, &mut water)?,
            "flight or ocean diverged at {i}"
        );
    }
    assert!(final_weather == encode_weather(Some(&session), &clock)?);
    eprintln!("DA62 rain and ocean 180 matching frames, {} bytes, encode {encode_time:?}, restore {restore_time:?}",bytes.len());
    Ok(())
}
