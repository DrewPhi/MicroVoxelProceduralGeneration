//! A deterministic last hit on an actual seeded tree. The preparatory notch
//! leaves one occupied connection, then production hand input finishes the cut.
use super::*;
use crate::{mesh, mining::Mining, settings::VisualSettings, Gpu};
use frontier_world::{module_flora, FbmParams, FbmRecipe, FbmTerrain};
use std::{
    path::Path,
    time::{Duration, Instant},
};

fn capture_gpu(world: &World, camera: Camera, size: [u32; 2]) -> Gpu {
    let instance = wgpu::Instance::new(&wgpu::InstanceDescriptor {
        backends: wgpu::Backends::VULKAN,
        ..Default::default()
    });
    let mesh = mesh::Mesh {
        vertices: Vec::new(),
        indices: Vec::new(),
        origin: Cell::default(),
        exposed_native_faces: 0,
    };
    let mut gpu = pollster::block_on(Gpu::new(
        &instance,
        None,
        Some(wgpu::TextureFormat::Rgba8UnormSrgb),
        &mesh,
        1,
        false,
        false,
    ))
    .unwrap();
    gpu.configure_visuals(
        world,
        &VisualSettings {
            view_distance: camera.far,
            beauty: true,
            terrain_shadows: true,
            native_lattice: true,
            native_detail: true,
            module_flora: true,
            vegetation: true,
            msaa: 1,
            ..Default::default()
        },
    );
    gpu.medium_ground_height = world.height_m(camera.position.x, camera.position.z) as f32;
    gpu.init_rolling_primed(world, camera, None, size).unwrap();
    gpu
}

fn capture(
    gpu: &mut Gpu,
    dir: &Path,
    name: &str,
    world: &World,
    camera: Camera,
    mining: Option<&Mining>,
) {
    gpu.update_rolling(world, camera).unwrap();
    let upload = Instant::now();
    gpu.update_mining(mining, camera, 640. / 360., false, Instant::now());
    gpu.queue.submit([]);
    gpu.device.poll(wgpu::Maintain::Wait);
    if name == "release" {
        eprintln!(
            "first detached GPU allocation, pipeline creation and synchronized upload {:.2} ms",
            upload.elapsed().as_secs_f64() * 1000.
        );
    }

    gpu.capture_frame(
        world,
        &camera,
        &dir.join(format!("{name}.png")),
        640,
        360,
        false,
    )
    .unwrap();
    if matches!(name, "falling" | "resting") {
        let receiver = &gpu.rolling.as_ref().unwrap().woodland_shadow().receiver;
        let samples =
            gpu.mining_display
                .as_ref()
                .unwrap()
                .shadow_samples(&gpu.device, &gpu.queue, receiver);
        eprintln!(
            "{name} native shadow contributes {samples} depth texels over standing-only canopy"
        );
        assert!(
            samples > 4,
            "detached native geometry should cast a measurable directional shadow"
        );
    }
}

// Render a close-up in three states. Rays lost when the standing tree is
// removed identify its actual silhouette, including gaps between branches.
fn verify_release(
    gpu: &mut Gpu,
    dir: &Path,
    standing: &World,
    cut: &World,
    mining: &Mining,
    camera: Camera,
    last: Cell,
) {
    let focus = DVec3::from_array(last.center_m()) + DVec3::Y * 1.5;
    let direction = (DVec3::from_array(last.center_m()) - camera.position) * DVec3::new(1., 0., 1.);
    let mut close = camera;
    let eye = focus - direction.normalize() * 4.5;
    close.set_explicit_pose(Some(eye.to_array()), Some(focus.to_array()));
    close.fov_y = 56.;
    close.far = 64.;
    let sample = |gpu: &mut Gpu, world: &World, parts: Option<&Mining>, name: &str| {
        gpu.update_rolling(world, close).unwrap();
        gpu.update_mining(parts, close, 1., false, Instant::now());
        let path = dir.join(format!("near-{name}.png"));
        gpu.capture_frame(world, &close, &path, 96, 96, true)
            .unwrap();
        let data = std::fs::read(path.with_extension("depth.f32")).unwrap();
        let colors = std::fs::read(path.with_extension("linear_rgb.f32")).unwrap();
        let depth: Vec<_> = data
            .chunks_exact(4)
            .map(|p| f32::from_le_bytes(p.try_into().unwrap()))
            .collect();
        let color: Vec<_> = colors
            .chunks_exact(4)
            .map(|p| f32::from_le_bytes(p.try_into().unwrap()))
            .collect();
        (depth, color)
    };
    let (base, colors) = sample(gpu, standing, None, "standing");
    let (gone, _) = sample(gpu, cut, None, "removed");
    let (release, new_colors) = sample(gpu, cut, Some(mining), "release");
    let mut silhouette = 0usize;
    let mut matched = 0usize;
    let mut delta = 0.;
    for i in 0..base.len() {
        // At the 4.5 m trunk distance, this is over ten centimeters of separation.
        if gone[i] - base[i] > 0.00017 {
            silhouette += 1;
            if (base[i] - release[i]).abs() < 0.000025 {
                matched += 1;
                delta += (0..3)
                    .map(|c| (colors[i * 3 + c] - new_colors[i * 3 + c]).abs())
                    .sum::<f32>();
            }
        }
    }
    eprintln!("near native release: {matched}/{silhouette} freed pixels match standing depth, mean absolute linear RGB change {:.5}",delta/(matched.max(1)*3) as f32);
    assert!(silhouette > 100, "too few visible native trunk pixels");
    assert!(
        matched * 100 >= silhouette * 97,
        "release geometry must cover the standing trunk"
    );
}

// Start near the previously filmed grove, but derive roots, height, rotation,
// ecology and accessibility from the current canonical terrain.
fn find_seeded_stance(
    source: &World,
    terrain: &FbmTerrain,
) -> Option<(World, PlantRecord, Cell, Camera)> {
    const SITE: i64 = module_flora::SITE_CELLS;
    let sites = |x: i64, z: i64| {
        module_flora::nearby_plants(
            terrain,
            Cell {
                x: x * SITE + SITE / 2,
                y: 0,
                z: z * SITE + SITE / 2,
            },
        )
        .filter(move |(_, r)| r.root.x.div_euclid(SITE) == x && r.root.z.div_euclid(SITE) == z)
    };
    let mut candidates = Vec::new();
    for x in -51..=-18 {
        for z in -43..=-9 {
            for (kind, record) in sites(x, z).filter(|(k, _)| *k == 10) {
                let mut clearance = i64::MAX;
                for nx in x - 3..=x + 3 {
                    for nz in z - 3..=z + 3 {
                        for (_, other) in sites(nx, nz).filter(|(k, r)| {
                            module_flora::is_mature_tree(*k) && r.root != record.root
                        }) {
                            clearance = clearance.min(
                                (record.root.x - other.root.x).pow(2)
                                    + (record.root.z - other.root.z).pow(2),
                            );
                        }
                    }
                }
                if clearance >= 205 * 205 {
                    candidates.push((std::cmp::Reverse(clearance), kind, record));
                }
            }
        }
    }
    candidates.sort_by_key(|(distance, _, r)| (*distance, r.root));
    for (_, kind, record) in candidates {
        let model = &module_flora::templates()[kind];
        let mut section: Vec<_> = model
            .voxels
            .iter()
            .filter(|v| v.cell.y == 38 && v.material == Material::Wood)
            .map(|v| v.cell)
            .collect();
        let Some(at) = section.iter().position(|&c| {
            [-1, 1].into_iter().all(|dy| {
                model
                    .voxel(Cell { y: c.y + dy, ..c })
                    .is_some_and(|v| v.material == Material::Wood)
            })
        }) else {
            continue;
        };
        let last = record.world_cell(section.swap_remove(at));
        if source.blocking_material(last) != Material::Wood {
            continue;
        }
        let notch: Vec<_> = section.iter().map(|&p| record.world_cell(p)).collect();
        let mut world = source.clone();
        world.set_batch(notch.iter().map(|&c| (c, Material::Air)));
        if !world.detach_unsupported_voxels(&notch).is_empty() {
            continue;
        }
        let target = DVec3::from_array(last.center_m());
        for i in 0..16 {
            let angle = f64::from(i) * std::f64::consts::TAU / 16.;
            let foot = target + DVec3::new(angle.cos(), 0., angle.sin()) * 1.28;
            let h = |x: f64, z: f64| {
                let c = Cell::from_meters([x, 0., z]);
                world.column(c.x, c.z).ground_height_cells() as f64 * voxel_size()
            };
            let floor = [-0.22, 0., 0.22]
                .into_iter()
                .flat_map(|dx| [-0.22, 0., 0.22].map(move |dz| h(foot.x + dx, foot.z + dz)))
                .fold(f64::NEG_INFINITY, f64::max);
            let eye = DVec3::new(foot.x, floor + crate::walking::EYE_HEIGHT, foot.z);
            if eye.distance(target) > 1.8 {
                continue;
            }
            let feet = Cell::from_meters([foot.x - 0.22, floor + 0.002, foot.z - 0.22]);
            let head = Cell::from_meters([foot.x + 0.22, floor + 1.75, foot.z + 0.22]);
            if (feet.x..=head.x).any(|x| {
                (feet.z..=head.z).any(|z| {
                    (feet.y..=head.y)
                        .any(|y| world.blocking_material(Cell { x, y, z }).is_blocking())
                })
            }) {
                continue;
            }
            let mut camera = Camera::fixture();
            camera.set_explicit_pose(Some(eye.to_array()), Some(target.to_array()));
            let hit = frontier_world::raycast_solid(
                &world,
                eye.to_array(),
                camera.direction().as_dvec3().to_array(),
                1.85,
            );
            if hit.is_some_and(|p| p.cell == last) {
                return Some((world, record, last, camera));
            }
        }
    }
    None
}

#[test]
#[ignore = "real mature tree mining replay; set FRONTIER_FALL_CAPTURE_DIR for Vulkan captures"]
fn native_tree_last_hand_strike_falls_and_rests() {
    let seed = 6401777571733596131;
    let terrain = FbmTerrain::new(
        seed,
        FbmParams {
            recipe: FbmRecipe::Eroded,
            ..Default::default()
        },
    )
    .unwrap()
    .with_native_detail();
    let original = World::from_fbm_terrain(terrain.clone())
        .with_vegetation()
        .with_module_flora(true);
    let (mut world, record, last, camera) = find_seeded_stance(&original, &terrain)
        .expect("isolated native alder with an unobstructed standing hand strike");
    let standing = world.clone();

    let mut mining = Mining::new(false);
    let now = Instant::now();
    mining.press(now);
    mining.release(&mut world, camera, now + Duration::from_millis(700));
    let cut_ms = now.elapsed().as_secs_f64() * 1000.;
    while mining.support.active() {
        assert!(now.elapsed() < Duration::from_secs(15));
        mining.support.poll(&mut world, &mut mining.detached);
        std::thread::yield_now();
    }
    assert!(
        !mining.detached.is_empty(),
        "a full bare-hand strike must sever the last native connection"
    );
    // A fracture can replace the original slot with a tiny chip. Track
    // the mass-bearing trunk throughout, including after publication.
    let trunk = |mining: &Mining| mining.detached.iter().enumerate()
        .max_by(|(_, a), (_, b)| a.mass.total_cmp(&b.mass)).unwrap().0;
    let mut i = trunk(&mining);
    let tree = &mining.detached[i];
    let start = tree.center;
    let tilt_direction = tree.direction;
    let aim = start + (tilt_direction * (tree.center_local.y * 0.3)).as_dvec3();
    let eye = aim + (Vec3::Y.cross(tree.direction) * 23. + Vec3::Y * 4.).as_dvec3();
    let mut observer = Camera {
        fov_y: 54.,
        far: 64.,
        ..camera
    };
    observer.set_explicit_pose(Some(eye.to_array()), Some(aim.to_array()));
    let output = std::env::var_os("FRONTIER_FALL_CAPTURE_DIR").map(std::path::PathBuf::from);
    let mut gpu = output.as_ref().map(|d| {
        std::fs::create_dir_all(d).unwrap();
        let mut gpu = capture_gpu(&standing, observer, [640, 360]);
        capture(&mut gpu, d, "standing", &standing, observer, None);
        capture(&mut gpu, d, "release", &world, observer, Some(&mining));
        verify_release(&mut gpu, d, &standing, &world, &mining, camera, last);
        gpu
    });
    // Save individual frames only on an explicit request. Their clock is the
    // same fixed 90 Hz physics clock as the four diagnostic views.
    let motion = output
        .as_ref()
        .filter(|_| std::env::var_os("FRONTIER_FALL_CAPTURE_FRAMES").is_some_and(|v| v == "1"))
        .map(|base| {
            let dir = base.join("motion");
            std::fs::create_dir_all(&dir).unwrap();
            for n in 0..5 {
                std::fs::copy(
                    base.join("standing.png"),
                    dir.join(format!("frame-{n:04}.png")),
                )
                .unwrap();
            }
            std::fs::copy(base.join("release.png"), dir.join("frame-0005.png")).unwrap();
            dir
        });
    let mut time = 0.;
    let mut middle = false;
    let mut physics_ms = 0.;
    let mut step_times = Vec::new();
    for tick in 1..=1800 {
        let frame = Instant::now();
        mining.advance(&mut world, camera, false, STEP);
        // Match the fixed replay path. Wall-clock fracture worker completion
        // must not pick which simulated tick first sees the separated limbs.
        if mining.pending() {
            mining.finish_pending(&mut world).unwrap();
        }
        let elapsed = frame.elapsed().as_secs_f64() * 1000.;
        physics_ms += elapsed;
        step_times.push(elapsed);
        time += STEP;
        i = trunk(&mining);
        let tree = &mining.detached[i];
        if let (Some(g), Some(dir)) = (&mut gpu, &motion) {
            let frame = tick * 12 / 90;
            if frame > (tick - 1) * 12 / 90 {
                capture(
                    g,
                    dir,
                    &format!("frame-{:04}", 5 + frame),
                    &world,
                    observer,
                    Some(&mining),
                );
            }
        }
        if tree.tilt() > 0.55 && !middle {
            eprintln!("native tree reached 32 degrees at {time:.3} s");
            if let (Some(g), Some(d)) = (&mut gpu, &output) {
                capture(g, d, "falling", &world, observer, Some(&mining));
            }
            middle = true;
        }
        if tree.resting {
            break;
        }
    }
    let body = &mining.detached[i];
    step_times.sort_by(f64::total_cmp);
    let samples = step_times.len();
    let packed_bytes =
        body.grids.cells.len() * 4 + body.grids.grid.len() * size_of::<crate::pickaxe_demo::Grid>();
    let occupied = body.grids.cells.iter().filter(|&&word| word != 0).count();
    eprintln!("native cells {occupied}, {} blocks, {packed_bytes} bytes packed GPU data (same CPU copy), {} boundary probes, {:.3} ms support search, {:.3} ms body preparation, physics p50/p95/max {:.3}/{:.3}/{:.3} ms at 90 Hz",body.grids.grid.len(),body.probes.len(),mining.support.times_ms[0],mining.support.times_ms[1],step_times[samples/2],step_times[samples*95/100],step_times[samples-1]);
    eprintln!("tree replay seed {seed} root {:?}, cut {:?}, mining eye {:?}, observer eye {:?}, target {:?}, cut {cut_ms:.1} ms, simulated {time:.3} s in {physics_ms:.1} ms, angle {:.3}, resting {}",record.root,last,camera.position,observer.position,aim,body.tilt(),body.resting);
    assert!(middle && body.center.y < start.y);
    assert!(body.resting);
    let supports: Vec<_> = body
        .anchors
        .iter()
        .map(|p| (p.cell, world.blocking_material(p.cell)))
        .collect();
    eprintln!("settled crown/trunk load-bearing native contacts: {supports:?}");
    assert!(supports.iter().all(|(_, material)| material.is_blocking()));
    if let (Some(g), Some(d)) = (&mut gpu, &output) {
        capture(g, d, "resting", &world, observer, Some(&mining));
        if let Some(dir) = &motion {
            let end = 6 + samples * 12 / 90;
            for n in end..end + 5 {
                std::fs::copy(d.join("resting.png"), dir.join(format!("frame-{n:04}.png")))
                    .unwrap();
            }
            eprintln!(
                "12 fps falling-body sequence: {} frames in {}",
                end + 5,
                dir.display()
            );
        }
    }
}

#[test]
#[ignore = "requires a native mature tree and the full in-game body solver"]
fn detached_alder_dropped_from_a_ledge_fractures_on_real_terrain() {
    let seed = 6401777571733596131;
    let terrain = FbmTerrain::new(
        seed,
        FbmParams {
            recipe: FbmRecipe::Eroded,
            ..Default::default()
        },
    )
    .unwrap()
    .with_native_detail();
    let standing = World::from_fbm_terrain(terrain.clone())
        .with_vegetation()
        .with_module_flora(true);
    let (mut world, _, last, camera) = find_seeded_stance(&standing, &terrain).unwrap();
    world.set(last, Material::Air);
    let pieces = world.detach_unsupported_voxels(&[last]);
    let mut mining = Mining::default();
    mining.ingest_detached(pieces, Vec3::ZERO, seed);
    assert_eq!(mining.detached.len(), 1);
    // Test the hard-impact case of the same native tree falling from an
    // undercut cliff. Gravity supplies all impact speed after release.
    mining.detached[0].center.y += 9.;
    let wood = |m: &Mining| {
        m.detached
            .iter()
            .flat_map(|b| b.grids.cells.iter())
            .filter(|&&v| v >> 24 == Material::Wood as u32)
            .count()
    };
    let start = wood(&mining);
    let mut times = Vec::new();
    for _ in 0..1400 {
        let frame = Instant::now();
        mining.advance(&mut world, camera, false, STEP);
        times.push(frame.elapsed().as_secs_f64() * 1000.);
        if mining.detached.len() >= 2 {
            break;
        }
    }
    mining.finish_pending(&mut world).unwrap();
    times.sort_by(f64::total_cmp);
    assert_eq!(wood(&mining), start);
    eprintln!("alder: {} kg of original wood and foliage in {} fragments; {} fixed substeps, CPU p95 {:.3} ms",
        mining.detached.iter().map(|b| b.mass).sum::<f32>(), mining.detached.len(),
        times.len(), times[times.len()*95/100]);
    assert!(
        mining.detached.len() > 1,
        "unassisted collision should release native fragments"
    );
}

/// Stress the production packer, inertia, rigid integrator and GPU draw
/// independently of world extraction. This starts after detachment. No large
/// edit map is synthesized and no fracture worker consumes impact events.
#[test]
#[ignore = "up to 1.7 GB of CPU words, optional Vulkan 720p replay"]
fn native_stone_slabs_after_release() {
    let terrain = FbmTerrain::new(
        19,
        FbmParams {
            recipe: FbmRecipe::Eroded,
            ..Default::default()
        },
    )
    .unwrap()
    .with_native_detail();
    let world = World::from_fbm_terrain(terrain)
        .with_vegetation()
        .with_module_flora(true);
    let dir = std::env::var_os("FRONTIER_SLAB_CAPTURE_DIR").map(std::path::PathBuf::from);
    let root = Cell {
        x: 30000,
        y: world.column(30000, -4000).ground_height_cells() + 1600,
        z: -4000,
    };
    for dims in [[80i64, 80, 80], [400, 400, 400], [1600, 800, 320]] {
        let start = Instant::now();
        let [sx, sy, sz] = dims;
        let count = (sx * sy * sz) as usize;
        let runs: Vec<_> = (0..sx)
            .flat_map(|x| {
                (0..sz).map(move |z| {
                    (
                        Cell {
                            x: root.x + x,
                            y: root.y,
                            z: root.z + z,
                        },
                        root.y + sy - 1,
                        Material::Stone,
                    )
                })
            })
            .collect();
        let voxels = runs.iter().flat_map(|&(p, top, material)| {
            (p.y..=top).map(move |y| PlantVoxel {
                cell: Cell { y, ..p },
                material,
                color: material.color(),
            })
        });
        let mut body = FallingBody::pack(
            root,
            None,
            count,
            voxels,
            Some(rock_runs::Input::World(&runs)),
            Vec3::ZERO,
            world.seed(),
            None,
        );
        let ms = start.elapsed().as_secs_f64() * 1000.;
        let packed = body.upload.as_ref().unwrap_or(&body.grids);
        if count >= rock_runs::MIN_CELLS {
            assert_eq!(body.grids.cells.len(), 4096);
        }
        if packed.grid.len() == 1 {
            assert_eq!(packed.cells.len(), 1);
            let (lo, [x, y, z, offset]) = packed.grid[0].block();
            assert_eq!(lo, IVec3::ZERO);
            assert_eq!([x as i64, y as i64, z as i64], dims);
            assert_eq!(offset, 0);
        } else {
            assert_eq!(packed.cells.len(), 4096);
            assert_eq!(packed.grid.len() * 4096, count);
        }
        let bytes =
            packed.cells.len() * 4 + packed.grid.len() * size_of::<crate::pickaxe_demo::Grid>();
        let mass = count as f64 * 2650. * voxel_size().powi(3);
        assert!((f64::from(body.mass) / mass - 1.).abs() < 1e-6);
        let expected = DVec3::from_array(root.center_m())
            + DVec3::new((sx - 1) as f64, (sy - 1) as f64, (sz - 1) as f64) * (0.5 * voxel_size());
        assert!(body.center.distance(expected) < 1e-5);
        let initial = body.center;
        body.angular = Vec3::new(0.11, -0.19, 0.14);
        let mut steps = Vec::new();
        for _ in 0..120 {
            let now = Instant::now();
            body.advance(&world, 1. / 120.);
            steps.push(now.elapsed().as_secs_f64() * 1000.);
        }
        assert!((initial.y - body.center.y - 4.9).abs() < 0.15);
        assert!(body.rotation.is_normalized());
        steps.sort_by(f64::total_cmp);
        eprintln!("{dims:?} cells={count} kg={mass} pack_ms={ms:.2} cpu_words={} upload_bytes={bytes} fixed_step_p50_p95_ms={:.4}/{:.4}",body.grids.cells.len(),steps[60],steps[114]);
        if sx < 1600 {
            continue;
        }
        let Some(dir) = dir.as_ref() else {
            continue;
        };
        std::fs::create_dir_all(dir).unwrap();
        let mut camera = Camera::fixture();
        camera.set_explicit_pose(
            Some((initial + DVec3::new(-71., 31., -123.)).to_array()),
            Some((initial - DVec3::Y * 13.).to_array()),
        );
        camera.fov_y = 60.;
        camera.far = 6000.;
        let mut gpu = capture_gpu(&world, camera, [1280, 720]);
        let mut mining = Mining::default();
        mining.detached.push(body);
        gpu.update_rolling(&world, camera).unwrap();
        let [w, h] = [1280, 720];
        let color = gpu.texture(w, h, false).create_view(&Default::default());
        let depth = gpu.texture(w, h, true).create_view(&Default::default());
        let mut frames = Vec::new();
        for i in 0..66 {
            let now = Instant::now();
            mining.detached[0].advance(&world, 1. / 60.);
            gpu.update_mining(
                Some(&mining),
                camera,
                w as f32 / h as f32,
                false,
                Instant::now(),
            );
            let mut encoder = gpu.device.create_command_encoder(&Default::default());
            gpu.draw(
                &mut encoder,
                &color,
                None,
                &depth,
                &camera,
                w,
                h,
                None,
                None,
            );
            gpu.queue.submit([encoder.finish()]);
            gpu.device.poll(wgpu::Maintain::Wait);
            if i >= 6 {
                frames.push(now.elapsed().as_secs_f64() * 1000.);
            }
            if i == 5 || i == 65 {
                // CPU reference rays begin from the same camera and pose,
                // independently of either GPU packing representation.
                let b = &mining.detached[0];
                let inverse = b.rotation.as_dquat().normalize().conjugate();
                let origin = inverse * (camera.position - b.center);
                let f = camera.direction().as_dvec3();
                let right = f.cross(camera.view_up().as_dvec3()).normalize();
                let up = right.cross(f).normalize();
                let scale = (f64::from(camera.fov_y).to_radians() * 0.5).tan();
                let half = DVec3::new(sx as f64, sy as f64, sz as f64) * (0.5 * voxel_size());
                let mut faces = Vec::with_capacity((w * h) as usize);
                for y in 0..h {
                    for x in 0..w {
                        let ndc_x = (2. * f64::from(x) + 1. - f64::from(w)) / f64::from(h);
                        let ndc_y = (f64::from(h) - 2. * f64::from(y) - 1.) / f64::from(h);
                        let d = inverse * (f + scale * (right * ndc_x + up * ndc_y));
                        let a = (-half - origin) / d;
                        let z = (half - origin) / d;
                        let near = a.min(z);
                        if near.max_element() > a.max(z).min_element() || near.max_element() < 0. {
                            faces.push(0u8);
                        } else {
                            let axis = if near.x >= near.y.max(near.z) {
                                0
                            } else if near.y >= near.z {
                                1
                            } else {
                                2
                            };
                            faces.push(1 + axis as u8 * 2 + u8::from(d[axis] < 0.));
                        }
                    }
                }
                std::fs::write(dir.join(format!("slab-{i}.faces")), faces).unwrap();
                gpu.capture_frame(
                    &world,
                    &camera,
                    &dir.join(format!("slab-{i}.png")),
                    w,
                    h,
                    false,
                )
                .unwrap();
            }
        }
        frames.sort_by(f64::total_cmp);
        eprintln!(
            "720p native 6km 60 synchronized frames, median/p95/max ms {:.3}/{:.3}/{:.3}",
            frames[30], frames[57], frames[59]
        );
    }
}
