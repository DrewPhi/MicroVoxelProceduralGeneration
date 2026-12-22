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
    mining.ledger.check(&mining);
    eprintln!(
        "strike ledger {:?} joules_per_target_bond={:.6}",
        mining.ledger,
        mining.ledger.target_bonds_j / mining.ledger.target_faces as f64
    );
    replay_with_rubble(&mining, &world, foot, depth);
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
    if crate::physics::enabled() {
        let goal = depth as f64 * edge - 0.226;
        let through_rubble = push_through(&mut mining, &mut world, foot, goal);
        assert!(
            through_rubble >= goal,
            "debris stopped the walking hull at {through_rubble:.4} m of {goal:.4} m"
        );
    }
    (camera.position.z - foot.z, frames)
}

// Compare fresh walks from the entrance on the same frozen excavation.
// Rasterize the centre of each actual chip voxel through its final pose.
// This is a static occupancy probe, not chip contact with a moving player.
fn replay_with_rubble(mining: &Mining, world: &World, foot: DVec3, depth: i32) {
    let mut occupied = HashSet::new();
    for chip in &mining.fractures {
        let pose = chip.body.pose;
        for voxel in &chip.voxels {
            let local = voxel.cell.as_vec3() * chip.edge - chip.local_center;
            let p = pose.center + (pose.orientation * local).as_dvec3();
            occupied.insert(Cell::from_meters(p.to_array()));
        }
    }
    assert!(!occupied.is_empty());
    let goal = depth as f64 * voxel_size() - 0.226;
    let walk = |rubble: bool| {
        let mut controller = WalkingCamera::default();
        let mut eye = (foot + DVec3::Y * EYE_HEIGHT - DVec3::Z * 1.28).to_array();
        let mut jump = false;
        let mut contacts = 0usize;
        let mut furthest = eye[2];
        let mut stall = 0;
        for _ in 0..((goal + 4.) * 60.) as usize {
            let previous = eye[2];
            eye =
                controller.advance_presented_sampled(eye, [0., 1.5], jump, 1. / 60., false, |c| {
                    if rubble && occupied.contains(&c) {
                        contacts += 1;
                        Material::Stone
                    } else {
                        mining
                            .settled_material(c)
                            .unwrap_or_else(|| world.blocking_material(c))
                    }
                });
            jump = !jump && (eye[2] - previous).abs() < 1e-7;
            if eye[2] > furthest + 1e-7 {
                stall = 0;
                furthest = eye[2];
            } else {
                stall += 1;
            }
            if stall >= 180 || furthest - foot.z >= goal {
                break;
            }
        }
        (furthest - foot.z, contacts)
    };
    let (control, _) = walk(false);
    let (blocked, contacts) = walk(true);
    eprintln!("rubble walk target_m={goal:.4} control_m={control:.4} rubble_m={blocked:.4} occupied={} contact_queries={contacts} complete={}",occupied.len(),blocked>=goal);
    assert!(blocked.is_finite() && control.is_finite());
}

// Repeat the final approach under ordinary gravity. Existing chips must be
// advanced after each walk so blocked steps really wait on chip motion.
fn push_through(mining: &mut Mining, world: &mut World, foot: DVec3, goal: f64) -> f64 {
    let mut walk = WalkingCamera::default();
    let mut camera = Camera {
        position: foot + DVec3::Y * EYE_HEIGHT - DVec3::Z * 1.28,
        ..Camera::fixture()
    };
    let mut jump = false;
    let mut stall = 0;
    let mut best = -1.28;
    let mut ticks = 0;
    let mut crouching = false;
    let mut assisted = false;
    let mut gathered = 0;
    let mut dropped = 0;
    let before = mining
        .fractures
        .iter()
        .map(|f| f.voxels.len())
        .sum::<usize>();
    for _ in 0..((goal + 4.) * 240.) as usize {
        let old = camera.position;
        let input = [0., 1.5];
        if assisted {
            // After the unassisted trial stalls, look down at the feet
            // and then behind to put the same fragments back on the floor.
            // The same hand reach, visibility, cooldown and volume limits
            // as live input apply, including while the path is blocked.
            let count = mining.bag.pieces.len();
            let drop = count > 0;
            let gather = !drop && stall >= 18;
            let mut aim = camera;
            aim.yaw = if drop { std::f32::consts::PI } else { 0. };
            aim.pitch = if drop {
                -0.65
            } else {
                [-1.43, -1.55, -1.31, -1.49][(ticks / 12) % 4]
            };
            mining.salvage(world, aim, gather, drop, 1. / 60.);
            gathered += usize::from(mining.bag.pieces.len() > count);
            dropped += usize::from(mining.bag.pieces.len() < count);
        }
        walk.water_input(None, crouching, [0.; 2]);
        let body = walk.physical_eye().map_or(old, DVec3::from_array);
        mining.prepare_foot_contact(body, input, 1. / 60., walk.crouch_offset());
        camera.position = DVec3::from_array(walk.advance_presented_sampled(
            old.to_array(),
            input,
            jump,
            1. / 60.,
            false,
            |c| {
                mining
                    .walking_material(c)
                    .unwrap_or_else(|| world.blocking_material(c))
            },
        ));
        jump = !jump && (old.z - camera.position.z).abs() < 1e-7 && (!assisted || stall < 18);
        mining.advance(world, camera, false, 1. / 60.);
        ticks += 1;
        let progress = camera.position.z - foot.z;
        if progress > best + 1e-7 {
            best = progress;
            stall = 0;
        } else {
            stall += 1;
        }
        if !crouching && stall >= 240 {
            eprintln!("pushing rubble walk target_m={goal:.4} walked_m={best:.4} ticks={ticks} impulses={} supplied_j={:.4} complete=false",mining.foot.impulses,mining.foot.supplied_j);
            crouching = true;
            stall = 0;
        } else if !assisted && stall >= 240 {
            eprintln!("crouching rubble walk target_m={goal:.4} walked_m={best:.4} ticks={ticks} impulses={} supplied_j={:.4} complete=false",mining.foot.impulses,mining.foot.supplied_j);
            assisted = true;
            stall = 0;
        }
        if stall >= 480 || best >= goal {
            break;
        }
    }
    assert!(mining.bag.valid());
    assert_eq!(gathered, dropped + mining.bag.pieces.len());
    assert_eq!(
        before,
        mining
            .fractures
            .iter()
            .chain(&mining.bag.pieces)
            .map(|f| f.voxels.len())
            .sum::<usize>()
    );
    if best < goal {
        let toes = DVec3::from_array(walk.physical_eye().unwrap()) - DVec3::Y * EYE_HEIGHT;
        let mut chips = 0;
        let mut fixed = 0;
        for x in -4..=4 {
            for y in 0..=28 {
                let c = Cell::from_meters(
                    (toes
                        + DVec3::new(
                            x as f64 * 0.055,
                            (y as f64 * voxel_size() + 0.001).min(1.74999 - walk.crouch_offset()),
                            0.25,
                        ))
                    .to_array(),
                );
                if mining.foot.cells.contains_key(&c) {
                    chips += 1;
                }
                if world.blocking_material(c).is_blocking() || mining.settled_material(c).is_some()
                {
                    fixed += 1;
                }
            }
        }
        eprintln!(
            "blocking samples foot_rel={:?} chip={chips} fixed={fixed}",
            toes - foot
        );
    }
    let trial = if assisted {
        "salvage assisted"
    } else if crouching {
        "crouching"
    } else {
        "pushing"
    };
    eprintln!("{trial} rubble walk target_m={goal:.4} walked_m={best:.4} ticks={ticks} gathered={gathered} dropped={dropped} impulses={} supplied_j={:.4} complete={}",mining.foot.impulses,mining.foot.supplied_j,best>=goal);
    assert!(mining.foot.supplied_j <= 240. * ticks as f64 / 60. + 0.001);
    best
}

#[test]
fn walking_moves_sleeping_chips_without_removing_them() {
    if !crate::physics::enabled() {
        return;
    }
    let mut w = World::new(17);
    let anchor = Cell {
        x: 0,
        y: 1200,
        z: 0,
    };
    let foot = center(anchor) - DVec3::splat(voxel_size() * 0.5);
    for x in -8..=8 {
        for z in -30..=40 {
            w.set(offset(anchor, IVec3::new(x, -1, z)), Material::Stone);
        }
    }
    let mut m = Mining::new(true);
    let mut chip = Loose::new(
        vec![Voxel {
            cell: IVec3::ZERO,
            color: Rgb::GRAY,
            pinned: false,
        }],
        center(anchor),
        Quat::IDENTITY,
        Vec3::ZERO,
        Vec3::ZERO,
        voxel_size() as f32,
    );
    chip.support_cell = Some(offset(anchor, IVec3::NEG_Y));
    chip.quiet = 0.5;
    m.fractures.push(chip);
    m.advance(&mut w, Camera::fixture(), false, 1. / 60.);
    assert!(m.debris.active.is_empty());
    let pos = m.fractures[0].body.pose.center;
    let eye = foot + DVec3::Y * EYE_HEIGHT - DVec3::Z * 0.23;
    m.prepare_foot_contact(eye, [0., 0.], 1. / 60., 0.);
    assert!(m.walking_material(anchor).is_some());
    assert_eq!(m.foot.impulses, 0);
    let distance = push_through(&mut m, &mut w, foot, 0.9);
    assert!(distance >= 0.9 && m.foot.impulses > 0);
    assert!(m.fractures[0].body.pose.center.distance(pos) > 0.005);
    assert_eq!(m.fractures[0].voxels[0].color, Rgb::GRAY);
}

#[path = "mining_active_tunnel.rs"]
mod active;
