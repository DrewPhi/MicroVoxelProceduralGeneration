//! Read "seed x_m z_m" triples and measure one 3 km square per row.
//! Independent of rendering, sea colour, camera position and weather.
use frontier_world::{highlands, Cell, Material};
use std::io::{self, BufRead};
fn main() {
    println!("seed,dry_columns,p10_m,p90_m,relief_m");
    for row in io::stdin().lock().lines() {
        let row = row.unwrap();
        let mut cols = row.split_whitespace();
        let seed = cols.next().unwrap().parse::<u32>().unwrap() as u64;
        let mut coord = || (cols.next().unwrap().parse::<f64>().unwrap() * 16.).floor() as i64;
        let (cx, cz) = (coord(), coord());
        let mut heights = vec![];
        for i in -3..=3 {
            for j in -3..=3 {
                let (x, z) = (cx + i * 8000, cz + j * 8000);
                let y = highlands::column(seed, x, z).ground_top;
                // Verify the envelope against the point queries used by gameplay.
                assert_eq!(
                    highlands::material(seed, Cell { x, y: y - 1, z }),
                    Material::Stone
                );
                assert_ne!(highlands::material(seed, Cell { x, y, z }), Material::Stone);
                heights.push(y.max(0) as f64 / 16.);
            }
        }
        heights.sort_by(f64::total_cmp);
        let dry = heights.iter().filter(|&&h| h > 0.).count();
        let (lo, hi) = (heights[4], heights[44]);
        println!("{seed},{dry},{lo},{hi},{}", hi - lo);
    }
}
