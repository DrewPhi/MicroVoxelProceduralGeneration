//! Persistent reaches use the same global parcel budget at all load levels.
use super::*;
use frontier_world::{FbmParams, FbmRecipe, FbmTerrain};
use std::time::Instant;

#[test]
#[ignore = "native spillway scaling with paired camera and checkpoint replay"]
fn sixteen_pinned_sources() {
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
    let world = World::from_fbm_terrain(terrain);
    let start = DVec3::new(1845.53, 158.65, 3651.22);
    let mut anchors = Vec::new();
    let mut keys = HashSet::new();
    for (x, z) in [
        (0., 0.),
        (-1., -1.),
        (1., 0.),
        (0., 1.),
        (-1., 0.),
        (0., -1.),
        (1., 1.),
        (-1., 1.),
        (1., -1.),
    ] {
        let center = start + DVec3::new(x, 0., z) * 9000.;
        let Ok(nearby) = WaterVoxels::survey_anchors(&world, center, 16) else {
            continue;
        };
        for pos in nearby {
            let Some(s) = anchored_sources(&world, &[pos]).pop() else {
                continue;
            };
            if keys.insert(s.key) {
                anchors.push(pos);
            }
            if anchors.len() == 16 {
                break;
            }
        }
        if anchors.len() == 16 {
            break;
        }
    }
    assert_eq!(anchors.len(), 16);
    let surface = Surface::default();
    for count in [1, 2, 5, 16] {
        let make = || WaterVoxels::fixed_reaches(&world, anchors[..count].to_vec()).unwrap();
        let mut near = make();
        let mut far = make();
        let mut times = Vec::new();
        let mut serial = Vec::new();
        let mut peak = 0;
        let mut checkpoint = 0;
        for tick in 0..360 {
            let eye = if (90..270).contains(&tick) {
                start + DVec3::X * 6000.
            } else {
                start
            };
            let start_time = Instant::now();
            near.advance_with_columns(&world, start, STEP as f32, &surface, true);
            times.push(start_time.elapsed().as_secs_f64() * 1000.);
            far.serial_reaches = true;
            let reference = Instant::now();
            far.advance_with_columns(&world, eye, STEP as f32, &surface, true);
            serial.push(reference.elapsed().as_secs_f64() * 1000.);
            let [incoming, upper, film, pool, out, _, back, imports] = near.spillway_counts();
            assert_eq!(
                incoming + back + imports,
                upper + film + pool + out + near.airborne.len() as u64
            );
            assert_eq!(near.spillway_counts(), far.spillway_counts());
            assert_eq!(near.ticks, tick + 1);
            assert!(near.flow_maps == far.flow_maps);
            assert_eq!(near.flow_words, far.flow_words);
            assert_eq!(near.render_cells, far.render_cells);
            peak = peak.max(near.airborne.len());
            assert!(peak <= MAX_AIRBORNE);
            if tick == 179 {
                let bytes = far.checkpoint(&world).unwrap();
                checkpoint = bytes.len();
                assert!(checkpoint < 128 * 1024 * 1024);
                far = make();
                far.resume(&bytes, world.seed()).unwrap();
            }
        }
        assert_eq!(
            near.checkpoint(&world).unwrap(),
            far.checkpoint(&world).unwrap()
        );
        assert!(near.sources.iter().all(|s| s
            .spillway
            .as_ref()
            .is_some_and(|f| f.film > 0 || f.released > 0)));
        times.sort_by(f64::total_cmp);
        serial.sort_by(f64::total_cmp);
        eprintln!("serial p50_ms={:.4} p95_ms={:.4} max_ms={:.4} parallel mean ms transport/parcels/publication {:?}",serial[180],serial[342],serial[359],near.cost.map(|t| t*1000./360.));
        let maps = near.flow_maps.iter().filter(|m| m.layout[0] > 0).count();
        eprintln!("pinned={count} ticks={} p50_ms={:.4} p95_ms={:.4} max_ms={:.4} peak={peak} maps={maps} bytes={} runs={} checkpoint={checkpoint}",near.ticks,times[180],times[342],times[359],near.flow_words.len()*4,near.runs.len());
        assert_eq!(maps, count);
        if count > LOCAL_SOURCES {
            let mut compared = 0;
            for (s, m) in near.sources.iter().zip(near.flow_maps) {
                let mut plain = Vec::new();
                let dense = s
                    .spillway
                    .as_ref()
                    .unwrap()
                    .publish_columns(&mut plain)
                    .unwrap();
                assert_eq!(dense.origin, m.origin);
                assert_eq!(dense.vertical, m.vertical);
                let [w, h, tag, base] = m.layout;
                assert_eq!(tag, u32::MAX);
                assert_eq!([w, h], dense.layout[..2]);
                for z in 0..h {
                    for x in 0..w {
                        let block = (x / 8 + z / 8 * (w / 8)) * 3;
                        let a = (base + block) as usize;
                        let b = (dense.layout[3] + block) as usize;
                        assert_eq!(near.flow_words[a..a + 2], plain[b..b + 2]);
                        let word = near.flow_words[a + 2];
                        assert_eq!(word & 127, plain[b + 2]);
                        let ptr = word >> 7;
                        let wet = if ptr == 0 {
                            0
                        } else {
                            near.flow_words[(ptr + x % 8 + 8 * (z % 8)) as usize]
                        };
                        assert_eq!(wet, plain[(x + w * z) as usize]);
                        compared += 1;
                    }
                }
            }
            eprintln!("dense comparison {compared} columns");
        }
    }
}
