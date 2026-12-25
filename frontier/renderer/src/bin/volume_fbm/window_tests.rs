use super::*;

#[test]
fn reversal_keeps_a_better_active_window() {
    // At +6 the worker starts a window centred at +9. A turn back
    // to -5 leaves the original window valid but the candidate stale.
    assert!(!accept_window(14, Some(5), 12));
    assert!(!accept_window(8, Some(1), 12));
    assert!(accept_window(3, Some(6), 12));
    assert!(accept_window(12, None, 12));
    assert!(!accept_window(13, None, 12));
}

#[test]
fn ranked_slots_clip_rows_and_rebuild_on_growth() {
    let first = (SIDE * 32) as u32;
    let old = [0, 1, 31, 32, 33, 63, 64, 65].map(|x| first + x);
    let grid = Grid {
        foundation: None,
        density: vec![],
        map: cache_map(old.to_vec(), IVec3::ZERO, None, 1),
    };
    let mut row = Vec::new();
    append_mixed(&grid.map, first as usize + 31, 0, 34, &mut row);
    assert_eq!(row, [0, 1, 2, 32, 33]);

    // Shift right in local space. The old border needs expansion again
    // because its stencil was incomplete, but interior slots stay put.
    let next = old.map(|i| i + 1);
    let shifted = |new| cache_map(new, -IVec3::X, Some((IVec3::ZERO, &grid)), 1);
    let map = shifted(next.to_vec());
    assert_eq!(&map[map[0] as usize + 2..], &[first + 1]);
    for i in 1..next.len() {
        assert_eq!(slot_for(&map, next[i] as usize), Some(i as u32));
    }
    // Two new entries exceed the spare 1/8. All ten must be rebuilt.
    let mut larger = vec![first];
    larger.extend(next);
    larger.push(first + SIDE as u32);
    let grown = shifted(larger);
    let header = grown[0] as usize;
    assert_eq!(grown[header], 10);
    for (slot, &tile) in grown[header + 2..].iter().enumerate() {
        assert_eq!(slot_for(&grown, tile as usize), Some(slot as u32));
    }
}

#[test]
fn diagonal_rebase_matches_fresh_controls_slots_and_packet() {
    let recipe = highlands::recipe(3207388187);
    // This crosses both zero and the 8-knot climate boundaries.
    let origin = IVec3::new(-1, -24, 1);
    let delta = IVec3::new(9, 0, -9);
    let old = build(origin, recipe, true, None);
    let grid = build(origin + delta, recipe, true, Some((origin, &old)));
    let fresh = build(origin + delta, recipe, true, None);
    assert!(grid.density == fresh.density);
    assert!(grid.foundation == fresh.foundation);
    let n = SIDE * SIDE * layers();
    let update = grid.packet(Some(delta));
    assert_eq!(&update[..6], &[9, (-9i32) as u32, 9, 9, 216, 0]);
    let raw: &[u16] = bytemuck::cast_slice(&update[update[6] as usize..update[7] as usize]);
    let mut occupied = vec![false; grid.local_counts().1 as usize];
    for i in 0..n {
        let slot = slot_for(&grid.map, i);
        assert_eq!(slot.is_some(), slot_for(&fresh.map, i).is_some());
        if let Some(s) = slot {
            assert!(!std::mem::replace(&mut occupied[s as usize], true));
        }
        let x = i % SIDE;
        let z = i / SIDE % SIDE;
        let value = if x >= SIDE - 9 {
            raw[i / SIDE * 9 + x - (SIDE - 9)]
        } else if z < 9 {
            let y = i / (SIDE * SIDE);
            raw[(layers() * 9 + y * 9 + z) * SIDE + x]
        } else {
            old.density[i + 9 - 9 * SIDE] as u16
        };
        let tag = update[9 + i / 8] >> (4 * (i % 8)) & 15;
        let high = if tag == 8 { 1 << 31 } else { tag << 16 };
        assert_eq!(high | u32::from(value), grid.density[i]);
    }
    assert_eq!(
        &update[update[7] as usize..update[8] as usize],
        &grid.density[n..]
    );
    assert!(&update[update[8] as usize..] == grid.map);
}

#[test]
fn canopy_slots_retain_complete_neighbourhoods_across_window_moves() {
    // Exercise both signs, corners, the former one-knot halo and an
    // interior anchor. The fixture contains one mixed layer only.
    let edges = [0, 1, 2, 3, 40, 41, 220, 221, 222, 223];
    let tile = |x: i32, z: i32| (x + SIDE as i32 * (z + 24 * SIDE as i32)) as u32;
    let old: Vec<u32> = edges
        .iter()
        .flat_map(|&z| edges.map(|x| tile(x, z)))
        .collect();
    let grid = Grid {
        foundation: None,
        density: vec![],
        map: cache_map(old, IVec3::ZERO, None, CANOPY_HALO),
    };
    for (dx, dz) in [(-9, 0), (0, 9), (5, -5), (-3, -5), (1, 1)] {
        let mut cells = Vec::new();
        for z in edges {
            for x in edges {
                if (0..224).contains(&(x - dx)) && (0..224).contains(&(z - dz)) {
                    cells.push((tile(x - dx, z - dz), x, z));
                }
            }
        }
        let map = cache_map(
            cells.iter().map(|&(i, _, _)| i).collect(),
            IVec3::new(dx, 0, dz),
            Some((IVec3::ZERO, &grid)),
            CANOPY_HALO,
        );
        let updates = &map[map[0] as usize + 2..];
        for (new, x, z) in cells {
            // Derive the dependency from each neighbour's curvature
            // stencil independently of the cache's retention predicate.
            let all_neighbours = (-1..=1).all(|u| {
                (-1..=1).all(|v| (1..223).contains(&(x + u)) && (1..223).contains(&(z + v)))
            });
            assert_eq!(!updates.contains(&new), all_neighbours);
            if all_neighbours {
                assert_eq!(
                    slot_for(&map, new as usize),
                    slot_for(&grid.map, tile(x, z) as usize)
                );
            }
        }
    }
}
