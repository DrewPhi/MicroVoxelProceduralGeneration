use super::*;

#[test]
fn highlands_hangar_local_axes_follow_runway_in_both_directions() {
    for along_x in [false, true] {
        let strip = DirtRunway::new([-65, 417], 33, along_x);
        let [x, z] = strip.center_m();
        for sign in [-1, 1] {
            let axis = if along_x { IVec3::X } else { IVec3::Z };
            let forward = axis * sign;
            let pos = DVec3::new(x, strip.height_m() + 1.65, z);
            let mut camera = Camera::fixture();
            camera.set_explicit_pose(Some(pos.to_array()), Some((pos + forward.as_dvec3()).to_array()));
            let layout = Layout::at(strip, camera).unwrap();
            assert_eq!(layout.grade().y, strip.height_m());
            assert_eq!(layout.along, forward);
            assert_eq!(layout.across.cross(IVec3::Y), forward);
            for p in [IVec3::new(-128, 0, 52), IVec3::new(127, 263, -57), ORIGIN] {
                let native = layout.at_local(p);
                assert_eq!(layout.local(native), p);
                assert_eq!(
                    native,
                    layout
                        .turn
                        .transform(offset(Cell::default(), p), layout.floor)
                        .unwrap()
                );
            }
            camera.yaw += std::f32::consts::FRAC_PI_2;
            assert!(Layout::at(strip, camera).is_err());
            layout.frame(&mut camera, false);
            let view = camera.matrix(camera.position, 16. / 9.);
            for x in [-8.04, 8.04] {
                for z in [-4., 4.] {
                    for y in [0., 16.5] {
                        let p = layout.grade() + layout.across.as_dvec3() * x
                            + layout.along.as_dvec3() * z + DVec3::Y * y;
                        let clip = view * (p - camera.position).as_vec3().extend(1.);
                        assert!(clip.x.abs().max(clip.y.abs()) < 0.90 * clip.w);
                    }
                }
            }
        }
    }
}

#[test]
fn highlands_hangar_native_bays_have_holes_rims_and_a_single_flood_per_panel() {
    let strip = crate::aircraft::highlands_runway();
    let [x, z] = strip.center_m();
    let mut camera = Camera::fixture();
    camera.position = DVec3::new(x, strip.height_m() + 1.65, z);
    camera.pitch = 0.;
    camera.yaw = std::f32::consts::FRAC_PI_2;
    let layout = Layout::at(strip, camera).unwrap();
    let row = bay().unwrap();
    assert_eq!(row.voxels().len() * 8, STANDING);
    assert_eq!(kg(STANDING + LOOSE), 60_675.);
    let contains = |p| {
        row.voxels()
            .binary_search_by_key(&offset(Cell::default(), p), |&(c, _)| c)
            .is_ok()
    };
    for i in STATIONS {
        for y in 140..144 {
            assert!(!contains(IVec3::new(i - 4, y, 0)));
            assert!(contains(IVec3::new(i - 3, y, 0)));
            assert!(!contains(IVec3::new(i + 8, y, 0)));
        }
        for y in 144..256 {
            assert!(contains(IVec3::new(i, y, 0)));
        }
    }
    let expected = Audit::new(layout, &row).unwrap().report();
    assert_eq!(expected["expected_direct"], 69_070);
    assert_eq!(expected["expected_released"], 64_418);
    assert_eq!(expected["expected_standing"], 280_208);
}

#[test]
#[ignore = "Full native Earth hangar, run via the Earth physics-load evaluation"]
fn earth_hangar_parked_da62_sleeps_bores_and_releases_each_panel_once() {
    use crate::{aircraft::Aircraft, aircraft_model::ModelKind};
    let strip = crate::aircraft::surface_runway(44, [0., 0.]).unwrap();
    let mut world = frontier_habitat::airfield(44, strip);
    let mut camera = Camera::fixture();
    let mut plane = Aircraft::park_on_runway(&world, &mut camera, strip, ModelKind::Da62).unwrap();
    plane.enable_damage();
    let (parked, _) = plane.step_out(&world, camera).unwrap();
    let mut aircraft = (plane, parked);
    let mut wreckage = destruction::Scene::default();
    let mut mining = Mining::new(false);
    mining
        .setup_hangar(&mut world, &mut camera, parked, true)
        .unwrap();
    assert_eq!(
        world
            .terrain_edits()
            .filter(|&(_, m)| m == Material::Wood)
            .count(),
        STANDING
    );
    assert_eq!(
        mining
            .detached
            .iter()
            .map(FallingBody::native_cells)
            .sum::<usize>(),
        LOOSE
    );
    assert_eq!(mining.hangar_center().unwrap().y, strip.height_m());
    // Verify the actual open-door hull clears the posts and every roof
    // piece, including between bays, in the surveyed runway orientation.
    let layout = mining.hangar.as_ref().unwrap().layout;
    let reach = crate::shared_world::Reach::near(parked.position, None, Some(&aircraft));
    let clear = |low, high| {
        let a = center(layout.at_local(low));
        let b = center(layout.at_local(high));
        !reach.overlaps_box((a + b) * 0.5, ((a - b).abs() + voxel_size()).as_vec3())
    };
    for x in [-128, 120] {
        assert!(clear(IVec3::new(x, 0, -60), IVec3::new(x + 7, 255, 59)));
    }
    assert!(clear(IVec3::new(-128, 140, -63), IVec3::new(127, 263, 63)));
    let mut flight = FlightScene {
        parked: Some(&mut aircraft),
        pilot: None,
        wreckage: &mut wreckage,
    };
    for frame in 0..=FRAME + 240 {
        mining.hangar_frame(&mut world, frame, Some(&mut flight)).unwrap();
        if frame == FRAME {
            // The replay barrier sees the whole transfer before either
            // the aircraft or the released panels advance this frame.
            let trial = mining.hangar.as_ref().unwrap();
            assert_eq!(trial.first_release, Some(FRAME));
            assert_eq!(trial.release_frame, Some(FRAME));
            assert!(trial.release_ms.is_some() && trial.audit.finished());
            assert_eq!(trial.audit.report()["bores_in_flight"], 0);
        }
        if let Some(at) = mining.hangar.as_ref().unwrap().release_frame {
            if frame >= at + 30 {
                break;
            }
        }
        mining.advance(&mut world, camera, false, 1. / 60.);
        // This is a CPU conformance test. Make the ownership handoff
        // observable without introducing a wall-clock deadline.
        if !mining.support.cutting && mining.support.active() {
            mining.finish_pending(&mut world).unwrap();
        }
    }
    let trial = mining.hangar.as_ref().unwrap();
    let result = trial.report();
    eprintln!("{result}");
    assert_eq!(result["sleeping_at_charge"], 64);
    assert_eq!(result["blocks_woken"], 64);
    assert_eq!(result["direct"], 69_070);
    assert_eq!(mining.last_blast.json()["materials"]["Wood"]["removed"], 69_070);
    let audit = &result["audit"];
    assert_eq!(audit["unique_standing_transfer"], true);
    assert_eq!(audit["panels_released"], 64);
    assert_eq!(audit["bores_at_rest"], 64);
    assert_eq!(audit["bores_at_release"], 64);
    assert_eq!(audit["bores_in_flight"], 64);
}
