//! Locate candidate landscapes without rendering. These labels only select
//! viewpoints. No seed, camera or survey label feeds back into generation.
use frontier_world::{highlands, volume_fbm::earth};

fn main() {
    assert!(earth::enabled(), "set FRONTIER_EARTH=1");
    let mut args = std::env::args().skip(1);
    let mut state: u32 = args.next().map(|a| a.parse().unwrap()).unwrap_or(68);
    let count: usize = args.next().map(|a| a.parse().unwrap()).unwrap_or(64);
    let mut draw = || {
        state = state.wrapping_mul(1664525).wrapping_add(1013904223);
        state
    };
    println!("seed,x,z,altitude,heat,wet,basalt,spring,ice,runoff");
    for _ in 0..count {
        let seed = draw();
        let mut offset = || ((draw() >> 28) as i32 - 8) * 128;
        let (ox, oz) = (offset(), offset());
        for z in (oz + 4..oz + 124).step_by(4) {
            for x in (ox + 4..ox + 124).step_by(4) {
                let [lava, recharge, ice, flow] = earth::landscape(seed, x, z);
                // Include systematic controls as well as rare combinations.
                if x % 16 != 0 || z % 16 != 0 {
                    if recharge < 0.14 && ice < 0.57 && lava < 0.75 && flow < 0.85 {
                        continue;
                    }
                }
                let [heat, wet] = earth::climate(seed, x.into(), z.into());
                let h = highlands::column(seed.into(), i64::from(x) * 1024, i64::from(z) * 1024)
                    .ground_top as f64
                    / 16.;
                println!("{seed},{},{},{h:.2},{heat:.3},{wet:.3},{lava:.3},{recharge:.3},{ice:.3},{flow:.3}",x*64,z*64);
            }
        }
    }
}
