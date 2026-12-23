use frontier_world::{FbmParams, FbmRecipe, FbmTerrain};
use glam::IVec3;
pub const CLIMATE_SIDE: usize = 30;
pub fn climate(origin: IVec3, out: &mut Vec<u32>, seed: u32) {
    if frontier_world::volume_fbm::earth::enabled() {
        for z in 0..CLIMATE_SIDE as i32 {
            for x in 0..CLIMATE_SIDE as i32 {
                let [heat, wet] = frontier_world::volume_fbm::earth::climate(
                    seed,
                    f64::from((origin.x >> 3) + x) * 8.,
                    f64::from((origin.z >> 3) + z) * 8.,
                );
                let encode = |v: f64| (v * 65535.).round() as u32;
                out.push(encode(heat) | (encode(wet) << 16));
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
