// Exercise the same key route, picked faces and checkpoint drain as
// interactive play. Only the renderer and native window are absent.
use super::*;
use crate::highland_edits::{point, Edits};

struct Workshop {
    dir: Folder,
    mining: Mining,
    world: World,
}

fn fresh() -> World {
    frontier_habitat::airfield(44, crate::aircraft::highlands_runway())
}

impl Workshop {
    fn key(&mut self, key: KeyCode) {
        let output = Some(self.dir.0.as_path());
        let down = self.mining.build_event(key, ElementState::Pressed, false, output);
        if key == KeyCode::KeyK {
            assert_eq!(down, BuildEvent::Confirm);
            assert_eq!(
                self.mining.build_event(key, ElementState::Pressed, true, output),
                BuildEvent::Handled
            );
        } else {
            assert_eq!(down, BuildEvent::Handled, "{key:?}");
        }
        assert_eq!(
            self.mining
                .build_event(key, ElementState::Released, false, output),
            BuildEvent::Handled
        );
    }

    fn confirm(&mut self, face: Cell, normal: IVec3) -> Result<usize, &'static str> {
        let hit = center(face) + normal.as_dvec3() * (0.5 * voxel_size());
        let eye = hit + normal.as_dvec3() * 2.75 + DVec3::Y * crate::walking::EYE_HEIGHT;
        let mut camera = Camera::fixture();
        camera.set_explicit_pose(Some(eye.to_array()), Some(hit.to_array()));
        self.key(KeyCode::KeyK);
        let Build::Solid(mut tool) = std::mem::take(&mut self.mining.build) else {
            unreachable!()
        };
        let scene = Scene {
            world: &self.world,
            mining: &self.mining,
            unreserved_earth: true,
            camera,
            walker: None,
            reach: Reach::default(),
            wreckage: &[],
        };
        let resident = |c| point(c).is_some();
        let revision = self.world.revision();
        assert!(tool.step(&scene, false, resident).is_none());
        let preview = tool.affected();
        let edit = tool.step(&scene, true, resident);
        assert_eq!(self.world.revision(), revision);
        let error = tool.error;
        self.mining.build = Build::Solid(tool);
        if let Some(e) = error {
            assert!(edit.is_none());
            return Err(e);
        }
        let Some(edit) = edit else { return Ok(0) };
        let cells = edit.changes().len();
        assert_eq!(preview, Some(cells));
        self.mining.apply_build(&mut self.world, edit).unwrap();
        Ok(cells)
    }

    fn restore(&mut self) {
        // Deliberately checkpoint before polling the pending support job.
        let path = self.dir.0.join("earth.save");
        session::save(&path, &mut self.world, &mut self.mining, &mut Default::default()).unwrap();
        let bytes = fs::read(path).unwrap();
        let (world, mut mining, _) = session::load(fresh(), false, vec![], Some(&bytes)).unwrap();
        mining.keep_blueprint(&mut self.mining);
        self.mining = mining;
        self.world = world;
    }
}

#[test]
fn highlands_edits_preserve_a_pierced_arch_as_a_rotated_asset_and_a_released_body() {
    use KeyCode::*;
    let strip = crate::aircraft::highlands_runway();
    let [x, z] = strip.center_m();
    let source = Cell::from_meters([x, strip.height_m(), z]);
    let copy = offset(source, IVec3::X * 24);
    let third = offset(source, IVec3::X * 56);
    let mut game = Workshop {
        dir: Folder::private(),
        mining: Mining::new(false),
        world: fresh(),
    };
    // A 9×6×2 wall, then a 4×4 doorway. Unequal piers reveal a mirrored turn.
    for key in [Digit0, Digit4, Equal, Equal, Equal, Equal, Equal] {
        game.key(key);
    }
    assert_eq!(game.confirm(offset(source, -IVec3::Y), IVec3::Y), Ok(0));
    assert_eq!(
        game.confirm(offset(source, IVec3::new(8, -1, 1)), IVec3::Y),
        Ok(108)
    );
    game.mining.finish_pending(&mut game.world).unwrap();
    for key in [Digit8, Minus, Minus, Minus, Minus] {
        game.key(key);
    }
    let front = -IVec3::Z;
    assert_eq!(game.confirm(offset(source, IVec3::X * 2), front), Ok(0));
    assert_eq!(game.confirm(offset(source, IVec3::new(5, 3, 0)), front), Ok(32));
    game.mining.finish_pending(&mut game.world).unwrap();
    game.key(KeyC);
    assert_eq!(game.confirm(source, front), Ok(0));
    assert_eq!(game.confirm(offset(source, IVec3::new(8, 5, 0)), front), Ok(0));
    game.key(Period);
    game.key(Insert);
    assert_eq!(game.confirm(offset(copy, -IVec3::Y), IVec3::Y), Ok(76));
    game.restore();
    assert!(game.mining.detached.is_empty());
    let cells = (0..9).flat_map(|u| {
        (0..6).flat_map(move |h| {
            (0..2).map(move |v| {
                (
                    IVec3::new(u, h, v),
                    IVec3::new(-v, h, u),
                    h >= 4 || !(2..=5).contains(&u),
                )
            })
        })
    });
    for (a, b, solid) in cells.clone() {
        let material = if solid { Material::Wood } else { Material::Air };
        assert_eq!(game.world.material(offset(source, a)), material);
        assert_eq!(game.world.material(offset(copy, b)), material);
    }

    // Sever only the rotated copy's feet. The second save must finish
    // the release without duplicating or discarding the 66 survivors.
    for key in [Digit0, Digit8, Equal] {
        game.key(key);
    }
    assert_eq!(game.confirm(copy, IVec3::X), Ok(0));
    assert_eq!(game.confirm(offset(copy, IVec3::Z * 8), IVec3::X), Ok(10));
    game.restore();
    assert_eq!((game.mining.mined, game.mining.impacts), (42, 2));
    assert_eq!(game.mining.detached.len(), 1);
    let body = &game.mining.detached[0];
    assert_eq!(body.native_cells(), 66);
    for (_, b, solid) in cells.clone() {
        let c = offset(copy, b);
        assert_eq!(game.world.material(c), Material::Air);
        assert_eq!(body.overlaps_voxel(c), solid && b.y > 0);
    }
    let mut pages = Edits::new(&game.world);
    game.key(Digit0);
    game.key(Home);
    let revision = game.world.revision();
    assert_eq!(
        game.confirm(offset(copy, -IVec3::Y), IVec3::Y),
        Err("Body obstructs the box")
    );
    assert_eq!(game.world.revision(), revision);
    assert_eq!(game.confirm(offset(third, -IVec3::Y), IVec3::Y), Ok(76));
    game.mining.finish_pending(&mut game.world).unwrap();
    assert!(pages.update(&game.world));
    assert_eq!(game.mining.detached.len(), 1);
    for (_, b, solid) in cells {
        let c = offset(third, b);
        assert_eq!(game.world.is_constructed_solid(c), solid);
        if solid {
            pages.assert_terrain_edit(c, Material::Wood);
            pages.assert_terrain_edit(offset(copy, b), Material::Air);
        }
    }
}
