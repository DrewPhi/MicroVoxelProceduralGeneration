//! Find walkable gallery openings without baking locations into the generator.
use frontier_world::{FbmParams, FbmRecipe, FbmTerrain};
fn main() {
    let seed = std::env::args()
        .nth(1)
        .map(|s| s.parse().unwrap())
        .unwrap_or(19);
    let t = FbmTerrain::new(
        seed,
        FbmParams {
            recipe: FbmRecipe::Eroded,
            ..Default::default()
        },
    )
    .unwrap()
    .with_native_detail()
    .with_physical_waterfalls()
    .with_karst();
    let mut count = 0;
    let mut sites = vec![];
    for i in -32..32 {
        for j in -32..32 {
            let x = i * 2048 + 1024;
            let z = j * 2048 + 1024;
            let Some(r) = t.gallery(x, z) else { continue };
            count += 1;
            for (dx, dz) in [(1, 0), (-1, 0), (0, 1), (0, -1)] {
                let point = |d: i64| (x + d * dx, z + d * dz);
                let bed = |d| {
                    let (a, b) = point(d);
                    t.column_cells(a, b).ground_top
                };
                if bed(-320) < r.end + 96 || bed(352) > r.start - 32 {
                    continue;
                }
                let mut best = 0;
                for d in (-360..360).step_by(16) {
                    let (a, b) = point(d);
                    let Some(span) = t.gallery(a, b) else {
                        continue;
                    };
                    let roof = bed(d) - span.end;
                    let clearance = span.end - span.start;
                    if roof < 48
                        || clearance < best + 1
                        || t.column_cells(a, b).visible_top != bed(d)
                    {
                        continue;
                    }
                    best = clearance;
                }
                if best < 160 {
                    continue;
                }
                let (a, b) = point(560);
                let (c, d) = point(-90);
                let eye = (r.start + 64).max(bed(560) + 48);
                if (0..560).step_by(32).any(|s| {
                    let (x, z) = point(s);
                    bed(s) > eye && !t.gallery(x, z).is_some_and(|v| v.contains(&eye))
                }) {
                    continue;
                }
                let m = |n: i64| n as f64 / 16.;
                sites.push((
                    best,
                    format!(
                        "--eye {},{},{} --target {},{},{} center=({x},{z})",
                        m(a),
                        m(eye),
                        m(b),
                        m(c),
                        m(r.start + 64),
                        m(d)
                    ),
                ));
            }
        }
    }
    sites.sort_unstable();
    println!(
        "{count} central gallery samples across 4096 districts. {} candidate views",
        sites.len()
    );
    for (size, s) in sites.iter().rev().take(12) {
        println!("{size} {s}");
    }
}
