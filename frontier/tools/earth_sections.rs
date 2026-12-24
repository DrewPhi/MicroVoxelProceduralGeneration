//! Scout an Earth camera or export a square of supported signed controls.
//! Usage: rustc -O --edition 2021 tools/earth_sections.rs -o /tmp/sections
//! Input rows are "seed x z", centre in 64 m units. Output is little-endian
//! i16 [region, z, x, y], y = -1..=48. Never used to generate the world.
mod earth_find;
#[allow(dead_code)]
#[path = "../world/src/volume_fbm.rs"]
mod field;
use field::{earth, Recipe, TREND};
use std::io::{self, BufRead, Write};

const LEVELS: usize = 50; // y = -1..=48

fn section(recipe: Recipe, x: i32, z: i32, width: i32) -> Vec<i16> {
    // Two sideways support steps, one fringe neighbour and one foundation
    // neighbour can be outside the sample. Evaluate the full halo first.
    let n = width + 8;
    let start = [x - n / 2, z - n / 2];
    let mut raw = Vec::with_capacity((n * n) as usize);
    for j in 0..n {
        for i in 0..n {
            raw.push(earth::raw_column(recipe, start[0] + i, start[1] + j));
        }
    }
    let index = |i, j| ((j - start[1]) * n + i - start[0]) as usize;
    let mut base = vec![[0i16; 62]; raw.len()];
    for j in start[1] + 1..start[1] + n - 1 {
        for i in start[0] + 1..start[0] + n - 1 {
            let k = index(i, j);
            for y in -11..=49 {
                let h = (y + 24) as usize;
                let adj = raw[k - 1][h] as i32
                    + raw[k + 1][h] as i32
                    + raw[k - n as usize][h] as i32
                    + raw[k + n as usize][h] as i32
                    + raw[k][h + 1] as i32
                    + raw[k][h - 1] as i32;
                base[k][(y + 11) as usize] =
                    field::foundation_stencil(raw[k][h] as i32, adj) as i16;
            }
        }
    }
    let mut buf = Vec::with_capacity(LEVELS * (width * width) as usize);
    for j in start[1] + 4..start[1] + n - 4 {
        for i in start[0] + 4..start[0] + n - 4 {
            for y in -1..=48 {
                let q = [i, y, j];
                let d = recipe.support(q, |[a, b, c]| base[index(a, c)][(b + 11) as usize] as i32);
                if i == x && j == z && y % 11 == 0 {
                    assert_eq!(d, recipe.knot(q) - TREND * y);
                }
                buf.push(d as i16);
            }
        }
    }
    buf
}
fn main() -> io::Result<()> {
    std::env::set_var("FRONTIER_EARTH", "1");
    let invalid = |text| io::Error::new(io::ErrorKind::InvalidInput, text);
    let mut args = std::env::args().skip(1);
    let first = args.next().unwrap_or_default();
    if matches!(first.as_str(), "-h" | "--help") {
        println!("earth_sections WIDTH < centres.txt > sections.bin");
        println!("Read seed x z per line in 64 m units, with WIDTH from 8 to 256.");
        println!("earth_sections --find cave|cavern|ravine|arch SEED");
        return Ok(());
    }
    if first == "--find" {
        let mode = args.next().unwrap_or_default();
        let seed = args
            .next()
            .unwrap_or_default()
            .parse::<u32>()
            .map_err(|_| invalid("Expected a 32-bit seed"))?;
        if args.next().is_some() {
            return Err(invalid("Expected --find MODE SEED"));
        }
        return earth_find::locate(seed, &mode);
    }
    let width = first.parse::<i32>().unwrap_or_default();
    if !(8..=256).contains(&width) || args.next().is_some() {
        return Err(invalid(
            "Expected a width from 8 to 256 or --find MODE SEED",
        ));
    }
    let mut out = io::BufWriter::new(io::stdout().lock());
    for line in io::stdin().lock().lines() {
        let line = line?;
        let mut it = line.split_whitespace();
        let Some(first) = it.next() else { continue };
        let coordinate = |v: &str| {
            v.parse::<i32>()
                .ok()
                .filter(|c| c.unsigned_abs() < 2_000_000)
        };
        let (Ok(seed), Some(x), Some(z), None) = (
            first.parse(),
            it.next().and_then(coordinate),
            it.next().and_then(coordinate),
            it.next(),
        ) else {
            return Err(invalid(
                "Expected a u32 seed and two valid control coordinates",
            ));
        };
        let recipe = Recipe {
            seed,
            highlands: true,
            oblique: true,
            wild: true,
        };
        for d in section(recipe, x, z, width) {
            out.write_all(&d.to_le_bytes())?;
        }
    }
    out.flush()
}
