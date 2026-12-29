//! Standalone volumetric experiment. Shares the engine window and display path.
#[path = "volume_fbm/certificates.rs"]
mod certificates;
#[path = "polynomial_ground/flight.rs"]
mod flight;
#[path = "volume_fbm/movie.rs"]
mod movie;
#[path = "volume_fbm/route.rs"]
mod route;
#[path = "volume_fbm/scout.rs"]
mod scout;
#[path = "polynomial_ground/window.rs"]
mod window;
use frontier_habitat as habitat;
use frontier_world::volume_fbm as field;
use glam::{DVec3, IVec3};
use std::{fs, path::Path, time::Instant};
use wgpu::util::DeviceExt;
use window::{Display, Preview};
type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;
struct Options {
    width: u32,
    height: u32,
    eye: DVec3,
    aim: DVec3,
    seed: u32,
    frames: u32,
    speed: f64,
    turn: Option<f64>,
    pan: Option<f64>,
    out: String,
    audit: usize,
    survey: bool,
    exact: bool,
    beam: u32,
    stats: bool,
    reflections: bool,
    cache: bool,
    packed: bool,
    temporal: bool,
    adaptive: bool,
    predict: bool,
    alpine: bool,
    oblique: bool,
    wild: bool,
    highlands: bool,
    sun: Option<(f32, f32)>,
    clouds: Option<f32>,
    wind: Option<glam::Vec2>,
    time: f32,
    movie: Option<String>,
    fps: u32,
    route: Option<route::Route>,
    scouted_atlas: Option<Vec<u32>>,
    mid_eye: Option<DVec3>,
    mid_aim: Option<DVec3>,
    end_eye: Option<DVec3>,
    end_aim: Option<DVec3>,
    trees: bool,
    split: u32,
    auto_split: bool,
}
#[path = "../native_eye.rs"]
mod native_eye;
use native_eye::NativeEye;
include!("volume_fbm/grid.rs");
fn position(s: &str) -> Result<DVec3> {
    let v = s
        .split(',')
        .map(str::parse::<f64>)
        .collect::<std::result::Result<Vec<_>, _>>()?;
    Ok(DVec3::from_array(
        v.try_into().map_err(|_| "expected x,y,z")?,
    ))
}
fn main() -> Result<()> {
    let mut o = Options {
        width: 640,
        height: 360,
        eye: DVec3::new(-780., 490., -840.),
        aim: DVec3::new(0., 140., 100.),
        seed: 19,
        frames: 1,
        speed: 20.,
        turn: None,
        pan: None,
        out: "output/fbm.png".into(),
        audit: 0,
        survey: false,
        exact: false,
        beam: 0,
        stats: false,
        reflections: false,
        cache: false,
        packed: false,
        temporal: false,
        adaptive: false,
        predict: false,
        alpine: false,
        oblique: false,
        wild: false,
        highlands: false,
        sun: None,
        clouds: None,
        wind: None,
        time: 0.,
        movie: None,
        fps: 60,
        route: None,
        scouted_atlas: None,
        mid_eye: None,
        mid_aim: None,
        end_eye: None,
        end_aim: None,
        trees: false,
        split: 0,
        auto_split: false,
    };
    let mut args = std::env::args().skip(1);
    let mut play = false;
    let mut fly_through = false;
    let mut explicit_speed = false;
    let mut find = None;
    let mut explicit_pose = false;
    while let Some(k) = args.next() {
        if k == "--fly-through" {
            fly_through = true;
            continue;
        }
        if k == "--packed" {
            o.packed = true;
            continue;
        }
        if k == "--temporal" {
            o.temporal = true;
            continue;
        }
        if k == "--adaptive" {
            o.adaptive = true;
            continue;
        }
        if k == "--predict" {
            o.predict = true;
            continue;
        }
        if k == "--trees" {
            o.trees = true;
            o.packed = true;
            continue;
        }
        if k == "--wild" || k == "--highlands" {
            o.highlands |= k == "--highlands";
            o.packed = true;
            o.wild = true;
            o.oblique = true;
            o.alpine = true;
            continue;
        }
        if k == "--oblique" {
            o.oblique = true;
            continue;
        }
        if k == "--alpine" {
            o.alpine = true;
            continue;
        }
        if k == "--cache" {
            o.cache = true;
            continue;
        }
        if k == "--reflections" {
            o.reflections = true;
            continue;
        }
        if k == "--stats" {
            o.stats = true;
            continue;
        }
        if k == "--exact" {
            o.exact = true;
            continue;
        }
        if k == "--certificates" {
            o.survey = true;
            continue;
        }
        if k == "--play" {
            play = true;
            continue;
        }
        let v = args.next().ok_or("missing value")?;
        explicit_pose |= matches!(
            k.as_str(),
            "--eye" | "--aim" | "--mid-eye" | "--mid-aim" | "--end-eye" | "--end-aim"
        );
        explicit_speed |= k == "--speed";
        match k.as_str() {
            "--find" => find = Some(v),
            "--route" => o.route = Some(route::Route::parse(&fs::read_to_string(v)?)?),
            "--split" => {
                o.auto_split = v == "auto";
                o.split = if o.auto_split { 100 } else { v.parse()? };
            }
            "--beam" => o.beam = v.parse()?,
            "--size" => {
                let (w, h) = v.split_once('x').ok_or("use WxH")?;
                o.width = w.parse()?;
                o.height = h.parse()?;
            }
            "--eye" => o.eye = position(&v)?,
            "--aim" => o.aim = position(&v)?,
            "--sun" => {
                let (az, el) = v
                    .split_once(',')
                    .ok_or("use --sun AZIMUTH,ELEVATION in degrees")?;
                o.sun = Some((az.parse()?, el.parse()?));
            }
            "--wind" => {
                let (x, z) = v
                    .split_once(',')
                    .ok_or("use --wind X,Z in metres per second")?;
                let wind = glam::Vec2::new(x.parse()?, z.parse()?);
                if !wind.is_finite() || wind.length() > 36. {
                    return Err("wind speed must be at most 36 m/s".into());
                }
                o.wind = Some(wind);
            }
            "--mid-eye" => o.mid_eye = Some(position(&v)?),
            "--mid-aim" => o.mid_aim = Some(position(&v)?),
            "--end-eye" => o.end_eye = Some(position(&v)?),
            "--end-aim" => o.end_aim = Some(position(&v)?),
            "--movie" => o.movie = Some(v),
            "--fps" => o.fps = v.parse()?,
            "--time" => o.time = v.parse()?,
            "--clouds" => o.clouds = Some(v.parse()?),
            "--seed" => o.seed = v.parse()?,
            "--frames" => o.frames = v.parse()?,
            "--pan" => o.pan = Some(v.parse()?),
            "--turn" => o.turn = Some(v.parse()?),
            "--speed" => o.speed = v.parse()?,
            "--out" => o.out = v,
            "--audit" => o.audit = v.parse()?,
            _ => return Err(format!("unknown argument {k}").into()),
        }
    }
    if let Some(pan) = o.pan {
        if play
            || fly_through
            || explicit_speed
            || o.frames < 2
            || o.turn.is_some()
            || o.route.is_some()
            || o.end_eye.is_some()
            || o.end_aim.is_some()
            || !(-360.0..=360.).contains(&pan)
        {
            return Err("--pan requires a stationary headless camera, at least two frames and -360 to 360 degrees".into());
        }
    }
    if fly_through
        && (find.as_deref() != Some("arch")
            || play
            || o.turn.is_some()
            || explicit_speed
            || o.frames < 2)
    {
        return Err("--fly-through requires --find arch and at least two headless frames without --speed or --turn".into());
    }
    if let Some(name) = find {
        if !o.highlands || o.route.is_some() || explicit_pose {
            return Err("--find uses a Highlands camera without other pose flags".into());
        }
        o.scouted_atlas = o.trees.then(|| habitat::models(true));
        (o.eye, o.aim) = scout::find(&name, o.seed, o.scouted_atlas.as_deref())?;
        if fly_through {
            // Keep the horizontal plane fixed throughout the native-cell
            // clearance check and the flight, even on diagonal paths.
            o.speed = ((o.aim - o.eye).length() + scout::BEYOND) * f64::from(o.fps)
                / f64::from(o.frames - 1);
        }
        let point = |v: DVec3| format!("{},{},{}", v.x, v.y, v.z);
        println!(
            "found {name} --seed {} --eye {} --aim {}",
            o.seed,
            point(o.eye),
            point(o.aim)
        );
    }
    if let Some(turn) = o.turn {
        if play
            || o.route.is_some()
            || o.end_eye.is_some()
            || o.end_aim.is_some()
            || !(-360.0..=360.).contains(&turn)
        {
            return Err(
                "--turn requires headless flight with a fixed initial pose and -360 to 360 degrees"
                    .into(),
            );
        }
    }
    if o.route.is_some() && (play || explicit_pose || explicit_speed) {
        return Err("--route provides the full headless camera path".into());
    }
    if !(1..=240).contains(&o.fps) {
        return Err("fps must be in 1..=240".into());
    }
    if (o.mid_eye.is_some() && o.end_eye.is_none()) || (o.mid_aim.is_some() && o.end_aim.is_none())
    {
        return Err("a midpoint needs the corresponding --end-eye or --end-aim".into());
    }
    if play && (o.movie.is_some() || o.end_eye.is_some() || o.end_aim.is_some()) {
        return Err("scripted motion and movie export use headless mode".into());
    }
    if !(0.0..=86400.0).contains(&o.time) || (o.time != 0. && o.wind.is_none()) {
        return Err("--time requires --wind and 0 to 86400 seconds".into());
    }
    if o.reflections && o.wind.is_none() {
        return Err("--reflections requires --highlands with --wind".into());
    }
    if o.wind.is_some() && !o.highlands {
        return Err("use --highlands for --wind".into());
    }
    if !o.highlands && (o.sun.is_some() || o.clouds.is_some()) {
        return Err("use --highlands for sun and cloud controls".into());
    }
    let (az, el) = o.sun.unwrap_or((172., 28.));
    let cover = o.clouds.unwrap_or(0.45);
    if !az.is_finite() || !(1.0..=90.0).contains(&el) || !(0.0..=1.0).contains(&cover) {
        return Err("sun elevation must be 1–90 degrees and cloud cover 0–1".into());
    }
    if o.trees && (o.survey || o.predict) {
        return Err("tree traversal supports --audit but not --predict or --certificates".into());
    }
    if o.packed {
        o.cache = true;
    }
    if (o.adaptive || o.temporal || o.auto_split) && o.beam == 0 {
        o.beam = 8;
    }
    if ![0, 2, 4, 8, 16].contains(&o.beam) {
        return Err("beam must be 0,2,4,8 or 16".into());
    }
    if o.survey && o.audit == 0 {
        return Err("--certificates requires --audit STRIDE".into());
    }
    if !o.speed.is_finite()
        || !o.aim.is_finite()
        || o.width == 0
        || o.height == 0
        || o.width > 4096
        || o.height > 4096
        || o.frames == 0
        || !(o.eye - o.aim).cross(DVec3::Y).length().is_normal()
    {
        return Err("invalid frame or pose".into());
    }
    if play {
        window::play(o)
    } else {
        pollster::block_on(run(o, None))
    }
}
fn image(path: &Path, w: u32, h: u32, words: &[u32]) -> Result<()> {
    if let Some(p) = path.parent() {
        fs::create_dir_all(p)?;
    }
    let mut out = png::Encoder::new(fs::File::create(path)?, w, h);
    out.set_color(png::ColorType::Rgb);
    out.set_depth(png::BitDepth::Eight);
    let mut rgb = Vec::new();
    for p in words.chunks_exact(2) {
        rgb.extend_from_slice(&p[1].to_le_bytes()[..3]);
    }
    out.write_header()?.write_image_data(&rgb)?;
    Ok(())
}
fn save_frame(o: &Options, words: &[u32], hits: &[u32]) -> Result<()> {
    let count = words.len() / 2;
    image(Path::new(&o.out), o.width, o.height, words)?;
    let depths = words
        .chunks_exact(2)
        .map(|v| f32::from_bits(v[0]))
        .collect::<Vec<_>>();
    println!(
        "{} hits={} farthest_m={:.3} unresolved={}",
        o.out,
        depths.iter().filter(|&&d| d >= 0.).count(),
        depths.iter().copied().fold(0f32, f32::max),
        depths.iter().filter(|&&d| d < -1.).count()
    );
    if o.stats {
        use std::hash::{DefaultHasher, Hasher};
        let mut digest = DefaultHasher::new();
        for pixel in words.chunks_exact(2) {
            digest.write_u32(pixel[0]);
        }
        for h in hits.chunks_exact(8) {
            // Ignore miss endpoints and work counters, which can legitimately vary.
            digest.write_u32(h[3] & 1);
            if h[3] & 1 != 0 {
                digest.write(bytemuck::cast_slice(&h[..3]));
            }
        }
        println!("geometry_depth={:016x}", digest.finish());
        digest.write(bytemuck::cast_slice(words));
        println!("geometry_depth_color={:016x}", digest.finish());
        let sum = |idx| {
            hits.chunks_exact(8).map(|h| u64::from(h[idx])).sum::<u64>() as f64 / count as f64
        };
        println!("steps_per_pixel={:.3}", sum(7));
        let mut steps: Vec<_> = hits.chunks_exact(8).map(|h| h[7]).collect();
        steps.sort_unstable();
        let percentile = |p: usize| steps[(steps.len() - 1) * p / 100];
        let resumed = hits.chunks_exact(8).filter(|h| h[3] & 2 != 0).count();
        println!(
            "steps_p50={} p95={} p99={} max={} resumed_pixels={}",
            percentile(50),
            percentile(95),
            percentile(99),
            steps.last().unwrap(),
            resumed
        );
    }
    if depths.iter().any(|&d| d < -1.) {
        return Err("unresolved rays".into());
    }
    Ok(())
}
fn audit(
    view: &View,
    hits: &[u32],
    stride: usize,
    survey: bool,
    recipe: field::Recipe,
    vegetation: Option<habitat::Audit>,
    ocean: Option<&frontier_renderer::OceanField>,
) {
    let mut stats = certificates::Survey::default();
    // Independent, one-cell-at-a-time rational DDA. Ties cross all touched axes.
    let mut sampler = field::Sampler::new(recipe);
    let mut sea_hits = 0;
    let mut tree_hits = 0;
    let mut stone_hits = 0;
    let mut overhangs = 0;
    let mut tile_overhangs = 0usize;
    let mut checked = 0;
    let mut visited = 0u64;
    let mut steps = 0u64;
    for h in hits.chunks_exact(8).step_by(stride) {
        let d = [h[4] as i32, h[5] as i32, h[6] as i32];
        let mut cell = [view.eye[0] as i32, view.eye[1] as i32, view.eye[2] as i32];
        if survey {
            stats.ray(
                IVec3::from_array(cell),
                IVec3::from_array(d),
                &mut sampler,
                (h[3] & 1 != 0).then(|| IVec3::new(h[0] as i32, h[1] as i32, h[2] as i32)),
                recipe.highlands,
            );
            continue;
        }
        let submerged = |p: [i32; 3]| {
            ocean.is_some_and(|sea| {
                let y = p[1] + 1440;
                y < -sea.limit()
                    || (y < sea.limit() && y < sea.delta(p[0] as i64, p[2] as i64, 4096))
            })
        };
        let start_wet = submerged(cell);
        let mut water = 0u32;
        let mut cursor = habitat::Cursor::default();
        let mut n = [1i64; 3];
        let a = d.map(|v| i64::from(v.abs()));
        let len2 = a.iter().map(|v| v * v).sum::<i64>();
        loop {
            visited += 1;
            let tree = vegetation
                .as_ref()
                .and_then(|v| v.lookup(IVec3::from_array(cell), &mut sampler, &mut cursor));
            if let Some(site) = tree {
                let stone = site.is_stone();
                stone_hits += usize::from(stone);
                tree_hits += usize::from(!stone);
                if !stone && (site.root.y >> 8) < (cell[1] >> 8) {
                    overhangs += 1;
                    tile_overhangs += usize::from((cell[1] >> 8) & 3 == 0);
                }
            }
            if tree.is_some() || sampler.partial(cell, field::LAST) > 0 {
                assert_eq!(&h[..3], &cell.map(|v| v as u32), "ray {d:?} site {tree:?}");
                assert_ne!(h[3] & 1, 0);
                break;
            }
            if water == 0 && ocean.is_some() && submerged(cell) != start_wet {
                water = n.iter().map(|a| (a / 2) as u32).sum();
                sea_hits += 1;
            }
            let mut m = 0;
            for j in 1..3 {
                if n[j] * a[m] < n[m] * a[j] {
                    m = j
                }
            }
            let (num, den) = (n[m], a[m]);
            if num as i128 * num as i128 * len2 as i128 > (192000i128 * den as i128).pow(2) {
                assert_eq!(h[3] & 1, 0);
                break;
            }
            for j in 0..3 {
                if n[j] * den == num * a[j] {
                    cell[j] += d[j].signum();
                    n[j] += 2;
                }
            }
        }
        assert_eq!(h[3] >> 2, water, "water crossing for ray {d:?}");
        checked += 1;
        steps += u64::from(h[7]);
    }
    if survey {
        stats.report();
        return;
    }
    if ocean.is_some() {
        println!("ocean crossings={sea_hits}");
    }
    if vegetation.is_some() {
        println!("plant intersections={tree_hits}");
        if recipe.highlands {
            println!("mineral intersections={stone_hits}");
            println!("crowns crossing 16m={overhangs}, crossing 64m={tile_overhangs}");
        }
    }
    println!("native CPU ray matches {checked}, CPU cells {visited}, GPU iterations {steps}");
}
async fn run(mut o: Options, mut preview: Option<Preview>) -> Result<()> {
    let instance = wgpu::Instance::new(&wgpu::InstanceDescriptor {
        backends: wgpu::Backends::VULKAN,
        ..Default::default()
    });
    let surface = preview
        .as_ref()
        .map(|p| instance.create_surface(p.window.clone()))
        .transpose()?;
    let adapter = instance
        .request_adapter(&wgpu::RequestAdapterOptions {
            compatible_surface: surface.as_ref(),
            ..Default::default()
        })
        .await
        .ok_or("no Vulkan adapter")?;
    eprintln!("{:?}", adapter.get_info());
    let (device, queue) = adapter
        .request_device(&wgpu::DeviceDescriptor::default(), None)
        .await?;
    let camera = device.create_buffer(&wgpu::BufferDescriptor {
        label: None,
        size: std::mem::size_of::<View>() as u64,
        usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    let mut ocean = frontier_renderer::Ocean::default();
    let mut water_clock = Instant::now();
    let mut weather_time = 0.0f64;
    let waves = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("shared native wave field"),
        size: std::mem::size_of::<frontier_renderer::OceanField>() as u64,
        usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    let count = u64::from(o.width) * u64::from(o.height);
    let diagnostics = if o.stats || o.audit > 0 {
        count * 32
    } else {
        32
    };
    if diagnostics > u64::from(device.limits().max_storage_buffer_binding_size) {
        return Err("audit buffer too large".into());
    }
    let storage = |size| {
        device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
            mapped_at_creation: false,
        })
    };
    let pixels = storage(count * 8);
    let records = storage(diagnostics);
    let nx = o.width.div_ceil(o.beam.max(1));
    let ny = o.height.div_ceil(o.beam.max(1));
    let child = o.beam.max(2) / 2;
    let cx = o.width.div_ceil(child);
    let cy = o.height.div_ceil(child);
    let prefix_bytes = if o.beam == 0 {
        48
    } else {
        u64::from(nx * ny + if o.adaptive { cx * cy } else { 0 }) * 48
    };
    if prefix_bytes > u64::from(device.limits().max_storage_buffer_binding_size) {
        return Err("beam history exceeds binding limit".into());
    }
    let prefixes = storage(prefix_bytes);
    let readback = device.create_buffer(&wgpu::BufferDescriptor {
        label: None,
        size: count * 8 + diagnostics,
        usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    let mut display = match surface {
        Some(s) => Some(Display::new(
            s,
            &adapter,
            &device,
            preview.as_ref().unwrap(),
            &camera,
            &pixels,
        )?),
        _ => None,
    };
    let queue_bytes = if o.split > 0 { 144 + count * 16 } else { 160 };
    let geometry_bytes = if o.temporal || o.reflections {
        count * 16
    } else {
        16
    };
    if geometry_bytes > u64::from(device.limits().max_storage_buffer_binding_size) {
        return Err("geometry history exceeds binding limit".into());
    }
    if queue_bytes > u64::from(device.limits().max_storage_buffer_binding_size) {
        return Err("ray queue exceeds binding limit".into());
    }
    let work = device.create_buffer(&wgpu::BufferDescriptor {
        label: None,
        size: queue_bytes,
        usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    let geometry = storage(geometry_bytes);
    let (az, el) = o.sun.unwrap_or((172., 28.));
    let cover = o.clouds.unwrap_or(0.45);
    let (z, x) = az.to_radians().sin_cos();
    let (y, r) = el.to_radians().sin_cos();
    let sun = glam::Vec3::new(x * r, y, z * r);
    let mut atlas = if o.trees {
        o.scouted_atlas
            .take()
            .unwrap_or_else(|| habitat::models(o.highlands))
    } else {
        vec![0]
    };
    if o.trees && o.highlands {
        habitat::shadow_maps(&mut atlas, sun);
    }
    let plants = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
        label: Some("native flora"),
        usage: wgpu::BufferUsages::STORAGE,
        contents: bytemuck::cast_slice(&atlas),
    });
    let src = format!(
        "const TOP:i32={}; const ATLAS_VARIANTS:u32={}u;\n{}\n{}",
        field::earth::top(), habitat::ATLAS_VARIANTS,
        include_str!("volume_fbm/trace.wgsl"),
        concat!(include_str!("../ocean_field.wgsl"), include_str!("volume_fbm/static_weather.wgsl"))
    );
    let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: None,
        source: wgpu::ShaderSource::Wgsl(src.into()),
    });
    let make_pipe = |resume: bool, bounce: bool, layout: Option<&wgpu::PipelineLayout>| {
        device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: None,
            layout,
            module: &module,
            entry_point: Some("trace"),
            compilation_options: wgpu::PipelineCompilationOptions {
                constants: &[
                    ("REFLECTIONS".into(), f64::from(bounce)),
                    ("DEFER_WATER".into(), f64::from(o.reflections && !bounce)),
                    ("OCEAN".into(), f64::from(o.wind.is_some())),
                    ("EXACT".into(), f64::from(o.exact)),
                    ("WIDTH".into(), f64::from(o.beam)),
                    ("TREES".into(), f64::from(o.trees)),
                    ("CACHE".into(), f64::from(o.cache)),
                    ("PACKED".into(), f64::from(o.packed)),
                    ("ADAPTIVE".into(), f64::from(o.adaptive)),
                    ("PREDICT".into(), f64::from(o.predict)),
                    ("SPLIT".into(), f64::from(o.split)),
                    ("AUTO_SPLIT".into(), f64::from(o.auto_split)),
                    ("RESUME".into(), f64::from(resume)),
                    ("TEMPORAL".into(), f64::from(o.temporal)),
                    ("WILD".into(), f64::from(o.wild)),
                    ("HIGHLANDS".into(), f64::from(o.highlands)),
                    ("EARTH".into(), f64::from(field::earth::enabled() && o.highlands)),
                    ("CURVE".into(), f64::from(field::CURVE)),
                    ("ALPINE".into(), f64::from(o.alpine)),
                ]
                .into(),
                ..Default::default()
            },
            cache: None,
        })
    };
    let pipe = make_pipe(false, false, None);
    let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: None,
        bind_group_layouts: &[&pipe.get_bind_group_layout(0)],
        push_constant_ranges: &[],
    });
    let auxiliary = |name| {
        device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some(name),
            layout: Some(&layout),
            module: &module,
            entry_point: Some(name),
            compilation_options: wgpu::PipelineCompilationOptions {
                constants: &[
                    ("WIDTH".into(), f64::from(o.beam)),
                    ("TREES".into(), f64::from(o.trees)),
                    ("WILD".into(), f64::from(o.wild)),
                    ("HIGHLANDS".into(), f64::from(o.highlands)),
                    ("EARTH".into(), f64::from(field::earth::enabled() && o.highlands)),
                    ("CURVE".into(), f64::from(field::CURVE)),
                    ("PACKED".into(), f64::from(o.packed)),
                    ("TEMPORAL".into(), f64::from(o.temporal)),
                ]
                .into(),
                ..Default::default()
            },
            cache: None,
        })
    };
    let resume = (o.split > 0).then(|| make_pipe(true, false, Some(&layout)));
    let reflections = o.reflections.then(|| make_pipe(false, true, Some(&layout)));
    let prepass = (o.beam > 0).then(|| auxiliary("beam"));
    let refine = o.adaptive.then(|| auxiliary("refine"));
    let lighting = o
        .highlands
        .then(|| (auxiliary("roofMap"), auxiliary("illuminate")));
    let expand = o.cache.then(|| auxiliary("expand"));
    let mut origin = IVec3::splat(i32::MAX / 4);
    let mut binding = None;
    let mut cache: Option<wgpu::Buffer> = None;
    let publish = o.cache.then(|| publish_pipeline(&device));
    let mut active_grid = None;
    let mut stream = Stream::default();

    let recipe = field::Recipe {
        seed: o.seed,
        oblique: o.oblique,
        wild: o.wild,
        highlands: o.highlands,
    };
    assert_eq!(field::bound(10), 28352, "shader tail must match the field");
    let mut previous = None;
    let mut frame = 0;
    let mut times = vec![];
    // Match the polynomial viewer's eight warmup frames on shared tracks.
    let warmup = if o.turn.is_some() { 8 } else { 2 };
    let mut movie = if let Some(path) = &o.movie {
        if path == &o.out {
            return Err("movie and still output paths must differ".into());
        }
        Some(movie::Movie::open(
            Path::new(path),
            o.width,
            o.height,
            o.fps,
        )?)
    } else {
        None
    };
    loop {
        let (eye, dir, right, up) = if let Some(p) = preview.as_mut() {
            if p.closing() {
                break;
            }
            p.pose(o.speed)
        } else if let Some(turn) = o.turn {
            let pose = flight::pose(o.eye, o.aim, o.speed, turn, o.fps, o.frames, frame);
            if !pose.2.is_finite() {
                return Err("invalid turn direction".into());
            }
            pose
        } else {
            let (eye, dir) = if let Some(route) = &o.route {
                let u = frame as f64 / o.frames.saturating_sub(1).max(1) as f64;
                let (eye, target) = route.pose(u);
                (eye, (target - eye).normalize())
            } else if let Some(pan) = o.pan {
                // Rotate around the vertical axis. Keep the subject centered
                // at the midpoint and ease to rest at the two ends.
                let u = f64::from(frame) / f64::from(o.frames - 1);
                let angle = pan.to_radians() * (u * u * (3. - 2. * u) - 0.5);
                let dir = glam::DQuat::from_rotation_y(angle) * (o.aim - o.eye).normalize();
                (o.eye, dir)
            } else if o.end_eye.is_some() || o.end_aim.is_some() {
                let u = frame as f64 / o.frames.saturating_sub(1).max(1) as f64;
                // The middle point is a position on the path at half time,
                // not an off-curve Bezier handle. Existing linear tracks
                // keep their original floating-point operations.
                let point = |start: DVec3, mid: Option<DVec3>, end: Option<DVec3>| {
                    let end = end.unwrap_or(start);
                    let chord = start.lerp(end, u);
                    match mid {
                        None => chord,
                        Some(middle) => {
                            chord + (middle - start.lerp(end, 0.5)) * (4. * u * (1. - u))
                        }
                    }
                };
                let eye = point(o.eye, o.mid_eye, o.end_eye);
                let target = point(o.aim, o.mid_aim, o.end_aim);
                (eye, (target - eye).normalize())
            } else {
                let dir = (o.aim - o.eye).normalize();
                (
                    o.eye + dir * (frame as f64 * o.speed / f64::from(o.fps)),
                    dir,
                )
            };
            let right = dir.cross(DVec3::Y).normalize();
            if !right.is_finite() {
                return Err(format!("invalid camera direction at frame {frame}").into());
            }
            (eye, dir, right, right.cross(dir))
        };
        let cell = (eye * 16.).floor().as_ivec3();
        if !eye.is_finite() || eye.abs().max_element() > 500_000. {
            return Err("preview coordinate outside exact range".into());
        }
        let base = cell >> 10u32;
        let start = Instant::now();
        let mut refresh = false;
        let mut bricks = 0;
        let mut slot_upload = None;
        if let Some((next, upload)) = stream.update(&device, base, origin, recipe, o.cache)? {
            refresh = true;
            origin = next;
            let prepared = stream.data.as_ref().unwrap();
            let data = &prepared.density;
            let grid = &upload.grid;
            let mut bytes = 4;
            if o.cache {
                let (count, capacity) = prepared.local_counts();
                bricks = count;
                bytes = ((SIDE * SIDE * layers()) as u64
                    + 2
                    + (if o.trees {
                        if o.highlands {
                            98
                        } else {
                            72
                        }
                    } else if o.packed {
                        64
                    } else {
                        126
                    }) * u64::from(capacity))
                    * 4;
            }
            if o.highlands {
                bytes += (SIDE * SIDE * (layers() + 1) * 4) as u64;
            }
            if bytes > u64::from(device.limits().max_storage_buffer_binding_size) {
                return Err("cache exceeds device limit, use without --cache".into());
            }
            if cache.as_ref().is_none_or(|b| b.size() != bytes) {
                cache = Some(device.create_buffer(&wgpu::BufferDescriptor {
                    label: None,
                    size: bytes,
                    usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
                    mapped_at_creation: false,
                }));
            }
            let buffer = cache.as_ref().unwrap();
            println!("updated_bricks={bricks} cache_bytes={bytes}");
            binding = Some(
                device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: None,
                    layout: &pipe.get_bind_group_layout(0),
                    entries: &[
                        &camera, grid, &pixels, &records, &prefixes, buffer, &geometry, &work,
                        &plants, &waves,
                    ]
                    .map(|b| b.as_entire_binding())
                    .into_iter()
                    .enumerate()
                    .map(|(binding, resource)| wgpu::BindGroupEntry {
                        binding: binding as u32,
                        resource,
                    })
                    .collect::<Vec<_>>(),
                }),
            );
            if o.cache {
                slot_upload = Some(upload);
            }
            println!(
                "resident_bytes={} foreground_prep_ms={:.2} origin={origin} frame={frame}",
                data.len() * 4,
                start.elapsed().as_secs_f64() * 1000.
            );
        }
        let f = 1. / 3f64.sqrt();
        let mut view = View {
            eye: cell.as_vec3().extend(96000.).to_array(),
            forward: dir.as_vec3().extend(0.).to_array(),
            right: (right * f * o.width as f64 / o.height as f64)
                .as_vec3()
                .extend(0.)
                .to_array(),
            up: (up * f).as_vec3().extend(0.).to_array(),
            size: [o.width, o.height, o.seed, u32::from(o.audit > 0 || o.stats)],
            origin: origin.extend(0).to_array(),
            sunlight: sun.extend(cover).to_array(),
            drift: [0.; 4],
            weather: [1.,0.,0.,0.],
            shadow: [0.;4],
            crowns: [[0;4];128],
            // The standalone viewer's audit shoots from native cell centres.
            native: NativeEye { cell: cell.extend(0).to_array(), phase: [1 << 18; 4] },
            previous_patch: [0; 4],
            sky_controls: [0.; 4],
            current_patch: [0; 4],
            solver: [[0.; 4]; 3],
        };
        let capture = preview
            .as_ref()
            .map_or(frame + 1 == o.frames, Preview::capture);
        let t = if frame == 0 { Instant::now() } else { start };
        if let Some(wind) = o.wind {
            let now = Instant::now();
            let dt = if frame == 0 {
                o.time
            } else if preview.is_some() {
                (now - water_clock).as_secs_f32()
            } else {
                1. / o.fps as f32
            };
            water_clock = now;
            weather_time += f64::from(dt);
            // Wind transports the cloud sheet in native cells. Fine
            // surface ripples drift at a fraction of the wind speed.
            let flow = (wind.as_dvec2() * (16. * weather_time)).as_vec2();
            view.drift = [flow.x, flow.y, wind.x, wind.y];
            ocean.advance(eye, u64::from(o.seed), dt, |_| wind);
            queue.write_buffer(&waves, 0, bytemuck::bytes_of(&ocean.field));
        }
        // Interactive and movie frames consume color only. Depth exports
        // and diagnostics always trace the real bottom. A different wave
        // envelope or a switch to full depth invalidates a clipped miss.
        let opaque_limit =
            (o.wind.is_some() && !capture && !o.stats && o.audit == 0).then(|| ocean.field.limit());
        // Terrain edits would also require a scene revision.
        let key = (view.eye, view.forward, view.right, view.up, opaque_limit);
        let reuse = o.temporal && previous == Some(key);
        previous = Some(key);
        view.origin[3] = i32::from(reuse) | (i32::from(opaque_limit.is_some()) << 1);
        queue.write_buffer(&camera, 0, bytemuck::bytes_of(&view));
        let mut enc = device.create_command_encoder(&Default::default());
        if let Some(update) = slot_upload {
            update.publish(
                &device,
                &mut enc,
                publish.as_ref().unwrap(),
                active_grid.as_ref(),
                cache.as_ref().unwrap(),
                bricks,
            );
            active_grid = Some(update.grid);
        }
        if o.split > 0 {
            enc.clear_buffer(&work, 0, Some(4));
        }
        {
            let mut pass = enc.begin_compute_pass(&Default::default());
            if let Some((roof, light)) = &lighting {
                if refresh {
                    pass.set_pipeline(roof);
                    pass.set_bind_group(0, binding.as_ref().unwrap(), &[]);
                    pass.dispatch_workgroups(29, 29, 1);
                    pass.set_pipeline(light);
                    pass.dispatch_workgroups(29, 57, (layers() as u32).div_ceil(4));
                }
            }
            if let Some(kernel) = &expand {
                if bricks > 0 {
                    pass.set_pipeline(kernel);
                    pass.set_bind_group(0, binding.as_ref().unwrap(), &[]);
                    pass.dispatch_workgroups(256, bricks.div_ceil(256), 1);
                }
            }
            if !reuse {
                if let Some(pre) = &prepass {
                    pass.set_pipeline(pre);
                    pass.set_bind_group(0, binding.as_ref().unwrap(), &[]);
                    pass.dispatch_workgroups(nx.div_ceil(8), ny.div_ceil(8), 1);
                }
                if let Some(kernel) = &refine {
                    pass.set_pipeline(kernel);
                    pass.set_bind_group(0, binding.as_ref().unwrap(), &[]);
                    pass.dispatch_workgroups(cx.div_ceil(8), cy.div_ceil(8), 1);
                }
            }
            pass.set_pipeline(&pipe);
            pass.set_bind_group(0, binding.as_ref().unwrap(), &[]);
            pass.dispatch_workgroups(o.width.div_ceil(8), o.height.div_ceil(8), 1);
            if !reuse {
                if let Some(tail) = &resume {
                    pass.set_pipeline(tail);
                    pass.dispatch_workgroups(o.width.div_ceil(8), o.height.div_ceil(8), 1);
                }
            }
            if let Some(pipe) = &reflections {
                pass.set_pipeline(pipe);
                pass.dispatch_workgroups(o.width.div_ceil(8), o.height.div_ceil(8), 1);
            }
        }
        let present = if let Some(d) = display.as_mut() {
            d.draw(&device, &preview.as_ref().unwrap().window, &mut enc)?
        } else {
            None
        };
        queue.submit([enc.finish()]);
        if let Some(p) = present {
            p.present();
        }
        device.poll(wgpu::Maintain::Wait);
        let ms = t.elapsed().as_secs_f64() * 1000.;
        if frame == 0 || bricks > 0 {
            println!("dispatch_ms={ms:.2}");
        }
        if frame >= warmup || o.frames <= warmup {
            times.push(ms);
        }
        if preview.is_some() && frame % 60 == 59 {
            println!("frame_ms={ms:.2} eye={eye}");
            times.clear();
        }
        if capture || movie.is_some() {
            let mut enc = device.create_command_encoder(&Default::default());
            enc.copy_buffer_to_buffer(&pixels, 0, &readback, 0, count * 8);
            enc.copy_buffer_to_buffer(&records, 0, &readback, count * 8, diagnostics);
            queue.submit([enc.finish()]);
            let (tx, rx) = std::sync::mpsc::channel();
            readback
                .slice(..)
                .map_async(wgpu::MapMode::Read, move |r| tx.send(r).unwrap());
            device.poll(wgpu::Maintain::Wait);
            rx.recv()??;
            {
                let buffer = readback.slice(..).get_mapped_range();
                let (words, hits) =
                    bytemuck::cast_slice::<_, u32>(&buffer).split_at(count as usize * 2);
                if let Some(writer) = &mut movie {
                    // Every ray begins in the eye cell. Warn on a solid
                    // crossing along the track, including a single frame
                    // within a native twig. Submerged shots remain valid.
                    if words[0] == 0 {
                        eprintln!("Camera inside a solid at frame {frame}, eye={eye}");
                    }
                    writer.frame(words)?;
                }
                if capture {
                    save_frame(&o, words, hits)?;
                    if o.audit > 0 {
                        audit(
                            &view,
                            hits,
                            o.audit,
                            o.survey,
                            recipe,
                            o.trees.then(|| habitat::Audit {
                                atlas: &atlas,
                                climate: &stream.data.as_ref().unwrap().density
                                    [SIDE * SIDE * layers()..],
                                origin,
                                recipe,
                            }),
                            o.wind.map(|_| &ocean.field),
                        );
                    }
                }
            }
            readback.unmap();
        }
        frame += 1;
        if (preview.is_none() || o.frames > 1) && frame >= o.frames {
            break;
        }
    }
    if let Some(writer) = movie {
        writer.finish()?;
        println!("captured {} frames at {} fps", o.frames, o.fps);
    } else if !times.is_empty() {
        times.sort_by(f64::total_cmp);
        println!(
            "n={} mean_ms={:.3} p50_ms={:.3} p95_ms={:.3} max_ms={:.3} p99_ms={:.3}",
            times.len(),
            times.iter().sum::<f64>() / times.len() as f64,
            times[times.len() / 2],
            times[times.len() * 95 / 100],
            times.last().unwrap(),
            times[times.len() * 99 / 100]
        );
    }
    Ok(())
}
