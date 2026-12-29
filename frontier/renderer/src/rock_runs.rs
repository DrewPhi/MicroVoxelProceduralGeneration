//! Dense terrain bodies keep native material intervals. Payload addresses
//! may repeat, so connectivity uses coordinates, never shared word offsets.
use super::*;

pub(super) const MAX_CELLS: usize = 1_000_000_000;
pub(super) const MAX_SPANS: usize = 4_194_304;
pub(super) const MAX_COORD: u32 = 32768;
// Keep compact children compact when a joint crosses the original packing
// threshold. A storage choice must not enable additional impact joints.
pub(super) const MIN_CELLS: usize = 16_384;
pub(super) const JOINT_CELLS: usize = 1_000_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Span {
    pub x: i32,
    pub z: i32,
    pub low: i32,
    pub high: i32,
    pub material: Material,
}

impl Span {
    pub fn key(&self) -> (i32, i32, i32) {
        (self.x, self.z, self.low)
    }

    pub fn len(self) -> usize {
        (i64::from(self.high) - i64::from(self.low) + 1) as usize
    }
}

/// Released terrain starts in world coordinates. Fractures and checkpoints
/// already have sorted local spans, so borrow them through the packing pass.
#[derive(Clone, Copy)]
pub(super) enum Input<'a> {
    World(&'a [(Cell, i64, Material)]),
    Local(&'a [Span]),
}

impl<'a> Input<'a> {
    pub(super) fn len(self) -> usize {
        match self {
            Self::World(r) => r.len(),
            Self::Local(s) => s.len(),
        }
    }

    pub(super) fn iter(self) -> impl Iterator<Item = (Cell, i64, Material)> + Clone + 'a {
        let (world, local): (&[_], &[_]) = match self {
            Self::World(r) => (r, &[]),
            Self::Local(s) => (&[], s),
        };
        world.iter().copied().chain(local.iter().map(|s| {
            let base = Cell {
                x: s.x.into(),
                y: s.low.into(),
                z: s.z.into(),
            };
            (base, i64::from(s.high), s.material)
        }))
    }
}

pub(super) fn rebuild(spans: &[Span], direction: Vec3) -> FallingBody {
    let runs = Input::Local(spans);
    let voxels = runs.iter().flat_map(|(base, top, material)| {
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
        Some(runs),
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
        // The optional bulk joint model is calibrated for uniform stone.
        // Mixed terrain still fractures via material-specific native bonds.
        if spans.iter().any(|s| s.material != Material::Stone)
            || spans.iter().map(|s| s.len()).sum::<usize>() < JOINT_CELLS
        {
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
    let nodes = divide(spans, cracks, None).unwrap_or_else(|| spans.to_vec());
    components(nodes, cracks, direction, joint, false)
}

/// Excise native addresses in the original body frame. Unlike a fracture,
/// even one connected survivor needs new geometry and mass properties.
pub(super) fn carve(
    spans: &[Span],
    cracks: &HashSet<[IVec3; 2]>,
    direction: Vec3,
    removed: &HashSet<IVec3>,
) -> Vec<FallingBody> {
    let surviving = cracks.iter().copied()
        .filter(|[a, b]| !removed.contains(a) && !removed.contains(b))
        .collect();
    let nodes = divide(spans, &surviving, Some(removed)).unwrap_or_else(|| spans.to_vec());
    components(nodes, &surviving, direction, None, true)
}

// A sphere intersects an integer column in at most one interval. Check
// the two analytical endpoints with the same predicate as a dense body.
// Cancellation near a tangent can shift them. Bisect those rare cases
// between a known interior cell and the outside, even for huge radii.
fn sphere_interval(s: Span, center: DVec3, radius_sq: f64) -> Option<(i32, i32)> {
    let dx = f64::from(s.x) - center.x;
    let dz = f64::from(s.z) - center.z;
    let horizontal = dx * dx + dz * dz;
    if horizontal > radius_sq {
        return None;
    }
    let inside = |y: i32| DVec3::new(dx, f64::from(y) - center.y, dz).length_squared() <= radius_sq;
    let nearest = (center.y.round() as i32).clamp(s.low, s.high);
    if !inside(nearest) {
        return None;
    }
    let half = (radius_sq - horizontal).max(0.).sqrt();
    let edge = |limit: i32, estimate: i32| {
        if inside(limit) {
            return limit;
        }
        let y = estimate.clamp(limit.min(nearest), limit.max(nearest));
        if inside(y) && !inside(y + (limit - nearest).signum()) {
            return y;
        }
        let (mut hit, mut miss) = (nearest, limit);
        while hit.abs_diff(miss) > 1 {
            let mid = hit + (miss - hit) / 2;
            if inside(mid) {
                hit = mid;
            } else {
                miss = mid;
            }
        }
        hit
    };
    Some((
        edge(s.low, (center.y - half).ceil() as i32),
        edge(s.high, (center.y + half).floor() as i32),
    ))
}

/// Cut in native coordinates before changing frames. Each sphere pays
/// only for growth of the disjoint union on a material span. Delay copying
/// untouched spans until a hit so misses and complete erasure stay cheap.
pub(super) fn carve_spheres(
    spans: &[Span],
    cracks: &HashSet<[IVec3; 2]>,
    direction: Vec3,
    spheres: &[(DVec3, f64)],
) -> (Vec<FallingBody>, Vec<[u64; Material::ALL.len()]>) {
    let mut counts = vec![[0u64; Material::ALL.len()]; spheres.len()];
    if spheres.is_empty() {
        return (Vec::new(), counts);
    }
    let mut remaining = Vec::new();
    let mut holes = Vec::<(i32, i32)>::new();
    let mut start = 0;
    for (i, &s) in spans.iter().enumerate() {
        holes.clear();
        for (&(center, radius_sq), count) in spheres.iter().zip(&mut counts) {
            let Some((mut lo, mut hi)) = sphere_interval(s, center, radius_sq) else {
                continue;
            };
            let first = holes.partition_point(|&(_, high)| high + 1 < lo);
            let mut end = first;
            let mut prior = 0;
            while end < holes.len() && holes[end].0 <= hi + 1 {
                let (a, b) = holes[end];
                prior += b - a + 1;
                lo = lo.min(a);
                hi = hi.max(b);
                end += 1;
            }
            count[s.material as usize] += (hi - lo + 1 - prior) as u64;
            if first == end {
                holes.insert(first, (lo, hi));
            } else {
                holes[first] = (lo, hi);
                holes.drain(first + 1..end);
            }
            if lo == s.low && hi == s.high {
                break;
            }
        }
        if holes.is_empty() {
            continue;
        }
        remaining.extend_from_slice(&spans[start..i]);
        start = i + 1;
        let mut low = s.low;
        for &(a, b) in &holes {
            if low < a {
                remaining.push(Span { low, high: a - 1, ..s });
            }
            low = b + 1;
        }
        if low <= s.high {
            remaining.push(Span { low, ..s });
        }
    }
    if start == 0 {
        return (Vec::new(), counts);
    }
    remaining.extend_from_slice(&spans[start..]);
    if remaining.is_empty() {
        return (Vec::new(), counts);
    }
    // The intervals stay sorted across column and material boundaries.
    // Drop broken bonds incident to holes before splitting vertical spans.
    let occupied = |p: IVec3| {
        let i = remaining.partition_point(|s| (s.x, s.z, s.high) < (p.x, p.z, p.y));
        remaining.get(i).is_some_and(|s| (s.x, s.z) == (p.x, p.z) && s.low <= p.y)
    };
    let surviving = cracks.iter().copied().filter(|[a, b]| occupied(*a) && occupied(*b)).collect();
    let nodes = divide(&remaining, &surviving, None).unwrap_or(remaining);
    (components(nodes, &surviving, direction, None, true), counts)
}

// Each event consumes the column through y. A crack retains y, a hole
// ends at y-1. Reuse the original spans if no vertical split is needed.
fn divide(
    spans: &[Span],
    cracks: &HashSet<[IVec3; 2]>,
    removed: Option<&HashSet<IVec3>>,
) -> Option<Vec<Span>> {
    let mut vertical = Vec::new();
    if let Some(cut) = removed {
        vertical.extend(cut.iter().map(|p| ((p.x, p.z, p.y), p.y - 1)));
    }
    for &[a, b] in cracks {
        if a.y != b.y {
            vertical.push(((a.x, a.z, a.y), a.y));
        }
    }
    if vertical.is_empty() {
        return None;
    }
    vertical.sort_unstable();
    let mut nodes = Vec::with_capacity(spans.len() + vertical.len());
    let mut events = vertical.as_slice();
    for &s in spans {
        let mut low = s.low;
        while let Some((&(key, high), rest)) = events.split_first() {
            if key > (s.x, s.z, s.high) {
                break;
            }
            events = rest;
            debug_assert!(key >= s.key(), "cut outside the native spans");
            if low <= high {
                nodes.push(Span { low, high, ..s });
            }
            low = key.2 + 1;
        }
        if low <= s.high {
            nodes.push(Span { low, ..s });
        }
    }
    debug_assert!(events.is_empty());
    Some(nodes)
}

fn components(
    nodes: Vec<Span>,
    cracks: &HashSet<[IVec3; 2]>,
    direction: Vec3,
    joint: Option<Joint>,
    carved: bool,
) -> Vec<FallingBody> {
    if nodes.is_empty() {
        return Vec::new();
    }
    let horizontal: HashSet<_> = cracks.iter()
        .filter_map(|[a, b]| (a.y == b.y).then_some((a.x, a.z, b.x, b.z)))
        .collect();
    let mut parent: Vec<_> = (0..nodes.len()).collect();
    // Both sequences of neighbor keys are monotone in (x,z) span order.
    // A pair of cursors replaces a hash table of every occupied column.
    debug_assert!(nodes.is_sorted_by_key(Span::key));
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
    drop(horizontal);
    if (1..parent.len()).all(|i| parent[i] != i) {
        if !carved {
            return Vec::new();
        }
        drop(parent);
        let mut body = rebuild(&nodes, direction);
        *Arc::make_mut(&mut body.cracks) = cracks.clone();
        return vec![body];
    }
    // join always links the higher index to the lower one. Convert parents
    // to group IDs in order, reusing the same table for crack ownership.
    let mut groups: Vec<(Vec<Span>, HashSet<[IVec3; 2]>)> = Vec::new();
    for (i, &s) in nodes.iter().enumerate() {
        if parent[i] == i {
            parent[i] = groups.len();
            groups.push(Default::default());
        } else {
            parent[i] = parent[parent[i]];
        }
        groups[parent[i]].0.push(s);
    }
    let owner = |p: IVec3| {
        let k = nodes.partition_point(|s| (s.x, s.z, s.high) < (p.x, p.z, p.y));
        parent[k]
    };
    for &[a, b] in cracks {
        let id = owner(a);
        if id == owner(b) {
            groups[id].1.insert([a, b]);
        }
    }
    drop(nodes);
    drop(parent);
    groups
        .into_iter()
        .map(|(spans, cracks)| {
            let mut child = rebuild(&spans, direction);
            *Arc::make_mut(&mut child.cracks) = cracks;
            child
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mixed_runs_preserve_native_words_mass_fracture_and_checkpoint() {
        // Four identical bricks per layer. The material changes inside a
        // brick, then changes again on crossing a brick boundary.
        let mut spans = Vec::new();
        for x in -16..16 {
            for z in -16..16 {
                for (low, high, material) in [
                    (-16, -1, Material::Soil),
                    (0, 6, Material::Stone),
                    (7, 15, Material::Ice),
                ] {
                    spans.push(Span {
                        x,
                        z,
                        low,
                        high,
                        material,
                    });
                }
            }
        }
        let body = rebuild(&spans, Vec3::X);
        assert_eq!(body.native_cells(), 32768);
        assert_eq!(body.grids.cells.len(), 8192);
        let mut voxels = Vec::new();
        for s in &spans {
            for y in s.low..=s.high {
                voxels.push(PlantVoxel {
                    cell: Cell {
                        x: s.x.into(),
                        y: y.into(),
                        z: s.z.into(),
                    },
                    material: s.material,
                    color: s.material.color(),
                });
            }
        }
        let dense = FallingBody::pack(
            Cell::default(),
            None,
            voxels.len(),
            voxels.iter().copied(),
            None,
            Vec3::ZERO,
            0,
            Some(Vec3::X),
        );
        assert_eq!(dense.mass, body.mass);
        assert!(dense.center_local.abs_diff_eq(body.center_local, 1e-6));
        assert!(dense
            .inertia
            .world(Quat::IDENTITY)
            .abs_diff_eq(body.inertia.world(Quat::IDENTITY), 1e-9));
        let mut bytes = Vec::new();
        checkpoint::write(&mut bytes, std::slice::from_ref(&body), std::iter::empty());
        let (saved, tail) = checkpoint::read(&bytes).unwrap();
        assert!(tail.is_empty());
        let restored = &saved.bodies[0];
        assert_eq!(restored.stone, body.stone);
        assert_eq!(restored.mass, body.mass);
        assert_eq!(restored.immersion.samples, body.immersion.samples);
        let cracks = (-16..16)
            .flat_map(|x| (-16..16).map(move |z| [IVec3::new(x, 3, z), IVec3::new(x, 4, z)]))
            .collect();
        let children = split(&spans, &cracks, Vec3::X, None);
        assert_eq!(children.len(), 2);
        for v in voxels {
            let p = IVec3::new(v.cell.x as i32, v.cell.y as i32, v.cell.z as i32);
            let word =
                |b: &FallingBody| b.grids.grid[b.bricks[&(p >> 4)]].sample(p, &b.grids.cells);
            let expected = word(&dense);
            assert_eq!(word(&body), expected);
            assert_eq!(word(restored), expected);
            assert_eq!(word(&children[usize::from(p.y >= 4)]), expected);
        }

        // A perpendicular cut leaves two identical material payloads at
        // different local coordinates. Restore must recover that sharing.
        let cracks = (-16..16)
            .flat_map(|y| (-16..16).map(move |z| [IVec3::new(-1, y, z), IVec3::new(0, y, z)]))
            .collect();
        let mut twins = split(&spans, &cracks, Vec3::X, None);
        assert_eq!(twins.len(), 2);
        FallingBody::share_payloads(&mut twins);
        assert_eq!(twins[0].grids.cells.as_ptr(), twins[1].grids.cells.as_ptr());
        assert_ne!(
            twins[0].grids.grid[0].block().0,
            twins[1].grids.grid[0].block().0
        );
        bytes.clear();
        checkpoint::write(&mut bytes, &twins, std::iter::empty());
        let (saved, _) = checkpoint::read(&bytes).unwrap();
        assert_eq!(
            saved.bodies[0].grids.cells.as_ptr(),
            saved.bodies[1].grids.cells.as_ptr()
        );
    }

    #[test]
    fn irregular_children_keep_runs_and_match_dense_moments() {
        let mut spans = Vec::new();
        for x in -12..12 {
            for z in -8..8 {
                spans.push(Span {
                    material: Material::Stone,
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
                material: Material::Stone,
                x: -1,
                z: 0,
                low: -1,
                high: 2,
            },
            Span {
                material: Material::Stone,
                x: 0,
                z: 0,
                low: -1,
                high: 2,
            },
            Span {
                material: Material::Stone,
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
    fn sphere_intervals_match_dense_tangencies_and_cancellation() {
        let n = MAX_COORD as i32;
        let s = Span { x: 0, z: 0, low: -n, high: n, material: Material::Ice };
        let one = 1f64.to_bits();
        for (center, radius_sq) in [
            (DVec3::new(-1., 0., 0.), f64::from_bits(one - 1)),
            (DVec3::new(-1., 0., 0.), 1.),
            (DVec3::new(-1., 0., 0.), f64::from_bits(one + 1)),
            (DVec3::new(-0.5, -0.5, 1.), 1.5),
            (DVec3::new(1e12, 1., 0.), 1e24),
            (DVec3::new(0., f64::from(-n), 0.), 0.),
            (DVec3::new(0., f64::from(n) + 2., 0.), 4.),
        ] {
            let hits = (s.low..=s.high).filter(|&y| {
                DVec3::new(0., f64::from(y), 0.).distance_squared(center) <= radius_sq
            });
            let expected = hits.clone().next().zip(hits.last());
            assert_eq!(sphere_interval(s, center, radius_sq), expected, "{center:?} {radius_sq}");
        }
    }

    #[test]
    fn ordered_spheres_match_point_cuts_across_materials_cracks_and_rotations() {
        let mut spans = Vec::new();
        let mut cracks = HashSet::new();
        for x in -3..=2 {
            for z in -2..=2 {
                for (low, high, material) in [
                    (-6, -3, Material::Wood),
                    (-2, 0, Material::Stone),
                    (1, 6, Material::Ice),
                ] {
                    if (x, z, low) != (0, 0, -2) {
                        spans.push(Span { x, z, low, high, material });
                    }
                }
                // One intact ligament beside a vertical bore.
                if !matches!((x, z), (0, 0) | (-1, 0)) {
                    cracks.insert([IVec3::new(x, 0, z), IVec3::new(x, 1, z)]);
                }
            }
        }
        cracks.insert([IVec3::new(-2, 0, 0), IVec3::new(-1, 0, 0)]);
        cracks.insert([IVec3::new(-3, -4, -2), IVec3::new(-2, -4, -2)]);
        cracks.insert([IVec3::new(2, 2, 2), IVec3::new(2, 3, 2)]);
        let check = |spheres: &[(DVec3, f64)]| {
            let mut cut = HashSet::new();
            let mut charged = vec![[0u64; Material::ALL.len()]; spheres.len()];
            for s in &spans {
                for y in s.low..=s.high {
                    let p = IVec3::new(s.x, y, s.z);
                    if let Some(i) = spheres.iter().position(|&(c, r)| p.as_dvec3().distance_squared(c) <= r) {
                        charged[i][s.material as usize] += 1;
                        cut.insert(p);
                    }
                }
            }
            let (pieces, counts) = carve_spheres(&spans, &cracks, Vec3::Z, spheres);
            assert_eq!(counts, charged);
            if cut.is_empty() {
                assert!(pieces.is_empty());
                return pieces;
            }
            let dense = carve(&spans, &cracks, Vec3::Z, &cut);
            assert_eq!(pieces.len(), dense.len());
            for (a, b) in pieces.iter().zip(&dense) {
                assert_eq!(a.native_cells(), b.native_cells());
                assert_eq!(a.cracks, b.cracks);
                assert_eq!(a.center_local, b.center_local);
                assert_eq!(a.direction, Vec3::Z);
                for s in &spans {
                    for y in s.low..=s.high {
                        let p = IVec3::new(s.x, y, s.z);
                        assert_eq!(a.word(p), b.word(p), "{p:?}");
                    }
                }
            }
            pieces
        };
        check(&[]);
        check(&[(DVec3::ZERO, 0.)]);
        let ligament = (DVec3::new(-1., 0., 0.), 0.);
        let pieces = check(&[ligament, ligament]);
        assert_eq!(pieces.len(), 2);
        assert_eq!(pieces.iter().map(|b| b.cracks.len()).sum::<usize>(), 2);
        for i in 0..12 {
            let q = glam::DQuat::from_rotation_z(f64::from(i) * 0.43)
                * glam::DQuat::from_rotation_y(-0.72);
            let local = q.conjugate() * DVec3::new(0.75, -2.125, -0.5);
            check(&[
                (local - DVec3::Y * 1.8, 1.25),
                (local + DVec3::Y * 1.8, 1.25),
                (local, 6.25),
                ligament,
                (local, 6.25),
            ]);
        }
    }

    #[test]
    fn sphere_erases_nearly_a_billion_native_cells_without_expansion() {
        let n = MAX_COORD as i32;
        let spans: Vec<_> = (-7500..7500).map(|x| Span {
            x, z: 0, low: -n, high: n,
            material: if x < 0 { Material::Stone } else { Material::Wood },
        }).collect();
        let tangent = (DVec3::new(0.5, f64::from(-n), 0.), 0.25);
        let all = (DVec3::ZERO, f64::from(n).powi(2) + 7500f64.powi(2));
        let (pieces, counts) = carve_spheres(
            &spans, &HashSet::new(), Vec3::X, &[tangent, tangent, all, all],
        );
        assert!(pieces.is_empty());
        let half = 7500 * (2 * u64::from(MAX_COORD) + 1);
        assert_eq!(counts[0][Material::Wood as usize], 2);
        assert_eq!(counts[2][Material::Wood as usize], half - 2);
        assert_eq!(counts[2][Material::Stone as usize], half);
        assert_eq!(counts.iter().flatten().sum::<u64>(), 2 * half);
    }

    #[test]
    fn carve_preserves_high_native_words_then_severs_a_saved_crack() {
        let limit = MAX_COORD as i32;
        let p = |x, y| IVec3::new(x, y, -17);
        let mut spans = Vec::new();
        for x in -4..=-3 {
            for (low, high, material) in [(-limit, -1, Material::Stone), (0, limit, Material::Ice)] {
                spans.push(Span { x, z: -17, low, high, material });
            }
        }
        let before = rebuild(&spans, Vec3::Z);
        let seam = [p(-4, 3), p(-4, 4)];
        let internal = [p(-4, 15), p(-3, 15)];
        let cracks = HashSet::from([
            seam,
            internal,
            [p(-4, -17), p(-4, -16)],
            [p(-4, -16), p(-3, -16)],
            [p(-4, -1), p(-4, 0)],
            [p(-4, 0), p(-4, 1)],
        ]);
        let cut = [-limit, -17, -16, -15, 0, limit].map(|y| p(-4, y)).into();
        let pieces = carve(&spans, &cracks, Vec3::Z, &cut);
        assert_eq!(pieces.len(), 1);
        let b = &pieces[0];
        assert_eq!(b.direction, Vec3::Z);
        assert_eq!(b.native_cells(), before.native_cells() - cut.len());
        assert_eq!(b.cracks.as_ref(), &HashSet::from([seam, internal]));
        for y in -limit..=limit {
            for q in [p(-4, y), p(-3, y)] {
                let expected = if cut.contains(&q) { 0 } else { before.word(q) };
                assert_eq!(b.word(q), expected, "{q:?}");
            }
        }
        let mut bytes = Vec::new();
        checkpoint::write(&mut bytes, &pieces, std::iter::empty());
        let (saved, tail) = checkpoint::read(&bytes).unwrap();
        assert!(tail.is_empty());
        let restored = &saved.bodies[0];
        let halves = carve(
            restored.stone.as_deref().unwrap(),
            &restored.cracks,
            restored.direction,
            &HashSet::from([p(-3, 3)]),
        );
        assert_eq!(halves.len(), 2);
        assert_eq!(halves.iter().map(FallingBody::native_cells).sum::<usize>(), b.native_cells() - 1);
        assert!(halves[0].cracks.is_empty());
        assert_eq!(halves[1].cracks.as_ref(), &HashSet::from([internal]));
        assert_eq!(halves[0].word(p(-4, 3)), before.word(p(-4, 3)));
        assert_eq!(halves[1].word(p(-4, 4)), before.word(p(-4, 4)));
    }

    #[test]
    fn carving_the_last_bridge_preserves_local_offsets_and_shares_identical_payloads() {
        let mut spans = Vec::new();
        let mut cut = HashSet::new();
        for x in -16..32 {
            if (0..16).contains(&x) {
                spans.push(Span { x, z: -8, low: 0, high: 0, material: Material::Wood });
                cut.insert(IVec3::new(x, 0, -8));
            } else {
                for z in -16..0 {
                    for (low, high, material) in [(-32, 6, Material::Stone), (7, 31, Material::Wood)] {
                        spans.push(Span { x, z, low, high, material });
                    }
                }
            }
        }
        let mut twins = carve(&spans, &HashSet::new(), Vec3::X, &cut);
        assert_eq!(twins.len(), 2);
        FallingBody::share_payloads(&mut twins);
        assert_eq!(twins[0].grids.cells.as_ptr(), twins[1].grids.cells.as_ptr());
        for (i, b) in twins.iter().enumerate() {
            assert_eq!(b.native_cells(), MIN_CELLS);
            assert!(b.stone.is_some());
            assert!(cut.iter().all(|&p| b.word(p) == 0));
            let x = [-1, 16][i];
            assert_eq!(b.blocking_cell(IVec3::new(x, 6, -8)), Some(Material::Stone));
            assert_eq!(b.blocking_cell(IVec3::new(x, 7, -8)), Some(Material::Wood));
        }
    }

    #[test]
    fn carve_respects_a_cracked_side_and_distinguishes_complete_removal() {
        let spans = [-1, 0].map(|x| Span { x, z: 0, low: 0, high: 2, material: Material::Stone });
        let cracks = [0, 1].map(|y| [IVec3::new(-1, y, 0), IVec3::new(0, y, 0)]).into();
        let cut = HashSet::from([IVec3::new(-1, 2, 0)]);
        let pieces = carve(&spans, &cracks, Vec3::X, &cut);
        assert_eq!(pieces.len(), 2);
        assert_eq!(pieces[0].native_cells(), 2);
        assert_eq!(pieces[1].native_cells(), 3);
        assert!(pieces.iter().all(|b| b.cracks.is_empty() && b.stone.is_none()));
        let all = (-1..=0).flat_map(|x| (0..=2).map(move |y| IVec3::new(x, y, 0))).collect();
        assert!(carve(&spans, &cracks, Vec3::X, &all).is_empty());
    }

    #[test]
    #[ignore = "mixed material wall, exact release and two subsequent cuts"]
    fn compact_body_carve_pressure() {
        use std::time::Instant;
        let mut spans = Vec::new();
        for x in -320..320 {
            for z in -16..16 {
                for (low, high, material) in [
                    (0, 135, Material::Stone),
                    (136, 255, Material::Soil),
                    (256, 391, Material::Wood),
                    (392, 511, Material::Ice),
                ] {
                    spans.push(Span { x, z, low, high, material });
                }
            }
        }
        let count = 640 * 32 * 512;
        let mut runs: Vec<_> = Input::Local(&spans).iter().collect();
        runs.reverse();
        let notch: HashSet<_> = (31..35)
            .flat_map(|x| (119..152).flat_map(move |y| (0..16).map(move |z| IVec3::new(x, y, z))))
            .collect();
        let slice: HashSet<_> = (0..512)
            .flat_map(|y| (-16..16).map(move |z| IVec3::new(0, y, z)))
            .collect();
        let edge = voxel_size() as f32;
        let words = Material::ALL.map(|m| (linear_rgb(m.color()).packed() & 0xffffff) | ((m as u32) << 24));
        let mut samples = [[0.; 5]; 3];
        for sample in &mut samples {
            let t = Instant::now();
            let expanded = stone_bricks::expanded(&spans, &words, edge);
            sample[0] = t.elapsed().as_secs_f64() * 1000.;
            let t = Instant::now();
            let (packed, index) = stone_bricks::pack(&spans, &words, edge);
            sample[1] = t.elapsed().as_secs_f64() * 1000.;
            assert_eq!(expanded.cells, packed.cells);
            assert_eq!(expanded.grid.len(), index.len());
            assert!(expanded.grid.iter().zip(&packed.grid).all(|(a, b)| a.block() == b.block()));

            let t = Instant::now();
            let source = FallingBody::pack(
                Cell::default(),
                None,
                count,
                std::iter::empty(),
                Some(Input::World(&runs)),
                Vec3::ZERO,
                0,
                Some(Vec3::X),
            );
            sample[2] = t.elapsed().as_secs_f64() * 1000.;
            assert_eq!(source.stone.as_deref(), Some(spans.as_slice()));
            assert_eq!(source.grids.cells, expanded.cells);
            let t = Instant::now();
            let first = carve(&spans, &source.cracks, source.direction, &notch);
            sample[3] = t.elapsed().as_secs_f64() * 1000.;
            assert_eq!(first.len(), 1);
            assert_eq!(first[0].native_cells(), count - notch.len());
            let t = Instant::now();
            let mut pieces = carve(
                first[0].stone.as_deref().unwrap(),
                &first[0].cracks,
                first[0].direction,
                &slice,
            );
            FallingBody::share_payloads(&mut pieces);
            sample[4] = t.elapsed().as_secs_f64() * 1000.;
            assert_eq!(pieces.len(), 2);
            assert_eq!(pieces.iter().map(FallingBody::native_cells).sum::<usize>(),
                count - notch.len() - slice.len());
            for b in &pieces {
                assert!(b.stone.is_some());
                assert!(notch.iter().chain(&slice).all(|&p| b.word(p) == 0));
                assert!(b.grids.cells.len() < 128 * 1024);
            }
        }
        let medians: [f64; 5] = std::array::from_fn(|i| {
            let mut column = samples.map(|s| s[i]);
            column.sort_unstable_by(f64::total_cmp);
            column[1]
        });
        eprintln!(
            "{count} voxels, {} runs, cuts {} + {}, median CPU ms [expanded layers, packed + index, release packing, notch, split] {medians:?}",
            spans.len(), notch.len(), slice.len()
        );
    }

    #[test]
    fn sparse_joint_only_charges_intact_crossings() {
        let spans = [
            Span {
                material: Material::Stone,
                x: 0,
                z: 0,
                low: 0,
                high: 8,
            },
            Span {
                material: Material::Stone,
                x: 1,
                z: 0,
                low: 0,
                high: 1,
            },
            Span {
                material: Material::Stone,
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
                        material: Material::Stone,
                        x,
                        z,
                        low: -64,
                        high: 2,
                    });
                    spans.push(Span {
                        material: Material::Stone,
                        x,
                        z,
                        low: 4,
                        high: 63,
                    });
                } else {
                    spans.push(Span {
                        material: Material::Stone,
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
                    material: Material::Stone,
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
                material: Material::Stone,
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
    if crate::flags::enabled("FRONTIER_IMPACT_JOINTS", false) {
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

#[test]
#[ignore = "generated quarry extraction through rigid impact, one size at a time"]
fn generated_quarry_scale() {
    use frontier_world::{FbmParams, FbmRecipe, FbmTerrain};
    use std::time::{Duration, Instant};

    let only = std::env::var("FRONTIER_QUARRY_CELLS")
        .ok()
        .map(|s| s.parse::<usize>().expect("expected an integer cell count"));
    let mut cases = 0;
    for (nx, nz, height) in [
        (200, 50, 100),
        (500, 100, 200),
        (1000, 200, 500),
        (1600, 320, 800),
    ] {
        let count = (nx * nz * height) as usize;
        if only.is_some_and(|n| n != count) {
            continue;
        }
        cases += 1;
        let start = Instant::now();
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
        let mut world = World::from_fbm_terrain(terrain);
        // Same generated mountain as world::stone_cuts. Leave an intact
        // central pillar over a metre of clearance until the measured cut.
        let base = 8000;
        let gap = 16;
        let point = |x: i64, dy: i64, z: i64| Cell {
            x: 30000 + x - nx / 2,
            y: base + dy,
            z: -4000 + z - nz / 2,
        };
        let mut cuts = Vec::new();
        for x in -1..=nx {
            for z in -1..=nz {
                if x < 0 || x == nx || z < 0 || z == nz {
                    cuts.push((point(x, -gap, z), base + height));
                } else if (x, z) != (nx / 2, nz / 2) {
                    cuts.push((point(x, -gap, z), base - 1));
                }
            }
        }
        world.cut_stone_columns(&cuts).unwrap();
        drop(cuts);
        world.replay_terrain_edits(
            (0..nx).flat_map(|x| (0..nz).map(move |z| (point(x, height, z), Material::Air))),
        );
        let pillar = point(nx / 2, -gap, nz / 2);
        assert_eq!(world.material(pillar), Material::Stone);
        let setup = start.elapsed();
        let t = Instant::now();
        let seeds = world.cut_stone_columns(&[(pillar, base - 1)]).unwrap();
        let cut = t.elapsed();
        let t = Instant::now();
        let (mut terrain, plants) = world.detach_packed(&seeds);
        let support = t.elapsed();
        assert!(plants.is_empty());
        assert_eq!(terrain.len(), 1);
        let piece = terrain.pop().unwrap();
        assert_eq!(piece.len(), count);
        let runs = piece.runs().len();
        let t = Instant::now();
        let body = FallingBody::from_runs(piece, Vec3::ZERO);
        let pack = t.elapsed();
        let mass = f64::from(body.mass);
        let start_y = body.center.y;
        eprintln!("quarry cells={count} setup={setup:?} cut={cut:?} support={support:?} pack={pack:?} runs={runs} bricks={} words={} overrides={}", body.grids.grid.len(), body.grids.cells.len(), world.terrain_edits().len());
        let mut bodies = vec![body];
        let mut contacts = contacts::SettledBodies::default();
        let mut fractures = fracture::Fractures::default();
        let mut steps = Vec::new();
        let mut solve = Duration::ZERO;
        let mut fracture = Duration::ZERO;
        let mut first_impact = None;
        let mut removed = 0;
        for frame in 1..=300 {
            let t = Instant::now();
            contacts.advance(&mut bodies, &world, 1. / 60.);
            let step = t.elapsed();
            steps.push(step);
            let t = Instant::now();
            removed += impact::apply(
                &mut contacts.impacts,
                &mut world,
                &mut bodies,
                &mut fractures,
            )
            .len();
            solve += t.elapsed();
            if fractures.ledger.input_j > 0. && first_impact.is_none() {
                first_impact = Some(frame);
                eprintln!("quarry cells={count} impact_frame={frame} first_impact_j={} drop_m={:.4} contact_step={step:?}", fractures.ledger.input_j, start_y - bodies[0].center.y);
            }
            let t = Instant::now();
            fractures.finish(&mut bodies);
            fracture += t.elapsed();
            if bodies.iter().all(FallingBody::sleeping) {
                break;
            }
        }
        steps.sort_unstable();
        let asleep = bodies.iter().filter(|b| b.sleeping()).count();
        eprintln!("quarry cells={count} frames={} bodies={} asleep={asleep} removed={removed} contacts_p50={:?} contacts_p95={:?} contacts_max={:?} impact_solve={solve:?} fracture_wait={fracture:?}", steps.len(), bodies.len(), steps[steps.len()/2], steps[steps.len()*95/100], steps.last().unwrap());
        assert_eq!(asleep, bodies.len(), "unsettled quarry at {count} cells");
        assert!(
            first_impact.is_some(),
            "no measured impact at {count} cells"
        );
        assert_eq!(
            count,
            bodies.iter().map(FallingBody::native_cells).sum::<usize>()
        );
        assert!(bodies
            .iter()
            .all(|b| b.center.is_finite() && b.velocity.is_finite()));
        let after: f64 = bodies.iter().map(|b| f64::from(b.mass)).sum();
        assert!((after / mass - 1.).abs() < 1e-6);
    }
    assert_ne!(cases, 0, "unknown FRONTIER_QUARRY_CELLS size");
}
