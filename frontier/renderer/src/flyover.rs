//! Opt-in line protocol for offline surveys. A single capture destination
//! doubles as a one-frame mailbox. The caller consumes it before requesting
//! the next frame. No clock, simulation, appearance or world mutations.
use super::{highlands, Camera, Gpu, Result};
use frontier_world::World;
use serde_json::json;
use std::{
    io::{BufRead, Write},
    path::Path,
};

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
    let ceiling = if camera.far > 6000. { 32000. } else { 3500. };
    for line in std::io::stdin().lock().lines() {
        let (seed, x, z, agl, bearing, depression, fixed): (
            u32,
            f64,
            f64,
            f64,
            f64,
            f64,
            Option<f64>,
        ) = serde_json::from_str(&line?)?;
        if x.abs() > 100000.
            || z.abs() > 100000.
            || !(80. ..=1200.).contains(&agl)
            || !(0. ..=360.).contains(&bearing)
            || !(5. ..=55.).contains(&depression)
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
        let world = active.as_ref().unwrap();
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
        let yaw = bearing.to_radians();
        let down = depression.to_radians();
        let y = fixed.unwrap_or_else(|| altitude(world, x, z, yaw, down, agl));
        let clearance = y - roof(world, x, z);
        camera.position = glam::dvec3(x, y, z);
        camera.yaw = yaw as f32;
        camera.pitch = -down as f32;
        // A frozen comparison can become buried after a terrain change.
        // Report the failed pose instead of silently relocating the camera.
        // Near-ground film paths supply an explicit eye. Random
        // flyovers always keep the original clearance filter.
        let captured = clearance >= if close && fixed.is_some() { 0.5 } else { 30. };
        if captured {
            if loaded != Some(seed) {
                if let Some(scene) = gpu.highlands.as_mut() {
                    scene.survey_seed(world);
                } else {
                    gpu.init_rolling(world, camera)?;
                }
                loaded = Some(seed);
            }
            gpu.capture_with_post(world, &camera, path, width, height, false, &mut post)?;
        }
        println!(
            "FLYOVER {}",
            json!({"seed":seed,"eye":[x,y,z],"clearance":clearance,
            "direction":camera.direction().to_array(),"far":camera.far,"fov":camera.fov_y,
            "spring":world.highlands_spring.is_some(),"captured":captured})
        );
        std::io::stdout().flush()?;
    }
    Ok(())
}
