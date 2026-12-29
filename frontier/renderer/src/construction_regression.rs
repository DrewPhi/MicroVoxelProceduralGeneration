use super::*;

// Read only the published words, following trace.wgsl's editAt and editByte.
// A stale skip link, omitted upload or wrong native byte must fail this check.
fn published(words: &[u32], c: Cell) -> u8 {
    let p = point(c).unwrap();
    let mut i = ROOT;
    while i < words[ROOT + 7] as usize * WORDS {
        let next = words[i + 7] as usize * WORDS;
        assert!(next > i && next <= words.len());
        if (0..3).any(|k| p[k] < words[i + k] as i32 || p[k] > words[i + 4 + k] as i32) {
            i = next;
        } else if words[i + 3] & LEAF == 0 {
            i += WORDS;
        } else if next == i + WORDS {
            return CUT | DRY;
        } else {
            let [x, y, z] = p.map(|v| (v & 7) as usize);
            let k = x + 8 * y + 64 * z;
            return words[i + WORDS + k / 4].to_le_bytes()[k % 4];
        }
    }
    0
}

#[test]
fn highlands_edits_preserve_a_pierced_arch_and_the_water_below() {
    let mut world = crate::highlands::world(44);
    // Clear a workshop across signed page seams, independent of generator.
    let cells = || {
        (-10..=10).flat_map(|x| {
            (-1..=13).flat_map(move |y| (-3..=1).map(move |z| Cell { x, y, z }))
        })
    };
    world.replay_terrain_edits(cells().map(|c| {
        (c, if c.y < 0 { Material::Stone } else { Material::Air })
    }));
    let mut edits = Edits::new(&world);
    let mut gpu = edits.words.clone();
    edits.ranges();

    // Two pillars, stepped shoulders and a two-cell overhang on either end.
    let arch = cells().filter(|c| {
        let x = c.x.abs();
        let beam = c.y == 11 && x <= 9;
        let pier = (0..11).contains(&c.y) && x <= 7 && (x == 7 || x + c.y >= 13);
        (-1..=0).contains(&c.z) && (beam || pier)
    });
    world.set_batch(arch.map(|c| (c, Material::Wood)));
    let cap = Cell { x: 0, y: 11, z: -1 };
    let pool = Cell { y: 0, ..cap };
    world.set_fluid_occupancy([(pool, true)]);
    let eye = Cell { y: 13, ..cap }.center_m();
    let down = [0., -1., 0.];
    let mut check = |world: &World, roof| {
        assert!(edits.update(world));
        gpu.resize(edits.words.len(), 0);
        for r in edits.ranges() {
            gpu[r.clone()].copy_from_slice(&edits.words[r]);
        }
        for c in cells() {
            let code = match world.material(c) {
                Material::Air => CUT | DRY,
                Material::Water => CUT | WET,
                solid => PLACED | solid as u8,
            };
            assert_eq!(published(&gpu, c), code, "{c:?}");
        }
        let visible = frontier_world::raycast(world, eye, down, 2.).unwrap();
        let blocking = frontier_world::raycast_solid(world, eye, down, 2.).unwrap();
        let opening = Cell { y: 5, ..cap };
        let side = frontier_world::raycast(world, opening.center_m(), [1., 0., 0.], 1.).unwrap();
        assert_eq!(side.cell, Cell { x: 7, ..opening });
        assert_eq!(world.material(cap), roof);
        if roof == Material::Air {
            assert_eq!((visible.cell, visible.material), (pool, Material::Water));
            assert_eq!(blocking.cell, Cell { y: -1, ..cap });
        } else {
            assert_eq!((visible.cell, blocking.cell), (cap, cap));
        }
    };
    check(&world, Material::Wood);
    assert_eq!(world.excavate_batch([cap]), vec![cap]);
    check(&world, Material::Air);
    // Rebuild from the surviving back face with the actual right-click picker.
    let front = Cell { z: -3, ..cap }.center_m();
    let (target, _) =
        crate::edit_target_in(&world, front, [0., 0., 1.], true, false, |_| true).unwrap();
    assert_eq!(target, cap);
    world.set(target, Material::Stone);
    check(&world, Material::Stone);
}
