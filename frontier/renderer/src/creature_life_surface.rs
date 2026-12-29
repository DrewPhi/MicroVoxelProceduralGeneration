//! Habitat policy for native Earth rock. This may tag a dry bed as sand
//! for animal decisions. It never changes physics, materials or occupancy.
use super::*;
use frontier_world::{highlands, volume_fbm::earth};
use glam::DVec2;

struct Weather {
    seed: u32,
    tile: [i32; 2],
    corners: [DVec2; 4],
}

pub(super) fn weather(seed: u32, p: IVec3) -> DVec2 {
    // These are the four 512 m climate knots sampled by trace.wgsl.
    // Nearby paws and herd candidates normally share all four points.
    thread_local! {static LAST: RefCell<Option<Weather>>=const {RefCell::new(None)};}
    let tile = [p.x >> 13, p.z >> 13];
    LAST.with_borrow_mut(|slot| {
        if slot
            .as_ref()
            .is_none_or(|w| w.seed != seed || w.tile != tile)
        {
            let corners = std::array::from_fn(|i| {
                let x = tile[0] + (i as i32 & 1);
                let z = tile[1] + (i as i32 >> 1);
                let raw = earth::climate_point(seed, f64::from(x) * 8., f64::from(z) * 8.);
                DVec2::from_array(raw.map(|v| (v * 65535.).round() / 65535.))
            });
            *slot = Some(Weather {
                seed,
                tile,
                corners,
            });
        }
        let [a, b, c, d] = slot.as_ref().unwrap().corners;
        let x = f64::from(p.x & 8191) / 8192.;
        let z = f64::from(p.z & 8191) / 8192.;
        a.lerp(b, x).lerp(c.lerp(d, x), z)
    })
}

fn ramp(lo: f64, hi: f64, v: f64) -> f64 {
    let t = ((v - lo) / (hi - lo)).clamp(0., 1.);
    t * t * (3. - 2. * t)
}

pub(super) fn classify(w: &World, foot: DVec3, soil: Material) -> Material {
    if soil != Material::Stone || !w.is_highlands() || !earth::enabled() {
        return soil;
    }
    let Some(c) = cell(foot - DVec3::Y * (voxel_size() * 0.5)) else {
        return soil;
    };
    let Some(point) = crate::highland_edits::point(c) else {
        return soil;
    };
    if w.has_cell_override(c)
        || w.fbm_terrain()
            .and_then(|t| t.dirt_runway())
            .is_some_and(|r| {
                let ([x0, z0], [x1, z1]) = r.native_bounds();
                (x0..x1).contains(&c.x) && (z0..z1).contains(&c.z)
            })
        || highlands::material(w.seed(), c) != Material::Stone
        || w.column(c.x, c.z).ground_height_cells() != c.y + 1
    {
        return soil;
    }
    // Same wetness, mobile-sand and snow-balance inputs as Earth's
    // display shader, at the walkable surface. Ignore small colour
    // variations, slope-specific drift and seasonal lighting.
    let p = IVec3::from_array(point);
    let [heat, wet] = weather(w.seed() as u32, p).to_array();
    let y = f64::from(p.y) / 16.;
    let recipe = highlands::recipe(w.seed());
    let noise = |v: IVec3, k| f64::from(recipe.habitat_noise(v.to_array(), k));
    let rain = 0.98 * (wet - 0.5)
        + 0.26 * noise(p + IVec3::new(6713, 821, 3209), 14)
        + 0.23 * noise(p, 12);
    let mobile = ramp(0.62, 0.89, heat) * (1. - ramp(0.07, 0.25, wet)) * (1. - ramp(45., 230., y));
    let cold = ramp(
        -0.17,
        0.46,
        0.5 - heat + 0.76 * noise(p + IVec3::new(817, -3001, 2000), 15),
    );
    let dry = 1. - ramp(-0.35, -0.025, rain);
    let snow = y + 93. * rain + 99. * cold - 2010. * heat - 115. * dry - 94. + 78.;
    if snow >= 340. {
        Material::Snow
    } else if mobile >= 0.45 || (rain <= -0.30 && heat > 0.46 && y < 230.) {
        Material::Sand
    } else {
        soil
    }
}
