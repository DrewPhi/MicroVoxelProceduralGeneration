//! Read seed,x,z triples (whitespace-separated metres) from the flyover
//! survey. These are potential vegetation zones, not terrain switches.
use frontier_world::{highlands, volume_fbm::earth};
use std::io::{self, BufRead};

fn zone(t: f64, m: f64, height: f64) -> &'static str {
    if height <= 0.0 {
        return "marine";
    }
    if t < 0.10 {
        return if height > 300. { "alpine" } else { "tundra" };
    }
    if height < 12. && m > 0.65 {
        return "wetland";
    }
    if m < 0.20 {
        return if t > 0.54 {
            "hot desert"
        } else {
            "cold desert"
        };
    }
    if t < 0.30 {
        return if m < 0.39 { "cold steppe" } else { "boreal" };
    }
    if t < 0.64 {
        if m < 0.38 {
            "grassland"
        } else if m < 0.57 {
            "open woodland"
        } else {
            "temperate forest"
        }
    } else if m < 0.46 {
        "savanna"
    } else if m < 0.67 {
        "seasonal forest"
    } else {
        "rainforest"
    }
}

fn main() {
    assert!(earth::enabled(), "set FRONTIER_EARTH=1");
    println!("seed,x,z,height_m,thermal_index,moisture,potential_zone");
    for line in io::stdin().lock().lines() {
        let line = line.unwrap();
        let mut fields = line.split_whitespace();
        let seed = fields.next().unwrap().parse::<u32>().unwrap();
        let mut coord = || fields.next().unwrap().parse::<f64>().unwrap();
        let (x, z) = (coord(), coord());
        let height = highlands::column(
            seed.into(),
            (x * 16.).floor() as i64,
            (z * 16.).floor() as i64,
        )
        .ground_top as f64
            / 16.;
        // Bilinear sampling of the exact same quantized 512 m knots as the GPU.
        let at = |v: f64| {
            let lower = (v / 512.).floor();
            let f = v / 512. - lower;
            [(lower * 8., 1. - f), ((lower + 1.) * 8., f)]
        };
        let mut temp = 0.;
        let mut rain = 0.;
        for (u, a) in at(x) {
            for (v, b) in at(z) {
                let [heat, wet] = earth::climate(seed, u, v).map(|c| (c * 65535.).round() / 65535.);
                temp += a * b * heat;
                rain += a * b * wet;
            }
        }
        temp -= 0.00125 * (height - 20.).max(0.);
        println!(
            "{seed},{x},{z},{height:.2},{temp:.4},{rain:.4},{}",
            zone(temp, rain, height)
        );
    }
}
