//! Local, explicit blueprint slots. Gameplay and control tapes never read
//! disk to initialize a build tool, nor interpolate filenames from assets.
use super::*;
use std::{
    fs, io,
    path::{Path, PathBuf},
};

const SLOTS: u8 = 16;
// FVBLUE01 header and 3 signed axes + 1 material byte per record.
const LIMIT: u64 = 12 + 25 * CELL_LIMIT;

fn plain(meta: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        // Also reject junctions and other reparse points.
        if meta.file_attributes() & 0x0400 != 0 {
            return false;
        }
    }
    !meta.file_type().is_symlink()
}

fn slot_path(output: &Path, slot: u8, create: bool) -> io::Result<PathBuf> {
    let library = output.join("blueprints");
    for dir in [output, library.as_path()] {
        if create {
            let mut builder = fs::DirBuilder::new();
            #[cfg(unix)]
            {
                use std::os::unix::fs::DirBuilderExt;
                builder.mode(0o700);
            }
            if let Err(error) = builder.create(dir) {
                if error.kind() != io::ErrorKind::AlreadyExists {
                    return Err(error);
                }
            }
        }
        let meta = dir.symlink_metadata()?;
        if !plain(&meta) || !meta.is_dir() {
            return Err(io::Error::other("Expected a local blueprint directory"));
        }
    }
    Ok(library.join(format!("slot-{slot:02}.fvblue")))
}

fn load(output: &Path, slot: u8) -> io::Result<Stamp> {
    let path = slot_path(output, slot, false)?;
    let meta = path.symlink_metadata()?;
    if !plain(&meta) || !meta.is_file() {
        return Err(io::Error::other("Expected a local blueprint file"));
    }
    let bytes = crate::save_file::read_bounded(&path, LIMIT)?;
    Stamp::decode(&bytes).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))
}

fn save(output: &Path, slot: u8, stamp: &Stamp) -> io::Result<()> {
    let bytes = stamp
        .encode()
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
    let path = slot_path(output, slot, true)?;
    crate::save_file::publish_new(&path, &bytes)
}

impl Tool {
    pub(in crate::mining::construction) fn library_action(&mut self, output: &Path, key: KeyCode) {
        let message = match key {
            KeyCode::End => {
                self.slot = self.slot % SLOTS + 1;
                self.notice = None;
                return;
            }
            KeyCode::Home => match load(output, self.slot) {
                Ok(stamp) => {
                    self.reset();
                    self.clipboard = Some(stamp);
                    self.mode = Mode::Stamp;
                    "Blueprint loaded"
                }
                Err(e) if e.kind() == io::ErrorKind::NotFound => "Empty slot",
                Err(e) if e.kind() == io::ErrorKind::InvalidData => "Invalid or oversized blueprint",
                Err(_) => "Cannot read local blueprint",
            },
            KeyCode::Insert if self.mode != Mode::Stamp => "Copy a build before saving",
            KeyCode::Insert => match save(output, self.slot, self.clipboard.as_ref().unwrap()) {
                Ok(()) => "Blueprint saved",
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => "Slot occupied · End for next",
                Err(_) => "Cannot save local blueprint",
            },
            _ => return,
        };
        self.notice = Some((Instant::now(), message.to_owned()));
    }

    pub(in crate::mining::construction) fn library_hint(&self) -> String {
        let save = if self.mode == Mode::Stamp {
            "   ·   Insert save"
        } else {
            ""
        };
        format!(
            "Slot {:02}/{SLOTS}   ·   End next   ·   Home load{save}",
            self.slot
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    mod smoke {
        include!("mining_build_smoke.rs");
    }

    struct Folder(PathBuf);

    impl Folder {
        fn private() -> Self {
            use std::sync::atomic::{AtomicU64, Ordering};
            static NEXT: AtomicU64 = AtomicU64::new(0);
            let mut builder = fs::DirBuilder::new();
            #[cfg(unix)]
            {
                use std::os::unix::fs::DirBuilderExt;
                builder.mode(0o700);
            }
            loop {
                let n = NEXT.fetch_add(1, Ordering::Relaxed);
                let dir = std::env::temp_dir().join(format!("frontier-stamps-{}-{n}", std::process::id()));
                match builder.create(&dir) {
                    Ok(()) => return Self(dir),
                    Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
                    Err(e) => panic!("{e}"),
                }
            }
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn sample() -> Tool {
        let asset = Blueprint::new(vec![
            (Cell::default(), Material::Stone),
            (
                Cell {
                    x: 1,
                    ..Cell::default()
                },
                Material::Wood,
            ),
        ])
        .unwrap();
        Tool {
            mode: Mode::Stamp,
            clipboard: Some(Stamp::new(asset)),
            ..Default::default()
        }
    }

    #[test]
    fn highlands_camera_build_library_publishes_once_and_recalls_saved_orientation() {
        let root = Folder::private();
        let output = root.0.join("output");
        let mut original = sample();
        original.adjust(KeyCode::Period, ElementState::Pressed, false);
        original.library_action(&output, KeyCode::Insert);
        assert_eq!(original.feedback(), Some("Blueprint saved"));
        let path = slot_path(&output, 1, false).unwrap();
        let stored = fs::read(&path).unwrap();
        let canonical = Blueprint::decode(&stored).unwrap();
        assert_eq!(
            canonical.voxels()[1],
            (
                Cell {
                    z: 1,
                    ..Cell::default()
                },
                Material::Wood
            )
        );
        original.adjust(KeyCode::Period, ElementState::Pressed, false);
        original.library_action(&output, KeyCode::Insert);
        assert!(original.feedback().unwrap().contains("occupied"));
        assert_eq!(fs::read(&path).unwrap(), stored);
        assert_eq!(fs::read_dir(path.parent().unwrap()).unwrap().count(), 1);

        let mut fresh = Tool::default();
        fresh.library_action(&output, KeyCode::Home);
        assert!(fresh.mode == Mode::Stamp);
        assert_eq!(fresh.clipboard.as_ref().unwrap().blueprint, canonical);
        assert_eq!(fresh.rotation(), 0);
        fresh.adjust(KeyCode::Comma, ElementState::Pressed, false);
        let floor = Cell::default();
        let mut world = World::empty(44);
        world.set(floor, Material::Stone);
        let blocked = offset(floor, IVec3::new(1, 1, 0));
        world.set(blocked, Material::Snow);
        let point = center(floor) + DVec3::Y * voxel_size() * 0.5;
        let mut camera = Camera::fixture();
        camera.set_explicit_pose(Some((point + DVec3::Y * 2.).to_array()), Some(point.to_array()));
        let mining = Mining::default();
        let confirm = |tool: &mut Tool, world: &World| {
            let scene = Scene {
                world,
                camera,
                unreserved_earth: false,
                mining: &mining,
                reach: Reach::default(),
                walker: None,
                wreckage: &[],
            };
            tool.step(&scene, true, |_| true)
        };
        assert!(confirm(&mut fresh, &world).is_none());
        assert_eq!(fresh.error, Some("Choose dry, empty cells"));
        assert_eq!(world.material(offset(floor, IVec3::Y)), Material::Air);
        world.set(blocked, Material::Air);
        let edit = confirm(&mut fresh, &world).unwrap();
        assert_eq!(edit.changes().len(), 2);
        assert_eq!(edit.changes()[1].cell, blocked);
        assert_eq!(edit.changes()[1].after, Material::Wood);
    }

    #[test]
    fn highlands_camera_build_library_empty_malformed_and_remote_assets_are_bounded() {
        let root = Folder::private();
        let output = root.0.join("output");
        let mut tool = sample();
        let original = tool.clipboard.as_ref().unwrap().blueprint.clone();
        tool.library_action(&output, KeyCode::Home);
        assert_eq!(tool.feedback(), Some("Empty slot"));
        assert!(!output.exists());
        tool.library_action(&output, KeyCode::End);
        assert_eq!(tool.slot, 2);
        let path = slot_path(&output, 2, true).unwrap();
        let remote = Cell {
            x: 1 << 48,
            ..Cell::default()
        };
        let far =
            Blueprint::new(vec![(Cell::default(), Material::Ice), (remote, Material::Stone)]).unwrap();
        for bytes in [
            original.encode()[..20].to_vec(),
            vec![0; LIMIT as usize + 1],
            far.encode(),
        ] {
            fs::write(&path, bytes).unwrap();
            tool.library_action(&output, KeyCode::Home);
            assert!(tool.feedback().unwrap().contains("Invalid"));
            assert_eq!(tool.clipboard.as_ref().unwrap().blueprint, original);
        }
        let translated = Blueprint::new(vec![
            (remote, Material::Stone),
            (offset(remote, IVec3::X), Material::Wood),
        ])
        .unwrap();
        fs::write(&path, translated.encode()).unwrap();
        assert_eq!(load(&output, 2).unwrap().blueprint, original);
        for _ in 1..SLOTS {
            tool.library_action(&output, KeyCode::End);
        }
        assert_eq!(tool.slot, 1);
    }

    #[cfg(unix)]
    #[test]
    fn highlands_camera_build_library_refuses_links_in_place_of_directory_or_file() {
        use std::os::unix::fs::symlink;
        let root = Folder::private();
        let output = root.0.join("output");
        let outside = root.0.join("other");
        fs::create_dir(&output).unwrap();
        fs::create_dir(&outside).unwrap();
        let fake = output.join("blueprints");
        symlink(&outside, &fake).unwrap();
        let mut tool = sample();
        tool.library_action(&output, KeyCode::Insert);
        assert!(fs::read_dir(&outside).unwrap().next().is_none());
        fs::remove_file(&fake).unwrap();
        let path = slot_path(&output, 1, true).unwrap();
        let external = outside.join("other.fvblue");
        let bytes = tool.clipboard.as_ref().unwrap().encode().unwrap();
        fs::write(&external, &bytes).unwrap();
        symlink(&external, &path).unwrap();
        assert!(load(&output, 1).is_err());
        tool.library_action(&output, KeyCode::Insert);
        assert_eq!(fs::read(external).unwrap(), bytes);
        assert!(path.is_symlink());
        assert_eq!(fs::read_dir(&fake).unwrap().count(), 1);
    }
}
