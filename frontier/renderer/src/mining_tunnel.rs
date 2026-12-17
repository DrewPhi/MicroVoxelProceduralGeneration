//! End-to-end checks use the input path, actual tip collisions and player hull.
use super::*;
use crate::walking::{WalkingCamera, EYE_HEIGHT};
use frontier_world::{FbmParams, FbmRecipe, FbmTerrain};

#[test]
fn repeat_releases_only_charged_swings_and_cancels_on_focus_loss() {
    let mut world = World::new(7);
    let camera = Camera {
        position: DVec3::new(0., 720., 0.),
        ..Camera::fixture()
    };
    let mut mining = Mining::new(true);
    mining.repeat(true);
    for _ in 0..25 {
        mining.advance(&mut world, camera, true, 1. / 60.);
    }
    assert!(mining.stroke.is_none());
    mining.repeat(false);
    for _ in 0..30 {
        mining.advance(&mut world, camera, true, 1. / 60.);
    }
    assert!(mining.stroke.is_none());
    mining.repeat(true);
    let mut starts = 0;
    for _ in 0..180 {
        let before = mining.stroke.is_some();
        mining.advance(&mut world, camera, true, 1. / 60.);
        starts += usize::from(!before && mining.stroke.is_some());
    }
    assert_eq!(starts, 3);
    mining.advance(&mut world, camera, false, 1. / 60.);
    assert!(mining.stroke.is_none() && mining.repeat_charge.is_none());
    assert_eq!(mining.impacts, 0);
    assert!(mining.fractures.is_empty());
}

#[test]
#[ignore = "drill one metre into natural stone using an uninterrupted, unreplaced pick"]
fn walk_a_metre_into_stone() {
    // Leave space for the front of the walking hull beyond the metre mark.
    let (walked, frames) = drive_tunnel(21, 900 * 60);
    assert!(walked >= 1., "the player must stand a full metre inside");
    assert!(frames < 5 * 60 * 60);
}

#[test]
#[ignore = "one simulated hour of continuous excavation with a single pick"]
fn one_hour_of_tunnelling() {
    let (walked, _) = drive_tunnel(640, 3600 * 60);
    assert!(walked >= 10., "less than ten walkable metres");
}

fn drive_tunnel(limit: i32, budget: usize) -> (f64, usize) {
    let terrain = FbmTerrain::new(
        19,
        FbmParams {
            recipe: FbmRecipe::Eroded,
            ..Default::default()
        },
    )
    .unwrap()
    .with_native_detail();
    let mut world = World::from_fbm_terrain(terrain);
    let root = Cell {
        x: 30000,
        y: world.column(30000, -4000).ground_height_cells() - 96,
        z: -4000,
    };
    let edge = voxel_size();
    let foot = center(root) - DVec3::splat(edge * 0.5);
    // Provide a starting room. Every cell beyond the plane is untouched.
    world.set_batch((-12..12).flat_map(|x| {
        (-36..0).flat_map(move |z| {
            (0..37).map(move |y| (offset(root, IVec3::new(x, y, z)), Material::Air))
        })
    }));
    let mut camera = Camera {
        position: foot + DVec3::Y * EYE_HEIGHT - DVec3::Z * 1.28,
        ..Camera::fixture()
    };
    let mut walk = WalkingCamera::default();
    let mut mining = Mining::new(true);
    let count = |m: &Mining| {
        m.pick
            .as_ref()
            .unwrap()
            .lattice
            .voxels
            .iter()
            .flatten()
            .count()
    };
    let initial = count(&mining);
    // Clear shoulder and overhead room for the next swing. A player hull
    // alone fits a narrower opening than a player swinging a full-length pick.
    let half_width = 6;
    let height = 33;
    let mut attempts = vec![0u32; (2 * half_width * height) as usize];
    let mut misses = 0;
    let mut swings = 0;
    let mut frames = 0;
    let mut dry = 0;
    let mut depth = 0;
    let start = Instant::now();
    mining.repeat(true);
    // Aim at obstructions in the player's path. Vary aim after a miss.
    while frames < budget {
        let mut best = None;
        let mut front = limit;
        for x in -half_width..half_width {
            for y in 0..height {
                let j = ((x + half_width) * height + y) as usize;
                if let Some(z) = (depth..limit).find(|&z| {
                    world
                        .blocking_material(offset(root, IVec3::new(x, y, z)))
                        .is_blocking()
                }) {
                    // Floor-to-head clearance determines progress. Mine
                    // shoulder room nearby without demanding square corners
                    // beyond the walking hull.
                    if (-4..4).contains(&x) && y < 28 {
                        front = front.min(z);
                    }
                    let priority = (
                        z as u32 + attempts[j],
                        attempts[j],
                        (y - 14i32).abs(),
                        x.abs(),
                    );
                    if best.is_none_or(|(old, _, _)| priority < old) {
                        best = Some((priority, j, IVec3::new(x, y, z)));
                    }
                }
            }
        }
        if (front / 16 != depth / 16) || swings % 100 == 0 {
            eprintln!("tunnel {swings} swings, {} cells, depth {front}, {dry} dry, tool {}/{initial}, {} chips, {} awake, wall {:.1}s",
                mining.mined,count(&mining),mining.fractures.len(),mining.debris.active.len(),start.elapsed().as_secs_f64());
        }
        if front > depth {
            attempts.fill(0);
        }
        depth = front;
        if depth == limit {
            break;
        }
        let Some((_, j, aim)) = best else { break };
        attempts[j] += 1;
        let mut target = center(offset(root, aim));
        if misses > 0 {
            // Shift aim within the face after a glancing blow.
            target.x += edge * 0.32 * ((swings % 3) as f64 - 1.);
            target.y += edge * 0.32 * (((swings / 3) % 3) as f64 - 1.);
        }
        if swings % 100 == 0 {
            eprintln!(
                "eye {:?} target {:?}, {} bodies",
                camera.position - foot,
                aim,
                mining.detached.len()
            );
        }
        // Walk on every tick including blocked steps. The vertical sweep
        // must run to completion when crossing an uneven floor.
        let distance = if misses == 0 {
            1.28
        } else {
            [1., 0.85, 1.42][misses % 3]
        };
        let goal = foot.z + depth as f64 * edge - distance;
        let previous = mining.mined;
        let mut started = false;
        let mut blocked = false;
        for _ in 0..100 {
            let step = goal - camera.position.z;
            let old = camera.position;
            let velocity = if started {
                0.
            } else {
                (step * 60.).clamp(-1.8, 1.8)
            };
            let eye = walk.advance_presented_sampled(
                old.to_array(),
                [0., velocity],
                blocked,
                1. / 60.,
                false,
                |c| {
                    mining
                        .settled_material(c)
                        .unwrap_or_else(|| world.blocking_material(c))
                },
            );
            blocked = !blocked && velocity.abs() > 0.5 && (old.z - eye[2]).abs() < 1e-7;
            camera.set_explicit_pose(Some(eye), Some(target.to_array()));
            mining.advance(&mut world, camera, true, 1. / 60.);
            frames += 1;
            started |= mining.stroke.is_some();
            if started && mining.stroke.is_none() {
                break;
            }
        }
        assert!(started && mining.stroke.is_none());
        swings += 1;
        dry += usize::from(previous == mining.mined);
        misses = if previous == mining.mined {
            misses + 1
        } else {
            0
        };
    }
    mining.repeat(false);
    mining.finish_pending(&mut world).unwrap();
    // Walk first. Jump only at a blocked step, so the hull can use all
    // 28 cells of overhead clearance when approaching the last intact face.
    let mut blocked = false;
    for _ in 0..180 {
        let previous = camera.position.z;
        camera.position = DVec3::from_array(walk.advance_presented_sampled(
            camera.position.to_array(),
            [0., 1.5],
            blocked,
            1. / 60.,
            false,
            |c| {
                mining
                    .settled_material(c)
                    .unwrap_or_else(|| world.blocking_material(c))
            },
        ));
        blocked = !blocked && (camera.position.z - previous).abs() < 1e-7;
    }
    eprintln!(
        "{} simulated seconds, {}m past entrance",
        frames as f64 / 60.,
        camera.position.z - foot.z
    );
    assert_eq!(count(&mining), initial);
    assert!(
        camera.position.z >= foot.z + depth as f64 * edge - 0.226,
        "the walking controller could not traverse the full tunnel"
    );
    eprintln!(
        "Final {swings} swings, {dry} dry, {} excavated, {depth} clear cells, {} pieces",
        mining.mined,
        mining.fractures.len()
    );
    (camera.position.z - foot.z, frames)
}
