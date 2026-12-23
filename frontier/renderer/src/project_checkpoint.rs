//! Headless snapshots are written on whole project ticks. The native play
//! record retains its existing version, cell grid, falling poses and clocks.
//! The small envelope binds its checksum to the matching project cursor.
use super::{Mining, Result, Session, World};
use crate::{
    mining::session,
    play_water::Interactions,
    save_file,
    spillway::checkpoint::{fingerprint, word},
};
use std::{io::Write, path::Path};

const MAGIC: &[u8; 8] = b"FVHOST01";
const MAX_CONTROL: u64 = 2 << 20;
const MAX_WORLD: u64 = 2 << 30;

pub(super) fn save(path: &Path, project: &Session, world: &World, mining: &Mining) -> Result<()> {
    let (header, scene) = encode(project, world, mining)?;
    save_file::publish_with(path, |file| {
        file.write_all(&header)?;
        file.write_all(&scene)
    })?;
    Ok(())
}

pub(super) fn encode(
    project: &Session,
    world: &World,
    mining: &Mining,
) -> Result<(Vec<u8>, Vec<u8>)> {
    if mining.pending() {
        return Err("finish project support and fracture work before saving".into());
    }
    let control = project.checkpoint_for_world(world)?;
    if control.len() as u64 > MAX_CONTROL {
        return Err("oversized project checkpoint".into());
    }
    let scene = session::encode(world, mining, &mut Interactions::default())?;
    if scene.len() as u64 > MAX_WORLD {
        return Err("oversized native world checkpoint".into());
    }
    let mut header = MAGIC.to_vec();
    header.extend((control.len() as u64).to_le_bytes());
    header.extend(fingerprint(&scene).to_le_bytes());
    header.extend(control);
    header.extend(fingerprint(&header).to_le_bytes());
    Ok((header, scene))
}

pub(super) fn restore(
    path: &Path,
    project: &mut Session,
    world: &mut World,
    mining: &mut Mining,
) -> Result<()> {
    let bytes = save_file::read_bounded(path, MAX_WORLD + MAX_CONTROL + 32)?;
    decode(&bytes, project, world, mining)
}

pub(super) fn decode(
    bytes: &[u8],
    project: &mut Session,
    world: &mut World,
    mining: &mut Mining,
) -> Result<()> {
    let mut input = bytes
        .strip_prefix(MAGIC)
        .ok_or("unsupported project checkpoint")?;
    let size = word(&mut input)?;
    let expected = word(&mut input)?;
    if size > MAX_CONTROL {
        return Err("oversized project state".into());
    }
    let (control, mut rest) = input
        .split_at_checked(size as usize)
        .ok_or("truncated project state")?;
    if word(&mut rest)? != fingerprint(&bytes[..24 + size as usize])
        || rest.len() as u64 > MAX_WORLD
        || fingerprint(rest) != expected
    {
        return Err("damaged project checkpoint".into());
    }
    // Both layers are checked before changing the live project. A world
    // clone retains the seed and terrain settings of the fresh mount.
    let (staged, bodies, _) = session::load(world.clone(), true, Vec::new(), Some(rest))?;
    project.restore(control, &staged)?;
    *world = staged;
    *mining = bodies;
    Ok(())
}

#[cfg(test)]
#[test]
fn mid_breach_and_airborne_native_body_resume_at_the_same_tick() -> Result<()> {
    use super::{Camera, Host, Project};
    use frontier_world::{
        tree_felling::DetachedVoxelBody, vegetation::PlantVoxel, Cell, FbmParams, FbmRecipe,
        FbmTerrain, Material,
    };
    let assert_world =
        |expected: &World, actual: &World| {
            let changed = expected.changed_override_cells(actual);
            if let Some(cell) = changed.first() {
                let describe = |w: &World| {
                    (
                        w.terrain_edits()
                            .find(|(c, _)| c == cell)
                            .map(|(_, value)| value),
                        w.fluid_edits()
                            .find(|(c, _)| c == cell)
                            .map(|(_, value)| value),
                        w.material(*cell),
                    )
                };
                panic!(
                "{} changed overrides at {:?} (terrain, fluid, visible) expected {:?}, got {:?}",
                changed.len(), cell, describe(expected), describe(actual),
            );
            }
        };
    let manifest = include_str!("../../examples/dam.json").replace("\"tick\":120", "\"tick\":2");
    let fresh = |source: &str| -> Result<(World, Session, Mining)> {
        let p = Project::read(source.as_bytes())?;
        let terrain = FbmTerrain::new(
            p.seed,
            FbmParams {
                recipe: FbmRecipe::Eroded,
                ..Default::default()
            },
        )?;
        let mut world =
            World::from_fbm_terrain(terrain.with_native_detail().with_physical_waterfalls())
                .with_vegetation()
                .with_module_flora(true);
        let project = p.mount(&mut world)?;
        Ok((world, project, Mining::new(true)))
    };
    let run = |world: &mut World, project: &mut Session, mining: &mut Mining| -> Result<()> {
        let mut camera = Camera::fixture();
        camera.set_explicit_pose(Some(project.eye), Some(project.target));
        for _ in 0..20 {
            Host::step(project, world, mining)?;
            mining.advance(world, camera, false, 1. / 60.);
            if mining.pending() {
                mining.finish_pending(world)?;
            }
        }
        Ok(())
    };
    let (mut world, mut project, mut mining) = fresh(&manifest)?;
    let pivot = Cell {
        y: project.origin.y + 400,
        ..project.origin
    };
    mining.ingest_detached(
        vec![DetachedVoxelBody {
            pivot,
            module: None,
            voxels: vec![PlantVoxel {
                cell: pivot,
                material: Material::Wood,
                color: Material::Wood.color(),
            }],
        }],
        glam::Vec3::ZERO,
        world.seed(),
    );
    run(&mut world, &mut project, &mut mining)?;
    let path = std::env::temp_dir().join(format!("frontier-headless-{}.bin", std::process::id()));
    // A final impact cuts a dry wall after the fluid solver has run.
    let wall = Cell {
        x: project.origin.x - 12,
        y: project.origin.y + 27,
        z: project.origin.z - 5,
    };
    assert_eq!(world.material(wall), Material::Stone);
    world.set(wall, Material::Air);
    let before = project.checkpoint();
    save(&path, &project, &world, &mining)?;
    assert_eq!(before, project.checkpoint());

    // A rejected replacement must leave the previous checkpoint readable.
    let mut invalid = world.clone();
    let outlet = Cell {
        x: project.origin.x + 10,
        y: project.origin.y + 17,
        z: project.origin.z,
    };
    assert!(project.reserved_water_endpoint(outlet));
    invalid.set(outlet, Material::Stone);
    assert!(save(&path, &project, &invalid, &mining).is_err());
    let (mut staged, mut restored, mut bodies) = fresh(&manifest)?;
    restore(&path, &mut restored, &mut staged, &mut bodies)?;
    assert_world(&world, &staged);
    assert_eq!(restored.describe()["remaining_actions"], 0);
    run(&mut staged, &mut restored, &mut bodies)?;
    run(&mut world, &mut project, &mut mining)?;
    assert!(project.checkpoint() == restored.checkpoint());
    assert_eq!(
        session::trace_state(&mining)?,
        session::trace_state(&bodies)?
    );
    assert_world(&world, &staged);
    let (mut other, mut mismatch, mut empty) = fresh(&format!("{manifest}\n"))?;
    let before = other.revision();
    assert!(restore(&path, &mut mismatch, &mut other, &mut empty).is_err());
    assert!(empty.detached.is_empty());
    assert_eq!(other.revision(), before);
    std::fs::remove_file(path)?;
    Ok(())
}
