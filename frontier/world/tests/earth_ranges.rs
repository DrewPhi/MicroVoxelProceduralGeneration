//! One process because the Earth generator is selected once at startup.
use frontier_world::{
    highlands,
    volume_fbm::{self as field, Sampler, TREND},
};

#[test]
fn earth_support_and_native_queries_agree() {
    std::env::set_var("FRONTIER_EARTH", "1");
    let recipe = highlands::recipe(3278674121);
    // A detached slab can be denser than the old deep-core threshold and
    // arbitrarily wide. One side step onto a pillar still permits a roof.
    let slab = |[_, y, _]: [i32; 3]| if y >= 5 || y < 0 { 1000 } else { -100 };
    assert!(recipe.support([0, 6, 0], slab) < 0);
    let arch = |p: [i32; 3]| if p[0] == 1 { 1000 } else { slab(p) };
    assert!(recipe.support([0, 6, 0], arch) > 0);
    let weak = |p: [i32; 3]| if p[0] == 1 && p[1] == 3 { 7 } else { arch(p) };
    assert!(recipe.support([0, 6, 0], weak) < 0);

    for (seed, x, z) in [(3278674121, -452, 25), (3254563416, -100, 761), (71, 0, 0)] {
        let recipe = highlands::recipe(seed);
        let mut cache = Sampler::new(recipe);
        // Deliberate tag collisions and a sweep of the full vertical grid.
        for dx in [0, 16, -16, 1] {
            for y in -24..=field::earth::TOP {
                let q = [x + dx, y, z];
                let raw = |v: [i32; 3]| recipe.raw(v) - TREND * v[1];
                let signed = recipe.support(q, |p| field::foundation(p, raw));
                assert_eq!(signed, cache.control(q) - TREND * y);
                assert!(signed.abs() <= 8096);
                if y == field::earth::TOP {
                    assert!(signed < -28);
                }
                if y == -24 {
                    assert!(signed > 28);
                }
                let p = q.map(|v| v * 1024);
                let d = cache.partial(p, 8);
                assert_eq!(i64::from(i16::try_from(d >> 8).unwrap()) * 256, d);
                assert!((cache.partial(p, 3) - d).abs() <= i64::from(field::bound(8)));
            }
        }
        for p in [
            [x * 1024 + 17, 2521, z * 1024 - 9],
            [x * 1024 - 855, 13015, z * 1024 + 41],
        ] {
            assert_eq!(cache.partial(p, 3), recipe.density(p));
        }
    }
}

#[test]
fn upper_range_collision_and_column_share_the_same_top() {
    use frontier_world::{Cell, Material};
    std::env::set_var("FRONTIER_EARTH", "1");
    // Active fold on the new plate field, 2.925 km above sea level.
    let seed = 669079165;
    let (x, z) = (591152, 7488);
    let y = highlands::column(seed, x, z).ground_top;
    assert!(y > 2000 * 16 && y < (highlands::height_range()[1] * 16.) as i64);
    assert_eq!(
        highlands::material(seed, Cell { x, y: y - 1, z }),
        Material::Stone
    );
    assert_eq!(highlands::material(seed, Cell { x, y, z }), Material::Air);
    let mut sample = Sampler::new(highlands::recipe(seed));
    for h in (1626 * 16..=y + 64).step_by(37) {
        assert_eq!(
            sample.partial(
                [x as i32, h as i32 - highlands::DATUM, z as i32],
                field::LAST
            ) > 0,
            highlands::material(seed, Cell { x, y: h, z }) == Material::Stone
        );
    }
}

#[test]
fn retained_spines_reach_bedrock_at_native_spacing() {
    std::env::set_var("FRONTIER_EARTH", "1");
    // At a strong edge every 16 m control has density >= 4*28-96.
    // This exceeds the complete remaining tail, so the entire edge
    // survives. Walk actual cells as an independent regression check.
    for (seed, x, z) in [
        (3254563416, -121, 791),
        (669079165, 577, 7),
        (1720973128, -267, -266), // summit above the daylight passage
    ] {
        let mut sampler = Sampler::new(highlands::recipe(seed));
        let strong = |s: &mut Sampler, p: [i32; 3]| s.control(p) - TREND * p[1] >= 28;
        let top = (0..field::earth::TOP)
            .rev()
            .find(|&y| strong(&mut sampler, [x, y, z]))
            .unwrap();
        let start = [x, top, z];
        let mut queue = std::collections::VecDeque::from([start]);
        let mut parents = std::collections::HashMap::from([(start, start)]);
        let mut cursor = loop {
            let p = queue.pop_front().expect("no rooted path for summit");
            if p[1] <= -11 {
                break p;
            }
            for d in [[0, -1, 0], [1, 0, 0], [-1, 0, 0], [0, 0, 1], [0, 0, -1]] {
                let q = std::array::from_fn(|i| p[i] + d[i]);
                if (q[0] - x).abs() + (q[2] - z).abs() > 2 || parents.contains_key(&q) {
                    continue;
                }
                if strong(&mut sampler, q) {
                    parents.insert(q, p);
                    queue.push_back(q);
                }
            }
        };
        while cursor != start {
            let next = parents[&cursor];
            for t in 0..=1024 {
                let p = std::array::from_fn(|i| cursor[i] * 1024 + t * (next[i] - cursor[i]));
                assert!(sampler.partial(p, field::LAST) > 0, "gap at {p:?}");
            }
            cursor = next;
        }
    }
}

#[test]
fn daylight_passage_is_open_at_native_spacing_and_has_a_rock_roof() {
    use frontier_world::{Cell, Material};
    std::env::set_var("FRONTIER_EARTH", "1");
    // A naturally exposed upper bed. Cross the whole spur between open
    // columns, including the centres between neighbouring density knots.
    let seed = 1720973128;
    let mut sampler = Sampler::new(highlands::recipe(seed));
    let y = 1818 * 16;
    let z = -17024 * 16;
    let x = -17088 * 16;
    let solid = |s: &mut Sampler, x, y| s.partial([x, y - highlands::DATUM, z], field::LAST) > 0;
    let at = |x: i32, y: i32| {
        highlands::material(
            seed,
            Cell {
                x: x.into(),
                y: y.into(),
                z: z.into(),
            },
        )
    };
    for dx in -192 * 16..=192 * 16 {
        assert!(!solid(&mut sampler, x + dx, y), "blocked at {dx}");
        if dx % 256 == 0 {
            assert_eq!(at(x + dx, y), Material::Air);
        }
    }
    for dy in [-64 * 16, 192 * 16] {
        assert!(solid(&mut sampler, x, y + dy));
        assert_eq!(at(x, y + dy), Material::Stone);
    }
    for xx in [x - 192 * 16, x + 192 * 16] {
        assert!(highlands::column(seed, xx.into(), z.into()).ground_top < y.into());
    }
}

#[test]
fn spring_drains_through_connected_native_water() {
    use frontier_world::{highlands_water, Cell, Material, World};
    std::env::set_var("FRONTIER_EARTH", "1");
    let mut world = World::highlands(44);
    let mut basin = highlands_water::wet_watershed(&world).unwrap();
    let pool = basin.spring.pool;
    let end = *basin.outflow.last().expect("surveyed downstream reach");
    assert!(end.y < pool.y);
    assert!(basin.outflow.windows(2).all(|w| w[1].y <= w[0].y));
    assert!(basin.outflow.iter().any(|&p| basin.current(p)[1] > 0.));
    let edits = std::mem::take(&mut basin.spring.edits);
    let count = edits.len();
    world.replay_terrain_edits(edits);
    assert_eq!(count, world.terrain_edits().len());
    let mut stack = vec![pool];
    let mut seen = std::collections::HashSet::new();
    while let Some(p) = stack.pop() {
        if !world.has_cell_override(p) || !world.contains_water(p) || !seen.insert(p) {
            continue;
        }
        for d in [-1, 1] {
            stack.extend([
                Cell { x: p.x + d, ..p },
                Cell { y: p.y + d, ..p },
                Cell { z: p.z + d, ..p },
            ]);
        }
    }
    for &p in &basin.outflow {
        assert!(seen.contains(&p));
        assert_eq!(world.material(Cell { y: p.y + 1, ..p }), Material::Air);
    }
    assert!(!seen.contains(&basin.spring.lip));
}
