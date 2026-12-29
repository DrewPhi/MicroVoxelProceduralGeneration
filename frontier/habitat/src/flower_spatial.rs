//! B4. Histogram projection over the same B3 geometry and a second
//! habitat-driven recipe. All lengths in cells (16/m) or sites (4/m).
use super::*;

type Site = fn(u32, i32, i32) -> Option<(usize, u32)>;

// Independent proposal and pose. Exact same scalar interpolation as
// Earth shoots, with experimental weights on 16 m and 4 m variation.
// No count cap tied to the visual plot. This intentionally costs more
// at generation time than B2. Uses a flat, fully eligible support bed.
fn smooth_site(seed: u32, x: i32, z: i32) -> Option<(usize, u32)> {
    let recipe = highlands::recipe(u64::from(seed));
    let site = [x + 147, 0, z - 216];
    let hash = recipe.site_hash(site, 289);
    let p = IVec3::new(x * 4 + 2, 0, z * 4 + 2);
    let moisture = recipe.habitat_scalar((p + IVec3::new(853, 198, 738)).to_array(), 8) >> 8;
    let tuft = recipe.habitat_scalar((p + IVec3::new(109, 41, 57)).to_array(), 6) >> 6;
    let chance = (143 + moisture * 2 + tuft).clamp(8, 240);
    if (hash & 255) as i32 >= chance {
        return None;
    }
    let class = match hash >> 24 {
        0..=110 => 0,
        111..=167 => 1,
        _ => 2,
    };
    Some((class, recipe.site_hash(site, 290)))
}

// A 16-bit word holds 3 independent 5-bit counts. Any class can
// occupy all 16 sites. No shared random state, no expanded stem data.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
struct Summary(u16);

impl Summary {
    fn build(site: Site, seed: u32, mx: i32, mz: i32) -> Self {
        let mut raw = 0;
        for z in mz * 4..mz * 4 + 4 {
            for x in mx * 4..mx * 4 + 4 {
                if let Some((class, _)) = site(seed, x, z) {
                    raw += 1 << (class * 5);
                }
            }
        }
        Self(raw)
    }

    fn get(self, i: usize) -> u16 {
        (self.0 >> (5 * i)) & 31
    }
}

// Eight by four metres, providing the full left-hand reach for
// viewing from +Y toward +X up to the tested 80 degrees.
type Grid = [[Summary; 8]; 4];
fn collect(site: Site, seed: u32, x: i32, z: i32) -> Grid {
    std::array::from_fn(|j| {
        std::array::from_fn(|i| Summary::build(site, seed, x + i as i32 - 4, z + j as i32))
    })
}

fn populations(grid: &Grid) -> [Families; 2] {
    let mut f = [Families([0; 3]); 2];
    for row in grid {
        for (k, summary) in row.iter().enumerate() {
            for i in 0..3 {
                f[k / 4].0[i] += summary.get(i);
            }
        }
    }
    f
}

// For an image footprint one metre wide, shift each height's
// sampling interval back along the ground. Its overlap with the two
// source bins is piecewise linear. Rescale from 1m² to the density
// convention of the existing 16m² response table.
fn project_meter(table: &LayerTable, t: i32, row: &[Summary; 8], x: usize) -> f64 {
    compose(table, |y| {
        if y >= MAX_SHOOT as usize {
            return [0.; 3];
        }
        let d = (y as f64 + 0.5) * f64::from(t) / f64::from(16 * UNIT);
        let a = x + 4 - d.floor() as usize;
        let w = d.fract();
        std::array::from_fn(|i| {
            16. * ((1. - w) * f64::from(row[a].get(i)) + w * f64::from(row[a - 1].get(i)))
        })
    })
}

fn actual(site: Site, seed: u32, mx: i32, mz: i32, t: i32) -> [f64; 16] {
    let plots = [mx - 4, mx].map(|origin| {
        let mut plot = Plot::new();
        stamp_with(
            &mut plot,
            origin * 4,
            mz * 4,
            false,
            false,
            0..SIDE,
            |x, z| site(seed, x, z),
        );
        plot
    });
    let mut tiles = [0; 16];
    project(&plots[0], &plots[1], t, |z, a, b, m, _, _| {
        if flower(m) {
            let width = 16 * UNIT;
            for x in a / width..=(b - 1) / width {
                tiles[(z / 16 * 4 + x) as usize] += b.min((x + 1) * width) - a.max(x * width);
            }
        }
    });
    tiles.map(|v| f64::from(v) / f64::from(256 * UNIT))
}

#[test]
#[ignore = "requires FRONTIER_EARTH=1"]
fn earth_shoot_optics_spatial() {
    assert!(field::earth::enabled());
    for (name, site) in [
        ("ranked", ranked_site as Site),
        ("smooth", smooth_site as Site),
    ] {
        let start = Instant::now();
        for seed in 0..1024 {
            std::hint::black_box(collect(site, seed, 0, 0));
        }
        let cold = start.elapsed().as_secs_f64() * 1e9 / (1024. * 32.);
        let mut coarse = [0.; 4];
        let mut fine = [0.; 4];
        let mut worst = [0.0f64; 4];
        let mut warm = [0.; 4];
        for (j, t) in [0, 591, 1774, 5807].into_iter().enumerate() {
            let table = response(t);
            let g = collect(site, 87, 0, 0);
            let start = Instant::now();
            for i in 0..65536 {
                std::hint::black_box(project_meter(
                    &table,
                    t,
                    std::hint::black_box(&g[i % 4]),
                    (i >> 2) % 4,
                ));
            }
            warm[j] = start.elapsed().as_secs_f64() * 1e9 / 65536.;
            for seed in 0..32 {
                let g = collect(site, seed, 0, 0);
                let [left, right] = populations(&g);
                if name == "ranked" {
                    assert_eq!(left.0, Families::from_key(key(seed, -1, 0)).0);
                    assert_eq!(right.0, Families::from_key(key(seed, 0, 0)).0);
                }
                let mean = estimate(&table, t, left, right);
                let reference = actual(site, seed, 0, 0, t);
                for i in 0..16 {
                    let spatial = project_meter(&table, t, &g[i / 4], i % 4);
                    let delta = (spatial - reference[i]).abs();
                    coarse[j] += (mean - reference[i]).abs() / 512.;
                    fine[j] += delta / 512.;
                    worst[j] = worst[j].max(delta);
                }
            }
        }
        println!(
            "B4 {name} 1m MAE using plot mean {coarse:.5?}, projected {fine:.5?}, peak {worst:.5?}"
        );
        println!("B4 {name} 1m CPU ns construction {cold:.1}, warm directional query {warm:.1?}");
        assert!(fine.iter().zip(coarse).all(|(&a, b)| a < b));
    }
}

// Compare *root probability* discontinuities on and off each 4 m
// boundary, independently of a visual blur. Average the site counts
// along each 4 m-long edge before measuring density changes.
#[test]
#[ignore = "requires FRONTIER_EARTH=1"]
fn earth_shoot_optics_grid_seams() {
    comparison();
    for (name, site) in [
        ("ranked", ranked_site as Site),
        ("smooth", smooth_site as Site),
    ] {
        let mut jump = [0.; 2];
        let mut n = [0; 2];
        for seed in 0..32 {
            for z in (-16..16).step_by(4) {
                let occupied = |x| {
                    (z..z + 4)
                        .map(|j| {
                            let h = Summary::build(site, seed, x, j);
                            h.get(0) + h.get(1) + h.get(2)
                        })
                        .sum::<u16>()
                };
                let mut prev = occupied(-17);
                for x in -16..16 {
                    let count = occupied(x);
                    let at_edge = usize::from(x % 4 == 0);
                    jump[at_edge] += f64::from(count.abs_diff(prev)) / 64.;
                    n[at_edge] += 1;
                    prev = count;
                }
            }
        }
        let [interior, edge] = [0, 1].map(|i| jump[i] / f64::from(n[i]));
        println!(
            "B4 {name} 4m-boundary density jump {edge:.5}, interior {interior:.5}, ratio {:.3}",
            edge / interior
        );
    }
    // Plane origin shifts by one metre. Native and projected values
    // for the overlapping interior must match, including at negative X.
    for t in [0, 591, 1774, 5807] {
        let table = response(t);
        let [a, b] = [-1, 0].map(|x| actual(smooth_site, 44, x, -1, t));
        let [ga, gb] = [-1, 0].map(|x| collect(smooth_site, 44, x, -1));
        for z in 0..4 {
            for x in 0..3 {
                assert_eq!(a[4 * z + x + 1], b[4 * z + x]);
                assert_eq!(
                    project_meter(&table, t, &ga[z], x + 1),
                    project_meter(&table, t, &gb[z], x)
                );
            }
        }
    }
}

// Diagnostic heatmap of 1 m footprint coverage at 60° from vertical.
// Same 32 m ground footprint, 8× magnified, 0..50% bloom mapped to
// black..white. Rows are ranked and smooth. Columns are plot mean,
// spatial prediction and exact interval integration.
fn comparison() {
    let t = 1774;
    let table = response(t);
    let mut pixels = vec![0u8; 768 * 512 * 3];
    for (row, site) in [ranked_site as Site, smooth_site as Site]
        .into_iter()
        .enumerate()
    {
        for z in (0..32).step_by(4) {
            for x in (0..32).step_by(4) {
                let (mx, mz) = (x as i32 - 16, z as i32 - 16);
                let grid = collect(site, 44, mx, mz);
                let [a, b] = populations(&grid);
                let mean = estimate(&table, t, a, b);
                let actual = actual(site, 44, mx, mz, t);
                for (i, reference) in actual.into_iter().enumerate() {
                    let predicted = project_meter(&table, t, &grid[i / 4], i % 4);
                    for (col, value) in [mean, predicted, reference].into_iter().enumerate() {
                        let sx = col * 256 + (x + i % 4) * 8;
                        let sz = row * 256 + (z + i / 4) * 8;
                        for dy in 0..8 {
                            let start = 3 * ((sz + dy) * 768 + sx);
                            pixels[start..start + 24].fill((value * 510.).round() as u8);
                        }
                    }
                }
            }
        }
    }
    write_png("spatial.png", 768, 512, &pixels);
}
