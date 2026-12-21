//! Playable checkpoint. Canonical edits create the rock. No test-side body
//! insertion, velocity assignment, pose correction or synthetic contacts.
use super::*;
use crate::{
    falling_body::FallingBody,
    play_water::Interactions,
    walking::{WalkingCamera, EYE_HEIGHT},
};

const SEED: u64 = 17;
const DT: f32 = 1. / 60.;

fn only(m: &Mining) -> &FallingBody {
    assert_eq!(m.detached.len(), 1);
    &m.detached[0]
}

fn label(m: &Mining) -> Vec<u8> {
    let mut bytes = Vec::new();
    m.labels.write(&mut bytes, &m.detached);
    assert!(
        !bytes.is_empty(),
        "inspection did not assign a persistent number"
    );
    bytes
}

// Measure inverse mass using the actual rigid contact solver at the COM.
// A matching HUD string would not detect a change to collision inertia.
fn mass(body: &FallingBody) -> f64 {
    let (p, _) = body.world_pose();
    let kg = f64::from(body.pick_response(p, Vec3::Z).z).recip();
    let expected = frontier_world::mechanics::density(Material::Stone)
        * voxel_size().powi(3)
        * body.native_cells() as f64;
    assert!((kg - expected).abs() < expected * 1e-6);
    kg
}

fn same_state(a: &Mining, b: &Mining) {
    let left = only(a);
    let right = only(b);
    assert_eq!(left.world_pose(), right.world_pose());
    assert_eq!(left.sleeping(), right.sleeping());
    let (p, _) = left.world_pose();
    // Non-collinear samples constrain all three spin components too.
    for offset in [DVec3::ZERO, DVec3::X, DVec3::Y] {
        assert_eq!(
            left.world_velocity(p + offset),
            right.world_velocity(p + offset)
        );
    }
}

fn reload(world: &mut World, m: &mut Mining) -> (World, Mining) {
    m.finish_pending(world).unwrap();
    let bytes = session::encode(world, m, &mut Interactions::default()).unwrap();
    let (w, after, _) = session::load(World::new(SEED), false, vec![], Some(&bytes)).unwrap();
    assert_ne!(only(m).id, only(&after).id, "runtime handles must be fresh");
    // Compare before issuing a second inspection. Otherwise a missing label
    // record could silently allocate the same first number.
    assert_eq!(label(m), label(&after));
    assert_eq!(mass(only(m)), mass(only(&after)));
    same_state(m, &after);
    (w, after)
}

fn cross(world: &World, m: &Mining, crest: f64) -> usize {
    let (p, _) = only(m).world_pose();
    let mut visits = 0;
    let mut peak = 0_f64;
    let mut walker = WalkingCamera::default();
    // On a stair the support height depends on the footprint of the
    // walking hull. Let the controller find the floor on the approach.
    let mut eye = [p.x - 0.75, crest + EYE_HEIGHT, p.z];
    for _ in 0..60 {
        eye = walker.advance_presented_sampled(eye, [0.; 2], false, 1. / 60., false, |c| {
            world.blocking_material(c)
        });
    }
    let floor = eye[1] - EYE_HEIGHT;
    for _ in 0..60 {
        eye = walker.advance_presented_sampled(eye, [1.5, 0.], false, 1. / 60., false, |c| {
            if let Some(material) = m.walking_material(c) {
                assert_eq!(material, Material::Stone);
                visits += 1;
                material
            } else {
                world.blocking_material(c)
            }
        });
        peak = peak.max(eye[1] - EYE_HEIGHT - floor);
    }
    assert!(
        visits > 0 && peak >= voxel_size() - 1e-6,
        "no step onto settled rock: {visits} samples, rise {peak}"
    );
    assert!(
        eye[0] > p.x + 0.65 && (eye[1] - EYE_HEIGHT - floor).abs() < 1e-5,
        "walker did not step off: {eye:?}"
    );
    visits
}

#[test]
fn mine_inspect_push_down_slope_walk_over_and_resume() {
    exercise(1, 1);
}

#[test]
fn mine_push_and_resume_a_multicell_boulder() {
    exercise(3, 2);
}

fn exercise(width: i32, height: i32) {
    let cells = (width * width * height) as usize;
    let mut w = World::new(SEED);
    let mut m = Mining::new(false);
    let root = Cell {
        x: 0,
        y: 1200,
        z: 0,
    };
    let cell = |x, y, z| offset(root, IVec3::new(x, y, z));
    let edge = voxel_size();
    let crest = center(root).y - edge * 0.5;
    let mut terrain = Vec::new();
    // A taller block needs a clear view over the crest after it tips.
    // Raise the actual standing platform to keep subsequent taps in sight.
    let platform = if cells == 1 { -27 } else { -20 };
    // Anchor the platform to natural ground, with a standing shelf on the
    // near side and a descending four-riser ramp to the landing on the far side.
    let ground = w.column(root.x, root.z).ground_height_cells();
    for y in ground - 1..root.y - 5 {
        terrain.push((Cell { y, ..root }, Material::Stone));
    }
    for x in -20..=20 {
        for z in -32..0 {
            terrain.push((cell(x, platform, z), Material::Stone));
        }
        for z in 0..=64 {
            let fall = (z - (width - 1)).clamp(0, 4);
            for y in -5..=-1 - fall {
                terrain.push((cell(x, y, z), Material::Stone));
            }
        }
    }
    // Two-cell horizontal saw kerf directly under the native block.
    for z in 0..width {
        for x in -(width / 2)..=width / 2 {
            for y in 0..2 + height {
                terrain.push((cell(x, y, z), Material::Stone));
            }
        }
    }
    w.set_batch(terrain);
    let eye = DVec3::new(
        center(root).x,
        crest + f64::from(platform + 1) * edge + EYE_HEIGHT,
        center(root).z - 1.2,
    );
    let mut camera = Camera::fixture();
    camera.set_explicit_pose(Some(eye.to_array()), Some(root.center_m()));
    assert_eq!(
        m.quarry_cut(&mut w, camera, false),
        (2 * width * width) as usize
    );
    m.finish_pending(&mut w).unwrap();
    assert_eq!(w.blocking_material(cell(0, 2, 0)), Material::Air);
    assert_eq!(only(&m).native_cells(), cells);
    let start = only(&m).world_pose().0;
    for _ in 0..120 {
        m.advance(&mut w, camera, false, DT);
        if only(&m).sleeping() {
            break;
        }
    }
    let top = only(&m).world_pose().0;
    assert!(only(&m).sleeping() && start.y - top.y > edge);
    let original_id = only(&m).id;
    let kg = mass(only(&m));
    camera.set_explicit_pose(Some(eye.to_array()), Some(top.to_array()));
    m.inspect_target(&w, camera);
    assert_eq!(m.aim.and_then(|a| a.body), Some(original_id));
    let initial_label = label(&m);

    // A quick bare-hand tap through the same ray, charge and release path
    // as play. A resting stone must wake and move away from the player.
    let now = Instant::now();
    let hold = std::time::Duration::from_millis(if cells == 1 { 0 } else { 150 });
    m.press(now);
    m.release(&mut w, camera, now + hold);
    assert_eq!(m.impacts, 2);
    assert!(!only(&m).sleeping());
    let launch = only(&m).world_velocity(top);
    assert!(launch.z > 0., "strike failed to move the stone downhill");
    m.advance(&mut w, camera, false, DT);
    assert!(!only(&m).sleeping());
    let (mut resumed_world, mut resumed) = reload(&mut w, &mut m);
    let mut frames = 0;
    let mut taps = 1;
    // The pebble should clear the entire ramp. The larger stone can
    // wedge against a stair, but must cross the lip and lower its center
    // by at least one full riser while retaining all eighteen voxels.
    let descended = |p: DVec3| {
        if cells == 1 {
            p.z - top.z > 8. * edge && top.y - p.y > 3. * edge
        } else {
            p.z - top.z > 2. * edge && top.y - p.y > edge
        }
    };
    let mut earliest = 20;
    // Replay subsequent taps in both worlds, waiting for rest and at
    // least a third of a second between contacts. Neither solver gets
    // externally supplied motion, poses, or preselected collision cells.
    for _ in 0..600 {
        if only(&m).sleeping() {
            let p = only(&m).world_pose().0;
            if cells == 1 || descended(p) || taps >= 8 {
                break;
            }
            if frames >= earliest {
                camera.set_explicit_pose(Some(eye.to_array()), Some(p.to_array()));
                let press = now + std::time::Duration::from_secs_f64((frames + 1) as f64 / 60.);
                for (world, state) in [(&mut w, &mut m), (&mut resumed_world, &mut resumed)] {
                    state.aim_at(world, camera);
                    assert_eq!(state.aim.and_then(|a| a.body), Some(only(state).id));
                    state.press(press);
                    state.release(world, camera, press + hold);
                }
                taps += 1;
                earliest = frames + 20;
            }
        }
        m.advance(&mut w, camera, false, DT);
        resumed.advance(&mut resumed_world, camera, false, DT);
        same_state(&m, &resumed);
        frames += 1;
    }
    let end = only(&m).world_pose().0;
    assert!(only(&m).sleeping(), "stone did not settle: {end:?}");
    assert!(
        descended(end),
        "stone did not descend after {taps} contacts: {top:?} -> {end:?}"
    );
    assert_eq!(only(&m).native_cells(), cells);
    assert_eq!(original_id, only(&m).id);
    assert_eq!(kg, mass(only(&m)));
    let visits = cross(&w, &m, crest);
    let (loaded_world, mut loaded) = reload(&mut w, &mut m);
    assert_eq!(label(&loaded), initial_label);
    assert_eq!(cross(&loaded_world, &loaded, crest), visits);
    let loaded_id = only(&loaded).id;
    assert_eq!(loaded.labels.inspect(loaded_id, &loaded.detached), Some(1));
    assert_eq!(label(&loaded), initial_label);
    eprintln!("mined stone cells={cells} taps={taps} label=1 mass_kg={kg:.6} launch_mps={launch:?} displacement_m={:?} matched_frames={frames} walk_samples={visits}",end-top);
}
