//! Reproducible CPU workloads for large native structures and rapid rotation.
use super::*;
use std::time::Instant;

fn stats(mut times: Vec<f64>) -> [f64; 3] {
    times.sort_by(f64::total_cmp);
    [
        times[times.len() / 2],
        times[times.len() * 95 / 100],
        *times.last().unwrap(),
    ]
}

#[test]
fn upload_shares_only_byte_identical_native_blocks() {
    let mut source = Grids::default();
    for i in 0..8 {
        let base = IVec3::new(i * 16, 0, 0);
        source.reserve_block(
            pickaxe::Pose {
                position: Vec3::ZERO,
                rotation: Quat::IDENTITY,
            },
            0.0625,
            base,
            base + IVec3::splat(15),
        );
    }
    source.cells.fill(0x03637781);
    source.cells[4097] = 0;
    source.cells[3 * 4096 + 1] = 0x03637782;
    let packed = source.shared_blocks().unwrap();
    assert_eq!(packed.cells.len(), 3 * 4096);
    for x in 0..128 {
        for y in 0..16 {
            for z in 0..16 {
                let p = IVec3::new(x, y, z);
                let i = x as usize / 16;
                assert_eq!(
                    source.grid[i].sample(p, &source.cells),
                    packed.grid[i].sample(p, &packed.cells)
                );
            }
        }
    }
}

#[test]
#[ignore = "large native arch, packing, fall and real terrain contacts"]
fn giant_arch_mass_properties_and_native_contacts() {
    use frontier_world::{FbmParams, FbmRecipe, FbmTerrain};
    let terrain = FbmTerrain::new(
        5000165341421166568,
        FbmParams {
            recipe: FbmRecipe::Eroded,
            ..Default::default()
        },
    )
    .unwrap()
    .with_native_detail();
    let export = std::env::var_os("FRONTIER_EXPORT_ARCH_FIXTURE");
    let terrain = if export.is_some() {terrain.with_physical_waterfalls()} else {terrain};
    let site = Cell::from_meters([-5997.84375, 680.9875, 31288.28125]);
    let rock = terrain
        .natural_rocks_in_columns([site.x, site.z], [site.x + 1, site.z + 1])
        .into_iter()
        .find(|r| r.kind() == frontier_world::rock_formation::NaturalRockKind::Arch)
        .unwrap();
    let (lo, hi) = rock.overlay_columns();
    let mut ground = HashMap::new();
    for z in lo[1] - 1..=hi[1] {
        for x in lo[0] - 1..=hi[0] {
            ground.insert((x, z), terrain.column_cells(x, z).ground_top);
        }
    }
    let mut cuts = HashSet::new();
    let mut count = 0;
    for z in lo[1]..hi[1] {
        for x in lo[0]..hi[0] {
            let Some((r, Material::Stone)) = rock.run(x, z) else {
                continue;
            };
            let bottom = r.start.max(ground[&(x, z)]);
            if bottom >= r.end {
                continue;
            }
            count += (r.end - bottom) as usize;
            if bottom == ground[&(x, z)] {
                cuts.insert(Cell {
                    x,
                    y: bottom - 1,
                    z,
                });
            }
            for (a, b) in [(x - 1, z), (x + 1, z), (x, z - 1), (x, z + 1)] {
                cuts.extend((bottom..r.end.min(ground[&(a, b)])).map(|y| Cell { x: a, y, z: b }));
            }
        }
    }
    let mut world = World::from_fbm_terrain(terrain)
        .with_vegetation()
        .with_module_flora(true);
    let last = *cuts.iter().min_by_key(|p| (p.y, p.x, p.z)).unwrap();
    cuts.remove(&last);
    let mut cuts: Vec<_> = cuts.into_iter().collect();
    cuts.sort_unstable();
    world.set_batch(cuts.iter().map(|&p| (p, Material::Air)));
    assert!(world.detach_unsupported_voxels(&cuts).is_empty());
    world.set(last, Material::Air);
    let t = Instant::now();
    let (mut groups, plants) = world.detach_packed(&[last]);
    assert!(plants.is_empty());
    let extraction = t.elapsed().as_secs_f64() * 1000.;
    assert_eq!(groups.len(), 1);
    assert_eq!(groups[0].len(), count);
    assert!(count > 700_000);
    let t = Instant::now();
    let mut b = FallingBody::from_runs(groups.pop().unwrap(), Vec3::ZERO);
    let prepare = t.elapsed().as_secs_f64() * 1000.;
    let packed = b.upload.as_deref().unwrap_or(&b.grids);
    assert_eq!(packed.grid.len(), b.grids.grid.len());
    for (a, z) in b.grids.grid.iter().zip(&packed.grid) {
        let (lo, [sx, sy, sz, i]) = a.block();
        let (other, [x, y, z, j]) = z.block();
        assert_eq!((lo, sx, sy, sz), (other, x, y, z));
        let n = (sx * sy * sz) as usize;
        assert_eq!(
            &b.grids.cells[i as usize..][..n],
            &packed.cells[j as usize..][..n]
        );
    }
    eprintln!(
        "Exact GPU brick words {} -> {}. Total upload {} bytes",
        b.grids.cells.len(),
        packed.cells.len(),
        packed.cells.len() * 4 + packed.grid.len() * size_of::<crate::pickaxe_demo::Grid>()
    );
    // Give the exposed stone room to rotate and return to its excavated native seat.
    let origin = b.center;
    b.center.y += 2.;
    b.angular = Vec3::new(0.24, -0.17, 0.13);
    if let Some(path)=export {
        let path=std::path::Path::new(&path);
        assert!(!path.exists());
        eprintln!("arch release origin {:?}, radius {} m",origin,b.radius);
        let mut mining=crate::mining::Mining::new(true);
        mining.detached.push(b);
        let mut water=crate::play_water::Interactions::default();
        crate::mining::session::save(path,&mut world,&mut mining,&mut water).unwrap();
        b=mining.detached.pop().unwrap();
    }
    let mut time = Vec::new();
    for _ in 0..1800 {
        let t = Instant::now();
        b.advance(&world, STEP);
        time.push(t.elapsed().as_secs_f64() * 1000.);
        assert!(b.center.is_finite() && b.angular.is_finite() && b.rotation.is_normalized());
        if b.resting {
            break;
        }
    }
    let ticks = time.len();
    let timing = stats(time);
    eprintln!("arch cells {count}, bricks {}, packed bytes {}, probes {}, extraction {extraction:.3} ms, preparation {prepare:.3} ms, {ticks} fixed steps p50/p95/max {timing:.4?} ms, relative COM shift {:?}, anchors {:?}",b.grids.grid.len(), b.grids.cells.len()*4+b.grids.grid.len()*size_of::<crate::pickaxe_demo::Grid>(), b.probes.len(),b.center-origin,b.anchors);
    assert!(b.resting);
    assert!((b.center.y - origin.y) < 1.8);
    assert!(b
        .anchors
        .iter()
        .all(|a| world.blocking_material(a.cell).is_blocking()));
    let rest = b.world_pose();
    for _ in 0..120 {
        b.advance(&world, STEP);
    }
    assert_eq!(rest, b.world_pose());
}

// Use the occupied paint/geometry of actual native airframe parts to exercise
// the general body solver. Live aircraft retain their separate structural solver.
#[test]
#[ignore = "multiple occupied airframe parts in the generic native rigid-body solver"]
fn native_airframe_parts_rotate_and_settle_far_from_origin() {
    use crate::aircraft_model::{self, ModelKind};
    let mut world = World::new(7);
    let far = Cell::from_meters([1_000_000_000., 68., -1_000_000_000.]);
    let parts = aircraft_model::solid_parts_for(ModelKind::Skyhawk);
    let mut bodies = Vec::new();
    let mut count = 0;
    let start = Instant::now();
    for (i, part) in parts.iter().enumerate().filter(|(_, p)| !p.is_empty()) {
        // Each part starts in its own 6m-wide lane with up to 4m vertical
        // spacing. Adjacent groups can meet during descent.
        let x = far.x + (i % 6) as i64 * 96;
        let z = far.z + (i / 6) as i64 * 96;
        let pivot = Cell {
            x,
            y: far.y + 70 + (i % 3) as i64 * 20,
            z,
        };
        let voxels: Vec<_> = part
            .iter()
            .map(|(p, &color)| PlantVoxel {
                cell: Cell {
                    x: x + i64::from(p.x),
                    y: pivot.y + i64::from(p.y),
                    z: z + i64::from(p.z),
                },
                material: Material::Stone,
                color,
            })
            .collect();
        count += voxels.len();
        let mut b = FallingBody::new(
            DetachedVoxelBody {
                pivot,
                module: None,
                voxels,
            },
            Vec3::ZERO,
            7,
        );
        b.rotation = Quat::from_euler(glam::EulerRot::XYZ, 0.12 * i as f32, 0.17, -0.09);
        b.angular = Vec3::new(0.2 + 0.013 * i as f32, -0.45, 0.36);
        bodies.push(b);
    }
    let prepare = start.elapsed().as_secs_f64() * 1000.;
    let mut floor = HashSet::new();
    for b in &bodies {
        let at = Cell::from_meters(b.center.to_array());
        let reach = ((b.radius + 2.) / voxel_size() as f32).ceil() as i64;
        for z in at.z - reach..=at.z + reach {
            for x in at.x - reach..=at.x + reach {
                floor.insert(Cell { x, y: far.y, z });
            }
        }
    }
    world.set_batch(floor.into_iter().map(|c| (c, Material::Stone)));
    let mut scene = contacts::SettledBodies::default();
    let mut time = Vec::new();
    for _ in 0..2400 {
        let t = Instant::now();
        scene.advance(&mut bodies, &world, STEP);
        time.push(t.elapsed().as_secs_f64() * 1000.);
        assert!(bodies
            .iter()
            .all(|b| b.center.is_finite() && b.rotation.is_normalized() && b.angular.is_finite()));
        if bodies.iter().all(|b| b.resting) {
            break;
        }
    }
    let ticks = time.len();
    let timing = stats(time);
    let remaining: Vec<_> = bodies
        .iter()
        .enumerate()
        .filter(|(_, b)| !b.resting)
        .map(|(i, b)| {
            (
                i,
                b.center - DVec3::from_array(far.center_m()),
                b.angular,
                b.velocity,
                b.anchors.len(),
            )
        })
        .collect();
    eprintln!("generic production-airframe lattice stress: {} parts, {count} voxels, coordinates +/-1e9m, geometry {prepare:.2} ms, {ticks} ticks p50/p95/max {timing:.4?} ms, still awake {remaining:?}",bodies.len());
    assert!(remaining.is_empty());
    for b in &bodies {
        for anchor in &b.anchors {
            let sample = anchor.world - DVec3::Y * 0.003;
            let supported = world.blocking_material(anchor.cell).is_blocking()
                || bodies.iter().any(|other| {
                    if other.id == b.id {
                        return false;
                    }
                    let native = other.center_local.as_dvec3()
                        + (other.rotation.conjugate() * (sample - other.center).as_vec3())
                            .as_dvec3()
                        + DVec3::splat(voxel_size() / 2.);
                    other
                        .local_material(Cell::from_meters(native.to_array()))
                        .is_some()
                });
            assert!(
                supported,
                "far-coordinate contact lost its occupied support"
            );
        }
    }
    let poses: Vec<_> = bodies.iter().map(FallingBody::world_pose).collect();
    for _ in 0..90 {
        scene.advance(&mut bodies, &world, STEP);
    }
    assert!(bodies.iter().zip(poses).all(|(b, p)| b.world_pose() == p));
}
