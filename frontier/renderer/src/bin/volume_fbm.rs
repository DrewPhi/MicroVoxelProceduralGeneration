//! Standalone volumetric experiment. Shares the engine window and display path.
#[path = "polynomial_ground/window.rs"]
mod window;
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
    out: String,
    audit: usize,
}
#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct View {
    eye: [f32; 4],
    forward: [f32; 4],
    right: [f32; 4],
    up: [f32; 4],
    size: [u32; 4],
    origin: [i32; 4],
}

const SIDE: usize = 225;
const LAYERS: usize = 49;
// At multiples of 1024 every coarse contribution is exactly divisible by
// 1024. Dyadic subdivision preserves the affine interpolant on each simplex.
fn build(origin: IVec3, seed: u32, previous: Option<(IVec3, &[u32])>) -> Vec<u32> {
    let mut a = vec![0u32; SIDE * SIDE * LAYERS];
    std::thread::scope(|s| {
        for (j, slab) in a.chunks_mut(SIDE * SIDE * 8).enumerate() {
            s.spawn(move || {
                for (i, v) in slab.iter_mut().enumerate() {
                    let q = origin
                        + IVec3::new(
                            (i % SIDE) as i32,
                            (j * 8 + i / (SIDE * SIDE)) as i32,
                            (i / SIDE % SIDE) as i32,
                        );
                    if let Some((old, grid)) = previous {
                        let r = (q - old).as_uvec3();
                        if r.x < SIDE as u32 && r.z < SIDE as u32 {
                            // Reuse only density. Empty ancestors depend on the new origin.
                            *v = grid[r.x as usize + SIDE * (r.z as usize + SIDE * r.y as usize)]
                                & 65535;
                            continue;
                        }
                    }
                    let d = field::knot(q.to_array(), seed) - field::TREND * q.y;
                    *v = i16::try_from(d).unwrap() as u16 as u32;
                }
            });
        }
    });
    for y in 0..LAYERS - 1 {
        for z in 0..SIDE - 1 {
            for x in 0..SIDE - 1 {
                let i = x + z * SIDE + y * SIDE * SIDE;
                let mut max = i16::MIN;
                for d in [0, SIDE, SIDE * SIDE, SIDE * SIDE + SIDE] {
                    max = max.max(a[i + d] as i16).max(a[i + d + 1] as i16);
                }
                if i32::from(max) * 1024 + field::bound(10) <= 0 {
                    a[i] |= 1 << 16;
                }
            }
        }
    }
    // Store the largest aligned, entirely empty ancestor on every leaf.
    for level in 1..=4 {
        let n = 1usize << level;
        for y in (0..LAYERS - 1).step_by(n) {
            for z in (0..SIDE - 1).step_by(n) {
                for x in (0..SIDE - 1).step_by(n) {
                    let i = x + z * SIDE + y * SIDE * SIDE;
                    let rows = || {
                        (0..n).flat_map(move |dy| {
                            (0..n).map(move |dz| i + dy * SIDE * SIDE + dz * SIDE)
                        })
                    };
                    if rows().all(|j| a[j..j + n].iter().all(|v| v >> 16 > 0)) {
                        for j in rows() {
                            for v in &mut a[j..j + n] {
                                *v = (*v & 65535) | ((level + 1) << 16);
                            }
                        }
                    }
                }
            }
        }
    }
    a
}
// Keep the active grid bound until its replacement covers both primary
// rays and the sun probes. Only the entering slabs need new noise samples.
#[derive(Default)]
struct Stream {
    data: Option<Vec<u32>>,
    pending: Option<std::thread::JoinHandle<(IVec3, Vec<u32>)>>,
}
impl Stream {
    fn update(&mut self, base: IVec3, origin: IVec3, seed: u32) -> Result<Option<IVec3>> {
        let desired = IVec3::new(base.x - 112, -24, base.z - 112);
        let shift = |from: IVec3| (desired - from).abs().max_element();
        if let Some(job) = &self.pending {
            if !job.is_finished() && shift(origin) <= 16 {
                return Ok(None);
            }
            let (ready, grid) = self
                .pending
                .take()
                .unwrap()
                .join()
                .map_err(|_| "terrain worker failed")?;
            self.data = Some(grid);
            if shift(ready) <= 16 {
                return Ok(Some(ready));
            }
            // A teleport outran the worker. Refill synchronously at the new eye.
            self.data = Some(build(
                desired,
                seed,
                Some((ready, self.data.as_deref().unwrap())),
            ));
            return Ok(Some(desired));
        }
        if self.data.is_none() || shift(origin) > 16 {
            self.data = Some(build(
                desired,
                seed,
                self.data.as_deref().map(|v| (origin, v)),
            ));
            return Ok(Some(desired));
        }
        if shift(origin) >= 12 {
            let grid = self.data.take().unwrap();
            self.pending = Some(std::thread::spawn(move || {
                (desired, build(desired, seed, Some((origin, &grid))))
            }));
        }
        Ok(None)
    }
}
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
        out: "output/fbm.png".into(),
        audit: 0,
    };
    let mut args = std::env::args().skip(1);
    let mut play = false;
    while let Some(k) = args.next() {
        if k == "--play" {
            play = true;
            continue;
        }
        let v = args.next().ok_or("missing value")?;
        match k.as_str() {
            "--size" => {
                let (w, h) = v.split_once('x').ok_or("use WxH")?;
                o.width = w.parse()?;
                o.height = h.parse()?;
            }
            "--eye" => o.eye = position(&v)?,
            "--aim" => o.aim = position(&v)?,
            "--seed" => o.seed = v.parse()?,
            "--frames" => o.frames = v.parse()?,
            "--speed" => o.speed = v.parse()?,
            "--out" => o.out = v,
            "--audit" => o.audit = v.parse()?,
            _ => return Err(format!("unknown argument {k}").into()),
        }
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
fn audit(view: &View, hits: &[u32], stride: usize) {
    // Independent, one-cell-at-a-time rational DDA. Ties cross all touched axes.
    let mut checked = 0;
    let mut visited = 0u64;
    let mut steps = 0u64;
    for h in hits.chunks_exact(8).step_by(stride) {
        let d = [h[4] as i32, h[5] as i32, h[6] as i32];
        let mut cell = [view.eye[0] as i32, view.eye[1] as i32, view.eye[2] as i32];
        let mut n = [1i64; 3];
        let a = d.map(|v| i64::from(v.abs()));
        let len2 = a.iter().map(|v| v * v).sum::<i64>();
        loop {
            visited += 1;
            if field::density(cell, view.size[2]) > 0 {
                assert_eq!(&h[..3], &cell.map(|v| v as u32), "ray {d:?}");
                assert_ne!(h[3], 0);
                break;
            }
            let mut m = 0;
            for j in 1..3 {
                if n[j] * a[m] < n[m] * a[j] {
                    m = j
                }
            }
            let (num, den) = (n[m], a[m]);
            if num as i128 * num as i128 * len2 as i128 > (192000i128 * den as i128).pow(2) {
                assert_eq!(h[3], 0);
                break;
            }
            for j in 0..3 {
                if n[j] * den == num * a[j] {
                    cell[j] += d[j].signum();
                    n[j] += 2;
                }
            }
        }
        checked += 1;
        steps += u64::from(h[7]);
    }
    println!("native CPU ray matches {checked}, CPU cells {visited}, GPU iterations {steps}");
}
async fn run(o: Options, mut preview: Option<Preview>) -> Result<()> {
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
    let count = u64::from(o.width) * u64::from(o.height);
    let diagnostics = if o.audit > 0 { count * 32 } else { 32 };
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
    let src = include_str!("volume_fbm/trace.wgsl");
    let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: None,
        source: wgpu::ShaderSource::Wgsl(src.into()),
    });
    let pipe = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
        label: None,
        layout: None,
        module: &module,
        entry_point: Some("trace"),
        compilation_options: Default::default(),
        cache: None,
    });
    let mut origin = IVec3::splat(i32::MAX / 4);
    let mut binding = None;
    let mut stream = Stream::default();
    assert_eq!(field::bound(10), 28352, "shader tail must match the field");
    let mut frame = 0;
    let mut times = vec![];
    loop {
        let (eye, dir, right, up) = if let Some(p) = preview.as_mut() {
            if p.closing() {
                break;
            }
            p.pose(o.speed)
        } else {
            let dir = (o.aim - o.eye).normalize();
            let right = dir.cross(DVec3::Y).normalize();
            (
                o.eye + dir * (frame as f64 * o.speed / 60.),
                dir,
                right,
                right.cross(dir),
            )
        };
        let cell = (eye * 16.).floor().as_ivec3();
        if !eye.is_finite() || eye.abs().max_element() > 500_000. {
            return Err("preview coordinate outside exact range".into());
        }
        let base = cell >> 10u32;
        let start = Instant::now();
        if let Some(next) = stream.update(base, origin, o.seed)? {
            origin = next;
            let data = stream.data.as_deref().unwrap();
            let grid = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: None,
                usage: wgpu::BufferUsages::STORAGE,
                contents: bytemuck::cast_slice(data),
            });
            binding = Some(
                device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: None,
                    layout: &pipe.get_bind_group_layout(0),
                    entries: &[&camera, &grid, &pixels, &records]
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
            println!(
                "resident_bytes={} foreground_prep_ms={:.2} origin={origin}",
                data.len() * 4,
                start.elapsed().as_secs_f64() * 1000.
            );
        }
        let f = 1. / 3f64.sqrt();
        let view = View {
            eye: cell.as_vec3().extend(96000.).to_array(),
            forward: dir.as_vec3().extend(0.).to_array(),
            right: (right * f * o.width as f64 / o.height as f64)
                .as_vec3()
                .extend(0.)
                .to_array(),
            up: (up * f).as_vec3().extend(0.).to_array(),
            size: [o.width, o.height, o.seed, u32::from(o.audit > 0)],
            origin: origin.extend(0).to_array(),
        };
        let capture = preview
            .as_ref()
            .map_or(frame + 1 == o.frames, Preview::capture);
        let t = if frame == 0 { Instant::now() } else { start };
        queue.write_buffer(&camera, 0, bytemuck::bytes_of(&view));
        let mut enc = device.create_command_encoder(&Default::default());
        {
            let mut pass = enc.begin_compute_pass(&Default::default());
            pass.set_pipeline(&pipe);
            pass.set_bind_group(0, binding.as_ref().unwrap(), &[]);
            pass.dispatch_workgroups(o.width.div_ceil(8), o.height.div_ceil(8), 1);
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
        if frame >= 2 || o.frames < 3 {
            times.push(ms);
        }
        if preview.is_some() && frame % 60 == 59 {
            println!("frame_ms={ms:.2} eye={eye}");
            times.clear();
        }
        if capture {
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
                if o.audit > 0 {
                    audit(&view, hits, o.audit);
                }
                if depths.iter().any(|&d| d < -1.) {
                    return Err("unresolved rays".into());
                }
            }
            readback.unmap();
        }
        frame += 1;
        if (preview.is_none() || o.frames > 1) && frame >= o.frames {
            break;
        }
    }
    if !times.is_empty() {
        times.sort_by(f64::total_cmp);
        println!(
            "n={} mean_ms={:.3} p50_ms={:.3} p95_ms={:.3} max_ms={:.3}",
            times.len(),
            times.iter().sum::<f64>() / times.len() as f64,
            times[times.len() / 2],
            times[times.len() * 95 / 100],
            times.last().unwrap()
        );
    }
    Ok(())
}
