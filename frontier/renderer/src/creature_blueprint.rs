//! Optional data-only model passed by the host. Each custom actor keeps a
//! copy of the bounded source in its checkpoint. Restoring never opens a
//! filename stored inside a world and never consults the current mod file.
use super::*;
pub(super) use frontier_creatures::blueprint::Controller;
use frontier_creatures::{
    blueprint::{Blueprint, BEETLE, MAX_BYTES},
    checkpoint::{take, Motion},
};
use std::io::Read;

pub(super) const CUSTOM: u8 = 255;

type Model = OnceLock<Result<Option<String>, String>>;

pub(super) fn configured(controller: Controller) -> Result<Option<&'static str>, String> {
    static WALK: Model = OnceLock::new();
    static FLY: Model = OnceLock::new();
    static SWIM: Model = OnceLock::new();
    let (cache, key) = match controller {
        Controller::Walk => (&WALK, "FRONTIER_CREATURE_FILE"),
        Controller::Fly => (&FLY, "FRONTIER_FLYER_FILE"),
        Controller::Swim => (&SWIM, "FRONTIER_SWIMMER_FILE"),
    };
    cache
        .get_or_init(|| {
            if std::env::var("FRONTIER_DESKTOP").as_deref() == Ok("1") {
                if let Ok(text) = std::env::var("FRONTIER_DESKTOP_CREATURE") {
                    return Ok(Some(text));
                }
            }
            let Some(path) = std::env::var_os(key) else {
                use frontier_creatures::blueprint::{KINGFISHER, TROUT};
                let active = |key| std::env::var(key).as_deref() == Ok("1");
                return Ok(match controller {
                    Controller::Walk => Some(BEETLE.to_owned()),
                    Controller::Fly if active("FRONTIER_KINGFISHER") => Some(KINGFISHER.to_owned()),
                    Controller::Swim if active("FRONTIER_TROUT") => Some(TROUT.to_owned()),
                    _ => None,
                });
            };
            let mut buf = String::new();
            let path = std::path::Path::new(&path);
            if !path.is_file() {
                return Err(format!("No creature file at {}", path.display()));
            }
            let file = std::fs::File::open(path).map_err(|e| e.to_string())?;
            file.take(MAX_BYTES as u64 + 1)
                .read_to_string(&mut buf)
                .map_err(|e| e.to_string())?;
            Ok(Some(buf))
        })
        .as_ref()
        .map(|s| s.as_deref())
        .map_err(Clone::clone)
}
pub(crate) fn validate_creatures(seed: u64) -> crate::Result<()> {
    if let Some(custom) = species::configured()? {
        custom.model.build(individual_seed(seed, 1), voxel_size())?;
        eprintln!(
            "Wildlife expedition with {} · group of {}",
            custom.model.name(),
            custom.spec.group
        );
        return Ok(());
    }
    for (controller, enabled) in [
        (Controller::Walk, walkers().contains(&Species::Custom)),
        (Controller::Fly, conure_enabled()),
        (Controller::Swim, koi_enabled()),
    ] {
        if !enabled {
            continue;
        }
        if let Some(text) = configured(controller)? {
            // Validate the actual individuals. A variable silhouette can
            // change the geometry budget or planform for a particular seed.
            let mut keys: Vec<u32> = match controller {
                Controller::Walk => walkers()
                    .iter()
                    .enumerate()
                    .filter(|(_, species)| **species == Species::Custom)
                    .map(|(index, _)| individual_seed(seed, index as u64 + 1))
                    .collect(),
                Controller::Fly => vec![seed as u32 ^ 0x1de8_97ad],
                Controller::Swim => vec![individual_seed(seed, 0x6b6f69)],
            };
            let mut checked = None;
            for key in keys.drain(..) {
                checked = Some(model(controller, text, key).map_err(|e| {
                    format!("Creature {controller:?} in seed {seed}, individual {key}: {e}")
                })?);
            }
            let rig = checked.ok_or("empty model selection")?;
            eprintln!(
                "Loaded {}. F2 selects a creature, arrow keys steer, F1 releases it.",
                rig.trunk.name
            );
        }
    }
    Ok(())
}

pub(super) fn model(controller: Controller, text: &str, seed: u32) -> Result<Rig, String> {
    let b = Blueprint::parse(text)?;
    if b.controller() != controller {
        return Err(format!(
            "Expected a {controller:?} model, got {:?}",
            b.controller()
        ));
    }
    b.build(seed, voxel_size())
}

pub(super) fn build(species: Species, seed: u32) -> Result<(Rig, Option<String>), String> {
    if species == Species::Custom {
        let text = configured(Controller::Walk)?.ok_or("missing walker")?;
        return Ok((model(Controller::Walk, text, seed)?, Some(text.to_owned())));
    }
    let (_, _, builder) = WALKERS
        .iter()
        .find(|(s, _, _)| *s == species)
        .ok_or("unknown walker")?;
    Ok((builder(seed), None))
}
pub(super) fn read(
    controller: Controller,
    src: &mut &[u8],
    seed: u32,
) -> crate::Result<(Rig, Option<String>)> {
    let n = take::<usize>(src)?;
    if n > MAX_BYTES {
        return Err("oversize creature definition".into());
    }
    let (bytes, rest) = src.split_at_checked(n).ok_or("short creature definition")?;
    let text = std::str::from_utf8(bytes)?;
    let rig = model(controller, text, seed)?;
    *src = rest;
    Ok((rig, Some(text.to_owned())))
}
pub(super) fn write(text: &str, out: &mut Vec<u8>) {
    text.len().write_motion(out);
    out.extend_from_slice(text.as_bytes());
}
