//! Exercise the renderer's actual CPU packet and upload ranges. A fresh
//! tree may group pages differently, but live bounds, flags and bytes agree.
use super::*;

fn slab(x0: i64, width: i64) -> impl Iterator<Item = Cell> {
    (x0..x0 + width).flat_map(|x| {
        (-32..32).flat_map(move |y| (-64..64).map(move |z| Cell { x, y, z }))
    })
}

fn payload(words: &[u32], leaf: usize) -> &[u32] {
    if words[leaf + 7] as usize * WORDS == leaf + WORDS {
        &[DRY_WORD; 128]
    } else {
        &words[leaf + WORDS..leaf + LEAF_WORDS]
    }
}

fn compare(tree: &Edits, fresh: &Edits) {
    assert_eq!(&tree.words[ROOT..ROOT + 7], &fresh.words[ROOT..ROOT + 7]);
    assert_eq!(tree.light_flags(0), fresh.light_flags(0));
    let live = tree.leaves.values().filter(|&&i| tree.words[i + 3] != LEAF).count();
    assert_eq!(live, fresh.leaves.len());
    for (key, &j) in &fresh.leaves {
        let i = tree.leaves[key];
        assert_eq!(&tree.words[i..i + 7], &fresh.words[j..j + 7], "{key:?}");
        assert_eq!(payload(&tree.words, i), payload(&fresh.words, j), "{key:?}");
        // Include the first and last lanes, using only packed skip links.
        for offset in [0, 7] {
            let [x, y, z] = key.map(|v| i64::from(v) * 8 + offset);
            let p = Cell { x, y: y + i64::from(frontier_world::highlands::DATUM), z };
            assert_eq!(Edits::read(&tree.words, p), Edits::read(&fresh.words, p), "{p:?}");
        }
    }
}

fn flush(tree: &mut Edits, gpu: &mut Vec<u32>, world: &World) {
    gpu.resize(gpu.len().max(tree.words.len()), u32::MAX);
    for range in tree.ranges() {
        gpu[range.clone()].copy_from_slice(&tree.words[range]);
    }
    let end = gpu[ROOT + 7] as usize * WORDS;
    assert_eq!(&gpu[..end], tree.words);
    compare(tree, &Edits::new(world));
    assert!(!tree.update(world));
}

#[test]
fn highlands_edits_preserve_dense_slabs_across_suffix_refills_and_rollback() {
    let mut world = World::empty(44);
    let far = Cell { x: 900, y: 123, z: -17 };
    world.set(far, Material::Stone);
    let mut tree = Edits::new(&world);
    let mut gpu = tree.words.clone();
    let base_words = tree.words.len();
    tree.ranges();
    for (x0, width) in [(-8, 8), (0, 16)] {
        world.replay_terrain_edits(slab(x0, width).map(|p| (p, Material::Air)));
        assert_eq!(world.terrain_write_span(&tree.cursor).unwrap().count(), width as usize * 8192);
        assert!(tree.update(&world));
        let pages = ((x0 + width + 8) / 8) as usize * 8 * 16;
        assert_eq!(tree.words.len(), base_words + (2 * pages - 1) * WORDS);
        flush(&mut tree, &mut gpu, &world);
    }
    let dry = world.clone();
    let wet = Cell { x: -1, y: -1, z: -2 };
    world.set_fluid_occupancy([(wet, true)]);
    assert!(world.terrain_write_span(&tree.cursor).is_none());
    assert!(tree.update(&world));
    flush(&mut tree, &mut gpu, &world);

    // Refill alternate lanes of every compressed page, including a page
    // already materialized by water. Preserve intervening dry overrides.
    let lanes = || slab(-8, 24).filter(|p| p.z & 1 == 0);
    let cursor = world.edit_cursor();
    world.replay_terrain_edits(lanes().map(|p| {
        (p, if p.x < 0 { Material::Wood } else { Material::Stone })
    }));
    assert!(world.terrain_write_span(&cursor).is_some());
    assert!(tree.update(&world));
    assert_eq!(Edits::read(&tree.words, wet) as u8, PLACED | Material::Wood as u8);
    flush(&mut tree, &mut gpu, &world);

    // A hidden change advances the journal even when visible revision stays.
    let prior = world.edit_cursor();
    let rev = world.revision();
    world.set_fluid_occupancy([(wet, false)]);
    assert_eq!(rev, world.revision());
    assert!(world.terrain_write_span(&prior).is_none());
    assert!(world.terrain_write_span(&cursor).is_none());
    assert!(!tree.update(&world));
    world.replay_terrain_edits(lanes().map(|p| (p, Material::Air)));
    assert!(tree.update(&world));
    let before = tree.words.len();
    // Merge before the next upload. Stale dirty ranges may straddle the
    // shortened suffix and the old GPU tail must no longer be traversable.
    world.replay_terrain_edits(slab(16, 24).map(|p| (p, Material::Air)));
    assert!(tree.update(&world));
    assert!(tree.words.len() < before);
    assert_eq!(Edits::read(&tree.words, wet) as u8, CUT | DRY);
    flush(&mut tree, &mut gpu, &world);

    assert!(dry.terrain_write_span(&tree.cursor).is_none());
    assert!(tree.update(&dry));
    flush(&mut tree, &mut gpu, &dry);
    let mut unrelated = World::empty(44);
    unrelated.replay_terrain_edits(slab(-8, 8).map(|p| (p, Material::Ice)));
    assert!(unrelated.terrain_write_span(&tree.cursor).is_none());
    assert!(tree.update(&unrelated));
    flush(&mut tree, &mut gpu, &unrelated);
}

#[test]
fn highlands_edits_preserve_sparse_material_replacements_and_overlay_order() {
    let c = |i: i64, lane: i64| Cell { x: i * 8 - 1024, y: 7, z: lane };
    let mut world = World::empty(1);
    world.replay_terrain_edits((0..512).flat_map(|i| [0, 7].map(move |z| (c(i, z), Material::Wood))));
    let mut tree = Edits::new(&world);
    let mut gpu = tree.words.clone();
    tree.ranges();
    // Every fourth leaf changes one byte. The 544-byte record and all
    // parent bounds stay in place even if we repaint before uploading.
    for material in [Material::Stone, Material::Ice] {
        world.replay_terrain_edits((0..512).step_by(4).map(|i| (c(i, 7), material)));
        assert!(tree.update(&world));
    }
    let ranges = tree.ranges();
    assert_eq!(ranges.len(), 128);
    assert!(ranges.iter().all(|r| r.len() == 1));
    for r in ranges {
        gpu[r.clone()].copy_from_slice(&tree.words[r]);
    }
    assert_eq!(gpu, tree.words);

    // Consecutive leaves still coalesce. A later occupancy change before
    // the same upload must widen the range and refit the parent chain.
    world.replay_terrain_edits((0..8).map(|i| (c(i, 0), Material::Sand)));
    assert!(tree.update(&world));
    let writes = tree.ranges();
    assert_eq!(writes.len(), 1);
    for r in writes {
        gpu[r.clone()].copy_from_slice(&tree.words[r]);
    }
    assert_eq!(gpu, tree.words);
    world.replay_terrain_edits((0..8).map(|i| (c(i, 0), Material::Soil)));
    assert!(tree.update(&world));
    world.replay_terrain_edits([(c(0, 1), Material::Air), (c(7, 7), Material::Water)]);
    assert!(tree.update(&world));
    flush(&mut tree, &mut gpu, &world);

    // A dense journal span also has exact payload bounds when repainting.
    world.replay_terrain_edits(slab(8192, 8).map(|p| (p, Material::Stone)));
    assert!(tree.update(&world));
    flush(&mut tree, &mut gpu, &world);
    world.replay_terrain_edits(slab(8192, 8).filter(|p| p.z & 7 >= 4).map(|p| (p, Material::Wood)));
    assert!(tree.update(&world));
    assert!(tree.dirty.iter().all(|d| d.payload.as_ref() == Some(&(64..128))));
    flush(&mut tree, &mut gpu, &world);
}

#[test]
#[ignore = "paired release-mode CPU cost of large edit packet updates"]
fn highlands_edit_packet_pressure() {
    use std::time::Instant;
    let mut original = World::empty(44);
    original.replay_terrain_edits(slab(384, 16).map(|p| (p, Material::Stone)));
    for width in [8, 16] {
        let mut world = original.clone();
        world.replay_terrain_edits(slab(-8, width).map(|p| (p, Material::Air)));
        let measure = |incremental: bool| {
            let mut tree = Edits::new(&original);
            tree.ranges();
            let start = Instant::now();
            if incremental {
                assert!(tree.update(&world));
            } else {
                tree.rebuild(&world);
            }
            let ms = start.elapsed().as_secs_f64() * 1e3;
            let bytes = tree.take_queued_edit_bytes();
            (tree, ms, bytes)
        };
        let mut times = [Vec::new(), Vec::new()];
        let mut bytes = [0; 2];
        for i in 0..=5 {
            let mut pair = [measure(i % 2 == 1), measure(i % 2 == 0)];
            if i % 2 == 1 {
                pair.swap(0, 1);
            }
            let [(fresh, a, all), (tree, b, dirty)] = pair;
            compare(&tree, &fresh);
            assert!(dirty < all);
            assert!(tree.words.len() <= fresh.words.len() + WORDS);
            bytes = [all, dirty];
            if i > 0 {
                times[0].push(a);
                times[1].push(b);
            }
        }
        let medians = times.map(|mut series| {
            series.sort_unstable_by(f64::total_cmp);
            series[series.len() / 2]
        });
        eprintln!("{} native cuts over 131072 prior edits. Five-pair median CPU ms \
            [fresh, incremental] {medians:.3?}, queued bytes {bytes:?}", width * 8192);
    }
}
