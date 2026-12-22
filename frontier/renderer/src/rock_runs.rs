//! A uniform stone body keeps native vertical intervals. Payload addresses
//! may repeat, so connectivity uses coordinates, never shared word offsets.
use super::*;

pub(super) const MAX_CELLS: usize = 1_000_000_000;
pub(super) const MAX_SPANS: usize = 4_194_304;
pub(super) const MAX_COORD: u32 = 32768;
// Keep compact children compact when a joint crosses the original packing
// threshold. A storage choice must not enable additional impact joints.
pub(super) const MIN_CELLS: usize = 16_384;
pub(super) const JOINT_CELLS: usize = 1_000_000;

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

/// A candidate weathered joint across the more highly stressed horizontal axis.
/// The contact chooses the loaded side. The worker intersects the stepped
/// plane with occupied intervals, including any holes or earlier cracks.
#[derive(Clone, Copy)]
pub(super) struct Joint {
    along_x: bool,
    at: i32,
    center: i32,
    slope: i32,
    pub work: f32,
    pub cost: f64,
}

impl Joint {
    fn side(self, x: i32, z: i32) -> bool {
        let (p, q) = if self.along_x { (x, z) } else { (z, x) };
        p >= self.at + (self.slope * (q - self.center)).div_euclid(4)
    }

    fn face_cost() -> f64 {
        // Triangular traction over a half-cell opening.
        frontier_world::mechanics::joint_strength(Material::Stone).1 * voxel_size().powi(3) * 0.25
    }

    pub(super) fn price(mut self, spans: &[Span], cracks: &HashSet<[IVec3; 2]>) -> Option<Self> {
        // Count interval intersections on opposite sides of the fault.
        // Binary searches run only at the fault, not at every column.
        // Existing cracks are canonical occupied neighbor pairs.
        let mut faces = 0u64;
        for &s in spans {
            let side = self.side(s.x, s.z);
            for (x, z) in [(s.x + 1, s.z), (s.x, s.z + 1)] {
                if side == self.side(x, z) {
                    continue;
                }
                let i = spans.partition_point(|q| (q.x, q.z, q.high) < (x, z, s.low));
                for q in &spans[i..] {
                    if (q.x, q.z) != (x, z) || q.low > s.high {
                        break;
                    }
                    faces += (q.high.min(s.high) - q.low.max(s.low) + 1) as u64;
                }
            }
        }
        let prior = cracks
            .iter()
            .filter(|[a, b]| self.side(a.x, a.z) != self.side(b.x, b.z))
            .count();
        let fresh = faces.checked_sub(prior as u64)?;
        self.cost = fresh as f64 * Self::face_cost();
        (fresh > 0 && self.cost <= f64::from(self.work)).then_some(self)
    }

    pub(super) fn from_contact(
        body: &FallingBody,
        hit: Cell,
        force: Vec3,
        remaining: f32,
    ) -> Option<Self> {
        let spans = body.stone.as_ref()?;
        if spans.iter().map(|s| s.len()).sum::<usize>() < JOINT_CELLS {
            return None;
        }
        if !force.is_finite() || !remaining.is_finite() || remaining <= 0. {
            return None;
        }
        let [offset, half] = body.local_box;
        let center = body.center_local + offset;
        let edge = voxel_size() as f32;
        let p = fracture::coord(hit).as_vec3() * edge;
        // The resultant could lie anywhere on the contacted native face.
        // A face touching the centerline cannot prove an eccentric load.
        let arms = ((p - center).abs() - Vec3::splat(edge * 0.5)).max(Vec3::ZERO);
        let (axis, other) = if arms.x * half.x >= arms.z * half.z {
            (0, 2)
        } else {
            (2, 0)
        };
        let reach = arms[axis];
        let depth = 2. * half.y;
        let width = 2. * half[other];
        // Bending of a rectangular section under an eccentric landing.
        // Reserve half of the distance to the loaded end as a moment arm.
        // A centered compression alone does not open this tensile joint.
        let moment = force.y.abs() * reach * 0.5;
        let strength = frontier_world::mechanics::joint_strength(Material::Stone).1 as f32;
        if moment * 6. <= strength * width * depth * depth {
            return None;
        }
        // At least one intact face must be paid for. The worker prices
        // the actual cut against the same snapshots it will partition.
        if f64::from(remaining) < Self::face_cost() {
            return None;
        }
        let at = ((p[axis] + center[axis]) * 0.5 / edge).round() as i32;
        Some(Self {
            along_x: axis == 0,
            at,
            center: (center[other] / edge).round() as i32,
            slope: if p[other] < center[other] { -1 } else { 1 },
            work: remaining,
            cost: 0.,
        })
    }
}

pub(super) fn split(
    spans: &[Span],
    cracks: &HashSet<[IVec3; 2]>,
    direction: Vec3,
    joint: Option<Joint>,
) -> Vec<FallingBody> {
    if cracks.is_empty() && joint.is_none() {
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
    // Both sequences of neighbor keys are monotone in (x,z) span order.
    // A pair of cursors replaces a hash table of every occupied column.
    debug_assert!(nodes.is_sorted());
    let mut cursors = [0usize; 2];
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
        for (cursor, (u, v)) in cursors.iter_mut().zip([(x - 1, z), (x, z - 1)]) {
            if joint.is_some_and(|j| j.side(x, z) != j.side(u, v)) {
                continue;
            }
            while *cursor < start && (nodes[*cursor].x, nodes[*cursor].z) < (u, v) {
                *cursor += 1;
            }
            let mut i = *cursor;
            while *cursor < start && (nodes[*cursor].x, nodes[*cursor].z) == (u, v) {
                *cursor += 1;
            }
            let limit = *cursor;
            if i == limit {
                continue;
            }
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
        start = end;
    }
    if (1..parent.len()).all(|i| root(&mut parent, i) == 0) {
        return Vec::new();
    }
    let mut ids = vec![usize::MAX; nodes.len()];
    let mut groups: Vec<Vec<Span>> = Vec::new();
    for (i, &s) in nodes.iter().enumerate() {
        let r = root(&mut parent, i);
        if ids[r] == usize::MAX {
            ids[r] = groups.len();
            groups.push(Vec::new());
        }
        groups[ids[r]].push(s);
    }
    let mut pieces: Vec<_> = groups.iter().map(|g| rebuild(g, direction)).collect();
    let owner = |p: IVec3| {
        let k = nodes.partition_point(|s| (s.x, s.z, s.high) < (p.x, p.z, p.y));
        ids[parent[k]]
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
    fn irregular_children_keep_runs_and_match_dense_moments() {
        let mut spans = Vec::new();
        for x in -12..12 {
            for z in -8..8 {
                spans.push(Span {
                    x,
                    z,
                    low: -30,
                    high: 20 + (x + z).rem_euclid(9),
                });
            }
        }
        let body = rebuild(&spans, Vec3::X);
        let count = spans.iter().map(|s| s.len()).sum::<usize>();
        assert!(body.stone.is_some() && count < JOINT_CELLS);
        let (dense, water) = Inertia::from_grids(&body.grids, body.center_local, count);
        assert!(body
            .inertia
            .world(Quat::IDENTITY)
            .abs_diff_eq(dense.world(Quat::IDENTITY), 1e-10));
        assert_eq!(body.immersion.volume, water.volume);
        assert_eq!(body.immersion.samples.len(), water.samples.len());
        for &sample in &body.immersion.samples {
            let p = ((body.center_local + sample) / voxel_size() as f32)
                .round()
                .as_ivec3();
            assert_eq!(
                body.local_material(Cell {
                    x: p.x.into(),
                    y: p.y.into(),
                    z: p.z.into()
                }),
                Some(Material::Stone)
            );
        }
        let mut bytes = Vec::new();
        checkpoint::write(&mut bytes, std::slice::from_ref(&body), std::iter::empty());
        let (saved, tail) = checkpoint::read(&bytes).unwrap();
        assert!(tail.is_empty());
        assert_eq!(saved.bodies[0].immersion.samples, body.immersion.samples);
        assert_eq!(saved.bodies[0].stone, body.stone);
        assert_eq!(
            saved.bodies[0].inertia.world(Quat::IDENTITY),
            body.inertia.world(Quat::IDENTITY)
        );
    }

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
        assert!(split(&spans, &cracks, Vec3::X, None).is_empty());
        cracks.insert(cut(2));
        let chunks = split(&spans, &cracks, Vec3::X, None);
        assert_eq!(chunks.len(), 2);
        assert_eq!(chunks[1].cracks.as_ref(), &HashSet::from([internal]));
        assert_eq!(chunks[0].grids.cells.len(), 4);
        assert_eq!(chunks[1].grids.cells.len(), 8);
    }

    #[test]
    fn sparse_joint_only_charges_intact_crossings() {
        let spans = [
            Span {
                x: 0,
                z: 0,
                low: 0,
                high: 8,
            },
            Span {
                x: 1,
                z: 0,
                low: 0,
                high: 1,
            },
            Span {
                x: 1,
                z: 0,
                low: 6,
                high: 8,
            },
        ];
        let cracks = HashSet::from([[IVec3::ZERO, IVec3::X]]);
        let cost = Joint::face_cost();
        let job = Joint {
            along_x: true,
            at: 1,
            center: 0,
            slope: 0,
            work: (4. * cost) as f32,
            cost: 0.,
        };
        assert!(job.price(&spans, &HashSet::new()).is_none());
        assert_eq!(job.price(&spans, &cracks).unwrap().cost, 4. * cost);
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
        let contact = Cell {
            x: 60,
            y: -64,
            z: 0,
        };
        let force = Vec3::Y * 1e10;
        assert!(Joint::from_contact(&b, contact, force, 1.).is_none());
        assert!(Joint::from_contact(&b, contact, Vec3::Y, 1e10).is_none());
        assert!(Joint::from_contact(&b, Cell { x: 0, ..contact }, force, 1e10).is_none());
        let joint = Joint::from_contact(&b, contact, force, 1e10).unwrap();
        let children = split(&spans, &HashSet::new(), Vec3::X, Some(joint));
        assert_eq!(children.len(), 2);
        assert!((children.iter().map(|c| c.mass).sum::<f32>() - b.mass).abs() < 0.5);
        assert_eq!(
            children
                .iter()
                .filter(|c| c.local_material(contact).is_some())
                .count(),
            1
        );
        assert!(!children
            .iter()
            .any(|c| c.local_material(Cell { x: 1, y: 3, z: 2 }).is_some()));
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
    let masses: Vec<_> = m.detached.iter().map(|b| b.mass).collect();
    eprintln!("child masses {masses:?}");
    if crate::woodland_volume::render_option("FRONTIER_IMPACT_JOINTS", false) {
        assert!(masses.iter().filter(|&&kg| kg > mass * 0.1).count() >= 2);
    }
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
