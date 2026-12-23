//! The project removes two posts. Native support mechanics determine every
//! other release, including fracture of the surviving eccentric bearings.
use frontier_runtime::project::Project;
use frontier_world::{Cell, FbmParams, FbmRecipe, FbmTerrain, Material, World};
use std::collections::HashSet;

#[test]
fn two_storeys_fail_in_sequence_and_every_piece_is_accounted_for() {
    let project = Project::read(include_bytes!("../../examples/house.json").as_slice()).unwrap();
    let terrain = FbmTerrain::new(
        project.seed,
        FbmParams {
            recipe: FbmRecipe::Eroded,
            ..Default::default()
        },
    )
    .unwrap();
    let mut world =
        World::from_fbm_terrain(terrain.with_native_detail().with_physical_waterfalls())
            .with_vegetation()
            .with_module_flora(true);
    let mut scene = project.mount(&mut world).unwrap();
    let o = scene.origin;
    let at = |x: i64, y: i64, z: i64| Cell {
        x: o.x + x,
        y: o.y + y,
        z: o.z + z,
    };
    let mut released = HashSet::new();
    let mut removed = 0;
    for tick in 0..=361 {
        let frame = scene.step(&mut world).unwrap();
        let (post, bearing, section, floor) = match tick {
            120 => ("upper-east-post", 115, 140, 77),
            360 => ("lower-east-post", 72, 77, 36),
            _ => {
                assert!(frame.events.is_empty() && frame.bodies.is_empty());
                continue;
            }
        };
        let event = &frame.events[0];
        assert_eq!(event["removed"], post);
        assert_eq!(event["released"], frame.bodies.len());
        removed += event["cells"].as_u64().unwrap() as usize;
        // Both western posts remained physically connected until gravity
        // exceeded their remaining joint strengths. No scripted cuts there.
        assert!(frame.bodies.len() > 1);
        assert!(frame.bodies.iter().any(|b| b.voxels.len() > 10_000));
        let status = frame.status();
        assert!(status["released_terrain_runs"].as_u64().unwrap() > 0);
        let previous = released.len();
        for v in frame.bodies.iter().flat_map(|b| &b.voxels) {
            assert_eq!(v.material, Material::Wood);
            assert!(released.insert(v.cell), "double release at {:?}", v.cell);
            assert_eq!(world.material(v.cell), Material::Air);
        }
        let cells = released.len() - previous;
        let kg = cells as f64 * frontier_world::mechanics::density(Material::Wood)
            * frontier_world::voxel_size().powi(3);
        assert_eq!(status["released_cells"], cells);
        assert!((status["released_kg"].as_f64().unwrap() - kg).abs() < 1e-8);
        assert!(released.contains(&at(-38, bearing, -24)));
        assert!(released.contains(&at(-38, bearing, 24)));
        assert!(released.contains(&at(0, section, 0)));
        assert_eq!(world.material(at(0, floor, 0)), Material::Wood);
        let standing = world
            .terrain_edits()
            .filter(|(_, m)| m.is_blocking())
            .count();
        assert_eq!(scene.placed, standing + released.len() + removed);
        eprintln!("tick={tick} bodies={} released_cells={} standing_cells={standing} removed_cells={removed}", frame.bodies.len(), released.len());
    }
    assert!(released.len() > removed * 20);
}
