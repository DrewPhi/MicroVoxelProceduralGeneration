use super::*;
use frontier_world::{FbmParams, FbmRecipe, FbmTerrain};
use std::time::Instant;

#[test]
#[ignore = "sequential reference vs optimized river face work"]
fn paired_flow_transport() {
    let terrain = FbmTerrain::new(
        19,
        FbmParams {
            recipe: FbmRecipe::Eroded,
            ..Default::default()
        },
    )
    .unwrap()
    .with_native_detail()
    .with_physical_waterfalls();
    let reach = terrain.waterfall_reaches([1820., 3620.], [1880., 3690.])[0];
    let world = World::from_fbm_terrain(terrain);
    let mut flows = [
        Spillway::new(&world, reach).unwrap(),
        Spillway::new(&world, reach).unwrap(),
    ];
    let mut released = [Vec::new(), Vec::new()];
    let mut elapsed = [Vec::new(), Vec::new()];
    let encoded = |s: &Spillway| {
        let mut out = Vec::new();
        s.encode_state(&mut out);
        out
    };
    for tick in 0..900 {
        let room = match tick / 180 {
            0 => 0,
            1 => 256,
            2 => 32,
            3 => 0,
            _ => 128,
        };
        for j in [tick % 2, 1 - tick % 2] {
            let s = &mut flows[j];
            let drops = &mut released[j];
            drops.clear();
            if tick == 440 {
                let i = s
                    .active
                    .iter()
                    .copied()
                    .find(|&i| s.cells[i].depth < s.cols[i].room)
                    .unwrap();
                assert!(s.attach(s.cell(i, s.cols[i].bottom + s.cells[i].depth as i32)));
            }
            let start = Instant::now();
            if j == 0 {
                s.transport::<false>(1. / 90., room, drops);
            } else {
                s.transport::<true>(1. / 90., room, drops);
            }
            elapsed[j].push(start.elapsed().as_secs_f64() * 1000.);
        }
        let [a, b] = &flows;
        assert_eq!(a.balance(), b.balance());
        assert!(
            a.active == b.active && a.cells == b.cells,
            "film diverged at {tick}"
        );
        let [da, db] = &released;
        assert_eq!(da.len(), db.len());
        for (x, y) in da.iter().zip(db) {
            assert_eq!((x.cell, x.units, x.velocity), (y.cell, y.units, y.velocity));
        }
        if tick % 180 == 179 {
            let left = encoded(a);
            assert!(left == encoded(b), "checkpoint diverged at {tick}");
            let times = elapsed.each_mut().map(|v| {
                v.sort_by(f64::total_cmp);
                let r = [v[89], v[170]];
                v.clear();
                r
            });
            eprintln!(
                "film tick={} active={} room={} reference/optimized p50 p95 ms {:?}",
                tick + 1,
                b.active.len(),
                room,
                times
            );
            if tick == 539 {
                flows[1].decode_state(&mut &left[..]).unwrap();
            }
        }
    }
}
