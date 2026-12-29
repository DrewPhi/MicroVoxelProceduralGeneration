//! Compare the clipped probes to the original exact contact path.
use super::*;

fn body(cells: impl Iterator<Item = Cell>) -> FallingBody {
    FallingBody::new(
        DetachedVoxelBody {
            pivot: Cell::default(),
            module: None,
            voxels: cells
                .map(|cell| PlantVoxel {
                    cell,
                    material: Material::Wood,
                    color: Material::Wood.color(),
                })
                .collect(),
        },
        Vec3::ZERO,
        44,
    )
}

fn panel() -> FallingBody {
    let slab = (-7..=7).flat_map(|x| {
        (-7..=7)
            .flat_map(move |z| (0..4).filter_map(move |y| (x != -4 || z != 0).then_some(Cell { x, y, z })))
    });
    let post = (4..64).flat_map(|y| (0..2).flat_map(move |z| (0..2).map(move |x| Cell { x, y, z })));
    body(slab.chain(post))
}

#[test]
fn moving_bounds_check_signed_pages_holes_and_sparse_fallback() {
    let shape = panel();
    assert!(shape.page_index.is_some());
    let mut sparse = shape.clone();
    sparse.page_index = None;
    for y in -1..=65 {
        for z in [-18, -7, -1, 0, 1, 7, 16] {
            for x in -9..=9 {
                let cell = Cell { x, y, z };
                assert_eq!(shape.local_material(cell), sparse.local_material(cell));
            }
        }
    }
    let far = body([-4096, 4096].into_iter().map(|x| Cell { x, ..Cell::default() }));
    assert!(far.page_index.is_none());
    assert_eq!(far.local_material(Cell::default()), None);
    assert_eq!(
        far.local_material(Cell {
            x: -4096,
            ..Cell::default()
        }),
        Some(Material::Wood)
    );
}

#[test]
fn moving_bounds_clip_rejects_empty_sides_and_keeps_the_bore_open() {
    let target = panel();
    let edge = voxel_size();
    let pose = |x: f64, y: f64| Pose {
        center: DVec3::new(x + 0.5, y + 0.5, 0.5) * edge,
        orientation: Quat::IDENTITY,
    };
    let clip = moving_bounds::Clip::new(
        &target,
        moving_bounds::Region::whole(&target),
        pose(0., 40.),
        pose(0., 41.),
    )
    .unwrap();
    assert!(clip.contains(Vec3::ZERO));
    for x in [-7_f32, -5., -3., 4., 7.] {
        assert!(!clip.contains(Vec3::X * x * edge as f32));
    }
    let sweep = |x| {
        let start = pose(x, 7.);
        let end = pose(x, -2.);
        let probes = [(0, Vec3::ZERO)].into_iter();
        let expected = sampled_sweep::<false>(start, end, 1, probes.clone(), f64::INFINITY, |c| {
            target.local_material(c)
        });
        let hit = support_sweep(&target, start, end, 1, probes);
        let signature = |h: Contact| (h.node, h.hit.cell, h.normal, h.fraction, h.point);
        assert_eq!(hit.map(signature), expected.map(signature));
        hit
    };
    assert!(sweep(-4.).is_none());
    assert_eq!(sweep(-3.).unwrap().hit.cell, Cell { x: -3, y: 3, z: 0 });
    assert!(sweep(80.).is_none());
}

#[test]
fn moving_bounds_preserve_contact_time_centroid_and_cell_across_rewinds() {
    let a = panel();
    let b = panel();
    let mut sparse = b.clone();
    sparse.page_index = None;
    let meters = voxel_size();
    let center = DVec3::new(-30_001., 201., -70_913.);
    let mut hits = 0;
    let mut misses = 0;
    let mut flat = false;
    let mut rotating = false;
    for k in 0..24 {
        let shift = DVec3::new((k % 8) as f64 * 2.8, if k < 8 { 0. } else { 22. }, -2.) * meters;
        let spin = if k < 8 { 0. } else { 0.002 * (k * k) as f32 };
        let left = State {
            center: center + shift - DVec3::Z * 14. * meters,
            rotation: Quat::IDENTITY,
        };
        let right = State {
            center,
            rotation: Quat::IDENTITY,
        };
        let end_a = Pose {
            center: left.center + DVec3::Z * (21. * meters),
            orientation: Quat::from_rotation_x(spin),
        };
        let end_b = Pose {
            center: center - DVec3::Z * meters,
            orientation: Quat::from_rotation_z(-spin * 0.7),
        };
        let state = |p: Pose| State {
            center: p.center,
            rotation: p.orientation,
        };
        for fraction in [1., 0.31] {
            let to_a = state(rigid_rotation::interpolate(left.pose(), end_a, fraction));
            let to_b = state(rigid_rotation::interpolate(right.pose(), end_b, fraction));
            let expected = sweep_chords::<false>(&a, left, to_a, &sparse, right, to_b);
            let hit = sweep_to(&a, left, to_a, &b, right, to_b);
            assert_eq!(hit, expected, "pose {k}, fraction {fraction}");
            if let Some(h) = hit {
                hits += 1;
                flat |= h.samples > 1;
                rotating |= spin > 0.01;
            } else {
                misses += 1;
            }
        }
    }
    assert!(hits > 0 && misses > 0 && flat && rotating);
}
