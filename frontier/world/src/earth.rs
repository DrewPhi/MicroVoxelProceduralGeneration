//! Regional controls for the Earth experiment. All noise is volumetric.
//! Only the low-frequency 64 m density knots change. The same bounded
//! detail tail, support search and exact occupancy tests apply on both paths.
use super::{karst, lattice, TREND};
use std::sync::OnceLock;

pub fn enabled() -> bool {
    static ACTIVE: OnceLock<bool> = OnceLock::new();
    *ACTIVE.get_or_init(|| std::env::var("FRONTIER_EARTH").as_deref() == Ok("1"))
}

fn ramp(a: f64, b: f64, v: f64) -> f64 {
    let t = ((v - a) / (b - a)).clamp(0., 1.);
    t * t * (3. - 2. * t)
}
fn noise(seed: u32, p: [f64; 3]) -> f64 {
    lattice(p.map(|v| v.floor() as i32), p.map(|v| v - v.floor()), seed) / 128.
}

// The axes of folding rotate with the seed. Lengths are in control knots.
// Displacement couples long, bending divides to smaller side ridges.
fn province(seed: u32, [x, y, z]: [f64; 3]) -> (f64, f64, f64) {
    let (a, b) = match (seed.wrapping_mul(0x5bd1e995) >> 29) & 3 {
        0 => (0.8, 0.6),
        1 => (0.6, -0.8),
        2 => (0.96, -0.28),
        _ => (0.28, 0.96),
    };
    let u = x * a + z * b;
    let v = z * a - x * b;
    let n = |salt, p| noise(seed ^ salt, p);
    let shelf = n(0x51e63, [u / 238. + 1.73, y / 170. + 0.46, v / 217. - 2.81]);
    let belt = n(0x8275c, [x / 95. + 2.68, y / 112. - 0.39, z / 113. + 1.57]);
    let warp = n(0x7382c, [u / 36. + 0.17, y / 61. + 0.73, v / 29. - 0.33]);
    let arc = n(
        0x7131d,
        [
            (u + warp * 14.) / 34. + 0.42,
            y / 40. + 0.24,
            v / 93. + 1.65,
        ],
    );
    // A sharp divide with long shoulders, rather than a flat cap.
    let fold = (1.04 - (arc * arc + 0.0006).sqrt() * 1.64).max(0.);
    let rough = ramp(-0.29, 0.34, belt + 0.24 * warp);
    let continental = shelf + 0.14 * warp;
    let low = 115. + 165. * continental + 57. * warp - 320. * ramp(0.06, 0.65, -continental);
    let uplift = rough * (116. + 618. * fold * fold) + 54. * belt;
    (low + uplift, rough, fold)
}

pub(super) fn rock(q: [i32; 3], seed: u32, detail: i32) -> i32 {
    let [x, y, z] = q.map(f64::from);
    let (base, rough, fold) = province(seed, [x, y, z]);
    // Broad plains compress relief normal to the surface. This also
    // suppresses excessive 16 m ripples without removing any octaves.
    let hard = rough * (0.50 + 0.50 * fold);
    let scale = 0.035 + 0.43 * hard * hard + 0.085 * rough;
    let gain = 1. + 2.6 * (1. - rough).powi(2);
    let side = noise(
        seed ^ 0x13a7f,
        [x / 8.1 + z / 15., y / 19. + 0.28, z / 8.1 - x / 15.],
    );
    let spur = (0.32 - side.abs()) * hard * 297.;
    // Stepped side valleys cut back into the main divide. The thalweg
    // bends with the rock volume. At low elevations these turn into
    // tidal inlets. No artificial source blocks or hanging water sheets.
    let shear = noise(
        seed ^ 0x9139c,
        [x / 16. - z / 35., y / 36. + 0.76, z / 14. + x / 27.],
    );
    let axis = noise(
        seed ^ 0x1ec37,
        [
            (x + 4. * shear) / 53.,
            y / 93. + 0.45,
            (z + side * 2.2) / 43.,
        ],
    );
    let distance = (axis + 0.024 * side).abs();
    let floor = 1. - ramp(0.012, 0.107, distance);
    let bank = 1. - ramp(0.035, 0.31, distance);
    // Resistant mountain belts retain steep ribs between joint sets.
    // Keep the fractures coherent through depth, with cross joints that
    // split a long crest into individual pinnacles. Softer belts stay round.
    let mut relief = base + spur + detail as f64 * scale / 3.;
    if hard > 0.44 {
        let granite = noise(
            seed ^ 0x8ac91,
            [x / 62. + 0.43, y / 81. - 0.17, z / 59. + 0.76],
        );
        let strength = ramp(0.44, 0.85, hard) * ramp(-0.37, 0.31, granite);
        if strength > 0. {
            let joint = noise(
                seed ^ 0x4b9d3,
                [(x + 0.43 * z) / 3.7, y / 31. + 0.3, (z - 0.43 * x) / 9.3],
            );
            let cross = noise(
                seed ^ 0x712db,
                [(x - 0.67 * z) / 8.1, y / 27. - 0.6, (z + 0.67 * x) / 3.2],
            );
            let blade = (1. - 2.65 * (joint + 0.23 * side).abs()).max(0.);
            let saddle = (1. - 2.15 * cross.abs()).max(0.);
            relief +=
                strength * (268. * blade * blade + 115. * saddle * blade - 82. * saddle - 49.);
        }
    }
    let coast = 1. - ramp(85., 285., relief);
    let widening = 0.23 + 0.18 * shear;
    let scour = widening * bank + (1. - widening) * floor;
    let valley = coast * (relief + 29.).clamp(0., 190.) + (1. - coast) * (112. + 87. * rough);
    let mut meters = relief - 90. - scour * valley;
    // A pair of unequal channels can rejoin on a low floodplain. Both
    // branches share the valley axis. Bars emerge where the valley widens.
    if coast > 0. && distance < 0.32 && relief > -10. {
        let alluvium = coast * ramp(-10., 34., relief) * (1. - ramp(0.19, 0.32, distance));
        let split = ramp(-0.19, 0.54, shear + 0.37 * side) * alluvium;
        let line = axis + 0.024 * side;
        let left = (line + 0.063 * split).abs();
        let right = (line - (0.091 + 0.023 * side) * split).abs();
        let channel = 1. - ramp(0.008, 0.068, left.min(right * 1.48));
        let bar = 1. - ramp(0.07, 0.23, distance);
        let bed = (1. - bar) * relief + bar * (4. + 7. * side) - channel * 26.;
        meters += split * (bed - 90. - meters);
    }
    // Wind deposits sand only on low-gradient dry plains. Use the same
    // volumetric moisture and heat bands as the climate sampler. Warping
    // bends the crests and the short lee face follows the prevailing wind.
    if rough < 0.65 && meters > -94. && meters < 225. {
        let (temp, wet) = bands(seed, x, y, z);
        let plain = (1. - ramp(0.16, 0.65, rough)) * (1. - ramp(90., 225., meters));
        let sand =
            plain * ramp(-0.09, 0.26, temp) * ramp(0.09, 0.42, -wet) * ramp(-94., -60., meters);
        if sand > 0. {
            let wind = if seed & 1 == 0 {
                0.8 * x + 0.6 * z
            } else {
                -0.6 * x + 0.8 * z
            };
            let phase = (wind / 5.3 + 0.77 * side + 0.46 * shear + y / 46.).rem_euclid(1.);
            let crest = (phase / 0.68).min((1. - phase) / 0.32);
            meters += sand * (crest * crest * 36. - 7.);
        }
        // Flatten the wettest low ground toward sea level. Leave low
        // hummocks above shallow interconnected pools where banks dip.
        let marsh = plain * ramp(0.09, 0.45, wet) * (1. - ramp(3., 32., (meters + 90.).abs()));
        meters += marsh * (-0.91 * (meters + 90.) + 7. * side + 3. * shear);
    }
    let trend = TREND * q[1];
    let mass = (3. * meters * gain - trend as f64 * (gain - 1.)).round() as i32;
    let carved = if hard > 0.25 {
        let cut = karst(q, seed, mass);
        mass + ((cut - mass) as f64 * ramp(0.25, 0.9, hard) * 0.50) as i32
    } else {
        mass
    };
    carved.clamp(-3488, 3488)
}

// Prevailing flow crosses the actual province field at several upstream
// distances. Temperatures here are sea-level values, not snow coverage.
fn bands(seed: u32, x: f64, y: f64, z: f64) -> (f64, f64) {
    let heat = noise(
        seed ^ 0x7926b,
        [x / 245. + 1.9, 0.22 + y / 236., z / 204. + 2.6],
    );
    let wet = noise(
        seed ^ 0x4992d,
        [x / 144. + 0.32, 0.86 + y / 159., z / 163. + 1.21],
    );
    (heat, wet)
}

pub fn climate(seed: u32, x: f64, z: f64) -> [f64; 2] {
    let mean = |x, z| province(seed, [x, 0., z]).0.max(0.);
    let local = mean(x, z);
    let (dx, dz) = if seed & 1 == 0 {
        (0.8, 0.6)
    } else {
        (-0.6, 0.8)
    };
    let mut lift: f64 = 0.;
    let mut barrier: f64 = 0.;
    for d in [12., 29., 65., 134.] {
        let h = mean(x - d * dx, z - d * dz);
        lift = lift.max((local - h) / (1. + d / 36.));
        barrier = barrier.max((h - local) / (1. + d / 90.));
    }
    let (heat, wet) = bands(seed, x, 0., z);
    let coastal = noise(seed ^ 0xffa71, [x / 50. + 0.4, 0.21, z / 58. - 1.2]);
    // Local maritime influence tempers extremes. Continental interiors
    // lose available soil water to evaporation in the hottest regions.
    let marine = 1. - ramp(0., 170., local);
    let warmth = 0.51 + (1.03 - 0.18 * marine) * heat + 0.10 * coastal;
    let evaporation = 0.135 * ramp(0.57, 0.98, warmth) * (1. - marine);
    let humidity = 0.51 + 0.90 * wet + 0.14 * coastal + 0.10 * marine + 0.0011 * lift
        - 0.0013 * barrier
        - evaporation;
    [warmth.clamp(0., 1.), humidity.clamp(0., 1.)]
}
