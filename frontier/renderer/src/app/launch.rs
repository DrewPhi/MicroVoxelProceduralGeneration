//! Compose the application, start playback or capture and deliver reports.
use super::*;

fn capture_pose(
    camera: &mut Camera,
    world: &World,
    route: frontier_runtime::routes::Route,
    speed: f64,
    time: Option<f64>,
    hybrid: bool,
) {
    if let Some(time) = time {
        let pose = route.pose_at(
            time,
            camera.position.to_array(),
            camera.yaw as f64,
            camera.pitch as f64,
            speed,
        );
        camera.position = DVec3::from_array(pose.position);
        camera.yaw = pose.yaw as f32;
        camera.pitch = pose.pitch as f32;
        camera.roll = pose.roll as f32;
        if !world.is_empty_source() {
            camera.position.y = camera.position.y.max(
                world.height_m(camera.position.x, camera.position.z) + if hybrid { 1.7 } else { 10. },
            );
        }
    }
}

/// Runs the interactive fixture or captures it without a window using `--capture PATH`.
/// Camera movement never rebuilds geometry; edits rebuild on one bounded background worker.
pub fn run() -> Result<()> {
    let mut startup = std::env::args_os().skip(1);
    let first = startup.next();
    let packaged = std::env::current_exe()?.file_stem().is_some_and(|stem|
        stem.to_string_lossy().to_ascii_lowercase().starts_with("microvoxel"));
    match first.as_deref().and_then(|v|v.to_str()) {
        Some("--launcher") => return desktop::run(),
        Some("--launcher-check") => return desktop::check(),
        Some("--launcher-capture") => return desktop::capture(startup.next().ok_or("Missing capture directory")?.into()),
        None if packaged && first.is_none() => return desktop::run(),
        Some(arg) if packaged && arg.starts_with("-psn_") => return desktop::run(),
        _ => {}
    }
    mining::configure_bomb_strength()?;
    let mut args = std::env::args().skip(1);
    match args.next().as_deref() {
        #[cfg(feature="worktree-shaders")]
        Some("--unified") => return unified::run(args),
        Some("--model-preview") => return model_preview::run(args),
        Some("--pickaxe-demo") => return pickaxe_demo::run(args),
        _ => {}
    }
    appearance_method::initialize_application();
    let Some(options::Options {
        live_water: live_water_enabled,
        discrete_water,
        procedural_water,
        moving_water,
        water_river_rate,
        player_edit: player_edit_enabled,
        red_pickaxe,
        hand,
        inventory_capacity,
        water_active_radius,
        water_history_cells,
        water_save,
        water_demo,
        atmosphere: atmosphere_option,
        visual,
        render_scale,
        capture,
        capture_on_exit,
        rolling_terrain,
        flight_aircraft,
        flight_chase,
        flight_parked,
        flight_altitude,
        flight_heading,
        flight_wind,
        world_weather: weather_config,
        airborne_radar,
        flight_walkup,
        rolling_walk_frames,
        formation_site,
        seconds,
        width,
        height,
        frame_limit,
        scene,
        camera_preset,
        seed,
        start_xz,
        params,
        route,
        uncapped,
        warmup,
        report_path,
        route_step,
        route_speed,
        route_realtime,
        terrain_static,
        view_levels,
        page_spacing,
        msaa,
        capture_route_time,
        capture_coverage_shift,
        voxel_filter,
        renderer,
        surface_layout,
        teleport_test,
        edit_test,
        eye,
        target: explicit_target,
        fov_y,
        capture_linear,
        capture_far,
        pixel_error,
        capture_unresolved,
        adaptive_wait_quality,
        adaptive_cache_mib,
        adaptive_workers,
        adaptive_refinements,
        adaptive_direct_native,
        adaptive_build_mib,
        adaptive_disk_cache,
        adaptive_disk_mib,
        benchmark_input_lock,
        benchmark_flight,
        native_bins,
    }) = options::parse()?
    else {
        return Ok(());
    };
    let visual_menu_enabled =
        scene == "adaptive" && !benchmark_input_lock && !adaptive_wait_quality;
    let jet_trial = std::env::var("FRONTIER_JETSKI").as_deref() == Ok("1");
    let sail_trial = std::env::var("FRONTIER_CONSTITUTION").as_deref() == Ok("1");
    let mining_enabled = rolling_terrain && visual.native_lattice && visual_menu_enabled
        && !live_water_enabled && !player_edit_enabled
        && !jet_trial && !sail_trial;
    let spec = project_host::specification(mining_enabled)?;
    let seed = spec.as_ref().map_or(seed, |project| project.seed);
    mining::validate_creatures(seed)?;
    // Resolve the manifest before validating the native backend and seed.
    // Authored projects own their camera and generator, including headless.
    let highlands = spec.as_ref().map_or_else(
        || std::env::var("FRONTIER_HIGHLANDS").as_deref() == Ok("1"),
        |project| project.uses_volume_renderer(),
    );
    if highlands && (!rolling_terrain || !visual.native_lattice
        || voxel_size() != frontier_world::VOXEL_SIZE || seed > u64::from(u32::MAX)
        || msaa != 1 || capture_far.is_none_or(|d| d > crate::earth::range_limit())
        || (shared_world::enabled() && seed!=8) || formation_site.is_some()
        || std::env::var("FRONTIER_KARST").as_deref()==Ok("1")) {
        return Err("Use tools/play_highlands.sh with a 32-bit seed and no karst or formation fixture".into());
    }
    let voxel_filter = voxel_filter && !highlands;
    let mining_enabled = mining_enabled
        && !(highlands && std::env::var_os("FRONTIER_ROWBOAT").is_some());
    let build_mode = if benchmark_input_lock && !route_realtime
        && std::env::var("FRONTIER_FIXED_REPLAY").as_deref() == Ok("1") {
        std::env::var("FRONTIER_BUILD_STUDY").ok()
    } else { None };
    let demolition = mining::demolition::requested() || build_mode.is_some();
    let hangar = mining::demolition::hangar_requested();
    let flight_aircraft = if hangar { aircraft_model::ModelKind::Da62 } else { flight_aircraft };
    if demolition && (!highlands || spec.is_some() || flight_chase.is_some()
        || shared_world::enabled() || player_edit_enabled || live_water_enabled
        || (!benchmark_input_lock && !mining_enabled)) {
        return Err("Use ./tools/play_earth.sh demolition on a fresh Earth seed with no other trial".into());
    }
    if red_pickaxe && !mining_enabled {
        return Err("--red-pickaxe requires the playable native terrain renderer".into());
    }
    let visual_disk_cache = adaptive_disk_cache.clone();
    let mut visual_settings = settings::VisualSettings {
        pixel_error,
        view_distance: capture_far.unwrap_or(20000.),
        render_scale,
        msaa,
        workers: adaptive_workers,
        refinements: adaptive_refinements,
        cache_mib: adaptive_cache_mib,
        voxel_filter,
        atmosphere: atmosphere_option.unwrap_or(
            params.recipe != frontier_world::FbmRecipe::Legacy
                && !capture_linear
                && !benchmark_input_lock
                && !adaptive_wait_quality,
        ),
        ..visual
    };
    if highlands {
        visual_settings.constrain_highlands();
    }
    if capture_linear {
        visual_settings.atmosphere = false;
        visual_settings.render_scale = 1.;
    }
    if visual_settings.day_night && !highlands {
        visual_settings.atmosphere = true;
    }
    if visual_settings.beauty
        && params.recipe != frontier_world::FbmRecipe::Legacy
        && !capture_linear
    {
        appearance_method::initialize_meadow_application();
    }
    adaptive_geometry::distant_voxels::Mode::initialize_application();
    let graded_source = if !highlands && (visual_settings.native_lattice || (rolling_terrain && flight_parked)) {
        let terrain = frontier_world::FbmTerrain::new(seed, params)?;
        let terrain = if visual_settings.native_detail {
            let mut terrain = terrain.with_native_detail();
            if std::env::var("FRONTIER_KARST").as_deref()==Ok("1") {
                if params.recipe != frontier_world::FbmRecipe::Eroded || flight_parked || shared_world::enabled() {
                    return Err("karst preview requires Eroded terrain without a graded runway".into());
                }
                terrain = terrain.with_karst();
            }
            if live_water_enabled {
                terrain
            } else {
                terrain.with_physical_waterfalls()
            }
        } else if visual_settings.native_lattice {
            terrain.with_native_lattice()
        } else {
            terrain
        };
        Some(if flight_parked || shared_world::enabled() {
            let near = eye.map_or(start_xz, |eye| [eye[0], eye[2]]);
            let runway = aircraft::find_dirt_runway(&terrain, near)
                .ok_or("no dry aerodrome site near spawn; pick another --start-xz or seed")?;
            let [x, z] = runway.center_m();
            eprintln!(
                "Dirt runway: 520 × 24 m at ({x:.1}, {z:.1}), elevation {:.1} m",
                runway.height_m()
            );
            terrain.with_dirt_runway(runway)
        } else {
            terrain
        })
    } else {
        None
    };
    let world = if spec.as_ref().is_some_and(|p| p.is_empty_source()) {
        World::empty(seed)
    } else if highlands {
        if flight_parked || shared_world::enabled() || demolition {
            let site = if demolition || std::env::var_os("FRONTIER_DESKTOP").is_some() {
                aircraft::surface_runway(seed, start_xz)
                    .ok_or("No level runway site found. Try a different seed or Wilderness.")?
            } else if flight_aircraft == aircraft_model::ModelKind::Sr71 {
                aircraft::jet_runway(seed, start_xz)
            } else { aircraft::highlands_runway() };
            let [x, z] = site.center_m();
            eprintln!("Highlands runway: {} at ({x}, {z}), elevation {} m, seed {seed}", if site.paved {"4200 × 60 m"} else {"520 × 24 m"}, site.height_m());
            frontier_habitat::airfield(seed, site)
        } else {
            frontier_habitat::world(seed)
        }
    } else if let Some(source) = graded_source {
        World::from_fbm_terrain(source)
    } else if scene == "hybrid-topology"
        || scene == "adaptive-topology"
        || scene == "pages-topology"
    {
        World::fbm_topology(seed, params)?
    } else if scene == "fixture" {
        World::new(seed)
    } else {
        World::fbm(seed, params)?
    };
    let params = world.fbm_terrain().map_or(params, |t| t.params());
    let world = if let Some(site) = formation_site {
        let world = world.with_formation_site(site);
        for rock in world.rock_formations() {
            eprintln!("Voxel formation {:?} at {:?}", rock.kind(), rock.center_m());
        }
        world
    } else {
        world
    };
    let mut world = world
        .with_vegetation_enabled(visual_settings.vegetation)
        .with_module_flora(visual_settings.module_flora);

    let ocean_launch = if highlands && spec.is_none()
        && frontier_world::volume_fbm::earth::enabled()
        && (sail_trial || jet_trial || std::env::var_os("FRONTIER_ROWBOAT").is_some())
    {
        Some(ocean_launch::survey(&world)?)
    } else {
        None
    };
    let (eye, explicit_target) = if let Some(p) = ocean_launch {
        (Some((p + DVec3::new(2.9, 2.5, 3.5)).to_array()), Some((p + DVec3::Y * 0.45).to_array()))
    } else if highlands && spec.is_none() {
        highlands_play::prepare(&mut world, eye, explicit_target)?
    } else { (eye, explicit_target) };
    let mut project = spec
        .map(|spec| edit_cache::ProjectHost::mount(spec, &mut world))
        .transpose()?;
    let (eye, explicit_target) = if let Some(host) = &mut project {
        if host.run_headless(&mut world)? {
            return Ok(());
        }
        (Some(host.session.eye), Some(host.session.target))
    } else {
        (eye, explicit_target)
    };
    let mut live_water = if live_water_enabled {
        Some(discrete_water_live::WaterDriver::new(
            &mut world,
            water_save,
            water_active_radius,
            water_history_cells,
            discrete_water,
            procedural_water,
            moving_water,
            water_river_rate,
        )?)
    } else {
        None
    };
    if let Some(live) = &mut live_water {
        if live.inventory().total() > inventory_capacity {
            return Err("saved inventory exceeds requested capacity".into());
        }
        live.inventory_mut().capacity = inventory_capacity;
    }
    if world.vegetation_enabled() {
        frontier_world::vegetation::prewarm_models();
    }
    let fbm = match scene.as_str() {
        "fbm" => true,
        "fixture" | "fbm-native" | "hybrid" | "hybrid-static" | "hybrid-topology" | "adaptive"
        | "adaptive-topology" | "pages" | "pages-topology" => false,
        _ => return Err("--scene requires fixture|fbm|fbm-native|hybrid|hybrid-static".into()),
    };
    let mut adaptive_view = None;
    let mut terrain_data = None;
    let mut terrain_streamer = None;
    let mut terrain_prepare_ms = 0.;
    let mut hybrid_stream = None;
    let mut hybrid_initial = None;
    let mut camera = Camera::fixture();
    let [start_x, start_z] = start_xz;
    let mesh = if scene.starts_with("adaptive") {
        camera.position = DVec3::new(start_x, world.height_m(start_x, start_z) + 1.7, start_z);
        camera.yaw = 0.;
        camera.pitch = -0.08;
        if scene == "adaptive-topology" {
            let base = world.topology_base_cells().unwrap() as f64 * voxel_size();
            let pose = match camera_preset.as_str() {
                "cave" => Some((
                    DVec3::new(-3., base - 2., -6.8),
                    DVec3::new(-3., base - 2., 1.),
                )),
                "bridge" => Some((
                    DVec3::new(4., base - 2., -2.8),
                    DVec3::new(4., base + 1., -1.5),
                )),
                "topology" => Some((
                    DVec3::new(12., base + 10., -15.),
                    DVec3::new(0., base - 1., -1.),
                )),
                _ => None,
            };
            if let Some((eye, target)) = pose {
                let direction = (target - eye).normalize();
                camera.position = eye;
                camera.yaw = direction.x.atan2(direction.z) as f32;
                camera.pitch = direction.y.asin() as f32;
            }
        }
        if !highlands && camera_preset == "seeded-world" {
            if let Some(source) = world.fbm_terrain() {
                (camera.yaw, camera.pitch) =
                    terrain::seeded_world_heading(source, start_x, start_z);
            }
        }
        if camera_preset == "alpine" {
            let target = DVec3::new(0., 650., 3300.);
            let direction = (target - camera.position).normalize();
            camera.yaw = direction.x.atan2(direction.z) as f32;
            camera.pitch = direction.y.asin() as f32;
        }
        if camera_preset == "aerial" {
            camera.position.y += 300.;
            camera.pitch = -0.3;
            if let Some(source) = world
                .fbm_terrain()
                .filter(|t| t.params().recipe.has_watershed_drainage())
            {
                camera.yaw = terrain::seeded_world_heading(source, start_x, start_z).0;
            }
        }
        capture_pose(
            &mut camera,
            &world,
            route,
            route_speed.unwrap_or(3.),
            capture_route_time,
            true,
        );
        camera.set_explicit_pose(eye, explicit_target);
        // Final capture clip and projection are applied before first worker demand.
        camera.far = capture_far.unwrap_or(20000.);
        camera.fov_y = fov_y;
        if let Some(live) = &mut live_water {
            if water_demo && live.demo_center().is_none() {
                live.demo(&mut world, &mut camera)?;
            } else if live.demo_center().is_some() {
                live.position_demo_camera(&mut camera);
            }
        }
        // Far surface pages remain immutable. Live terrain/fluid overrides are
        // presented by the canonical native volume and its ownership mask.
        let surface_world = if live_water.is_some() {
            live_water::immutable_surface_world(&world)?
        } else {
            world.clone()
        };
        if !rolling_terrain {
            adaptive_view = Some(adaptive_view::AdaptiveView::new(
                surface_world,
                pixel_error,
                adaptive_cache_mib * 1024 * 1024,
                native_bins,
                adaptive_workers,
                adaptive_refinements,
                adaptive_direct_native,
                adaptive_build_mib * 1024 * 1024,
                adaptive_disk_cache.map(|path| adaptive_stream::DiskCacheConfig {
                    path,
                    budget_bytes: (adaptive_disk_mib * 1024 * 1024) as u64,
                    max_entry_bytes: 64 * 1024 * 1024,
                }),
            )?);
            if let Some(view) = &mut adaptive_view {
                view.reconfigure(adaptive_stream::StreamSettings {
                    native_radius_m: visual_settings.native_radius_m,
                    ..view.stream_settings()
                })?;
                view.set_upload_budget(visual_settings.upload_mib);
            }
        }
        if scene == "adaptive-topology" {
            volume::build(&world)?
        } else {
            mesh::Mesh {
                vertices: vec![],
                indices: vec![],
                origin: Cell { x: 0, y: 0, z: 0 },
                exposed_native_faces: 0,
            }
        }
    } else if fbm {
        let source = world.fbm_terrain().unwrap();
        let (position, target) = match camera_preset.as_str() {
            "valley" => (
                DVec3::new(
                    start_x,
                    source.height_m(start_x, start_z - 20.) + 8.,
                    start_z - 20.,
                ),
                DVec3::new(
                    start_x + 100.,
                    source.height_m(start_x + 100., start_z + 400.) + 70.,
                    start_z + 400.,
                ),
            ),
            "aerial" => (
                DVec3::new(
                    start_x + 800.,
                    source.height_m(start_x + 800., start_z - 900.) + 600.,
                    start_z - 900.,
                ),
                DVec3::new(
                    start_x,
                    source.height_m(start_x, start_z + 200.),
                    start_z + 200.,
                ),
            ),
            _ => return Err("--camera requires valley|aerial".into()),
        };
        let direction = (target - position).normalize();
        camera = Camera {
            position,
            roll: 0.,
            far: 20000.,
            fov_y: 60.,
            yaw: direction.x.atan2(direction.z) as f32,
            pitch: direction.y.asin() as f32,
        };
        capture_pose(
            &mut camera,
            &world,
            route,
            route_speed.unwrap_or(80.),
            capture_route_time,
            false,
        );
        camera.set_explicit_pose(eye, explicit_target);
        let preparing = Instant::now();
        let mut streamer = terrain::TerrainStreamer::with_levels(source.clone(), view_levels)?;
        streamer.request([camera.position.x, camera.position.z]);
        eprintln!("preparing initial coherent FBM coverage on background worker");
        terrain_data = Some(loop {
            if let Some(update) = streamer.poll() {
                break update;
            }
            if preparing.elapsed().as_secs() >= 120 {
                return Err("initial FBM coverage did not become ready within 120 seconds".into());
            }
            std::thread::sleep(std::time::Duration::from_millis(2));
        });
        terrain_prepare_ms = preparing.elapsed().as_secs_f64() * 1000.;
        terrain_streamer = Some(streamer);
        eprintln!("initial FBM coverage ready in {:.1}ms", terrain_prepare_ms);
        mesh::Mesh {
            vertices: Vec::new(),
            indices: Vec::new(),
            origin: Cell { x: 0, y: 0, z: 0 },
            exposed_native_faces: 0,
        }
    } else if scene.starts_with("hybrid") || scene.starts_with("pages") {
        let base = world.topology_base_cells().unwrap_or(0) as f64 * voxel_size();
        let (position, target) = match camera_preset.as_str() {
            "cave" if scene == "hybrid-topology" || scene == "pages-topology" => (
                DVec3::new(-3., base - 2., -6.8),
                DVec3::new(-3., base - 2., 1.),
            ),
            "bridge" if scene == "hybrid-topology" || scene == "pages-topology" => (
                DVec3::new(4., base - 2., -2.8),
                DVec3::new(4., base + 1., -1.5),
            ),
            "topology" if scene == "hybrid-topology" || scene == "pages-topology" => (
                DVec3::new(12., base + 10., -15.),
                DVec3::new(0., base - 1., -1.),
            ),
            "valley" => {
                let position = DVec3::new(start_x, world.height_m(start_x, start_z) + 1.7, start_z);
                // Startup-only canonical probes choose an open/downhill view;
                // keep the eye at walking height rather than lifting it over terrain.
                let yaw = (0..16)
                    .map(|i| {
                        let yaw = i as f64 * std::f64::consts::TAU / 16.;
                        let obstruction = [4., 16., 64., 256.]
                            .into_iter()
                            .map(|distance| {
                                (world.height_m(
                                    start_x + yaw.sin() * distance,
                                    start_z + yaw.cos() * distance,
                                ) - position.y)
                                    .atan2(distance)
                            })
                            .fold(f64::NEG_INFINITY, f64::max);
                        (yaw, obstruction)
                    })
                    .min_by(|a, b| a.1.total_cmp(&b.1))
                    .unwrap()
                    .0;
                eprintln!(
                    "hybrid walking camera: open-view yaw {:.1} degrees, eye {:.3}m",
                    yaw.to_degrees(),
                    position.y
                );
                (
                    position,
                    position + DVec3::new(yaw.sin() * 40., -2., yaw.cos() * 40.),
                )
            }
            "aerial" => (
                DVec3::new(
                    start_x + 70.,
                    world.height_m(start_x, start_z) + 90.,
                    start_z - 70.,
                ),
                DVec3::new(start_x, world.height_m(start_x, start_z), start_z),
            ),
            _ => return Err("--camera requires valley|aerial".into()),
        };
        let direction = (target - position).normalize();
        camera = Camera {
            position,
            roll: 0.,
            yaw: direction.x.atan2(direction.z) as f32,
            pitch: direction.y.asin() as f32,
            far: (terrain::half_extent(view_levels) * 3.) as f32,
            fov_y: 60.,
        };
        capture_pose(
            &mut camera,
            &world,
            route,
            route_speed.unwrap_or(3.),
            capture_route_time,
            true,
        );
        camera.set_explicit_pose(eye, explicit_target);
        if scene == "hybrid-static" {
            hybrid::build(&world, view_levels)?
        } else {
            let preparing = Instant::now();
            let mut stream = hybrid_gpu::Stream::new(
                if world.topology_base_cells().is_some() {
                    World::fbm(seed, params)?
                } else {
                    world.clone()
                },
                view_levels,
            )?;
            let prepared = loop {
                stream.poll(
                    [
                        camera.position.x + capture_coverage_shift,
                        camera.position.z,
                    ],
                    true,
                )?;
                if let Some(ready) = stream.ready.take() {
                    break ready;
                }
                if preparing.elapsed().as_secs() > 120 {
                    return Err("initial native/proxy cover timed out".into());
                }
                std::thread::sleep(std::time::Duration::from_millis(2));
            };
            terrain_prepare_ms = preparing.elapsed().as_secs_f64() * 1000.;
            eprintln!(
                "initial coherent native/proxy/collar ready in {:.1}ms",
                terrain_prepare_ms
            );
            hybrid_initial = Some(prepared);
            hybrid_stream = Some(stream);
            if world.topology_base_cells().is_some() {
                volume::build(&world)?
            } else {
                mesh::Mesh {
                    vertices: Vec::new(),
                    indices: Vec::new(),
                    origin: Cell { x: 0, y: 0, z: 0 },
                    exposed_native_faces: 0,
                }
            }
        }
    } else if scene == "fbm-native" {
        let (mesh, position, target) = native_fbm::build(&world)?;
        let position = DVec3::from_array(position);
        let direction = (DVec3::from_array(target) - position).normalize();
        camera = Camera {
            position,
            roll: 0.,
            far: 20000.,
            fov_y: 60.,
            yaw: direction.x.atan2(direction.z) as f32,
            pitch: direction.y.asin() as f32,
        };
        mesh
    } else {
        let started = Instant::now();
        let mesh = fixture_mesh(&world);
        eprintln!(
            "native fixture: {} faces, {} greedy quads in {:.2}s",
            mesh.exposed_native_faces,
            mesh.indices.len() / 6,
            started.elapsed().as_secs_f64()
        );
        mesh
    };
    if scene == "fixture" {
        let view = match camera_preset.as_str() {
            "cave" => Some((DVec3::new(-3., 3., -7.), DVec3::new(-3., 3., 6.))),
            "bridge" => Some((DVec3::new(4.5, 2.8, -2.5), DVec3::new(4.5, 4.1, -1.5))),
            _ => None,
        };
        if let Some((eye, target)) = view {
            let direction = (target - eye).normalize();
            camera.position = eye;
            camera.yaw = direction.x.atan2(direction.z) as f32;
            camera.pitch = direction.y.asin() as f32;
        }
    }
    let brick_initial = (renderer != "mesh").then(|| {
        let mut snapshot =
            brick_ray::BrickSnapshot::build(|p| world.material(p), ARENA_MIN, ARENA_SIZE);
        if renderer == "brick-directional" {
            snapshot.build_directional_bounds();
        }
        snapshot
    });
    let mesh = if brick_initial.is_some() {
        mesh::Mesh {
            vertices: Vec::new(),
            indices: Vec::new(),
            origin: ARENA_MIN,
            exposed_native_faces: 0,
        }
    } else {
        mesh
    };
    camera.far = (terrain::half_extent(view_levels) * 3.).max(20000.) as f32;
    camera.fov_y = fov_y;
    if let Some(far) = capture_far {
        camera.far = far;
    }
    camera.set_explicit_pose(eye, explicit_target);
    // Commit before the first terrain upload and camera streaming request.
    let mut parked_aircraft = None;
    let mut build_study = None;
    let demolition_trial = if demolition {
        let mut tools = mining::Mining::new(false);
        if hangar {
            let site = world.fbm_terrain().and_then(|t| t.dirt_runway()).ok_or("Missing hangar site")?;
            let mut plane = aircraft::Aircraft::park_on_runway(&world, &mut camera, site, flight_aircraft)
                .ok_or("Unable to park the hangar aircraft")?;
            plane.set_wind(flight_wind);
            plane.enable_damage();
            let (pose, _) = plane.step_out(&world, camera).ok_or("No clear aircraft door")?;
            tools.setup_hangar(&mut world, &mut camera, pose, benchmark_input_lock)?;
            parked_aircraft = Some((plane, pose));
            visual_settings.walking = false;
        } else if let Some(mode) = build_mode {
            if seed != 44 || !matches!(mode.as_str(), "film" | "stills") {
                return Err("Use ./eval visual --construction for locked build review".into());
            }
            visual_settings.walking = false;
            build_study = Some(mining::BuildStudy::new(&world, &mut camera, mode == "film")?);
        } else {
            tools.setup_demolition(&mut world, &mut camera, benchmark_input_lock)?;
        }
        Some(tools)
    } else { None };
    let aircraft = if let Some(chase) = flight_chase {
        let mut plane = if let Some(runway) = world.fbm_terrain().and_then(|t| t.dirt_runway()) {
            aircraft::Aircraft::park_on_runway(&world, &mut camera, runway, flight_aircraft)
                .ok_or("unable to place aircraft on the graded runway")?
        } else if flight_parked {
            aircraft::Aircraft::park_as(&world, &mut camera, flight_aircraft)
                .ok_or("no suitable parking spot near spawn; pick another --start-xz or seed")?
        } else {
            if eye.is_none() {
                camera.position.y += flight_altitude.unwrap_or(320.);
                if let Some(heading) = flight_heading {
                    camera.yaw = (180. - heading).to_radians();
                    camera.pitch = 0.;
                } else if let Some(source) = world
                    .fbm_terrain()
                    .filter(|t| t.params().recipe == frontier_world::FbmRecipe::Eroded)
                {
                    // Ground-level screening can pick a ridge that fills the
                    // airborne view. Judge visibility at the actual altitude.
                    let (yaw, _, nearby_high) = terrain::seeded_heading_at_height(
                        source,
                        camera.position.x,
                        camera.position.z,
                        camera.position.y,
                        true,
                    );
                    camera.yaw = yaw;
                    if flight_altitude.is_none() {
                        camera.position.y = camera.position.y.max(nearby_high + 65.);
                    }
                    camera.pitch = 0.;
                }
            }
            aircraft::Aircraft::enter_as(&world, &mut camera, flight_aircraft)
        };
        plane.set_wind(flight_wind);
        if rolling_terrain
            && (capture.is_none() || flight_aircraft == aircraft_model::ModelKind::Da62)
        {
            plane.enable_damage();
        }
        plane.radar.equipped = airborne_radar;
        if flight_walkup {
            let (pose, walker) = plane
                .step_out(&world, camera)
                .ok_or("both cabin doors are obstructed at spawn")?;
            parked_aircraft = Some((plane, pose));
            camera = walker;
            visual_settings.walking = true;
            None
        } else {
            if chase {
                plane.toggle_view(&mut camera, &world);
            }
            Some(plane)
        }
    } else {
        None
    };
    let world_weather = weather_config
        .map(|config| {
            let [x, z] = config.center.unwrap_or(start_xz);
            world_weather::Session::new(&world, config, DVec3::new(x, 0., z), capture.is_none())
        })
        .transpose()?;
    let solar = frontier_runtime::weather::SolarClock::new(
        visual_settings.clock_start,
        visual_settings.day_length,
    );
    let weather_clock = world_weather::Clock::new(
        world_weather
            .as_ref()
            .map_or(visual_settings.clock_start, |weather| {
                weather.frame().current.time
            }),
        world_weather
            .as_ref()
            .map_or(solar, |weather| weather.frame().solar),
    );
    visual_settings.celestial = visual_settings.day_night.then(|| {
        world_weather.as_ref().map_or_else(
            || celestial::Light::at(weather_clock.solar_day()),
            |weather| weather.frame().sky_light(&weather_clock),
        )
    });
    let mut page_stream = None;
    let mut page_initial = None;
    if scene.starts_with("pages") {
        camera.far = capture_far.unwrap_or(300. * page_spacing as f32);
        if camera.far as f64 > page_terrain::guaranteed_radius(page_spacing) {
            return Err(format!("page experiment far {}m exceeds guaranteed finite coverage {}m; increase --page-spacing",camera.far,page_terrain::guaranteed_radius(page_spacing)).into());
        }
        let prepared = hybrid_initial
            .as_ref()
            .expect("pages require hybrid native ownership");
        let mut pages =
            page_terrain::Stream::new(world.fbm_terrain().unwrap().clone(), page_spacing);
        pages.request(
            prepared.native.center,
            world.revision(),
            prepared.native.revision,
        );
        let started = Instant::now();
        loop {
            if let Some(cover) = pages.poll() {
                page_initial = Some(cover);
                break;
            }
            if started.elapsed().as_secs() > 120 {
                return Err("initial source pages timed out".into());
            }
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        eprintln!(
            "initial source pages ready in {:.1}ms; spacing={}m, finite guaranteed radius={}m",
            started.elapsed().as_secs_f64() * 1000.,
            page_spacing,
            page_terrain::guaranteed_radius(page_spacing)
        );
        terrain_prepare_ms += started.elapsed().as_secs_f64() * 1000.;
        page_stream = Some(pages);
    }
    if let Some(directory) = rolling_walk_frames {
        return rolling_walk::capture(
            &world,
            camera,
            &visual_settings,
            width,
            height,
            frame_limit.unwrap_or(240),
            route_step,
            route_speed.unwrap_or(1.45),
            route,
            &directory,
        );
    }
    if let Some(path) = capture {
        if std::env::var_os("FRONTIER_DESKTOP_SURVEY").is_some() {
            let strip = world.fbm_terrain().and_then(|t| t.dirt_runway()).ok_or("No runway")?;
            let [x,z] = strip.center_m();
            let center = DVec3::new(x,strip.height_m(),z);
            let (axis,side) = if strip.along_x() {(DVec3::X,DVec3::Z)} else {(DVec3::Z,DVec3::X)};
            let at = center - axis * 2380. + side * 215. + DVec3::Y * 220.;
            camera.set_explicit_pose(Some(at.to_array()),Some((center-axis*1800.).to_array()));
        }
        if std::env::var("FRONTIER_CAPTURE_DIAGNOSTICS").as_deref() == Ok("1")
            && (appearance_method::debug_view() != 0
                || !capture_linear
                || msaa != 1
                || visual_settings.atmosphere
                || visual_settings.terrain_shadows)
        {
            return Err("diagnostic capture set requires normal view, --capture-linear --msaa 1, atmosphere/shadows off".into());
        }
        let initial = if rolling_terrain && !highlands {
            native_lattice::start_initial_window(&world, camera, &visual_settings)
        } else {
            None
        };
        let instance = wgpu::Instance::new(&wgpu::InstanceDescriptor::default());
        let mut gpu = pollster::block_on(Gpu::new(
            &instance,
            None,
            capture_linear.then_some(wgpu::TextureFormat::Rgba32Float),
            &mesh,
            msaa,
            voxel_filter,
            !capture_linear && (visual_settings.module_flora || params.recipe == frontier_world::FbmRecipe::Alpine),
        ))?;
        gpu.init_summary_contention(&world)?;
        gpu.volume_owner = world.topology_base_cells().is_some();
        if let Some(snapshot) = &brick_initial {
            gpu.install_bricks(snapshot, brick_skip_mode(&renderer))?;
        }
        if let Some(data) = &terrain_data {
            if surface_layout == "quadtree" {
                let probe = surface_compare::SurfaceCompareGpu::new(
                    &gpu.device,
                    gpu.scene_format,
                    gpu.sample_count,
                    &data.data,
                );
                probe.set_voxel_filter(gpu.voxel_filter);
                gpu.surface_probe = Some(probe);
            }
            if gpu.surface_probe.is_none() {
                let mut terrain = terrain::TerrainGpu::new_with_samples(
                    &gpu.device,
                    gpu.scene_format,
                    &data.data,
                    gpu.sample_count,
                );
                terrain.set_voxel_filter(gpu.voxel_filter);
                terrain.upload(&gpu.queue, data);
                gpu.terrain = Some(terrain);
            }
        }
        if let Some(prepared) = hybrid_initial.take() {
            gpu.init_hybrid(prepared)?;
        }
        if let Some(cover) = page_initial.take() {
            gpu.init_pages(&cover);
        }
        gpu.configure_visuals(&world, &visual_settings);
        if std::env::var_os("FRONTIER_FLYOVER_PIPE").is_some() {
            if !highlands || project.is_some() || capture_linear || world_weather.is_some() {
                return Err("flyover requires a generated Highlands still, weather off".into());
            }
            return flyover::run(&mut gpu, camera, &path, width, height);
        }
        gpu.set_aircraft_pose(&world, aircraft.as_ref(), parked_aircraft.as_ref(), camera);
        if let Some(weather) = &world_weather {
            let frame = weather.frame();
            if let (Some(model), Some(plane)) = (&mut gpu.airframe, &aircraft) {
                let pose = plane.exterior_pose().unwrap_or(camera);
                let image = frontier_runtime::weather::radar::render(
                    Some(&frame.current),
                    frame.mosaic.as_deref(),
                    frontier_runtime::weather::radar::Request {
                        position: pose.position,
                        yaw: pose.yaw,
                        controls: plane.radar,
                    },
                    flight_wind,
                );
                model.update_weather_radar(&gpu.queue, Some(Arc::new(image)), frame.current.time);
            }
            gpu.weather_frame = Some(frame);
            gpu.weather_fraction = 1.;
        }
        if rolling_terrain {
            gpu.init_rolling_primed(&world, camera, initial, [width, height])?;
            gpu.settle_naadf(&world, camera)?;
        }
        if let Some(view) = &mut adaptive_view {
            if visual_settings.naadf_enabled {
                view.poll(&mut gpu, camera, width, height)?;
                gpu.settle_naadf(&world, camera)?;
                view.set_naadf_owner(gpu.naadf.as_ref().and_then(|n| n.desired_owner()));
            }
            view.settle(&mut gpu, camera, width, height, capture_unresolved)?;
        }
        if gpu
            .pages
            .as_ref()
            .is_some_and(|p| !p.contains(camera.position, camera.far))
        {
            return Err(
                "initial page experiment finite cover cannot cover requested camera/far".into(),
            );
        }
        let display = aircraft
            .as_ref()
            .map_or(camera, |plane| plane.display_camera(camera));
        let vegetation_camera = if visual_settings.exact_vegetation {
            display
        } else {
            camera
        };
        gpu.settle_vegetation(&world, vegetation_camera, width, height)?;
        gpu.settle_naadf(&world, camera)?;
        if red_pickaxe && aircraft.is_none() {
            let mining = mining::Mining::new(true);
            gpu.update_mining(Some(&mining), display, width as f32 / height as f32, true, Instant::now());
        }
        // Time only visibility, including uploads and queue completion.
        // Never charge PNG encoding, readback or aircraft setup to terrain.
        if let (Some(scene), Ok(value)) = (gpu.earth.get(), std::env::var("FRONTIER_RANGE_BENCH")) {
            let frames = value.parse::<usize>()?;
            if !(1..=200).contains(&frames) {
                return Err("FRONTIER_RANGE_BENCH must be 1..=200".into());
            }
            gpu.device.poll(wgpu::Maintain::Wait);
            let step = std::env::var("FRONTIER_RANGE_STEP_M").unwrap_or_default();
            let step = if step.is_empty() { 0. } else { step.parse::<f64>()? };
            if !step.is_finite() || step.abs() > 1000. {
                return Err("Invalid survey step".into());
            }
            let turn = std::env::var("FRONTIER_RANGE_TURN_DEG")
                .map_or(Ok(0.), |v| v.parse::<f32>())?;
            if !turn.is_finite() || turn.abs() > 180. {
                return Err("Invalid survey turn".into());
            }
            let mut pose = display;
            for frame in 0..frames {
                pose.position.x = display.position.x + step * frame as f64;
                pose.yaw = display.yaw + turn.to_radians() * frame as f32;
                let start = Instant::now();
                let mut encoder = gpu.device.create_command_encoder(&Default::default());
                scene.encode(&gpu.earth_context(), &mut encoder, pose, [width, height], None, None)?;
                gpu.queue.submit([encoder.finish()]);
                gpu.device.poll(wgpu::Maintain::Wait);
                eprintln!("visibility frame={frame} ms={:.3}", start.elapsed().as_secs_f64() * 1000.);
            }
        }
        gpu.capture(&world, &display, &path, width, height)?;
        if let (Some(scene), Some(file)) = (gpu.earth.get(), std::env::var_os("FRONTIER_RANGE_HITS")) {
            scene.inspect_hits(&gpu.earth_context(), std::path::Path::new(&file), None)?;
        }
        let metadata_path = path.with_extension("capture.json");
        let mut metadata = std::fs::read_to_string(&metadata_path)?;
        metadata.pop(); // capture writes exactly one JSON object.
        if let Some(session) = &world_weather {
            metadata.push_str(&format!(
                ",\"world_weather\":{}",
                session.frame().report(display.position)
            ));
        }
        let bounds = if scene == "fixture" {
            ",\"native_min_cell\":[-128,-32,-128],\"native_size_cells\":[256,224,256]"
        } else {
            ""
        };
        let source_version = world
            .fbm_terrain()
            .map_or(frontier_world::SOURCE_VERSION, |source| {
                source.source_version()
            });
        // --renderer selects a fixture backend and defaults to "mesh" even
        // when the active terrain pipeline is the native voxel lattice.
        let renderer = if world.is_empty_source() {
            "volumetric-authored"
        } else if highlands {
            "volumetric-highlands"
        } else if gpu.rolling.as_ref().is_some_and(|r| r.lattice.is_some()) {
            "native-lattice"
        } else {
            renderer.as_str()
        };
        if world.is_empty_source() || highlands {
            let recipe = if world.is_empty_source() {
                "Empty"
            } else {
                frontier_world::highlands::source_name()
            };
            metadata.push_str(&format!(",\"seed\":{seed},\"scene\":{scene:?},\"renderer\":{renderer:?},\"source_version\":{source_version},\"edit_revision\":{}{bounds},\"terrain_recipe\":\"{recipe}\",\"appearance_version\":{},\"surface_layout\":\"volume\",\"view_levels\":1}}", world.revision(), world.fbm_terrain().map_or(0, |source| source.appearance_version())));
        } else {
            metadata.push_str(&format!(",\"seed\":{seed},\"scene\":{scene:?},\"renderer\":{renderer:?},\"source_version\":{source_version},\"edit_revision\":{}{bounds},\"terrain_recipe\":\"{:?}\",\"horizontal_scale_m\":{},\"amplitude_m\":{},\"octaves\":{},\"roughness\":{},\"appearance_version\":{},\"surface_layout\":{surface_layout:?},\"view_levels\":{view_levels}}}", world.revision(), params.recipe, params.horizontal_scale, params.amplitude, params.octaves, params.roughness, world.fbm_terrain().map_or(0, |source| source.appearance_version())));
        }
        metadata.pop();
        metadata.push_str(&format!(
            ",{}}}",
            renderer_appearance_json(&world, adaptive_view.is_some())
        ));
        if let Some(pages) = &gpu.pages {
            metadata.pop();
            metadata.push_str(&format!(
                ",\"page_experiment\":{}}}",
                pages.json(
                    page_stream
                        .as_ref()
                        .map_or(Default::default(), |s| s.stats()),
                    gpu.terrain
                        .as_ref()
                        .map_or(0, |t| t.resident_buffer_bytes())
                )
            ));
        }
        if let Some(view) = &adaptive_view {
            metadata.pop();
            let distant_geometry = if world.topology_base_cells().is_some() {
                "surface"
            } else {
                adaptive_geometry::distant_voxels::Mode::current().label()
            };
            metadata.push_str(&format!(
                ",\"distant_geometry\":{distant_geometry:?},\"adaptive\":{}}}",
                view.json()
            ));
        }
        std::fs::write(metadata_path, &metadata)?;
        if std::env::var("FRONTIER_CAPTURE_DIAGNOSTICS").as_deref() == Ok("1") {
            let view = adaptive_view
                .as_ref()
                .ok_or("diagnostic set requires adaptive terrain")?;
            let directory = path.parent().unwrap_or(Path::new("."));
            for (name, mode) in [
                ("lod", 1u32),
                ("normals", 2),
                ("flat", 3),
                ("paint", 4),
                ("blend", 5),
                ("raw-light", 6),
                ("material", 7),
                ("profile", 8),
            ] {
                let adaptive = gpu
                    .adaptive
                    .as_mut()
                    .ok_or("missing adaptive diagnostic renderer")?;
                adaptive.set_debug_view(mode);
                adaptive.prepare(
                    &gpu.device,
                    &gpu.queue,
                    &camera,
                    width,
                    height,
                    &view.owners,
                    view.pixel_error,
                );
                let destination = directory.join(format!("{name}.png"));
                gpu.capture(&world, &camera, &destination, width, height)?;
                let mut diagnostic =
                    metadata.replace("\"debug_view\":0", &format!("\"debug_view\":{mode}"));
                for version in [2, 3, 4, 6] {
                    diagnostic = diagnostic.replace(
                        &format!("\"render_appearance_version\":{version}"),
                        "\"render_appearance_version\":5",
                    );
                }
                diagnostic.pop();
                diagnostic.push_str(",\"diagnostic_geometry_frozen\":true}");
                std::fs::write(destination.with_extension("capture.json"), diagnostic)?;
            }
        }
        return Ok(());
    }
    // Initialize the platform input connection on the main thread before
    // restoring play sessions or starting persistent waterfall work. Keep
    // windowless captures above this point independent of X11.
    // Fresh expeditions have their own F5/F9 slot. Only play_path triggers
    // automatic load and exit save. Keep captures and benchmarks independent.
    let autosave_expedition = std::env::var("FRONTIER_EXPEDITION_SAVE").as_deref() == Ok("1");
    let expedition_slot = if mining_enabled && mining::expedition_enabled() && project.is_none()
        && frame_limit.is_none() && seconds.is_none() && report_path.is_none()
        && capture.is_none() && capture_on_exit.is_none() && !benchmark_input_lock
    {
        walking::save::expedition_path(&world, autosave_expedition)
    } else { None };
    let play_path = std::env::var_os("FRONTIER_WORLD_SAVE").map(std::path::PathBuf::from)
        .or_else(|| expedition_slot.clone().filter(|_| autosave_expedition));
    if play_path.is_some() {
        eprintln!("Play startup pid={} opening platform input", std::process::id());
    }
    let event_loop = EventLoop::new()?;
    if play_path.is_some() {
        eprintln!("Play startup platform input ready");
    }
    let now = Instant::now();
    let adaptive_route_started =
        adaptive_view.is_none() && !(rolling_terrain && adaptive_wait_quality);
    let mut mining = demolition_trial.or_else(|| project.as_mut().and_then(|host| host.restored_mining.take()))
        .or_else(|| mining_enabled.then(|| mining::Mining::new(red_pickaxe)));
    if benchmark_input_lock && world.is_highlands()
        && (mining::conure_enabled() || mining::has_walkers() || mining::koi_enabled() || mining::expedition_enabled())
    {
        // Explicit companion previews also run under replay input lock.
        mining.get_or_insert_with(Default::default);
    }
    if mining::bombs_enabled() && mining.is_some() {
        eprintln!("Earth bombs enabled. Click to capture input. G throws, G again detonates early.");
    }
    if let Some(live) = &mut live_water {
        let saved = live.saved_bodies();
        if !saved.is_empty() {
            for body in &mut *saved { body.restored(&world); }
            mining.get_or_insert_with(Default::default).detached.append(saved);
        }
    }
    let mut viewer = Viewer {
        game: simulation::Session {
            aircraft, parked_aircraft, flight_wind, mining, live_water, world_weather, project,
            play_water: (rolling_terrain && visual_settings.native_lattice && !live_water_enabled)
                .then(play_water::Interactions::default),
            ..simulation::Session::new(world, camera, weather_clock,
                player_edit::PlayerEdit::new(player_edit_enabled, hand))
        },
        rolling_terrain,
        flight_aircraft,
        airborne_radar,
        flight_audio: Default::default(),
        #[cfg(feature = "skip-camera-replay")]
        skip_eyes: Vec::new(),
        queued_player_action: None,
        visual_settings,
        torch_check_revision: None,
        settings_ui: None,
        atmosphere: None,
        visual_menu_enabled: visual_menu_enabled || build_study.is_some(),
        build_study,
        visual_started: now,
        display_frame_ms: 0.,
        throughput: Default::default(),
        resource_checked: Instant::now() - std::time::Duration::from_secs(2),
        resource_available_mib: None,
        resource_process_mib: None,
        resource_pressure: false,
        visual_build_mib: adaptive_build_mib,
        visual_disk_cache,
        visual_disk_mib: adaptive_disk_mib,
        adaptive_view,
        adaptive_route_quality: Default::default(),
        adaptive_route_started,
        adaptive_wait_quality,
        last_preparation_present: None,
        benchmark_input_lock: benchmark_input_lock || adaptive_wait_quality,
        record_frames: std::env::var_os("FRONTIER_RECORD_FRAMES").map(PathBuf::from),
        pick_replay: false,
        control_trace: control_trace::Trace::open(benchmark_input_lock)?,
        fixed_replay: benchmark_input_lock && !route_realtime
            && std::env::var("FRONTIER_FIXED_REPLAY").as_deref() == Ok("1"),
        benchmark_flight,
        route_frame_origin: 0,
        renderer,
        surface_layout,
        brick_initial,
        gpu_probe: None,
        pending_teleport: None,
        teleport_destinations: if teleport_test {
            [
                [512., 0.],
                [camera.position.x, camera.position.z],
                [512., 0.],
                [512., 0.],
            ]
            .into()
        } else {
            Default::default()
        },
        next_teleport_seconds: 2.,
        teleport_count: 0,
        teleport_last_ms: 0.,
        teleport_start_jobs: 0,
        teleport_start_upload: 0,
        teleport_records: Vec::new(),
        edit_test: edit_test.then(EditTest::default),
        edit_published_count: 0,
        edit_build_ms: 0.,
        edit_input_to_publish_ms: 0.,
        edit_records: Vec::new(),
        mesh: Some(mesh),
        window: None,
        surface: None,
        gpu: None,
        config: None,
        depth: None,
        multisample: None,
        sample_count: msaa,
        voxel_filter,
        initial_camera: camera,
        mine_slot: None,
        throw_started: None,
        frame_trace: Default::default(),
        shadow_trace: Default::default(),
        terrain_data,
        hybrid_initial,
        page_initial,
        page_stream,
        page_pending: None,
        page_spacing,
        hybrid_stream,
        fbm,
        hybrid: scene == "hybrid"
            || scene == "hybrid-topology"
            || scene.starts_with("adaptive")
            || scene.starts_with("pages"),
        route,
        uncapped,
        warmup,
        route_step,
        route_speed: route_speed.unwrap_or(if fbm {
            80.
        } else if scene.starts_with("hybrid")
            || scene.starts_with("adaptive")
            || scene.starts_with("pages")
        {
            3.
        } else {
            2.
        }),
        route_realtime,
        route_started: now,
        terrain_streamer,
        terrain_static,
        terrain_uploads: 0,
        terrain_upload_bytes: 0,
        terrain_upload_ms: 0.,
        terrain_prepare_ms,
        terrain_center_lag_max_m: 0.,
        terrain_center_lag_end_m: 0.,
        keys: HashSet::new(),
        grabbed: false,
        cockpit_cursor: false,
        pointer: None,
        minimized: false,
        last_frame: now,
        scene_cost: [0.; 8],
        peak_scene_cost: [0.; 8],
        measure_scene: report_path.is_some(),
        input_wait: Default::default(),
        presentation: Default::default(),
        live_hangar: live::LiveHangar::open(hangar, benchmark_input_lock, warmup)?,
        fps_start: now,
        frames: 0,
        capture_number: 0,
        error: None,
        width,
        height,
        frame_limit,
        seconds,
        total_frames: 0,
        stats: frontier_runtime::FrameStats::new(10000),
        draw_encode_frames: DrawEncodeFrames::new(),
        pending_edit: None,
    };
    let water_path = std::env::var_os("FRONTIER_WATER_SAVE").map(std::path::PathBuf::from);
    // Reproduce holding the repeat button, with no synthetic edits, impulses
    // or hidden tool replacements. Keep input replays isolated from player saves.
    if std::env::var("FRONTIER_PICK_REPLAY").as_deref() == Ok("1") {
        if !viewer.fixed_replay || !viewer.rolling_terrain || !viewer.visual_settings.native_lattice
            || play_path.is_some() || water_path.is_some() || viewer.game.live_water.is_some()
            || viewer.game.aircraft.is_some() || viewer.game.mining.is_some()
            || std::env::var("FRONTIER_WAVE_RAFT").as_deref() == Ok("1")
        {
            return Err("FRONTIER_PICK_REPLAY needs fixed native playback without a save or raft".into());
        }
        viewer.pick_replay = true;
        viewer.game.mining = Some(mining::Mining::new(true));
    }
    if std::env::var("FRONTIER_WAVE_RAFT").as_deref() == Ok("1") {
        if play_path.is_some() || water_path.is_some() || viewer.game.play_water.is_none()
            || !matches!(viewer.game.world.seed(), 7 | 83) || !play_water::physical_surface(&viewer.game.world)
        {
            return Err("The raft fixture needs tools/waves_63.sh without a save".into());
        }
        let pivot = Cell::from_meters(if viewer.game.world.seed() == 7 {
            [0., 0., -1346.]
        } else {
            [-11004., 101.75, -28156.]
        });
        let raft = voxel_waves::raft(pivot);
        if !raft.voxels.iter().all(|v| {
            let c = v.cell;
            viewer.game.world.material(c) == Material::Air
                && viewer.game.world.contains_water(Cell { y: c.y - 1, ..c })
        }) {
            return Err("The raft fixture needs open water at the selected spawn".into());
        }
        viewer.game.mining.get_or_insert_with(Default::default)
            .ingest_detached(vec![raft], Vec3::ZERO, viewer.game.world.seed());
    }
    if shared_world::enabled() && (!physics::enabled() || !boarding::enabled()
        || play_path.is_none() || viewer.benchmark_input_lock || viewer.route != frontier_runtime::routes::Route::Stationary
        || viewer.game.world.seed() != (if highlands {8} else {19}) || viewer.game.aircraft.is_some() || viewer.game.parked_aircraft.is_some()
        || !play_water::physical_surface(&viewer.game.world) || !ocean::coastal()
        || std::env::var_os("FRONTIER_ROWBOAT").is_some()) {
        return Err("Use tools/world_64.sh with interactive seed 19 and native water".into());
    }
    if hangar && play_path.is_some() {
        return Err("The hangar is a fresh destruction range. Use demolition for manual checkpoints.".into());
    }
    if play_path.is_some() || (!hangar && physics::enabled() && viewer.game.mining.is_some()
        && viewer.game.play_water.is_some() && water_path.is_none() && viewer.game.live_water.is_none()
        && !viewer.fixed_replay)
    {
        if water_path.is_some() || viewer.game.live_water.is_some() || viewer.game.play_water.is_none() || (viewer.game.mining.is_none() && !viewer.fixed_replay) {
            return Err("FRONTIER_WORLD_SAVE needs native play without separate water saves or the discrete driver".into());
        }
        let range_slot = demolition.then(|| mining::demolition::checkpoint(&viewer.game.world)).flatten();
        let slot = play_path.as_deref().or(range_slot.as_deref()).or(expedition_slot.as_deref());
        viewer.mine_slot = Some(walking::save::Slot::new(&viewer.game.world, viewer.game.camera, red_pickaxe, slot));
        if play_path.is_some() {
            viewer.load_mine(false)?;
            if shared_world::enabled() && viewer.game.rowing.is_none() {
                let (mut boat, pieces) = rowboat::Boat::from_launch(false)?;
                if highlands {
                    boat.launch_highlands(&viewer.game.world)?;
                } else {
                    boat.launch_river(&viewer.game.world)?;
                }
                let mut models = mining::Mining::default();
                models.ingest_detached(pieces, Vec3::ZERO, viewer.game.world.seed());
                viewer.game.rowing = Some((boat,models));
                viewer.park_aircraft_on_strip()?;
                viewer.set_walking(false);
            }
        }
    }
    if let (Some(path), Some(water)) = (&water_path, &mut viewer.game.play_water) {
        water.voxels.start_session(&viewer.game.world, path)?;
    }
    if let Ok(value) = std::env::var("FRONTIER_SURF") {
        if value != "0" && value != "1" {
            if play_path.is_some() || water_path.is_some() || viewer.game.mining.is_some()
                || !play_water::physical_surface(&viewer.game.world)
                || std::env::var("FRONTIER_OCEAN").as_deref() == Ok("0") {
                return Err("Surf preview requires an unedited ocean without player saves".into());
            }
            let water = viewer.game.play_water.as_mut().ok_or("Surf requires the native renderer")?;
            water.motion.shore = Some(shore::Shore::new(&viewer.game.world, &value)?);
        }
    }
    // The original seed puts the launch 115 m inside rock in Highlands.
    let open_ocean = ocean_launch.is_some() || viewer.game.world.seed() == if highlands { 8 } else { 7 };
    if let Ok(mode) = std::env::var("FRONTIER_ROWBOAT") {
        let river = !highlands && mode=="river" && viewer.game.world.seed()==19;
        if !(river || (matches!(mode.as_str(), "head" | "beam") && open_ocean))
            || viewer.game.play_water.is_none() || !play_water::physical_surface(&viewer.game.world)
            || play_path.is_some() || water_path.is_some() || viewer.game.mining.is_some()
            || viewer.game.aircraft.is_some() || std::env::var("FRONTIER_OCEAN").as_deref()==Ok("0")
            || !ocean::coastal() || (!river && viewer.game.camera.position.distance(ocean_launch.unwrap_or(DVec3::new(0.,0.,-5500.)))>15.) {
            return Err("Use tools/rowboat_63.sh or tools/hull_64.sh without player saves".into());
        }
        let (mut boat, pieces) = rowboat::Boat::from_launch(mode=="beam")?;
        if let Some(p) = ocean_launch {
            boat.launch_at_sea(p);
        } else if river {
            boat.launch_river(&viewer.game.world)?;
        } else if boat.trial() && flags::enabled("FRONTIER_HULL_BEACH", false) {
            boat.launch_beach(&viewer.game.world)?;
        }
        let mut models = mining::Mining::default();
        models.ingest_detached(pieces, Vec3::ZERO, viewer.game.world.seed());
        viewer.game.rowing = Some((boat, models));
    }
    if jet_trial || sail_trial {
        if !open_ocean || viewer.game.play_water.is_none() || !play_water::physical_surface(&viewer.game.world)
            || viewer.game.rowing.is_some() || viewer.game.aircraft.is_some() || viewer.game.mining.is_some()
            || !ocean::coastal() || shared_world::enabled() || !physics::enabled()
            || (jet_trial && sail_trial) || std::env::var_os("FRONTIER_SKIP_TRIAL").is_some() {
            return Err("Use tools/jetski_64.sh or tools/constitution_64.sh for the open ocean".into());
        }
        viewer.game.voyage = Some(frigate::Trial::new(&viewer.game.world, jet_trial, &mut viewer.game.camera, ocean_launch));
    }
    if let Ok(mode) = std::env::var("FRONTIER_SKIP_TRIAL") {
        if !matches!(mode.as_str(), "flat" | "steep" | "round" | "slow" | "nospin")
            || !open_ocean || viewer.game.play_water.is_none() || !play_water::physical_surface(&viewer.game.world)
            || viewer.game.rowing.is_some() || play_path.is_some() || water_path.is_some()
            || viewer.game.mining.is_some() || viewer.game.aircraft.is_some()
            || viewer.game.camera.position.distance(DVec3::new(0., 0., -5500.)) > 15. {
            return Err("Use tools/skip_63.sh to launch the open ocean stone trial".into());
        }
        viewer.game.skipping = Some(falling_body::skip_trial::Trial::new(&mode));
        #[cfg(feature = "skip-camera-replay")]
        if let Some(path) = std::env::var_os("FRONTIER_SKIP_EYES") {
            if !viewer.fixed_replay || viewer.warmup != 0 {
                return Err("Eye replay requires a locked throw with no warmup".into());
            }
            for row in std::fs::read_to_string(path)?.lines() {
                let mut cols = row.split_whitespace();
                let mut next = || -> Result<f64> { Ok(cols.next().ok_or("missing eye value")?.parse()?) };
                let eye = DVec3::new(next()?, next()?, next()?);
                if !eye.is_finite() || cols.next().is_some() {
                    return Err("expected three finite eye coordinates".into());
                }
                viewer.skip_eyes.push(eye);
            }
            if viewer.skip_eyes.len() != 270 {
                return Err("Expected 270 eyes for the fixed stone throw".into());
            }
        }
    }
    if play_path.is_some() {
        eprintln!("Play session ready. Creating window and graphics device.");
    }
    event_loop.run_app(&mut viewer)?;
    if let Some(water) = &mut viewer.game.play_water {
        water.voxels.finish_frame(&mut water.falls);
    }
    if viewer.error.is_none() {
        if let Some(trace) = &mut viewer.control_trace {
            trace.close()?;
        }
    }
    if let Some(trial) = &viewer.game.skipping { trial.report(); }
    if let Some(voyage) = &viewer.game.voyage { eprintln!("{}", voyage.status()); }
    if let Some((boat, _)) = &viewer.game.rowing { eprintln!("{}", boat.summary()); }
    if let Some(shore) = viewer.game.play_water.as_ref().and_then(|w| w.motion.shore.as_ref()) {
        shore.report();
    }
    if play_path.is_some() && viewer.error.is_none() {
        viewer.save_mine(false)?;
    }
    if let (Some(path), Some(water)) = (&water_path, &viewer.game.play_water) {
        if viewer.error.is_none() { water.voxels.save_session(&viewer.game.world, path)?; }
    }
    if let Some(live) = &mut viewer.game.live_water {
        let loose = live.take_released_bodies();
        if !loose.is_empty() {
            viewer.game.mining.get_or_insert_with(Default::default).ingest_detached(loose,Vec3::ZERO,viewer.game.world.seed());
        }
        if let Some(mining)=&mut viewer.game.mining {
            mining.finish_pending(&mut viewer.game.world)?;
            std::mem::swap(live.saved_bodies(), &mut mining.detached);
        }
        let saved = live.save(&mut viewer.game.world);
        if let Some(mining)=&mut viewer.game.mining {
            std::mem::swap(live.saved_bodies(), &mut mining.detached);
        }
        saved?;
    }
    let route_elapsed_seconds = if viewer.adaptive_route_started {
        viewer.route_started.elapsed().as_secs_f64()
    } else {
        0.
    };
    if let Some(path) = capture_on_exit {
        let display = viewer.display_camera();
        if let (Some(gpu), Some(config)) = (&mut viewer.gpu, &viewer.config) {
            if viewer.game.live_water.is_some() {
                gpu.settle_naadf(
                    viewer
                        .game.live_water
                        .as_ref()
                        .and_then(|v| v.static_world())
                        .unwrap_or(&viewer.game.world),
                    viewer.game.camera,
                )?;
                if let Some((origin, dimensions, generation, states)) =
                    viewer.game.live_water.as_ref().and_then(|v| v.dynamic_water())
                {
                    if let Some(mut experiment) = gpu.naadf.take() {
                        experiment
                            .set_dynamic_water(gpu, origin, dimensions, generation, states)?;
                        gpu.naadf = Some(experiment);
                    }
                }
            }
            gpu.capture_viewport(&viewer.game.world, viewer.game.camera, display, &path, config.width, config.height,
                viewer.game.play_water.as_ref())?;
            if let Some(adaptive) = &viewer.adaptive_view {
                let metadata_path = path.with_extension("capture.json");
                let mut metadata = std::fs::read_to_string(&metadata_path)?;
                metadata.pop();
                metadata.push_str(&format!(
                    ",\"scene\":{scene:?},\"seed\":{seed},\"adaptive\":{},{}}}",
                    adaptive.json(),
                    renderer_appearance_json(&viewer.game.world, true),
                ));
                std::fs::write(metadata_path, metadata)?;
                if !adaptive.quality_ready {
                    eprintln!(
                        "interactive diagnostic capture has unresolved adaptive quality: {}",
                        adaptive.json()
                    );
                }
            }
        }
    }
    eprintln!(
        "frame intervals (includes presentation; not isolated GPU timing): {:?}",
        viewer.stats.summary()
    );
    if let Some(path) = report_path {
        let report = frontier_runtime::benchmark::BenchmarkReport {
            scene: scene.clone(),
            seed,
            route: format!("{:?}", route),
            output_width: viewer.config.as_ref().map_or(width, |c| c.width),
            output_height: viewer.config.as_ref().map_or(height, |c| c.height),
            adapter: viewer
                .gpu
                .as_ref()
                .map(|g| g.adapter_info.clone())
                .unwrap_or_default(),
            vsync: !uncapped,
            warmup_frames: warmup,
            frames: viewer.stats.summary(),
            isolated_gpu_ms: viewer
                .gpu_probe
                .as_ref()
                .and_then(|p| p.stats.summary().p50_ms),
            used_memory_bytes: None,
            committed_memory_bytes: None,
        };
        let mut json = report.to_json();
        json.pop();
        json.push_str(&format!(
            ",\"shadow_inspector\":{}}}",
            viewer.shadow_trace.json()
        ));
        json.pop();
        json.push_str(&format!(
            ",\"process_memory\":{}}}",
            playability::process_memory_json()
        ));
        json.pop();
        json.push_str(&format!(",\"benchmark_interrupted\":{},\"benchmark_failed\":{},\"benchmark_requested_seconds\":{},\"benchmark_requested_frames\":{}}}",viewer.error.as_deref().is_some_and(|e|e.starts_with("benchmark interrupted")),viewer.error.is_some(),seconds.map_or("null".into(),|v|v.to_string()),frame_limit.map_or("null".into(),|v|v.to_string())));
        if let Some(view) = &viewer.adaptive_view {
            json.pop();
            json.push_str(&format!(
                ",\"adaptive\":{},\"distant_geometry\":{:?},\"adaptive_wait_quality\":{},\"adaptive_route_quality\":{},\"adaptive_preparation_policy\":\"{}\",\"benchmark_input_lock\":{}}}",
                view.json(),
                if viewer.game.world.topology_base_cells().is_some() {
                    "surface"
                } else {
                    adaptive_geometry::distant_voxels::Mode::current().label()
                },
                viewer.adaptive_wait_quality,
                viewer.adaptive_route_quality.json(),
                if viewer.benchmark_input_lock && viewer.visual_settings.naadf_enabled {"wait_for_naadf_snapshot_and_requested_raster_quality"} else if viewer.adaptive_wait_quality {"clear1Hz_poll20Hz_until_refinement_reserve"} else {"normal_interactive_rendering"},
                viewer.benchmark_input_lock
            ));
        }
        json.pop();
        let number = |x: Option<f64>| x.map_or("null".into(), |v| v.to_string());
        let volumetric = viewer.game.world.is_empty_source() || viewer.game.world.is_highlands();
        let recipe = if viewer.game.world.is_empty_source() {
            "Empty".to_owned()
        } else if viewer.game.world.is_highlands() {
            frontier_world::highlands::source_name().to_owned()
        } else {
            format!("{:?}", params.recipe)
        };
        json.push_str(&format!(
            ",\"terrain_recipe\":\"{}\",\"appearance_version\":{},{}}}",
            recipe,
            viewer
                .game.world
                .fbm_terrain()
                .map_or(0, |source| source.appearance_version()),
            renderer_appearance_json(&viewer.game.world, viewer.adaptive_view.is_some()),
        ));
        json.pop();
        json.push_str(&format!(",\"source\":{{\"version\":{},\"native_voxel_m\":{},\"horizontal_scale_m\":{},\"amplitude_m\":{},\"octaves\":{},\"roughness\":{}}},\"representation\":{{\"name\":\"{}\",\"surface_only\":{},\"fixed_center\":{},\"half_extent_m\":{},\"finest_spacing_m\":{},\"levels\":{},\"triangles\":{},\"gpu_page_bytes\":{}}},\"route_height_policy\":\"FBM proxy routes clamp to canonical surface +10m; hybrid routes clamp +1.7m; freefly unconstrained\",\"route_step_seconds\":{},\"camera_start\":{{\"position\":[{},{},{}],\"yaw\":{},\"pitch\":{}}}}}",
            viewer.game.world.fbm_terrain().map_or(frontier_world::SOURCE_VERSION, |source| source.source_version()),voxel_size(),number((!volumetric).then_some(params.horizontal_scale as f64)),number((!volumetric).then_some(params.amplitude as f64)),number((!volumetric).then_some(params.octaves as f64)),number((!volumetric).then_some(params.roughness as f64)),
            if viewer.game.world.is_empty_source() {"volumetric_authored_native"} else if viewer.game.world.is_highlands() {"volumetric_highlands_native_3d_fbm"} else if viewer.visual_settings.native_detail {"multiscale_relief_exact_native_voxel_columns"} else if viewer.visual_settings.native_lattice {"fixed_lattice_exact_native_voxel_columns"} else if rolling_terrain {"rolling_meshless_heightfield_and_exact_voxel_columns"} else if scene.starts_with("pages") {"bounded_uniform_reusable_gpu_source_pages_with_native_collar"} else if scene.starts_with("adaptive") {"adaptive_pooled_canonical_clusters"} else if fbm {if viewer.surface_layout=="quadtree" {"bounded_adaptive_quadtree_probe"} else if terrain_static {"experimental_static_nested_surface_grids"} else {"experimental_moving_nested_surface_grids"}} else if scene.starts_with("hybrid") && scene!="hybrid-static" {"moving_chunked_native_64m_coherent_collar_gpu_proxy"} else if scene=="hybrid-static" {"fixed_native_64m_cpu_proxy_reference"} else if viewer.renderer!="mesh" {"exact_native_brick_rays"} else {"exact_native_greedy"},!volumetric && (scene=="adaptive" || scene=="pages" || fbm || (scene.starts_with("hybrid") && scene!="hybrid-topology")),(fbm && terrain_static) || scene=="hybrid-static" || (scene=="hybrid" && terrain_static),if scene.starts_with("pages") {page_terrain::HALF_EXTENT_M*page_spacing as f64} else if scene.starts_with("adaptive") {viewer.game.camera.far as f64} else if fbm || scene.starts_with("hybrid") {terrain::half_extent(view_levels)} else if scene=="fbm-native" {4.} else {8.},if fbm {0.5} else {voxel_size()},if fbm || scene.starts_with("hybrid") {view_levels} else {1},viewer.gpu.as_ref().map_or(0,|g|g.adaptive.as_ref().map_or_else(||g.surface_probe.as_ref().map_or_else(||g.pages.as_ref().map_or_else(||g.terrain.as_ref().map_or(g.index_count,|t|t.index_count)/3,|_|(page_terrain::MAX_PAGES*page_terrain::SIDE*page_terrain::SIDE*2) as u32)+g.hybrid.as_ref().map_or(0,|h|h.triangles())+if g.volume_owner {g.index_count/3}else{0},|p|p.stats().triangles),|_|viewer.adaptive_view.as_ref().map_or(0,|v|v.stats.triangles as u32)+if g.volume_owner {g.index_count/3}else{0})),if scene.starts_with("pages") {page_terrain::GPU_BYTES} else if fbm || scene.starts_with("hybrid") {terrain::page_bytes(view_levels)} else {0},route_step,viewer.initial_camera.position.x,viewer.initial_camera.position.y,viewer.initial_camera.position.z,viewer.initial_camera.yaw,viewer.initial_camera.pitch));
        if let Some(gpu) = &viewer.gpu {
            json.pop();
            json.push_str(&format!(",{}}}", gpu.vegetation_json()));
            if let Some(report) = gpu.rolling.as_ref().and_then(|r| r.lattice.as_ref())
                .and_then(|l| l.flora.as_ref()).and_then(|flora| flora.bin_report(&gpu.device, &gpu.queue))
            {
                json.pop();
                json.push_str(&format!(",{report}}}"));
            }
        }
        if scene == "hybrid" || scene == "hybrid-topology" {
            json.pop();
            json.push_str(&format!(",\"hybrid_scope\":{{\"native_half_extent_m\":32,\"approximate_collar_outer_m\":34,\"moving_native_ownership\":true,\"edits_supported\":{},\"volume_handoff_passed\":false,\"proxy_error_bound_certified\":false}}}}",scene=="hybrid-topology"));
        }
        json.pop();
        json.push_str(&format!(
            r#","fixed_replay":{},"native_shading_filter":{}}}"#,
            viewer.fixed_replay, viewer.visual_settings.native_shading_filter
        ));
        if physics::enabled() {
            let w=&viewer.game.weather_clock;
            json.pop();
            json.push_str(&format!(
                r#","weather_time":{{"outstanding_s":{},"peak_debt_s":{},"cancelled_on_pause_s":{}}}}}"#,
                w.credit,w.peak_credit,w.cancelled));
            for (name, values) in [("scene_cpu_ms", viewer.scene_cost), ("peak_scene_frame_cpu_ms", viewer.peak_scene_cost)] {
                let [ocean, controls, solids, mining, flow, wakes, falls, boat] = values;
                json.pop();
                json.push_str(&format!(
                    r#","{name}":{{"ocean":{ocean},"controls":{controls},"solids":{solids},"mining":{mining},"flow":{flow},"wakes":{wakes},"falls":{falls},"boat":{boat}}}}}"#));
            }
            json.pop();
            json.push_str(&format!(r#","input_to_present":{}}}"#, viewer.input_wait.json(viewer.control_trace.is_some())));
            if let Some(live) = &viewer.live_hangar {
                json.pop();
                json.push_str(&format!(r#","live_hangar":{}}}"#, live.report()));
            }
            let p=&viewer.presentation;
            json.pop();
            json.push_str(&format!(
                r#","interactive_physics":{{"requested_ns":{},"admitted_ns":{},"peak_debt_ns":{},"outstanding_ns":{},"delayed_frames":{}}}}}"#,
                p.requested.as_nanos(),p.admitted.as_nanos(),p.peak_debt.as_nanos(),
                p.outstanding().as_nanos(),p.delayed));
        }
        let streaming = viewer
            .terrain_streamer
            .as_ref()
            .map(|s| s.metrics())
            .or_else(|| viewer.hybrid_stream.as_ref().map(|s| s.terrain.metrics()))
            .unwrap_or_default();
        json.pop();
        json.push_str(&format!(",\"route_clock\":\"{}\",\"route_elapsed_seconds\":{},\"route_speed_mps\":{},\"streaming\":{{\"initial_preparation_ms\":{},\"uploads\":{},\"upload_bytes\":{},\"upload_cpu_ms\":{},\"camera_to_center_max_m\":{},\"camera_to_center_end_m\":{},\"requests\":{},\"publications\":{},\"stale_rejections\":{},\"generated_pages\":{},\"generated_samples\":{},\"cache_hits\":{},\"reused_vertex_samples\":{},\"cancellations\":{},\"resident_bytes\":{},\"inflight_bytes\":{},\"generation_ms\":{}}}}}",
            if route_realtime { "realtime" } else { "frame" },
            route_elapsed_seconds, viewer.route_speed, viewer.terrain_prepare_ms,
            viewer.terrain_uploads, viewer.terrain_upload_bytes, viewer.terrain_upload_ms,
            viewer.terrain_center_lag_max_m, viewer.terrain_center_lag_end_m,
            streaming.requests, streaming.publications, streaming.stale_rejections,
            streaming.generated_pages, streaming.generated_samples, streaming.cache_hits, streaming.reused_samples,
            streaming.cancellations, streaming.resident_bytes, streaming.inflight_bytes,
            streaming.generation_ms));
        json.pop();
        json.push_str(&format!(
            ",\"msaa_samples\":{},\"voxel_filter\":{}}}",
            viewer.sample_count, viewer.voxel_filter
        ));
        // Record the actual presentation settings, including interactive changes.
        // Terrain pass timestamps exclude atmosphere/UI; frame intervals include them.
        json.pop();
        json.push_str(&format!(
            ",\"experiments\":{{\"native_profile_reuse\":{},\"native_summary_reuse\":{}}}}}",
            adaptive_geometry::native_profile_reuse_enabled(),
            adaptive_geometry::native_summary_reuse_enabled()
        ));
        let visual = &viewer.visual_settings;
        json.pop();
        json.push_str(&format!(
            ",\"visual\":{{\"atmosphere\":{},\"render_scale\":{},\"exposure\":{},\"fog_density\":{},\"fog_height_falloff\":{},\"sun_elevation\":{},\"sun_azimuth\":{},\"cloud_coverage\":{},\"cloud_speed\":{},\"overcast\":{},\"terrain_shadows_requested\":{},\"terrain_shadows_active\":{},\"shadow_map_size\":2048,\"shadow_footprint_m\":2048,\"shadow_casters\":\"published_adaptive_terrain_owners_only\",\"menu_enabled\":{},\"gpu_timing_scope\":\"opaque_scene_pass_without_atmosphere_or_ui\",\"settings_may_have_changed\":{}}},\"projection\":{{\"fov_y_degrees\":{},\"near_m\":0.025,\"far_m\":{}}}}}",
            visual.atmosphere, visual.render_scale, visual.exposure,
            visual.fog_density, visual.fog_height_falloff, visual.sun_elevation,
            visual.sun_azimuth, visual.cloud_coverage, visual.cloud_speed,
            visual.overcast, visual.terrain_shadows, viewer.gpu.as_ref().and_then(|gpu| gpu.adaptive.as_ref()).is_some_and(|adaptive| adaptive.shadows_active()), viewer.visual_menu_enabled, viewer.visual_menu_enabled,
            viewer.game.camera.fov_y, viewer.game.camera.far
        ));
        json.pop();
        json.push_str(&format!(",\"beauty\":{}}}", visual.beauty));
        json.pop();
        json.push_str(&format!(
            ",\"development_resources\":{{\"profile\":\"{}\",\"available_mib\":{},\"process_mib\":{},\"background_paused\":{},\"native_radius_m\":{},\"vegetation_near_m\":{},\"terrain_cpu_mib\":{},\"build_mib\":{},\"terrain_gpu_mib\":{},\"plant_cpu_mib\":{},\"plant_gpu_mib\":{},\"plant_triangle_budget\":{},\"native_geometry\":\"{}\"}}}}",
            visual.resource_profile.label(),
            viewer.resource_available_mib.map_or("null".into(), |n| n.to_string()),
            viewer.resource_process_mib.map_or("null".into(), |n| n.to_string()),
            viewer.resource_pressure, visual.native_radius_m, visual.vegetation_near_m,
            visual.cache_mib, visual.build_mib, visual.terrain_gpu_mib,
            visual.plant_cpu_mib, visual.plant_gpu_mib, visual.triangle_budget,
            adaptive_geometry::native_geometry_mode()
        ));
        if let Some(gpu) = &viewer.gpu {
            if let Some(stages) = &gpu.naadf_gpu_stages {
                stages.flush(&gpu.device);
            }
            json.pop();
            json.push_str(&format!(
                ",\"naadf_gpu_stages\":{}}}",
                naadf::gpu_stages::json(gpu.naadf_gpu_stages.as_deref(), &gpu.device)
            ));
        }
        if let Some(n) = viewer.gpu.as_ref().and_then(|g| g.naadf.as_ref()) {
            json.pop();
            json.push_str(&format!(",\"naadf\":{}}}", n.json()));
            if let Some(owner) = n.desired_owner() {
                let counts = viewer
                    .gpu
                    .as_ref()
                    .and_then(|g| g.adaptive.as_ref())
                    .map_or((0, 0), |a| a.naadf_residency(&owner));
                json.pop();
                json.push_str(&format!(",\"hybrid_mesh_residency\":{{\"certified_interior_clusters_retained\":{},\"overlap_boundary_clusters_retained\":{}}}}}",counts.0,counts.1));
            }

            if let Some(probe) = &viewer.gpu_probe {
                let t = probe.naadf_stats.summary();
                json.pop();
                let (omit_voxel_shadows, omit_mesh_shadows) = naadf::ray_profile();
                json.push_str(&format!(
                    ",\"naadf_ray_profile\":{{\"voxel_shadows\":{},\"mesh_receiver_shadows\":{}}}",
                    !omit_voxel_shadows, !omit_mesh_shadows
                ));
                json.push_str(&format!(",\"naadf_gpu_pass\":{{\"samples\":{},\"p50_ms\":{},\"p95_ms\":{},\"p99_ms\":{},\"scope\":\"primary exact visibility and its direct shadows; includes render pass setup and any active traversal compute prepass; mesh receiver NAADF shadow queries are in raster spans\"}}}}",t.sample_count,t.p50_ms.map_or("null".into(),|v|v.to_string()),t.p95_ms.map_or("null".into(),|v|v.to_string()),t.p99_ms.map_or("null".into(),|v|v.to_string())));
            }
        }
        if let Some(pages) = viewer.gpu.as_ref().and_then(|g| g.pages.as_ref()) {
            json.pop();
            json.push_str(&format!(
                ",\"page_experiment\":{}}}",
                pages.json(
                    viewer
                        .page_stream
                        .as_ref()
                        .map_or(Default::default(), |s| s.stats()),
                    viewer
                        .gpu
                        .as_ref()
                        .and_then(|g| g.terrain.as_ref())
                        .map_or(0, |t| t.resident_buffer_bytes())
                )
            ));
        }
        if let (Some(stream), Some(hybrid)) = (
            &viewer.hybrid_stream,
            viewer.gpu.as_ref().and_then(|g| g.hybrid.as_ref()),
        ) {
            let native = stream.native.metrics();
            json.pop();
            json.push_str(&format!(",\"native_streaming\":{{\"chunk_m\":8,\"core_m\":{},\"requests\":{},\"jobs\":{},\"cache_hits\":{},\"reused_chunks\":{},\"cancellations\":{},\"stale_rejections\":{},\"cpu_cache_chunks\":{},\"cpu_cache_bytes\":{},\"pending_chunks\":{},\"gpu_upload_queue\":{},\"gpu_resident_bytes\":{},\"gpu_chunk_uploads\":{},\"gpu_upload_bytes\":{},\"gpu_upload_cpu_ms\":{},\"coherent_publications\":{},\"last_upload_to_publish_ms\":{},\"last_cpu_generation_ms\":{},\"coverage_lag_end_m\":{}}}}}",native_stream::CORE_METERS,native.requests,native.jobs,native.cache_hits,native.reused_chunks,native.cancellations,native.stale_rejections,native.cache_chunks,native.cache_bytes,native.pending_chunks,hybrid.queued(),hybrid.bytes(),hybrid.uploads,hybrid.upload_bytes,hybrid.upload_ms,hybrid.publications,hybrid.last_publish_ms,native.last_job_ms,viewer.terrain_center_lag_end_m));
        }
        if let Some(hybrid) = viewer.gpu.as_ref().and_then(|g| g.hybrid.as_ref()) {
            json.pop();
            json.push_str(&format!(",\"native_gpu_budget\":{{\"cache_target_bytes\":536870912,\"hard_transition_bytes\":1073741824,\"cache_target_chunks\":128,\"active_and_pending_protected\":true,\"peak_resident_bytes\":{},\"oversized_single_chunk_uploads\":{},\"max_frame_chunk_upload_bytes\":{},\"stale_cover_rejections\":{},\"chunk_cache_hits\":{},\"published_epoch\":{},\"published_center\":[{},{}]}}}}",hybrid.peak_bytes,hybrid.oversized_uploads,hybrid.max_frame_upload_bytes,hybrid.stale_rejections,hybrid.cache_hits,hybrid.revision(),hybrid.center()[0],hybrid.center()[1]));
        }
        if let Some(gpu) = &viewer.gpu {
            json.pop();
            json.push_str(&format!(",\"gpu_summary_contention\":{{\"enabled\":{},\"pages\":{},\"logical_buffer_bytes\":{},\"startup_ms\":{},\"dispatches\":{},\"per_frame_readback\":false}}}}", gpu.summary_contention.is_some(), gpu.summary_contention.as_ref().map_or(0, |p| p.loaded_pages()), gpu.summary_contention.as_ref().map_or(0, |p| p.resident_bytes()), gpu.summary_contention_startup_ms, gpu.summary_contention_dispatches.get()));
        }
        if let Some(gpu) = &viewer.gpu {
            json.pop();
            json.push_str(&format!(",\"draw_encode_cpu\":{{\"total_ms\":{},\"calls\":{},\"includes_warmup_capture\":true}}}}", gpu.draw_encode_cpu_ms.get(), gpu.draw_encode_calls.get()));
        }
        json.pop();
        json.push_str(&format!(
            ",\"draw_encode_cpu_measured\":{}}}",
            viewer.draw_encode_frames.json()
        ));
        json.pop();
        let gpu_stats = viewer.gpu_probe.as_ref().map(|p| p.stats.summary());
        let number = |x: Option<f64>| x.map_or("null".into(), |v| v.to_string());
        let backend = if viewer.game.world.is_empty_source() {
            "volumetric-authored"
        } else if viewer.game.world.is_highlands() {
            "volumetric-highlands"
        } else if viewer
            .gpu
            .as_ref()
            .and_then(|g| g.rolling.as_ref())
            .is_some_and(|r| r.lattice.is_some())
        {
            "native-lattice"
        } else {
            viewer.renderer.as_str()
        };
        json.push_str(&format!(",\"renderer_backend\":\"{}\",\"gpu_render_pass\":{{\"samples\":{},\"p50_ms\":{},\"p95_ms\":{},\"p99_ms\":{}}},\"teleports\":{{\"completed\":{},\"last_readiness_ms\":{}}},\"prediction_horizon_seconds\":{},\"brick_gpu_bytes\":{}}}",
            backend, gpu_stats.as_ref().map_or(0,|s| s.sample_count), number(gpu_stats.as_ref().and_then(|s|s.p50_ms)), number(gpu_stats.as_ref().and_then(|s|s.p95_ms)), number(gpu_stats.as_ref().and_then(|s|s.p99_ms)), viewer.teleport_count, viewer.teleport_last_ms,
            number(viewer.hybrid_stream.as_ref().map(|s|s.prediction_horizon_seconds())), viewer.gpu.as_ref().and_then(|g|g.brick.as_ref()).map_or(0,|b|b.resident_bytes)));
        json.pop();
        json.push_str(&format!(
            ",\"frame_observations\":{},\"step_smoothing\":{}}}",
            viewer.frame_trace.json(),
            viewer.visual_settings.step_smoothing
        ));
        let full = viewer
            .gpu_probe
            .as_ref()
            .filter(|p| p.full_supported)
            .map(|p| p.full_stats.summary());
        json.pop();
        json.push_str(&format!(
            ",\"lighting\":{{\"ground_bounce\":{},\"sunbeams\":{},\"streaming_haze\":{},\"peak_haze_regions\":{},\"aerial_tint\":{},\"shadow_tint\":{},\"sun_warmth\":{}}}",
            visual.ground_bounce,
            visual.sunbeams,
            visual.streaming_haze,
            viewer.atmosphere.as_ref().map_or(0, |a| a.peak_haze_regions()),
            visual.light_tints.aerial,
            visual.light_tints.shadow,
            visual.light_tints.sunlight,
        ));
        json.push_str(&format!(",\"gpu_full_render\":{{\"supported\":{},\"samples\":{},\"p50_ms\":{},\"p95_ms\":{},\"p99_ms\":{},\"scope\":\"GPU command span: shadows, opaque terrain and plants, atmosphere, UI; excludes prior uploads, CPU preparation and presentation; asynchronous unpaired timestamps\"}}}}",
            full.is_some(),full.as_ref().map_or(0,|s|s.sample_count),number(full.as_ref().and_then(|s|s.p50_ms)),number(full.as_ref().and_then(|s|s.p95_ms)),number(full.as_ref().and_then(|s|s.p99_ms))));
        if let Some(probe) = viewer.gpu_probe.as_ref().filter(|p| p.vegetation_supported) {
            let names = viewer.gpu.as_ref().and_then(|gpu| gpu.earth.get())
                .and_then(|terrain| terrain.timed_stages()).unwrap_or([
                    "beam", "trace", "repair", "placement", "placement_depth", "placement_sites", "placement_tiles",
                ]);
            for (name, stage) in names.iter().zip(&probe.native_stages) {
                let stats = stage.summary();
                json.pop();
                json.push_str(&format!(",\"native_{name}_gpu\":{{\"samples\":{},\"p50_ms\":{},\"p95_ms\":{},\"p99_ms\":{}}}}}", stats.sample_count,number(stats.p50_ms),number(stats.p95_ms),number(stats.p99_ms)));
            }
            let native = probe.native_visibility_stats.summary();
            json.pop();
            json.push_str(&format!(",\"native_visibility_gpu\":{{\"samples\":{},\"p50_ms\":{},\"p95_ms\":{},\"p99_ms\":{},\"scope\":\"native terrain traversal and vegetation placement; excludes draw and shadows\"}}}}",
                native.sample_count, number(native.p50_ms), number(native.p95_ms), number(native.p99_ms)));
        }
        if let Some(probe) = &viewer.gpu_probe {
            let color = probe.plant_color_stats.summary();
            let shadow = probe.plant_shadow_stats.summary();
            json.pop();
            json.push_str(&format!(",\"vegetation_gpu_timing\":{{\"supported\":{},\"color_samples\":{},\"color_p50_ms\":{},\"color_p95_ms\":{},\"shadow_samples\":{},\"shadow_p50_ms\":{},\"shadow_p95_ms\":{},\"scope\":\"asynchronous vegetation color and plant-only shadow spans; excludes terrain and CPU generation\"}}}}", probe.vegetation_supported,color.sample_count,number(color.p50_ms),number(color.p95_ms),shadow.sample_count,number(shadow.p50_ms),number(shadow.p95_ms)));
        }
        if let Some(gpu) = &viewer.gpu {
            let m = &gpu.brick_cache_metrics;
            json.pop();
            json.push_str(&format!(",\"brick_directional_cache\":{{\"builds\":{},\"latest_build_ms\":{},\"total_build_ms\":{},\"gpu_bytes\":{},\"uploaded_bytes\":{},\"latest_scratch_bytes\":{},\"peak_scratch_bytes\":{},\"immutable_revision_publication\":true}}}}", m.builds, m.latest_build_ms, m.total_build_ms, m.latest_gpu_bytes, m.uploaded_bytes, m.latest_scratch_bytes, m.peak_scratch_bytes));
        }
        if let Some(session) = &viewer.game.world_weather {
            json.pop();
            json.push_str(&format!(
                ",\"world_weather\":{}}}",
                session.frame().report(viewer.game.camera.position)
            ));
        }
        if let Some(rolling) = viewer.gpu.as_ref().and_then(|gpu| gpu.rolling.as_ref()) {
            json.pop();
            json.push_str(&format!(",\"rolling_cache\":{}}}", rolling.cache_report()));
        }
        if let Some(live) = &viewer.game.live_water {
            json.pop();
            json.push_str(&format!(",\"live_water\":{}}}", live.diagnostics_json()));
        }
        json.pop();
        if let Some(voyage) = &viewer.game.voyage {
            let (name, data) = voyage.report();
            json.push_str(&format!(r#","{name}":{data}"#));
        }
        if let Some(p) = ocean_launch {
            json.push_str(&format!(r#","ocean_launch_m":{:?}"#, p.to_array()));
        }
        if let Some(water) = &viewer.game.play_water {
            if let Some([_,lip,pool])=viewer.game.world.highlands_spring {
                let cells=water.motion.stream.cells.len();
                let drop_m = (lip.y - pool.y) as f64 * voxel_size();
                json.push_str(&format!(r#","highlands_spring":{{"lip_cells":[{},{},{}],"pool_cells":[{},{},{}],"drop_m":{drop_m},"airborne_cells":{cells}}}"#,
                    lip.x, lip.y, lip.z, pool.x, pool.y, pool.z));
            }
            let [supplied, airborne, returned] = water.voxels.counts();
            let (sources, columns, ticks) = water.voxels.spillway_work();
            json.push_str(&format!(
                r#","water_work":{{"sources":{sources},"active_columns":{columns},"ticks":{ticks}}}"#));
            json.push_str(&format!(r#","wake_impulses":{}"#, water.motion.impulse_totals_json()));
            let active:usize=water.motion.regions().filter_map(|s|s.frame()).map(|(_,_,cells)|cells.iter().filter(|&&v|v!=0).count()).sum();
            let transfers=water.motion.transfers;
            let cpu=water.motion.cpu_ms;
            json.push_str(&format!(",\"voxel_ripples\":{{\"transfers\":{transfers},\"active_columns\":{active},\"physics_total_ms\":{cpu:.3}}}"));
            json.push_str(&format!(",\"airborne_water\":{{\"supplied_voxels\":{supplied},\"airborne_voxels\":{airborne},\"returned_voxels\":{returned}}}"));
            let [inflow, upper, film, pool, exported, landed, backwater, imported] = water.voxels.spillway_counts();
            json.push_str(&format!(",\"spillway_water\":{{\"inflow\":{inflow},\"upstream_storage\":{upper},\"film_voxels\":{film},\"pool_storage\":{pool},\"exported\":{exported},\"pool_received\":{landed},\"initial_backwater\":{backwater},\"pool_imported\":{imported}}}"));
        }
        json.push_str(&format!(",\"topology_owner\":{{\"enabled\":{},\"world_revision\":{},\"exact_at_all_distances\":{},\"full_G3_passed\":false}}}}",viewer.game.world.topology_base_cells().is_some(),viewer.game.world.revision(),viewer.game.world.topology_base_cells().is_some()));
        if let Some(probe) = viewer.gpu.as_ref().and_then(|g| g.surface_probe.as_ref()) {
            let stats = probe.stats();
            json.pop();
            json.push_str(&format!(",\"surface_comparison\":{{\"layout\":\"quadtree\",\"leaves\":{},\"triangles\":{},\"last_selection_ms\":{},\"page_bytes\":{},\"instance_upload_bytes\":{},\"static_source_pages\":true,\"full_CDLOD\":false}}}}",stats.leaves,stats.triangles,stats.selection_ms,stats.page_bytes,stats.instance_upload_bytes));
        }
        json.pop();
        json.push_str(&format!(
            ",\"teleport_readiness\":[{}],\"gpu_timing_dropped\":{}}}",
            viewer.teleport_records.join(","),
            viewer.gpu_probe.as_ref().map_or(0, |p| p.dropped)
        ));
        json.pop();
        json.push_str(&format!(",\"edits\":{{\"test_enabled\":{},\"test_restored\":{},\"published_count\":{},\"last_build_ms\":{},\"last_input_to_publish_ms\":{},\"world_revision\":{},\"records\":[{}]}}}}",
            viewer.edit_test.is_some(),viewer.edit_test.as_ref().is_some_and(|t|t.phase==3),
            viewer.edit_published_count,viewer.edit_build_ms,viewer.edit_input_to_publish_ms,
            viewer.game.world.revision(),viewer.edit_records.join(",")));
        if let Some((plane, camera)) = viewer
            .game.aircraft
            .as_ref()
            .map(|p| (p, viewer.game.camera))
            .or_else(|| viewer.game.parked_aircraft.as_ref().map(|(p, c)| (p, *c)))
        {
            let state = plane.presentation(camera);
            let pose = state.pose;
            let (separation, rates) = plane.aerodynamic_state();
            json.pop();
            json.push_str(&format!(
                ",\"aircraft\":{{\"position_m\":{:?},\"speed_mps\":{},\"roll_degrees\":{},\"pitch_degrees\":{},\"chase_view\":{},\"on_ground\":{},\"occupied\":{},\"throttle\":{},\"door_fraction\":{},\"radio_khz\":{},\"flight_hold\":{},\"angle_of_attack_degrees\":{},\"stall_warning\":{},\"wing_separation_left_right\":{:?},\"angular_velocity_body_rad_s\":{:?},\"cabin_jolts\":{},\"display_roll_degrees\":{},\"head_offset_m\":{:?}}}}}",
                pose.position.to_array(), plane.airspeed_mps(), pose.roll.to_degrees(), pose.pitch.to_degrees(),
                plane.exterior_pose().is_some(), plane.on_ground(), viewer.game.aircraft.is_some(), state.instruments.throttle, state.door, state.radio_khz, state.hold, state.instruments.angle_of_attack, state.instruments.stall_warning, separation, rates,
                plane.feedback.jolts, plane.display_camera(camera).roll.to_degrees(), plane.feedback.eye().to_array(),
            ));
        }
        json.pop();
        json.push_str(&format!(
            ",\"destruction\":{}}}",
            viewer.game.destruction.report()
        ));
        if let Some(study) = &viewer.build_study {
            json.pop();
            json.push_str(&format!(",\"construction\":{}}}", study.report()));
        }
        if let Some(mining) = &viewer.game.mining {
            for (name, enabled, species) in mining::report_species() {
                let (count, ticks) = mining.creature_stats(species);
                if enabled || count>0 {
                    let (weak,cut,paddling)=mining.creature_condition(species);
                    let positions = mining.creature_positions(species);
                    let models = serde_json::to_string(&mining.creature_names(species))?;
                    json.pop();
                    json.push_str(&format!(",\"{name}_models\":{models}"));
                    json.push_str(&format!(",\"{name}_parts\":{count},\"{name}_ticks\":{ticks},\"{name}_positions\":{positions:?},\"{name}_weak_motors\":{weak},\"{name}_broken_joints\":{cut},\"{name}_paddling\":{paddling}}}"));
                }
            }
            json.pop();
            json.push_str(&format!(",\"mining\":{},\"rubble_aircraft\":{}}}",
                mining.report(), viewer.game.destruction.rubble_contacts.json()));
            if let Some(report) = mining.wildlife_report() {
                json.pop();
                json.push_str(&format!(",\"wildlife\":{report}}}"));
            }
            if let Some(report) = mining.burrow_report() {
                json.pop();
                json.push_str(&format!(",\"burrow\":{report}}}"));
            }
        }
        if viewer.visual_settings.native_lattice {
            let heads: Vec<_> = viewer.visual_settings.torches.iter().flatten()
                .map(|t| [t.head.x,t.head.y,t.head.z]).collect();
            json.pop();
            json.push_str(&format!(",\"torch_cells\":{heads:?}}}"));
        }
        if let Some(water) = &viewer.game.play_water {
            json.pop();
            json.push_str(&format!(
                ",\"water_interactions\":{{\"wave_steps\":{},\"contacts\":{},\"flow_transfers\":{},\"wet_fraction\":{}}}}}",
                water.waves.frame(), water.waves.contacts()+water.motion.contacts, water.flow_transfers,
                viewer.game.walking.wet_fraction(),
            ));
        }
        if let Some((plane, damage)) = viewer
            .game.aircraft
            .as_ref()
            .and_then(|plane| plane.damage.as_ref().map(|damage| (plane, damage)))
        {
            json.pop();
            json.push_str(&format!(",\"airframe_structure\":{{\"connected_mask\":{},\"peak_utilization\":{},\"wing_deflection_m\":{:?}}}}}", damage.active, damage.peak_seen, plane.presentation(viewer.game.camera).wing_flex));
        }
        json.pop();
        json.push_str(&format!(",\"world_clock\":{{\"seconds\":{},\"solar_day\":{},\"day_length_s\":{},\"speed\":{},\"day_night\":{},\"radar_open\":{}}}}}",
            viewer.game.weather_clock.seconds, viewer.game.weather_clock.solar_day(), viewer.visual_settings.day_length,
            viewer.visual_settings.time_speed, viewer.visual_settings.day_night,
            viewer.settings_ui.as_ref().is_some_and(|ui| ui.radar_open())));
        if let Some(terrain) = viewer.gpu.as_ref().and_then(|gpu| gpu.earth.get()) {
            terrain.annotate_report(&mut json)?;
        }
        std::fs::write(&path, json)?;
        eprintln!("benchmark JSON: {}", path.display());
    }
    if let Some(error) = viewer.error {
        return Err(error.into());
    }
    Ok(())
}
