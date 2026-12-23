//! Small reproducible survey of this field and its conservative bounds.
use frontier_world::volume_fbm::*;
fn main() {
    let seed = 19;
    let mut best = vec![];
    let mut multiple = 0;
    for x in -32..32 {
        for z in -32..32 {
            let mut last = true;
            let mut crosses = vec![];
            for y in -44..=44 {
                let solid = density([x * 512, y * 512, z * 512], seed) > 0;
                if solid != last {
                    crosses.push(y * 32);
                    last = solid;
                }
            }
            if crosses.len() > 1 {
                multiple += 1;
                best.push((crosses.len(), x * 32, z * 32, crosses));
            }
        }
    }
    assert!(multiple > 0);
    let mut last = true;
    let mut layers = vec![];
    for y in -24576..=24576 {
        let solid = density([416 * 16, y, 256 * 16], seed) > 0;
        if solid != last {
            layers.push((y as f64 / 16., solid));
            last = solid;
        }
    }
    assert!(layers.len() >= 3);
    println!("native boundaries at x=416 z=256 (metres, entering solid) {layers:?}");
    best.sort();
    println!(
        "multiple {multiple}/4096 {:?}",
        best.iter().rev().take(5).collect::<Vec<_>>()
    );
    for k in (3..=10).rev() {
        let mut air = 0;
        let mut solid = 0;
        let mut checked = 0;
        for i in 0i32..8192 {
            let o = [
                i.wrapping_mul(98317) % 192000 - 96000,
                i.wrapping_mul(19727) % 32768 - 16384,
                i.wrapping_mul(35023) % 192000 - 96000,
            ]
            .map(|x| (x >> k) << k);
            let [lo, hi] = bounds(o, k, seed);
            air += usize::from(hi <= 0);
            solid += usize::from(lo > 0);
            if i < 16 && k <= 5 {
                for x in 0..1 << k {
                    for y in 0..1 << k {
                        for z in 0..1 << k {
                            let d = density([o[0] + x, o[1] + y, o[2] + z], seed);
                            assert!((lo..=hi).contains(&d));
                            checked += 1;
                        }
                    }
                }
            }
        }
        println!(
            "{} m air={air} solid={solid} uncertain={} checked={checked}",
            (1 << k) as f64 / 16.,
            8192 - air - solid
        );
    }
}
