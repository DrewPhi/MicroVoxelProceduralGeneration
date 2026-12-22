//! Independent rectangular-shell pressure quadrature. Keep every occupied
//! cell in the body and compare production loads with every exposed face.
use super::*;
use frontier_world::{tree_felling::DetachedVoxelBody, vegetation::PlantVoxel, Material};

fn prism(size: IVec3, material: Material) -> (FallingBody, Vec<Face>) {
    let edge = voxel_size() as f32;
    let center = (size - IVec3::ONE).as_vec3() * (edge * 0.5);
    let count = size.element_product();
    let mut voxels = Vec::new();
    let mut faces = Vec::new();
    for x in 0..size.x {
        for y in 0..size.y {
            for z in 0..size.z {
                let pos = IVec3::new(x, y, z);
                voxels.push(PlantVoxel {
                    cell: Cell {
                        x: x.into(),
                        y: y.into(),
                        z: z.into(),
                    },
                    material,
                    color: material.color(),
                });
                for axis in 0..3 {
                    for direction in [-1, 1] {
                        if !(0..size[axis]).contains(&(pos[axis] + direction)) {
                            let mut normal = Vec3::ZERO;
                            normal[axis] = direction as f32;
                            let projected = (count / size[axis]) as f32;
                            faces.push(Face {
                                normal,
                                arm: (pos.as_vec3() + 0.5 * normal) * edge - center,
                                area: edge * edge,
                                aspect: (projected.sqrt() / (4. * size[axis] as f32)).min(1.),
                            });
                        }
                    }
                }
            }
        }
    }
    let body = FallingBody::new(
        DetachedVoxelBody {
            pivot: Cell::default(),
            module: None,
            voxels,
        },
        Vec3::ZERO,
        7,
    );
    assert_eq!(body.center_local, center);
    (body, faces)
}

#[test]
fn compare_wet_faces_to_exhaustive_boxes() {
    for [x, y, z] in [
        [6, 2, 8],
        [12, 1, 12],
        [8, 8, 8],
        [16, 16, 16],
        [17, 17, 17],
        [21, 20, 20],
        [32, 2, 8],
    ] {
        let (body, exact) = prism(IVec3::new(x, y, z), Material::Stone);
        let sampled = body.exposed_faces();
        let mut reference_force = 0.;
        let mut delta_force = 0.;
        let mut reference_moment = 0.;
        let mut delta_moment = 0.;
        let mut missed = 0;
        let mut cases = 0;
        for angle in [0., 0.17, 0.65, std::f32::consts::FRAC_PI_2] {
            let pose = Quat::from_rotation_z(angle);
            for vz in [0., 14., 36.] {
                for spin in [0., 7.] {
                    for phase in [-0.05, 0., 0.06, 0.12] {
                        let velocity = Vec3::new(0., -4., vz);
                        let omega = Vec3::Y * spin;
                        let evaluate = |faces: &[Face]| {
                            pressure(faces, DVec3::ZERO, pose, velocity, omega, |p| {
                                phase - p.y as f32
                            })
                            .load
                        };
                        let a = evaluate(&exact);
                        let b = evaluate(&sampled);
                        assert!(b.force.is_finite() && b.moment.is_finite());
                        let power = b.force.dot(velocity) + b.moment.dot(omega);
                        assert!(power <= 0.01, "positive pressure work {power}");
                        cases += 1;
                        missed += usize::from(a.force.length() > 0.1 && b.force == Vec3::ZERO);
                        delta_force += a.force.distance(b.force);
                        reference_force += a.force.length();
                        delta_moment += a.moment.distance(b.moment);
                        reference_moment += a.moment.length();
                    }
                }
            }
        }
        let force_pct = 100. * delta_force / reference_force;
        let moment_pct = 100. * delta_moment / reference_moment;
        eprintln!("pressure oracle shape={x}x{y}x{z} cases={cases} faces={}/{} missed={missed} force_error_pct={force_pct:.4} moment_error_pct={moment_pct:.4}",sampled.len(),exact.len());
        if x * y * z <= 96 || crate::physics::enabled() {
            assert_eq!(sampled.len(), exact.len());
            assert_eq!(missed, 0);
            assert!(force_pct < 0.001 && moment_pct < 0.001);
        }
    }
}

#[test]
fn pressure_on_translation_is_independent_of_density_and_stops_on_exit() {
    for material in [Material::Wood, Material::Stone] {
        let (body, exact) = prism(IVec3::new(7, 1, 7), material);
        for speed in [0., 1., 9.] {
            let load = pressure(
                &exact,
                DVec3::ZERO,
                Quat::IDENTITY,
                Vec3::Y * speed,
                Vec3::ZERO,
                |p| -p.y as f32,
            )
            .load;
            assert_eq!(load.force, Vec3::ZERO);
            assert_eq!(load.moment, Vec3::ZERO);
        }
        let load = pressure(
            &body.exposed_faces(),
            DVec3::ZERO,
            Quat::IDENTITY,
            -Vec3::Y * 4.,
            Vec3::ZERO,
            |p| -p.y as f32,
        )
        .load;
        let area = 49. * (voxel_size() as f32).powi(2);
        let expected = area * crate::physics::WATER * (1. - 4. * voxel_size() as f32) * 16. * 0.4;
        assert!((load.force.y - expected).abs() < 0.001 * expected);
        assert!(load.moment.length() < 0.001);
    }
}

#[test]
#[ignore = "fixed 90 Hz high speed entry cost on a generated wet column"]
fn pressure_cost_by_body_size() {
    use frontier_world::{FbmParams, FbmRecipe, FbmTerrain};
    use std::time::Instant;
    let terrain = FbmTerrain::new(
        7,
        FbmParams {
            recipe: FbmRecipe::Eroded,
            ..Default::default()
        },
    )
    .unwrap()
    .with_native_detail();
    let world = World::from_fbm_terrain(terrain);
    let point = DVec3::new(-1., 0., -5500.);
    assert!(world.contains_water(Cell::from_meters((point - 0.01 * DVec3::Y).to_array())));
    for side in [4, 8, 16, 17] {
        let (mut body, _) = prism(IVec3::splat(side), Material::Stone);
        let mut samples = Vec::new();
        let mut peak = 0.;
        let mut steps = 0;
        for i in 0..101 {
            body.center = point + DVec3::Y * (0.023 * side as f64) + DVec3::X * (i as f64 / 100.);
            body.velocity = Vec3::new(23., -7., 0.);
            body.rotation = Quat::from_rotation_z(0.17);
            body.angular = Vec3::Y * 7.;
            body.immersion.hydro.clear();
            let now = Instant::now();
            let mut cache = DepthCache::new();
            steps = body.water_steps(&world, None);
            assert!(steps > 0);
            let dt = STEP / steps as f32;
            for _ in 0..steps {
                body.apply_pressure(&world, None, dt, &mut cache);
                body.center += body.velocity.as_dvec3() * f64::from(dt);
            }
            samples.push(now.elapsed().as_secs_f64() * 1000.);
            peak = f32::max(peak, body.immersion.hydro.reaction.length());
        }
        let first = samples.remove(0);
        samples.sort_by(f64::total_cmp);
        eprintln!("pressure cost cells={} faces={} steps={steps} first_ms={first:.4} p50_ms={:.4} p95_ms={:.4} peak_impulse={peak:.4}",
            side.pow(3),body.immersion.hydro.faces.as_ref().unwrap().len(),samples[49],samples[94]);
        if crate::physics::enabled() {
            assert!(peak > 0.);
        }
    }
}

#[test]
fn a_fast_rock_cannot_jump_an_isolated_sheet_between_steps() {
    if !crate::physics::enabled() {
        return;
    }
    let mut world = World::new(7);
    let c = Cell {
        x: -8,
        y: 1532,
        z: 29,
    };
    world.set_fluid_occupancy([(c, true)]);
    let (mut stone, _) = prism(IVec3::ONE, Material::Stone);
    let edge = voxel_size();
    stone.center = DVec3::from_array(c.center_m()) - DVec3::X * edge * 3.5;
    stone.velocity = Vec3::X * (edge as f32 * 64. / STEP);
    assert_eq!(stone.water_steps(&world, None), 32);
    let before = stone.kinetic_energy();
    stone.advance(&world, STEP);
    assert!(stone.immersion.hydro.reaction.x > 0.);
    assert!(stone.kinetic_energy() < before);
}

#[test]
fn off_center_entry_displaces_water_with_a_dry_centroid() {
    if !crate::physics::enabled() { return; }
    let c = Cell { x: -8, y: 1532, z: 29 };
    for placed in [false, true] {
        let mut world = World::new(7);
        if placed {
            world.set(c, Material::Water);
        } else {
            world.set_fluid_occupancy([(c, true)]);
        }
        let (mut board, _) = prism(IVec3::new(9, 1, 1), Material::Wood);
        board.center = DVec3::from_array(c.center_m()) + DVec3::X * (4. * voxel_size());
        board.velocity = Vec3::NEG_Y * 6.;
        assert!(board.water_steps(&world, None) > 0);
        board.apply_pressure(&world, None, STEP, &mut DepthCache::new());
        assert!(board.velocity.y > -6. && board.angular.z < 0.);
        if placed {
            world.set(c, Material::Air);
        } else {
            world.set_fluid_occupancy([(c, false)]);
        }
        assert_eq!(board.water_steps(&world, None), 0);
    }
}
