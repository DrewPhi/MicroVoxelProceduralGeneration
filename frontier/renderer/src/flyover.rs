//! Opt-in line protocol for offline surveys. A single capture destination
//! doubles as a one-frame mailbox. The caller consumes it before requesting
//! the next frame. Only the explicit garden fixture changes a survey world.
#[path = "flyover_garden.rs"]
mod garden;

use super::{highlands, Camera, Gpu, Result};
use frontier_world::World;
use serde_json::json;
use std::{
    io::{BufRead, Write},
    path::Path,
};

fn valid_depression(down: f64, explicit: bool) -> bool {
    // Fixed flight replays include level flight and climb. Only the
    // automatically raised survey camera needs the downward fan.
    if explicit { (-85. ..=85.).contains(&down) } else { (5. ..=55.).contains(&down) }
}

#[test]
fn highlands_camera_fixed_flights_can_cross_the_horizon() {
    for angle in [-20., 0., 0.572939, 1.718358, 64.] {
        assert!(valid_depression(angle, true));
        assert!(!valid_depression(angle, false));
    }
    for angle in [5., 55.] {
        assert!(valid_depression(angle, false));
    }
    for angle in [90., -90., f64::NAN] {
        assert!(!valid_depression(angle, true));
    }
}

fn roof(world: &World, x: f64, z: f64) -> f64 {
    world
        .column((x * 16.).floor() as i64, (z * 16.).floor() as i64)
        .height_cells()
        .max(0) as f64
        / 16.
}

// Sample a short fan ahead as well as the eye. Keep the central sightline
// clear near the aircraft without selecting for particular biome or relief.
fn altitude(world: &World, x: f64, z: f64, yaw: f64, down: f64, agl: f64) -> f64 {
    let mut y = roof(world, x, z) + agl;
    for d in [48., 128., 240.] {
        for offset in [-0.40, 0., 0.40] {
            let a = yaw + offset;
            y = y.max(roof(world, x + d * a.sin(), z + d * a.cos()) + d * down.tan() + 35.);
        }
    }
    y
}

pub(super) fn run(
    gpu: &mut Gpu,
    mut camera: Camera,
    path: &Path,
    width: u32,
    height: u32,
) -> Result<()> {
    let mut active: Option<World> = None;
    let mut loaded = None;
    let mut post = None;
    let spawn = std::env::var_os("FRONTIER_SURVEY_SPAWN").is_some();
    let close = std::env::var_os("FRONTIER_FLYOVER_CLOSE").is_some();
    let hits = std::env::var_os("FRONTIER_RANGE_HITS");
    let destruction = std::env::var_os("FRONTIER_FLYOVER_GARDEN").is_some();
    let mut garden = None;
    let regime = std::env::var("FRONTIER_SURVEY_WEATHER").ok()
        .map(|s| frontier_runtime::weather::Regime::parse(&s).ok_or("unknown weather regime"))
        .transpose()?;
    let fraction: f32 = std::env::var("FRONTIER_SURVEY_WEATHER_PHASE")
        .ok().map(|s| s.parse()).transpose()?.unwrap_or(0.5);
    let age: u32 = std::env::var("FRONTIER_SURVEY_WEATHER_AGE")
        .ok().map(|s| s.parse()).transpose()?.unwrap_or(148);
    let mut sky_key = None;
    let ceiling = if camera.far > 6000. { 32000. } else { 3500. };
    for line in std::io::stdin().lock().lines() {
        // Preserve the original seven-field survey format. Fixed flight
        // replays can also specify roll in degrees as an eighth field.
        let mut request: serde_json::Value = serde_json::from_str(&line?)?;
        let roll = match request.as_array_mut() {
            Some(fields) if fields.len() == 8 => fields.pop().and_then(|v| v.as_f64())
                .ok_or("invalid survey roll")?,
            _ => 0.,
        };
        let (seed, x, z, agl, bearing, depression, fixed): (
            u32,
            f64,
            f64,
            f64,
            f64,
            f64,
            Option<f64>,
        ) = serde_json::from_value(request)?;
        if x.abs() > 100000.
            || roll.abs() > 180.
            || z.abs() > 100000.
            || !(80. ..=1200.).contains(&agl)
            || !(0. ..=360.).contains(&bearing)
            || !valid_depression(depression, close && fixed.is_some())
            || fixed.is_some_and(|y| y != 0. && !(1. ..=ceiling).contains(&y))
        {
            return Err("invalid flyover pose".into());
        }
        let changed = active.as_ref().is_none_or(|w| w.seed() != u64::from(seed));
        if changed {
            let mut scene = highlands::world(seed.into());
            if spawn {
                super::highlands_play::prepare(&mut scene, None, None)?;
            }
            active = Some(scene);
        }
        let world = active.as_mut().unwrap();
        let (x, z) = if spawn && fixed.is_none() {
            world.highlands_spring.map_or((x, z), |spring| {
                let lip = spring[1].center_m();
                (x + lip[0], z + lip[2])
            })
        } else {
            (x, z)
        };
        // An explicit zero eye altitude is a roof query for planning
        // a flight. Do not load GPU pages or touch the frame mailbox.
        if fixed == Some(0.) {
            println!(
                "FLYOVER {}",
                json!({"seed":seed, "far":camera.far, "roof":roof(world, x, z), "captured":false})
            );
            std::io::stdout().flush()?;
            continue;
        }
        let mut edit = None;
        let (x, z, fixed) = if destruction {
            if spawn || !close || hits.is_none() || (changed && garden.is_some()) {
                return Err("garden requires a single-world native close replay with hits".into());
            }
            if garden.is_none() {
                garden = Some(garden::Garden::find(world, x, z)?);
            }
            let ([x, y, z], record) = garden.as_mut().unwrap().advance(world)?;
            edit = Some(record);
            (x, z, Some(y))
        } else {
            (x, z, fixed)
        };
        let yaw = bearing.to_radians();
        let down = depression.to_radians();
        let y = fixed.unwrap_or_else(|| altitude(world, x, z, yaw, down, agl));
        let clearance = y - roof(world, x, z);
        camera.position = glam::dvec3(x, y, z);
        camera.yaw = yaw as f32;
        camera.pitch = -down as f32;
        camera.roll = roll.to_radians() as f32;
        // A frozen comparison can become buried after a terrain change.
        // Report the failed pose instead of silently relocating the camera.
        // Near-ground film paths supply an explicit eye. Random
        // flyovers always keep the original clearance filter.
        let captured = clearance >= if close && fixed.is_some() { 0.5 } else { 30. };
        let mut native = None;
        if captured {
            if let Some(regime) = regime {
                // Keep the window fixed during the ordinary close flight.
                // Its centre depends only on the seed and region, so an
                // accepted view replays after rejected random candidates.
                let key = (seed, (x / 5120.).round() as i32, (z / 5120.).round() as i32);
                if sky_key != Some(key) {
                    let center = glam::dvec3(5120. * f64::from(key.1), 0., 5120. * f64::from(key.2));
                    gpu.weather_frame = Some(crate::world_weather::survey(world, center, regime, age)?);
                    gpu.weather_fraction = fraction;
                    sky_key = Some(key);
                }
            }
            if loaded != Some(seed) {
                if let Some(scene) = gpu.highlands.as_mut() {
                    scene.survey_seed(world);
                } else {
                    gpu.init_rolling(world, camera)?;
                }
                loaded = Some(seed);
            }
            if destruction {
                gpu.update_rolling(world, camera)?;
                gpu.highlands.as_mut().ok_or("garden requires Highlands")?
                    .settle_survey_light(world)?;
            }
            gpu.capture_with_post(world, &camera, path, width, height, false, &mut post)?;
            if let Some(scene) = &gpu.highlands {
                let mut state = scene.capture_state();
                if let Some(sky) = &gpu.weather_frame {
                    let m = sky.current.metrics;
                    state["forecast"] = json!({
                        "origin_m": sky.current.origin.to_array(),
                        "times_s": [sky.previous.time, sky.current.time],
                        "fraction": gpu.weather_fraction,
                        "clouds": m.cloud_cells,
                        "rain": m.rain_cells,
                        "peak_rain_mm_h": m.peak_rain_mm_h,
                        "peak_updraft_mps": m.updraft_mps,
                        "cloud_layer_m": [m.cloud_base_m, m.cloud_top_m],
                    });
                }
                if let Some(mut record) = edit {
                    record["light"] = scene.survey_light()?;
                    state["garden"] = record;
                }
                if let Some(file) = &hits {
                    state["audit"] = scene.inspect_hits(gpu, Path::new(file), Some(world))?;
                }
                native = Some(state);
            }
        }
        println!(
            "FLYOVER {}",
            json!({"seed":seed,"eye":[x,y,z],"clearance":clearance,
            "direction":camera.direction().to_array(),"far":camera.far,"fov":camera.fov_y,"roll":roll,
            "spring":world.highlands_spring.is_some(),"captured":captured,"native":native})
        );
        std::io::stdout().flush()?;
    }
    Ok(())
}
