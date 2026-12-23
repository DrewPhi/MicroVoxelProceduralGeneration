//! Climate fBm, continental uplift and globally addressed drainage.
//! The original seeded recipe uses local D8 routing. Watershed adds a bounded
//! upstream halo, jittered drainage nodes and valley profiles shaped by incision.
//! Cached regions are an acceleration structure. Each has 256 candidate bins
//! and cache order never changes the world-space descriptors.
use super::{noise, noise_gradient, FbmParams, FbmRecipe, TerrainColumn};
use crate::alpine::Value;
use crate::{voxel_size, Material};
use std::{
    cell::RefCell,
    collections::{HashMap, VecDeque},
    rc::Rc,
    sync::{Arc, Mutex, OnceLock},
};
#[path = "eroded_relief.rs"]
pub(crate) mod eroded_relief;
#[path = "eroded_gpu_data.rs"]
pub(super) mod eroded_gpu_data;
pub const SEEDED_WORLD_SOURCE_VERSION: u32 = 8;
pub const SEEDED_WORLD_APPEARANCE_VERSION: u32 = 2;

const CLIMATE_CACHE_CAPACITY: usize = 4096;
const REGION_CACHE_CAPACITY: usize = 8;
const REGION_BINS_PER_AXIS: usize = 16;
const RUNOFF_HOPS: usize = 8;
pub(crate) const WATERSHED_MAX_WATER_DEPTH: f64 = 9.;
pub(crate) const WATERSHED_WATER_ABOVE_LAND: f64 = 0.7;
pub(crate) const ICE_MAX_M: f64 = 46.;
pub(crate) const CIRQUE_CUT_BOUND: f64 = 52.;
const CLIMATE_PITCH: f64 = 512.;
pub(crate) const NATIVE_CONTROL_DIAGONAL: f64 = 8. * std::f64::consts::SQRT_2;

pub(crate) fn minimum_radius(p: FbmParams) -> f64 {
    if p.recipe.has_watershed_drainage() {
        3.
    } else {
        8.
    }
}

pub(crate) fn maximum_lake_radius(p: FbmParams) -> f64 {
    if p.recipe.has_watershed_drainage() {
        140.
    } else {
        100.
    }
}

pub(crate) fn global_height_range(p: FbmParams) -> [f64; 2] {
    let authored = if p.recipe == FbmRecipe::Eroded {
        [-978. - CIRQUE_CUT_BOUND, 2973.]
    } else if p.recipe == FbmRecipe::Landforms {
        [-750., 2680.]
    } else if p.recipe.has_landscape_relief() {
        [-730., 2660.]
    } else if p.recipe.has_watershed_drainage() {
        [-600., 2320.]
    } else {
        [-402., 1663.]
    };
    let mut range = authored.map(|h| h * p.amplitude / 1000.);
    if p.recipe == FbmRecipe::Eroded {
        range[1] += ICE_MAX_M;
    }
    range
}

/// Shared scalar and affine composition. Independent texture contributes most
/// on high slopes, with a second broad field breaking up lowland relief.
pub(crate) fn watershed_relief<V: Value>(
    continent: V,
    mountain: V,
    ridge: V,
    hills: V,
    fine: V,
    strata: V,
) -> V {
    let spine = ridge.mul(ridge).mul(ridge).scale(1520.);
    let highlands = mountain.mul(mountain).mul(spine.add(strata.scale(145.)));
    continent
        .scale(440.)
        .add(V::point(90.))
        .add(highlands)
        .add(hills.mul(V::point(50.).add(strata.scale(30.))))
        .add(fine.scale(5.))
}

/// Shared by the canonical height function and its conservative bounds. All
/// bands are in [-1, 1]. Relief is added before the drainage graph conditions it.
pub(crate) fn landscape_relief<V: Value>(
    base: V,
    mountain: V,
    ridge: V,
    strata: V,
    moisture: V,
    ribs: V,
    cuts: V,
) -> V {
    let ramp = |v: V, low: f64, high: f64| {
        let t = v.add(V::point(-low)).scale(1. / (high - low)).clamp01();
        t.smooth_unit()
    };
    let upland = mountain.mul(mountain);
    let shoulders = ramp(ridge, 0.52, 0.88);
    // A warped ribs field and a narrower cut put ravines inside the shoulders
    // of the parent range. Quiet valley floors keep their broad relief.
    let flutes = ribs.add(cuts.scale(0.30));
    let ravine = ramp(flutes, 0.13, 0.52);
    let crest = ramp(ribs.add(strata.scale(0.32)), 0.03, 0.47);
    let alpine = shoulders.mul(crest.scale(94.).add(ravine.scale(-108.)));
    // In dry provinces, steep ledges and long aprons survive even outside the
    // mountains. Transition continuously into fluvial grasslands.
    let dry = ramp(moisture.scale(-1.), 0.06, 0.36);
    let platform = strata.add(ribs.scale(0.22));
    let bench = ramp(platform, -0.12, 0.04)
        .scale(37.)
        .add(ramp(platform, 0.26, 0.40).scale(27.))
        .add(platform.scale(-14.));
    let banks = ramp(cuts.add(strata.scale(0.26)), 0.10, 0.45);
    base.add(upland.mul(alpine))
        .add(dry.mul(bench))
        .add(V::point(1.).add(upland.scale(-1.)).mul(banks).scale(-10.))
}

/// Canonical meter-scale relief. The two rotated noise coordinates stretch
/// rock joints along strike, and the smaller band breaks up their edges.
pub(crate) fn jointed_relief<V: Value>(ridge: V, upland: V, strata: V, joints: V, debris: V) -> V {
    let ramp = |x: V, start: f64, width: f64| {
        let t = x.add(V::point(-start)).scale(1. / width).clamp01();
        t.smooth_unit()
    };
    let exposure = ramp(ridge, 0.45, 0.38).mul(ramp(strata, -0.38, 0.63));
    let fracture = joints.add(debris.scale(0.24));
    let ledges = ramp(fracture, -0.23, 0.20)
        .scale(2.8)
        .add(ramp(fracture, 0.21, 0.19).scale(4.2))
        .add(V::point(-3.5));
    let talus = debris.mul(debris).scale(0.85);
    let strength = exposure.mul(upland.mul(upland).scale(0.80).add(V::point(0.20)));
    strength.mul(ledges.add(talus)).add(debris.scale(0.24))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SeededBiome {
    Ocean,
    Coast,
    Desert,
    Plains,
    Tundra,
    Mountains,
    Woodland,
    Wetland,
    Steppe,
    ArcticTundra,
    BorealFringe,
    AlpineTundra,
    RockyAlpine,
    Glacier,
    PolarDesert,
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SeededFields {
    pub continentalness: f64,
    pub temperature: f64,
    pub moisture: f64,
    pub mountain: f64,
    pub biome: SeededBiome,
    pub ground_height_m: f64,
    pub water_height_m: Option<f64>,
    /// Fractional support for wind-deposited sand in sheltered dry basins.
    pub dune_potential: f64,
    /// Difference between annual warmth and the typical warmest season.
    pub summer_warmth_offset: f64,
}
fn smooth(t: f64) -> f64 {
    let t = t.clamp(0., 1.);
    t * t * (3. - 2. * t)
}
fn fbm(seed: u64, x: f64, z: f64, wavelength: f64, count: u32, gain: f64, salt: u64) -> f64 {
    fbm_sample::<false>(seed, x, z, wavelength, count, gain, salt)[0]
}
fn fbm_sample<const GRADIENT: bool>(
    seed: u64,
    x: f64,
    z: f64,
    wavelength: f64,
    count: u32,
    gain: f64,
    salt: u64,
) -> [f64; 3] {
    let (mut a, mut f, mut sum, mut norm) = (1., 1. / wavelength, 0., 0.);
    let mut grade = [0.; 2];
    for i in 0..count {
        let octave_seed = seed ^ salt.wrapping_add(i as u64 * 0x9e3779b9);
        let (u, v) = (x * f + 13.7, z * f - 8.3);
        if GRADIENT {
            let [value, du, dv] = noise_gradient(u, v, octave_seed);
            sum += a * value;
            grade[0] += a * du * f;
            grade[1] += a * dv * f;
        } else {
            sum += a * noise(u, v, octave_seed);
        }
        norm += a;
        a *= gain;
        f *= 2.;
    }
    [sum / norm, grade[0] / norm, grade[1] / norm]
}
#[derive(Clone, Copy)]
struct Land {
    h: f64,
    continental: f64,
    mountain: f64,
    outcrop: f64,
    rubble: f64,
    snow_chute: f64,
    glacial_trough: f64,
    dune_potential: f64,
    parent_grade: [f64; 2],
    climate: Option<Climate>,
}
fn land(seed: u64, p: FbmParams, x: f64, z: f64) -> Land {
    land_geometry::<true>(seed, p, x, z)
}
#[derive(Default)]
struct SurveyHeights {
    source: Option<Key>,
    points: Vec<(u64, u64, f64)>,
}
// At most four simultaneous builders retain scratch elevations. Other
// builders sample the same source directly. No lock is held while surveying.
static HEIGHT_POOL: Mutex<(usize, Vec<SurveyHeights>)> = Mutex::new((0, Vec::new()));
thread_local! {
    static HEIGHTS:RefCell<Option<SurveyHeights>>=const{RefCell::new(None)};
}
struct HeightMemoLease;
impl HeightMemoLease {
    fn acquire(key: Key) -> Self {
        let mut pool = HEIGHT_POOL.lock().unwrap_or_else(|e| e.into_inner());
        let memo = pool.1.pop().or_else(|| {
            if pool.0 >= 4 {
                return None;
            }
            pool.0 += 1;
            Some(SurveyHeights::default())
        });
        drop(pool);
        if let Some(mut memo) = memo {
            if memo.source != Some(key) {
                memo.source = Some(key);
                memo.points.clear();
                memo.points.resize(4096, (u64::MAX, 0, 0.));
            }
            HEIGHTS.with(|cell| *cell.borrow_mut() = Some(memo));
        }
        Self
    }
}
impl Drop for HeightMemoLease {
    fn drop(&mut self) {
        if let Some(memo) = HEIGHTS.with(|cell| cell.borrow_mut().take()) {
            HEIGHT_POOL
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .1
                .push(memo);
        }
    }
}
fn land_height(seed: u64, p: FbmParams, x: f64, z: f64) -> f64 {
    HEIGHTS.with(|c| {
        let mut c = c.borrow_mut();
        let Some(memo) = c.as_mut() else {
            return uncached_height(seed, p, x, z);
        };
        let (u, v) = (x.to_bits(), z.to_bits());
        let mut h = u.wrapping_mul(0x9e3779b97f4a7c15) ^ v.rotate_left(29);
        h = (h ^ (h >> 29)).wrapping_mul(0xbf58476d1ce4e5b9);
        let slot = (h >> 52) as usize;
        let (a, b, height) = memo.points[slot];
        if a == u && b == v {
            return height;
        }
        let height = uncached_height(seed, p, x, z);
        memo.points[slot] = (u, v, height);
        height
    })
}
fn uncached_height(seed: u64, p: FbmParams, x: f64, z: f64) -> f64 {
    if p.recipe == FbmRecipe::Eroded {
        land_geometry::<false>(
            seed,
            FbmParams {
                recipe: FbmRecipe::Eroded,
                ..p
            },
            x,
            z,
        )
        .h
    } else {
        land_geometry::<false>(seed, p, x, z).h
    }
}
#[inline(always)]
fn land_geometry<const GRADIENT: bool>(seed: u64, p: FbmParams, x: f64, z: f64) -> Land {
    let climate = (p.recipe == FbmRecipe::Eroded).then(|| regional_climate(seed, p, x, z));
    // World scale changes wavelengths alone; amplitude changes meters of relief.
    let x = x * 1800. / p.horizontal_scale;
    let z = z * 1800. / p.horizontal_scale;
    let continental = fbm(seed, x, z, 48000., 3, 0.45, 0x5101);
    let province = fbm(seed, x, z, 22000., 3, 0.45, 0x5102);
    let mountain = smooth((province + 0.08) / 0.48);
    let [ridge_noise, ridge_dx, ridge_dz] = if p.recipe == FbmRecipe::Eroded {
        // Stretch ridge contours along a seed-wide bedrock strike. The
        // separate regional uplift field still decides where ranges taper.
        let strike = if seed & 2 == 0 { 0.6 } else { -0.6 };
        let along = (0.8 * x + strike * z) / 3.1;
        let across = -strike * x + 0.8 * z;
        let [v, u, w] = fbm_sample::<GRADIENT>(seed, along, across, 3600., 4, 0.48, 0x5105);
        [v, 0.8 * u / 3.1 - strike * w, strike * u / 3.1 + 0.8 * w]
    } else {
        [fbm(seed, x, z, 3600., 4, 0.48, 0x5105), 0., 0.]
    };
    let ridge = 1. - ridge_noise.abs();
    let [foothill, hill_dx, hill_dz] = if p.recipe == FbmRecipe::Eroded {
        fbm_sample::<GRADIENT>(seed, x, z, 1800., 3, 0.45, 0x5106)
    } else {
        [fbm(seed, x, z, 1800., 3, 0.45, 0x5106), 0., 0.]
    };
    // The parent ridge controls slope and aspect across snowfields. Metre-
    // scale rock joints and the sub-voxel profile would fragment the snowline
    // if their full gradient were used as the support slope.
    let ridge_scale = -ridge_noise.signum() * 4560. * (mountain * ridge).powi(2);
    let grade_scale = (p.amplitude / 1000.) * (1800. / p.horizontal_scale);
    let parent_grade = [
        grade_scale * (ridge_scale * ridge_dx + 50. * hill_dx),
        grade_scale * (ridge_scale * ridge_dz + 50. * hill_dz),
    ];
    let fine = fbm(seed, x, z, 90., p.octaves, 0.65 * p.roughness, 0x5107);
    let mut outcrop = 0.;
    let mut rubble = 0.;
    let mut snow_chute = 0.;
    let mut glacial_trough = 0.;
    let mut dune_potential = 0.;
    let authored = if p.recipe.has_watershed_drainage() {
        let strata = fbm(seed, x, z, 1050., 3, 0.45, 0x5121);
        let base = watershed_relief(continental, mountain, ridge, foothill, fine, strata);
        if p.recipe.has_landscape_relief() {
            let moisture = climate.map_or_else(
                || fbm(seed, x, z, 27000., 3, 0.5, 0x5104),
                |c| relief_moisture(c.moisture),
            );
            let ribs = fbm(seed, x, z, 620., 2, 0.47, 0x5130);
            let cuts = fbm(seed, x, z, 180., 2, 0.40, 0x5131);
            let base = landscape_relief(base, mountain, ridge, strata, moisture, ribs, cuts);
            if p.recipe.has_jointed_relief() {
                let joints = noise(x / 23. + z / 30., z / 8.5 - x / 11., seed ^ 0x5140);
                let debris = noise(x / 3.1, z / 3.1, seed ^ 0x5141);
                let rock = base + jointed_relief(ridge, mountain, strata, joints, debris);
                if p.recipe == FbmRecipe::Eroded {
                    let c = climate.unwrap();
                    let warmth = c.warmth - 0.00019 * (rock * p.amplitude / 1000.).max(0.);
                    let [escarpment, sand, ledges, apron] = eroded_relief::escarpment_and_sand(
                        seed, x, z, rock, mountain, moisture, smooth((warmth - 0.39) / 0.14),
                    );
                    let rock = rock + eroded_relief::province_relief(
                        seed, x, z, rock, mountain, strata, moisture,
                    ) + escarpment;
                    let (displacement, exposure, chute) =
                        eroded_relief::bedrock(seed, x, z, rock, mountain, strata, moisture);
                    // mobile sand buries small bedrock joints along the crest
                    let exposed = 1. - 0.88 * smooth((sand - 0.20) / 0.52);
                    outcrop = (exposed * exposure).max(ledges);
                    rubble = apron;
                    snow_chute = chute;
                    dune_potential = sand;
                    let summer = warmth + c.summer;
                    let glaciation = smooth((0.40 - summer) / 0.22)
                        * smooth((c.moisture - 0.39) / 0.32)
                        * smooth((mountain - 0.45) / 0.43)
                        * smooth((rock - 260.) / 530.);
                    // The pre-drainage bed has broad cirques with narrower
                    // hanging gullies. The same bowl collects perennial ice.
                    let exposed_crest = smooth((ridge - 0.78) / 0.21);
                    let bowl = smooth((0.43 - (ribs + 0.26 * cuts).abs()) / 0.40)
                        * (1. - 0.52 * exposed_crest);
                    glacial_trough = glaciation * bowl * bowl;
                    rock + exposed * displacement - CIRQUE_CUT_BOUND * glacial_trough
                } else {
                    rock
                }
            } else {
                base
            }
        } else {
            base
        }
    } else {
        400. * continental
            + 65.
            + 1150. * mountain * mountain * ridge * ridge
            + 45. * foothill
            + 3. * fine
    };
    let h = p.amplitude / 1000. * authored;
    Land {
        h,
        continental,
        mountain,
        outcrop,
        rubble,
        snow_chute,
        glacial_trough,
        dune_potential,
        parent_grade,
        climate,
    }
}
// Climate is a smooth, globally anchored 512m field. Fine native columns reuse
// the same four climate corners rather than repeating upwind noise evaluations.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct ClimateKey {
    seed: u64,
    x: i64,
    z: i64,
    regional: bool,
}
#[derive(Clone, Copy)]
struct Climate {
    warmth: f64,
    moisture: f64,
    summer: f64,
}

#[derive(Default)]
struct ClimateCache {
    nodes: HashMap<ClimateKey, [f64; 3]>,
    last: Option<(ClimateKey, [[f64; 3]; 4])>,
}
thread_local! {
    static CLIMATE: RefCell<ClimateCache> = RefCell::new(ClimateCache::default());
}
fn climate_node(seed: u64, ix: i64, iz: i64, regional: bool) -> [f64; 3] {
    let x = ix as f64 * CLIMATE_PITCH;
    let z = iz as f64 * CLIMATE_PITCH;
    let local_temperature = fbm(seed, x, z, 38000., 3, 0.5, 0x5103);
    let uplift = |x, z| {
        let m = smooth((fbm(seed, x, z, 22000., 3, 0.45, 0x5102) + 0.08) / 0.48);
        m * m
    };
    let local = uplift(x, z);
    let wind = match seed & 3 {
        0 => [1., 0.],
        1 => [0., 1.],
        2 => [-1., 0.],
        _ => [0., -1.],
    };
    let mut barrier: f64 = 0.;
    let mut lift: f64 = 0.;
    for distance in [2000., 4000., 8000., 16000.] {
        let upstream = uplift(x - wind[0] * distance, z - wind[1] * distance);
        barrier = barrier.max(upstream - local);
        if regional && distance <= 8000. {
            lift = lift.max((local - upstream) * (1. - distance / 12000.));
        }
    }
    let rainfall = fbm(seed, x, z, 27000., 3, 0.5, 0x5104);
    if !regional {
        return [
            (0.52 + 0.62 * local_temperature).clamp(0., 1.),
            (0.50 + 0.75 * rainfall - 0.24 * barrier).clamp(0., 1.),
            0.,
        ];
    }
    // Broad maritime and cold air masses persist across watersheds. Local
    // uplift wets the facing slope and reduces moisture beyond the divide.
    let inland = smooth((fbm(seed, x, z, 48000., 3, 0.45, 0x5101) + 0.12) / 0.56);
    let province = noise(x / 116000. + 8.3, z / 92000. - 9.1, seed ^ 0x51d5);
    let warmth = (0.504 + 0.48 * local_temperature + 0.32 * province - 0.023 * inland)
        .clamp(0., 1.);
    let moisture = (0.515 + 0.62 * rainfall + 0.18 * lift - 0.26 * barrier
        + 0.09 * (0.5 - inland)).clamp(0., 1.);
    [warmth, moisture, 0.034 + 0.067 * inland]
}

fn cached_climate_node(cache: &mut ClimateCache, key: ClimateKey) -> [f64; 3] {
    *cache.nodes.entry(key).or_insert_with(|| climate_node(key.seed, key.x, key.z, key.regional))
}

fn regional_climate(seed: u64, p: FbmParams, x: f64, z: f64) -> Climate {
    let x = x * 1800. / p.horizontal_scale / CLIMATE_PITCH;
    let z = z * 1800. / p.horizontal_scale / CLIMATE_PITCH;
    let ix = x.floor() as i64;
    let iz = z.floor() as i64;
    let key = ClimateKey { seed, x: ix, z: iz, regional: p.recipe == FbmRecipe::Eroded };
    let corners = CLIMATE.with(|cache| {
        let mut cache = cache.borrow_mut();
        if let Some((old, values)) = cache.last {
            if old == key {
                return values;
            }
        }
        // Leave room for all four interpolation corners before inserting them.
        if cache.nodes.len() > CLIMATE_CACHE_CAPACITY - 4 {
            cache.nodes.clear();
        }
        let coords = [(ix, iz), (ix + 1, iz), (ix, iz + 1), (ix + 1, iz + 1)];
        let values = coords.map(|(x, z)| cached_climate_node(&mut cache, ClimateKey { x, z, ..key }));
        cache.last = Some((key, values));
        values
    });
    let tx = smooth(x - x.floor());
    let tz = smooth(z - z.floor());
    let [warmth, moisture, summer] = [0, 1, 2].map(|i| {
        let a = corners[0][i] + tx * (corners[1][i] - corners[0][i]);
        let b = corners[2][i] + tx * (corners[3][i] - corners[2][i]);
        a + tz * (b - a)
    });
    Climate { warmth, moisture, summer }
}

pub(super) fn climate(seed: u64, p: FbmParams, x: f64, z: f64) -> [f64; 2] {
    let c = regional_climate(seed, p, x, z);
    [c.warmth, c.moisture]
}

fn relief_moisture(moisture: f64) -> f64 {
    ((moisture - 0.52) * 2.5).clamp(-1., 1.)
}

/// Bounds in scaled, authored coordinates. The climate interpolation uses
/// nonnegative weights that sum to one, so every point lies in this node hull.
pub(crate) fn bound_relief_moisture(seed: u64, lo: [f64; 2], hi: [f64; 2]) -> [f64; 2] {
    let lo = lo.map(|v| ((v - 1e-7) / CLIMATE_PITCH).floor() as i64);
    let hi = hi.map(|v| ((v + 1e-7) / CLIMATE_PITCH).floor() as i64 + 1);
    if (0..2).any(|i| hi[i].abs_diff(lo[i]) > 8) {
        return [-1., 1.];
    }
    CLIMATE.with(|cache| {
        let mut cache = cache.borrow_mut();
        if cache.nodes.len() > CLIMATE_CACHE_CAPACITY - 81 {
            cache.nodes.clear();
        }
        let mut bounds = [1_f64, 0_f64];
        for z in lo[1]..=hi[1] {
            for x in lo[0]..=hi[0] {
                let [_, moisture, _] = cached_climate_node(&mut cache, ClimateKey { seed, x, z, regional: true });
                bounds = [bounds[0].min(moisture), bounds[1].max(moisture)];
            }
        }
        [relief_moisture(bounds[0] - 1e-12), relief_moisture(bounds[1] + 1e-12)]
    })
}
// Graph nodes sample the same canonical landform at globally fixed coordinates;
// renderer spacing and cached query order never change their stages.
fn node(seed: u64, p: FbmParams, ix: i64, iz: i64) -> Node {
    if p.recipe != FbmRecipe::Eroded {
        return sample_node(seed, p, ix, iz);
    }
    static NODES: OnceLock<DrainageCache<Node>> = OnceLock::new();
    let key = Key::new(seed, p, [ix, iz]);
    let cache = NODES.get_or_init(|| DrainageCache::new(64));
    if let Some(n) = cache.get(key) {
        return n;
    }
    let n = sample_node(seed, p, ix, iz);
    cache.put(key, n);
    n
}

fn sample_node(seed: u64, p: FbmParams, ix: i64, iz: i64) -> Node {
    let spacing = 2400. * p.horizontal_scale / 1800.;
    let mut x = ix as f64 * spacing;
    let mut z = iz as f64 * spacing;
    if p.recipe.has_watershed_drainage() {
        let unit = |salt| (super::hash(ix, iz, seed ^ salt) >> 11) as f64 / (1u64 << 53) as f64;
        x += (unit(0x5131) - 0.5) * 0.32 * spacing;
        z += (unit(0x5132) - 0.5) * 0.32 * spacing;
    }
    let mut h = land_height(seed, p, x, z);
    if p.recipe == FbmRecipe::Eroded && h > 0. {
        let (ox, oz) = (x, z);
        let mut best = h;
        for (u, v) in [
            (-1., 0.),
            (1., 0.),
            (0., -1.),
            (0., 1.),
            (-0.75, -0.75),
            (0.75, -0.75),
            (-0.75, 0.75),
            (0.75, 0.75),
        ] {
            let ax = (ox + u * spacing * 0.23)
                .clamp((ix as f64 - 0.32) * spacing, (ix as f64 + 0.32) * spacing);
            let az = (oz + v * spacing * 0.23)
                .clamp((iz as f64 - 0.32) * spacing, (iz as f64 + 0.32) * spacing);
            let y = land_height(seed, p, ax, az);
            let cost = y + 7. * p.amplitude / 1000.;
            if cost < best {
                best = cost;
                (x, z, h) = (ax, az, y);
            }
        }
    }
    Node {
        x,
        z,
        stage: (h - 12. * p.amplitude / 1000.).max(0.),
        potential: h - 12. * p.amplitude / 1000.,
    }
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Node {
    pub(crate) x: f64,
    pub(crate) z: f64,
    pub(crate) stage: f64,
    potential: f64,
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Reach {
    pub(crate) a: Node,
    pub(crate) b: Node,
    pub(crate) width: f64,
    pub(crate) width_b: f64,
    pub(crate) bend: [f64; 2],
    pub(crate) depth: f64,
    valley_radius: f64,
    pub(crate) lake: bool,
    pub(crate) wet: bool,
    pub(crate) spillway: bool,
    pub(crate) runoff: f64,
    pub(crate) grade_span: [f64;2],
    pub(crate) owner: [i64; 2],
    pub(crate) segment: u8,
}
impl Reach {
    fn stage_at(self, t: f64) -> f64 {
        let u =
            ((t - self.grade_span[0]) / (self.grade_span[1] - self.grade_span[0])).clamp(0., 1.);
        self.a.stage + u * (self.b.stage - self.a.stage)
    }
    /// Compact river-valley conditioning stays inside one drainage-node halo.
    pub(crate) fn outer_radius(self) -> f64 {
        self.valley_radius
    }
}
#[derive(Debug)]
struct Region {
    reaches: Vec<Reach>,
    bins: Vec<Vec<usize>>,
    origin: [f64; 2],
    bin_size: f64,
}
impl Region {
    fn candidates(&self, x: f64, z: f64) -> impl Iterator<Item = Reach> + '_ {
        let ix = ((x - self.origin[0]) / self.bin_size)
            .floor()
            .clamp(0., (REGION_BINS_PER_AXIS - 1) as f64) as usize;
        let iz = ((z - self.origin[1]) / self.bin_size)
            .floor()
            .clamp(0., (REGION_BINS_PER_AXIS - 1) as f64) as usize;
        self.bins[iz * REGION_BINS_PER_AXIS + ix]
            .iter()
            .map(|&i| self.reaches[i])
    }
}
#[derive(Clone, Copy, PartialEq, Eq)]
struct Key {
    seed: u64,
    recipe: FbmRecipe,
    scale: u64,
    amplitude: u64,
    octaves: u32,
    roughness: u64,
    x: i64,
    z: i64,
}
impl Key {
    fn new(seed: u64, p: FbmParams, [x, z]: [i64; 2]) -> Self {
        Self {
            seed,
            recipe: p.recipe,
            scale: p.horizontal_scale.to_bits(),
            amplitude: p.amplitude.to_bits(),
            octaves: p.octaves,
            roughness: p.roughness.to_bits(),
            x,
            z,
        }
    }
}
// Region workers share these fixed-size tables while preparing overlapping
// catchments. Locks cover a slot lookup or publication, never land evaluation.
struct DrainageCache<V> {
    shards: [Mutex<Vec<Option<(Key, V)>>>; 16],
    side: usize,
}
impl<V: Clone> DrainageCache<V> {
    fn new(side: usize) -> Self {
        Self {
            shards: std::array::from_fn(|_| Mutex::new(vec![None; side * side / 16])),
            side,
        }
    }
    fn index(&self, key: Key) -> (usize, usize) {
        let slot =
            (key.x as usize & (self.side - 1)) + self.side * (key.z as usize & (self.side - 1));
        (slot % 16, slot / 16)
    }
    fn get(&self, key: Key) -> Option<V> {
        let (shard, slot) = self.index(key);
        let slots = self.shards[shard].lock().unwrap_or_else(|e| e.into_inner());
        slots[slot]
            .as_ref()
            .filter(|(old, _)| *old == key)
            .map(|(_, v)| v.clone())
    }
    fn put(&self, key: Key, value: V) {
        let (shard, slot) = self.index(key);
        self.shards[shard].lock().unwrap_or_else(|e| e.into_inner())[slot] = Some((key, value));
    }
}

// The immutable drainage data can be shared by window workers. Cloning
// the thread-local handle for each terrain sample needs no atomic operation.
type LocalRegion = Rc<Arc<Region>>;
type RegionBuild = Arc<OnceLock<Arc<Region>>>;

struct RegionCache {
    last: Option<(Key, LocalRegion)>,
    recent: VecDeque<(Key, LocalRegion)>,
}

thread_local! {
    static REGIONS: RefCell<RegionCache> = const {
        RefCell::new(RegionCache { last: None, recent: VecDeque::new() })
    };
}

/// Rainfall accumulates along strictly descending links. For an interior node,
/// each iteration adds exactly one more upstream hop, so the finite halo gives
/// identical discharge to neighboring regions even when their caches differ.
fn accumulated_runoff(nodes: &[Node], links: &[usize], seed: u64, p: FbmParams) -> Vec<f64> {
    let mut local = Vec::with_capacity(nodes.len());
    for node in nodes {
        local.push(if node.potential > 0. {
            let [t, m] = climate(seed, p, node.x, node.z);
            0.035 + 1.1 * smooth((m - 0.23 - 0.12 * t) / 0.52)
        } else {
            0.
        });
    }
    let mut flow = local.clone();
    let mut next = local.clone();
    for _ in 0..RUNOFF_HOPS {
        next.copy_from_slice(&local);
        for (i, &j) in links.iter().enumerate() {
            if i != j {
                next[j] += flow[i];
            }
        }
        std::mem::swap(&mut next, &mut flow);
    }
    flow
}

fn downstream(nodes: &[Node], side: usize, i: usize) -> usize {
    let x = i % side;
    let z = i / side;
    if nodes[i].potential <= 0. || x == 0 || z == 0 || x + 1 == side || z + 1 == side {
        return i;
    }
    let mut best = i;
    for row in z - 1..=z + 1 {
        for col in x - 1..=x + 1 {
            let j = row * side + col;
            if nodes[j].potential < nodes[best].potential {
                best = j;
            }
        }
    }
    best
}

/// Resolve just the contributing catchments and their immediate divides.
/// If a contributing headwater touches the scratch boundary, the caller grows
/// its work area. No cache boundary acts as an outlet or sets a water level.
fn eroded_drainage_nodes(
    seed: u64,
    p: FbmParams,
    base: [i64; 2],
    side: usize,
    halo: usize,
) -> Option<(Vec<Node>, Vec<usize>, Vec<bool>)> {
    let empty = Node {
        x: 0.,
        z: 0.,
        stage: 0.,
        potential: f64::NEG_INFINITY,
    };
    let mut nodes = vec![empty; side * side];
    let mut links: Vec<_> = (0..side * side).collect();
    let mut routed = vec![false; nodes.len()];
    let mut seen = vec![false; nodes.len()];
    let mut frontier = Vec::new();
    for z in halo - 1..=halo + 8 {
        for x in halo - 1..=halo + 8 {
            let i = z * side + x;
            seen[i] = true;
            frontier.push(i);
        }
    }
    while !frontier.is_empty() {
        let mut upstream = Vec::new();
        for i in frontier {
            let x = i % side;
            let z = i / side;
            if x < 2 || z < 2 || x + 2 >= side || z + 2 >= side {
                return None;
            }
            for row in z - 1..=z + 1 {
                for col in x - 1..=x + 1 {
                    let j = row * side + col;
                    if !routed[j] {
                        if nodes[j].potential == f64::NEG_INFINITY {
                            nodes[j] = node(seed, p, base[0] + col as i64, base[1] + row as i64);
                        }
                        if nodes[j].potential <= 0. {
                            routed[j] = true;
                            continue;
                        }
                        for nz in row.saturating_sub(1)..=(row + 1).min(side - 1) {
                            for nx in col.saturating_sub(1)..=(col + 1).min(side - 1) {
                                let n = nz * side + nx;
                                if nodes[n].potential == f64::NEG_INFINITY {
                                    nodes[n] =
                                        node(seed, p, base[0] + nx as i64, base[1] + nz as i64);
                                }
                            }
                        }
                        links[j] = cached_outlet(
                            seed,
                            p,
                            &nodes,
                            side,
                            j,
                            [base[0] + col as i64, base[1] + row as i64],
                        );
                        routed[j] = true;
                    }
                    if links[j] == i && !seen[j] {
                        seen[j] = true;
                        upstream.push(j);
                    }
                }
            }
        }
        frontier = upstream;
    }
    // Discharge uses the full fixed border above. Grade surveys need only
    // actual upstreams of a descriptor owner or its receiving node.
    let mut needed = vec![false; nodes.len()];
    let mut frontier = Vec::new();
    for z in halo..halo + 8 {
        for x in halo..halo + 8 {
            let i = z * side + x;
            for n in [i, links[i]] {
                if !needed[n] {
                    needed[n] = true;
                    frontier.push(n);
                }
            }
        }
    }
    while let Some(i) = frontier.pop() {
        if nodes[i].stage <= 0. {
            continue;
        }
        let x = i % side;
        let z = i / side;
        for row in z - 1..=z + 1 {
            for col in x - 1..=x + 1 {
                let j = row * side + col;
                if !needed[j] && seen[j] && links[j] == i {
                    needed[j] = true;
                    frontier.push(j);
                }
            }
        }
    }
    Some((nodes, links, needed))
}

fn diagonal_allowed(a: Node, b: Node, c: Node, d: Node) -> bool {
    let edge_key = |u: Node, v: Node| {
        let (lo, hi) = if (u.x, u.z) < (v.x, v.z) {
            (u, v)
        } else {
            (v, u)
        };
        (
            u.potential.max(v.potential),
            u.potential.min(v.potential),
            lo.x,
            lo.z,
            hi.x,
            hi.z,
        )
    };
    // A jittered drainage node can lie almost on the opposite diagonal.
    // Then separate tributaries can occupy the same native control patch for
    // hundreds of metres while carrying entirely different water levels.
    // Resolve sliver triangles geometrically. Else choose the lower saddle.
    let quality = |u: Node, v: Node, w: Node, x: Node| {
        let dx = v.x - u.x;
        let dz = v.z - u.z;
        let area = |n: Node| dx * (n.z - u.z) - dz * (n.x - u.x);
        let (left, right) = (area(w), area(x));
        if left * right >= 0. {
            return 0.; // This diagonal runs outside a concave quadrilateral.
        }
        let axis_sq = dx * dx + dz * dz;
        let min_sine_sq = |n: Node, twice_area: f64| {
            let distance_sq = |a: Node| (a.x - n.x).powi(2) + (a.z - n.z).powi(2);
            twice_area * twice_area / (axis_sq * distance_sq(u).max(distance_sq(v)))
        };
        min_sine_sq(w, left).min(min_sine_sq(x, right)).min(0.30 * 0.30)
    };
    let ab = quality(a, b, c, d);
    let cd = quality(c, d, a, b);
    ab > cd || (ab == cd && edge_key(a, b) < edge_key(c, d))
}

fn cached_outlet(
    seed: u64,
    p: FbmParams,
    nodes: &[Node],
    side: usize,
    i: usize,
    owner: [i64; 2],
) -> usize {
    static OUTLETS: OnceLock<DrainageCache<[i8; 2]>> = OnceLock::new();
    let key = Key::new(seed, p, owner);
    let cache = OUTLETS.get_or_init(|| DrainageCache::new(64));
    if let Some([dx, dz]) = cache.get(key) {
        let offset = isize::from(dx) + isize::from(dz) * side as isize;
        return i.checked_add_signed(offset).unwrap();
    }
    let next = valley_outlet(seed, p, nodes, side, i);
    let dx = (next % side) as isize - (i % side) as isize;
    let dz = (next / side) as isize - (i / side) as isize;
    cache.put(key, [dx as i8, dz as i8]);
    next
}
fn valley_outlet(seed: u64, p: FbmParams, nodes: &[Node], side: usize, i: usize) -> usize {
    let x = i % side;
    let z = i / side;
    let a = nodes[i];
    if a.potential <= 0. || x == 0 || z == 0 || x + 1 == side || z + 1 == side {
        return i;
    }
    let mut candidates = [i; 8];
    let mut count = 0;
    for row in z - 1..=z + 1 {
        for col in x - 1..=x + 1 {
            let j = row * side + col;
            let b = nodes[j];
            if b.potential >= a.potential {
                continue;
            }
            if col != x
                && row != z
                && !diagonal_allowed(a, b, nodes[row * side + x], nodes[z * side + col])
            {
                continue;
            }
            candidates[count] = j;
            count += 1;
        }
    }
    candidates[..count]
        .sort_unstable_by(|&u, &v| nodes[u].potential.total_cmp(&nodes[v].potential));
    let mut best = (f64::INFINITY, i);
    'candidate: for &j in &candidates[..count] {
        let b = nodes[j];
        let descent = 0.75 * (a.potential - b.potential);
        if -descent > best.0 {
            break;
        }
        let mut low = a.potential;
        let mut barrier = 0f64;
        let mut excavation = 0.;
        for t in [0.125, 0.25, 0.375, 0.5, 0.625, 0.75, 0.875] {
            let h = land_height(seed, p, a.x + (b.x - a.x) * t, a.z + (b.z - a.z) * t)
                - 12. * p.amplitude / 1000.;
            excavation += (h - (a.potential + (b.potential - a.potential) * t)).max(0.);
            barrier = barrier.max(h - low);
            low = low.min(h);
            let minimum = 7. * barrier + 0.45 * excavation - 0.75 * (a.potential - b.potential);
            if minimum > best.0 {
                continue 'candidate;
            }
        }
        barrier = barrier.max(b.potential - low);
        let cost = 7. * barrier + 0.45 * excavation - 0.75 * (a.potential - b.potential);
        if cost < best.0 || (cost == best.0 && j < best.1) {
            best = (cost, j);
        }
    }
    best.1
}

fn region(seed: u64, p: FbmParams, x: f64, z: f64) -> LocalRegion {
    let spacing = 2400. * p.horizontal_scale / 1800.;
    let rx = (x / (spacing * 4.)).floor() as i64;
    let rz = (z / (spacing * 4.)).floor() as i64;
    let key = Key::new(seed, p, [rx, rz]);
    if let Some(hit) = REGIONS.with(|cache| {
        let mut cache = cache.borrow_mut();
        if let Some((k, value)) = &cache.last {
            if *k == key {
                return Some(Rc::clone(value));
            }
        }
        let hit = cache
            .recent
            .iter()
            .find(|(k, _)| *k == key)
            .map(|(_, value)| Rc::clone(value))?;
        cache.last = Some((key, Rc::clone(&hit)));
        Some(hit)
    }) {
        return hit;
    }
    let capacity = if p.recipe.has_watershed_drainage() { 20 } else { REGION_CACHE_CAPACITY };
    let value = Rc::new(shared_region(key, p, spacing, capacity));
    REGIONS.with(|cache| {
        let mut c = cache.borrow_mut();
        while c.recent.len() >= capacity {
            c.recent.pop_front();
        }
        c.recent.push_back((key, Rc::clone(&value)));
        c.last = Some((key, Rc::clone(&value)));
    });
    value
}

fn shared_region(key: Key, params: FbmParams, spacing: f64, capacity: usize) -> Arc<Region> {
    static REGIONS_IN_USE: Mutex<VecDeque<(Key, RegionBuild)>> = Mutex::new(VecDeque::new());
    // Only the lookup takes the table lock. Different regions can be built
    // concurrently, and eviction leaves readers' immutable handles valid.
    let slot = {
        let mut slots = REGIONS_IN_USE.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((_, existing)) = slots.iter().find(|(old, _)| *old == key) {
            Arc::clone(existing)
        } else {
            let slot = Arc::new(OnceLock::new());
            while slots.len() >= capacity {
                slots.pop_front();
            }
            slots.push_back((key, Arc::clone(&slot)));
            slot
        }
    };
    Arc::clone(slot.get_or_init(|| Arc::new(build_region(key.seed, params, spacing, key.x, key.z))))
}

fn build_region(seed: u64, p: FbmParams, spacing: f64, rx: i64, rz: i64) -> Region {
    let _memo = (p.recipe == FbmRecipe::Eroded)
        .then(|| HeightMemoLease::acquire(Key::new(seed, p, [0, 0])));
    // Build outside the cache borrow. A one-node halo includes every incident
    // edge affecting this region, including diagonals and negative boundaries.
    let watershed = p.recipe.has_watershed_drainage();
    // The row just outside the accumulated halo is needed to choose the
    // downstream link of its outermost contributors.
    // A node two cells outside can drain to a jittered node near the side;
    // the reach's shoulders can then cross it. Include those contributors and
    // leave the same runoff halo around this enlarged descriptor set.
    let extra = usize::from(p.recipe.has_landscape_relief());
    let halo = if watershed {
        RUNOFF_HOPS + 1 + extra
    } else {
        0
    };
    let mut halo = halo;
    let (base, side, mut nodes, links, contributors) = loop {
        let side = 8 + 2 * halo;
        let base = [rx * 4 - 2 - halo as i64, rz * 4 - 2 - halo as i64];
        if p.recipe == FbmRecipe::Eroded {
            if let Some((nodes, links, contributors)) =
                eroded_drainage_nodes(seed, p, base, side, halo)
            {
                break (base, side, nodes, links, contributors);
            }
            halo *= 2;
        } else {
            let nodes: Vec<_> = (0..side * side)
                .map(|i| {
                    node(
                        seed,
                        p,
                        base[0] + (i % side) as i64,
                        base[1] + (i / side) as i64,
                    )
                })
                .collect();
            let links = (0..nodes.len())
                .map(|i| downstream(&nodes, side, i))
                .collect();
            break (base, side, nodes, links, Vec::new());
        }
    };
    let flow = watershed.then(|| accumulated_runoff(&nodes, &links, seed, p));
    let raw_nodes = nodes.clone();
    let mut supports = Vec::new();
    if p.recipe == FbmRecipe::Eroded {
        supports = drainage_grades(
            seed,
            p,
            spacing,
            base,
            side,
            &contributors,
            &mut nodes,
            &links,
            flow.as_ref().unwrap(),
        );
    }
    let river_width = |index: usize| {
        let n = nodes[index];
        let authored = if let Some(flow) = &flow {
            (3. + 10. * flow[index].sqrt()).min(44.)
        } else {
            let [temperature, moisture] = climate(seed, p, n.x, n.z);
            let runoff = (moisture - 0.10 * temperature).clamp(0., 1.);
            8. + 16. * smooth((runoff - 0.15) / 0.60)
        };
        authored * p.horizontal_scale / 1800.
    };
    let mut reaches = Vec::new();
    for j in halo + 1 - extra..halo + 7 + extra {
        for i in halo + 1 - extra..halo + 7 + extra {
            let index = j * side + i;
            let a = nodes[index];
            if a.potential <= 0. {
                continue;
            }
            let next = links[index];
            let b = nodes[next];
            let lake = next == index;
            // The river network carves drainage even where discharge is too
            // low for perennial water. This decision is shared by all
            // segments of a reach, independent of render resolution.
            let wet = !p.recipe.has_landscape_relief()
                || flow.as_ref().is_some_and(|runoff| runoff[index] >= 0.30);
            let width = if lake {
                let radius = flow.as_ref().map_or(100., |flow| lake_radius(p, flow[index]));
                radius * p.horizontal_scale / 1800.
            } else {
                river_width(index)
            };
            let owner = [base[0] + i as i64, base[1] + j as i64];
            let depth = if lake {
                7.
            } else if watershed {
                (0.7 + 0.18 * width * 1800. / p.horizontal_scale).min(7.)
            } else {
                4.
            };
            if lake {
                let lake_end = if let Some(flow) = &flow {
                    // Extend the lake up its principal inlet. Its water stage
                    // remains exactly the shared sink stage.
                    sink_lake_end(index, side, &nodes, &links, flow, width)
                } else {
                    b
                };
                reaches.push(Reach {
                    a,
                    b: lake_end,
                    width,
                    width_b: width,
                    bend: [0.; 2],
                    depth,
                    valley_radius: 3. * width,
                    lake,
                    wet,
                    owner,
                    spillway: false,
                    runoff: flow.as_ref().map_or(0., |flow| flow[index]),
                    grade_span: [0.,1.],
                    segment: 0,
                });
            } else {
                let survey = supports.get(index).and_then(Option::as_deref);
                let (mut points, phase1, phase2) = survey.map_or_else(
                    || {
                        routed_channel(
                            seed,
                            p,
                            spacing,
                            raw_nodes[index],
                            raw_nodes[next],
                            owner,
                            wet,
                        )
                    },
                    |survey| survey.path,
                );
                points[0] = a;
                points[16] = b;
                let length = (b.x - a.x).hypot(b.z - a.z);
                let lip = survey.and_then(|survey| {
                    let fall_key = super::hash(owner[0], owner[1], seed ^ 0xa34f_9207);
                    grade_perennial_channel(
                        seed, p, &mut points, &survey.support, length, fall_key,
                        width.max(river_width(next)),
                    )
                });
                let downstream_width = river_width(next);
                let junctions = if p.recipe == FbmRecipe::Eroded && wet {
                    [index, next].map(|n| junction_pool(&links, &supports, side, n, index, river_width(n)))
                } else {
                    [0.; 2]
                };

                if p.recipe == FbmRecipe::Eroded && wet {
                    if b.potential > 0. && links[next] == next {
                        // Backwater begins where the inlet meets the level lake.
                        // Every overlapping shore control there needs the same head.
                        let radius = lake_radius(p, flow.as_ref().unwrap()[next])
                            * p.horizontal_scale
                            / 1800.;
                        let mut remaining = 2.36 * radius + 8.;
                        for i in (1..16).rev() {
                            if remaining <= 0. {
                                break;
                            }
                            let length = (points[i + 1].x - points[i].x)
                                .hypot(points[i + 1].z - points[i].z);
                            points[i].stage = b.stage;
                            remaining -= length;
                        }
                    }
                } else if p.recipe == FbmRecipe::Eroded {
                    for (i, point) in points.iter_mut().enumerate().take(16).skip(1) {
                        point.stage = a.stage + (b.stage - a.stage) * i as f64 / 16.;
                    }
                }
                let junction_spans = settle_junction_pools(
                    &mut points, junctions, width.max(downstream_width), lip,
                );
                let valley_radius = watershed.then(|| {
                    // Deep channels through uplift need broader shoulders than
                    // the water itself. Look for incision along the entire edge,
                    // so adjacent segments do not abruptly narrow the valley.
                    let incision = points
                        .iter()
                        .step_by(4)
                        .map(|n| land_height(seed, p, n.x, n.z) - n.stage)
                        .fold(0.0_f64, f64::max);
                    let scale = p.horizontal_scale / 1800.;
                    let authored_incision = incision / (p.amplitude / 1000.).max(1e-12);
                    (190. + 2.2 * authored_incision).clamp(190., 820.) * scale
                });
                let max_width: f64 = if watershed { 44. } else { 24. };
                let widths: [f64; 17] = std::array::from_fn(|i| {
                    if i == 0 {
                        return width;
                    }
                    if i == 16 {
                        return downstream_width;
                    }
                    let t = i as f64 / 16.;
                    let baseline = width + t * (downstream_width - width);
                    // Width varies continuously within an edge as well as
                    // between climates. Shared endpoints have exact node widths.
                    let pulse = 1.
                        + 0.14
                            * (std::f64::consts::PI * t).sin().powi(2)
                            * (std::f64::consts::TAU * t + phase2).sin();
                    let pulse = if p.recipe == FbmRecipe::Eroded && wet {
                        // Constrictions alternate with broad bars. Preserve the shared node
                        // widths and the watershed support envelope used by query bounds.
                        let envelope = (std::f64::consts::PI * t).sin().powi(2);
                        let bars = (2. * std::f64::consts::TAU * t + phase1).sin();
                        let throat = if lip == Some(i) {
                            0.66
                        } else if lip == Some(i - 1) {
                            1.20
                        } else {
                            1.
                        };
                        (pulse + envelope * (0.42 * bars - 0.12)) * throat
                    } else {
                        pulse
                    };
                    (baseline * pulse).clamp(
                        if p.recipe == FbmRecipe::Eroded && wet {
                            10. * p.horizontal_scale / 1800.
                        } else {
                            minimum_radius(p) * p.horizontal_scale / 1800.
                        },
                        max_width * p.horizontal_scale / 1800.,
                    )
                });
                // Inner bends collect point bars while the opposite bank
                // stays scoured. The signed turn is shared by adjoining
                // segments and vanishes at confluences and steep chutes.
                let bends: [f64; 17] = std::array::from_fn(|i| {
                    if i == 0 || i == 16 || !wet || p.recipe != FbmRecipe::Eroded {
                        return 0.;
                    }
                    let prev = points[i - 1];
                    let mid = points[i];
                    let next = points[i + 1];
                    let (ax, az) = (mid.x - prev.x, mid.z - prev.z);
                    let (bx, bz) = (next.x - mid.x, next.z - mid.z);
                    let upstream = ax.hypot(az);
                    let downstream = bx.hypot(bz);
                    let grade = (prev.stage - next.stage) / (upstream + downstream).max(1.);
                    let turn = (ax * bz - az * bx) / (upstream * downstream).max(1.);
                    (4.8 * turn).clamp(-0.94, 0.94) * (1. - smooth((grade - 0.006) / 0.038))
                });
                // On the inside of a bend, projected points on adjacent axes
                // are separated along the stream by width*tan(turn/2).
                // Their shared pool spans that overlap on both sides of the bend.
                let pools: [f64; 17] = std::array::from_fn(|i| {
                    if !wet || p.recipe != FbmRecipe::Eroded {
                        return 0.;
                    }
                    if i == 0 || i == 16 {
                        return 0.;
                    }
                    let (a, b, c) = (points[i - 1], points[i], points[i + 1]);
                    let (ax, az) = (b.x - a.x, b.z - a.z);
                    let (bx, bz) = (c.x - b.x, c.z - b.z);
                    let l = ax.hypot(az);
                    let m = bx.hypot(bz);
                    let turn =
                        ((ax * bz - az * bx).abs() / (l * m + ax * bx + az * bz).max(1.)).min(4.);
                    (turn * widths[i] + 4. * smooth(turn / 0.15)).min(0.38 * l.min(m))
                });
                for segment in 0..16 {
                    let segment_width = widths[segment as usize];
                    let segment_width_b = widths[segment as usize + 1];
                    let widest = segment_width.max(segment_width_b);
                    reaches.push(Reach {
                        a: points[segment as usize],
                        b: points[segment as usize + 1],
                        width: segment_width,
                        width_b: segment_width_b,
                        bend: [bends[segment as usize], bends[segment as usize + 1]],
                        depth: if lip.is_some_and(|k| usize::from(segment) == k + 1) {
                            depth * 1.3
                        } else {
                            depth
                        },
                        valley_radius: valley_radius
                            .map_or(18. * widest, |radius| radius.max(14. * widest)),
                        lake,
                        spillway: lip == Some(segment as usize),
                        runoff: flow.as_ref().map_or(0., |flow| flow[index]),
                        grade_span: if lip == Some(segment as usize) {
                            [0., 1.]
                        } else {
                            let i = segment as usize;
                            let length = (points[i + 1].x - points[i].x)
                                .hypot(points[i + 1].z - points[i].z);
                            let [start, tail] = junction_spans[i];
                            let end = 1. - tail;
                            let free = end - start;
                            [
                                (pools[i] / length).clamp(start, start + 0.40 * free),
                                (1. - pools[i + 1] / length).clamp(end - 0.40 * free, end),
                            ]
                        },
                        wet,
                        owner,
                        segment,
                    });
                }
            }
        }
    }
    let origin = [rx as f64 * spacing * 4., rz as f64 * spacing * 4.];
    let bin_size = spacing / (REGION_BINS_PER_AXIS as f64 / 4.);
    let mut bins = vec![Vec::new(); REGION_BINS_PER_AXIS * REGION_BINS_PER_AXIS];
    for (i, r) in reaches.iter().enumerate() {
        let radius = r.outer_radius();
        let ax = ((r.a.x.min(r.b.x) - radius - origin[0]) / bin_size).floor() as i64;
        let bx = ((r.a.x.max(r.b.x) + radius - origin[0]) / bin_size).floor() as i64;
        let az = ((r.a.z.min(r.b.z) - radius - origin[1]) / bin_size).floor() as i64;
        let bz = ((r.a.z.max(r.b.z) + radius - origin[1]) / bin_size).floor() as i64;
        for iz in az.max(0)..=bz.min((REGION_BINS_PER_AXIS - 1) as i64) {
            for ix in ax.max(0)..=bx.min((REGION_BINS_PER_AXIS - 1) as i64) {
                bins[iz as usize * REGION_BINS_PER_AXIS + ix as usize].push(i);
            }
        }
    }
    Region {
        reaches,
        bins,
        origin,
        bin_size,
    }
}

/// Follow the actual overlap of the incident wet footprints. In an acute
/// confluence it can extend well beyond either branch's last station.
fn junction_pool(
    links: &[usize], surveys: &[Option<Arc<ChannelSurvey>>], side: usize,
    node: usize, owner: usize, width: f64,
) -> f64 {
    let Some(target) = &surveys[owner] else { return 0.; };
    let station = |survey: &ChannelSurvey, source: usize, i: usize| {
        survey.path.0[if source == node { i } else { 16 - i }]
    };
    let (x, z) = (node % side, node / side);
    let center = station(target, owner, 0);
    let first = station(target, owner, 1);
    let clearance = 2. * width + 2. * NATIVE_CONTROL_DIAGONAL;
    let mut radius = 0f64;
    for source in (z - 1..=z + 1).flat_map(|r| (x - 1..=x + 1).map(move |c| r * side + c)) {
        if source == owner || (source != node && links[source] != node) {
            continue;
        }
        let Some(neighbor) = &surveys[source] else { continue; };
        let other = station(neighbor, source, 1);
        let dot = (first.x - center.x) * (other.x - center.x)
            + (first.z - center.z) * (other.z - center.z);
        if (source == node || owner == node) && dot <= 0. {
            continue; // Normal downstream continuation through the node.
        }
        let overlaps = |x: f64, z: f64| {
            neighbor.path.0.windows(2).any(|pair| {
                let dx = pair[1].x - pair[0].x;
                let dz = pair[1].z - pair[0].z;
                let rx = x - pair[0].x;
                let rz = z - pair[0].z;
                let t = ((rx * dx + rz * dz) / (dx * dx + dz * dz)).clamp(0., 1.);
                (rx - t * dx).powi(2) + (rz - t * dz).powi(2) <= clearance * clearance
            })
        };
        let mut extent = 0.;
        for k in 0..16 {
            let a = station(target, owner, k);
            let b = station(target, owner, k + 1);
            let dx = b.x - a.x;
            let dz = b.z - a.z;
            let length = dx.hypot(dz);
            if overlaps(b.x, b.z) {
                extent += length;
                continue;
            }
            let (mut lo, mut hi) = (0., 1.);
            for _ in 0..10 {
                let t = 0.5 * (lo + hi);
                if overlaps(a.x + t * dx, a.z + t * dz) { lo = t; } else { hi = t; }
            }
            extent += hi * length;
            break;
        }
        radius = radius.max(extent);
    }
    radius
}

/// Keep all surveyed XZ stations. Set whole and partial segments in the shared
/// pool to the receiving head, then ease the remaining grade into that pool.
fn settle_junction_pools(
    points: &mut [Node; 17], radii: [f64; 2], width: f64, lip: Option<usize>,
) -> [[f64; 2]; 16] {
    let mut clips = [[0.; 2]; 16];
    if radii == [0.; 2] { return clips; }
    let mut arc = [0.; 17];
    let lengths: [f64; 16] = std::array::from_fn(|i| {
        (points[i + 1].x - points[i].x).hypot(points[i + 1].z - points[i].z)
    });
    for i in 0..16 { arc[i + 1] = arc[i] + lengths[i]; }
    let length = arc[16];
    let blend = width + NATIVE_CONTROL_DIAGONAL;
    let limits = lip.map_or([length; 2], |i| [arc[i], length - arc[i + 1]]);
    let mut radii: [f64; 2] = std::array::from_fn(|s| radii[s].min((limits[s] - blend).max(0.)));
    let sum = radii[0] + radii[1];
    if sum == 0. { return clips; }
    if sum + 2. * blend > 0.95 * length {
        let scale = ((0.95 * length - 2. * blend) / sum).clamp(0., 1.);
        radii = radii.map(|r| r * scale);
    }
    for (side, radius) in radii.into_iter().enumerate() {
        if radius <= 0. { continue; }
        let stage = points[if side == 0 { 0 } else { 16 }].stage;
        for k in 0..16 {
            let (i, j, start, end) = if side == 0 {
                (k, k + 1, arc[k], arc[k + 1])
            } else {
                (15 - k, 15 - k, length - arc[16 - k], length - arc[15 - k])
            };
            if (start..end).contains(&radius) {
                clips[i][side] = (radius - start) / lengths[i];
            }
            if end <= radius {
                points[j].stage = stage;
            } else if end < radius + blend {
                points[j].stage = stage + smooth((end - radius) / blend) * (points[j].stage - stage);
            }
        }
    }
    clips
}

/// Keep each meander inside its own part of the drainage mesh. Two channels
/// can share a junction, but cannot cross each other at different stages.
fn bend_corridor(
    seed: u64,
    p: FbmParams,
    spacing: f64,
    owner: [i64; 2],
    a: Node,
    b: Node,
) -> [[f64; 2]; 17] {
    let nodes: [Node; 25] = std::array::from_fn(|i| {
        node(
            seed,
            p,
            owner[0] + (i % 5) as i64 - 2,
            owner[1] + (i / 5) as i64 - 2,
        )
    });
    let mut edges = Vec::new();
    let mut edge = |u: Node, v: Node| {
        if (u == a && v == b) || (v == a && u == b) {
            return;
        }
        let dx = v.x - u.x;
        let dz = v.z - u.z;
        edges.push((u.x, u.z, dx, dz, 1. / (dx * dx + dz * dz)));
    };
    for z in 0..5 {
        for x in 0..5 {
            let i = z * 5 + x;
            if x < 4 {
                edge(nodes[i], nodes[i + 1]);
            }
            if z < 4 {
                edge(nodes[i], nodes[i + 5]);
            }
            if x < 4 && z < 4 {
                if diagonal_allowed(nodes[i], nodes[i + 6], nodes[i + 1], nodes[i + 5]) {
                    edge(nodes[i], nodes[i + 6]);
                } else {
                    edge(nodes[i + 1], nodes[i + 5]);
                }
            }
        }
    }
    let dx = b.x - a.x;
    let dz = b.z - a.z;
    let length = dx.hypot(dz);
    let margin = 44. * p.horizontal_scale / 1800. + 8.;
    std::array::from_fn(|i| {
        if i == 0 || i == 16 {
            return [0.; 2];
        }
        let t = i as f64 / 16.;
        let x = a.x + t * dx;
        let z = a.z + t * dz;
        [-1., 1.].map(|sign| {
            let touches = |id: usize, offset: f64| {
                let px = x - sign * offset * dz / length;
                let pz = z + sign * offset * dx / length;
                let (ax, az, u, v, inv) = edges[id];
                let t = ((px - ax) * u * inv + (pz - az) * v * inv).clamp(0., 1.);
                let ex = px - ax - u * t;
                let ez = pz - az - v * t;
                ex * ex + ez * ez < (offset + margin) * (offset + margin)
            };
            let mut lo = 0.;
            let mut hi = 0.51 * spacing;
            // The clearance disks grow by the same distance as their centres
            // move. Every smaller disk fits inside this largest one.
            let mut nearby = [0u8; 64];
            let mut n = 0;
            for id in 0..edges.len() {
                if touches(id, hi) {
                    nearby[n] = id as u8;
                    n += 1;
                }
            }
            for _ in 0..9 {
                let offset = (lo + hi) * 0.5;
                let clear = nearby[..n]
                    .iter()
                    .all(|&id| !touches(usize::from(id), offset));
                if clear {
                    lo = offset;
                } else {
                    hi = offset;
                }
            }
            sign * lo
        })
    })
}

fn routed_channel(
    seed: u64,
    p: FbmParams,
    spacing: f64,
    a: Node,
    b: Node,
    owner: [i64; 2],
    wet: bool,
) -> ([Node; 17], f64, f64) {
    // The source path is finite and independent of cache regions.
    // Every segment shares its exact endpoint/stage with the next.
    let dx = b.x - a.x;
    let dz = b.z - a.z;
    let length = dx.hypot(dz);
    // Two explicit bounded oscillations keep bends legible at the
    // kilometre node scale; low-amplitude FBM alone looked straight.
    // The envelope has zero value/slope at both shared nodes.
    // The bend, endpoint jitter and valley support together
    // span less than one grid interval beyond incident nodes.
    let phase = |salt| {
        let bits = super::hash(owner[0], owner[1], seed ^ salt);
        (bits >> 11) as f64 / ((1u64 << 53) as f64) * std::f64::consts::TAU
    };
    let phase1 = phase(0x5191);
    let phase2 = phase(0x5192);
    let signal = |t: f64| {
        0.75 * (std::f64::consts::TAU * t + phase1).sin()
            + 0.25 * (2. * std::f64::consts::TAU * t + phase2).sin()
    };
    let fitted = (p.recipe == FbmRecipe::Eroded).then(|| {
        let limits = if wet {
            bend_corridor(seed, p, spacing, owner, a, b)
        } else {
            [[-spacing, spacing]; 17]
        };
        let bounded = |mut offsets: [f64; 17]| {
            for i in 0..17 {
                offsets[i] = offsets[i].clamp(limits[i][0], limits[i][1]);
            }
            offsets
        };
        let surveyed = |x: f64, z: f64| {
            let t = (((x - a.x) * dx + (z - a.z) * dz) / (length * length)).clamp(0., 1.);
            let k = (t * 16.).round() as usize;
            let offset =
                (((z - a.z) * dx - (x - a.x) * dz) / length).clamp(limits[k][0], limits[k][1]);
            land_height(
                seed,
                p,
                a.x + dx * t - dz * offset / length,
                a.z + dz * t + dx * offset / length,
            )
        };
        let metres = p.amplitude / 1000.;
        let gradient =
            (a.stage - b.stage).abs() * (p.horizontal_scale / 1800.) / (length * metres).max(1e-9);
        let migration = if wet {
            1. - smooth((gradient - 0.006) / 0.033)
        } else {
            0.
        };
        let regular = bounded(eroded_relief::river_offsets(
            spacing,
            [a.x, a.z],
            [b.x, b.z],
            [a.stage, b.stage],
            metres,
            migration,
            |t| ((0.68 + 0.55 * migration) * signal(t)).clamp(-1., 1.),
            surveyed,
        ));
        if !wet {
            return regular;
        }
        let terrain_cost = |offsets: &[f64; 17]| {
            let mut low = a.stage;
            let mut worst = 0f64;
            let mut cumulative = 0.;
            for i in 1..16 {
                let t = i as f64 / 16.;
                let x = a.x + t * dx - dz / length * offsets[i];
                let z = a.z + t * dz + dx / length * offsets[i];
                let h = land_height(seed, p, x, z);
                low = low.min(a.stage + t * (b.stage - a.stage)).min(h);
                let incision = h - low;
                worst = worst.max(incision);
                cumulative += incision;
            }
            worst + 0.04 * cumulative + 1.8 * (b.stage - low).max(0.)
        };
        let cost = terrain_cost(&regular);
        if cost < 72. * metres {
            return regular;
        }
        let pass = bounded(eroded_relief::mountain_river_offsets(
            spacing,
            [a.x, a.z],
            [b.x, b.z],
            [a.stage, b.stage],
            metres,
            migration,
            |t| ((0.68 + 0.55 * migration) * signal(t)).clamp(-1., 1.),
            surveyed,
        ));
        if terrain_cost(&pass) < cost {
            pass
        } else {
            regular
        }
    });
    let points: [Node; 17] = std::array::from_fn(|i| {
        if i == 0 {
            return a;
        }
        if i == 16 {
            return b;
        }
        let t = i as f64 / 16.;
        let offset = fitted.as_ref().map_or_else(
            || 0.16 * spacing * (std::f64::consts::PI * t).sin().powi(2) * signal(t),
            |offsets| offsets[i],
        );
        Node {
            x: a.x + t * dx - dz / length * offset,
            z: a.z + t * dz + dx / length * offset,
            stage: a.stage + t * (b.stage - a.stage),
            potential: a.potential + t * (b.potential - a.potential),
        }
    });
    (points, phase1, phase2)
}

struct ChannelSurvey {
    path: ([Node; 17], f64, f64),
    support: [f64; 16],
}

fn survey_channel(
    seed: u64,
    p: FbmParams,
    spacing: f64,
    a: Node,
    b: Node,
    owner: [i64; 2],
    bank: f64,
) -> Arc<ChannelSurvey> {
    type SurveySlot = Arc<OnceLock<Arc<ChannelSurvey>>>;
    static SURVEYS: OnceLock<DrainageCache<(u64, SurveySlot)>> = OnceLock::new();
    let key = Key::new(seed, p, owner);
    let cache = SURVEYS.get_or_init(|| DrainageCache::new(32));
    let (shard, slot) = cache.index(key);
    let entry = {
        let mut slots = cache.shards[shard]
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        if let Some((_, (_, entry))) = slots[slot]
            .as_ref()
            .filter(|(k, (width, _))| *k == key && *width == bank.to_bits())
        {
            Arc::clone(entry)
        } else {
            let entry = Arc::new(OnceLock::new());
            slots[slot] = Some((key, (bank.to_bits(), Arc::clone(&entry))));
            entry
        }
    };
    Arc::clone(entry.get_or_init(|| {
        let path = routed_channel(seed, p, spacing, a, b, owner, true);
        let mut support = [f64::INFINITY; 16];
        let scale = p.horizontal_scale / 1800.;
        let metres = p.amplitude / 1000.;
        for (k, pair) in path.0.windows(2).enumerate() {
            let dx = pair[1].x - pair[0].x;
            let dz = pair[1].z - pair[0].z;
            let length = dx.hypot(dz);
            let nx = -dz / length * bank;
            let nz = dx / length * bank;
            let steps = (length / (32. * scale)).ceil() as usize;
            for j in 0..=steps {
                let t = j as f64 / steps as f64;
                let x = pair[0].x + dx * t;
                let z = pair[0].z + dz * t;
                for across in [-1., 0., 1.] {
                    let h = land_height(seed, p, x + nx * across, z + nz * across);
                    support[k] = support[k].min(h - 2.5 * metres);
                }
            }
        }
        Arc::new(ChannelSurvey { path, support })
    }))
}

fn lake_radius(p: FbmParams, runoff: f64) -> f64 {
    (38. + 21. * runoff.sqrt()).min(maximum_lake_radius(p))
}

fn sink_lake_end(
    index: usize,
    side: usize,
    nodes: &[Node],
    links: &[usize],
    flow: &[f64],
    width: f64,
) -> Node {
    let lake = nodes[index];
    let (i, j) = (index % side, index / side);
    let inlet = (j - 1..=j + 1)
        .flat_map(|row| (i - 1..=i + 1).map(move |col| row * side + col))
        .filter(|&k| k != index && links[k] == index)
        .max_by(|&a, &b| flow[a].total_cmp(&flow[b]));
    inlet.map_or(lake, |k| {
        let dx = nodes[k].x - lake.x;
        let dz = nodes[k].z - lake.z;
        let extension = 1.35 * width / dx.hypot(dz);
        Node {
            x: lake.x + dx * extension,
            z: lake.z + dz * extension,
            ..lake
        }
    })
}

/// Locate the lowest bedrock on the two rounded ends and the sides of the
/// terminal basin. One metre of freeboard covers the native bank transition.
fn lake_sill(seed: u64, p: FbmParams, a: Node, b: Node, width: f64) -> f64 {
    let dx = b.x - a.x;
    let dz = b.z - a.z;
    let mut low = f64::INFINITY;
    let mut at = |c: Node, u: f64, v: f64| {
        low = low.min(land_height(seed, p, c.x + width * u, c.z + width * v));
    };
    for k in 0..64 {
        let (v, u) = (k as f64 * (std::f64::consts::TAU / 64.)).sin_cos();
        at(if dx * u + dz * v > 0. { b } else { a }, u, v);
    }
    let length = dx.hypot(dz);
    if length > 0. {
        for k in 0..=8 {
            let f = k as f64 / 8.;
            let c = Node {
                x: a.x + dx * f,
                z: a.z + dz * f,
                ..a
            };
            at(c, -dz / length, dx / length);
            at(c, dz / length, -dx / length);
        }
    }
    (low - 1.0 * p.amplitude / 1000.).max(0.)
}

/// Survey the actual routed valley before choosing shared junction levels.
/// A low saddle upstream constrains the outlet even when the outlet's own
/// terrain rises. Keeping this constraint on nodes makes neighboring owners
/// agree on their receiving level at confluences.
fn drainage_grades(
    seed: u64,
    p: FbmParams,
    spacing: f64,
    base: [i64; 2],
    side: usize,
    needed: &[bool],
    nodes: &mut [Node],
    links: &[usize],
    flow: &[f64],
) -> Vec<Option<Arc<ChannelSurvey>>> {
    let scale = p.horizontal_scale / 1800.;
    let mut stages: Vec<_> = nodes.iter().map(|n| n.stage).collect();
    let mut supports = vec![None; nodes.len()];
    for i in 0..nodes.len() {
        let next = links[i];
        if !needed[i] || flow[i] < 0.30 {
            continue;
        }
        if next == i {
            if nodes[i].potential > 0. {
                let width = lake_radius(p, flow[i]) * scale;
                let end = sink_lake_end(i, side, nodes, links, flow, width);
                stages[i] = stages[i].min(lake_sill(seed, p, nodes[i], end, width));
            }
            continue;
        }
        let owner = [base[0] + (i % side) as i64, base[1] + (i / side) as i64];
        let bank = (3. + 10. * flow[i].max(flow[next]).sqrt()).min(44.) * scale + 4. * scale;
        let survey = survey_channel(seed, p, spacing, nodes[i], nodes[next], owner, bank);
        stages[i] = stages[i].min(survey.support[0].max(0.));
        stages[next] = stages[next].min(
            survey
                .support
                .iter()
                .copied()
                .fold(f64::INFINITY, f64::min)
                .max(0.),
        );
        supports[i] = Some(survey);
    }
    // Links strictly descend in raw potential. Process the actual headwaters
    // first; one pass carries all measured saddle levels to their outlets.
    let mut order: Vec<_> = (0..nodes.len()).filter(|&i| needed[i]).collect();
    order.sort_unstable_by(|&a, &b| nodes[b].potential.total_cmp(&nodes[a].potential));
    for i in order {
        let next = links[i];
        stages[next] = stages[next].min(stages[i]);
    }
    for (node, stage) in nodes.iter_mut().zip(stages) {
        node.stage = stage;
    }
    supports
}

/// Fit the longitudinal profile to the land along the routed centerline.
/// Low saddles can constrain every downstream station. Both drainage nodes
/// keep their shared stages, including the zero at an ocean outlet.
fn grade_perennial_channel(
    seed: u64, p: FbmParams, points: &mut [Node; 17], support: &[f64; 16],
    length: f64, fall_key: u64, width: f64,
) -> Option<usize> {
    let original = *points;
    let a = original[0];
    let b = original[16];
    let drop = a.stage - b.stage;
    let metres = p.amplitude / 1000.;
    let scale = p.horizontal_scale / 1800.;
    let fall_part = (drop * 0.55).min(18. * metres);
    let can_fall = drop > 7. * metres && drop * scale > 0.009 * length * metres && fall_key & 3 != 0;
    let start = ((fall_key >> 8) % 8) as usize;
    let candidates = (0..8).take(if can_fall { 8 } else { 0 })
        .map(|n| 4 + (start + n) % 8)
        .filter(|&i| {
        // A sharp turn at the crest or toe makes the upper and lower
        // channels overlap across the bank. Place the notch on a run for
        // which the incoming and departing water follow the face.
        let direction = |a: Node, b: Node| {
            let x = b.x - a.x;
            let z = b.z - a.z;
            let length = x.hypot(z);
            [x / length, z / length]
        };
        let enter = direction(original[i - 1], original[i]);
        let face = direction(original[i], original[i + 1]);
        let exit = direction(original[i], original[i + 2]);
        // At a vertical face a control can lose metres of head. Keeping
        // each horizontal component directed downstream prevents the next
        // centerline sample from stepping back across that control.
        if (0..2).any(|axis| enter[axis] * face[axis] < 0. || exit[axis] * face[axis] < 0.)
            || enter[0] * face[0] + enter[1] * face[1] < 0.65
            || exit[0] * face[0] + exit[1] * face[1] < 0.65
        {
            return false;
        }
        // A low saddle before the lip can consume the head needed for the fall.
        let lip_stage = a.stage - (drop - fall_part) * i as f64 / 16.;
        let head = support[..=i].iter().copied().fold(lip_stage, f64::min);
        head - b.stage >= fall_part + metres

        });
    for i in candidates {
        *points = original;
        fit_channel_grade(p, points, support, length, Some(i), fall_part);
        if plunge_outflow_supported(seed, p, original[i + 1], points[i + 1], points[i + 2], width) {
            return Some(i);
        }
    }
    *points = original;
    fit_channel_grade(p, points, support, length, None, fall_part);
    None
}

/// Moving a waterfall toe shortens the adjoining bend. When the new axis
/// leaves its surveyed corridor, check its own bed and both banks before
/// letting it carry water. An unsuitable site yields to the next bedrock lip.
fn plunge_outflow_supported(seed: u64, p: FbmParams, original: Node, toe: Node, end: Node, width: f64) -> bool {
    let dx = end.x - toe.x;
    let dz = end.z - toe.z;
    let length = dx.hypot(dz);
    let scale = p.horizontal_scale / 1800.;
    let departure = ((original.x - toe.x) * dz - (original.z - toe.z) * dx).abs() / length;
    if departure <= 4. * scale { return true; }
    let bank = width + 4. * scale;
    let count = (length / (16. * scale)).ceil() as usize;
    let sediment = 2.5 * (p.amplitude / 1000.);
    (0..=count).all(|i| {
        let t = i as f64 / count as f64;
        let stage = toe.stage + (end.stage - toe.stage) * ((t - 0.38) / 0.62).clamp(0., 1.);
        let x = toe.x + t * dx;
        let z = toe.z + t * dz;
        [-1., 0., 1.].into_iter().all(|side| {
            let land = land_height(seed, p, x - side * dz / length * bank, z + side * dx / length * bank);
            stage <= (land + sediment).max(0.)
        })
    })
}

fn fit_channel_grade(p: FbmParams, points: &mut [Node; 17], support: &[f64; 16], length: f64, lip: Option<usize>, fall_part: f64) {
    let a = points[0];
    let b = points[16];
    let drop = a.stage - b.stage;
    let scale = p.horizontal_scale / 1800.;
    let mut positions: [f64; 17] = std::array::from_fn(|i| i as f64 / 16.);
    if let Some(i) = lip {
        // A fall projects across two or more native controls. Its streamwise
        // slope survives interpolation at oblique headings.
        let run = (0.65 * fall_part).clamp(9. * scale, 16. * scale);
        let fraction = (run * 16. / length).min(1.);
        let upper = points[i];
        let lower = &mut points[i + 1];
        lower.x = upper.x + fraction * (lower.x - upper.x);
        lower.z = upper.z + fraction * (lower.z - upper.z);
        lower.potential = upper.potential + fraction * (lower.potential - upper.potential);
        positions[i + 1] = (i as f64 + fraction) / 16.;
    }
    let head_loss = if lip.is_some() {
        drop - fall_part
    } else {
        drop
    };
    let low_grade = if b.stage > 0. { 0.015 * head_loss } else { 0. };
    for i in 1..16 {
        let t = positions[i];
        let floor = b.stage + low_grade * (1. - t);
        let below_lip = lip.is_some_and(|k| i > k);
        let nominal = a.stage - head_loss * t - if below_lip { fall_part } else { 0. };
        let fall = if lip == Some(i - 1) { fall_part } else { 0. };
        let ceiling = points[i - 1].stage - low_grade * (t - positions[i - 1]) - fall;
        let bedrock = if lip == Some(i) {
            support[i].min(support[i + 1] + fall_part)
        } else if lip == Some(i - 1) {
            support[i - 1].min(support[i])
        } else {
            support[i]
        };
        points[i].stage = nominal.min(bedrock).min(ceiling).max(floor);
    }
}


fn projection_t(r: Reach, x: f64, z: f64) -> f64 {
    let dx = r.b.x - r.a.x;
    let dz = r.b.z - r.a.z;
    let denom = dx * dx + dz * dz;
    if denom > 0. {
        (((x - r.a.x) * dx + (z - r.a.z) * dz) / denom).clamp(0., 1.)
    } else {
        0.
    }
}
fn project(r: Reach, x: f64, z: f64) -> (f64, f64) {
    let dx = r.b.x - r.a.x;
    let dz = r.b.z - r.a.z;
    let t = projection_t(r, x, z);
    (
        (x - r.a.x - t * dx).hypot(z - r.a.z - t * dz),
        r.stage_at(t),
    )
}
/// The Highlands renderer shares the regional weather model. Use the true
/// 3D surface for elevation, lapse and sea occupancy, without a drainage map.
pub(super) fn highlands_fields(seed: u64, mut p: FbmParams, x: f64, z: f64, ground: f64) -> SeededFields {
    p.recipe = FbmRecipe::Eroded;
    let climate = regional_climate(seed, p, x, z);
    let temperature = climate.warmth - 0.00019 * ground.max(0.);
    let biome = if ground < -4. {
        SeededBiome::Ocean
    } else if ground < 10. {
        SeededBiome::Coast
    } else if temperature < 0.29 {
        SeededBiome::Tundra
    } else if ground > 350. {
        SeededBiome::Mountains
    } else if climate.moisture < 0.39 && temperature > 0.48 {
        SeededBiome::Desert
    } else if climate.moisture >= 0.56 {
        SeededBiome::Woodland
    } else if climate.moisture < 0.44 {
        SeededBiome::Steppe
    } else {
        SeededBiome::Plains
    };
    SeededFields {
        continentalness: smooth((ground + 100.) / 200.),
        temperature,
        moisture: climate.moisture,
        mountain: smooth(ground / 500.),
        biome,
        ground_height_m: ground,
        water_height_m: (ground < 0.).then_some(0.),
        dune_potential: 0.,
        summer_warmth_offset: climate.summer,
    }
}

pub(super) fn climate_surface(seed: u64, p: FbmParams, x: f64, z: f64) -> [f64; 3] {
    let land = land(seed, p, x, z);
    let climate = land.climate.unwrap_or_else(|| regional_climate(seed, p, x, z));
    [land.h, climate.warmth, climate.moisture]
}

#[derive(Clone, Copy)]
pub(super) struct Tarn {
    pub center: [f64; 2],
    pub radii: [f64; 2],
    pub stage: f64,
    pub depth: f64,
}

pub(super) fn tarn_pitch(p: FbmParams) -> f64 {
    338. * p.horizontal_scale / 1800.
}

thread_local! {
    static TARNS: RefCell<Vec<Option<(Key, Option<Tarn>)>>> = const { RefCell::new(Vec::new()) };
}

pub(super) fn tarn(seed: u64, p: FbmParams, ix: i64, iz: i64) -> Option<Tarn> {
    let key = Key {
        seed, recipe: p.recipe, scale: p.horizontal_scale.to_bits(),
        amplitude: p.amplitude.to_bits(), octaves: p.octaves, roughness: p.roughness.to_bits(),
        x: ix, z: iz,
    };
    let hash = super::hash(ix, iz, seed ^ 0xe1c9_ac19_62d7_f3e5);
    if hash & 7 > 4 {
        return None;
    }
    TARNS.with(|cache| {
        let mut slots = cache.borrow_mut();
        if slots.is_empty() {
            slots.resize(512, None);
        }
        let slot = &mut slots[(hash >> 7) as usize & 511];
        if let Some((previous, value)) = *slot {
            if previous == key {
                return value;
            }
        }
        let value = place_tarn(seed, p, ix, iz, hash);
        *slot = Some((key, value));
        value
    })
}

fn place_tarn(seed: u64, p: FbmParams, ix: i64, iz: i64, hash: u64) -> Option<Tarn> {
    let unit = |shift| ((hash >> shift) & 255u64) as f64 / 255.;
    let pitch = tarn_pitch(p);
    let relief = p.amplitude / 1000.;
    let center = [
        (ix as f64 + 0.30 + 0.40 * unit(16)) * pitch,
        (iz as f64 + 0.30 + 0.40 * unit(24)) * pitch,
    ];
    let [x, z] = center;
    let c = regional_climate(seed, p, x, z);
    if c.warmth > 0.41 || c.moisture < 0.31 || relief <= 0. {
        return None;
    }
    let h = land(seed, p, x, z).h;
    if !(15. * relief..550. * relief).contains(&h) || c.warmth + c.summer - 0.00019 * h >= 0.38 {
        return None;
    }
    let radii = [(0.101 + 0.080 * unit(32)) * pitch, (0.082 + 0.077 * unit(40)) * pitch];
    let mut rim = [h; 2];
    for [u, v] in [[1.,0.],[-1.,0.],[0.,1.],[0.,-1.],[0.72,0.72],[-0.72,-0.72]] {
        let height = land(seed, p, x + u * radii[0], z + v * radii[1]).h;
        rim = [rim[0].min(height), rim[1].max(height)];
    }
    let stage = rim[0] - 0.32 * relief;
    if rim[1] - rim[0] > 13. * relief || h - stage > 5. * relief {
        return None;
    }
    let reach_padding = 1.26 * radii[0].max(radii[1]);
    let watershed = region(seed, p, x, z);
    if watershed.reaches.iter().any(|r| {
        if r.a.stage.max(r.b.stage) <= 0. {
            return false;
        }
        let (distance, _) = project(*r, x, z);
        // Dry reaches still carve a valley. A hanging pond must clear that
        // incision too, or its water depth can exceed the fixed lake roof.
        let floodplain = if r.wet {
            (r.width.max(r.width_b) * 4.5).max(28. * p.horizontal_scale / 1800.)
        } else {
            r.outer_radius()
        };
        distance < reach_padding + floodplain
    }) {
        return None;
    }
    // Certify representative points in the interior against the carved
    // primary bed as well as the uncut land. Tarn construction must not
    // recurse into the tarn cache or the secondary watershed.
    for u in [-0.24, 0., 0.24] {
        for v in [-0.24, 0., 0.24] {
            let px = x + u * radii[0];
            let pz = z + v * radii[1];
            let primary = evaluate::<false, false>(seed, p, px, pz, false);
            if primary.fields.water_height_m.is_some()
                || primary.floodplain > 0.
                || !(stage - 0.48 * relief..stage + 4.6 * relief).contains(&primary.fields.ground_height_m)
            {
                return None;
            }
        }
    }
    Some(Tarn { center, radii, stage, depth: (1.35 + 1.55 * unit(48)) * relief })
}

pub(super) fn fields(seed: u64, p: FbmParams, x: f64, z: f64) -> SeededFields {
    fields_with_relief(seed, p, x, z, true)
}

fn fields_with_relief(seed: u64, p: FbmParams, x: f64, z: f64, secondary: bool) -> SeededFields {
    evaluate::<true, false>(seed, p, x, z, secondary).fields
}

#[derive(Clone, Copy)]
struct Streambed {
    scour: f64,
    bend: f64,
    incision: f64,
}

impl Streambed {
    fn at(r: Reach, x: f64, z: f64, t: f64, natural_height: f64, p: FbmParams) -> Self {
        let dx = r.b.x - r.a.x;
        let dz = r.b.z - r.a.z;
        let length = dx.hypot(dz).max(0.01);
        let half_width = r.width + t * (r.width_b - r.width);
        let across = (dx * (z - r.a.z) - dz * (x - r.a.x)) / (length * half_width);
        let bend = across * (r.bend[0] + t * (r.bend[1] - r.bend[0]));
        let relief = p.amplitude / 1000.;
        let gradient = (r.a.stage - r.b.stage) / length;
        let scour = if r.spillway {
            1.
        } else {
            smooth((r.depth * relief * gradient - 0.035) / 0.34)
        };
        let incision = smooth(((natural_height - r.stage_at(t)) / relief - 32.) / 85.);
        Self {
            scour,
            bend,
            incision,
        }
    }

    fn substrate(self, coarse: f64, outcrop: f64, coastal: bool) -> (Material, Material) {
        let exposure = self.scour
            + 0.52 * (-self.bend).max(0.)
            + 0.37 * self.incision
            + 0.29 * outcrop.min(1.)
            + 0.19 * coarse;
        if exposure > 0.82 {
            return (Material::Stone, Material::Stone);
        }
        // Gravel bars retain sandy pockets between exposed stones. The
        // lattice resolves this Sand-over-Stone unit at native cell size.
        if self.bend + 0.12 * coarse > 0.12 || exposure > 0.31 {
            return (Material::Sand, Material::Stone);
        }
        if coastal || self.bend + 0.23 * coarse > 0.08 {
            return (Material::Sand, Material::Sand);
        }
        (Material::Soil, Material::Soil)
    }
}

struct TerrainState {
    fields: SeededFields,
    outcrop: f64,
    rubble: f64,
    snow_chute: f64,
    glacial_trough: f64,
    cut: f64,
    floodplain: f64,
    parent_grade: [f64; 2],
    streambed: Option<Streambed>,
}

fn evaluate<const TARNS: bool, const STREAMBED: bool>(seed: u64, p: FbmParams, x: f64, z: f64, secondary: bool) -> TerrainState {
    let l = land(seed, p, x, z);
    let mut ground = l.h;
    let mut water = if ground < 0. { Some(0.) } else { None };
    let watershed = p.recipe.has_watershed_drainage();
    let relief = p.amplitude / 1000.;
    let land_water_ceiling = (l.h + WATERSHED_WATER_ABOVE_LAND * relief).max(0.);
    let mut nearest_bank: Option<(f64, f64)> = None;
    let mut abutment = 0.0_f64;
    let mut streambed = None;
    if p.amplitude > 0. {
        let region = region(seed, p, x, z);
        let mut weighted_ground = ground;
        let mut total_weight = 1.;
        let mut river_stage = f64::NEG_INFINITY;
        let mut wet_axis_distance = f64::INFINITY;
        let mut channel_bed = None;
        let mut sediment_reach = None;
        let mut nearest_crest = f64::INFINITY;
        let mut crest = None;
        let mut lake_stage: Option<f64> = None;
        let mut lake_profile: Option<(f64, f64, f64)> = None;
        let mut sill_height = 0.;
        let mut protected_core = 0.0_f64;
        let mut chute_stage = None;
        let mut feeder_distance = f64::INFINITY;
        for r in region.candidates(x, z) {
            let t = projection_t(r, x, z);
            let dx = r.b.x - r.a.x;
            let dz = r.b.z - r.a.z;
            let d = (x-r.a.x-t*dx).hypot(z-r.a.z-t*dz);
            let stage = r.stage_at(t);
            let outer = r.outer_radius();
            let width = r.width + t * (r.width_b - r.width);
            if d >= outer || stage < 0. {
                continue;
            }
            if r.wet && !r.lake && !r.spillway {
                // A bent feeder or outflow can approach the side of the short
                // spillway. Its thalweg remains open through the rock shoulder.
                let scale = p.horizontal_scale / 1800.;
                if t > 0. && t < 1. {
                    feeder_distance = feeder_distance.min(d);
                }
                let core = (0.55 * width).clamp(7. * scale, 10. * scale);
                protected_core = protected_core.max(1. - smooth((d - core) / (3. * scale)));
            }
            if r.spillway {
                let length = dx.hypot(dz);
                let along = ((x - r.a.x) * dx + (z - r.a.z) * dz) / length;
                let cross = ((z - r.a.z) * dx - (x - r.a.x) * dz).abs() / length;
                let w = r.width.max(r.width_b);
                let edge = (0.56 * w).max(10. * p.horizontal_scale / 1800.);
                let wall = smooth((cross - edge) / (0.28 * w))
                    * (1. - smooth((cross - 1.8 * w) / (1.6 * w)));
                let approach = smooth((along + 3.5 * w) / (1.7 * w));
                let exit = 1. - smooth((along - length - 0.45 * w) / (2.4 * w));
                let influence = wall * approach * exit;
                if influence > abutment {
                    abutment = influence;
                    sill_height = (stage + 3.3 * relief).min(l.h);
                }
                if (0. ..=length).contains(&along) && cross < width {
                    chute_stage = Some((cross, stage, r, t));
                }
            }
            let amplitude = p.amplitude / 1000.;
            let depth = r.depth * amplitude;
            let bank_height = 0.7 * amplitude;
            let profile = if d <= width {
                let q = d / width;
                let cross = dx * (z-r.a.z) - dz * (x-r.a.x);
                let side = f64::from(u8::from(cross > 0.)) - f64::from(u8::from(cross < 0.));
                let bend = r.bend[0] + t * (r.bend[1]-r.bend[0]);
                stage - depth + (depth + bank_height) * smooth(q + side * bend * q * (1.-q))
            } else {
                let t = (d - width) / (outer - width);
                let shoulder = if p.recipe == FbmRecipe::Eroded {
                    // Wide terraces on low reaches. Deeply incised reaches
                    // retain a narrow bench below the steep side of the gorge.
                    let terrace = 0.56 * smooth(t)
                        + 0.19 * smooth((t - 0.10) / 0.14)
                        + 0.25 * smooth((t - 0.57) / 0.36);
                    let gorge = 0.12 * smooth(t)
                        + 0.78 * smooth((t - 0.20) / 0.093)
                        + 0.10 * smooth((t - 0.56) / 0.37);
                    let incised = if r.lake || stage <= 0. { 0. } else {
                        smooth(((l.h - stage) / amplitude - 29.) / 74.)
                    };
                    terrace + (gorge - terrace) * incised
                } else {
                    smooth(t)
                };
                stage + bank_height + (l.h - stage - bank_height) * shoulder
            };
            // Sea-level reach caps may cut the seabed, never raise a ring.
            let profile = if p.recipe.has_watershed_drainage() || (stage == 0. && l.h < 0.) {
                profile.min(l.h)
            } else {
                profile
            };
            if p.recipe == FbmRecipe::Eroded && r.wet && r.lake && stage > 0. {
                let q = d / width;
                if q < 1.55 && lake_profile.is_none_or(|(nearest, ..)| q < nearest) {
                    let bank = smooth((q - 0.59) / 0.18) * (1. - smooth((q - 1.05) / 0.50));
                    lake_profile = Some((q, profile, bank));
                }
            }
            if p.recipe == FbmRecipe::Eroded && r.wet && !r.lake {
                let q = d / width;
                let edge = d - width;
                let rank = if edge < 0. { q - 1. } else { edge };
                let border = (0.35 * width).max(12. * p.horizontal_scale / 1800.);
                let fade = (0.65 * width).max(8. * p.horizontal_scale / 1800.);
                if edge < border + fade && rank < nearest_crest {
                    nearest_crest = rank;
                    // Sediment fills small unsurveyed hollows beneath the
                    // channel. Keep a dry mineral margin where the thalweg
                    // crosses falling land. Its outside toe ends within the
                    // diagonal of one native control patch.
                    let bank = if q <= 1. {
                        let depth = WATERSHED_MAX_WATER_DEPTH;
                        let floor = stage + relief * (-depth + (depth + 0.7) * smooth((q - 0.55) / 0.45));
                        profile.max(floor)
                    } else {
                        let apron = 1. - smooth(edge / NATIVE_CONTROL_DIAGONAL);
                        let ceiling = l.h + apron * (stage + 0.7 * relief - l.h).max(0.);
                        (stage + relief * (0.7 + 1.6 * smooth((q - 1.) / 0.40))).min(ceiling)
                    };
                    let strength =
                        smooth((q - 0.45) / 0.33) * (1. - smooth((edge - border) / fade));
                    // All controls touching the thalweg must resolve its fitted
                    // bed. A single high valley shoulder could otherwise block
                    // an entire narrow stream after bilinear interpolation.
                    let raster = 1. - smooth((d - NATIVE_CONTROL_DIAGONAL) / 8.);
                    crest = (stage > 0.).then_some((bank, strength, profile, raster));
                }
            }
            let taper = 1. - smooth(d / outer);
            let mut weight = outer * outer / (d * d).max(width * width * 1e-8) * taper * taper;
            if r.spillway && d < width {
                // At a short fall both endpoint caps reach across the whole chute.
                // Give the sloping bed precedence across its wet interior.
                weight *= 1. + 48. * (1. - smooth(d / width));
            }
            weighted_ground += weight * profile;
            total_weight += weight;
            if watershed && r.wet && stage > 0. {
                // Use the locally capped water level and a channel-scaled floodplain.
                // Compare the final combined bed against this stage after blending.
                let bank_width = (width * 4.5).max(28. * p.horizontal_scale / 1800.);
                let distance = d / bank_width;
                if distance < 1. && nearest_bank.is_none_or(|(best, _)| distance < best) {
                    nearest_bank = Some((distance, stage.min(land_water_ceiling)));
                }
            }
            if r.wet && d < width {
                if r.lake && profile < stage {
                    lake_stage = Some(lake_stage.map_or(stage, |old| old.min(stage)));
                }
                if p.recipe != FbmRecipe::Eroded {
                    river_stage = river_stage.max(stage);
                } else if !r.lake && d < wet_axis_distance {
                    // Adjacent wet footprints overlap at every bend. Following the
                    // closest channel axis prevents the round upstream end cap
                    // from projecting a high shelf over the downstream pool.
                    wet_axis_distance = d;
                    river_stage = stage;
                    channel_bed = Some((profile, 1. - smooth((d / width - 0.70) / 0.25)));
                    if STREAMBED {
                        sediment_reach = Some((r, t));
                    }
                }
            }
        }
        ground = weighted_ground / total_weight;
        if let Some((bed, influence)) = channel_bed {
            // Uphill valley shoulders must not refill the inner streambed.
            // At a cold bank that would also place glacier ice in the channel.
            ground -= influence * (ground - bed).max(0.);
        }
        if let Some((_, reference, bank)) = lake_profile {
            // Keep the pre-existing mineral shoulder where nearby valleys have
            // eroded through it, leaving the channel interiors open.
            let missing = (reference - ground).max(0.);
            ground += bank * (1. - protected_core) * missing;
        }
        // A lower parallel valley can cut through the rim of an upper stream.
        // Retain its mineral bank, clear of the real fall notch.
        if chute_stage.is_none() {
            if let Some((bank, strength, profile, raster)) = crest {
                ground -= raster * (ground - profile).max(0.);
                let missing = (bank - ground).max(0.);
                ground += strength * smooth((missing / relief - 0.5) / 1.7) * missing;
            }
        }
        // Restore the rock beside the notch. Blending two rounded valley caps
        // alone excavates both abutments and spills water sideways off the lip.
        abutment *= 1. - protected_core;
        ground += abutment * (sill_height - ground).max(0.);
        if let Some((_, stage, r, t)) = chute_stage.filter(|(cross, ..)| *cross <= feeder_distance) {
            river_stage = stage;
            if STREAMBED {
                sediment_reach = Some((r, t));
            }
        }
        if let Some(stage) = lake_stage {
            // Tributaries can lift the blended shore above the lake level.
            // Flat lake priority applies only to its actual wet interior.
            if stage > ground {
                river_stage = stage;
                if STREAMBED {
                    sediment_reach = None;
                }
            }
        }
        // A perennial channel carries its surveyed head and a continuous
        // mineral bed across short hollows. Lakes retain their natural rim.
        let supported = (channel_bed.is_some() && lake_stage.is_none())
            || river_stage <= (l.h + WATERSHED_MAX_WATER_DEPTH * relief).max(0.);
        if p.recipe == FbmRecipe::Eroded && river_stage > 0. && supported {
            ground = ground.max(river_stage - WATERSHED_MAX_WATER_DEPTH * relief);
        }
        if river_stage > ground && (p.recipe != FbmRecipe::Eroded || supported) {
            water = Some(water.map_or(river_stage, |w: f64| w.max(river_stage)));
            if STREAMBED && river_stage > 0. {
                streambed = sediment_reach.map(|(r, t)| Streambed::at(r, x, z, t, l.h, p));
            }
        }
    }
    if watershed && p.recipe != FbmRecipe::Eroded {
        // A graph reach can cross a low saddle between its two nodes. Keep
        // the local water in the valley instead of suspending the nominal
        // interpolated stage above the surrounding terrain.
        water = water.map(|stage| {
            stage
                .min(land_water_ceiling)
                .min((ground + WATERSHED_MAX_WATER_DEPTH * relief).max(0.))
        });
    }
    let mut tarn_cut = 0.;
    let mut tarn_shore = 0.;
    if TARNS && p.recipe == FbmRecipe::Eroded && relief > 0. && water.is_none() && nearest_bank.is_none() && ground > 12. * relief {
        let pitch = tarn_pitch(p);
        if let Some(tarn) = tarn(seed, p, (x / pitch).floor() as i64, (z / pitch).floor() as i64) {
            let u = (x - tarn.center[0]) / tarn.radii[0];
            let v = (z - tarn.center[1]) / tarn.radii[1];
            let radial = (u * u + v * v).sqrt();
            let r = if radial < 1.26 {
                let bays = noise(x / 25., z / 21., seed ^ 0x51a81);
                radial + 0.24 * bays * smooth((radial - 0.31) / 0.30)
            } else {
                radial
            };
            if r < 1. {
                let basin = tarn.stage - tarn.depth * (1. - r * r)
                    + 2.7 * relief * smooth((r - 0.60) / 0.37);
                tarn_cut = (ground - basin).clamp(0., 7.5 * relief) * smooth((1. - r) / 0.29);
                ground -= tarn_cut;
                tarn_shore = smooth((1. - r) / 0.19)
                    * (1. - smooth(((ground - tarn.stage).abs() / relief - 0.25) / 1.7));
                if r < 0.86 && tarn.stage > ground && tarn.stage <= land_water_ceiling
                    && tarn.stage <= ground + WATERSHED_MAX_WATER_DEPTH * relief
                {
                    water = Some(tarn.stage);
                }
            }
        }
    }
    let mut incision = 0.;
    if secondary && p.recipe == FbmRecipe::Eroded && relief > 0. && water.is_none() {
        // Primary channels already have continuous riverbed profiles. Blend
        // a tributary into the floodplain while preserving the wet stage.
        let floodplain = nearest_bank.map_or(1., |(distance, _)| smooth((distance - 0.30) / 0.65));
        let sand_retention = 1. - 0.94 * smooth((l.dune_potential - 0.22) / 0.50);
        let exposure = smooth((ground / relief - 3.) / 14.) * sand_retention;
        if floodplain * exposure > 0. {
            let cut = eroded_relief::incision(seed, p, x, z, |a, b| {
                fields_with_relief(seed, p, a, b, false)
            });
            incision = (floodplain * exposure * cut)
                .min((eroded_relief::INCISION_HEIGHT_BOUND * relief - tarn_cut).max(0.));
            ground -= incision;
        }
    }
    let climate = l.climate.unwrap_or_else(|| regional_climate(seed, p, x, z));
    let moisture = climate.moisture;
    let effective_temperature = climate.warmth - 0.00019 * ground.max(0.);
    let riparian = nearest_bank.is_some_and(|(_, stage)| {
        stage > 0. && (stage - 2. * relief..=stage + 7. * relief).contains(&ground)
    });
    let biome = if ground < -4. {
        SeededBiome::Ocean
    } else if ground >= 0. && effective_temperature >= 0.29 && riparian {
        SeededBiome::Wetland
    } else if ground < 10. {
        SeededBiome::Coast
    } else if effective_temperature < 0.29 {
        SeededBiome::Tundra
    } else if l.mountain > 0.62 && ground > 350. * p.amplitude / 1000. {
        SeededBiome::Mountains
    } else if moisture < 0.39 && effective_temperature > 0.48 {
        SeededBiome::Desert
    } else if p.recipe.has_watershed_drainage() && moisture >= 0.56 {
        SeededBiome::Woodland
    } else if p.recipe.has_watershed_drainage() && moisture < 0.44 {
        SeededBiome::Steppe
    } else {
        SeededBiome::Plains
    };
    let floodplain = nearest_bank.map_or(0., |(distance, stage)| {
        (1. - smooth(distance))
            * (1. - smooth(((ground - stage).abs() - 1.5 * relief) / (11. * relief).max(0.01)))
    }).max(0.62 * tarn_shore);
    TerrainState {
        fields: SeededFields {
            continentalness: l.continental,
            temperature: effective_temperature,
            moisture,
            mountain: l.mountain,
            biome,
            ground_height_m: ground,
            water_height_m: water.filter(|w| *w > ground),
            dune_potential: l.dune_potential,
            summer_warmth_offset: climate.summer,
        },
        outcrop: l.outcrop.max(abutment),
        rubble: l.rubble,
        snow_chute: l.snow_chute,
        glacial_trough: l.glacial_trough,
        cut: incision / relief.max(0.001),
        floodplain,
        parent_grade: l.parent_grade,
        streambed,
    }
}
/// Shared canopy probability for native tree candidates and distant cover.
pub(crate) fn landscape_tree_likelihood(seed: u64, f: SeededFields, x: f64, z: f64) -> f64 {
    if f.water_height_m.is_some()
        || matches!(
            f.biome,
            SeededBiome::Ocean | SeededBiome::Coast | SeededBiome::Desert
        )
    {
        return 0.;
    }
    let groves = noise(x / 260., z / 260., seed ^ 0x5134);
    let edges = noise(x / 74., z / 74., seed ^ 0x5135);
    let shelter = groves + 0.46 * edges + 0.7 * (f.moisture - 0.5);
    let treeline = smooth((f.temperature - 0.26) / 0.14);
    let moisture = smooth((f.moisture - 0.34) / 0.24);
    let riparian = if f.biome == SeededBiome::Wetland {
        0.22
    } else {
        0.
    };
    treeline * (riparian + (1. - riparian) * moisture * smooth((shelter + 0.15) / 0.50))
}

pub(super) fn column(seed: u64, p: FbmParams, x: f64, z: f64) -> TerrainColumn {
    column_from_fields(seed, p, x, z, fields(seed, p, x, z))
}

pub(super) fn eroded_column(
    seed: u64,
    p: FbmParams,
    x: f64,
    z: f64,
    sample_cover: bool,
) -> (TerrainColumn, f64, SeededFields) {
    let state = evaluate::<true, true>(seed, p, x, z, true);
    let mut f = state.fields;
    let bed_top = (f.ground_height_m / voxel_size()).floor() as i64;
    let water_top = f.water_height_m.map_or(bed_top, |w| (w / voxel_size()).floor() as i64);
    let dry = water_top <= bed_top;
    let nx = x * 1800. / p.horizontal_scale;
    let nz = z * 1800. / p.horizontal_scale;
    // Connected patches model differences in soil retention and exposure.
    // The larger controls come from drainage, bedrock and lapse temperature.
    let soil_fine = noise(nx / 39., nz / 39., seed ^ 0x5174);
    let soil = 0.68 * noise(nx / 164., nz / 164., seed ^ 0x5173) + 0.32 * soil_fine;
    let [dx, dz] = state.parent_grade;
    let parent_grade = dx.hypot(dz);
    let grade = parent_grade * (1. - 0.85 * state.floodplain);
    let bare_grade = smooth((grade - 0.51) / 0.68);
    // Pole-facing gullies hold snow and exposed slopes shed it.
    let snow_shelter = -dz / (0.42 + parent_grade);
    let rock = state.outcrop + 0.62 * smooth((state.cut - 3.5) / 12.) + 0.65 * bare_grade;
    let cold_retention = 0.10 * (1. - smooth((f.temperature - 0.29) / 0.23));
    // The existing downhill tributaries leave coarse material in their
    // beds and collect moisture on their benches. Reuse the hydraulic cut:
    // cover, mineral exposure and the visible depression stay together.
    let wash = smooth((state.cut - 0.35) / 2.45)
        * (1. - smooth((grade - 0.48) / 0.55))
        * (1. - smooth((f.dune_potential - 0.17) / 0.33));
    let scoured = wash * smooth((state.cut - 1.75) / 1.75);
    let seep = wash * (1. - 0.65 * scoured);
    let local_moisture =
        f.moisture + 0.12 * soil + 0.28 * state.floodplain + 0.16 * seep + cold_retention;
    let highland = smooth((f.mountain - 0.43) / 0.41)
        * smooth((f.ground_height_m / (p.amplitude / 1000.).max(0.001) - 200.) / 570.);
    let summer = f.temperature + f.summer_warmth_offset;
    let cool = smooth((0.46 - summer) / 0.16);
    let snow_supply = smooth((f.moisture - 0.29) / 0.42);
    let gully = (0.65 * state.snow_chute + 0.35 * smooth((state.cut - 1.) / 12.)).clamp(0., 1.);
    let drift = (0.54 + 0.64 * gully + 0.40 * snow_shelter - 0.50 * bare_grade).clamp(0., 1.);
    let rock_exposure = rock + 0.76 * state.rubble + highland * (0.55 - 0.36 * soil);
    let summit = highland * smooth((0.49 - summer) / 0.17);
    let soil_limit = 0.45 + 0.33 * smooth((local_moisture - 0.27) / 0.43);
    let [snow_depth, ice_depth] = if dry && f.ground_height_m > 3. && summer < 0.48 {
        let snowline = 0.239 + 0.118 * snow_supply + 0.073 * drift
            - 0.091 * bare_grade - 0.038 * state.outcrop + 0.055 * soil;
        let snow = 1.42 * smooth((snowline - summer) / 0.145) * snow_supply * drift;
        let ice = if summer < 0.396 && highland > 0.2 && snow_supply > 0.2 {
            let [u, v] = [if seed & 2 == 0 { 0.6 } else { -0.6 }, 0.8];
            let trough = noise((v * nx + u * nz) / 830., (-u * nx + v * nz) / 1330., seed ^ 0x51f1);
            let valley = smooth((0.42 - trough.abs()) / 0.40) * (0.24 + 0.76 * drift);
            let accumulation = smooth((0.33 + 0.066 * snow_supply - summer) / 0.18);
            let retained = summit * smooth((highland - 0.2) / 0.37)
                * smooth((snow_supply - 0.2) / 0.62) * accumulation * (1. - 0.92 * bare_grade);
            let sheltered = smooth((0.68 * valley + 0.65 * state.glacial_trough + 0.10 * gully - 0.13) / 0.50);
            // Meltwater keeps a narrow corridor clear of valley ice. A thick
            // ice control on the immediate bank can otherwise bridge the river.
            let ice_margin = smooth((0.92 - state.floodplain) / 0.39);
            ICE_MAX_M * retained * sheltered * ice_margin
        } else {
            0.
        };
        [snow, ice]
    } else {
        [0.; 2]
    };
    let ice = ice_depth > snow_depth && ice_depth > 0.;
    let depth_m = ice_depth.max(snow_depth);
    let cover_depth = (depth_m / voxel_size()).floor().clamp(0., f64::from(crate::native_lattice::MAX_COVER_DEPTH)) as u16;
    let ground_top = bed_top + i64::from(cover_depth);
    let visible_top = water_top.max(ground_top);
    let frost_desert = cool * (1. - smooth((local_moisture - 0.25) / 0.13));
    let frost_poorest = frost_desert > 0.48;
    f.biome = if f.ground_height_m < -4. {
        SeededBiome::Ocean
    } else if f.ground_height_m < 10. && f.temperature >= 0.29 {
        SeededBiome::Coast
    } else if ice && cover_depth > 0 {
        SeededBiome::Glacier
    } else if highland > 0.34 && (summit > 0.51 || (rock_exposure > soil_limit && grade > 0.60)) {
        SeededBiome::RockyAlpine
    } else if summer < 0.405 && (highland > 0.22
        || f.mountain > 0.62 && f.ground_height_m > 350. * p.amplitude / 1000.) {
        SeededBiome::AlpineTundra
    } else if frost_poorest {
        SeededBiome::PolarDesert
    } else if summer < 0.342 {
        SeededBiome::ArcticTundra
    } else if f.biome == SeededBiome::Wetland && state.floodplain > 0.19 {
        SeededBiome::Wetland
    } else if summer < 0.425 && local_moisture > 0.39 {
        SeededBiome::BorealFringe
    } else if f.biome == SeededBiome::Tundra {
        SeededBiome::Steppe
    } else {
        f.biome
    };
    let dry_heat = smooth((f.temperature - 0.34) / 0.25);
    let sand_line = 0.240 + 0.135 * dry_heat;
    let apron = state.rubble * (0.80 + 0.40 * soil);
    let heath_outcrop = cool > 0.56
        && state.floodplain < 0.09
        && soil < -0.24
        && soil_fine < -0.32;
    let sediment = if dry { None } else {
        state.streambed.map(|bed| bed.substrate(
            soil_fine, state.outcrop + 0.5 * state.rubble,
            matches!(f.biome, SeededBiome::Coast | SeededBiome::Desert),
        ))
    };
    let substrate = if let Some((surface, _)) = sediment {
        surface
    } else if !dry {
        match f.biome {
            SeededBiome::Ocean | SeededBiome::Coast | SeededBiome::Desert => Material::Sand,
            _ => Material::Soil,
        }
    } else if f.dune_potential > 0.26 {
        Material::Sand
    } else if scoured > 0.53 && (soil_fine < 0.18 || f.moisture < 0.40) {
        // Gravel and exposed seams along confined dry drainage lines.
        if soil_fine + 0.46 * state.outcrop < -0.17 || f.moisture >= 0.52 {
            Material::Soil
        } else {
            Material::Stone
        }
    } else if heath_outcrop || rock_exposure + summit * 0.59 + 0.42 * frost_desert > soil_limit
    {
        Material::Stone
    } else if f.ground_height_m < 6. + 7. * soil && f.biome == SeededBiome::Coast
        || f.temperature > 0.39 && local_moisture < sand_line - 0.11 * state.floodplain
            && rock < 0.30 && apron < 0.15
    {
        Material::Sand
    } else if apron > 0.15
        || local_moisture < 0.293 + 0.105 * dry_heat + 0.068 * highland
        || frost_desert > 0.36
        || rock > 0.47 + 0.17 * soil
    {
        Material::Soil
    } else {
        Material::Grass
    };
    let surface = if cover_depth == 0 { substrate } else if ice { Material::Ice } else { Material::Snow };
    let cover = if sample_cover && surface == Material::Grass && dry {
        let broad = noise(nx / 415., nz / 440., seed ^ 0x5134);
        let edge = noise(nx / 95., nz / 110., seed ^ 0x5135);
        let growing_season = smooth((summer - (0.351 + 0.078 * highland)) / 0.106);
        let refuge = smooth((local_moisture - 0.34) / 0.26);
        let stand = smooth((0.72 * broad + 0.36 * edge + 0.58 * refuge - 0.03) / 0.66);
        let benches = 1. - highland * smooth((grade + state.snow_chute - 0.28) / 0.58);
        let shelter = (1. - smooth((rock - 0.25) / 0.49)) * benches;
        let riparian = (0.65 * state.floodplain + 0.27 * seep)
            * smooth((local_moisture - 0.37) / 0.26);
        (shelter * growing_season * (1.49 * stand * refuge + riparian)).min(0.99)
    } else {
        0.
    };
    // The canopy can establish over retained soil while new meadow blades
    // need exposed light. Open connected patches of real forest floor in
    // mature stands, leaving wetter edges to the ground cover.
    let litter_floor = cover >= 0.65
        && soil_fine + 0.38 * soil + 0.70 * seep + 0.42 * state.floodplain < 0.13;
    let surface = if litter_floor { Material::Soil } else { surface };
    let ground_subsurface = sediment.map(|(_, below)| below).unwrap_or_else(|| match substrate {
        Material::Sand | Material::Stone => substrate,
        _ if rock > 0.51 => Material::Stone,
        _ => Material::Soil,
    });
    (
        TerrainColumn {
            ground_top,
            visible_top,
            ground_surface: surface,
            ground_subsurface,
            cover_depth,
        },
        cover,
        SeededFields {
            moisture: local_moisture,
            temperature: f.temperature - 0.00019
                * ((ground_top as f64 * voxel_size()).max(0.) - f.ground_height_m.max(0.)),
            ground_height_m: ground_top as f64 * voxel_size(),
            ..f
        },
    )
}

pub(super) fn column_from_fields(
    seed: u64,
    p: FbmParams,
    x: f64,
    z: f64,
    f: SeededFields,
) -> TerrainColumn {
    let ground_top = (f.ground_height_m / voxel_size()).floor() as i64;
    let visible_top = f
        .water_height_m
        .map_or(ground_top, |w| (w / voxel_size()).floor() as i64)
        .max(ground_top);
    let mut surface = match f.biome {
        SeededBiome::Ocean | SeededBiome::Coast => Material::Sand,
        SeededBiome::Woodland | SeededBiome::Wetland => Material::Grass,
        SeededBiome::Steppe => {
            let x = x * 1800. / p.horizontal_scale;
            let z = z * 1800. / p.horizontal_scale;
            // Even dry steppe has grass. Reserve connected bare patches for
            // the driest ground where broad and local cover both thin out.
            let cover = 0.7 * noise(x / 125., z / 125., seed ^ 0x5123)
                + 0.3 * noise(x / 41., z / 41., seed ^ 0x5125);
            if f.moisture + 0.18 * cover < 0.20 {
                Material::Soil
            } else {
                Material::Grass
            }
        }
        SeededBiome::Tundra => {
            if f.temperature < 0.18 {
                Material::Snow
            } else if f.moisture < 0.42 {
                Material::Soil
            } else {
                Material::Grass
            }
        }
        SeededBiome::Mountains => {
            if f.temperature < 0.36 {
                Material::Snow
            } else if p.recipe.has_watershed_drainage() && f.moisture >= 0.46 {
                let x = x * 1800. / p.horizontal_scale;
                let z = z * 1800. / p.horizontal_scale;
                let patch = noise(x / 190., z / 190., seed ^ 0x5124);
                if f.temperature + 0.12 * patch > 0.41 && patch > -0.08 {
                    Material::Grass
                } else {
                    Material::Stone
                }
            } else {
                Material::Stone
            }
        }
        SeededBiome::Desert | SeededBiome::Plains => {
            // Shift only the moisture transition belt with connected meter-scale
            // turf/sand tongues. No hash dithering or per-face color variation.
            let shift = if (f.moisture - 0.39).abs() < 0.075 {
                let nx = x * 1800. / p.horizontal_scale;
                let nz = z * 1800. / p.horizontal_scale;
                0.075
                    * (0.75 * noise(nx / 180. + 3.1, nz / 180. - 7.3, seed ^ 0x51a1)
                        + 0.25 * noise(nx / 45. - 8.9, nz / 45. + 4.7, seed ^ 0x51a2))
            } else {
                0.
            };
            if f.temperature > 0.48 && f.moisture < 0.39 + shift {
                Material::Sand
            } else {
                Material::Grass
            }
        }
        SeededBiome::ArcticTundra | SeededBiome::AlpineTundra | SeededBiome::BorealFringe => Material::Grass,
        SeededBiome::PolarDesert | SeededBiome::RockyAlpine => Material::Stone,
        SeededBiome::Glacier => Material::Ice,
    };
    if p.recipe.has_landscape_relief() && visible_top == ground_top {
        let sx = x * 1800. / p.horizontal_scale;
        let sz = z * 1800. / p.horizontal_scale;
        if matches!(
            f.biome,
            SeededBiome::Desert | SeededBiome::Mountains | SeededBiome::Tundra
        ) {
            let seam = noise(
                sx / 115. + f.ground_height_m * 0.017,
                sz / 142.,
                seed ^ 0x5133,
            );
            if f.biome == SeededBiome::Desert {
                let strata = fbm(seed, sx, sz, 1050., 3, 0.45, 0x5121);
                if strata + 0.14 * seam > 0.22 {
                    surface = Material::Stone;
                }
            } else {
                // Snow collects unevenly, and the lower slopes can carry
                // connected turf even within the mountain province.
                let warmth = f.temperature - 0.15 * seam;
                let grass_line = 0.34 - 0.36 * (f.moisture - 0.47).clamp(-0.22, 0.26);
                surface = if warmth < 0.256 {
                    Material::Snow
                } else if warmth > grass_line && (f.moisture > 0.31 || seam < -0.35) {
                    Material::Grass
                } else {
                    Material::Stone
                };
            }
        }
    }
    if visible_top > ground_top {
        surface = if matches!(
            f.biome,
            SeededBiome::Ocean | SeededBiome::Coast | SeededBiome::Desert
        ) {
            Material::Sand
        } else {
            Material::Soil
        };
    }
    TerrainColumn {
        ground_top,
        visible_top,
        ground_surface: surface,
        ground_subsurface: if surface == Material::Sand {
            Material::Sand
        } else {
            Material::Soil
        },
        cover_depth: 0,
    }
}

/// Analytical pre-quantization envelope; ordinary f64 endpoints are not an
/// outward-rounded certificate. No sampled extrema are used.
/// Gradient noise has Euclidean Lipschitz constant <=16: corner gradients have
/// norm one, quintic fade derivative <=1.875, corner differences <=2sqrt(2),
/// and output scaling is 1.6; clamping cannot increase that bound.
pub(super) fn height_bounds(seed: u64, p: FbmParams, min: [f64; 2], max: [f64; 2]) -> [f64; 2] {
    let a = p.amplitude / 1000.;
    let global = global_height_range(p);
    if p.recipe.has_watershed_drainage() {
        // The affine path supplies the local conservative bounds for this recipe.
        return global;
    }
    let x = (min[0] + max[0]) * 0.5;
    let z = (min[1] + max[1]) * 0.5;
    let radius = ((max[0] - min[0]) * 0.5).hypot((max[1] - min[1]) * 0.5);
    let scale = 1800. / p.horizontal_scale;
    let band = |w: f64, count: u32, gain: f64, salt: u64| {
        let (mut weight, mut norm, mut sum, mut uncertainty, mut f) = (1., 0., 0., 0., 1. / w);
        for i in 0..count {
            let n = noise(
                x * scale * f + 13.7,
                z * scale * f - 8.3,
                seed ^ salt.wrapping_add(i as u64 * 0x9e3779b9),
            );
            let e = 16. * radius * scale * f;
            sum += weight * n;
            uncertainty += weight * e;
            norm += weight;
            weight *= gain;
            f *= 2.;
        }
        [
            ((sum - uncertainty) / norm).max(-1.),
            ((sum + uncertainty) / norm).min(1.),
        ]
    };
    let c = band(48000., 3, 0.45, 0x5101);
    let province = band(22000., 3, 0.45, 0x5102);
    let m = province.map(|v| smooth((v + 0.08) / 0.48));
    let r = band(3600., 4, 0.48, 0x5105);
    let abslo = if r[0] <= 0. && r[1] >= 0. {
        0.
    } else {
        r[0].abs().min(r[1].abs())
    };
    let ridge = [1. - r[0].abs().max(r[1].abs()), 1. - abslo];
    let hills = band(1800., 3, 0.45, 0x5106);
    let fine = band(90., p.octaves, 0.65 * p.roughness, 0x5107);
    let base = [0, 1].map(|i| {
        a * (400. * c[i]
            + 65.
            + 1150. * m[i] * m[i] * ridge[i] * ridge[i]
            + 45. * hills[i]
            + 3. * fine[i])
    });
    let mut result = [base[0], base[1].max(0.)];
    let spacing = 2400. * p.horizontal_scale / 1800.;
    if max[0] - min[0] > spacing * 4. || max[1] - min[1] > spacing * 4. {
        return global;
    }
    for cx in [min[0], max[0]] {
        for cz in [min[1], max[1]] {
            let region = region(seed, p, cx, cz);
            for &r in &region.reaches {
                let (distance, stage) = project(r, x, z);
                let dlo = (distance - radius).max(0.);
                if dlo >= r.outer_radius() || r.a.stage.max(r.b.stage) < 0. {
                    continue;
                }
                let length = (r.a.x - r.b.x).hypot(r.a.z - r.b.z);
                let e = if length > 0. {
                    (r.a.stage - r.b.stage).abs() * radius / (length * (r.grade_span[1]-r.grade_span[0]))
                } else {
                    0.
                };
                let slo = (stage - e).max(r.a.stage.min(r.b.stage)).max(0.);
                let shi = (stage + e).min(r.a.stage.max(r.b.stage)).max(0.);
                // Every conditioned height is a convex combination of the
                // original source and compact valley profiles. This diagnostic
                // hull intentionally drops weights; certified callers use AA.
                let depth = r.depth * a;
                let profile_lo = if dlo < r.width.max(r.width_b) {
                    slo - depth
                } else {
                    slo + 0.7 * a
                };
                result[0] = result[0].min(profile_lo.min(base[0]));
                result[1] = result[1].max(base[1].max(shi + 0.7 * a));
            }
        }
    }
    [result[0].max(global[0]), result[1].min(global[1])]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::terrain::{FbmRecipe, FbmTerrain};
    fn params() -> FbmParams {
        FbmParams {
            recipe: FbmRecipe::SeededWorld,
            ..Default::default()
        }
    }

    #[test]
    fn watershed_keeps_dry_riverbanks_green_and_steppe_grassy() {
        let p = FbmParams {
            recipe: FbmRecipe::Watershed,
            ..params()
        };
        let mut dry_grassy_bank = 0;
        let mut steppe_grass = 0;
        let mut steppe_soil = 0;
        let mut desert_sand = 0;
        for z in -60..=60 {
            for x in -60..=60 {
                let (x, z) = (64. * f64::from(x) + 5., 64. * f64::from(z) + 7.);
                let f = fields(19, p, x, z);
                let c = column(19, p, x, z);
                match (f.biome, c.top_material()) {
                    (SeededBiome::Wetland, Material::Grass) if f.moisture < 0.40 => {
                        dry_grassy_bank += 1;
                    }
                    (SeededBiome::Steppe, Material::Grass) => steppe_grass += 1,
                    (SeededBiome::Steppe, Material::Soil) => steppe_soil += 1,
                    (SeededBiome::Desert, Material::Sand) => desert_sand += 1,
                    _ => {}
                }
            }
        }
        assert!(dry_grassy_bank > 20, "dry grassy banks {dry_grassy_bank}");
        assert!(steppe_grass > steppe_soil && steppe_soil > 0);
        assert!(desert_sand > 100);
    }

    #[test]
    fn perennial_water_stays_connected_and_downhill_on_the_native_grid() {
        // A junction that formerly cut across an unsurveyed hollow, a
        // kilometre-long pair of overlapping tributaries, a cliff shoulder,
        // a narrow alpine fall and an acute join between river controls.
        let cases = [
            (999, [1, -1]),
            (3283929188611935326, [243, 44]),
            (2738360525039238544, [-201, -11]),
            (14234162032320004454, [-285, -113]),
            (2409907979865176861, [146, 240]),
            (7067040522017927396, [263, -184]),
        ];
        let p = FbmParams { recipe: FbmRecipe::Eroded, ..params() };
        for (seed, owner) in cases {
            let terrain = FbmTerrain::new(seed, p).unwrap().with_native_detail();
            let world = crate::World::from_fbm_terrain(terrain.clone());
            let area = region(seed, p, owner[0] as f64 * 2400., owner[1] as f64 * 2400.);
            let path: Vec<_> = area.reaches.iter().filter(|r| r.wet && !r.lake && r.owner == owner).collect();
            assert_eq!(path.len(), 16);
            let mut low = i64::MAX;
            for (segment, r) in path.into_iter().enumerate() {
                assert_eq!(usize::from(r.segment), segment);
                let (dx, dz) = (r.b.x - r.a.x, r.b.z - r.a.z);
                let steps = dx.hypot(dz).ceil() as usize;
                for i in 0..=steps {
                    let f = i as f64 / steps as f64;
                    let c = crate::Cell::from_meters([r.a.x + f * dx, 0., r.a.z + f * dz]);
                    let column = terrain.column_cells(c.x, c.z);
                    let head = column.visible_top;
                    assert!(head > column.ground_top, "dry at {seed}/{owner:?}/{segment} {c:?}");
                    assert_eq!(world.column(c.x, c.z).material_without_fluid(head - 1), Material::Water);
                    low = low.min(head);
                    assert!(head - low <= 1, "rebound at {seed}/{owner:?}/{segment} {c:?}: {low}→{head}");
                }
            }
        }
    }

    #[test]
    fn native_stream_banks_clear_the_old_plunge_shortcut_and_share_a_confluence_head() {
        let p = FbmParams { recipe: FbmRecipe::Eroded, ..params() };
        let terrain = FbmTerrain::new(7721446100110999235, p).unwrap().with_native_detail();
        // The former plunge shortcut draped a 7.5 m wide wet sheet across
        // this hillside almost 100 m below the lip.
        for dx in -4..=4 {
            let c = crate::Cell::from_meters([-403320.36 + f64::from(dx), 0., -370676.75]);
            let col = terrain.column_cells(c.x, c.z);
            assert_eq!(col.ground_top, col.visible_top);
        }
        let terrain = FbmTerrain::new(10159819160191259919, p).unwrap().with_native_detail();
        // The wet footprints of two incoming channels meet 70 m upstream
        // of their common node. The previous cross-bank rise was 9.44 m.
        let mut head = None;
        for xz in [[-500031.47, 45719.41], [-500033.59, 45717.28], [-500035.72, 45715.16]] {
            let c = crate::Cell::from_meters([xz[0], 0., xz[1]]);
            let col = terrain.column_cells(c.x, c.z);
            assert!(col.visible_top > col.ground_top);
            assert_eq!(*head.get_or_insert(col.visible_top), col.visible_top);
        }
    }

    #[test]
    fn eroded_cascades_have_shared_endpoints_and_wet_native_columns() {
        let p = FbmParams { recipe: FbmRecipe::Eroded, ..params() };
        let mut found = 0;
        for seed in [19, 83, 40961] {
            let terrain = FbmTerrain::new(seed, p).unwrap().with_native_detail();
            let region = region(seed, p, 0., 0.);
            let mut best: Option<(f64, Reach)> = None;
            for pair in region.reaches.windows(2) {
                let [a, b] = [pair[0], pair[1]];
                if a.owner != b.owner || a.lake || b.lake { continue; }
                assert_eq!(a.b, b.a);
                assert_eq!(a.width_b, b.width);
                assert!(a.b.stage <= a.a.stage);
                if !a.wet { continue; }
                let length = (a.b.x-a.a.x).hypot(a.b.z-a.a.z);
                if !a.spillway || a.a.stage-a.b.stage<3. { continue; }
                let dx = (a.b.x-a.a.x)/length;
                let dz = (a.b.z-a.a.z)/length;
                let sample = |x: f64, z: f64| {
                    let cell = crate::Cell::from_meters([x,0.,z]);
                    terrain.column_cells(cell.x,cell.z)
                };
                let up = sample(a.a.x-dx*12.,a.a.z-dz*12.);
                let down = sample(a.b.x+dx*12.,a.b.z+dz*12.);
                if up.visible_top>up.ground_top && down.visible_top>down.ground_top {
                    let drop = (up.visible_top-down.visible_top) as f64 * crate::voxel_size();
                    if drop>2. && best.is_none_or(|(d, _)| drop > d) { best=Some((drop,a)); }
                }
            }
            if let Some((drop, r)) = best {
                let midpoint = crate::Cell::from_meters([(r.a.x+r.b.x)*0.5,0.,(r.a.z+r.b.z)*0.5]);
                let col = terrain.column_cells(midpoint.x,midpoint.z);
                let stage = col.visible_top as f64 * crate::voxel_size();
                let flow = terrain.surface_flow([midpoint.x,midpoint.z], stage).velocity_mps;
                assert!(flow[0]*(r.b.x-r.a.x)+flow[1]*(r.b.z-r.a.z)>0.,
                    "water should run down the generated fall, seed {seed}: {flow:?}");
                assert!(flow[0].hypot(flow[1]) <= 5.000001);
                assert_eq!(terrain.surface_flow([midpoint.x,midpoint.z], stage+2.).velocity_mps, [0.;2]);
                eprintln!("seed {seed} native cascade drops {drop} m from {:?} to {:?}",r.a,r.b);
                found += 1;
            }
        }
        assert!(found>=2, "expected wet, descending native columns on several seeds");
    }

    #[test]
    fn waterfall_shoulders_enclose_the_wet_face_on_the_native_lattice() {
        let p = FbmParams {
            recipe: FbmRecipe::Eroded,
            ..params()
        };
        for (seed, owner, segment) in [(19, [2, 1], 5), (40961, [3, 3], 4)] {
            let terrain = FbmTerrain::new(seed, p).unwrap().with_native_detail();
            let area = region(seed, p, 0., 0.);
            let reach = area
                .reaches
                .iter()
                .find(|r| r.owner == owner && r.segment == segment && r.spillway)
                .unwrap();
            let dx = reach.b.x - reach.a.x;
            let dz = reach.b.z - reach.a.z;
            let length = dx.hypot(dz);
            let half_width = 0.5 * (reach.width + reach.width_b);
            let across = |widths: f64| {
                let distance = widths * half_width;
                let x = 0.5 * (reach.a.x + reach.b.x) - distance * dz / length;
                let z = 0.5 * (reach.a.z + reach.b.z) + distance * dx / length;
                let cell = crate::Cell::from_meters([x, 0., z]);
                terrain.column_cells(cell.x, cell.z)
            };
            let center = across(0.);
            assert!(center.visible_top > center.ground_top);
            for side in [-1., 1.] {
                let chute = across(side * 0.25);
                assert!(chute.visible_top > chute.ground_top);
                assert!((chute.visible_top - center.visible_top).abs() <= 24);
                let bank = across(side * 1.40);
                assert_eq!(
                    bank.visible_top, bank.ground_top,
                    "flooded shoulder on seed {seed}"
                );
                assert!(bank.ground_top > center.visible_top + 8);
            }
        }
    }

    #[test]
    fn scoured_riverbeds_and_gravel_bars_have_native_mineral_surfaces() {
        let p = FbmParams {
            recipe: FbmRecipe::Eroded,
            ..params()
        };
        let terrain = FbmTerrain::new(4772618314329946228, p)
            .unwrap()
            .with_native_detail();
        let mut grains = [0; 2];
        for z in 6042036..6042052 {
            for x in -7831712..-7831696 {
                let c = terrain.column_cells(x, z);
                assert!(c.visible_top > c.ground_top);
                match c.material(c.ground_top - 1) {
                    Material::Sand => grains[0] += 1,
                    Material::Stone => grains[1] += 1,
                    _ => {}
                }
            }
        }
        assert!(grains.iter().all(|&count| count > 30), "{grains:?}");

        let mut falls = [0; 2];
        let mut quiet = [0; 2];
        for seed in [19, 83, 40961] {
            let terrain = FbmTerrain::new(seed, p).unwrap().with_native_detail();
            let area = region(seed, p, 0., 0.);
            for r in area
                .reaches
                .iter()
                .filter(|r| r.wet && !r.lake && r.b.stage > 2.)
            {
                let dx = r.b.x - r.a.x;
                let dz = r.b.z - r.a.z;
                let grade = (r.a.stage - r.b.stage) / dx.hypot(dz);
                let bucket = if r.spillway {
                    &mut falls
                } else if grade < 0.005 && r.b.stage < 200. {
                    &mut quiet
                } else {
                    continue;
                };
                let cell =
                    crate::Cell::from_meters([(r.a.x + r.b.x) * 0.5, 0., (r.a.z + r.b.z) * 0.5]);
                let c = terrain.column_cells(cell.x, cell.z);
                assert!(c.visible_top > c.ground_top);
                assert_ne!(c.ground_surface, Material::Grass);
                bucket[0] += usize::from(c.ground_surface == Material::Stone);
                bucket[1] += 1;
            }
        }
        assert!(falls[1] >= 10 && falls[0] * 2 > falls[1], "{falls:?}");
        assert!(quiet[1] >= 10 && quiet[0] * 3 < quiet[1], "{quiet:?}");
    }

    #[test]
    fn sink_lakes_keep_their_remote_shore_patches_above_the_lowest_pass() {
        let p = FbmParams {
            recipe: FbmRecipe::Eroded,
            ..params()
        };
        // A naturally low saddle and a higher shore cut by another valley.
        for (seed, owner) in [
            (5435408901444628126, [92, 238]),
            (12969186668132537562, [-264, -207]),
        ] {
            let terrain = FbmTerrain::new(seed, p).unwrap().with_native_detail();
            let lake_node = node(seed, p, owner[0], owner[1]);
            let area = region(seed, p, lake_node.x, lake_node.z);
            let lake = *area
                .reaches
                .iter()
                .find(|r| r.owner == owner && r.lake && r.wet)
                .unwrap();
            let top = |x, z| {
                let cell = crate::Cell::from_meters([x, 0., z]);
                terrain.column_cells(cell.x, cell.z)
            };
            let center = top(lake.a.x, lake.a.z);
            assert!(center.visible_top > center.ground_top);
            let pad = lake.width + 24.;
            let lo = [
                (lake.a.x.min(lake.b.x) - pad).floor(),
                (lake.a.z.min(lake.b.z) - pad).floor(),
            ];
            let nx = (((lake.a.x - lake.b.x).abs() + 2. * pad) / 4.).ceil() as usize + 1;
            let nz = (((lake.a.z - lake.b.z).abs() + 2. * pad) / 4.).ceil() as usize + 1;
            let mut low_dry = vec![false; nx * nz];
            let mut queue = VecDeque::new();
            for z in 0..nz {
                for x in 0..nx {
                    let point = [lo[0] + 4. * x as f64, lo[1] + 4. * z as f64];
                    let c = top(point[0], point[1]);
                    if c.ground_top > center.visible_top - 8 {
                        continue;
                    }
                    if c.visible_top == c.ground_top {
                        low_dry[z * nx + x] = true;
                    } else if project(lake, point[0], point[1]).0 <= lake.width {
                        queue.push_back((x, z));
                    }
                }
            }
            while let Some((x, z)) = queue.pop_front() {
                let point = [lo[0] + 4. * x as f64, lo[1] + 4. * z as f64];
                assert!(
                    project(lake, point[0], point[1]).0 < lake.width + 12.,
                    "seed {seed} lake water has a low, dry escape toward {point:?}"
                );
                for (dx, dz) in [(-1, 0), (1, 0), (0, -1), (0, 1)] {
                    let (Some(a), Some(b)) = (x.checked_add_signed(dx), z.checked_add_signed(dz))
                    else {
                        continue;
                    };
                    if a < nx && b < nz && std::mem::take(&mut low_dry[b * nx + a]) {
                        queue.push_back((a, b));
                    }
                }
            }
        }
    }

    #[test]
    fn higher_parallel_streams_have_solid_outer_banks() {
        let p = FbmParams {
            recipe: FbmRecipe::Eroded,
            ..params()
        };
        for (seed, point) in [
            (13540707267981115361, [390141.7225, 108700.1714]),
            (11490240247627939578, [364652.992, -450004.4357]),
        ] {
            let terrain = FbmTerrain::new(seed, p).unwrap().with_native_detail();
            let [x, z] = point;
            let area = region(seed, p, x, z);
            let stream = area
                .candidates(x, z)
                .filter(|r| r.wet && !r.lake)
                .min_by(|a, b| project(*a, x, z).0.total_cmp(&project(*b, x, z).0))
                .unwrap();
            let t = projection_t(stream, x, z);
            let axis = [
                stream.a.x + t * (stream.b.x - stream.a.x),
                stream.a.z + t * (stream.b.z - stream.a.z),
            ];
            let col = |[x, z]: [f64; 2]| {
                let c = crate::Cell::from_meters([x, 0., z]);
                terrain.column_cells(c.x, c.z)
            };
            assert!(fields_with_relief(seed, p, x, z, false)
                .water_height_m
                .is_none());
            let bank = col(point);
            assert_eq!(bank.visible_top, bank.ground_top);
            let channel = col(axis);
            assert!(channel.visible_top > channel.ground_top);
            assert!(
                ((channel.visible_top as f64) * crate::voxel_size() - stream.stage_at(t)).abs()
                    < 0.2
            );
        }
    }

    #[test]
    fn eroded_native_rivers_descend_without_dry_centers_or_sideways_shelves() {
        let p = FbmParams {
            recipe: FbmRecipe::Eroded,
            ..params()
        };
        let mut samples = 0;
        let mut sections = 0;
        let mut outlets = 0;
        for seed in [3, 7, 19, 43, 347, 40961, 317, 999] {
            let terrain = FbmTerrain::new(seed, p).unwrap().with_native_detail();
            let area = region(seed, p, 0., 0.);
            let column = |x: f64, z: f64| {
                let cell = crate::Cell::from_meters([x, 0., z]);
                terrain.column_cells(cell.x, cell.z)
            };
            for r in &area.reaches {
                if !r.wet || r.lake || r.owner.iter().any(|&i| !(0..4).contains(&i)) {
                    continue;
                }
                assert!(r.b.stage <= r.a.stage);
                let dx = r.b.x - r.a.x;
                let dz = r.b.z - r.a.z;
                let length = dx.hypot(dz);
                let steps = (length / 4.).ceil() as usize;
                let mut previous = None;
                for i in 0..=steps {
                    let t = i as f64 / steps as f64;
                    let x = r.a.x + t * dx;
                    let z = r.a.z + t * dz;
                    let c = column(x, z);
                    assert!(
                        c.visible_top > c.ground_top,
                        "dry center seed={seed} reach={r:?} at {t}"
                    );
                    if let Some(upstream) = previous {
                        assert!(
                            c.visible_top <= upstream + 1,
                            "uphill native water seed={seed} reach={r:?} at {t}"
                        );
                    }
                    previous = Some(c.visible_top);
                    samples += 1;
                    // Compare both sides of the same low-gradient cross-section,
                    // clear of the oblique edge of a fall or a receiving pool.
                    let width = r.width + t * (r.width_b - r.width);
                    if i % 4 != 0
                        || length * t.min(1. - t) < 2. * width + 16.
                        || (r.a.stage - r.b.stage) / length > 0.1
                    {
                        continue;
                    }
                    let side = 0.40 * width / length;
                    let left = column(x - side * dz, z + side * dx);
                    let right = column(x + side * dz, z - side * dx);
                    if left.visible_top > left.ground_top && right.visible_top > right.ground_top {
                        let cross = (left.visible_top - right.visible_top).abs() as f64
                            * crate::voxel_size()
                            / (0.8 * width);
                        assert!(
                            cross < 0.2,
                            "sloping cross-section seed={seed} reach={r:?} at {t}: {cross}"
                        );
                        sections += 1;
                    }
                }
                if r.segment == 15 && r.b.potential <= 0. {
                    assert_eq!(column(r.b.x, r.b.z).visible_top, 0);
                    outlets += 1;
                }
            }
        }
        assert!(samples > 30000 && sections > 1000 && outlets > 0);
    }

    #[test]
    fn eroded_neighboring_regions_share_their_routes_and_junction_stages() {
        let p = FbmParams {
            recipe: FbmRecipe::Eroded,
            ..params()
        };
        let mut common = 0;
        for seed in [19, 347, 40961] {
            let west = region(seed, p, -1., 0.);
            let east = region(seed, p, 1., 0.);
            let routes: HashMap<_, _> = east
                .reaches
                .iter()
                .map(|r| ((r.owner, r.segment), r))
                .collect();
            for r in &west.reaches {
                if let Some(other) = routes.get(&(r.owner, r.segment)) {
                    assert_eq!(r, *other, "region seam seed={seed} owner={:?}", r.owner);
                    common += 1;
                }
            }
        }
        assert!(common > 200);
    }

    #[test]
    fn eroded_river_bends_have_shallower_inside_banks_across_seeds() {
        let p = FbmParams {
            recipe: FbmRecipe::Eroded,
            ..params()
        };
        let mut expected = 0;
        let mut samples = 0;
        for seed in [19, 83, 347, 40961] {
            let region = region(seed, p, 0., 0.);
            let start = samples;
            for &r in &region.reaches {
                let bend = 0.5 * (r.bend[0] + r.bend[1]);
                if !r.wet || r.lake || r.a.stage < 12. || bend.abs() < 0.48 {
                    continue;
                }
                let dx = r.b.x - r.a.x;
                let dz = r.b.z - r.a.z;
                let length = dx.hypot(dz);
                let width = (r.width + r.width_b) * 0.5;
                if length < 4. * width {
                    continue;
                }
                let side = 0.70 * width * bend.signum() / length;
                let bed = |side: f64| {
                    fields_with_relief(
                        seed,
                        p,
                        (r.a.x + r.b.x) * 0.5 - dz * side,
                        (r.a.z + r.b.z) * 0.5 + dx * side,
                        false,
                    )
                    .ground_height_m
                };
                let inner = bed(side);
                let outer = bed(-side);
                expected += usize::from(inner > outer);
                samples += 1;
                if samples - start >= 48 {
                    break;
                }
            }
        }
        assert!(
            samples >= 20 && expected * 4 > samples * 3,
            "shallower inside banks at {expected}/{samples} seeded bends"
        );
    }

    #[test]
    fn watershed_reaches_agree_across_halos_and_vary_with_runoff() {
        let p = FbmParams {
            recipe: FbmRecipe::Watershed,
            ..params()
        };
        let mut common = 0;
        let mut min_width = f64::INFINITY;
        let mut max_width: f64 = 0.;
        for seed in [19, 83, 40961] {
            for z in [-9601., -1., 1., 9601.] {
                let west = region(seed, p, -1., z);
                let east = region(seed, p, 1., z);
                for r in &west.reaches {
                    if let Some(other) = east
                        .reaches
                        .iter()
                        .find(|b| b.owner == r.owner && b.segment == r.segment)
                    {
                        common += 1;
                        let fingerprint = |r: &Reach| {
                            [
                                r.a.x, r.a.z, r.a.stage, r.b.x, r.b.z, r.b.stage, r.width,
                                r.width_b, r.depth,
                            ]
                            .map(f64::to_bits)
                        };
                        assert_eq!(fingerprint(r), fingerprint(other));
                    }
                    assert!(r.b.stage <= r.a.stage);
                    if !r.lake {
                        min_width = min_width.min(r.width);
                        max_width = max_width.max(r.width);
                    }
                }
            }
        }
        assert!(common > 100);
        assert!(max_width > min_width * 2., "{min_width}..{max_width}");
    }
    #[test]
    fn deterministic_columns_survive_negative_boundaries_and_cache_eviction() {
        let p = params();
        let a = FbmTerrain::new(7, p).unwrap();
        let b = FbmTerrain::new(7, p).unwrap();
        let locations = [
            (-153601, -1),
            (-153600, 0),
            (-1, -1),
            (0, 0),
            (1, 1),
            (153599, -153600),
            (153600, -153601),
        ];
        let expected: Vec<_> = locations
            .iter()
            .map(|&(x, z)| a.column_cells(x, z))
            .collect();
        for i in 0..16 {
            let _ = a.height_m(i as f64 * 19201. - 100000., i as f64 * -19003.);
        }
        for (&(x, z), &column) in locations.iter().zip(&expected).rev() {
            assert_eq!(column, b.column_cells(x, z));
            assert!(column.visible_top >= column.ground_top);
            assert_eq!(column.material(column.visible_top), Material::Air);
            assert_eq!(
                column.material(column.ground_top - 1),
                column.ground_surface
            );
            assert_eq!(column.material(column.ground_top - 13), Material::Stone);
        }
        let other = FbmTerrain::new(8, p).unwrap();
        assert!(locations
            .iter()
            .any(|&(x, z)| a.column_cells(x, z) != other.column_cells(x, z)));
    }
    #[test]
    fn node_stages_are_shared_monotone_and_sink_lakes_are_level() {
        let p = params();
        let mut wet = 0;
        let mut lakes = 0;
        for x in -5..=5 {
            for z in -5..=5 {
                let region = region(7, p, x as f64 * 2400., z as f64 * 2400.);
                for &r in &region.reaches {
                    assert!(r.a.stage >= r.b.stage);
                    if r.a.stage < 0. {
                        continue;
                    }
                    for t in [0., 0.25, 0.5, 0.75, 1.] {
                        let x = r.a.x + (r.b.x - r.a.x) * t;
                        let z = r.a.z + (r.b.z - r.a.z) * t;
                        let f = fields(7, p, x, z);
                        let stage = r.a.stage + (r.b.stage - r.a.stage) * t;
                        assert!(
                            f.ground_height_m < stage,
                            "channel lost at {x},{z}; stage={stage}, fields={f:?}, reach={r:?}"
                        );
                        let water = f.water_height_m.unwrap_or_else(||panic!("continuous wet channel lost at {x},{z}: stage={stage}, fields={f:?}, reach={r:?}"));
                        if water < stage - 1e-9 {
                            assert!(
                                super::region(7, p, x, z)
                                    .candidates(x, z)
                                    .any(|lake| lake.lake && lake.a.stage == water),
                                "river stage fell without a shared sink lake at {x},{z}: {f:?}"
                            );
                        }
                        wet += 1;
                    }
                    if r.lake {
                        lakes += 1;
                        // Sink center and a short radius use the exact same stage.
                        let f = fields(7, p, r.a.x + 1., r.a.z);
                        assert_eq!(f.water_height_m, Some(r.a.stage));
                    }
                }
            }
        }
        assert!(wet > 0 && lakes > 0);
    }
    #[test]
    fn positive_river_reaches_sea_level_without_a_dry_coastal_gap() {
        let p = params();
        // Held-out regression: the destination's raw potential is -71.77m.
        // Previously skipping negative interpolated stages cut this river off
        // before the endpoint, even though it drains into the ocean.
        let region = region(7, p, -18000., -20400.);
        let mut path: Vec<_> = region
            .reaches
            .iter()
            .filter(|r| r.owner == [-8, -9])
            .copied()
            .collect();
        path.sort_by_key(|r| r.segment);
        assert_eq!(path.len(), 16);
        assert!(path[0].a.stage > 0. && path[15].b.potential < 0.);
        assert_eq!(path[15].b.stage, 0.);
        let mut previous = f64::INFINITY;
        for r in path {
            for t in [0., 0.25, 0.5, 0.75, 0.95, 0.99, 1.] {
                let x = r.a.x + t * (r.b.x - r.a.x);
                let z = r.a.z + t * (r.b.z - r.a.z);
                let stage = r.a.stage + t * (r.b.stage - r.a.stage);
                assert!(stage <= previous + 1e-9);
                previous = stage;
                let f = fields(7, p, x, z);
                assert!(
                    f.ground_height_m < stage,
                    "dry coast at segment={} t={t}: {f:?}",
                    r.segment
                );
                assert!(f.water_height_m.unwrap() >= stage - 1e-9);
                let c = column(7, p, x, z);
                assert!(
                    c.visible_top > c.ground_top,
                    "native dry coast at t={t}: {c:?}"
                );
            }
        }
    }
    #[test]
    fn variable_width_reaches_share_node_widths_and_stay_in_search_halo() {
        let p = params();
        let mut narrowest = f64::INFINITY;
        let mut widest: f64 = 0.;
        let mut changes = 0;
        let mut nodes = std::collections::HashMap::new();
        for seed in [7, 19, 83] {
            for (x, z) in [(-9600., -9600.), (0., 0.), (9600., 9600.)] {
                let region = region(seed, p, x, z);
                for r in region.reaches.iter().filter(|r| !r.lake) {
                    for width in [r.width, r.width_b] {
                        assert!((8. ..=24.).contains(&width));
                        narrowest = narrowest.min(width);
                        widest = widest.max(width);
                    }
                    if (r.width - r.width_b).abs() > 0.1 {
                        changes += 1;
                    }
                    assert!(r.outer_radius() + 0.16 * 2400. < 0.5 * 2400.);
                    for (endpoint, width, is_node) in [
                        (r.a, r.width, r.segment == 0),
                        (r.b, r.width_b, r.segment == 15),
                    ] {
                        if !is_node {
                            continue;
                        }
                        let key = (seed, endpoint.x.to_bits(), endpoint.z.to_bits());
                        if let Some(previous) = nodes.insert(key, width) {
                            assert_eq!(previous, width);
                        }
                    }
                    // Native projected centerline remains wet despite varying
                    // profiles and overlaps; widths never repaint solid water.
                    for t in [0., 0.25, 0.5, 0.75, 1.] {
                        let x = r.a.x + t * (r.b.x - r.a.x);
                        let z = r.a.z + t * (r.b.z - r.a.z);
                        let q = column(seed, p, x, z);
                        assert!(
                            q.visible_top > q.ground_top,
                            "dry seed={seed} owner={:?} segment={} t={t}",
                            r.owner,
                            r.segment
                        );
                    }
                }
            }
        }
        assert!(
            changes > 100,
            "variable width failed to vary along edges: {changes}"
        );
        assert!(
            widest > narrowest * 1.3,
            "width range too uniform {narrowest}..{widest}"
        );
    }
    #[test]
    fn meandering_edges_preserve_global_endpoints_stages_and_descriptor_identity() {
        let p = params();
        let owner = [-8, -9];
        let extract = |r: &Region| {
            let mut path: Vec<_> = r
                .reaches
                .iter()
                .filter(|v| v.owner == owner)
                .copied()
                .collect();
            path.sort_by_key(|v| v.segment);
            path
        };
        let original = region(7, p, -18000., -20400.);
        let path = extract(&original);
        assert_eq!(path.len(), 16);
        assert_eq!([path[0].a.x, path[0].a.z], [-19200., -21600.]);
        assert_eq!([path[15].b.x, path[15].b.z], [-16800., -19200.]);
        let a = path[0].a;
        let b = path[15].b;
        let dx = b.x - a.x;
        let dz = b.z - a.z;
        let length = dx.hypot(dz);
        let mut widest: f64 = 0.;
        for (i, r) in path.iter().enumerate() {
            assert_eq!(r.segment as usize, i);
            assert!(r.a.stage >= r.b.stage);
            if i > 0 {
                let previous = path[i - 1].b;
                assert_eq!(
                    [previous.x, previous.z, previous.stage],
                    [r.a.x, r.a.z, r.a.stage]
                );
            }
            let distance = ((r.a.x - a.x) * dz - (r.a.z - a.z) * dx).abs() / length;
            assert!(distance <= 0.16 * 2400. + 1e-8);
            widest = widest.max(distance);
        }
        assert!(widest > 60., "river remained straight: {widest}");
        let min = [
            path.iter()
                .map(|r| r.a.x.min(r.b.x))
                .fold(f64::INFINITY, f64::min)
                - 50.,
            path.iter()
                .map(|r| r.a.z.min(r.b.z))
                .fold(f64::INFINITY, f64::min)
                - 50.,
        ];
        let max = [
            path.iter()
                .map(|r| r.a.x.max(r.b.x))
                .fold(f64::NEG_INFINITY, f64::max)
                + 50.,
            path.iter()
                .map(|r| r.a.z.max(r.b.z))
                .fold(f64::NEG_INFINITY, f64::max)
                + 50.,
        ];
        let descriptors: Vec<_> = reaches_intersecting(7, p, min, max)
            .into_iter()
            .filter(|r| r.owner == owner)
            .collect();
        assert_eq!(
            descriptors.len(),
            16,
            "segment descriptors were collapsed by owner"
        );
        for i in 0..16 {
            assert_eq!(descriptors.iter().filter(|r| r.segment == i).count(), 1);
        }
        for i in 0..12 {
            let _ = region(7, p, i as f64 * 19200., -30000.);
        }
        let repeated = extract(&region(7, p, -18000., -20400.));
        for (a, b) in path.iter().zip(repeated) {
            assert_eq!(
                [
                    a.a.x.to_bits(),
                    a.a.z.to_bits(),
                    a.a.stage.to_bits(),
                    a.b.x.to_bits(),
                    a.b.z.to_bits(),
                    a.b.stage.to_bits()
                ],
                [
                    b.a.x.to_bits(),
                    b.a.z.to_bits(),
                    b.a.stage.to_bits(),
                    b.b.x.to_bits(),
                    b.b.z.to_bits(),
                    b.b.stage.to_bits()
                ]
            );
        }
    }
    #[test]
    fn sea_level_reach_caps_do_not_raise_seabed_rings_or_islands() {
        let p = params();
        let mut checked = 0;
        // Known negative-potential destination of an above-sea river.
        for ix in -10..=10 {
            for iz in -10..=10 {
                let x = -16800. + ix as f64 * 32.;
                let z = -19200. + iz as f64 * 32.;
                let base = land(7, p, x, z).h;
                if base >= -1. {
                    continue;
                }
                let local = region(7, p, x, z);
                let active: Vec<_> = local
                    .candidates(x, z)
                    .filter(|&r| project(r, x, z).0 < r.outer_radius())
                    .collect();
                if active.is_empty() || active.iter().any(|&r| project(r, x, z).1 != 0.) {
                    continue;
                }
                let f = fields(7, p, x, z);
                assert!(
                    f.ground_height_m <= base + 1e-10,
                    "sea bank raised from {base} to {f:?}"
                );
                assert_eq!(f.water_height_m, Some(0.));
                assert_eq!(column(7, p, x, z).visible_top, 0);
                checked += 1;
            }
        }
        assert!(
            checked > 10,
            "fixture missed sea-level influence caps: {checked}"
        );
    }
    #[test]
    fn seed19_river_valley_has_broad_shoulders_instead_of_a_narrow_wall() {
        let p = params();
        let anchor = [-896., 256.];
        let reaches =
            reaches_intersecting(19, p, anchor.map(|v| v - 600.), anchor.map(|v| v + 600.));
        let r = reaches
            .iter()
            .filter(|r| !r.lake)
            .min_by(|a, b| {
                project(**a, anchor[0], anchor[1])
                    .0
                    .total_cmp(&project(**b, anchor[0], anchor[1]).0)
            })
            .copied()
            .unwrap();
        let dx = r.b.x - r.a.x;
        let dz = r.b.z - r.a.z;
        let length = dx.hypot(dz);
        let t = (((anchor[0] - r.a.x) * dx + (anchor[1] - r.a.z) * dz) / (length * length))
            .clamp(0., 1.);
        let center = [r.a.x + t * dx, r.a.z + t * dz];
        let mut broad = 0.;
        let mut steepest: f64 = 0.;
        for sign in [-1., 1.] {
            for distance in [0., 14., 28., 42., 56., 112., 200., 252.] {
                let x = center[0] - dz / length * distance * sign;
                let z = center[1] + dx / length * distance * sign;
                let ground = fields(19, p, x, z).ground_height_m;
                let base = land(19, p, x, z).h;
                if distance == 56. {
                    broad = f64::max(broad, (ground - base).abs());
                }
                if (14. ..=112.).contains(&distance) {
                    let next = fields(19, p, x - dz / length * sign, z + dx / length * sign)
                        .ground_height_m;
                    steepest = steepest.max((next - ground).abs());
                }
            }
        }
        assert!(broad > 0.5, "valley lost its broad shoulder: {broad}");
        assert!(steepest < 2., "narrow bank wall remains: {steepest}m/m");
    }
    #[test]
    fn wet_beds_are_sediment_and_ecotone_paint_is_native_coherent() {
        let p = params();
        let mut wet = 0;
        let mut changes = 0;
        for ix in -12..=12 {
            for iz in -12..=12 {
                let x = ix as f64 * 2400.;
                let z = iz as f64 * 2400.;
                let a = column(19, p, x, z);
                if a.visible_top > a.ground_top {
                    wet += 1;
                    assert!(matches!(a.ground_surface, Material::Sand | Material::Soil));
                }
                let x = x + 317.25;
                let z = z - 189.75;
                let a = column(19, p, x, z);
                let b = column(19, p, x + voxel_size(), z);
                changes += usize::from(a.ground_surface != b.ground_surface);
            }
        }
        assert!(wet > 100, "wet coverage {wet}");
        assert!(changes < 12, "native paint became speckled: {changes}");
    }
    #[test]
    fn climate_survey_contains_biomes_and_water_is_local_on_land() {
        let p = params();
        let mut biomes = [0; 6];
        let (mut land_count, mut wet_land) = (0, 0);
        for x in -24..=24 {
            for z in -24..=24 {
                let f = fields(7, p, x as f64 * 4871. + 117., z as f64 * 4933. - 239.);
                biomes[f.biome as usize] += 1;
                if f.ground_height_m > 10. {
                    land_count += 1;
                    wet_land += usize::from(f.water_height_m.is_some());
                }
            }
        }
        assert!(biomes.iter().all(|&n| n > 0), "biomes {biomes:?}");
        assert!(
            wet_land * 5 < land_count,
            "wet land {wet_land}/{land_count}"
        );
    }
    #[test]
    fn analytical_ranges_contain_survey_heights_including_channels() {
        let p = params();
        for seed in [7, 113] {
            for i in -12..=12 {
                let x = i as f64 * 2400.;
                let z = (i % 5) as f64 * 2400.;
                for radius in [0.03125, 3., 41., 300.] {
                    let bounds =
                        height_bounds(seed, p, [x - radius, z - radius], [x + radius, z + radius]);
                    for dx in [-radius, 0., radius] {
                        for dz in [-radius, 0., radius] {
                            let f = fields(seed, p, x + dx, z + dz);
                            assert!(
                                f.ground_height_m >= bounds[0] - 1e-8
                                    && f.ground_height_m <= bounds[1] + 1e-8,
                                "{bounds:?} vs {f:?}"
                            );
                            if let Some(w) = f.water_height_m {
                                assert!(w <= bounds[1] + 1e-8);
                            }
                        }
                    }
                }
            }
        }
    }
    #[test]
    fn slope_sampling_preserves_ridge_values() {
        for seed in [19, 83, 70231, u64::MAX] {
            for i in -40..40 {
                for j in -32..32 {
                    let x = f64::from(i) * 137.862;
                    let z = f64::from(j) * 289.119;
                    for (wavelength, octaves, gain, salt) in
                        [(3600., 4, 0.48, 0x5105), (1800., 3, 0.45, 0x5106)]
                    {
                        let scalar = fbm(seed, x, z, wavelength, octaves, gain, salt);
                        let [differentiated, _, _] =
                            fbm_sample::<true>(seed, x, z, wavelength, octaves, gain, salt);
                        assert_eq!(scalar.to_bits(), differentiated.to_bits());
                    }
                }
            }
        }
    }

    #[test]
    fn landscapes_bounds_and_cover_are_consistent_across_seeds_and_recipes() {
        use crate::affine_bounds::{bound_native_height, BoundBudget, ColumnBox};

        let cases = [
            FbmRecipe::Landscapes,
            FbmRecipe::Landforms,
            FbmRecipe::Eroded,
        ]
        .into_iter()
        .flat_map(|recipe| [19, 83, 70231].map(|seed| (recipe, seed)));
        for (recipe, seed) in cases {
            let p = FbmParams { recipe, ..params() };
            let baseline = FbmParams {
                recipe: FbmRecipe::SeededWorld,
                ..p
            };
            let terrain = FbmTerrain::new(seed, p).unwrap();
            for x in [-9600., -27., 0., 1011.5, 7028., 9612.] {
                for z in [-9601., -1., 805., 9601.] {
                    let cell = crate::Cell::from_meters([x, 0., z]);
                    if z == -9601. {
                        let a = fields(seed, p, x, -9600. - 0.00001);
                        let b = fields(seed, p, x, -9600. + 0.00001);
                        assert!(
                            (a.ground_height_m - b.ground_height_m).abs() < 0.0002,
                            "discontinuous ground at a drainage cache boundary: {a:?} {b:?}"
                        );
                    }
                    let first = fields(seed, p, x, z);
                    // A cache queried by several recipes must not reuse an
                    // incompatible graph just because seed and location match.
                    let sampled_regions = region(seed, p, x, z);
                    let other_regions = region(seed, baseline, x, z);
                    assert!(!Rc::ptr_eq(&sampled_regions, &other_regions));
                    assert_eq!(first, fields(seed, p, x, z));

                    let box_ = ColumnBox {
                        min: [cell.x, cell.z],
                        size_cells: [32, 32],
                    };
                    let bound =
                        bound_native_height(&terrain, box_, BoundBudget::default()).unwrap();
                    for dx in [0, 16, 31] {
                        for dz in [0, 16, 31] {
                            let x = cell.x + dx;
                            let z = cell.z + dz;
                            let (column, cover) = terrain.column_with_tree_cover(x, z);
                            assert_eq!(column, terrain.column_cells(x, z));
                            assert!((0. ..=1.).contains(&cover));
                            if column.visible_top > column.ground_top
                                || column.ground_surface != Material::Grass
                            {
                                assert_eq!(cover, 0.);
                            }
                            let top = column.visible_top as f64 * voxel_size();
                            let [xm, _, zm] = crate::Cell { x, y: 0, z }.center_m();
                            assert!(
                                (bound.height_range[0]..=bound.height_range[1]).contains(&top),
                                "seed {seed} {xm} {zm} {bound:?} missed {top}; land {} fields {:?}",
                                land(seed, p, xm, zm).h,
                                fields(seed, p, xm, zm)
                            );
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn secondary_drainage_cuts_dry_ground_and_crosses_cache_edges() {
        let p = FbmParams {
            recipe: FbmRecipe::Eroded,
            ..params()
        };
        let mut substantial_cuts = 0;
        for seed in [19, 83, 997, 70231] {
            for i in -6..6 {
                let x = f64::from(i) * 417.;
                for seam in [-5280., 0., 5280.] {
                    let d = 0.00001;
                    let a = fields(seed, p, x, seam - d);
                    let b = fields(seed, p, x, seam + d);
                    assert!(
                        (a.ground_height_m - b.ground_height_m).abs() < 0.004,
                        "seed {seed}, seam {x}, {seam}: {a:?} {b:?}"
                    );
                }
            }
            for z in (-240..2400).step_by(61) {
                for x in (-180..2300).step_by(67) {
                    let (x, z) = (f64::from(x), f64::from(z));
                    let primary = fields_with_relief(seed, p, x, z, false);
                    let final_fields = fields(seed, p, x, z);
                    let cut = primary.ground_height_m - final_fields.ground_height_m;
                    assert!((0. ..=eroded_relief::INCISION_HEIGHT_BOUND).contains(&cut));
                    assert_eq!(primary.water_height_m, final_fields.water_height_m);
                    substantial_cuts += usize::from(cut > 3.);
                }
            }
        }
        assert!(
            substantial_cuts > 30,
            "observed {substantial_cuts} substantial cuts"
        );
    }

    #[test]
    fn tundra_tarns_share_a_level_water_stage_and_stay_bounded() {
        let p = FbmParams { recipe: FbmRecipe::Eroded, ..params() };
        for seed in [7, 83, 271] {
            let mut checked = 0;
            'survey: for iz in -150..150 {
                for ix in (-144..144).step_by(5) {
                    let Some(pond) = tarn(seed, p, ix, iz) else { continue };
                    let [x, z] = pond.center;
                    let center = fields(seed, p, x, z);
                    if center.water_height_m != Some(pond.stage) {
                        continue;
                    }
                    let wet = [-0.23, 0., 0.23].into_iter().flat_map(|u| {
                        [-0.23, 0., 0.23].map(move |v| {
                            fields(seed, p, x + pond.radii[0] * u, z + pond.radii[1] * v)
                        })
                    });
                    for sample in wet {
                        assert_eq!(sample.water_height_m, Some(pond.stage), "seed {seed}, center {x},{z}, sample {sample:?}");
                        assert!((0.1..=WATERSHED_MAX_WATER_DEPTH).contains(&(pond.stage - sample.ground_height_m)));
                    }
                    checked += 1;
                    if checked >= 3 {
                        break 'survey;
                    }
                }
            }
            assert_eq!(checked, 3, "tarns found for seed {seed}");
        }
    }

    #[test]
    fn horizontal_scale_preserves_physical_amplitude() {
        let p = params();
        let scaled = FbmParams {
            horizontal_scale: 3600.,
            ..p
        };
        for (x, z) in [(-9321., 2712.), (17., -5.), (2400., 4800.)] {
            let a = fields(7, p, x, z);
            let b = fields(7, scaled, x * 2., z * 2.);
            assert_eq!(a, b);
        }
    }
}

/// Select a surveyed fall inside an otherwise empty native rock site. The
/// containing drainage region already includes a halo of adjacent courses.
pub(crate) fn spillway_in_rock_site(
    seed: u64,
    p: FbmParams,
    lo: [f64; 2],
    hi: [f64; 2],
) -> Option<Reach> {
    let area = region(seed, p, 0.5 * (lo[0] + hi[0]), 0.5 * (lo[1] + hi[1]));
    area.reaches
        .iter()
        .copied()
        .filter(|r| {
            if !r.spillway || !r.wet || r.b.stage <= 0. {
                return false;
            }
            let drop = r.a.stage - r.b.stage;
            let run = (r.b.x - r.a.x).hypot(r.b.z - r.a.z);
            let inside = |n: Node| (lo[0]..hi[0]).contains(&n.x) && (lo[1]..hi[1]).contains(&n.z);
            drop >= 9. && drop >= 0.85 * run && r.width >= 7. && inside(r.a) && inside(r.b)
        })
        .max_by(|a, b| (a.a.stage - a.b.stage).total_cmp(&(b.a.stage - b.b.stage)))
}

/// Conservative descriptor enumeration for boxes no larger than one graph region.
/// Larger requests must use the source global envelope instead.
pub(crate) fn reaches_intersecting(
    seed: u64,
    p: FbmParams,
    min: [f64; 2],
    max: [f64; 2],
) -> Vec<Reach> {
    reaches_with_coverage(seed, p, min, max)
        .into_iter()
        .map(|(reach, _)| reach)
        .collect()
}

/// The flag states that this exact descriptor is defined in every region
/// covered by the query. A union member can still be a possible contributor.
pub(crate) fn reaches_with_coverage(
    seed: u64,
    p: FbmParams,
    min: [f64; 2],
    max: [f64; 2],
) -> Vec<(Reach, bool)> {
    let spacing = 2400. * p.horizontal_scale / 1800.;
    if max[0] - min[0] > spacing * 4. || max[1] - min[1] > spacing * 4. {
        return Vec::new();
    }
    let mut out: Vec<(Reach, u8)> = Vec::new();
    let mut visited = Vec::with_capacity(4);
    for x in [min[0], max[0]] {
        for z in [min[1], max[1]] {
            let region = region(seed, p, x, z);
            if visited.iter().any(|previous| Rc::ptr_eq(previous, &region)) {
                continue;
            }
            for &r in &region.reaches {
                let radius = r.outer_radius();
                if r.a.x.min(r.b.x) - radius > max[0]
                    || r.a.x.max(r.b.x) + radius < min[0]
                    || r.a.z.min(r.b.z) - radius > max[1]
                    || r.a.z.max(r.b.z) + radius < min[1]
                {
                    continue;
                }
                if let Some((_, count)) = out.iter_mut().find(|(old, _)| *old == r) {
                    *count += 1;
                } else {
                    out.push((r, 1));
                }
            }
            visited.push(region);
        }
    }
    out.into_iter()
        .map(|(reach, count)| (reach, usize::from(count) == visited.len()))
        .collect()
}

#[cfg(test)]
mod climate_tests {
    use super::*;
    #[test]
    fn macro_barriers_dry_the_lee_and_climate_has_no_cell_seams() {
        let mut dry = 0;
        for i in -16..=16 {
            let ix = i * 13;
            let iz = i * 7 + 3;
            let [_, moisture, _] = climate_node(7, ix, iz, false);
            let baseline = (0.50
                + 0.75
                    * fbm(
                        7,
                        ix as f64 * 512.,
                        iz as f64 * 512.,
                        27000.,
                        3,
                        0.5,
                        0x5104,
                    ))
            .clamp(0., 1.);
            assert!(moisture <= baseline + 1e-14);
            dry += usize::from(moisture < baseline - 0.01);
        }
        assert!(dry > 0);
        let p = FbmParams::default();
        for x in [-1024., -512., 0., 512., 1024.] {
            let a = climate(7, p, x - 1e-5, 37.);
            let b = climate(7, p, x + 1e-5, 37.);
            assert!((a[0] - b[0]).abs() < 1e-8 && (a[1] - b[1]).abs() < 1e-8);
        }
    }

    #[test]
    fn eroded_habitats_follow_climate_and_relief_across_seeds() {
        let p = FbmParams { recipe: FbmRecipe::Eroded, ..Default::default() };
        let (_, _, heath) = eroded_column(2468132771, p, -9480., 4221., true);
        assert!(heath.dune_potential < 0.02, "cold dune mantle at {heath:?}");
        let (_, cover, cliff) = eroded_column(1074065143, p, -32558., -5018., true);
        assert!(matches!(cliff.biome, SeededBiome::RockyAlpine | SeededBiome::Glacier));
        assert_eq!(cover, 0.);
        let (grass_or_litter, canopy, _) = eroded_column(1601932663, p, 37121., 39342., true);
        let (without_canopy_query, _, _) = eroded_column(1601932663, p, 37121., 39342., false);
        assert_eq!(grass_or_litter, without_canopy_query);
        assert!(canopy > 0.75);
    }
}
