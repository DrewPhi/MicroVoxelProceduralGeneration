//! One process because the Earth generator is selected once at startup.
use frontier_world::{
    highlands,
    volume_fbm::{self as field, Sampler, TREND},
};

#[test]
fn earth_detail_preserves_dyadic_enclosures_and_native_derivatives() {
    std::env::set_var("FRONTIER_EARTH", "1");
    assert_eq!(field::earth_remainder(8), [3008, 2840, 89]);
    assert_eq!(field::earth_remainder(6), [704, 664, 54]);
    for level in field::LAST..=8 {
        let [neg, pos, _] = field::earth_remainder(level);
        // Shared scan and clearance proofs still use the symmetric
        // classic envelope. It must dominate at every subdivision.
        assert!(neg.max(pos) <= field::bound(level));
    }
    for seed in [0, 1, 1718846597, 0x80000000, u32::MAX] {
        let recipe = highlands::recipe(seed.into());
        let mut field = Sampler::new(recipe);
        for origin in [[-1024, -512, 0], [0, 0, 0], [5*256, 15*256, -8*256]] {
            for i in 0..160 {
                let pos = std::array::from_fn(|a| origin[a] + ((i * [1, 31, 73][a]) % 149) - 32);
                let total = field.partial(pos, field::LAST);
                for level in field::LAST..=8 {
                    let d = total - field.partial(pos, level);
                    let [neg, pos_max, slope] = field::earth_remainder(level);
                    assert!((-i64::from(neg)..=i64::from(pos_max)).contains(&d));
                    for a in 0..3 {
                        let mut next = pos;
                        next[a] += 1;
                        let delta = field.partial(next, field::LAST) - field.partial(next, level);
                        assert!((d-delta).abs() <= i64::from(slope), "{pos:?} {a} {level}");
                    }
                }
            }
        }
    }
}

#[test]
fn earth_captures_and_checkpoints_have_a_distinct_source() {
    std::env::set_var("FRONTIER_EARTH", "1");
    let world = frontier_world::World::highlands(44);
    let terrain = world.fbm_terrain().unwrap();
    assert_eq!(highlands::source_name(), "Earth");
    assert_eq!(terrain.source_version(), highlands::EARTH_SOURCE_VERSION);
    assert_ne!(terrain.source_version(), highlands::CLASSIC_SOURCE_VERSION);
}

#[test]
fn plants_cannot_move_a_spring_and_the_final_channel_is_clear() {
    use frontier_world::{highlands_water, vegetation::PlantVoxel, Cell, Material, World};
    use std::sync::Arc;

    // Deliberately occupy every air cell in the survey. Counting plants
    // against the rock budget used to disqualify even a viable channel.
    #[derive(Debug)]
    struct Dense;
    impl highlands::HighlandsFlora for Dense {
        fn voxel(&self, cell: Cell) -> Option<PlantVoxel> {
            Some(PlantVoxel { cell, material: Material::Leaf, color: [0.2, 0.4, 0.1] })
        }
    }

    std::env::set_var("FRONTIER_EARTH", "1");
    let world = World::highlands(1_718_846_597);
    let bare = highlands_water::generate_watershed(&world, [0, 0]).unwrap();
    let mut planted = world.with_highlands_flora(Arc::new(Dense));
    let full = highlands_water::generate_watershed(&planted, [0, 0]).unwrap();
    assert_eq!(bare.spring.lip, full.spring.lip);
    assert_eq!(bare.spring.pool, full.spring.pool);
    assert_eq!(bare.tributaries, full.tributaries);
    assert_eq!(bare.spillways, full.spillways);
    assert!(full.spring.edits.starts_with(&bare.spring.edits));
    let cleared = &full.spring.edits[bare.spring.edits.len()..];
    assert!(!cleared.is_empty());
    assert!(cleared.iter().all(|(_, m)| *m == Material::Air));
    let count = full.spring.edits.len();
    planted.replay_terrain_edits(full.spring.edits);
    assert_eq!(count, planted.terrain_edits().len());
    for p in [bare.spring.source, bare.spring.lip, bare.spring.pool] {
        assert_eq!(planted.material(p), Material::Water);
        assert_eq!(planted.material(Cell { y: p.y + 1, ..p }), Material::Air);
    }
}

#[test]
fn merged_octants_keep_every_material_and_its_exposed_faces() {
    use frontier_world::{volume_summary::{sample, CellBounds, VolumeSummary}, Cell, Material};
    let region = CellBounds { min: Cell::default(), max: Cell { x: 2, y: 2, z: 2 } };
    for (i, m) in Material::ALL.into_iter().enumerate() {
        let read = |c| if region.contains(c) { m } else { Material::Air };
        let children = std::array::from_fn(|octant| {
            let [x, y, z] = [0, 1, 2].map(|bit| ((octant >> bit) & 1) as i64);
            let child = CellBounds {
                min: Cell { x, y, z },
                max: Cell { x: x + 1, y: y + 1, z: z + 1 },
            };
            sample(1, 0, child, false, read, || false).unwrap()
        });
        let merged = VolumeSummary::merge(&children).unwrap();
        assert_eq!(merged, sample(1, 0, region, false, read, || false).unwrap());
        assert_eq!(merged.material_cells[i], 8);
        assert_eq!(merged.uniform_material(), Some(m));
        for axis in merged.exposed_faces {
            assert_eq!(axis[i], if m == Material::Air { 0 } else { 4 });
        }
    }
}

#[test]
fn native_glacial_column_counts_ice_area_before_and_after_merge() {
    use frontier_world::{
        summary::{summarize_native_columns, TerrainSummary}, voxel_size,
        Cell, FbmParams, FbmRecipe, FbmTerrain, Material, World,
    };
    std::env::set_var("FRONTIER_EARTH", "1");
    let terrain = FbmTerrain::new(1601932663, FbmParams {
        recipe: FbmRecipe::Eroded,
        ..Default::default()
    }).unwrap().with_native_detail();
    let world = World::from_fbm_terrain(terrain);
    let p = Cell::from_meters([-40079., 0., -20934.]);
    let column = world.column(p.x, p.z);
    let top = column.height_cells();
    assert_eq!(column.material(top - 1), Material::Ice);
    let mut faces = 1;
    for (dx, dz) in [(1, 0), (-1, 0), (0, 1), (0, -1)] {
        let bottom = world.column(p.x + dx, p.z + dz).height_cells();
        faces += (bottom..top).filter(|&y| column.material(y) == Material::Ice).count();
    }
    let area = faces as f64 * voxel_size().powi(2);
    let s = summarize_native_columns(&world, [p.x, p.z], [1, 1], 1).unwrap();
    assert_eq!(s.appearance.material_area_m2[Material::Ice as usize], area);
    let merged = TerrainSummary::merge(&[s.clone(), s]).unwrap();
    assert_eq!(merged.appearance.material_area_m2[Material::Ice as usize], 2. * area);
}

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
fn earth_sweep_clearance_observes_native_edits_grade_and_custom_flora() {
    use frontier_world::{highlands::clear_sweep, vegetation::PlantVoxel, Cell, DirtRunway, Material, World};
    std::env::set_var("FRONTIER_EARTH", "1");

    #[derive(Debug)]
    struct Post(Cell);
    impl highlands::HighlandsFlora for Post {
        fn voxel(&self, c: Cell) -> Option<PlantVoxel> {
            (c == self.0).then_some(PlantVoxel {
                cell: c,
                material: Material::Wood,
                color: [1.; 3],
            })
        }
    }

    for seed in [0, 93, 669079165, u32::MAX as u64] {
        let mut world = World::highlands(seed);
        let c = Cell { x: -1024, y: 80000, z: 1023 };
        let [x, y, z] = c.center_m();
        let clear = |w: &World| clear_sweep(w, [x - 4., y, z], [x + 4., y, z], 6.3);
        assert!(clear(&world));
        let pristine = world.clone();
        world.set(c, Material::Wood);
        assert!(!clear(&world));
        assert!(clear(&pristine));
        world.set(c, Material::Air);
        assert!(clear(&world));
        // An obstacle off the center ray still reaches the wing tip.
        world.set(Cell { z: c.z - 100, ..c }, Material::Stone);
        assert!(!clear(&world));
        let flora = pristine.clone().with_highlands_flora(std::sync::Arc::new(Post(c)));
        assert_eq!(flora.blocking_hit(c), Some(Material::Wood));
        assert!(!clear(&flora));
        let strip = DirtRunway::new([c.x, c.z], c.y + 1, true);
        let graded = World::from_fbm_terrain(
            pristine.fbm_terrain().unwrap().clone().with_dirt_runway(strip),
        );
        assert!(graded.material(c).is_blocking());
        assert!(!clear(&graded));
    }
}

#[test]
fn earth_contact_edits_track_bulk_replay_splits_and_reverts() {
    use frontier_world::{Cell, Material, World};
    std::env::set_var("FRONTIER_EARTH", "1");
    let mut w = World::highlands(554);
    let c = |x| Cell { x, y: 80000, z: -128 };
    w.replay_terrain_edits((-1024..1024).map(|x| (c(x), Material::Air)));
    assert!(!w.has_blocking_overrides());
    let clear = w.clone();
    for (x, m) in [(-513, Material::Stone), (-512, Material::Wood), (512, Material::Water)] {
        w.set(c(x), m);
    }
    assert!(w.has_blocking_overrides());
    assert!(!clear.has_blocking_overrides());
    let hi = Cell { x: -511, y: 80001, z: -127 };
    assert_eq!(w.blocking_overrides_in_bounds(c(-513), hi), [
        (c(-513), Material::Stone), (c(-512), Material::Wood),
    ]);
    assert_eq!(w.blocking_overrides_in_bounds(c(-512), hi), [(c(-512), Material::Wood)]);
    let source = w.clone();
    w.replay_terrain_edits((-1024..1024).map(|x| (c(x), Material::Air)));
    assert!(!w.has_blocking_overrides());
    assert!(source.has_blocking_overrides());
    assert!(w.blocking_overrides_in_bounds(c(-513), hi).is_empty());
}

#[test]
fn earth_blocker_leaf_bounds_track_split_refill_and_snapshot_branches() {
    use frontier_world::{Cell, Material, World};
    std::env::set_var("FRONTIER_EARTH", "1");
    let mut world = World::highlands(554);
    world.replay_terrain_edits((-512..512).map(|x| (
        Cell { x, y: 80000, z: 0 }, Material::Stone,
    )));
    for (y, z) in [(82000, 0), (80000, -2000)] {
        let c = Cell { x: 0, y, z };
        let lo = Cell { x: -512, y, z };
        let hi = Cell { x: 512, y: y + 1, z: z + 1 };
        // The full X interval exceeds the point budget. A distant Y or
        // Z slab must be rejected by the leaf metadata before that scan.
        assert!(!world.may_have_blocking_overrides(lo, hi));
        world.set(c, Material::Wood);
        let saved = world.clone();
        assert!(world.may_have_blocking_overrides(lo, hi));
        world.set(c, Material::Water);
        assert!(!world.may_have_blocking_overrides(lo, hi));
        world.set(c, Material::Stone);
        assert_eq!(world.blocking_overrides_in_bounds(lo, hi), [(c, Material::Stone)]);
        world.set(c, Material::Air);
        assert!(!world.may_have_blocking_overrides(lo, hi));
        assert_eq!(saved.blocking_overrides_in_bounds(lo, hi), [(c, Material::Wood)]);
    }
}

#[test]
fn earth_native_pages_match_each_scalar_cell_on_simplex_seams_and_limits() {
    use frontier_world::{Cell, Material};
    std::env::set_var("FRONTIER_EARTH", "1");
    let [floor, roof] = highlands::height_range().map(|m| (m * 16.) as i64);
    let mut mixed = 0;
    let mut zero = 0;
    for (seed, x, z) in [
        (0, 0, 0), (u64::MAX, -8, -8), (554, 25600, 32768),
        (93, -18160, 8736), (1718846597, -532544, -647680),
        (2715813613, -109264, -591344), (1, -(1 << 26), (1 << 26) - 8),
    ] {
        let mut field = Sampler::new(highlands::recipe(seed));
        let datum = i64::from(highlands::DATUM);
        let limits = [floor - 8, floor, -8, 0, datum - 8, datum, roof - 8, roof];
        // Walk both sides of coarse control planes and several mixed
        // surface pages. The 512 comparisons include all coordinate ties.
        let surface = (-2..=2).flat_map(|i| {
            let u = (x + 8 * i).clamp(-(1 << 26), (1 << 26) - 8);
            let v = (z - 8 * i).clamp(-(1 << 26), (1 << 26) - 8);
            let y = highlands::column(seed, u, v).ground_top & !7;
            [y - 8, y, y + 8].map(|y| Cell { x: u, y, z: v })
        });
        for p in limits.map(|y| Cell { x, y, z }).into_iter().chain(surface) {
            let bits = highlands::rock_page(seed, p).unwrap();
            mixed += usize::from(bits != [0; 8] && bits != [u64::MAX; 8]);
            for z in 0..8 {
                for y in 0..8 {
                    for x in 0..8 {
                        let c = Cell { x: p.x + x, y: p.y + y, z: p.z + z };
                        let occupied = (bits[z as usize] >> (x + 8 * y)) & 1 != 0;
                        let expected = highlands::material(seed, c) == Material::Stone;
                        assert_eq!(occupied, expected, "{seed} {c:?}");
                        if (floor..roof).contains(&c.y) {
                            let d = field.partial([c.x as i32, (c.y - datum) as i32, c.z as i32], field::LAST);
                            zero += usize::from(d == 0);
                            assert_eq!(occupied, d > 0, "{seed} {c:?} {d}");
                        }
                    }
                }
            }
        }
    }
    assert!(mixed > 0 && zero > 0, "{mixed} mixed pages, {zero} cells on the surface");
    for x in [-1, 1, (1 << 26) + 8] {
        assert!(highlands::rock_page(1, Cell { x, y: 0, z: 0 }).is_none());
    }
}

#[test]
fn earth_sweep_clearance_falls_back_outside_its_proof_domain() {
    use frontier_world::{highlands::clear_sweep, voxel_size, World};
    std::env::set_var("FRONTIER_EARTH", "1");
    let world = World::highlands(0);
    let eye = [0., 5000., 0.];
    assert!(!clear_sweep(&world, eye, eye, f64::NAN));
    assert!(!clear_sweep(&world, eye, eye, -0.1));
    assert!(!clear_sweep(&world, eye, [5000. * voxel_size(), 5000., 0.], 0.));
    for x in [-(1 << 26), 1 << 26] {
        let outside = [f64::from(x) * voxel_size(), 5000., 0.];
        assert!(!clear_sweep(&world, outside, outside, 1.));
    }
}

#[test]
fn earth_sweep_clearance_never_skips_a_terrain_hit() {
    use frontier_world::{highlands::clear_sweep, raycast_solid, Cell, World};
    std::env::set_var("FRONTIER_EARTH", "1");
    for (seed, x, z) in [(554, 25600, 32768), (93, -18160, 8736), (669079165, 591152, 7488)] {
        let world = World::highlands(seed);
        let y = highlands::column(seed, x, z).ground_top - 1;
        let bed = Cell { x, y, z };
        assert!(world.material(bed).is_blocking());
        assert!(!clear_sweep(&world, bed.center_m(), bed.center_m(), 0.));
        let [x, y, z] = bed.center_m();
        for rise in [0., 8., 32., 64., 320., 5000.] {
            let start = [x - 4., y + rise, z];
            let end = [x + 4., y + rise, z];
            let clear = clear_sweep(&world, start, end, 6.3);
            if rise == 5000. {
                assert!(clear);
            }
            if clear {
                for [dy, dz] in [[0., 0.], [0., 6.], [0., -6.], [-6., 0.], [6., 0.]] {
                    let p = [start[0], start[1] + dy, start[2] + dz];
                    assert!(raycast_solid(&world, p, [1., 0., 0.], 8.).is_none());
                }
            }
        }
    }
}

#[test]
fn native_surface_transects_match_the_field_across_lattice_faces() {
    std::env::set_var("FRONTIER_EARTH", "1");
    // Sample one metre apart, but find each crossing in native cells.
    // Offset the other coordinate from every control plane.
    // A column can contain tunnels. Only the highest solid is used for
    // the silhouette, with no height approximation in the generator.
    let regions = [
        (3744885251_u64, 11150_i32, 19104_i32),
        (2715813613, -6829, -36959),
        (3643886052, -27931, -51588),
        (686158150, -30551, 25642),
        (3278674121, -29412, -146),
        (3563545190, 26569, -5633),
    ];
    for (seed, x, z) in regions {
        let mut scalar = Sampler::new(highlands::recipe(seed));
        let mut bends = [[0_i64; 6]; 3];
        let mut counts = [0_i64; 6];
        let mut altitude = [0_u32; 8];
        let mut layers = [[0_i64; 6]; 4];
        for axis in 0..2 {
            let mid = [x, z][axis].div_euclid(64) * 64;
            let mut heights = Vec::new();
            for i in -520..520 {
                let mut p = [16 * x + 5, 16 * z + 11];
                p[axis] = 16 * (mid + i);
                let y = highlands::column(seed, p[0].into(), p[1].into()).ground_top;
                let last = y as i32 - highlands::DATUM;
                if i % 16 == 0 || i % 16 == 1 || i % 16 == -1 {
                    let density = |f: &mut Sampler, y| f.partial([p[0], y, p[1]], field::LAST);
                    assert!(density(&mut scalar, last - 1) > 0, "{seed} {p:?} {y}");
                    assert!(density(&mut scalar, last) <= 0, "{seed} {p:?} {y}");
                }
                if (-512..512).contains(&i) {
                    altitude[((last >> 7) & 7) as usize] += 1;
                }
                heights.push(y);
            }
            for i in 8..1032_usize {
                let phase = (i - 8) & 63;
                // 64, 16, 8, 4, 2 and odd metre phases (exclusive).
                let group = if phase == 0 { 0 } else { 5 - phase.trailing_zeros().min(4) as usize };
                counts[group] += 1;
                // Isolate a kink in the broad rock from the 16 m
                // adjustment and the remaining detail. Hold the height
                // fixed for the entire finite difference. The separate
                // magnitudes need not add up to the composite one.
                let mut p = [16 * x + 5, heights[i] as i32 - highlands::DATUM, 16 * z + 11];
                p[2 * axis] = 16 * (mid + i as i32 - 520);
                let delta = [-16, 0, 16].map(|dx| {
                    let mut q = p;
                    q[2 * axis] += dx;
                    let base = scalar.partial(q, 10);
                    let quarter = scalar.partial(q, 8);
                    let full = scalar.partial(q, field::LAST);
                    [base, quarter - base, full - quarter, full]
                });
                for (k, values) in layers.iter_mut().enumerate() {
                    values[group] += (delta[0][k] + delta[2][k] - 2 * delta[1][k]).abs();
                }
                for (k, r) in [1, 4, 8].into_iter().enumerate() {
                    let delta = heights[i + r] + heights[i - r] - 2 * heights[i];
                    // Winsorize overhangs at 1:1 so a single precipice
                    // cannot dominate an entire line's phase statistics.
                    bends[k][group] += delta.abs().min(16 * r as i64);
                }
            }
        }
        let mm = bends.map(|b| std::array::from_fn::<_, 6, _>(|j| 1000 * b[j] / (16 * counts[j])));
        println!("surface_phase {seed} bend_mm={mm:?} y_bins={altitude:?}");
        let density = layers.map(|b| std::array::from_fn::<_, 6, _>(|j| b[j] / counts[j]));
        println!("density_phase {seed} layers={density:?}");
    }
}

/// The far bank in earth_views slot 3 has a striking straight edge.
/// The hit audit locates the top of the bank along x = 11584 m between
/// z = 19264 m and 19328 m. Inspect both the 64 m and 16 m phases.
/// The silhouette includes plants. These samples use bare terrain.
#[test]
fn lake_banks_match_native_solids_on_both_sides_of_the_control_plane() {
    std::env::set_var("FRONTIER_EARTH", "1");
    let seed = 3744885251;
    let recipe = highlands::recipe(seed);
    let mut field = Sampler::new(recipe);
    for z in (19200..=19392).step_by(16) {
        let mut surface = Vec::new();
        let mut broad = Vec::new();
        let mut relief = Vec::new();
        for x in (11456..=11712).step_by(16) {
            let column = highlands::column(seed, 16 * x, 16 * z);
            let (x, z) = (16 * x as i32, 16 * z as i32);
            let last = column.ground_top as i32 - highlands::DATUM;
            assert!(field.partial([x, last - 1, z], field::LAST) > 0);
            assert!(field.partial([x, last, z], field::LAST) <= 0);
            // Sample at a common 42 m altitude through the crest.
            let p = [x, -768, z];
            surface.push(column.ground_top);
            broad.push(field.partial(p, 10) / 256);
            relief.push(field.partial(p, 8) / 256);
        }
        println!("lakeshore {z} y={surface:?} base={broad:?} shaped={relief:?}");
    }
    // At Z=19296 m and height 42 m, Z weights are 1/2, 1/2
    // and Y weights are 3/4, 1/4. The following numerator is twice
    // the trilinear result in 16 m density units at each X knot.
    let twice = [180, 181, 182].map(|x| {
        let lower = field.control([x, -1, 301]) + field.control([x, -1, 302]) + 2 * TREND;
        let upper = field.control([x, 0, 301]) + field.control([x, 0, 302]);
        3 * lower + upper
    });
    for (index, neighbour) in twice.into_iter().enumerate() {
        let x = 11568 + index as i32 * 16;
        let linear = (3 * twice[1] + neighbour + 4) >> 3;
        let p = [x * 16, -768, 19296 * 16];
        let broad = (field.partial(p, 10) / 256) as i32;
        let shaped = (field.partial(p, 8) / 256) as i32;
        let offset = broad - linear;
        assert!(offset.abs() <= field::CURVE);
        println!("lake_crest x={x} linear={linear} offset={offset} broad={broad} shaped={shaped}");
    }
    // Isolate conditioning at the coarse columns around the crest.
    // The second sampler reads the recipe directly with no query cache.
    for z in 300..=303 {
        for y in -2..=0 {
            let samples = (179..=183).map(|x| {
                let p = [x, y, z];
                let raw = recipe.raw(p) - TREND * y;
                let filtered = field::foundation(p, |n| recipe.raw(n)) - TREND * y;
                let value = field.control(p);
                assert_eq!(value, recipe.knot(p));
                [raw, filtered, value - TREND * y]
            }).collect::<Vec<_>>();
            println!("lake_control z={z} y={y} raw_filtered_supported={samples:?}");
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

#[test]
fn native_rays_skip_exact_corner_contacts_but_keep_nearby_slivers() {
    use frontier_world::{raycast_cells, voxel_size, Cell, Material};
    let edge = voxel_size();
    for base in [-16_777_217, 0, 16_777_217] {
        let eye = [(base as f64 + 0.5) * edge; 3];
        for sign in [-1i64, 1] {
            let side = Cell { x: base, y: base + 2 * sign, z: base };
            let corner = Cell { x: base + sign, ..side };
            let hit = |slope: f64, rate: f64| {
                let d = sign as f64 * rate;
                raycast_cells(eye, [d, slope * d, 0.], 8., |c| {
                    (c == side || c == corner).then_some(Material::Stone)
                }).unwrap()
            };
            for rate in [0.125, 1., 4096.] {
                let exact = hit(3., rate);
                assert_eq!(exact.cell, corner);
                assert_eq!(exact.normal, [-(sign as i32), 0, 0]);
                let graze = hit(3. + 1. / 4194304., rate);
                assert_eq!(graze.cell, side);
                assert_eq!(graze.normal, [0, -(sign as i32), 0]);
            }
            // Check every later crossing by intersecting the open X/Y
            // slabs in integer half-cell units. Equality means zero width.
            for (a, b) in [(1, 3), (3, 5), (5, 7), (9, 19)] {
                let d = sign as f64;
                raycast_cells(eye, [a as f64 * d, b as f64 * d, 0.], 8., |c| {
                    let x = 2 * sign * (c.x - base);
                    let y = 2 * sign * (c.y - base);
                    assert!((x - 1) * b < (y + 1) * a && (y - 1) * a < (x + 1) * b);
                    None
                });
            }
        }
    }
}

#[test]
fn weathered_inland_controls_agree_in_scalar_and_streamed_columns() {
    std::env::set_var("FRONTIER_EARTH", "1");
    // Dry plateau, low river terrace and the shoulder of a snow divide.
    for (seed, x, z) in [
        (588599862, 453, -902),
        (3563545190, 411, -89),
        (320248498, -99, -608),
    ] {
        let recipe = highlands::recipe(seed);
        for dx in [-1, 0, 1] {
            let column = field::earth::raw_column(recipe, x + dx, z);
            for (j, v) in column.into_iter().enumerate() {
                let y = j as i32 - 24;
                let q = [x + dx, y, z];
                assert_eq!(i32::from(v), recipe.raw(q) - TREND * y, "{seed} {q:?}");
            }
        }
    }
}

#[test]
fn regional_air_bounds_only_discard_saturated_earth_columns() {
    std::env::set_var("FRONTIER_EARTH", "1");
    for k in 0..48u32 {
        let seed = k.wrapping_mul(0x9915ee71);
        let recipe = highlands::recipe(u64::from(seed));
        let x = (seed as i16) as i32;
        let z = ((seed >> 16) as i16) as i32;
        let cap = field::earth::air_from_square(seed, x, z, 2);
        for x in x - 2..=x + 2 {
            for z in z - 2..=z + 2 {
                assert!(field::earth::air_from(seed, x, z) <= cap);
                // Recipe::raw bypasses the column and regional shortcuts.
                for y in cap..field::earth::TOP {
                    assert_eq!(recipe.raw([x, y, z]), y * TREND - 576, "{seed} {x} {y} {z}");
                }
            }
        }
    }
}
