//! Publish a complete checkpoint by renaming a synced sibling. Only the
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
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(format!(".{}.tmp", std::process::id()));
    let mut file = File::create_new(&tmp)?;
    let result = (|| {
        write(&mut file)?;
        file.sync_all()?;
        drop(file);
        std::fs::rename(&tmp, path)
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

use crate::spillway::checkpoint::{check, fingerprint, word};

const LIMIT: usize = crate::aircraft::Aircraft::FLIGHT_LIMIT + 2 * 1024 * 1024;
fn pack(plane: &[u8], motion: &[u8]) -> crate::Result<Vec<u8>> {
    let mut out = b"FVFLYW01".to_vec();
    out.extend((plane.len() as u64).to_le_bytes());
    out.extend(plane);
    out.extend(motion);
    out.extend(fingerprint(&out).to_le_bytes());
    check(out.len() <= LIMIT)?;
    Ok(out)
}

fn unpack(bytes: &[u8]) -> crate::Result<(&[u8], &[u8])> {
    check((24..=LIMIT).contains(&bytes.len()))?;
    let (data, mut checksum) = bytes.split_at(bytes.len() - 8);
    check(fingerprint(data) == word(&mut checksum)?)?;
    let mut src = data
        .strip_prefix(b"FVFLYW01")
        .ok_or("Unknown flight save")?;
    let length = usize::try_from(word(&mut src)?)?;
    check(length <= src.len())?;
    Ok(src.split_at(length))
}

impl crate::Viewer {
    pub(super) fn flight_checkpoint(&mut self, restore: bool) -> crate::Result<()> {
        let current = self.aircraft.as_ref().ok_or("Board an aircraft first")?;
        let seed = self.world.seed();
        let path =
            Path::new("output/play64").join(format!("flight-{seed}-{:?}.bin", current.kind()));
        if restore {
            if self
                .destruction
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
            let (plane, mut motion) = unpack(&bytes)?;
            let (next, camera, scene) =
                crate::aircraft::Aircraft::decode_flight(plane, &self.world)?;
            if next.kind() != current.kind() {
                return Err("Aircraft model differs from this flight checkpoint".into());
            }
            match self.play_water.as_mut() {
                Some(water) => {
                    let mut staged = crate::play_water::Interactions::default();
                    let len = motion.len();
                    staged.read_motion(&self.world, &mut motion)?;
                    check(len > 0 && motion.is_empty())?;
                    water.replace_motion(staged);
                }
                None => check(motion.is_empty())?,
            }
            self.destruction = scene;
            self.aircraft = Some(next);
            self.camera = camera;
            self.keys.clear();
            self.pointer = None;
            self.close_cockpit_cursor();
        } else {
            let bytes = current.encode_flight(self.camera, &self.world, &self.destruction)?;
            std::fs::create_dir_all(path.parent().unwrap())?;
            let mut motion = Vec::new();
            if let Some(water) = self.play_water.as_mut() {
                water.write_motion(&self.world, &mut motion)?;
            }
            publish(&path, &pack(&bytes, &motion)?)?;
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
