//! Regional controls for the Earth experiment. All noise is volumetric.
//! Earth uses a face-connected support test before expanding the 64 m
//! knots and a separate bounded detail spectrum. Both paths classify
//! the sign of the full density at native cell coordinates.
#[path = "caverns.rs"]
mod caverns;
#[path = "drainage.rs"]
mod drainage;
#[path = "landforms.rs"]
mod landforms;
use super::{karst, lattice, TREND};
use std::sync::OnceLock;

// Grid starts at -24. Keep the interval count divisible by 16 so
// aligned empty ancestors never straddle the allocation.
pub const TOP: i32 = 56;
pub fn top() -> i32 {
    if enabled() {
        TOP
    } else {
        24
    }
}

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

// A retained core has a face path to bedrock. Walk down until blocked,
// then allow two horizontal steps around an opening. Every suffix of an
// accepted path is itself accepted. A weak fringe cannot be a bridge.
pub(super) fn rooted(p: [i32; 3], value: impl Fn([i32; 3]) -> i32) -> i32 {
    const CORE: i32 = 28;
    fn path(mut p: [i32; 3], sideways: u32, at: &impl Fn([i32; 3]) -> i32) -> bool {
        if at(p) < CORE {
            return false;
        }
        while p[1] > -11 {
            let mut below = p;
            below[1] -= 1;
            if at(below) < CORE {
                return sideways > 0
                    && super::neighbors(p)
                        .filter(|q| q[1] == p[1])
                        .any(|q| path(q, sideways - 1, at));
            }
            p = below;
        }
        true
    }
    let v = value(p);
    if p[1] <= -11 || v <= -CORE {
        return v;
    }
    let attached = if v >= CORE {
        path(p, 2, &value)
    } else {
        super::neighbors(p).any(|q| path(q, 2, &value))
    };
    if attached {
        v
    } else {
        -40
    }
}

// The axes of folding rotate with the seed. Lengths are in control knots.
// Displacement couples long, bending divides to smaller side ridges.
// Dimensionless controls fitted on independent 1 km survey squares.
const ACTIVITY_BIAS: f64 = -0.265;
const DECAY: f64 = 3.65;
const HILL_FRACTION: f64 = 0.027;
const RESIDUAL: f64 = 0.002;
const FILL: f64 = 0.55;

struct Province {
    youth: f64,
    base: f64,
    rough: f64,
    fold: f64,
    u: f64,
    v: f64,
    warp: f64,
}

fn province(seed: u32, point: [f64; 3]) -> Province {
    province_interval::<false>(seed, point, 0.)
}

// The interval variant evaluates the same fields at y=28 with an
// outward error bound covering every knot from 0 through 55. Each
// axis of a smoothstep-interpolated lattice in [-1,1] has derivative
// at most 2 * 1.5. The warp also moves the first coordinate of arc.
fn province_interval<const BOUND: bool>(seed: u32, point: [f64; 3], radius: f64) -> Province {
    sample_province::<BOUND>(seed, point, radius, |_, salt, p| noise(seed ^ salt, p))
}

#[inline]
fn sample_province<const BOUND: bool>(
    seed: u32,
    [x, y, z]: [f64; 3],
    radius: f64,
    mut n: impl FnMut(usize, u32, [f64; 3]) -> f64,
) -> Province {
    // Anchor the deformation around the upper slopes (12 control intervals).
    // Reduce vertical drift there while preserving the broad ridge position.
    let y = 0.46 * 12. + (y - 12.) * 0.14;
    let (a, b) = match (seed.wrapping_mul(0x5bd1e995) >> 29) & 3 {
        0 => (0.8, 0.6),
        1 => (0.6, -0.8),
        2 => (0.96, -0.28),
        _ => (0.28, 0.96),
    };
    let u = x * a + z * b;
    let v = z * a - x * b;
    let shelf = n(
        0,
        0x51e63,
        [u / 238. + 1.73, y / 170. + 0.46, v / 217. - 2.81],
    );
    let belt = n(
        1,
        0x8275c,
        [x / 95. + 2.68, y / 112. - 0.39, z / 113. + 1.57],
    );
    let warp = n(2, 0x7382c, [u / 36. + 0.17, y / 61. + 0.73, v / 29. - 0.33]);
    let arc = noise(
        seed ^ 0x7131d,
        [
            (u + warp * 14.) / 34. + 0.42,
            y / 40. + 0.24,
            v / 93. + 1.65,
        ],
    );
    let plate = n(3, 0x3319c, [u / 390. + 0.56, y / 155., v / 540. - 0.21]);
    // An asymmetric fold has a steep forelimb and a longer back slope.
    // Reverse polarity along strike as stresses rotate across the belt.
    // The interval version always takes the gentlest possible flank.
    let compression = if BOUND {
        1.24
    } else {
        1.24 + 0.74 * ramp(-0.086, 0.086, arc * (0.47 + 0.71 * belt - 0.31 * warp))
    };
    // A square of raw knots extends by at most du on both rotated
    // axes, including slack for roundoff. Radius zero preserves the
    // original point bound. Only the bound path ever widens a region.
    let dx = if BOUND && radius > 0. {
        radius + 0.00001
    } else {
        0.
    };
    let du = dx * (a.abs() + b.abs());
    let (shelf, belt, warp, arc, plate) = if BOUND {
        let dy = 0.14 * 28. + 0.00001;
        let dw = 3. * dy / 61. + 3. * (du / 36. + du / 29.);
        let da = 3. * (dy / 40. + dw * 14. / 34. + du / 34. + du / 93.);
        (
            shelf + 3. * dy / 170. + 3. * (du / 238. + du / 217.),
            belt + 3. * dy / 112. + 3. * (dx / 95. + dx / 113.),
            warp + dw,
            (arc.abs() - da).max(0.),
            plate + 3. * dy / 155. + 3. * (du / 390. + du / 540.),
        )
    } else {
        (shelf, belt, warp, arc, plate)
    };
    // A sharp divide with long shoulders, rather than a flat cap.
    let fold = (1.02 - (arc * arc + 0.00015).sqrt() * compression).max(0.);
    let rough = ramp(-0.29, 0.34, belt + 0.24 * warp);
    // The large plate field crosses several folds. Recently active belts
    // renew relief faster than weathering can remove it. Independent rock
    // age and wetter climate speed up decay on dormant plates.
    let force = ramp(-0.48, 0.59, plate + 0.23 * belt + ACTIVITY_BIAS);
    let tectonics = force.powi(3);
    let youth = if BOUND {
        // Decay can only attenuate uplift. The small residual hills
        // survive even on an entirely inactive plate.
        tectonics + (1. - tectonics) * HILL_FRACTION
    } else {
        let age = n(4, 0x7831a, [u / 338. + 0.4, y / 135., v / 287. - 0.8]);
        let wet = moisture_band(&mut n, x, y, z);
        let elapsed = (0.78 + 0.63 * age) * (1. - tectonics);
        let resistance = 1. + 0.30 * belt;
        let remaining = (-DECAY * elapsed * (1. + 0.48 * wet) / resistance).exp();
        tectonics + HILL_FRACTION * (1. - tectonics) * remaining
    };
    let rough = rough * youth;
    let local = |value: f64| {
        if BOUND {
            value.max(0.)
        } else {
            value * (0.07 + 0.93 * youth)
        }
    };

    // Broad continental platforms can be high without being rugged.
    // Neither factor can decrease in the upward interval estimate.
    let craton = n(5, 0x4eb91, [u / 815., y / 210. + 0.31, v / 920.])
        + if BOUND {
            3. * 3.921 / 210. + 3. * (du / 815. + du / 920.)
        } else {
            0.
        };
    // Subside entire margins together. Former mountain crests can form
    // island chains across drowned shelves. Both the foundation and the
    // erosion graph inherit this datum; the air bound stays monotone.
    let subsidence = 0.62 * ramp(0.19, 0.74, -craton);
    let continental = shelf + 0.14 * local(warp) - subsidence;
    let platform = 640. * ramp(-0.12, 0.58, shelf) * ramp(-0.22, 0.67, craton);
    let low = platform + 119. + 165. * continental + 57. * local(warp)
        - 320. * ramp(0.06, 0.65, -continental);
    // Regionally varying uplift and broad, connected folded shoulders.
    // Uplift broadens the shoulders of the tallest ranges. Old belts
    // retain subdued relief while orogenic cores gain kilometre-scale mass.
    let high = ramp(-0.13, 0.74, plate + 0.32 * belt + 0.25 * warp);
    // With a fold slightly above one, dropping the small negative
    // shoulder term keeps the interval monotone in both arguments.
    let shoulder = if BOUND {
        (1. - fold).max(0.)
    } else {
        1. - fold
    };
    let body = fold * (fold + 0.82 * high * shoulder);
    let uplift = rough * (106. + high * 210. + (935. + 1420. * high) * body) + 54. * local(belt);
    Province {
        youth,
        base: low + uplift,
        rough,
        fold,
        u,
        v,
        warp,
    }
}

fn spectrum(youth: f64, hard: f64, rough: f64) -> f64 {
    RESIDUAL + (0.035 - RESIDUAL) * youth + 0.104 * hard * hard + 0.035 * rough
}

fn air_limit(base: f64, scale: f64) -> f64 {
    base + 3488. * scale / 3. + 228. + 192.
}

/// First nonnegative control layer guaranteed to take the saturated-air
/// branch in rock(). TOP itself has a different guard value.
pub fn air_from(seed: u32, x: i32, z: i32) -> i32 {
    air_from_square(seed, x, z, 0)
}

/// Upper bound on air_from for every raw column in the inclusive
/// (x ± radius, z ± radius) square, measured in 64 m control intervals.
/// Overestimation only retains extra terrain for exact traversal.
#[inline]
pub fn air_from_square(seed: u32, x: i32, z: i32, radius: u32) -> i32 {
    let p = province_interval::<true>(seed, [x.into(), 28., z.into()], f64::from(radius));
    let hard = p.rough * (0.50 + 0.50 * p.fold);
    let scale = spectrum(p.youth, hard, p.rough);
    (((air_limit(p.base, scale) - 90. + 0.001) / 64.).floor() as i32 + 1).clamp(0, TOP)
}

// For a vertical run, cache only the four x-edge interpolants of a
// trilinear lattice cell. Evaluation order MUST match lattice(). The
// warped arc moves in x with height and always uses the full evaluation.
#[derive(Clone, Copy)]
struct Slice {
    y: i32,
    z: f64,
    row: [f64; 4],
}

impl Slice {
    fn new(seed: u32, [x, y, z]: [f64; 3]) -> Self {
        let ease = |v: f64| {
            let t = v - v.floor();
            t * t * (3. - 2. * t)
        };
        let tx = ease(x);
        let [ix, iy, iz] = [x, y, z].map(|q| q.floor() as i32);
        let row = std::array::from_fn(|k| {
            let h = |i| {
                (super::hash([ix + i, iy + (k & 1) as i32, iz + (k >> 1) as i32], seed) & 255)
                    as f64
                    - 128.
            };
            let a = h(0);
            a + (h(1) - a) * tx
        });
        Self {
            y: iy,
            z: ease(z),
            row,
        }
    }

    fn at(self, y: f64) -> f64 {
        let t = y - self.y as f64;
        let u = t * t * (3. - 2. * t);
        let [a, b, c, d] = self.row;
        let low = a + (b - a) * u;
        let high = c + (d - c) * u;
        (low + (high - low) * self.z) / 128.
    }
}

/// Signed Earth controls at fixed x and z in the renderer's -24..=TOP grid.
/// Each knot still gets its own 3D deformation, drainage and cave evaluation.
pub fn raw_column(recipe: super::Recipe, x: i32, z: i32) -> [i16; TOP as usize + 25] {
    let seed = recipe.seed;
    // The first seven slots are the province fields. Two local fields
    // describe valley structure. Heat and rain each use two scales.
    let mut cache = [None::<Slice>; 12];
    let mut sample = |i: usize, salt: u32, p: [f64; 3]| {
        let line = cache[i].get_or_insert_with(|| Slice::new(seed ^ salt, p));
        if p[1] < line.y as f64 || p[1] >= (line.y + 1) as f64 {
            *line = Slice::new(seed ^ salt, p);
        }
        line.at(p[1])
    };
    let air = air_from(seed, x, z);
    let drainage = drainage::at(seed, x, z);
    std::array::from_fn(|j| {
        let y = j as i32 - 24;
        let q = [x, y, z];
        if y <= -10 || y >= TOP {
            (recipe.raw(q) - TREND * y) as i16
        } else if y >= air {
            -576
        } else {
            let province = sample_province::<false>(seed, q.map(f64::from), 0., &mut sample);
            let v = rock_in(
                q,
                seed,
                province,
                |youth| recipe.coarse(q, true, youth),
                &mut sample,
                || drainage,
            );
            i16::try_from(v - TREND * y).unwrap()
        }
    })
}

// Headward erosion follows a fracture where surface runoff has already
// weakened the rock. The same channel tilts and forks through the volume.
// No periodically repeated valley cross-sections or axis-aligned junctions.
fn fluting(joint: f64, bed: f64, side: f64, shear: f64, ice: f64, water: f64) -> f64 {
    let fissure = joint + 0.38 * bed - 0.16 * side;
    let seam = bed + 0.34 * side + 0.18 * shear;
    let width = 0.23 + 0.14 * ice + 0.16 * water;
    let notch = (1. - fissure.abs() / width).max(0.);
    let branch = (1. - (seam + 0.55 * fissure.abs()).abs() / (0.18 + 0.15 * ice)).max(0.);
    let wet = 0.34 + 0.42 * water + 0.24 * ice;
    let ribs = ramp(-0.42, 0.38, 0.54 * bed - shear + 0.43 * side);
    let channel = notch.max(branch * ribs);
    wet * ((85. + 72. * ribs) * channel + 84. * ice * channel * (1. - channel))
}

// Old inland rock retains folded beds and drainage even after tectonic
// uplift largely ceases. The coast and high, active belts have their own
// shaping rules. Ease in from the edge of the lowland sediment blanket.
const LOWLAND: f64 = 42.;
fn weathering(elevation: f64, youth: f64) -> f64 {
    ramp(LOWLAND, 178., elevation)
        * (1. - ramp(780., 1380., elevation))
        * (1. - ramp(0.08, 0.50, youth))
}

pub(super) fn rock<const POINT: bool>(
    q: [i32; 3],
    seed: u32,
    detail: impl FnOnce(f64) -> i32,
) -> i32 {
    rock_in(
        q,
        seed,
        province(seed, q.map(f64::from)),
        detail,
        |_, salt, p| noise(seed ^ salt, p),
        || {
            if POINT {
                drainage::point(seed, q[0], q[2])
            } else {
                drainage::at(seed, q[0], q[2])
            }
        },
    )
}

fn rock_in(
    q: [i32; 3],
    seed: u32,
    province: Province,
    detail: impl FnOnce(f64) -> i32,
    mut column: impl FnMut(usize, u32, [f64; 3]) -> f64,
    cut: impl FnOnce() -> drainage::Cut,
) -> i32 {
    let [x, y, z] = q.map(f64::from);
    let Province {
        youth,
        base,
        rough,
        fold,
        u,
        v,
        warp,
    } = province;
    // Broad plains compress relief normal to the surface. This also
    // suppresses excessive 16 m ripples without removing any octaves.
    let hard = rough * (0.50 + 0.50 * fold);
    let scale = spectrum(youth, hard, rough);
    // The positive relief budget includes spur (42 m), joint and bed
    // (67 m), crest (114 m), and the full absolute coarse fBM tail.
    // Allow another 192 m margin before saturating the signed air field.
    let trend = TREND * q[1];
    if y * 64. + 90. > air_limit(base, scale) {
        return trend - 576;
    }
    let side = column(
        7,
        0x13a7f,
        [x / 8.1 + z / 15., y / 19. + 0.28, z / 8.1 - x / 15.],
    );
    let spur = (0.32 - side.abs()) * hard * 131.;
    // Stepped side valleys cut back into the main divide. The thalweg
    // bends with the rock volume. At low elevations these turn into
    // tidal inlets. No artificial source blocks or hanging water sheets.
    let shear = column(
        8,
        0x9139c,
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
    let coarse = detail(youth) as f64;
    let mut relief = base + spur + coarse * scale / 3.;
    // A single local air mass drives ice, weathering, wetlands and dunes.
    // Most deep knots and upper air do not require a climate lookup.
    let mut air = None;
    let mut weather = || *air.get_or_insert_with(|| column_bands(&mut column, x, y, z));
    let reach = cut();
    let [basalt, spring, glacier, runoff] = reach.fields();
    if hard > 0.24 {
        let active = ramp(0.24, 0.78, hard);
        let strike = u + 11. * warp + 0.12 * y + 2.7 * shear;
        let dip = v + 5. * shear - 0.09 * y + 5. * warp;
        let joint = noise(seed ^ 0x4b9d3, [strike / 6.8, y / 28. + 0.3, dip / 15.]);
        let bed = noise(
            seed ^ 0x712db,
            [strike / 18., (y + 0.27 * strike) / 9., dip / 6.],
        );
        relief += active * (96. * (0.34 - (joint + 0.18 * bed).abs()) + 34. * bed);
        // Thicker resistant beds survive as buttresses. Cross joints
        // interrupt the crest without elevating every fracture into a fin.
        let crest = ramp(0.62, 0.96, fold) * active;
        let rib = (1. - (joint + 0.23 * bed).abs() * 2.35).max(0.);
        let spine = (1. - (bed - 0.22 * side).abs() * 1.38).max(0.);
        relief += crest * (rib * (122. + 45. * bed) - 61.);
        let retreat = ramp(570., 1640., base) * active;
        let weak = (1. - rib) * (1. - spine);
        relief -=
            retreat * (93. * weak + 54. * (1. - spine) + 82. * (1. - rib) * (1. - fold.min(1.)));

        let ice = if base > 390. {
            let (temp, wet) = weather();
            ramp(390., 510., base) * ramp(390., 910., base - 340. * temp) * ramp(-0.53, 0.18, wet)
        } else {
            0.
        };
        let ice = ice.max(f64::from(glacier));
        relief -= active * fluting(joint, bed, side, shear, ice, runoff.into());
        relief -= active * landforms::cirques(seed, [strike, y, dip], base, ice, joint, bed);
        // Closely spaced flutes develop on wet, deeply weathered ridges.
        // Intersect two tilted fracture sets. Tributaries narrow near the
        // divide and drain through the wider valleys in the lower slopes.
        if base > 145. && base < 1540. {
            let (heat, wet) = weather();
            let tropical = ramp(0.01, 0.33, heat)
                * ramp(-0.06, 0.37, wet)
                * ramp(145., 360., base)
                * (1. - ramp(810., 1540., base));
            if tropical > 0. {
                let seam = noise(
                    seed ^ 0x3ff1d,
                    [strike / 3.7 + 0.42 * joint, y / 24. + 0.26, dip / 12.],
                );
                let run = 1. - ramp(0.02, 0.44, (seam + 0.27 * bed).abs());
                let spur = 1. - ramp(0.02, 0.37, (joint + 0.29 * seam).abs());
                relief -= tropical * active * (run * 125. + spur * 77.);
            }
        }
    }
    // Low, weathered divides survive on some old uplands. The thin soil
    // mantle rounds the interfluves; drainages below still cut into them.
    // Preserve quiet plains in sheltered basins and leave the coast alone.
    let remnant = (1. - ramp(0.04, 0.52, youth))
        * ramp(20., 140., base)
        * ramp(-0.31, 0.51, warp + 0.37 * shear);
    let downland = (0.35 - side.abs()) * 32. + 47. * shear;
    relief += remnant * downland;
    let coast = 1. - ramp(85., 285., relief);
    let widening = 0.23 + 0.18 * shear;
    let scour = widening * bank + (1. - widening) * floor;
    let valley = coast * (relief + 29.).clamp(0., 190.) + (1. - coast) * (42. + 15. * rough);
    // Inactive basins retain a thin soil mantle. Lava and young outcrops
    // can still stand proud of their surroundings.
    let exposure = 1. - (1. - youth) * (1. - basalt as f64);
    // An old, stable platform can still have a deeply indented shoreline.
    // In the tidal belt, submerged ridges and soft spits follow the same
    // bedding and shear as inland rock. Taper out before the uplands.
    let littoral = (1. - ramp(12., 128., relief.abs())) * (1. - exposure);
    relief += littoral * (42. * shear + 12. * side);
    // Resistant ribs on old margins turn ridgelines into elongated
    // skerries. On warm sheltered shelves, coastal sediment instead
    // strands offshore bars with tidal lagoons behind them.
    if relief.abs() < 122. && runoff < 0.74 {
        let (temp, wet) = weather();
        let shore = (1. - ramp(24., 122., relief.abs())) * (1. - ramp(0.15, 0.74, runoff.into()));
        let cold = ramp(-0.17, 0.37, -temp + 0.25 * wet);
        let coast_rock = (cold + 0.52 * exposure).min(1.);
        relief += shore * landforms::shoreline(seed, [u, y, v], relief, side, shear, coast_rock);
    }
    let incision = 0.025 + 0.975 * exposure + 0.44 * littoral;
    let mut meters = relief - 90. - incision * scour * valley;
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
        meters += incision * split * (bed - 90. - meters);
    }
    if rough < 0.68 && (meters + 90.).abs() < 33. {
        let (_, wet) = weather();
        let plain = (1. - ramp(0.21, 0.68, rough)) * (1. - ramp(0.11, 0.69, basalt as f64));
        meters += plain
            * landforms::lowlands(
                seed,
                [x, y, z],
                meters + 90.,
                wet,
                runoff as f64,
                shear,
                side,
            );
    }
    let formation = caverns::Formation {
        seed,
        rock: [u + 5. * warp, y, v + 3. * warp],
        side,
        shear,
    };
    let mut beds = 0.;
    if meters > -68. && meters < 1330. {
        let (heat, wet) = weather();
        let face = landforms::Outcrop {
            seed,
            rock: formation.rock,
            heat,
            wet,
            shear,
            side,
        };
        let elevation = meters + 90.;
        // Deep sediment blankets insulate the jointed bedrock in dry basins.
        let cover = ramp(0.08, 0.36, -wet + 0.15 * heat)
            * (1. - ramp(0.17, 0.56, rough))
            * (1. - ramp(145., 350., elevation));
        let dry = face.badlands(elevation);
        let erosion = (1. - cover) * dry + face.dissolution(elevation, formation);
        meters -= (0.02 + 0.98 * exposure) * erosion;
        // Exhumed folds can expose some of the otherwise insulated beds.
        beds = erosion + 0.42 * cover * dry;
    }
    if rough < 0.71 && meters > -90. && meters < 258. {
        let (temp, wet) = weather();
        let fetch = ramp(-0.06, 0.31, temp)
            * ramp(0.07, 0.35, -wet + 0.14 * temp)
            * (1. - ramp(0.23, 0.71, rough))
            * (1. - ramp(80., 258., meters));
        let supply = fetch
            * ramp(-85., -60., meters)
            * (1. - ramp(0.14, 0.73, runoff as f64))
            * (1. - 0.88 * basalt as f64);
        if supply > 0. {
            let dune = landforms::drift(seed, [x, y, z], side, shear);
            // Fill minor hollows between the old beds before sand piles up.
            meters += supply * (dune + 0.69 * (-19. - meters));
        }
    }
    if basalt > 0. {
        // Resistant lava flows form benches above eroding sea cliffs.
        // Tilt and pinch the beds through the 3D mass. The flow fronts
        // lose coherence in the mountains and on the deep ocean floor.
        let shelf = ramp(-180., -65., meters) * (1. - ramp(180., 650., meters));
        let phase = 0.018 * meters + 0.31 * side + 0.23 * shear + 0.011 * y;
        let bench = (phase - 0.5).round() + 0.5 - phase;
        let stepped = bench * (1. - ramp(0.28, 0.50, bench.abs()));
        meters += basalt as f64 * shelf * (8. + 30. * side + 50. * stepped);
    }
    if basalt > 0.58 {
        meters -= landforms::collapse(seed, [x, y, z], basalt as f64, shear, side, meters + 90.);
    }
    meters = reach.erode(meters, side, youth);
    // On rocky shores wave attack preferentially removes jointed
    // rock. Resistant remnants can stand offshore. Leave alluvial
    // mouths, spring terraces and the deepest oceans undisturbed.
    if (-175. ..45.).contains(&meters) && runoff < 0.88 {
        let surf = 1. - ramp(18., 85., (meters + 90.).abs());
        let rock = rough.max(basalt as f64);
        let exposed = surf
            * ramp(0.15, 0.82, rock)
            * (1. - ramp(0.32, 0.88, runoff as f64))
            * (1. - ramp(0.03, 0.26, spring as f64));
        if exposed > 0. {
            let block = noise(
                seed ^ 0xa245b,
                [
                    u / 2.6 + 0.47 * side,
                    y / 13. + 0.27,
                    v / 3.9 + 0.54 * shear,
                ],
            );
            let joint = noise(
                seed ^ 0x28ba1,
                [x / 6.5 + 0.48 * block, y / 22. - 0.23, z / 2.6],
            );
            let notch = 1. - ramp(0.04, 0.37, (joint + 0.21 * block).abs());
            let core = ramp(0.04, 0.60, block + 0.29 * side);
            meters += exposed * (core * 77. - notch * 45. - 11.);
        }
    }
    if (-158. ..-90.).contains(&meters) && runoff < 0.46 && spring < 0.10 {
        let (temp, _) = weather();
        let clear = (1. - ramp(0., 0.10, spring as f64))
            * (1. - ramp(0.04, 0.46, runoff as f64))
            * ramp(0.07, 0.35, temp)
            * (1. - ramp(0.28, 0.88, basalt as f64))
            * ramp(0.07, 0.21, distance);
        if clear > 0. {
            meters += clear * landforms::shoal(seed, [x, y, z], -90. - meters, side, shear);
        }
    }
    // Water at the datum fills eroded vents. Restrict these small
    // basins to low ground so they cannot gouge shafts in high ridges.
    if spring > 0. {
        let heat = spring as f64;
        let low = 1. - ramp(15., 92., (meters + 90.).abs());
        let vent = ramp(0.20, 0.52, heat);
        let rim = ramp(0.085, 0.22, heat) * (1. - ramp(0.22, 0.44, heat));
        meters += low * (vent * (-103. + 4. * shear - meters) + rim * (6. + 2. * side));
    }

    let mut gain = 1. + (2.6 + 3. * (1. - youth)) * (1. - rough).powi(2);
    let elevation = meters + 90.;
    let age = weathering(elevation, youth);
    if age > 0. {
        // An old divide exposes the resistant beds. Its sheltered flank
        // and the alluvial floor keep their mantle. Reuse the volumetric
        // side fracture and oblique coarse octaves to cut secondary gullies.
        let divide = ramp(0.16, 0.95, fold + 0.28 * warp + 0.30 * shear);
        let runoff = f64::from(runoff);
        let rock = (0.22 + 0.78 * divide) * (1. - exposure) * (1. - 0.77 * runoff);
        let joints = fluting(side, coarse / 2048., warp, shear, 0., runoff);
        let hillslope = rock * (0.60 * beds + 0.76 * joints);
        // At a confluence only the stronger cut survives. The rational
        // limit leaves at least half the height above the lowland floor.
        let depth = hillslope.max(reach.inland_incision(elevation, side));
        let limit = (0.50 * (elevation - LOWLAND)).min(112.);
        meters -= age * depth * limit / (depth + limit);
        // Retain the exact native spectrum and relax its vertical
        // compression only on exposed rock. Gain remains >= 1 so the
        // original signed air budget and coarse skips still hold.
        gain = 1. + (gain - 1.) * (1. - 0.48 * age * rock);
    }
    let mass = (3. * meters * gain - trend as f64 * (gain - 1.)).round() as i32;
    let carved = if hard > 0.25 {
        let cut = karst(q, seed, mass.min(3488)) + (mass - 3488).max(0);
        mass + ((cut - mass) as f64 * ramp(0.25, 0.9, hard) * 0.23) as i32
    } else {
        mass
    };
    let carved = trend
        + formation.carve(
            &province,
            gain,
            carved - trend,
            runoff.into(),
            basalt.into(),
        );
    // Reserve two control intervals below the top. The signed bound also
    // protects 16-bit brick packing at the bottom of the working set.
    (carved.clamp(-3488, (TOP - 2) * TREND) - trend).clamp(-576, 8096) + trend
}

// Prevailing flow crosses the actual province field at several upstream
// distances. Temperatures here are sea-level values, not snow coverage.
fn bands(seed: u32, x: f64, y: f64, z: f64) -> (f64, f64) {
    column_bands(|_, salt, p| noise(seed ^ salt, p), x, y, z)
}

// Airmasses span several mountain belts. Decompose them into continental
// and local layers, with enough short-wave energy to move an ecotone but
// little enough that nearby valleys usually share a growing season. Only
// y changes down each column, preserving the trilinear slice cache.
fn moisture_band(
    sample: &mut impl FnMut(usize, u32, [f64; 3]) -> f64,
    x: f64,
    y: f64,
    z: f64,
) -> f64 {
    let regional = sample(
        10,
        0xa9ba37,
        [
            (0.8 * x - 0.6 * z) / 573. + 6.18,
            0.86 + y / 361.,
            (0.6 * x + 0.8 * z) / 791. - 1.35,
        ],
    );
    let local = sample(
        6,
        0x4992d,
        [x / 144. + 0.32, 0.86 + y / 159., z / 163. + 1.21],
    );
    0.81 * regional + 0.38 * local
}

fn column_bands(
    mut sample: impl FnMut(usize, u32, [f64; 3]) -> f64,
    x: f64,
    y: f64,
    z: f64,
) -> (f64, f64) {
    let continental = sample(
        11,
        0xc49b30,
        [
            (0.96 * x + 0.28 * z) / 1638. + 2.36,
            0.18 + y / 535.,
            (0.96 * z - 0.28 * x) / 964. - 4.63,
        ],
    );
    let local = sample(
        9,
        0x7926b,
        [x / 245. + 1.9, 0.22 + y / 236., z / 204. + 2.6],
    );
    (
        0.86 * continental + 0.27 * local,
        moisture_band(&mut sample, x, y, z),
    )
}

/// Regional process weights at a 64 m control point. The order matches
/// the RGBA8 landscape slab appended after the renderer climate lattice.
pub fn landscape(seed: u32, x: i32, z: i32) -> [f32; 4] {
    drainage::at(seed, x, z).fields()
}

/// Rank wet, sheltered shoulders before running the native bed survey.
/// Samples use the same drainage field as rock incision. The local
/// spring solver checks the actual rock before cutting a stream.
pub fn spring_candidates(seed: u32) -> Vec<[i64; 2]> {
    let mut sites = Vec::new();
    for i in 0..144 {
        let angle = i as f64 * 2.399963229728653;
        let radius = 42. * (i as f64).sqrt();
        // Sample on the same 512 m climate knots as the game.
        // Off-knot weather can differ sharply behind a rain shadow.
        let [x, z] = [angle.cos(), angle.sin()].map(|u| 8 * (u * radius / 8.).round() as i32);
        let [heat, rain] = climate(seed, x as f64, z as f64);
        if heat < 0.36 || rain < 0.55 {
            continue;
        }
        let [_, spring, glacier, channel] = drainage::point(seed, x, z).fields();
        let score =
            rain + 0.3 * heat + f64::from(0.85 * channel + spring - glacier) - radius * 0.0005;
        sites.push((score, [i64::from(x) * 1024, i64::from(z) * 1024]));
    }
    sites.sort_by(|a, b| b.0.total_cmp(&a.0));
    sites.into_iter().map(|(_, p)| p).collect()
}

pub fn climate(seed: u32, x: f64, z: f64) -> [f64; 2] {
    climate_at::<false, true>(seed, x, z)
}

/// Isolated gameplay queries can reuse a ready drainage tile or evaluate
/// the same samples in a small window. Avoid a full tile build on a miss.
pub fn climate_point(seed: u32, x: f64, z: f64) -> [f64; 2] {
    climate_at::<true, true>(seed, x, z)
}

fn climate_at<const POINT: bool, const RUNOFF: bool>(seed: u32, x: f64, z: f64) -> [f64; 2] {
    let mean = |x, z| province(seed, [x, 0., z]).base;
    let ground = mean(x, z);
    let local = ground.max(0.);
    let (dx, dz) = if seed & 1 == 0 {
        (0.8, 0.6)
    } else {
        (-0.6, 0.8)
    };
    let mut lift: f64 = 0.;
    let mut barrier: f64 = 0.;
    // Trace upwind. A submerged reach contributes moisture according
    // to its fetch and loses influence behind intervening ridges. An
    // inland plain near sea level alone cannot supply marine humidity.
    let ocean = |h: f64| 1. - ramp(-42., 18., h);
    let mut fetch = 0.17 * ocean(ground);
    for (d, w) in [(12., 0.26), (29., 0.23), (65., 0.19), (134., 0.15)] {
        let source = mean(x - d * dx, z - d * dz);
        fetch += w * ocean(source) / (1. + barrier / 330.);
        let h = source.max(0.);
        lift = lift.max((local - h) / (1. + d / 36.));
        barrier = barrier.max((h - local) / (1. + d / 90.));
    }
    let (heat, wet) = bands(seed, x, 0., z);
    let coastal = noise(seed ^ 0xffa71, [x / 50. + 0.4, 0.21, z / 58. - 1.2]);
    let marine = fetch / (1. + local / 650.);
    let warmth = 0.54 + (1.01 - 0.23 * marine) * heat + 0.054 * coastal;
    let evaporation = 0.145 * ramp(0.58, 0.98, warmth) * (1. - marine);
    let condensation = 0.33 * lift / (220. + lift);
    let lee = 0.42 * barrier / (285. + barrier);
    // Weathered joints shed water on exposed crests. Sheltered alluvium
    // holds it for longer. Only modulate unsaturated air: a bog cannot
    // erase a continental desert and high mountains stay cold.
    let drain = if !RUNOFF {
        drainage::Cut::CLEAR
    } else if POINT {
        drainage::point(seed, x.round() as i32, z.round() as i32)
    } else {
        drainage::at(seed, x.round() as i32, z.round() as i32)
    };
    let channel = drain.moisture();
    let exposure = noise(
        seed ^ 0x13a7f,
        [x / 8.1 + z / 15., local / 1216. + 0.28, z / 8.1 - x / 15.],
    );
    let shelter = noise(
        seed ^ 0x9139c,
        [x / 16. - z / 35., local / 2304. + 0.76, z / 14. + x / 27.],
    );
    let soil = 0.45 * shelter + 0.55 * exposure;
    let regional =
        0.48 + 0.94 * wet + 0.080 * coastal + 0.18 * marine + condensation - lee - evaporation;
    let humidity = regional
        + 0.24 * channel
        + 0.19
            * soil
            * (1. - channel)
            * ramp(-0.03, 0.30, regional)
            * (1. - ramp(0.79, 1.07, regional));
    [warmth.clamp(0., 1.), humidity.clamp(0., 1.)]
}

/// Display-only surface estimate in metres above sea level. Coordinates
/// are world-fixed 64 m knots. Resolve the same signed mass by bisection.
/// Thin overhangs and disconnected roofs can be lost. Never use this for
/// occupancy. At 256 m and wider footprints, avoid constructing drainage
/// tiles out to 147 km. Wide channels can still be visible and will need
/// their own representation before this can replace exact distant data.
/// Return height above mean sea in metres and the positive span of the
/// two signed controls bracketing the crossing. The latter retains the
/// vertical compression of lowlands for distant water optics.
pub fn horizon_control(recipe: super::Recipe, x: i32, z: i32, runoff: bool) -> (f32, u16) {
    let seed = recipe.seed;
    let cut = if runoff {
        drainage::at(seed, x, z)
    } else {
        drainage::Cut::CLEAR
    };
    let (mut low, mut high) = (-10, TOP);
    let (mut a, mut b) = (10 * TREND, -2 * TREND);
    while high - low > 1 {
        let y = (high + low) >> 1;
        let p = [x, y, z];
        let signed = rock_in(
            p,
            seed,
            province(seed, p.map(f64::from)),
            |youth| recipe.coarse(p, true, youth),
            |_, salt, p| noise(seed ^ salt, p),
            || cut,
        ) - TREND * y;
        if signed >= 0 {
            low = y;
            a = signed;
        } else {
            high = y;
            b = signed;
        }
    }
    let height = 90. + 64. * (low as f32 + a as f32 / (a - b) as f32);
    (height, (a - b) as u16)
}

/// Same continental climate at distant controls, including coastal fetch,
/// orographic lift and rain shadows. Omit local channel moisture.
pub fn horizon_climate(seed: u32, x: i32, z: i32) -> [f64; 2] {
    climate_at::<false, false>(seed, x.into(), z.into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "requires FRONTIER_EARTH=1"]
    fn vertical_reuse_matches_scalar_earth() {
        assert!(enabled());
        for seed in [0, 1704218804, 0x9915ee71] {
            let recipe = super::super::Recipe {
                seed,
                oblique: false,
                wild: true,
                highlands: true,
            };
            for j in 0..96 {
                let x = -878 + j * 3;
                let z = -214 + j / 3;
                for (k, density) in raw_column(recipe, x, z).into_iter().enumerate() {
                    let y = k as i32 - 24;
                    assert_eq!(
                        i32::from(density),
                        recipe.raw([x, y, z]) - TREND * y,
                        "{seed} {x} {y} {z}"
                    );
                }
            }
        }
    }

    #[test]
    fn interval_skip_only_discards_saturated_air() {
        let mut skipped = 0;
        for k in 0..2048_u32 {
            let seed = k.wrapping_mul(0x9915ee71);
            let x = (seed as i16) as i32;
            let z = ((seed >> 16) as i16) as i32;
            let cap = air_from(seed, x, z);
            for y in cap..TOP {
                let v = rock::<false>([x, y, z], seed, |_| {
                    panic!("unexpected detail at {x} {y} {z}")
                });
                assert_eq!(v, y * TREND - 576);
                skipped += 1;
            }
        }
        assert!(skipped > 2048 * 16);
    }

    #[test]
    fn fracture_channels_stay_bounded() {
        for k in -50..=50 {
            let joint = f64::from(k) / 50.;
            for side in [-1., 0., 1.] {
                let dry = fluting(joint, 0.15, side, 0.3, 0., 0.);
                let wet = fluting(joint, 0.15, side, 0.3, 0., 1.);
                let glacial = fluting(joint, 0.15, side, 0.3, 1., 1.);
                assert!(dry >= 0. && dry <= wet && wet <= glacial && glacial <= 157.);
            }
        }
    }
}
