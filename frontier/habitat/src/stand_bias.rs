//! Directional clustering on a supported, level surface. Use the actual
//! establishment and recruitment scores, with weather held fixed. Terrain,
//! owner jitter and the Bernoulli draw would hide bias in the shelter field.
//! The separate terrace survey includes those effects in a real landscape.
use super::{stand_fields, stand_samples, stand_scores, Audit, IVec3, Recipe, UNIT};
use frontier_world::highlands;
use glam::DVec2;

const SEEDS: u32 = 64;
const ORIGINS: i32 = 256;
const CASES: [&str; 4] = ["plain", "bent", "balanced", "scaled"];
const CLIMATES: [&str; 3] = ["dry", "temperate", "humid"];

// Four preferred directions, each flanked by controls about 22 degrees
// either side at exactly the same distance. 13² = 12²+5², 2×13² = 17²+7².
// Steps of 2, 4, 6 m give cardinal lags of 26/52/78 m and √2 times those
// distances on diagonals. Include both ends of every line through the site.
const OFFSETS: [(i32, i32); 12] = [
    (13, 0), (12, 5), (12, -5),
    (0, 13), (5, 12), (-5, 12),
    (13, 13), (17, 7), (7, 17),
    (13, -13), (17, -7), (7, -17),
];

fn densities(r: Recipe, p: IVec3) -> [[i32; 3]; 4] {
    let bent = stand_samples(r, p, 0);
    let area = r.habitat_scalar((p + IVec3::new(711, 1179, 5513)).to_array(), 11);
    let plain = [area, bent[1], bent[2]];
    // The nodal hat of tetrahedral interpolation is the density of three
    // independent U(0,1) coordinates minus one shared U(0,1). Its covariance
    // is (I + 11ᵀ)/12. For the linear map A below, AAᵀ = I + 11ᵀ.
    // Test removing the shared diagonal stretch, with and without a 3/4
    // frequency adjustment to compensate for the reduction in grove width.
    let balance = |v: IVec3| IVec3::new(v.x + v.y, v.y + v.z, v.z + v.x);
    let balanced = stand_samples(r, balance(p), 0);
    let scaled = stand_fields(r, p);
    [plain, bent, balanced, scaled].map(|fields| {
        let [area, grove, _] = fields;
        let shelter = (25 * area + 65 * grove) / 100;
        // Condition on ordinary inland, non-palm owners eligible for trees.
        // Count eligible values of the uniform top byte rather than rolling
        // a different per-owner hash for every direction.
        [(-36, 14), (0, 50), (30, 82)].map(|(rain, moisture)| {
            let weather = [46 * UNIT / 100, moisture * UNIT / 100];
            let [adult, floor, cap, _] =
                stand_scores(p.y, weather, rain * UNIT / 100, fields, shelter);
            ((adult.max(floor).min(cap) >> 15) + 1).clamp(0, 256)
        })
    })
}

#[derive(Default, Clone, Copy)]
struct Tally {
    sum: i64,
    squares: i64,
    differences: [[i64; 12]; 3],
    runs: [[i64; 12]; 3],
}

fn peak_excess(row: [f64; 12]) -> f64 {
    row.chunks_exact(3)
        .map(|v| (v[0] - 0.5 * (v[1] + v[2])).abs())
        .fold(0., f64::max)
}

#[test]
fn packed_stand_directional_clustering() {
    let mut totals = [[Tally::default(); 3]; 4];
    for seed in 1..=SEEDS {
        // Fixed Weyl sequence over the whole u32 domain, independent of the
        // selected gallery and terrace seeds. Native point phases vary too.
        let r = highlands::recipe(seed.wrapping_mul(0x9e37_79b9).into());
        for j in 0..ORIGINS {
            let sample = |salt| r.site_hash([j, 0, 19], salt) as i32;
            let p = IVec3::new(sample(716) >> 8, 768 + (sample(717) & 4095), sample(718) >> 8);
            let a = densities(r, p);
            for (t, value) in totals.iter_mut().flatten().zip(a.into_iter().flatten()) {
                t.sum += i64::from(value);
                t.squares += i64::from(value * value);
            }
            for (lag, step) in [32, 64, 96].into_iter().enumerate() {
                for (k, (x, z)) in OFFSETS.into_iter().enumerate() {
                    let v = IVec3::new(x * step, 0, z * step);
                    let b = densities(r, p + v);
                    let c = densities(r, p - v);
                    for (case, climates) in totals.iter_mut().enumerate() {
                        for (climate, t) in climates.iter_mut().enumerate() {
                            let [a, b, c] = [a, b, c].map(|v| v[case][climate]);
                            t.differences[lag][k] += i64::from((a - b).pow(2) + (a - c).pow(2));
                            t.runs[lag][k] += i64::from(a * b * c);
                        }
                    }
                }
            }
        }
    }

    let n = f64::from(SEEDS) * f64::from(ORIGINS);
    for (case, climates) in CASES.into_iter().zip(totals) {
        for (climate, t) in CLIMATES.into_iter().zip(climates) {
            let mean = t.sum as f64 / n;
            let variance = t.squares as f64 / n - mean * mean;
            assert!(variance > 0., "{case} {climate} lost all variation");
            // Correlation from normalized squared differences, averaged over
            // both flanks. Runs are P(both flanks accepted | centre accepted)
            // for independent site draws. Uniformly clumpy stands can have a
            // strong mean correlation with little directional excess.
            let rho = t.differences.map(|row| row.map(|v| 1. - v as f64 / (4. * n * variance)));
            let runs = t.runs.map(|row| row.map(|v| v as f64 / (t.sum as f64 * 256. * 256.)));
            let grouped = rho.map(|row| row.iter().sum::<f64>() / 12.);
            let skew = rho.map(|row| row[6] - row[9]);
            let excess = rho.map(peak_excess);
            let run_bias = runs.map(peak_excess);
            println!(
                "stand_bias {case} {climate} p={:.3} grouped={grouped:.3?} diag={skew:.3?} \
                 rho_bias={excess:.3?} runs_bias={run_bias:.3?}",
                mean / 256.
            );
            assert!(grouped[0] > grouped[2], "{case} {climate} lost local clustering");
            if case == "scaled" {
                // In the original basis diagonal correlations differed by
                // 0.095..0.177. Keep broad grouping without favoring a row.
                assert!(grouped[0] > 0.30 && grouped[2] > 0.10, "{climate} grove lost");
                assert!(skew.iter().all(|d| d.abs() < 0.04), "{climate} skew {skew:?}");
                assert!(excess.iter().all(|&d| d < 0.025), "{climate} axes {excess:?}");
                assert!(run_bias.iter().all(|&d| d < 0.01), "{climate} runs {run_bias:?}");
            }
        }
    }
}

#[test]
fn packed_stand_coordinates_keep_both_sides_of_the_signed_range() {
    // Reconstruct the full transformed diagonal in i64, then split the
    // result itself instead of one input. Include the transition across
    // zero, opposite signs, and sums which exceed either i32 endpoint.
    let coords = [i32::MIN, -2731, -1, 0, 1, 2730, 2731, i32::MAX];
    let r = highlands::recipe(44);
    let scale = |x: i32| i64::from(x) - i64::from(x >> 2);
    for x in coords {
        for z in coords {
            for y in [-1536, -1, 0, 32512] {
                let sum = scale(x) + scale(z);
                let q = IVec3::new(
                    (scale(x) + scale(y)) as i32,
                    (scale(y) + scale(z)) as i32,
                    (sum & 2047) as i32,
                );
                let p = IVec3::new(x, y, z);
                assert_eq!(stand_fields(r, p), stand_samples(r, q, (sum >> 11) as i32), "{p:?}");
            }
        }
    }
}

// A separate possible source of rows is the root partition itself. Compare
// spatial power at the nominal 8/16/32/64 m pitches with oblique controls.
// 64/9 m also probes the seven-metre rows introduced by the former
// minimum strip width of 112 cells in crowded mature forests.
// Sweep every integer cycle over the 320 m window from 6.4 to 10 m,
// including the 119-cell full crown interval (about 43 cycles).
// The six waves have equal length. Cardinal waves tile the window.
// Pool power before averaging to expose local rows whose phase varies.
// The pooled amplitude separately measures a grid locked to world origin.
#[test]
fn packed_stand_placement_spectrum() {
    const AXES: [(i32, i32); 6] = [(5, 0), (0, 5), (4, 3), (4, -3), (3, 4), (3, -4)];
    const WAVES: [i32; 22] = [
        50, 49, 48, 47, 46, 45, 44, 43, 42, 41, 40, 39, 38, 37, 36, 35, 34, 33, 32, 20, 10, 5,
    ];
    const WINDOW: i32 = 320 * 16;
    const PERIOD: i32 = WINDOW * 5;
    let phase = (0..PERIOD)
        .map(|i| {
            let (s, c) = (std::f64::consts::TAU * f64::from(i) / f64::from(PERIOD)).sin_cos();
            DVec2::new(c, s)
        })
        .collect::<Vec<_>>();
    for (climate, rain, moisture) in [("temperate", 0, 50), ("humid", 30, 82)] {
        let weather = [46 * UNIT / 100, moisture * UNIT / 100];
        let mut power = [[0.; 6]; WAVES.len()];
        let mut overall = [[DVec2::ZERO; 6]; WAVES.len()];
        let mut count = 0.;
        for seed in 1..=SEEDS {
            let r = highlands::recipe(seed.wrapping_mul(0x9e37_79b9).into());
            let origin = |salt| (r.site_hash([0; 3], salt) as i32 >> 16) * 8;
            let elevation = 10 * 256 + (r.site_hash([0; 3], 621) & 2047) as i32;
            let corner = IVec3::new(origin(622), elevation >> 8, origin(623));
            let mut local = [[DVec2::ZERO; 6]; WAVES.len()];
            for x in 0..40 {
                for z in 0..40 {
                    let key = corner + IVec3::new(x, 0, z);
                    let cell = IVec3::new(key.x >> 1, key.y, key.z >> 1);
                    let (root, h, _, _) = Audit::candidate_root(r, key, cell, true, weather);
                    // On a supported inland plane at layers 10..17, these
                    // draws are eligible for ordinary trees only and use
                    // the full competition, spacing and establishment rules.
                    if (h >> 8) & 15 < 4 {
                        continue;
                    }
                    let fields = stand_fields(r, root.with_y(elevation));
                    let shelter = (25 * fields[0] + 65 * fields[1]) / 100;
                    let [adult, floor, cap, _] =
                        stand_scores(elevation, weather, rain * UNIT / 100, fields, shelter);
                    if (h >> 24) as i32 * UNIT > adult.max(floor).min(cap) {
                        continue;
                    }
                    count += 1.;
                    for (j, (dx, dz)) in AXES.into_iter().enumerate() {
                        let pos = (dx * root.x + dz * root.z).rem_euclid(PERIOD);
                        for (wave, row) in WAVES.into_iter().zip(&mut local) {
                            row[j] += phase[((pos * wave) % PERIOD) as usize];
                        }
                    }
                }
            }
            for i in 0..WAVES.len() {
                for j in 0..6 {
                    overall[i][j] += local[i][j];
                    power[i][j] += local[i][j].length_squared();
                }
            }
        }
        assert!(count > 0.);
        for (i, wave) in WAVES.into_iter().enumerate() {
            let axis = (power[i][0] + power[i][1]) / (2. * count);
            let control = power[i][2..].iter().sum::<f64>() / (4. * count);
            let locked = overall[i].map(|v| v.length() / count);
            println!(
                "stand_pitch {climate} {:.2}m N={count} axis={axis:.2} oblique={control:.2} \
                 locked={locked:.3?}",
                320. / f64::from(wave)
            );
            // A lattice at the 8 m pitch yields 1.0 for both axes.
            // Compare power as well as phase. Shifting rows independently
            // between stands can hide *all* of them in the pooled phase.
            assert!(locked[0].max(locked[1]) < 0.04, "{climate} trunks aligned to the grid");
            if wave >= 32 {
                assert!(axis < 1.65 * control, "{climate} rows at 320/{wave} m");
            }
        }
    }
}
