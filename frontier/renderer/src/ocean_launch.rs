//! Survey unmodified Earth water before streaming the camera or creating a hull.
use frontier_world::{highlands, volume_summary::CellBounds, Cell, World};
use glam::DVec3;

fn clear(world: &World, x: i64, z: i64) -> bool {
    // Allow 12 m under the waterline plus room for the 93 m frigate
    // to turn, including the spars. All boats start on the same water.
    let radius = 56 * 16;
    highlands::open_sea_launch(
        world,
        CellBounds {
            min: Cell {
                x: x - radius,
                y: -12 * 16,
                z: z - radius,
            },
            max: Cell {
                x: x + radius,
                y: 64 * 16,
                z: z + radius,
            },
        },
    )
}

pub(super) fn survey(world: &World) -> crate::Result<DVec3> {
    // Try near the old anchorage first. Then use SplitMix64 to sample
    // independent 16 m control points across the surrounding basins.
    for i in 0..1024_u64 {
        let (x, z) = if i == 0 {
            (0, -344 * 256)
        } else {
            let mut key = world
                .seed()
                .wrapping_add(i.wrapping_mul(0x9e3779b97f4a7c15));
            key = (key ^ (key >> 30)).wrapping_mul(0xbf58476d1ce4e5b9);
            key = (key ^ (key >> 27)).wrapping_mul(0x94d049bb133111eb);
            key ^= key >> 31;
            let axis = |v: u64| ((v & 8191) as i64 - 4096) * 256;
            (axis(key), axis(key >> 32))
        };
        if clear(world, x, z) {
            let pos = DVec3::new(x as f64, 0., z as f64) * frontier_world::voxel_size();
            eprintln!(
                "Earth ocean launch at {pos:?}, surveyed {} candidates",
                i + 1
            );
            return Ok(pos);
        }
    }
    Err("Could not certify an open sea launch for this seed".into())
}

#[test]
#[ignore = "Earth-only native watercraft survey"]
fn earth_ocean_launch_is_clear_and_repeatable() {
    use frontier_world::Material;
    assert!(frontier_world::volume_fbm::earth::enabled());
    for seed in [0, 8, 12, 44, 1139517886, u32::MAX as u64] {
        let mut world = crate::highlands::world(seed);
        let launch = survey(&world).unwrap();
        assert_eq!(survey(&world).unwrap(), launch);
        let origin = Cell::from_meters(launch.to_array());
        for x in [-896, -181, 0, 157, 895] {
            for z in [-896, -104, 0, 279, 895] {
                for y in [-192, -1, 0, 31, 1023] {
                    let cell = Cell {
                        x: origin.x + x,
                        y,
                        z: origin.z + z,
                    };
                    let expected = if y < 0 {
                        Material::Water
                    } else {
                        Material::Air
                    };
                    assert_eq!(world.material(cell), expected, "{seed}, {cell:?}");
                }
            }
        }
        world.set(origin, Material::Stone);
        assert!(!clear(&world, origin.x, origin.z));
    }
}
