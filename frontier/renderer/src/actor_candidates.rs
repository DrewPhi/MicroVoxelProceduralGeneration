//! Collect nearby free wreckage pairs in the original scene order.
//! Walking the spatial buckets and solving the graph remain serial.
//! Workers share only immutable contact geometry and a one-pass cache.
use super::*;

struct Pair {
    part: usize,
    rock: Option<usize>,
    from: Pose,
    old: Pose,
}

pub(super) fn detect(
    parts: &[Fragment],
    starts: &[Pose],
    rocks: &[FallingBody],
    contacts: &SettledBodies,
    hull: Option<(&FallingBody, Pose, Pose)>,
    workers: usize,
) -> Vec<Event> {
    let queries = contacts.actor_sweeps(rocks, parts.len());
    let mut pairs = Vec::new();
    let mut nearby = HashMap::new();
    let mut cells = 0usize;
    for (slot, part) in parts.iter().enumerate() {
        let from = starts.get(slot).copied().unwrap_or(part.pose);
        let groups = &part.shape.collision_points;
        let radius = groups.iter().map(|g| g.radius)
            .fold(part.shape.size.length() * 0.5, f32::max);
        if let Some((grid, old, _)) = hull {
            let (end, _) = grid.world_pose();
            if sweep::reaches(
                from.center - old.center,
                part.pose.center - end,
                f64::from(radius + grid.contact_radius()),
            ) {
                pairs.push(Pair { part: slot, rock: None, from, old });
            }
        }
        let count = groups.iter().map(|g| g.points.len()).sum::<usize>();
        for (i, old) in queries.candidates(from.center, part.pose.center, radius) {
            if rocks[i].sleeping() && part.sleep >= 1.2 {
                continue;
            }
            if !groups.is_empty() {
                nearby.entry(i).or_insert_with(|| sweep::Candidate::new(&rocks[i]));
                cells = cells.saturating_add(count);
            }
            pairs.push(Pair { part: slot, rock: Some(i), from, old });
        }
    }
    // Avoid thread creation on cheap single-cell and isolated contacts.
    let workers = if cells >= 65_536 { workers } else { 1 };
    sweep::jobs::ordered(&pairs, (), workers, |_, pair| {
        let Pair { part: slot, rock, from, old } = *pair;
        let part = &parts[slot];
        let (target, start, hit) = if let Some(i) = rock {
            let hit = if part.shape.collision_points.is_empty() {
                part.first_hit(&rocks[i], from, old)
            } else {
                part.first_in::<true>(&nearby[&i], from, old)
            }?;
            (Actor::Rock(i), old, hit)
        } else {
            let (grid, _, start) = hull?;
            (Actor::Hull, start, part.first_hit(grid, from, old)?)
        };
        Some(Event { actors: [Actor::Part(slot), target], start: [from, start], hit })
    })
}

#[test]
fn highlands_clearance_parallel_wreckage_preserves_hull_and_rock_contact_order() {
    use frontier_world::{tree_felling::DetachedVoxelBody, vegetation::PlantVoxel, voxel_size};
    let edge = voxel_size() as f32;
    let origin = DVec3::new(-36_220., 122., 11_360.);
    let stone = |center: DVec3| {
        let mut rock = FallingBody::new(DetachedVoxelBody {
            pivot: Cell::default(), module: None,
            voxels: vec![PlantVoxel {
                cell: Cell::default(), material: Material::Stone, color: Material::Stone.color(),
            }],
        }, Vec3::ZERO, 7);
        rock.launch(center, Quat::IDENTITY, Vec3::ZERO, Vec3::ZERO);
        rock
    };
    let mut points = Vec::new();
    for x in -31..=31 {
        for z in -16..=16 {
            if x != 0 { points.push(Vec3::new(x as f32, 0., z as f32) * edge); }
        }
    }
    let mut parts = Vec::new();
    let mut starts = Vec::new();
    for y in [0., 0.01] {
        let pose = Pose { center: origin + DVec3::Y * y, orientation: Quat::IDENTITY };
        let mut part = Fragment::voxel(pose, Vec3::ZERO, Vec3::ZERO, edge, 1., [1.; 3]);
        let group = CellGroup::new(Mat4::IDENTITY, edge, &points).unwrap();
        Arc::get_mut(&mut part.shape).unwrap().collision_points = vec![group].into_boxed_slice();
        parts.push(part);
        starts.push(Pose { center: pose.center + DVec3::Y * 0.2, ..pose });
    }
    let rocks: Vec<_> = (-24..=24)
        .map(|x| stone(origin + DVec3::X * (x as f64 * voxel_size())))
        .collect();
    let grid = stone(origin - DVec3::X);
    let hull = Pose { center: origin - DVec3::X, orientation: Quat::IDENTITY };
    let contacts = SettledBodies::default();
    let run = |workers| {
        let at = std::time::Instant::now();
        let events = detect(&parts, &starts, &rocks, &contacts, Some((&grid, hull, hull)), workers);
        (events, at.elapsed().as_secs_f64() * 1e3)
    };
    let (serial, baseline) = run(1);
    let (parallel, measured) = run(5);
    assert!(serial.len() > 40);
    assert!(serial.iter().any(|e| e.actors[1] == Actor::Hull));
    assert_eq!(parallel.len(), serial.len());
    for (a, b) in serial.iter().zip(&parallel) {
        assert!(a.actors == b.actors);
        assert_eq!((a.hit.t, a.hit.point, a.hit.normal), (b.hit.t, b.hit.point, b.hit.normal));
    }
    eprintln!("wreckage serial_ms={baseline:.3} parallel_ms={measured:.3}");
}
