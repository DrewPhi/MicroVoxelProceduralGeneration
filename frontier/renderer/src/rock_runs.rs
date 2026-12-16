//! A uniform stone body keeps native vertical intervals. Payload addresses
//! may repeat, so connectivity uses coordinates, never shared word offsets.
use super::*;

pub(super) const MAX_CELLS: usize = 1_000_000_000;
pub(super) const MAX_SPANS: usize = 4_194_304;
pub(super) const MAX_COORD: u32 = 32768;
pub(super) const MIN_CELLS: usize = 1_000_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct Span {
    pub x: i32,
    pub z: i32,
    pub low: i32,
    pub high: i32,
}

impl Span {
    pub fn len(self) -> usize {
        (i64::from(self.high) - i64::from(self.low) + 1) as usize
    }
}

pub(super) fn rebuild(spans: &[Span], direction: Vec3) -> FallingBody {
    let runs: Vec<_> = spans
        .iter()
        .map(|s| {
            (
                Cell {
                    x: s.x.into(),
                    y: s.low.into(),
                    z: s.z.into(),
                },
                s.high as i64,
                Material::Stone,
            )
        })
        .collect();
    let voxels = runs.iter().flat_map(|&(base, top, material)| {
        (base.y..=top).map(move |y| PlantVoxel {
            cell: Cell { y, ..base },
            material,
            color: material.color(),
        })
    });
    FallingBody::pack(
        Cell::default(),
        None,
        spans.iter().map(|s| s.len()).sum(),
        voxels,
        Some(&runs),
        Vec3::ZERO,
        0,
        Some(direction),
    )
}

fn root(parent: &mut [usize], mut i: usize) -> usize {
    while parent[i] != i {
        parent[i] = parent[parent[i]];
        i = parent[i];
    }
    i
}

fn join(parent: &mut [usize], i: usize, j: usize) {
    let a = root(parent, i);
    let b = root(parent, j);
    parent[a.max(b)] = a.min(b);
}

pub(super) fn split(
    spans: &[Span],
    cracks: &HashSet<[IVec3; 2]>,
    direction: Vec3,
) -> Vec<FallingBody> {
    if cracks.is_empty() {
        return Vec::new();
    }
    let mut vertical = HashMap::<_, Vec<_>>::new();
    let mut horizontal = HashSet::new();
    for &[a, b] in cracks {
        if a.y != b.y {
            vertical.entry((a.x, a.z)).or_default().push(a.y);
        } else {
            horizontal.insert((a.x, a.z, b.x, b.z));
        }
    }
    for heights in vertical.values_mut() {
        heights.sort_unstable();
    }
    // Every vertical crack separates two nodes. A gap in occupancy does
    // the same, even when both sides are in the very same storage brick.
    let mut nodes = Vec::with_capacity(spans.len() + cracks.len());
    for &s in spans {
        let mut low = s.low;
        if let Some(ys) = vertical.get(&(s.x, s.z)) {
            for &y in &ys[ys.partition_point(|&v| v < low)..] {
                if y >= s.high {
                    break;
                }
                nodes.push(Span { low, high: y, ..s });
                low = y + 1;
            }
        }
        nodes.push(Span { low, ..s });
    }
    let mut parent: Vec<_> = (0..nodes.len()).collect();
    let mut columns = HashMap::with_capacity(nodes.len());
    let mut start = 0;
    for col in nodes.chunk_by(|a, b| (a.x, a.z) == (b.x, b.z)) {
        let end = start + col.len();
        let (x, z) = (col[0].x, col[0].z);
        for i in start + 1..end {
            let y = nodes[i].low;
            if nodes[i - 1].high + 1 == y
                && !cracks.contains(&[IVec3::new(x, y - 1, z), IVec3::new(x, y, z)])
            {
                join(&mut parent, i - 1, i);
            }
        }
        for (u, v) in [(x - 1, z), (x, z - 1)] {
            let Some(&(mut i, limit)) = columns.get(&(u, v)) else {
                continue;
            };
            let mut j = start;
            let damaged = horizontal.contains(&(u, v, x, z));
            while i < limit && j < end {
                let a: Span = nodes[i];
                let b = nodes[j];
                let low = a.low.max(b.low);
                let high = a.high.min(b.high);
                if low <= high
                    && (!damaged
                        || (low..=high)
                            .any(|y| !cracks.contains(&[IVec3::new(u, y, v), IVec3::new(x, y, z)])))
                {
                    join(&mut parent, i, j);
                }
                if a.high <= b.high {
                    i += 1;
                }
                if b.high <= a.high {
                    j += 1;
                }
            }
        }
        columns.insert((x, z), (start, end));
        start = end;
    }
    if (1..parent.len()).all(|i| root(&mut parent, i) == 0) {
        return Vec::new();
    }
    let mut ids = HashMap::new();
    let mut groups: Vec<Vec<Span>> = Vec::new();
    for (i, &s) in nodes.iter().enumerate() {
        let r = root(&mut parent, i);
        let id = *ids.entry(r).or_insert_with(|| {
            groups.push(Vec::new());
            groups.len() - 1
        });
        groups[id].push(s);
    }
    let mut pieces: Vec<_> = groups.iter().map(|g| rebuild(g, direction)).collect();
    let owner = |p: IVec3| {
        let (i, j) = columns[&(p.x, p.z)];
        let k = i + nodes[i..j].partition_point(|s| s.high < p.y);
        ids[&parent[k]]
    };
    for &[a, b] in cracks {
        let id = owner(a);
        if id == owner(b) {
            Arc::make_mut(&mut pieces[id].cracks).insert([a, b]);
        }
    }
    pieces
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn surviving_one_face_preserves_connectivity_and_an_internal_crack() {
        let spans = [
            Span {
                x: -1,
                z: 0,
                low: -1,
                high: 2,
            },
            Span {
                x: 0,
                z: 0,
                low: -1,
                high: 2,
            },
            Span {
                x: 1,
                z: 0,
                low: -1,
                high: 2,
            },
        ];
        let cut = |y| [IVec3::new(-1, y, 0), IVec3::new(0, y, 0)];
        let internal = [IVec3::ZERO, IVec3::Y];
        let mut cracks = HashSet::from([cut(-1), cut(0), cut(1), internal]);
        assert!(split(&spans, &cracks, Vec3::X).is_empty());
        cracks.insert(cut(2));
        let chunks = split(&spans, &cracks, Vec3::X);
        assert_eq!(chunks.len(), 2);
        assert_eq!(chunks[1].cracks.as_ref(), &HashSet::from([internal]));
        assert_eq!(chunks[0].grids.cells.len(), 4);
        assert_eq!(chunks[1].grids.cells.len(), 8);
    }

    #[test]
    fn stone_with_missing_cell_splits_across_shared_bricks_and_reloads() {
        let mut spans = Vec::new();
        for x in -64..64 {
            for z in -64..64 {
                if (x, z) == (1, 2) {
                    spans.push(Span {
                        x,
                        z,
                        low: -64,
                        high: 2,
                    });
                    spans.push(Span {
                        x,
                        z,
                        low: 4,
                        high: 63,
                    });
                } else {
                    spans.push(Span {
                        x,
                        z,
                        low: -64,
                        high: 63,
                    });
                }
            }
        }
        let mut b = rebuild(&spans, Vec3::X);
        assert_eq!(b.grids.cells.len(), 8192);
        assert_eq!(b.local_material(Cell { x: 1, y: 3, z: 2 }), None);
        for x in -64..64 {
            for z in -64..64 {
                Arc::make_mut(&mut b.cracks).insert([IVec3::new(x, -1, z), IVec3::new(x, 0, z)]);
            }
        }
        let mut bytes = Vec::new();
        checkpoint::write(&mut bytes, std::slice::from_ref(&b), std::iter::empty());
        let (mut saved, tail) = checkpoint::read(&bytes).unwrap();
        assert!(tail.is_empty());
        let mut check = Vec::new();
        checkpoint::write(&mut check, &saved.bodies, std::iter::empty());
        assert!(bytes == check);
        assert!(checkpoint::read(&bytes[..bytes.len() - 1]).is_err());
        let mut work = fracture::Fractures::default();
        work.enqueue(saved.bodies[0].id);
        work.finish(&mut saved.bodies);
        assert_eq!(saved.bodies.len(), 2);
        assert!(saved
            .bodies
            .iter()
            .all(|b| b.cracks.is_empty() && b.stone.is_some()));
        assert_eq!(
            saved.bodies[1].local_material(Cell { x: 1, y: 3, z: 2 }),
            None
        );
        assert_eq!(
            saved.bodies[1].local_material(Cell { x: 1, y: 4, z: 2 }),
            Some(Material::Stone)
        );
        assert!((saved.bodies.iter().map(|b| b.mass).sum::<f32>() - b.mass).abs() < 0.5);
    }

    #[test]
    #[ignore = "100 m cliff cross-section, native split and save"]
    fn split_a_hundred_metre_stone_slab() {
        let spans: Vec<_> = (0..1600)
            .flat_map(|x| {
                (0..320).map(move |z| Span {
                    x,
                    z,
                    low: 0,
                    high: 799,
                })
            })
            .collect();
        let mut slab = rebuild(&spans, Vec3::X);
        let mass = slab.mass;
        let t = std::time::Instant::now();
        let cuts = Arc::make_mut(&mut slab.cracks);
        for y in 0..800 {
            for z in 0..320 {
                cuts.insert([IVec3::new(799, y, z), IVec3::new(800, y, z)]);
            }
        }
        let mut jobs = fracture::Fractures::default();
        jobs.enqueue(slab.id);
        let mut pieces = vec![slab];
        let built = t.elapsed();
        jobs.finish(&mut pieces);
        let split = t.elapsed() - built;
        assert_eq!(pieces.len(), 2);
        for b in &pieces {
            assert_eq!(b.mass, mass * 0.5);
            assert_eq!(b.grids.cells.len(), 4096);
            assert!(b.cracks.is_empty());
        }
        let mut bytes = Vec::new();
        checkpoint::write(&mut bytes, &pieces, std::iter::empty());
        let write = t.elapsed() - built - split;
        let (saved, rest) = checkpoint::read(&bytes).unwrap();
        let read = t.elapsed() - built - split - write;
        let mut check = Vec::new();
        checkpoint::write(&mut check, &saved.bodies, std::iter::empty());
        assert!(rest.is_empty() && bytes == check);
        eprintln!("409600000 cells, {mass} kg, 256000 joint cuts {built:?}, split {split:?}, {} bytes, write {write:?}, read {read:?}",bytes.len());
    }
}

#[test]
#[ignore = "409.6 million cells, first contact on a generated mountain"]
fn hundred_metre_slab_impacts_native_mountain() {
    use crate::mining::{session, Mining};
    use frontier_world::{FbmParams, FbmRecipe, FbmTerrain};
    use std::time::Instant;
    let terrain = FbmTerrain::new(
        19,
        FbmParams {
            recipe: FbmRecipe::Eroded,
            ..Default::default()
        },
    )
    .unwrap()
    .with_native_detail()
    .with_physical_waterfalls();
    let mut world = World::from_fbm_terrain(terrain)
        .with_vegetation()
        .with_module_flora(true);
    let spans: Vec<_> = (-800..800)
        .flat_map(|x| {
            (-160..160).map(move |z| Span {
                x,
                z,
                low: 0,
                high: 799,
            })
        })
        .collect();
    let mut body = rebuild(&spans, Vec3::X);
    let mass = body.mass;
    let mut peak = i64::MIN;
    for x in (29200..30800).step_by(8) {
        for z in (-4160..-3840).step_by(8) {
            peak = peak.max(world.column(x, z).ground_height_cells());
        }
    }
    let origin = Cell {
        x: 30000,
        y: peak + 128,
        z: -4000,
    };
    body.center = DVec3::from_array(origin.center_m()) + body.center_local.as_dvec3();
    eprintln!(
        "pre-released 100 m slab at {:?}, mass {}",
        body.center, mass
    );
    let start_y = body.center.y;
    let mut m = Mining::new(true);
    m.detached.push(body);
    if let Some(path) = std::env::var_os("FRONTIER_EXPORT_CLIFF_FIXTURE") {
        let mut w = crate::play_water::Interactions::default();
        let path = std::path::Path::new(&path);
        assert!(!path.exists());
        session::save(path, &mut world, &mut m, &mut w).unwrap();
    }
    let mut step = Vec::new();
    let mut waited = std::time::Duration::ZERO;
    for i in 1..=240 {
        let t = Instant::now();
        m.advance(&mut world, Camera::fixture(), false, 1. / 60.);
        step.push(t.elapsed());
        if m.pending() {
            let t = Instant::now();
            m.finish_pending(&mut world).unwrap();
            waited += t.elapsed();
        }
        if m.detached.len() > 1 {
            eprintln!("first split on frame {i}");
            break;
        }
    }
    step.sort_unstable();
    let cells: usize = m
        .detached
        .iter()
        .map(|b| {
            b.stone.as_ref().map_or_else(
                || b.grids.cells.iter().filter(|&&w| w != 0).count(),
                |s| s.iter().map(|s| s.len()).sum(),
            )
        })
        .sum();
    let cracks: usize = m.detached.iter().map(|b| b.cracks.len()).sum();
    let final_mass: f64 = m.detached.iter().map(|b| f64::from(b.mass)).sum();
    let edits = world.terrain_edits().len();
    eprintln!("{} cells, {} bodies, {cracks} cracks, {edits} ground edits, fall {:.3} m, mass {final_mass}, update median {:?} p95 {:?} max {:?}, workers {:?}", cells,m.detached.len(), start_y-m.detached[0].center.y,step[step.len()/2],step[step.len()*95/100],step.last().unwrap(),waited);
    assert!(m.detached.len() > 1 && edits > 0);
    assert!(m
        .detached
        .iter()
        .all(|b| b.center.is_finite() && b.velocity.is_finite()));
    assert_eq!(cells, 409600000);
    assert!((final_mass / f64::from(mass) - 1.).abs() < 1e-6);
    let mut bytes = Vec::new();
    checkpoint::write(&mut bytes, &m.detached, std::iter::empty());
    let (saved, tail) = checkpoint::read(&bytes).unwrap();
    let mut check = Vec::new();
    checkpoint::write(&mut check, &saved.bodies, std::iter::empty());
    assert!(tail.is_empty() && bytes == check);
    eprintln!(
        "impact geometry and fracture checkpoint {} bytes",
        bytes.len()
    );
}
