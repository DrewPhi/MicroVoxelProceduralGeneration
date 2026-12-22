//! Compare refracted-ray first interfaces with a CPU native-voxel DDA.
use super::*;
use crate::{mesh, Camera, Gpu};
use frontier_world::{raycast_cells, Cell, FbmParams, FbmRecipe};
use glam::{DVec3, Vec3};
use std::collections::HashMap;

const KERNEL: &str = r#"
@group(0) @binding(71) var<storage,read> optical_samples:array<vec4f>;
@group(0) @binding(72) var<storage,read_write> optical_first:array<vec2u>;
@compute @workgroup_size(32) fn test_optical_interface(@builtin(global_invocation_id) id:vec3u) {
    if id.x>=arrayLength(&optical_first) {return;}
    let start=optical_samples[2u*id.x];
    let ray=optical_samples[2u*id.x+1u];
    if start.w == -3. {
        let m=FlowView(vec4i(0),vec4u(16u,8u,0xffffffffu,0u));
        let v=flow_word(m,vec2u(start.xy));
        optical_first[id.x]=vec2u(0u,bitcast<u32>(f32(v)));
        return;
    }
    if start.w == -4. || start.w == -5. {
        let outer=WaterSegment(ray.w,vec3f(0.),WATER_LIMIT);
        let h=hull_optical(start.xyz,ray.xyz,ray.w,start.w == -5.,outer);
        optical_first[id.x]=vec2u(h.material,bitcast<u32>(h.distance));
        return;
    }
    if start.w == -2. {
        optical_first[id.x]=vec2u(select(7u,0u,dry_interior(start.xyz)),0u);
        return;
    }
    let hit=trace_water_segment(start.xyz,ray.xyz,ray.w,start.w!=0.);
    optical_first[id.x]=vec2u(hit.material,bitcast<u32>(hit.distance));
}
"#;

#[test]
#[ignore = "reads actual secondary-ray distances from the hardware GPU"]
fn river_and_excavated_water_interfaces_match_native_dda() {
    use wgpu::util::DeviceExt;
    let terrain = FbmTerrain::new(
        19,
        FbmParams {
            recipe: FbmRecipe::Eroded,
            ..Default::default()
        },
    )
    .unwrap()
    .with_native_detail();
    let mut world = World::from_fbm_terrain(terrain);
    let eye = DVec3::new(1851.59375, 149.09375, 3651.34375);
    let patch = Cell::from_meters(eye.to_array());
    let corner = Cell {
        x: patch.x & !127,
        y: patch.y + 880,
        z: patch.z & !127,
    };
    // A suspended, four-cell deep sheet interrupted by an air slit, with a
    // separate stone shelf above it. Dense rectangles exercise cached bounds.
    let mut edits = Vec::new();
    for z in 0..64 {
        for x in 0..64 {
            for y in 0..4 {
                if x != 33 || y != 2 {
                    edits.push((
                        Cell {
                            x: corner.x + x,
                            y: corner.y + y,
                            z: corner.z + z,
                        },
                        Material::Water,
                    ));
                }
            }
            edits.push((
                Cell {
                    x: corner.x + x,
                    y: corner.y + 13,
                    z: corner.z + z,
                },
                Material::Stone,
            ));
        }
    }
    world.replay_terrain_edits(edits);
    let camera = Camera {
        position: eye,
        yaw: 0.,
        pitch: 0.,
        roll: 0.,
        far: 320.,
        fov_y: 60.,
    };
    let settings = VisualSettings {
        native_lattice: true,
        native_detail: true,
        view_distance: 320.,
        msaa: 1,
        ..Default::default()
    };
    let mesh = mesh::Mesh {
        vertices: vec![],
        indices: vec![],
        origin: Cell::default(),
        exposed_native_faces: 0,
    };
    let instance = wgpu::Instance::new(&Default::default());
    let mut gpu =
        pollster::block_on(Gpu::new(&instance, None, None, &mesh, 1, false, false)).unwrap();
    gpu.configure_visuals(&world, &settings);
    gpu.init_rolling(&world, camera).unwrap();
    let rolling = gpu.rolling.as_ref().unwrap();
    let lattice = rolling.lattice.as_ref().unwrap();

    let mut samples = Vec::<[f32; 4]>::new();
    let mut expected = Vec::<(u32, f64)>::new();
    let mut counts = [0u32; 4]; // Dry/wet crossed with natural/edited.
    let mut column_cache = HashMap::new();
    let mut state = 0x1ac73099u32;
    let mut random = || {
        state = state.wrapping_mul(1664525).wrapping_add(1013904223);
        ((state >> 8) as f32) * (1. / 16777216.)
    };
    for index in 0..2048 {
        let fixture = index % 2 == 1;
        let point = if fixture {
            let origin = DVec3::from_array(corner.center_m());
            origin
                + DVec3::new(
                    f64::from(random() * 3.86),
                    f64::from(random() * 1.12 - 0.12),
                    f64::from(random() * 3.86),
                )
        } else {
            let x = eye.x + f64::from(random() * 118. - 55.);
            let z = eye.z + f64::from(random() * 64. - 30.);
            let c = Cell::from_meters([x, 0., z]);
            let col = world.column(c.x, c.z);
            DVec3::new(x, col.height_m() + f64::from(random() * 6. - 3.), z)
        };
        let relative = (point - eye).as_vec3();
        let start = eye + relative.as_dvec3();
        let origin_cell = Cell::from_meters(start.to_array());
        let first = world
            .column(origin_cell.x, origin_cell.z)
            .material(origin_cell.y);
        if !matches!(first, Material::Air | Material::Water) {
            continue;
        }
        let wet = first == Material::Water;
        counts[usize::from(fixture) * 2 + usize::from(wet)] += 1;
        let ray = Vec3::new(
            random() * 2. - 1.,
            random() * 1.6 - 0.79,
            random() * 2. - 1.,
        )
        .normalize();
        let limit = if wet {
            23.5
        } else if fixture {
            10.
        } else {
            96.
        };
        samples.push(relative.extend(f32::from(wet)).to_array());
        samples.push(ray.extend(limit).to_array());
        let hit = raycast_cells(
            start.to_array(),
            ray.as_dvec3().to_array(),
            f64::from(limit),
            |c| {
                let col = column_cache
                    .entry((c.x, c.z))
                    .or_insert_with(|| world.column(c.x, c.z));
                let mat = col.material(c.y);
                if (wet && mat != Material::Water) || (!wet && mat != Material::Air) {
                    Some(mat)
                } else {
                    None
                }
            },
        );
        expected.push(hit.map_or((15, f64::from(limit)), |hit| {
            (hit.material as u32, hit.distance)
        }));
    }
    assert!(counts.iter().all(|&n| n > 8), "{counts:?}");
    let rays = expected.len();
    lattice
        .boat
        .set(crate::rowboat::mask_probe(eye, &mut samples, &mut expected));
    lattice.prepare(&gpu.queue, camera, [8, 8], false, false);
    eprintln!("{} rotated compartment probes", expected.len() - rays);
    // Two block headers followed by the second block's 64 native cells.
    let mut words = vec![0u32,0,0,0,0,(6<<7)|64];
    words.extend(1..=64);
    for y in 0..8 {
        for x in 0..16 {
            samples.push([x as f32,y as f32,0.,-3.]);
            samples.push([0.;4]);
            expected.push((0, if x<8 {0.} else {f64::from(1+x-8+y*8)}));
        }
    }
    let flow = gpu.device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
        label:Some("sparse flow addresses"),
        contents:bytemuck::cast_slice(&words),
        usage:wgpu::BufferUsages::STORAGE,
    });
    let code=format!("const NATIVE_SHADING_FILTER:bool=false;\n{SOURCE}\nfn foreground_at(p:vec2u)->f32 {{return 1.;}}\n{}\n{}",
        native_lattice::SHADER,KERNEL);
    let shader = gpu
        .device
        .create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("actual optical DDA test"),
            source: wgpu::ShaderSource::Wgsl(code.into()),
        });
    let constants = HashMap::from([("LATTICE_DETAIL".to_owned(), 1.)]);
    let pipeline = gpu
        .device
        .create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some("secondary voxel first interface"),
            layout: None,
            module: &shader,
            entry_point: Some("test_optical_interface"),
            compilation_options: wgpu::PipelineCompilationOptions {
                constants: &constants,
                ..Default::default()
            },
            cache: None,
        });
    let input = gpu
        .device
        .create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("optical test rays"),
            contents: bytemuck::cast_slice(&samples),
            usage: wgpu::BufferUsages::STORAGE,
        });
    let size = expected.len() as u64 * 8;
    let output = gpu.device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("optical test hits"),
        size,
        usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
        mapped_at_creation: false,
    });
    let read = readback(&gpu.device, size);
    let mut bindings: Vec<_> = lattice
        .bindings()
        .into_iter()
        .filter(|b| matches!(b.binding, 32 | 33 | 34 | 35 | 40 | 50 | 59))
        .collect();
    for (binding, buf) in [(9, &rolling.native_view), (71, &input), (72, &output), (73, &flow)] {
        bindings.push(wgpu::BindGroupEntry {
            binding,
            resource: buf.as_entire_binding(),
        });
    }
    let bind = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("optical test scene"),
        layout: &pipeline.get_bind_group_layout(0),
        entries: &bindings,
    });
    for flags in [64u32, 192] {
        let offset = std::mem::offset_of!(NativeView, source) as u64 + 12;
        gpu.queue
            .write_buffer(&rolling.native_view, offset, bytemuck::bytes_of(&flags));
        let mut enc = gpu.device.create_command_encoder(&Default::default());
        {
            let mut pass = enc.begin_compute_pass(&Default::default());
            pass.set_pipeline(&pipeline);
            pass.set_bind_group(0, &bind, &[]);
            pass.dispatch_workgroups((expected.len() as u32).div_ceil(32), 1, 1);
        }
        enc.copy_buffer_to_buffer(&output, 0, &read, 0, size);
        gpu.queue.submit([enc.finish()]);
        let data = fetch(&gpu.device, &read).unwrap();
        let mut mismatches = 0;
        let mut worst = 0f64;
        let class = |m: u32| if matches!(m, 0 | 7 | 15) { m } else { 1 };
        for (i, (hit, &(material, distance))) in bytemuck::cast_slice::<u8, [u32; 2]>(&data)
            .iter()
            .zip(&expected)
            .enumerate()
        {
            let measured = f64::from(f32::from_bits(hit[1]));
            let error = (distance - measured).abs();
            let vessel=samples[2*i][3]<=-4.;
            let fail=if vessel { error>0.00005 || material!=hit[0] }
                else {error>0.0625 || class(material)!=class(hit[0])};
            if fail {
                if mismatches < 5 {
                    eprintln!(
                        "ray {i}: {:?} {:?}: CPU {material} {distance}, GPU {} {measured}",
                        samples[2 * i],
                        samples[2 * i + 1],
                        hit[0]
                    );
                }
                mismatches += 1;
            }
            worst = worst.max(error);
        }
        eprintln!("optical flags {flags}, cases {counts:?}, rays {}, mismatches {mismatches}, max {worst:.6} m",rays);
        assert_eq!(mismatches, 0);
    }
}

#[test]
#[ignore = "compares live displaced water against hardware primary and transmitted rays"]
fn displaced_voxels_match_both_gpu_interfaces() {
    compare_displaced(false,1);
}

#[test]
#[ignore = "requires Vulkan hardware and a native terrain window"]
fn ocean_gpu_matches_occupancy_and_six_km_phases() {
    compare_displaced(true,1);
}

#[test]
#[ignore = "paired wake occupancy on the native GPU"]
fn two_separated_wakes_match_cpu_interfaces() {
    assert!(crate::physics::enabled());
    compare_displaced(true,2);
}

#[test]
#[ignore = "highest packed wake slot on the native GPU"]
fn four_separated_wakes_match_cpu_interfaces() {
    assert!(crate::physics::enabled());
    compare_displaced(true,4);
}

fn compare_displaced(ocean: bool,regions:usize) {
    use wgpu::util::DeviceExt;

    let terrain = FbmTerrain::new(
        if ocean { 7 } else { 83 },
        FbmParams {
            recipe: FbmRecipe::Eroded,
            ..Default::default()
        },
    )
    .unwrap()
    .with_native_detail();
    let world = World::from_fbm_terrain(terrain);
    let x = if ocean { 0. } else { -11004. };
    let z = if ocean { -5500. } else { -28155.93 };
    let cell = Cell::from_meters([x, 0., z]);
    let head = world
        .column(cell.x, cell.z)
        .terrain_column()
        .unwrap()
        .visible_top;
    let edge = frontier_world::voxel_size();
    let p = DVec3::new(x, head as f64 * edge, z);
    let eye = p + DVec3::new(if regions>1 {10.375} else {0.375}, 2.5, 0.375);
    let mut camera = Camera {
        position: eye,
        far: 300.,
        ..Camera::fixture()
    };
    camera.set_explicit_pose(Some(eye.to_array()), Some(p.to_array()));
    let mut water = crate::voxel_waves::Surface::default();
    if ocean {
        water.observe(&world);
        water.ocean.advance(eye, 7, 3., |_| glam::Vec2::new(17., 8.));
    }
    water.contact(&world, p, p.y, 0.85, 0.22);
    for _ in 0..300 {
        water.observe(&world);
        if water.fits(p) {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(4));
    }
    for _ in 0..22 {
        water.advance(1. / 60.);
    }
    if regions>1 {
        if regions==4 {
            for offset in [-DVec3::X, DVec3::Z] {
                water.contact(&world,p+offset*10.,p.y,0.85,0.22);
            }
        }
        water.contact(&world,p+DVec3::X*10.,p.y,0.85,0.22);
        water.finish_replay_patch(&world);
        for _ in 0..22 {water.advance(1./60.);}
        assert_eq!(water.regions().count(),regions);
    }
    let (_, bounds, offsets) = water.regions().last().unwrap().frame().expect("the impulse must move visible water");
    let mesh = mesh::Mesh {
        vertices: vec![],
        indices: vec![],
        origin: Cell::default(),
        exposed_native_faces: 0,
    };
    let settings = VisualSettings {
        native_lattice: true,
        native_detail: true,
        view_distance: 300.,
        msaa: 1,
        ..Default::default()
    };
    let instance = wgpu::Instance::new(&Default::default());
    let mut gpu =
        pollster::block_on(Gpu::new(&instance, None, None, &mesh, 1, false, false)).unwrap();
    gpu.configure_visuals(&world, &settings);
    gpu.init_rolling(&world, camera).unwrap();
    let rolling = gpu.rolling.as_ref().unwrap();
    let lattice = rolling.lattice.as_ref().unwrap();
    lattice.ocean.set(water.ocean.field);
    lattice.update_voxel_water(&gpu.queue, Some(&water));
    lattice.prepare(&gpu.queue, camera, [8, 8], false, false);
    gpu.queue.write_buffer(
        &rolling.native_view,
        std::mem::offset_of!(NativeView, source) as u64 + 12,
        bytemuck::bytes_of(&192_u32),
    );
    let mut rays = Vec::<[f32; 4]>::new();
    let mut expected = Vec::<(u32, f64)>::new();
    for (i, &delta) in offsets
        .iter()
        .enumerate()
        .filter(|&(i, v)| i % 3 == 0 && *v != 0)
    {
        let cx = bounds.origin[0] + (i % crate::voxel_waves::SIDE) as i64;
        let cz = bounds.origin[1] + (i / crate::voxel_waves::SIDE) as i64;
        let col = world.column(cx, cz);
        let top = col.terrain_column().unwrap().visible_top;
        let delta = i32::from(delta) + water.ocean.field.delta(cx, cz, top - col.ground_height_cells());
        let center = DVec3::new(
            (cx as f64 + 0.5) * edge,
            (top + i64::from(delta)) as f64 * edge,
            (cz as f64 + 0.5) * edge,
        );
        if col.material(top - 4) != Material::Water {
            continue;
        }
        // Also check a descending transmitted ray just below the crest.
        // It may emerge through a nearby voxel side or stay fully underwater.
        for mode in 0..if ocean { 3 } else { 2 } {
            let wet = mode != 0;
            let start = match mode {
                2 => center - DVec3::Y * 0.018,
                1 => center - DVec3::Y * 0.088,
                _ => eye,
            };
            let d = if mode == 2 {
                Vec3::new(0.71, -1., 0.12).normalize()
            } else if wet {
                Vec3::new(0.11, 1., -0.14).normalize()
            } else {
                (center - start).as_vec3().normalize()
            };
            let relative = (start - eye).as_vec3();
            let start = eye + relative.as_dvec3();
            rays.push(relative.extend(f32::from(wet)).to_array());
            let limit = if mode == 2 { 0.75 } else { 9. };
            rays.push(d.extend(limit).to_array());
            let hit = raycast_cells(start.to_array(), d.as_dvec3().to_array(), f64::from(limit), |cell| {
                let m = water.occupancy(cell).map_or_else(
                    || world.material(cell),
                    |w| if w { Material::Water } else { Material::Air },
                );
                ((!wet && m != Material::Air) || (wet && m != Material::Water)).then_some(m)
            });
            if let Some(hit) = hit {
                expected.push((hit.material as u32, hit.distance));
            } else {
                assert_eq!(mode, 2);
                expected.push((15, f64::from(limit))); // WATER_LIMIT
            }
        }
    }
    assert!(expected.len() >= 16);
    if ocean {
        // Travel well beyond the local interaction volume. These hit the
        // unedited deep ocean from above at a variety of grazing angles.
        for i in 0..96 {
            let angle = i as f32 * 2.399963;
            let d = Vec3::new(angle.cos(), -0.015-0.002*(i%37) as f32, angle.sin()).normalize();
            rays.push([0.;4]);
            rays.push(d.extend(240.).to_array());
            let hit = raycast_cells(eye.to_array(), d.as_dvec3().to_array(), 240., |cell| {
                if cell.y > i64::from(water.ocean.field.limit())+8 {return None;}
                water.is_water(&world,cell).then_some(Material::Water)
            }).unwrap();
            expected.push((hit.material as u32,hit.distance));
        }
        // Exercise shallows, exposed sand and a dry edge over the same
        // phase range, far enough from the impulse to exclude its offsets.
        if crate::ocean::coastal() {
            for i in -6000i64..=6000 {
                let (x, z) = (i * 16, cell.z + 512);
                let bed = (i.rem_euclid(44) - 30) as i32;
                let u = i.rem_euclid(128) as i32;
                let support = (4 * (255 - 2 * u)).min(256);
                rays.push([x as f32, z as f32, bed as f32, 3.]);
                rays.push([u as f32, 0., 0., 0.]);
                let top = water.ocean.field.coast_head(x, z, bed, support, 0);
                expected.push((top as u32, 0.));
            }
        }
        for i in -6000..=6000 {
            let x = i * 16;
            let z = cell.z;
            rays.push([x as f32, z as f32, 0., 2.]);
            rays.push([0.; 4]);
            expected.push((water.ocean.field.delta(x,z,1000) as u32, 0.));
        }
    }
    let shader=gpu.device.create_shader_module(wgpu::ShaderModuleDescriptor{
        label:Some("live water primary and secondary ray comparison"),
        source:wgpu::ShaderSource::Wgsl(format!(
            "const NATIVE_SHADING_FILTER:bool=false;\n{SOURCE}\nfn foreground_at(p:vec2u)->f32 {{return 1.;}}\n{}\n{}",
            native_lattice::SHADER,r#"
@group(0) @binding(71) var<storage,read> inputs:array<vec4f>;
@group(0) @binding(72) var<storage,read_write> results:array<vec2u>;
@compute @workgroup_size(32) fn compare(@builtin(global_invocation_id) id:vec3u) {
    if id.x>=arrayLength(&results) {return;}
    let p=inputs[2u*id.x];
    let ray=inputs[2u*id.x+1u];
    if p.w==3. {
        let tags=vec4i(1<<30,0,1<<30,0);
        let cell=vec2i(p.xy)-lattice_view.origin.xy;
        let h=water_top(cell,i32(p.z),0,vec2i(ray.xy),vec4i(0),tags);
        results[id.x]=vec2u(u32(h),0u);
    } else if p.w==2. {
        results[id.x]=vec2u(u32(ocean_delta(vec2i(p.xy),1000)),0u);
    } else if p.w!=0. {
        let hit=trace_water_segment(p.xyz,ray.xyz,ray.w,true);
        results[id.x]=vec2u(hit.material,bitcast<u32>(hit.distance));
    } else {
        let hit=lattice_trace(ray.xyz,.025,ray.w,false);
        results[id.x]=vec2u(hit.material,bitcast<u32>(hit.t));
    }
}
"#).into()),
    });
    let constants = HashMap::from([("LATTICE_DETAIL".to_owned(), 1.)]);
    let pipeline = gpu
        .device
        .create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some("compare water interfaces"),
            layout: None,
            module: &shader,
            entry_point: Some("compare"),
            compilation_options: wgpu::PipelineCompilationOptions {
                constants: &constants,
                ..Default::default()
            },
            cache: None,
        });
    let input = gpu
        .device
        .create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("comparison rays"),
            contents: bytemuck::cast_slice(&rays),
            usage: wgpu::BufferUsages::STORAGE,
        });
    let bytes = expected.len() as u64 * 8;
    let output = gpu.device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("comparison hits"),
        size: bytes,
        usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
        mapped_at_creation: false,
    });
    let dest = readback(&gpu.device, bytes);
    let mut bindings: Vec<_> = lattice
        .bindings()
        .into_iter()
        .filter(|b| matches!(b.binding, 32 | 33 | 34 | 35 | 40 | 50 | 59 | 73))
        .collect();
    for (binding, buffer) in [(9, &rolling.native_view), (71, &input), (72, &output)] {
        bindings.push(wgpu::BindGroupEntry {
            binding,
            resource: buffer.as_entire_binding(),
        });
    }
    let bind = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("displaced water test bindings"),
        layout: &pipeline.get_bind_group_layout(0),
        entries: &bindings,
    });
    let mut encoder = gpu.device.create_command_encoder(&Default::default());
    {
        let mut pass = encoder.begin_compute_pass(&Default::default());
        pass.set_pipeline(&pipeline);
        pass.set_bind_group(0, &bind, &[]);
        pass.dispatch_workgroups((expected.len() as u32).div_ceil(32), 1, 1);
    }
    encoder.copy_buffer_to_buffer(&output, 0, &dest, 0, bytes);
    gpu.queue.submit([encoder.finish()]);
    let data = fetch(&gpu.device, &dest).unwrap();
    let mut maximum = 0f64;
    for (i, (actual, (m, d))) in bytemuck::cast_slice::<u8, [u32; 2]>(&data)
        .iter()
        .zip(&expected)
        .enumerate()
    {
        let error = (f64::from(f32::from_bits(actual[1])) - d).abs();
        maximum = maximum.max(error);
        assert_eq!(actual[0], *m, "ray {i} has the wrong material");
        assert!(error < 0.002, "ray {i} native depth error {error}m");
    }
    eprintln!(
        "{} water comparisons (rays and any direct height samples), maximum ray error {:.3} mm",
        expected.len(),
        maximum * 1000.
    );
}
