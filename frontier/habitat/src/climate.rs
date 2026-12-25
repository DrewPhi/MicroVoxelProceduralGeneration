use frontier_world::{FbmParams, FbmRecipe, FbmTerrain};
use glam::IVec3;
pub const CLIMATE_SIDE: usize = 30;
pub fn earth_climate(seed: u32, x: i32, z: i32) -> u32 {
    earth_knot(seed, x, z, frontier_world::volume_fbm::earth::climate)
}
pub fn earth_knot(
    seed: u32,
    x: i32,
    z: i32,
    sample: impl FnOnce(u32, f64, f64) -> [f64; 2],
) -> u32 {
    let [heat, wet] = sample(seed, f64::from(x) * 8., f64::from(z) * 8.);
    let encode = |v: f64| (v * 65535.).round() as u32;
    encode(heat) | (encode(wet) << 16)
}
pub fn climate(origin: IVec3, out: &mut Vec<u32>, seed: u32) {
    if frontier_world::volume_fbm::earth::enabled() {
        for z in 0..CLIMATE_SIDE as i32 {
            for x in 0..CLIMATE_SIDE as i32 {
                out.push(earth_climate(
                    seed,
                    (origin.x >> 3) + x,
                    (origin.z >> 3) + z,
                ));
            }
        }
        return;
    }
    let weather = FbmTerrain::new(
        seed.into(),
        FbmParams {
            recipe: FbmRecipe::Eroded,
            ..Default::default()
        },
    )
    .unwrap();
    // A global 512 m climate lattice with a halo for bilinear interpolation.
    for z in 0..CLIMATE_SIDE as i32 {
        for x in 0..CLIMATE_SIDE as i32 {
            let [_, warmth, moisture] = weather.sample_climate_surface(
                f64::from((origin.x >> 3) + x) * 512.,
                f64::from((origin.z >> 3) + z) * 512.,
            );
            let encode = |v: f64| (v.clamp(0., 1.) * 65535.).round() as u32;
            out.push(encode(warmth) | (encode(moisture) << 16));
        }
    }
}
