//! A continuous run, distinct from the frozen excavation comparisons. The
//! script can choose an aim and controller inputs, never a hit or player pose.
use super::*;

const DT: f32 = 1. / 60.;
const HALF: i32 = 6;
const HEIGHT: i32 = 33;
const COLUMNS: usize = (2 * HALF * HEIGHT) as usize;

#[derive(Default)]
struct Progress {
    walk: WalkingCamera,
    frames: usize,
    blocked: usize,
    crouched: usize,
    gathered: usize,
    dropped: usize,
    queried_chips: usize,
}

impl Progress {
    fn tick(
        &mut self,
        w: &mut World,
        m: &mut Mining,
        camera: &mut Camera,
        velocity: f64,
        crouch: bool,
        target: Option<DVec3>,
    ) {
        let old = camera.position;
        let input = [0., velocity];
        let body = self.walk.physical_eye().map_or(old, DVec3::from_array);
        self.walk.water_input(None, crouch, [0.; 2]);
        // A clearing tick first looks down at the feet, then behind to
        // drop a gathered chip. Normal volume, reach and cooldown apply.
        let count = m.bag.pieces.len();
        if target.is_none() {
            camera.yaw = if count == 0 { 0. } else { std::f32::consts::PI };
            camera.pitch = if count == 0 {
                [-1.43, -1.55, -1.31, -1.49][(self.frames / 12) % 4]
            } else {
                -0.65
            };
        }
        m.salvage(
            w,
            *camera,
            target.is_none() && count == 0,
            target.is_none() && count > 0,
            DT,
        );
        self.gathered += usize::from(m.bag.pieces.len() > count);
        self.dropped += usize::from(m.bag.pieces.len() < count);
        m.prepare_foot_contact(body, input, DT, self.walk.crouch_offset());
        let jump = velocity.abs() > 0.5 && self.blocked % 36 == 6;
        let eye = self.walk.advance_presented_sampled(
            old.to_array(),
            input,
            jump,
            1. / 60.,
            false,
            |c| {
                self.queried_chips += usize::from(m.foot.cells.contains_key(&c));
                m.walking_material(c)
                    .unwrap_or_else(|| w.blocking_material(c))
            },
        );
        let moved = (eye[2] - old.z).abs();
        assert!(moved <= velocity.abs() / 60. + 1e-7 && (eye[0] - old.x).abs() < 1e-7);
        self.blocked = if moved < 1e-7 && velocity.abs() > 0.5 {
            self.blocked + 1
        } else {
            0
        };
        self.crouched += usize::from(self.walk.crouch_offset() > 0.);
        camera.position = DVec3::from_array(eye);
        if let Some(target) = target {
            camera.set_explicit_pose(Some(eye), Some(target.to_array()));
        }
        m.advance(w, *camera, true, DT);
        self.frames += 1;
    }
}

#[test]
#[ignore = "continuous mining and live rubble traversal, FRONTIER_PHYSICS_64=1"]
fn excavate_from_inside_a_live_tunnel() {
    excavate(1., 15 * 60);
}

#[test]
#[ignore = "ten traversed metres in one simulated hour with live debris, FRONTIER_PHYSICS_64=1"]
fn ten_metres_inside_a_live_tunnel_in_one_hour() {
    excavate(10., 60 * 60);
}

fn report_stall(run: &Progress, m: &Mining, w: &World, foot: DVec3, front: i32, misses: usize) {
    let toes = DVec3::from_array(run.walk.physical_eye().unwrap()) - DVec3::Y * EYE_HEIGHT;
    let h = 1.75 - run.walk.crouch_offset();
    let plane = toes + DVec3::Z * 0.225001;
    let lo = Cell::from_meters((plane + DVec3::new(-0.224999, 0.000001, 0.)).to_array());
    let hi = Cell::from_meters((plane + DVec3::new(0.224999, h - 0.000001, 0.)).to_array());
    let mut fixed = 0;
    let mut settled = 0;
    let mut loose = 0;
    for x in lo.x..=hi.x {
        for y in lo.y..=hi.y {
            let cell = Cell { x, y, z: lo.z };
            fixed += usize::from(w.blocking_material(cell).is_blocking());
            settled += usize::from(m.settled_material(cell).is_some());
            loose += usize::from(m.foot.cells.contains_key(&cell));
        }
    }
    eprintln!("live tunnel stalled at tick={} feet_m={:?} hull_height_m={h:.3} face_m={:.4} dry_streak={misses} leading_plane={lo:?}..{hi:?} terrain={fixed} rigid={settled} loose={loose}",run.frames,toes-foot,front as f64*voxel_size());
}

fn excavate(required: f64, seconds: usize) {
    if !crate::physics::enabled() {
        return;
    }
    let terrain = FbmTerrain::new(
        19,
        FbmParams {
            recipe: FbmRecipe::Eroded,
            ..Default::default()
        },
    )
    .unwrap()
    .with_native_detail();
    let mut w = World::from_fbm_terrain(terrain);
    let root = Cell {
        x: 30000,
        y: w.column(30000, -4000).ground_height_cells() - 96,
        z: -4000,
    };
    let edge = voxel_size();
    let foot = center(root) - DVec3::splat(edge * 0.5);
    w.set_batch((-12..12).flat_map(|x| {
        (-36..0).flat_map(move |z| {
            (0..37).map(move |y| (offset(root, IVec3::new(x, y, z)), Material::Air))
        })
    }));
    let mut camera = Camera {
        position: foot + DVec3::Y * EYE_HEIGHT - DVec3::Z * 1.28,
        ..Camera::fixture()
    };
    let mut run = Progress::default();
    let mut m = Mining::new(true);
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
    let initial = count(&m);
    let mut attempts = [0u32; COLUMNS];
    let (mut depth, mut swings, mut dry, mut misses) = (0, 0usize, 0usize, 0usize);
    let mut cut_from_inside = 0;
    let limit = (required / edge).ceil() as i32 + 48;
    let budget = seconds * 60;
    let mut next_stall_report = 60 * 60;
    let start = Instant::now();
    m.repeat(true);
    // Reserve enough time for a complete swing before beginning it.
    while run.frames + 100 <= budget {
        // Select exposed obstructions in the channel, allowing shoulder
        // clearance for a full swing. The actual strike can miss, glance
        // or hit the first occluding surface, as it can during play.
        let mut best = None;
        let mut front = limit;
        for x in -HALF..HALF {
            for y in 0..HEIGHT {
                let j = ((x + HALF) * HEIGHT + y) as usize;
                let Some(z) = (depth..limit).find(|&z| {
                    w.blocking_material(offset(root, IVec3::new(x, y, z)))
                        .is_blocking()
                }) else {
                    continue;
                };
                if (-4..4).contains(&x) && y < 28 {
                    front = front.min(z);
                }
                let priority = (z as u32 + attempts[j], attempts[j], (y - 14).abs(), x.abs());
                if best.is_none_or(|(old, _, _)| priority < old) {
                    best = Some((priority, j, IVec3::new(x, y, z)));
                }
            }
        }
        if front > depth {
            next_stall_report = run.frames + 60 * 60;
            attempts.fill(0);
        }
        depth = front;
        let Some((_, j, aim)) = best else { break };
        attempts[j] += 1;
        let mut target = center(offset(root, aim));
        if misses > 0 {
            target.x += edge * 0.32 * ((swings % 3) as f64 - 1.);
            target.y += edge * 0.32 * (((swings / 3) % 3) as f64 - 1.);
        }
        let reach = if misses == 0 {
            1.28
        } else {
            [1., 0.85, 1.42][misses % 3]
        };
        let goal = foot.z + depth as f64 * edge - reach;
        let mut windup = None;
        let before = m.mined;
        let mut blocked = 0;
        for _ in 0..100 {
            let delta = goal - camera.position.z;
            let velocity = if windup.is_some() {
                0.
            } else {
                (delta * 60.).clamp(-1.8, 1.8)
            };
            let crouch = blocked >= 4 || (misses >= 3 && misses % 3 == 0);
            run.tick(&mut w, &mut m, &mut camera, velocity, crouch, Some(target));
            blocked = blocked.max(run.blocked);
            if m.stroke.is_some() {
                windup.get_or_insert(camera.position.z - foot.z);
            } else if windup.is_some() {
                break;
            }
        }
        assert!(m.stroke.is_none());
        let at = windup.expect("repeat did not initiate a swing");
        swings += 1;
        if m.mined == before {
            dry += 1;
            misses += 1;
        } else {
            misses = 0;
            if at >= required && camera.position.z >= foot.z + required {
                cut_from_inside += m.mined - before;
                break;
            }
        }
        if run.frames >= next_stall_report {
            report_stall(&run, &m, &w, foot, depth, misses);
            next_stall_report = run.frames + 60 * 60;
        }
        if swings % 50 == 0 || misses == 10 {
            eprintln!("live tunnel frames={} swings={swings} dry={dry} depth={depth} body={:?} mined={} chips={} gathered={} dropped={} pushes={}",run.frames,camera.position-foot,m.mined,m.fractures.len(),run.gathered,run.dropped,m.foot.impulses);
        }
        // If a blocked approach prevented the next swing stance, clear
        // visible pieces one at a time without advancing any remote actor.
        if blocked >= 8 && goal - camera.position.z > 0.08 {
            m.repeat(false);
            let previous = run.dropped;
            for _ in 0..72.min(budget - run.frames) {
                run.tick(&mut w, &mut m, &mut camera, 0., true, None);
                if run.dropped > previous {
                    break;
                }
            }
            m.repeat(true);
        }
    }
    m.repeat(false);
    m.finish_pending(&mut w).unwrap();
    let walked = camera.position.z - foot.z;
    if cut_from_inside == 0 {
        report_stall(&run, &m, &w, foot, depth, misses);
    }
    assert!(run.frames <= budget);
    eprintln!("live tunnel walked_m={walked:.4} cut_from_inside={cut_from_inside} simulated_s={:.2} swings={swings} dry={dry} mined={} chips={} pushes={} push_j={:.3} contact_queries={} crouch_frames={} collected={} dropped={} tool={}/{initial} wall_s={:.2}",run.frames as f64/60.,m.mined,m.fractures.len(),m.foot.impulses,m.foot.supplied_j,run.queried_chips,run.crouched,run.gathered,run.dropped,count(&m),start.elapsed().as_secs_f64());
    m.ledger.check(&m);
    eprintln!(
        "live tunnel mechanics follow_drive_j={:.3} pry_attempts={} tip_contacts={} seats={} sweeps={} strokes={} detached_cells={} pry_work_j={:.3}",
        m.ledger.follow_drive_j, m.ledger.pry_attempts, m.ledger.pry_tip_contacts, m.ledger.pry_seated, m.ledger.pry_sweeps,
        m.ledger.pry_contacts, m.ledger.pry_terrain_cells, m.ledger.pry_j,
    );
    assert!(m.bag.valid());
    assert_eq!(run.gathered, run.dropped + m.bag.pieces.len());
    assert_eq!(count(&m), initial);
    assert!(run.queried_chips > 0 && m.foot.impulses > 0);
    assert!(
        walked >= required && cut_from_inside > 0,
        "must keep excavating {required} m inside the entrance within {seconds} s"
    );
}
