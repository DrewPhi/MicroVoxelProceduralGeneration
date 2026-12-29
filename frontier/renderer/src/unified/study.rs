//! Bounded Earth fixture for the shared ./eval commands.
use super::*;
use crate::Result;
use glam::IVec3;
use scene::Volume;
use serde_json::json;
use std::{fs::File, io::BufWriter, path::Path, time::Instant};

const SEED: u64 = 3744885251;
const SIDE: i32 = 192;
const HEIGHT: i32 = 64;
const WORKERS: usize = 6;

fn encode(c: DVec3) -> [u8; 3] {
    c.to_array()
        .map(|v| (v.clamp(0., 1.).powf(1. / 2.2) * 255.).round() as u8)
}
fn save(path: &Path, frame: &Frame) -> Result<()> {
    let data: Vec<u8> = frame.pixels.iter().flat_map(|p| encode(p.rgb)).collect();
    let mut png = png::Encoder::new(
        BufWriter::new(File::create(path)?),
        frame.width as u32,
        frame.height as u32,
    );
    png.set_color(png::ColorType::Rgb);
    png.set_depth(png::BitDepth::Eight);
    png.write_header()?.write_image_data(&data)?;
    Ok(())
}
fn reference(
    src: &Volume,
    cam: Camera,
    size: [usize; 2],
    n: usize,
    offset: DVec2,
    sun: DVec3,
) -> Frame {
    let [w, h] = size;
    let mut frame = Frame::empty(w, h);
    std::thread::scope(|scope| {
        let rows = h.div_ceil(WORKERS);
        for (k, buf) in frame.pixels.chunks_mut(rows * w).enumerate() {
            scope.spawn(move || {
                for (j, pix) in buf.iter_mut().enumerate() {
                    let base = DVec2::new((j % w) as f64, (k * rows + j / w) as f64)
                        - DVec2::new(w as f64, h as f64) * 0.5
                        + offset;
                    for i in 0..n * n {
                        let uv =
                            base + (DVec2::new((i % n) as f64, (i / n) as f64) + 0.5) / n as f64;
                        let c = src
                            .walk(cam.eye, cam.ray(uv))
                            .map_or(SKY, |(p, f, c)| src.shade(p, f, c, Some(sun)));
                        pix.rgb += c;
                    }
                    pix.rgb /= (n * n) as f64;
                    pix.area = 1.;
                }
            });
        }
    });
    frame
}
fn diff(a: &Frame, b: &Frame) -> serde_json::Value {
    let mut sum = 0.;
    let mut green = 0.;
    let mut max = 0f64;
    let mut codes = 0;
    let mut max_code = 0f64;
    let mut area = 0f64;
    for (p, q) in a.pixels.iter().zip(&b.pixels) {
        area = area.max((p.area - 1.).abs());
        max = max.max((p.rgb - q.rgb).abs().max_element());
        let delta = encode(p.rgb).map(f64::from);
        let rgb = DVec3::from(delta) - DVec3::from(encode(q.rgb).map(f64::from));
        max_code = max_code.max(rgb.abs().max_element());
        sum += rgb.abs().element_sum();
        green += (rgb.y - 0.5 * (rgb.x + rgb.z)).abs();
        codes += usize::from(rgb != DVec3::ZERO);
    }
    let n = a.pixels.len() as f64;
    json!({"max_code":max_code,"rgb_mae":sum/(3.*n),"different_pixels":codes,"green":green/n,"max_linear":max,"max_area_error":area})
}

fn camera(alt: f64, origin: IVec3) -> Camera {
    let rise = alt - 74.;
    let offset = -rise * 85f64.to_radians().cos() / 85f64.to_radians().sin() / 2f64.sqrt();
    Camera::new(
        DVec3::new(11148. + offset, 9.25 + alt, 19126. + offset) * 16. - origin.as_dvec3(),
        45.,
        85.,
        0.,
        360. * 3f64.sqrt(),
    )
}
pub(crate) fn run(mut args: impl Iterator<Item = String>) -> Result<()> {
    let visual = args.next().unwrap() == "visual";
    let out = std::path::PathBuf::from(args.next().unwrap());
    assert!(frontier_world::volume_fbm::earth::enabled());
    let t = Instant::now();
    let world = frontier_habitat::world(SEED);
    let x = 11148 * 16 + 73;
    let z = 19126 * 16 + 73;
    let y = frontier_world::highlands::column(SEED, x as i64, z as i64).ground_top as i32;
    let origin = IVec3::new(x - SIDE / 2, y - HEIGHT / 2, z - SIDE / 2);
    let src = Volume::meadow(SEED, origin, SIDE, HEIGHT);
    let cold = t.elapsed().as_secs_f64() * 1e3;
    let sun = DVec3::new(-0.81, 0.407, 0.43).normalize();
    let t = Instant::now();
    let scene = Scene::build(&src, Some(sun), true);
    let build = t.elapsed().as_secs_f64() * 1e3;
    let mut data = json!({"seed":SEED,"side":SIDE,"height":HEIGHT,"origin":origin.to_array(),
        "source_ms":cold,"lighting_and_runs_ms":build,"run_bytes":scene.bytes()});
    println!("Bounded study {out:?} {data}");
    let gpu = if args.next().as_deref() == Some("gpu") {
        let g = gpu::Gpu::new(&scene)?;
        println!("GPU {} {} bytes", g.name, g.bytes);
        data["gpu"] = json!({"adapter":g.name,"scene_bytes":g.bytes});
        Some(g)
    } else {
        None
    };
    if visual {
        // This equality covers every material colour and air cell before
        // projecting the page path. The independent walk uses scalar queries.
        let scalar = Volume::world(&world, origin, SIDE, HEIGHT);
        assert!(
            src.same_cells(&scalar),
            "bulk pages differ from World::material or plant colours"
        );
        data["source_cells_checked"] = json!(SIDE * SIDE * HEIGHT);
        let plain = Scene::build(&scalar, Some(sun), false);
        let src = scalar;
        for (label, alt, n) in [
            ("near", 14., 192),
            ("mid", 38., 96),
            ("rise", 74., 56),
            ("high", 135., 32),
        ] {
            let cam = camera(alt, origin);
            let size = [n, n];
            let f = Frame::render(&scene, cam, size, 8, WORKERS);
            assert_eq!(unresolved(&f), 0);
            let one = Frame::render(&plain, cam, size, 1, 1);
            assert_eq!(unresolved(&one), 0);
            if let Some(g) = &gpu {
                let raw = g.dispatch(cam, n, true)?.unwrap();
                data[label]["gpu"] = diff(&raw, &f);
                data[label]["unresolved"] = json!(unresolved(&raw));
                save(&out.join(format!("{label}-gpu.png")), &raw)?;
            }
            let retile = diff(&f, &one);
            assert!(retile["max_area_error"].as_f64().unwrap() < 1e-10);
            assert!(retile["max_linear"].as_f64().unwrap() < 1e-10);
            assert_eq!(
                retile["different_pixels"], 0,
                "regrouping changed a display code"
            );
            data[label]["retile"] = retile;
            save(&out.join(format!("{label}-analytic.png")), &f)?;
            for grid in [1, 4, 16] {
                let r = reference(&src, cam, size, grid, DVec2::ZERO, sun);
                let name = format!("reference{}", grid * grid);
                data[label][&name] = diff(&f, &r);
                save(&out.join(format!("{label}-{name}.png")), &r)?;
            }
            println!("{label} {}", data[label]);
        }
        // Cross the old 1.6, 2 and 4.5 cell thresholds while banking and
        // translating. Compare at the same pose, never to the prior frame.
        let mut checked = 0;
        let mut gpu_max = 0f64;
        let mut gpu_changes = 0u64;
        let mut gpu_rejected = 0usize;
        let mut worst = 0f64;
        for width in [1.6, 2., 4.5] {
            for i in -12..=12 {
                let alt = (width + i as f64 * 0.003) * 360. * 3f64.sqrt() / 16.;
                let mut cam = camera(alt, origin);
                cam.eye.x += i as f64 * 0.12;
                cam = Camera::new(cam.eye, 45., 85., i as f64 * 1.75, 360. * 3f64.sqrt());
                let a = Frame::render(&plain, cam, [16, 16], 1, 1);
                let b = Frame::render(&scene, cam, [16, 16], if i % 2 == 0 { 4 } else { 8 }, 2);
                assert_eq!(unresolved(&a) + unresolved(&b), 0);
                let stats = diff(&a, &b);
                assert_eq!(stats["different_pixels"], 0);
                worst = worst.max(stats["max_linear"].as_f64().unwrap());
                checked += a.pixels.len();
                if let Some(g) = &gpu {
                    let raw = g.dispatch(cam, 16, true)?.unwrap();
                    let stats = diff(&raw, &a);
                    gpu_changes += stats["different_pixels"].as_u64().unwrap();
                    gpu_max = gpu_max.max(stats["max_code"].as_f64().unwrap());
                    gpu_rejected += unresolved(&raw);
                }
            }
        }
        data["crossing"] = json!({"poses":75,"checked":checked,"cpu_max_linear":worst,"cpu_changed":0,
            "gpu_tested":gpu.is_some(),"gpu_changed":gpu_changes,"gpu_max_code":gpu_max,"gpu_unresolved":gpu_rejected});
        println!("Regrouping {}", data["crossing"]);
        let mut prior = None;
        let mut prior_gpu = None;
        for i in 0..12 {
            let mut cam = camera(74., origin);
            cam.eye.y += 0.0002 * 16. * i as f64;
            let f = Frame::render(&scene, cam, [56, 56], 8, WORKERS);
            let phase = [(-0.25, -0.25), (0.25, 0.25), (-0.25, 0.25), (0.25, -0.25)][i % 4];
            let r = reference(&src, cam, [56, 56], 1, DVec2::from(phase), sun);
            if let Some((a, b)) = prior {
                data["drift"][i.to_string()] =
                    json!({"analytic":diff(&f,&a),"rotating":diff(&r,&b)});
            }
            if let Some(g) = &gpu {
                let raw = g.dispatch(cam, 56, true)?.unwrap();
                if let Some(prev) = prior_gpu {
                    data["drift"][i.to_string()]["gpu"] = diff(&raw, &prev);
                }
                data["gpu_drift_unresolved"][i.to_string()] = json!(unresolved(&raw));
                prior_gpu = Some(raw);
            }
            prior = Some((f, r));
        }
        println!("Drift step {}", data["drift"]["1"]);
    } else {
        let t = Instant::now();
        let table = overhead::Table::new(&scene);
        data["table_build_ms"] = json!(t.elapsed().as_secs_f64() * 1e3);
        for pitch in [256, 1945, 16384, 105472] {
            let count = 1_000_000;
            let t = Instant::now();
            let mut sum = DVec3::ZERO;
            for i in 0..count {
                let end = SIDE as u64 * overhead::UNIT - pitch;
                let (x, z) = ((i * 197) % end, (i * 983) % end);
                sum += table.mean(x, z, x + pitch, z + pitch);
            }
            std::hint::black_box(sum);
            let ns = t.elapsed().as_secs_f64() * 1e9 / count as f64;
            data["overhead_ns"][pitch.to_string()] = json!(ns);
            println!("Vertical Q10 pitch {pitch} {ns:.2} ns/query");
        }
        for (alt, n) in [(14., 192), (38., 96), (74., 56), (135., 32)] {
            if let Some(g) = &gpu {
                let mut times = Vec::new();
                for i in 0..35 {
                    let mut cam = camera(alt, origin);
                    cam.eye.x += i as f64 * 0.03125;
                    let t = Instant::now();
                    g.dispatch(cam, n, false)?;
                    if i >= 5 {
                        times.push(t.elapsed().as_secs_f64() * 1e3);
                    }
                }
                times.sort_by(f64::total_cmp);
                let raw = g.dispatch(camera(alt, origin), n, true)?.unwrap();
                let name = format!("gpu-{alt}");
                data[&name] = json!({"p50_ms":times[15],"p95_ms":times[28],"max_ms":times[29],"mpix_s":(n*n) as f64/(1000.*times[15]),"unresolved_first":unresolved(&raw)});
                println!("{name} {}", data[&name]);
            }
            for tile in [1, 4, 8, 16] {
                let mut times = Vec::new();
                for i in 0..35 {
                    let mut cam = camera(alt, origin);
                    cam.eye.x += i as f64 * 0.03125;
                    let t = Instant::now();
                    let f = Frame::render(&scene, cam, [n, n], tile, WORKERS);
                    if i >= 5 {
                        times.push(t.elapsed().as_secs_f64() * 1e3);
                    }
                    std::hint::black_box(f);
                }
                times.sort_by(f64::total_cmp);
                let name = format!("h{alt}-tile{tile}");
                data[&name] = json!({"width":n,"p50_ms":times[15],"p95_ms":times[28],"max_ms":times[29],"mpix_s":(n*n) as f64/(1000.*times[15])});
                println!("{name} {}", data[&name]);
            }
        }
    }
    data["sweep"] = sweep_trials(&scene, origin, visual, gpu.as_ref())?;
    std::fs::write(out.join("study.json"), serde_json::to_vec_pretty(&data)?)?;
    Ok(())
}

fn unresolved(f: &Frame) -> usize {
    f.pixels
        .iter()
        .filter(|p| !p.rgb.is_finite() || !p.area.is_finite() || (p.area - 1.).abs() > 1e-4)
        .count()
}

fn sweep_trials(
    scene: &Scene,
    origin: IVec3,
    visual: bool,
    gpu: Option<&gpu::Gpu>,
) -> Result<serde_json::Value> {
    let mut results = json!({});
    for (name, alt, n, displacement) in [
        ("near", 14., 96, DVec3::Y * 0.0022),
        ("drift", 74., 56, DVec3::Y * 0.0022),
        ("climb", 74., 56, DVec3::Y * 0.33),
        ("slide", 74., 56, DVec3::X * 0.03),
        ("walk", 74., 56, DVec3::X * 0.25),
        ("high", 135., 32, DVec3::Y * 0.0022),
    ] {
        let start = Instant::now();
        let Some(cache) = sweep::Cache::new(scene, camera(alt, origin), 16. * displacement, n)
        else {
            results[name] = json!({"rejected":true});
            println!("Sweep {name} exceeded coverage or work limit");
            continue;
        };
        let setup = start.elapsed().as_secs_f64() * 1e3;
        let start = Instant::now();
        let bind = gpu.map(|g| g.upload(&cache));
        let upload = start.elapsed().as_secs_f64() * 1e3;
        let mut row = json!({"build_ms":setup,"n":n,"shift_m":displacement.to_array(),
            "nodes":cache.nodes(),"constant":cache.constant_pixels(),"visits":cache.work,
            "device_bytes":n*n*4+32*cache.nodes().max(1)});
        if gpu.is_some() {
            row["upload_ms"] = json!(upload);
        }
        if visual {
            let mut cpu_delta = 0f64;
            let mut gpu_delta = 0f64;
            let mut codes = 0u64;
            let mut misses = 0usize;
            for i in 0..12 {
                let t = i as f64 / 11.;
                let truth = Frame::render(scene, cache.pose(t), [n, n], 8, WORKERS);
                let f = cache.frame(t, WORKERS);
                let d = diff(&f, &truth);
                assert_eq!(unresolved(&f) + unresolved(&truth), 0);
                assert_eq!(d["different_pixels"], 0, "{name} step {i}: {d}");
                cpu_delta = cpu_delta.max(d["max_linear"].as_f64().unwrap());
                if let (Some(g), Some(b)) = (gpu, &bind) {
                    let f = g.cached(b, n, t, true)?.unwrap();
                    let q = diff(&f, &truth);
                    gpu_delta = gpu_delta.max(q["max_code"].as_f64().unwrap());
                    codes += q["different_pixels"].as_u64().unwrap();
                    misses += unresolved(&f);
                }
            }
            row["checked"] = json!(12 * n * n);
            row["max_linear"] = json!(cpu_delta);
            if gpu.is_some() {
                row["gpu"] = json!({"codes":codes,"worst":gpu_delta,"unresolved":misses});
            }
        } else {
            for backend in ["cpu", "cached_gpu", "direct_gpu"] {
                let mut times = Vec::new();
                for i in 0..35 {
                    let t = i as f64 / 34.;
                    let start = Instant::now();
                    if backend == "cpu" {
                        std::hint::black_box(cache.frame(t, WORKERS));
                    } else if let (Some(g), Some(b)) = (gpu, &bind) {
                        if backend == "cached_gpu" {
                            g.cached(b, n, t, false)?;
                        } else {
                            g.dispatch(cache.pose(t), n, false)?;
                        }
                    } else {
                        break;
                    }
                    if i >= 5 {
                        times.push(start.elapsed().as_secs_f64() * 1e3);
                    }
                }
                if !times.is_empty() {
                    times.sort_by(f64::total_cmp);
                    row[backend] = json!([times[15], times[28], times[29]]);
                }
            }
        }
        println!("Sweep {name} {row}");
        results[name] = row;
    }
    Ok(results)
}
