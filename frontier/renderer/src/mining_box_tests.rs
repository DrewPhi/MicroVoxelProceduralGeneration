use super::*;
use frontier_world::{tree_felling::DetachedVoxelBody, vegetation::PlantVoxel};

const POST: Cell = Cell { x: -4, y: 23, z: -3 };

fn edit_preview(tool: &Tool) -> &EditPreview {
    let Draft::Edit(edit) = tool.prepared.as_ref().unwrap().draft.as_ref().unwrap() else {
        panic!("expected a world edit")
    };
    edit
}

fn aim(eye: DVec3, target: DVec3) -> Camera {
    let mut camera = Camera::fixture();
    camera.set_explicit_pose(Some(eye.to_array()), Some(target.to_array()));
    camera
}

fn top(post: Cell) -> DVec3 {
    center(post) + DVec3::Y * voxel_size() * 0.5
}

fn scene<'a>(world: &'a World, mining: &'a Mining, camera: Camera) -> Scene<'a> {
    Scene {
        world,
        mining,
        unreserved_earth: false,
        camera,
        walker: None,
        reach: Reach::default(),
        wreckage: &[],
    }
}

fn workshop() -> (World, Mining, Tool, Camera) {
    let mut world = World::empty(44).with_anchors([POST]).unwrap();
    world.set(POST, Material::Stone);
    let mining = Mining::new(false);
    let eye = top(POST) + DVec3::Y * 2.75;
    let mut tool = Tool::default();
    let first = scene(&world, &mining, aim(eye, top(POST)));
    assert!(tool.step(&first, true, |_| true).is_none());
    assert_eq!(tool.first(), Some(offset(POST, IVec3::Y)));
    let camera = aim(eye, top(offset(POST, IVec3::new(9, 0, 3))));
    assert!(tool
        .step(&scene(&world, &mining, camera), false, |_| true)
        .is_none());
    assert!(tool.error.is_none());
    assert_eq!(tool.ghost.unwrap().dimensions(), [10, 1, 4]);
    (world, mining, tool, camera)
}

#[test]
fn highlands_camera_build_opposite_faces_span_air_and_extrude_in_both_directions() {
    let (world, mining, mut tool, _) = workshop();
    for normal in DIRECTIONS {
        assert!(tool.adjust(KeyCode::Backspace, ElementState::Pressed, false));
        let n = normal.as_dvec3();
        let point = center(POST) + n * voxel_size() * 0.5;
        let eye = point + n * 3.;
        let first = scene(&world, &mining, aim(eye, point));
        assert!(tool.step(&first, true, |_| true).is_none());
        assert_eq!(tool.first(), Some(offset(POST, normal)));
        let across = if normal.x == 0 { IVec3::X } else { IVec3::Z };
        let far = point + across.as_dvec3() * 12. * voxel_size();
        let end = scene(&world, &mining, aim(eye, far));
        assert!(tool.adjust(KeyCode::Digit4, ElementState::Pressed, false));
        assert!(tool.adjust(KeyCode::Equal, ElementState::Pressed, false));
        let edit = tool.step(&end, true, |_| true).unwrap();
        let last = offset(POST, normal * 2 + across * 12);
        assert_eq!(edit.changes().len(), 26);
        assert!(edit.changes().iter().any(|c| c.cell == last));
        assert!(edit.changes().iter().all(|c| c.after == Material::Wood));
        assert!(tool.first().is_none());
        assert!(tool.adjust(KeyCode::Minus, ElementState::Pressed, false));
    }
    assert_eq!(world.terrain_edits().len(), 1);
}

#[test]
fn highlands_camera_build_rechecks_wet_hidden_replaced_and_unloaded_cells() {
    let (mut world, mut mining, mut tool, camera) = workshop();
    let middle = offset(POST, IVec3::new(5, 1, 1));
    let revision = world.revision();
    let draft = edit_preview(&tool).clone();
    let view = scene(&world, &mining, camera);
    for unavailable in [POST, middle] {
        assert!(tool.step(&view, true, |c| c != unavailable).is_none());
        assert!(tool.error.is_some());
    }
    assert_eq!(world.revision(), revision);
    world.set_fluid_occupancy([(middle, true)]);
    assert!(tool
        .step(&scene(&world, &mining, camera), true, |_| true)
        .is_none());
    assert!(mining.apply_build(&mut world, draft).is_err());
    assert_eq!(world.material(middle), Material::Water);
    assert_eq!(world.terrain_edits().len(), 1);
    world.set_fluid_occupancy([(middle, false)]);
    // At t=1/2 the line crosses three grid planes at once. The cell
    // containing that exact corner need not contain any of the ray.
    // At t=3/8 the point lies strictly inside a traversed cell.
    let sight = Cell::from_meters(
        camera
            .position
            .lerp(top(offset(POST, IVec3::new(9, 0, 3))), 0.375)
            .to_array(),
    );
    for (obstruction, reason) in [
        (middle, "Choose dry, empty cells"),
        (sight, "Second corner hidden"),
        (offset(POST, IVec3::Y * 12), "First corner hidden"),
    ] {
        world.set(obstruction, Material::Stone);
        let revision = world.revision();
        assert!(tool
            .step(&scene(&world, &mining, camera), true, |_| true)
            .is_none());
        assert_eq!(tool.error, Some(reason), "obstruction at {obstruction:?}");
        assert_eq!(world.revision(), revision);
        world.set(obstruction, Material::Air);
    }
    world.set(POST, Material::Wood);
    assert!(tool
        .step(&scene(&world, &mining, camera), true, |_| true)
        .is_none());
    assert_eq!(tool.error, Some("Support changed"));
    world.set(POST, Material::Stone);
    assert!(tool
        .step(&scene(&world, &mining, camera), true, |_| true)
        .is_some());
    assert!(!mining.pending());
}

fn body(at: Cell) -> FallingBody {
    let material = Material::Stone;
    FallingBody::new(
        DetachedVoxelBody {
            pivot: at,
            module: None,
            voxels: vec![PlantVoxel {
                cell: at,
                material,
                color: material.color(),
            }],
        },
        Vec3::ZERO,
        44,
    )
}

#[test]
fn highlands_camera_build_crowded_sight_and_corner_culling_matches_native_queries() {
    let edge = voxel_size();
    let bounds = Bounds::between(POST, offset(POST, IVec3::new(12, 1, 6)));
    let mut b = body(POST);
    let pick = Selection {
        eye: center(POST) + DVec3::new(0.25, 3., -0.5),
        targets: [center(bounds.min), center(bounds.max)],
        bounds: Some(bounds),
        stamp: None,
    };
    let mut saw = [false; 3];
    for tilt in [0., 0.71] {
        for target in pick.targets() {
            for k in -2..=14 {
                for shift in [-1.2, -0.55, 0., 0.55, 1.2, 4.] {
                    let p = pick.eye.lerp(*target, f64::from(k) / 12.) + DVec3::X * (edge * shift);
                    b.launch(p, Quat::from_rotation_z(tilt), Vec3::ZERO, Vec3::ZERO);
                    let ray = pick.targets().iter().any(|&q| {
                        let d = q - pick.eye;
                        b.ray(pick.eye, d.as_vec3(), d.length()).is_some()
                    });
                    let box_hit = sweep::intersects_box(&b, bounds.center(), bounds.size());
                    assert_eq!(pick.blocked_by(&b), ray || box_hit, "{p:?}");
                    saw[0] |= ray;
                    saw[1] |= !ray && box_hit;
                    saw[2] |= !ray && !box_hit;
                }
            }
        }
    }
    assert!(saw.into_iter().all(|v| v));
}

#[test]
fn highlands_camera_build_cached_preview_checks_moving_actors_at_commit() {
    let (world, mut mining, mut tool, camera) = workshop();
    let middle = offset(POST, IVec3::new(5, 1, 1));
    let revision = world.revision();
    let mut walker = crate::walking::WalkingCamera::default();
    walker.leave_seat(center(middle).to_array(), [0.; 3]);
    let view = Scene {
        walker: Some(&walker),
        ..scene(&world, &mining, camera)
    };
    assert!(tool.step(&view, true, |_| true).is_none());
    assert_eq!(tool.error, Some("Move clear of the box"));

    let mut vessel_models = Mining::default();
    vessel_models.detached.push(body(middle));
    let vessel = (crate::rowboat::Boat::configured(false, false).0, vessel_models);
    let view = Scene {
        reach: Reach::near(camera.position, Some(&vessel), None),
        ..scene(&world, &mining, camera)
    };
    assert!(tool.step(&view, true, |_| true).is_none());
    assert_eq!(tool.error, Some("Vehicle overlaps the box"));

    mining.detached.push(body(middle));
    // Detached ownership is resolved by the bore picker itself.
    assert!(!obstructed(&mining, camera.position, center(middle), &[]));
    assert!(tool
        .step(&scene(&world, &mining, camera), true, |_| true)
        .is_none());
    assert_eq!(tool.error, Some("Body obstructs the box"));
    mining.detached.clear();

    // A tilted cube barely catches the narrow top of the slab. It blocks
    // neither endpoint ray, and a centre-only footprint test misses it.
    let edge = voxel_size() as f32;
    let pose = destruction::Pose {
        center: center(middle) + DVec3::Y * voxel_size() * 1.1,
        orientation: Quat::from_rotation_x(std::f32::consts::FRAC_PI_4),
    };
    mining.fractures.push(Loose::new(
        vec![Voxel {
            cell: IVec3::ZERO,
            color: Rgb::GRAY,
            pinned: false,
        }],
        pose.center,
        pose.orientation,
        Vec3::ZERO,
        Vec3::ZERO,
        edge,
    ));
    assert!(tool
        .step(&scene(&world, &mining, camera), true, |_| true)
        .is_none());
    assert_eq!(tool.error, Some("Loose debris obstructs the box"));
    let sight = pose.center + DVec3::Y;
    assert!(obstructed(&mining, sight, pose.center, &[]));
    assert!(!obstructed(&mining, sight, pose.center + DVec3::Y * 0.5, &[]));
    mining.fractures.clear();

    let mut wreck = Fragment::voxel(pose, Vec3::ZERO, Vec3::ZERO, edge, 1., [1.; 3]);
    let group = destruction::CellGroup::new(
        glam::Mat4::from_scale(Vec3::new(0.25, 1., 1.)),
        edge,
        &[Vec3::ZERO],
    )
    .unwrap();
    Arc::get_mut(&mut wreck.shape).unwrap().collision_points = Box::new([group]);
    assert!(obstructed(
        &mining,
        sight,
        pose.center,
        std::slice::from_ref(&wreck)
    ));
    let clear = DVec3::X * voxel_size() * 0.25;
    assert!(!obstructed(
        &mining,
        sight + clear,
        pose.center + clear,
        std::slice::from_ref(&wreck)
    ));
    let view = Scene {
        wreckage: std::slice::from_ref(&wreck),
        ..scene(&world, &mining, camera)
    };
    assert!(tool.step(&view, true, |_| true).is_none());
    assert_eq!(tool.error, Some("Wreckage obstructs the box"));
    wreck.pose.center.y += voxel_size();
    let view = Scene {
        wreckage: &[wreck],
        ..scene(&world, &mining, camera)
    };
    assert!(tool.step(&view, true, |_| true).is_some());
    assert_eq!(world.revision(), revision);
}

#[test]
fn highlands_camera_build_bore_invalidates_a_pending_second_corner() {
    let (_, _, mut tool, _) = workshop();
    tool.bore_result(Ok(49));
    assert!(tool.ghost.is_none() && tool.first().is_none() && tool.prepared.is_none());
    assert_eq!(tool.feedback(), Some("Bored 49 cells"));
    tool.bore_result(Err("Target moved"));
    assert_eq!(tool.feedback(), Some("Target moved"));
}

#[test]
fn highlands_camera_build_clipboard_survives_cancel_switch_and_manual_restore() {
    let (mut world, mut mining, mut tool, _) = workshop();
    let asset = Blueprint::new(vec![
        (Cell::default(), Material::Wood),
        (
            Cell {
                x: 1,
                ..Cell::default()
            },
            Material::Stone,
        ),
    ])
    .unwrap();
    let mut stamp = Stamp::new(asset);
    stamp.rotate(true);
    tool.clipboard = Some(stamp);
    tool.slot = 11;
    assert!(tool.first().is_some() && tool.prepared.is_some());
    mining.build = Build::Solid(Box::new(tool));
    // Focus loss cancels the pending box and may repeat for many frames.
    for _ in 0..3 {
        mining.cancel();
        assert!(matches!(mining.build, Build::Off) && mining.has_blueprint());
    }
    for key in [
        KeyCode::Digit0,
        KeyCode::KeyJ,
        KeyCode::Digit0,
        KeyCode::Digit0,
        KeyCode::Digit0,
    ] {
        mining.toggle_build(key);
        assert!(mining.has_blueprint());
    }
    let Build::Solid(mut tool) = std::mem::take(&mut mining.build) else {
        panic!()
    };
    assert!(tool.mode == Mode::Fill && tool.first().is_none() && tool.prepared.is_none());
    assert!(tool.ghost.is_none() && tool.stamp_origin.is_none());
    assert_eq!((tool.slot, tool.rotation()), (11, 90));
    let camera = aim(top(POST) + DVec3::Y * 2.75, top(POST));
    let view = scene(&world, &mining, camera);
    assert!(tool.step(&view, true, |_| true).is_none());
    assert!(tool.first().is_some(), "first press only sets a new corner");
    assert!(tool.adjust(KeyCode::KeyC, ElementState::Pressed, false));
    assert!(tool.mode == Mode::Stamp);
    assert!(tool.step(&view, false, |_| true).is_none());
    let blocked = edit_preview(&tool)
        .changes()
        .iter()
        .find(|c| c.cell != offset(POST, IVec3::Y))
        .unwrap()
        .cell;
    mining.build = Build::Solid(tool);
    // A manual restore may replace the destination while a stamp is visible.
    let mut restored = Mining::new(false);
    restored.keep_blueprint(&mut mining);
    assert!(!mining.has_blueprint() && restored.has_blueprint());
    world.set(blocked, Material::Ice);
    restored.toggle_build(KeyCode::Digit0);
    let Build::Solid(mut tool) = std::mem::take(&mut restored.build) else {
        panic!()
    };
    assert!(tool.mode == Mode::Fill && tool.prepared.is_none() && tool.ghost.is_none());
    assert_eq!((tool.slot, tool.rotation()), (11, 90));
    assert!(tool.adjust(KeyCode::KeyC, ElementState::Pressed, false));
    assert!(tool
        .step(&scene(&world, &restored, camera), true, |_| true)
        .is_none());
    assert_eq!(tool.error, Some("Choose dry, empty cells"));
    world.set(blocked, Material::Air);
    let edit = tool
        .step(&scene(&world, &restored, camera), true, |_| true)
        .unwrap();
    assert_eq!(edit.changes().len(), 2);
    assert!(edit.changes().iter().any(|c| c.cell == blocked));
}

#[test]
fn highlands_camera_build_cancel_limits_and_preview_cache() {
    let (world, mut mining, mut tool, camera) = workshop();
    let pointer = edit_preview(&tool).changes().as_ptr();
    let view = scene(&world, &mining, camera);
    assert!(tool.step(&view, false, |_| true).is_none());
    let cached = edit_preview(&tool);
    assert_eq!(cached.changes().as_ptr(), pointer);
    let distant = aim(top(POST) + DVec3::Y * 9., top(POST));
    assert!(tool
        .step(&scene(&world, &mining, distant), true, |_| true)
        .is_none());
    tool.layers = 24;
    let huge = aim(camera.position, top(offset(POST, IVec3::new(48, 0, 48))));
    assert!(tool.step(&scene(&world, &mining, huge), true, |_| true).is_none());
    assert!(tool.ghost.unwrap().count() > CELL_LIMIT);
    assert!(tool.adjust(KeyCode::Backspace, ElementState::Pressed, false));
    assert!(tool.first().is_none() && tool.prepared.is_none() && tool.ghost.is_none());
    mining.build = Build::Solid(Box::new(tool));
    mining.cancel();
    assert!(matches!(mining.build, Build::Off));
    assert_eq!(world.terrain_edits().len(), 1);
}

#[test]
fn highlands_camera_build_snapped_cut_skips_voids_water_and_other_owners() {
    let (world, mut mining, mut tool, camera) = workshop();
    let at = |x: i32, layer: i32| offset(POST, IVec3::new(x, -layer, 0));
    let spare = offset(POST, IVec3::new(6, 0, 1));
    let mut world = world.with_anchors([spare]).unwrap();
    for x in 0..10 {
        world.set(at(x, 0), Material::Stone);
        world.set(at(x, 1), Material::Wood);
    }
    world.set(spare, Material::Ice);
    world.set(at(4, 0), Material::Air);
    world.set(at(5, 1), Material::Air);
    world.set(at(7, 0), Material::Leaf);
    // One exposed wet cell and a hidden fluid override under timber.
    world.set(at(9, 1), Material::Air);
    world.set_fluid_occupancy([(at(4, 0), true), (at(9, 1), true)]);
    world.set(at(9, 1), Material::Wood);
    let revision = world.revision();
    let press = |tool: &mut Tool, key| assert!(tool.adjust(key, ElementState::Pressed, false));
    press(&mut tool, KeyCode::Digit8);
    assert!(tool.mode == Mode::Cut && tool.first().is_none());
    press(&mut tool, KeyCode::Digit9);
    press(&mut tool, KeyCode::Equal);
    let start = aim(camera.position, top(POST));
    assert!(tool
        .step(&scene(&world, &mining, start), true, |_| true)
        .is_none());
    assert_eq!(tool.first(), Some(POST));
    // The cursor is three columns too far to the side. The straight
    // tool keeps this a two-layer kerf and leaves the ice alone.
    assert!(tool
        .step(&scene(&world, &mining, camera), false, |_| true)
        .is_none());
    assert_eq!(tool.ghost.unwrap().dimensions(), [10, 2, 1]);
    assert_eq!(tool.affected(), Some(18));
    mining.detached.push(body(at(5, 1)));
    assert!(tool
        .step(&scene(&world, &mining, camera), true, |_| true)
        .is_none());
    assert!(tool.error.is_some());
    mining.detached.clear();
    let cut = tool
        .step(&scene(&world, &mining, camera), true, |_| true)
        .unwrap();
    assert_eq!(world.revision(), revision);
    let retry = cut.clone();
    mining.apply_build(&mut world, cut).unwrap();
    assert_eq!(world.revision(), revision + 1);
    assert!(mining.apply_build(&mut world, retry).is_err());
    mining.finish_pending(&mut world).unwrap();
    assert_eq!((mining.impacts, mining.mined), (1, 18));
    assert!(mining.detached.is_empty() && mining.fractures.is_empty() && mining.bag.pieces.is_empty());
    assert_eq!(world.material(spare), Material::Ice);
    for x in 0..10 {
        for layer in 0..2 {
            let wet = matches!((x, layer), (4, 0) | (9, 1));
            assert_eq!(
                world.material(at(x, layer)),
                if wet { Material::Water } else { Material::Air }
            );
        }
    }
    press(&mut tool, KeyCode::Digit4);
    assert!(tool.mode == Mode::Fill && tool.beam && tool.material == Material::Wood);
}

#[test]
fn highlands_camera_build_stamp_rotates_an_arch_keeps_holes_and_rechecks_every_copy() {
    let right = offset(POST, IVec3::X * 6);
    let target = offset(POST, IVec3::X * 30);
    let repeat = offset(POST, IVec3::X * 60);
    let feet = [target, repeat].map(|c| [c, offset(c, IVec3::Z * 6)]);
    let mut world = World::empty(44)
        .with_anchors([POST, right].into_iter().chain(feet.into_iter().flatten()))
        .unwrap();
    for c in feet.into_iter().flatten() {
        world.set(c, Material::Stone);
    }
    let arch = |x: i32, y: i32| match (x, y) {
        (_, 4) => Material::Stone,
        (0 | 6, _) => Material::Wood,
        _ => Material::Air,
    };
    for x in 0..=6 {
        for y in 0..=4 {
            let material = arch(x, y);
            if material != Material::Air {
                world.set(offset(POST, IVec3::new(x, y, 0)), material);
            }
        }
    }
    world.set(offset(POST, IVec3::new(2, 0, 0)), Material::Leaf);
    let mut mining = Mining::new(false);
    let mut tool = Tool::default();
    let revision = world.revision();
    let press = |tool: &mut Tool, key| assert!(tool.adjust(key, ElementState::Pressed, false));
    press(&mut tool, KeyCode::KeyC);
    assert!(tool.mode == Mode::Copy);
    let front = |c| center(c) - DVec3::Z * voxel_size() * 0.5;
    let eye = front(POST) - DVec3::Z * 2.5;
    for corner in [POST, offset(right, IVec3::Y * 4)] {
        let view = scene(&world, &mining, aim(eye, front(corner)));
        assert!(tool.step(&view, true, |_| true).is_none());
        assert!(tool.error.is_none(), "{:?}", tool.error);
    }
    assert!(tool.mode == Mode::Stamp);
    assert_eq!(world.revision(), revision);
    let asset = &tool.clipboard.as_ref().unwrap().blueprint;
    assert_eq!(asset.voxels().len(), 15);
    assert_eq!(Blueprint::decode(&asset.encode()).unwrap(), *asset);
    press(&mut tool, KeyCode::Period);
    assert_eq!(tool.rotation(), 90);

    let above = |c| aim(top(c) + DVec3::Y * 3., top(c));
    let camera = above(target);
    let hole = offset(target, IVec3::new(0, 3, 3));
    let post = offset(target, IVec3::new(0, 2, 6));
    let first = offset(target, IVec3::Y);
    let view = scene(&world, &mining, camera);
    assert!(tool.step(&view, false, |_| true).is_none());
    assert_eq!(tool.ghost.unwrap().dimensions(), [1, 5, 7]);
    assert_eq!(tool.affected(), Some(15));
    let parts: Vec<_> = tool.stamp_parts().collect();
    assert_eq!(parts.len(), 3);
    let mut ghost = parts
        .into_iter()
        .flat_map(|(part, m, _)| part.cells().map(move |c| (c, m)))
        .collect::<Vec<_>>();
    ghost.sort_by_key(|&(c, _)| c);
    let stale = edit_preview(&tool).clone();
    assert_eq!(
        ghost,
        stale
            .changes()
            .iter()
            .map(|c| (c.cell, c.after))
            .collect::<Vec<_>>()
    );
    mining.detached.push(body(post));
    assert!(tool
        .step(&scene(&world, &mining, camera), true, |_| true)
        .is_none());
    assert_eq!(tool.error, Some("Body obstructs the box"));
    mining.detached.clear();
    world.set(post, Material::Ice);
    assert!(tool
        .step(&scene(&world, &mining, camera), true, |_| true)
        .is_none());
    assert_eq!(tool.error, Some("Choose dry, empty cells"));
    assert!(mining.apply_build(&mut world, stale).is_err());
    assert_eq!(world.material(first), Material::Air);
    assert_eq!(world.material(post), Material::Ice);
    world.set(post, Material::Air);
    // Neither a moving owner nor a reserved cell inside the opening
    // conflicts with a native solid of the stamp.
    mining.detached.push(body(hole));
    let edit = tool
        .step(&scene(&world, &mining, camera), true, |c| c != hole)
        .unwrap();
    mining.detached.clear();
    mining.apply_build(&mut world, edit).unwrap();
    mining.finish_pending(&mut world).unwrap();
    assert!(tool.mode == Mode::Stamp);
    let edit = tool
        .step(&scene(&world, &mining, above(repeat)), true, |_| true)
        .unwrap();
    mining.apply_build(&mut world, edit).unwrap();
    mining.finish_pending(&mut world).unwrap();
    for base in [target, repeat] {
        for z in 0..=6 {
            for y in 0..=4 {
                let c = offset(base, IVec3::new(0, y + 1, z));
                assert_eq!(world.material(c), arch(z, y));
            }
        }
    }
    assert!(mining.detached.is_empty() && mining.fractures.is_empty());
    assert_eq!((mining.impacts, mining.mined), (0, 0));
    press(&mut tool, KeyCode::Comma);
    assert_eq!(tool.rotation(), 0);
    press(&mut tool, KeyCode::Backspace);
    assert!(tool.mode == Mode::Fill);
    press(&mut tool, KeyCode::KeyC);
    assert!(tool.mode == Mode::Stamp);
    press(&mut tool, KeyCode::KeyC);
    assert!(tool.mode == Mode::Copy);
}

fn mosaic(min: Cell, holes: bool) -> Stamp {
    let bounds = Bounds::between(min, offset(min, IVec3::new(63, 3, 63)));
    let cells = bounds
        .cells()
        .filter(|c| !holes || (c.x + c.z) % 2 == 0)
        .map(|c| {
            let m = if (c.x + c.y + c.z) % 2 == 0 {
                Material::Wood
            } else {
                Material::Ice
            };
            (c, m)
        })
        .collect();
    Stamp::new(Blueprint::new(cells).unwrap())
}

#[test]
fn highlands_camera_build_full_size_mosaic_reuses_projection_and_checks_three_addresses() {
    let stamp = mosaic(Cell::default(), false);
    assert_eq!(
        Placement {
            stamp: &stamp,
            origin: POST
        }
        .volumes()
        .len(),
        1
    );
    let mut tool = Tool {
        mode: Mode::Stamp,
        clipboard: Some(stamp),
        ..Default::default()
    };
    let mut world = World::empty(44);
    world.set(POST, Material::Stone);
    let mining = Mining::default();
    let camera = aim(top(POST) + DVec3::Y * 3., top(POST));
    let mut view = scene(&world, &mining, camera);
    view.unreserved_earth = true;
    let checks = std::cell::Cell::new(0usize);
    let valid = |c| {
        checks.set(checks.get() + 1);
        crate::highland_edits::point(c).is_some()
    };
    assert!(tool.step(&view, false, valid).is_none());
    assert_eq!(tool.affected(), Some(16_384));
    assert_eq!(checks.get(), 3);
    assert_eq!(tool.stamp_parts().count(), 16_384 - 62 * 2 * 62);
    let source = edit_preview(&tool).changes().as_ptr();
    assert!(tool.step(&view, false, valid).is_none());
    assert_eq!(checks.get(), 6);
    assert_eq!(edit_preview(&tool).changes().as_ptr(), source);
    let build = Build::Solid(Box::new(tool));
    let first = build.overlay(camera, 1.5);
    assert!(first.shares_mask(&build.overlay(camera, 1.5)));
    assert!(!first.shares_mask(&build.overlay(camera, 1.6)));
    assert_eq!(world.terrain_edits().len(), 1);
}

#[test]
fn highlands_camera_build_rotating_chips_in_stamp_holes_match_all_volumes() {
    let mut stamp = mosaic(Cell { x: -32, y: 0, z: -32 }, true);
    let mut chip = body(POST);
    for _ in 0..4 {
        let placement = Placement { stamp: &stamp, origin: POST };
        assert_eq!(placement.volumes().len(), 2048);
        let mut hits = [false; 2];
        for x in [-33, -32, -3, 0, 1, 30, 31, 32] {
            let at = stamp.turn.transform(Cell { x, y: 2, z: 0 }, POST).unwrap();
            for tilt in [0., 0.6] {
                chip.launch(center(at), Quat::from_rotation_y(tilt), Vec3::ZERO, Vec3::ZERO);
                let intersects = |part: Bounds| {
                    sweep::intersects_box(&chip, part.center(), part.size())
                };
                let expected = placement.volumes().any(intersects);
                let mut candidates = 0;
                let actual = placement.any_near(&chip, |part| {
                    candidates += 1;
                    intersects(part)
                });
                assert_eq!(actual, expected, "{at:?} tilt={tilt}");
                assert!(candidates <= 25, "{candidates} volume tests");
                hits[usize::from(actual)] = true;
            }
        }
        assert!(hits.into_iter().all(|v| v));
        stamp.rotate(true);
    }
}

#[test]
#[ignore = "Optimized construction pressure on the Earth hangar apron"]
fn earth_hangar_builder_pressure_at_maximum_selection() {
    const SAMPLES: usize = 24;
    let strip = crate::aircraft::surface_runway(44, [0., 0.]).unwrap();
    let [x, z] = strip.center_m();
    let floor = Cell::from_meters([x, strip.height_m(), z]);
    let bank = offset(floor, -IVec3::Y);
    let loaded = |c| crate::highland_edits::point(c).is_some();
    for holes in [false, true] {
        let mut world = frontier_habitat::airfield(44, strip);
        let mut mining = Mining::new(false);
        let mut pages = crate::highland_edits::Edits::new(&world);
        pages.take_queued_edit_bytes();
        let count = if holes { 8192 } else { 16_384 };
        let stamp = mosaic(Cell { x: -32, y: 0, z: -32 }, holes);
        let mut build = Build::Solid(Box::new(Tool {
            mode: Mode::Stamp,
            clipboard: Some(stamp),
            ..Default::default()
        }));
        let mut camera = Camera::fixture();
        for pass in ["empty", "crowded", "holes", "pan", "move"] {
            if pass == "holes" && !holes { continue; }
            // All 256 poses fit the reach query. Test both a pile beside
            // the work area and chips touching the inside of stamp holes.
            if pass == "crowded" || (holes && matches!(pass, "holes" | "pan")) {
                mining.detached = (0..256).map(|i| {
                    let delta = if pass == "holes" {
                        IVec3::new(-31 + i % 16 * 2, 2, -30 + i / 16 * 2)
                    } else {
                        IVec3::new(-38 - i % 4 * 2, 24 + i / 4 % 4 * 2, i / 16 * 2 - 16)
                    };
                    body(offset(floor, delta))
                }).collect();
                mining.finish_pending(&mut world).unwrap();
            }
            let mut last = None;
            let mut previews = [0u64; SAMPLES];
            let mut projections = previews;
            let mut frames = previews;
            for i in 0..=SAMPLES {
                let advance = if pass == "move" { i as i32 } else { 0 };
                let pan = if pass == "pan" { i as f64 * 0.005 } else { 0. };
                let target = top(offset(bank, IVec3::Z * advance));
                camera = aim(target + DVec3::Y * 4.125 - DVec3::Z * pan, target);
                let mut view = scene(&world, &mining, camera);
                view.unreserved_earth = true;
                let start = Instant::now();
                let Build::Solid(tool) = &mut build else {
                    unreachable!()
                };
                assert!(tool.step(&view, false, loaded).is_none());
                let ready = Instant::now();
                assert_eq!(tool.affected(), Some(count), "{:?}", tool.error);
                assert_eq!(
                    tool.ghost.unwrap().min,
                    offset(floor, IVec3::new(-32, 0, advance - 32))
                );
                let overlay = build.overlay(camera, 1.5);
                let end = Instant::now();
                if let Some(prior) = &last {
                    assert_eq!(overlay.shares_mask(prior), matches!(pass, "empty" | "crowded" | "holes"));
                    previews[i - 1] = (ready - start).as_nanos() as u64;
                    projections[i - 1] = (end - ready).as_nanos() as u64;
                    frames[i - 1] = (end - start).as_nanos() as u64;
                }
                last = Some(overlay);
            }
            previews.sort_unstable();
            projections.sort_unstable();
            frames.sort_unstable();
            let micros = |ns: u64| ns as f64 / 1000.;
            eprintln!(
                "builder cells={count} bodies={} phase={pass} samples={SAMPLES} \
                 preview_median_us={:.2} projection_median_us={:.2} frame_median_us={:.2} frame_p95_us={:.2}",
                mining.detached.len(),
                micros(previews[SAMPLES / 2]),
                micros(projections[SAMPLES / 2]),
                micros(frames[SAMPLES / 2]),
                micros(frames[SAMPLES - 2]),
            );
        }

        let Build::Solid(mut tool) = build else {
            unreachable!()
        };
        let mut view = scene(&world, &mining, camera);
        view.unreserved_earth = true;
        let start = Instant::now();
        let edit = tool.step(&view, true, loaded).unwrap();
        assert_eq!(edit.changes().len(), count);
        mining.apply_build(&mut world, edit).unwrap();
        let committed = Instant::now();
        mining.finish_pending(&mut world).unwrap();
        let published = Instant::now();
        assert!(pages.update(&world));
        let packed = Instant::now();
        assert_eq!(mining.detached.len(), 256);
        assert_eq!(world.terrain_edits().len(), count);
        for (c, m) in world.terrain_edits() {
            pages.assert_terrain_edit(c, m);
        }
        eprintln!(
            "builder cells={count} commit_us={} support_wait_us={} pack_us={} packed_bytes={}",
            (committed - start).as_micros(),
            (published - committed).as_micros(),
            (packed - published).as_micros(),
            pages.take_queued_edit_bytes()
        );
    }
}

#[test]
fn highlands_camera_build_sparse_stamp_obstruction_tracks_every_rotation() {
    let cells = (0..12)
        .map(|i| (Cell { x: i * 2, y: 0, z: 0 }, Material::Stone))
        .collect();
    let mut stamp = Stamp::new(Blueprint::new(cells).unwrap());
    let size = Vec3::splat(voxel_size() as f32 * 0.45);
    for _ in 0..4 {
        let p = Placement {
            stamp: &stamp,
            origin: POST,
        };
        assert_eq!(p.volumes().len(), 12);
        for x in -1..=23 {
            let c = stamp.turn.transform(Cell { x, y: 0, z: 0 }, POST).unwrap();
            let pose = destruction::Pose {
                center: center(c),
                orientation: Quat::from_rotation_y(0.68),
            };
            let points = [Vec3::Y * 3., Vec3::ZERO].into_iter();
            assert_eq!(p.overlaps_group(pose, size, points), x >= 0 && x % 2 == 0);
        }
        stamp.rotate(true);
    }
}

#[test]
fn highlands_camera_build_stamp_excludes_natural_solids_empty_space_and_fluids() {
    let natural = World::new(44);
    let below = Cell { y: -100, ..POST };
    assert!(natural.material(below).is_blocking());
    assert_eq!(
        Stamp::capture(&natural, Bounds::between(below, POST), below),
        Err(ConstructionError::Empty)
    );
    let mut world = World::empty(44);
    let wet = offset(POST, IVec3::Y);
    world.set_fluid_occupancy([(wet, true)]);
    world.set(POST, Material::Leaf);
    assert_eq!(
        Stamp::capture(&world, Bounds::between(POST, wet), POST),
        Err(ConstructionError::Empty)
    );
}

#[test]
fn highlands_camera_build_box_contact_matches_each_native_cell() {
    let bounds = Bounds::between(POST, offset(POST, IVec3::new(8, 2, 5)));
    let mut b = body(POST);
    for rotation in [
        Quat::IDENTITY,
        Quat::from_rotation_x(0.34) * Quat::from_rotation_y(0.48),
    ] {
        for x in -2..=10 {
            for y in -2..=5 {
                let p = center(POST) + DVec3::new(x as f64, y as f64 + 0.1, 1.7) * voxel_size();
                b.launch(p, rotation, Vec3::ZERO, Vec3::ZERO);
                let brute = bounds.cells().any(|c| b.overlaps_voxel(c));
                assert_eq!(sweep::intersects_box(&b, bounds.center(), bounds.size()), brute);
            }
        }
    }
}

#[test]
fn highlands_edits_preserve_a_pierced_arch_after_live_box_construction() {
    // Clear a workshop at the native surface independent of local foliage
    // and exercise a span crossing both signed edit-page boundaries.
    let seed = 44;
    let fresh = || frontier_habitat::world(seed);
    let mut world = fresh();
    let y = frontier_world::highlands::column(seed, POST.x, POST.z)
        .ground_top
        .max(0)
        + 8;
    let post = Cell { y, ..POST };
    let other = offset(post, IVec3::X * 9);
    let mut room = Vec::new();
    for x in post.x - 1..=other.x + 1 {
        for z in post.z - 1..=post.z + 4 {
            for h in y - 2..=y + 48 {
                room.push((Cell { x, y: h, z }, Material::Air));
            }
        }
    }
    let bottom = (frontier_world::highlands::height_range()[0] / voxel_size()) as i64;
    for root in [post, other] {
        room.extend((bottom..=y).map(|y| (Cell { y, ..root }, Material::Stone)));
    }
    world.replay_terrain_edits(room);
    let mut pages = crate::highland_edits::Edits::new(&world);
    let mut tool = Tool::default();
    let mut mining = Mining::new(false);
    let eye = top(post) + DVec3::new(0.25, 2.5, 0.125);
    let start = aim(eye, top(post));
    let end = aim(eye, top(offset(other, IVec3::Z * 3)));
    let revision = world.revision();
    tool.adjust(KeyCode::Digit4, ElementState::Pressed, false);
    tool.adjust(KeyCode::Equal, ElementState::Pressed, false);
    assert!(tool
        .step(&scene(&world, &mining, start), true, |_| true)
        .is_none());
    let edit = tool.step(&scene(&world, &mining, end), true, |_| true).unwrap();
    assert_eq!(world.revision(), revision);
    let cells: Vec<_> = edit.changes().iter().map(|c| c.cell).collect();
    assert_eq!(cells.len(), 80);
    mining.apply_build(&mut world, edit).unwrap();
    assert_eq!(world.revision(), revision + 1);
    mining.finish_pending(&mut world).unwrap();
    assert!(mining.detached.is_empty());
    assert!(pages.update(&world));
    for &c in &cells {
        pages.assert_terrain_edit(c, Material::Wood);
        assert!(world.is_constructed_solid(c));
    }
    let opening = offset(post, IVec3::X * 5);
    assert_eq!(world.material(opening), Material::Air);
    let bytes = session::encode(&world, &mining, &mut Default::default()).unwrap();
    let (mut loaded, mut mining, _) = session::load(fresh(), false, vec![], Some(&bytes)).unwrap();
    let hit = frontier_world::raycast_solid(&loaded, eye.to_array(), [0., -1., 0.], REACH).unwrap();
    assert_eq!(hit.material, Material::Wood);
    tool.adjust(KeyCode::Digit8, ElementState::Pressed, false);
    tool.adjust(KeyCode::Minus, ElementState::Pressed, false);
    let under = (center(post) + center(other)) * 0.5;
    for root in [post, other] {
        let view = scene(&loaded, &mining, aim(under, center(root)));
        assert!(tool.step(&view, true, |_| true).is_none());
        let cut = tool.step(&view, true, |_| true).unwrap();
        assert_eq!(cut.changes().len(), 1);
        assert_eq!(cut.changes()[0].cell, root);
        mining.apply_build(&mut loaded, cut).unwrap();
        mining.finish_pending(&mut loaded).unwrap();
        let released = root == other;
        assert_eq!(!mining.detached.is_empty(), released);
        assert!(pages.update(&loaded));
        for &c in &cells {
            let expected = if released { Material::Air } else { Material::Wood };
            assert_eq!(loaded.material(c), expected);
            pages.assert_terrain_edit(c, expected);
            if released {
                assert!(mining.detached.iter().any(|body| body.overlaps_voxel(c)));
            }
        }
    }
    assert_eq!(mining.mined, 2);
    assert_eq!(
        mining
            .detached
            .iter()
            .map(FallingBody::native_cells)
            .sum::<usize>(),
        cells.len()
    );
}
