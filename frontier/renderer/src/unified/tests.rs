use super::*;
use frontier_world::{Cell, Material, World};
use scene::Volume;

fn verify(frame: &Frame) {
    for (i, p) in frame.pixels.iter().enumerate() {
        assert!(
            (p.area - 1.).abs() < 2e-11,
            "pixel {i}, coverage {}",
            p.area
        );
    }
}

#[test]
fn projected_cube_is_continuous_across_pixel_and_cell_widths() {
    let volume = Volume::new(9, 3, |p| {
        (p.x == 4 && p.z == 4 && p.y == 1).then_some(DVec3::ZERO)
    });
    let scene = Scene::build(&volume, None, true);
    for n in 0..=100 {
        let width = 0.5 + n as f64 / 20.;
        let cam = Camera::new(DVec3::new(4.5, 2. + 10. * width, 4.5), 0., 90., 0., 10.);
        let frame = Frame::render(&scene, cam, [1, 1], 1, 1);
        verify(&frame);
        let sky = 1. - (1. / width.powi(2)).min(1.);
        assert!((frame.pixels[0].rgb - SKY * sky).length() < 2e-12);
    }
}

#[test]
fn real_edit_reveals_background_through_aligned_and_opposed_screens() {
    let mut world = World::empty(17);
    let cam = Camera::new(DVec3::new(4., 16., 4.), 0., 90., 0., 4.);
    for (state, visible) in [(0, 0.5), (1, 0.), (2, 0.5), (3, 1.)] {
        for x in 0..8 {
            for z in 0..8 {
                for y in [2, 5] {
                    let solid = if y == 5 {
                        x < 4 && state < 2
                    } else {
                        state != 3 && (x < 4) == (state == 0)
                    };
                    world.set(
                        Cell { x, y, z },
                        if solid {
                            Material::Stone
                        } else {
                            Material::Air
                        },
                    );
                }
            }
        }
        let src = Volume::world(&world, glam::IVec3::ZERO, 8, 8);
        let scene = Scene::build(&src, None, true);
        let frame = Frame::render(&scene, cam, [1, 1], 1, 1);
        verify(&frame);
        let stone = DVec3::from(Material::Stone.color().map(f64::from)).powf(2.2);
        assert!((frame.pixels[0].rgb - stone.lerp(SKY, visible)).length() < 1e-12);
    }
}

#[test]
fn oblique_holes_and_wires_agree_with_point_walks_and_retiling() {
    let volume = Volume::new(24, 9, |p| {
        if p.y == 0 {
            Some(DVec3::Y)
        } else if (p.y == 6 && p.z % 4 == 0) || (p.y == 3 && p.x % 3 == 0) {
            Some(DVec3::X)
        } else if p.x == 12 && p.z % 2 == 1 {
            Some(DVec3::Z)
        } else {
            None
        }
    });
    let sun = Some(DVec3::new(-1., 1., 0.32).normalize());
    let a = Scene::build(&volume, sun, false);
    let b = Scene::build(&volume, sun, true);
    for (yaw, down, roll) in [
        (45., 85., 0.),
        (-34., 66., 17.),
        (132., 71., -32.),
        (250., 78., 75.),
    ] {
        let mut cam = Camera::new(DVec3::new(12., 26., 12.), yaw, down, roll, 32.);
        let center = cam.at(DVec2::ZERO, 5.);
        cam.eye += DVec3::new(12. - center.x, 0., 12. - center.z);
        let one = Frame::render(&a, cam, [5, 4], 1, 1);
        let tiled = Frame::render(&b, cam, [5, 4], 4, 2);
        verify(&one);
        verify(&tiled);
        for (i, p) in one.pixels.iter().enumerate() {
            assert!((tiled.pixels[i].rgb - p.rgb).length() < 1e-11);
            let xy = DVec2::new((i % 5) as f64 - 2.5, (i / 5) as f64 - 2.);
            let mut avg = DVec3::ZERO;
            const N: usize = 64;
            for j in 0..N * N {
                let uv = xy + (DVec2::new((j % N) as f64, (j / N) as f64) + 0.5) / N as f64;
                avg += volume
                    .walk(cam.eye, cam.ray(uv))
                    .map_or(SKY, |(v, n, c)| volume.shade(v, n, c, sun));
            }
            avg /= (N * N) as f64;
            assert!(
                (avg - p.rgb).abs().max_element() < 0.014,
                "pixel {i}, {avg} vs {}",
                p.rgb
            );
        }
    }
}

#[test]
fn clipped_polygon_grows_past_inline_storage() {
    let mut p = Poly::rect(DVec2::splat(-2.), DVec2::splat(2.));
    let mut total = 0.;
    for j in 0..24 {
        let a = j as f64 * std::f64::consts::TAU / 24.;
        if let Some(q) = p.take_negative(DVec3::new(a.cos(), a.sin(), 1.)) {
            total += q.area();
        }
    }
    assert_eq!(p.points().len(), 24);
    assert!((p.area() + total - 16.).abs() < 1e-12);
}

#[test]
fn overhead_is_bit_exact_across_irregular_splits_and_edits() {
    use overhead::{Table, LIGHT, UNIT};
    for cut in [false, true] {
        let vol = Volume::new(16, 5, |p| {
            if p.y == 3 && (p.x + p.z) % 3 == 0 && !(cut && p.x == 7) {
                Some(DVec3::X)
            } else if p.y == 1 {
                Some(DVec3::Y * 0.5)
            } else {
                None
            }
        });
        let table = Table::new(&Scene::build(&vol, None, true));
        for i in 0..129u64 {
            let x = i * 59;
            let z = i * 31;
            let hi = 16 * UNIT - i * 23;
            let end = 16 * UNIT - i;
            let mid = x + 1 + i * 9;
            let mut expected = [0u64; 3];
            for a in 0..16u64 {
                for b in 0..16u64 {
                    let w = hi.min((a + 1) * UNIT).saturating_sub(x.max(a * UNIT));
                    let h = end.min((b + 1) * UNIT).saturating_sub(z.max(b * UNIT));
                    if (a + b) % 3 == 0 && !(cut && a == 7) {
                        expected[0] += w * h * LIGHT;
                    } else {
                        expected[1] += w * h * (LIGHT / 2);
                    }
                }
            }
            let left = table.sum(x, z, mid, end);
            let right = table.sum(mid, z, hi, end);
            assert_eq!(table.sum(x, z, hi, end), expected);
            assert_eq!(
                std::array::from_fn::<_, 3, _>(|k| left[k] + right[k]),
                expected
            );
        }
    }
}

#[test]
fn repeated_splits_preserve_flat_projection_and_its_shadow_after_a_cut() {
    use glam::IVec3;
    use overhead::{Table, UNIT};
    // Uniform plate with multiple pigments, one voxel at a time. A vertical
    // perspective view of this single plane maps each pixel to a rectangle.
    let volume = Volume::new(32, 3, |p| {
        (p.y == 1).then(|| {
            if (p.x + 7 * p.z) % 5 < 2 {
                DVec3::Y
            } else {
                DVec3::X
            }
        })
    });
    let scene = Scene::build(&volume, None, true);
    let table = Table::new(&scene);
    for width in [UNIT / 2, UNIT, 2 * UNIT, 3 * UNIT, UNIT * 9 / 2] {
        let cam = Camera::new(
            DVec3::new(16., 2. + 8. * width as f64 / UNIT as f64, 16.),
            0.,
            90.,
            0.,
            8.,
        );
        let f = Frame::render(&scene, cam, [6, 6], 3, 2);
        verify(&f);
        for (i, p) in f.pixels.iter().enumerate() {
            let x = 16 * UNIT + 2 * width - (i % 6) as u64 * width;
            let z = 16 * UNIT + 2 * width - (i / 6) as u64 * width;
            assert!(
                (p.rgb - table.mean(x, z, x + width, z + width))
                    .abs()
                    .max_element()
                    < 1e-11
            );
        }
    }
    let mut world = World::empty(7);
    world.set(Cell { x: 3, y: 1, z: 3 }, Material::Stone);
    let blocker = Cell { x: 5, y: 4, z: 3 };
    let sun = Some(DVec3::new(0.8, 1., 0.).normalize());
    let sample = |w: &World| {
        let v = Volume::world(w, IVec3::ZERO, 10, 7);
        let scene = Scene::build(&v, sun, true);
        scene.palette[scene.column(3, 3)[0].lit as usize][2]
    };
    let before = sample(&world);
    world.set(blocker, Material::Wood);
    assert!(sample(&world).x < before.x);
    world.set(blocker, Material::Air);
    assert_eq!(sample(&world), before);
}

#[test]
fn analytic_shader_is_valid() {
    let source = concat!(include_str!("visibility.wgsl"), include_str!("sweep.wgsl"));
    let module = naga::front::wgsl::parse_str(source)
        .unwrap_or_else(|e| panic!("{}", e.emit_to_string(source)));
    naga::valid::Validator::new(
        naga::valid::ValidationFlags::all(),
        naga::valid::Capabilities::empty(),
    )
    .validate(&module)
    .unwrap();
}

#[test]
fn buried_cells_keep_occupancy_and_a_reopened_tunnel_keeps_its_colour() {
    use glam::IVec3;
    for open in [false, true] {
        let src = Volume::new(32, 16, |p| {
            // A shaft intersects the roof of a horizontal cavity.
            if p.y >= 14
                || (p.y > 3 && p.y < 8 && p.x > 4 && p.x < 28 && (13..19).contains(&p.z))
                || (open && p.y >= 8 && (14..18).contains(&p.x) && (14..18).contains(&p.z))
            {
                None
            } else if p.y == 3 {
                Some(DVec3::X)
            } else {
                Some(DVec3::Y)
            }
        });
        let fused = Scene::build(&src, None, true);
        let exact = Scene::build(&src, None, false);
        for z in 0..32 {
            for x in 0..32 {
                for y in 0..16 {
                    let count = fused
                        .column(x, z)
                        .iter()
                        .filter(|r| r.lo <= y && r.top > y)
                        .count();
                    assert_eq!(count, usize::from(src.get(IVec3::new(x, y, z)).is_some()));
                }
            }
        }
        for k in 0..12 {
            let cam = Camera::new(
                DVec3::new(16., 65., 16.),
                k as f64 * 30.,
                90.,
                k as f64 * 7.,
                50.,
            );
            let f = Frame::render(&fused, cam, [13, 13], 5, 3);
            let slow = Frame::render(&exact, cam, [13, 13], 1, 1);
            verify(&f);
            for (a, b) in f.pixels.iter().zip(&slow.pixels) {
                assert!((a.rgb - b.rgb).abs().max_element() < 1e-11);
            }
            let centre = f.pixels[84].rgb;
            assert!((centre - if open { DVec3::X } else { DVec3::Y }).length() < 1e-10);
        }
    }
}

#[test]
fn translating_over_an_opening_replays_both_sides_of_moving_edges() {
    for open in [false, true] {
        let src = Volume::new(32, 12, |p| {
            if p.y == 2 {
                Some(DVec3::X)
            } else if p.y == 9 && !(open && (14..18).contains(&p.z)) {
                Some(DVec3::Y)
            } else {
                None
            }
        });
        let scene = Scene::build(&src, None, true);
        let cam = Camera::new(DVec3::new(15.2, 46., 12.1), 42., 84., 17., 48.);
        let shift = DVec3::new(-0.4, 1.7, 1.1);
        assert!(sweep::Cache::new(&scene, cam, DVec3::X * 40., 7).is_none());
        assert!(sweep::Cache::new(&scene, cam, -DVec3::Y * 40., 7).is_none());
        let cache = sweep::Cache::new(&scene, cam, shift, 7).unwrap();
        for i in 0..=16 {
            let t = i as f64 / 16.;
            let direct = Frame::render(&scene, cache.pose(t), [7, 7], 2, 1);
            let replay = cache.frame(t, 2);
            verify(&replay);
            for (a, b) in direct.pixels.iter().zip(&replay.pixels) {
                assert!((a.rgb - b.rgb).abs().max_element() < 1e-11);
            }
        }
    }
}
