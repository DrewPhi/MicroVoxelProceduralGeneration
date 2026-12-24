//! Metre-distance comparisons for a far canopy where several distinct native
//! cells can map to the same float32 hardware depth.
use crate::{mesh, settings::VisualSettings, Camera, Gpu};
use frontier_world::{
    module_flora, raycast, voxel_size, Cell, FbmParams, FbmRecipe, FbmTerrain, Material, RayHit,
    World,
};

const WIDTH: u32 = 1920;
const HEIGHT: u32 = 1080;
const PIXELS: [(u32, u32); 11] = [
    (1280, 387),
    (1171, 388),
    (1172, 388),
    (1282, 387),
    (1283, 387),
    (1228, 388),
    (1215, 388),
    (1268, 388),
    (960, 100),
    (1500, 850),
    (960, 600),
];

fn fixture() -> (World, Camera) {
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
    let mut camera = Camera { exact: None,
        far: 6000.,
        fov_y: 60.,
        ..Camera::fixture()
    };
    camera.set_explicit_pose(Some([6100., 450., 6940.]), Some([6250., 417., 6946.]));
    (world, camera)
}

fn reference(world: &World, camera: Camera) -> [Option<RayHit>; PIXELS.len()] {
    let forward = camera.direction();
    let right = forward.cross(camera.view_up()).normalize();
    let up = right.cross(forward).normalize();
    let scale = (camera.fov_y.to_radians() * 0.5).tan();
    let right = right * (scale * WIDTH as f32 / HEIGHT as f32);
    let up = up * scale;
    std::array::from_fn(|i| {
        let (x, y) = PIXELS[i];
        let u = (2. * (x as f32 + 0.5) - WIDTH as f32) / WIDTH as f32;
        let v = (HEIGHT as f32 - 2. * (y as f32 + 0.5)) / HEIGHT as f32;
        let ray = (forward + right * u + up * v).normalize().as_dvec3();
        let hit = raycast(
            world,
            camera.position.to_array(),
            ray.to_array(),
            f64::from(camera.far),
        );
        if i < 8 {
            let hit = hit.expect("far canopy ray must have a visible native leaf");
            let source = world.fbm_terrain().unwrap();
            let owner = module_flora::nearby_plants(source, hit.cell).find(|(kind, record)| {
                module_flora::templates()[*kind]
                    .voxel(record.local_cell(hit.cell))
                    .is_some_and(|v| v.material == hit.material)
            });
            assert!(
                hit.distance > 5000. && hit.material == Material::Leaf && owner.is_some(),
                "pixel {x},{y} {hit:?}"
            );
            let (kind, record) = owner.unwrap();
            eprintln!(
                "({x},{y}) {:.6} m, native {:?}, kind {kind}, root {:?}",
                hit.distance, hit.cell, record.root
            );
        }
        hit
    })
}

#[test]
fn far_canopy_pixels_have_canonical_native_hits() {
    let (world, camera) = fixture();
    let rays = reference(&world, camera);
    assert!(rays[8].is_none());
    assert_eq!(rays[9].unwrap().material, Material::Grass);
    assert_eq!(rays[10].unwrap().material, Material::Water);
}

#[test]
#[ignore = "Vulkan, FRONTIER_FLORA_POOLED=1, 1920×1080 exact metre readback"]
fn pooled_far_canopy_distance_matches_native_world_rays() {
    assert!(crate::woodland_volume::render_option(
        "FRONTIER_FLORA_POOLED",
        false
    ));
    assert!(crate::woodland_volume::render_option(
        "FRONTIER_FLORA_STABLE_HITS",
        true
    ));
    let (world, camera) = fixture();
    let rays = reference(&world, camera);
    let settings = VisualSettings {
        view_distance: camera.far,
        native_lattice: true,
        native_detail: true,
        module_flora: true,
        vegetation: true,
        terrain_depth_occlusion: true,
        capture_terrain_distance: true,
        naadf_enabled: false,
        atmosphere: false,
        msaa: 1,
        ..Default::default()
    };
    let mesh = mesh::Mesh {
        vertices: Vec::new(),
        indices: Vec::new(),
        origin: Cell::default(),
        exposed_native_faces: 0,
    };
    let instance = wgpu::Instance::new(&wgpu::InstanceDescriptor {
        backends: wgpu::Backends::VULKAN,
        ..Default::default()
    });
    let mut gpu = pollster::block_on(Gpu::new(
        &instance,
        None,
        Some(wgpu::TextureFormat::Rgba32Float),
        &mesh,
        1,
        false,
        false,
    ))
    .unwrap();
    gpu.configure_visuals(&world, &settings);
    gpu.init_rolling(&world, camera).unwrap();
    assert!(gpu
        .rolling
        .as_ref()
        .unwrap()
        .lattice
        .as_ref()
        .unwrap()
        .flora
        .as_ref()
        .unwrap()
        .visibility
        .is_some());
    let out = std::env::temp_dir().join(format!("frontier-far-canopy-{}.png", std::process::id()));
    gpu.capture(&world, &camera, &out, WIDTH, HEIGHT).unwrap();
    let depth = std::fs::read(out.with_extension("linear_rgb.f32")).unwrap();
    let mask = std::fs::read(out.with_extension("coverage.f32")).unwrap();
    for extension in [
        "png",
        "linear_rgb.f32",
        "depth.f32",
        "coverage.f32",
        "capture.json",
    ] {
        std::fs::remove_file(out.with_extension(extension)).unwrap();
    }
    for ((x, y), hit) in PIXELS.into_iter().zip(rays) {
        let pixel = (y * WIDTH + x) as usize;
        let read = |bytes: &[u8], word: usize| {
            f32::from_le_bytes(bytes[word * 4..word * 4 + 4].try_into().unwrap())
        };
        let covered = read(&mask, pixel) == 1.;
        assert_eq!(covered, hit.is_some(), "covered pixel {x},{y}");
        if let Some(hit) = hit {
            let meters = read(&depth, pixel * 3);
            eprintln!("({x},{y}) GPU {meters:.6}, CPU {:.6} m", hit.distance);
            assert!(
                (f64::from(meters) - hit.distance).abs() < voxel_size(),
                "({x},{y}) GPU {meters}, CPU {hit:?}"
            );
        }
    }
}
