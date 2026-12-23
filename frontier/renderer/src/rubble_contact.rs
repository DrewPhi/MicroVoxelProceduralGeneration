//! Transient native occupancy for water. Model payload offsets can repeat
//! across many bricks. A payload length is neither occupied volume nor work.
use super::*;

pub(crate) type Bounds = [[i64; 2]; 2];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Interval {
    pub column: [i64; 2],
    pub low: i64,
    pub high: i64,
    pub material: Material,
}

#[derive(Clone, Default, Debug, PartialEq, Eq)]
pub(crate) struct Rubble(Arc<[Interval]>);

impl Rubble {
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub fn same(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0) || (self.0.is_empty() && other.0.is_empty())
    }

    pub fn combine(pieces: &[Self]) -> Self {
        let mut nonempty = pieces.iter().filter(|p| !p.is_empty());
        let Some(first) = nonempty.next() else {
            return Self::default();
        };
        if nonempty.next().is_none() {
            return first.clone();
        }
        Self::union(pieces.iter().flat_map(|p| p.0.iter().copied()).collect())
    }

    pub(crate) fn union(mut intervals: Vec<Interval>) -> Self {
        // Ordered, disjoint inclusive runs. All overlaps are blocking.
        intervals.sort_unstable_by_key(|s| (s.column, s.low, s.high, s.material as u8));
        let mut n = 0;
        for i in 0..intervals.len() {
            let mut next = intervals[i];
            if n > 0 {
                let prev = &mut intervals[n - 1];
                if prev.column == next.column {
                    if next.high <= prev.high {
                        continue;
                    }
                    next.low = next.low.max(prev.high + 1);
                    if prev.material == next.material && next.low == prev.high + 1 {
                        prev.high = next.high;
                        continue;
                    }
                }
            }
            intervals[n] = next;
            n += 1;
        }
        intervals.truncate(n);
        Self(intervals.into())
    }

    pub fn changed_columns(&self, other: &Self, mut visit: impl FnMut([i64; 2])) {
        // Both snapshots are ordered by native column. Compare runs only
        // once and visit each changed column once, even for deep cuts.
        let groups = |a: &Interval, b: &Interval| a.column == b.column;
        let mut old = self.0.chunk_by(groups).peekable();
        let mut new = other.0.chunk_by(groups).peekable();
        while let (Some(left), Some(right)) = (old.peek(), new.peek()) {
            match left[0].column.cmp(&right[0].column) {
                std::cmp::Ordering::Less => visit(old.next().unwrap()[0].column),
                std::cmp::Ordering::Greater => visit(new.next().unwrap()[0].column),
                std::cmp::Ordering::Equal => {
                    if left != right {
                        visit(left[0].column);
                    }
                    old.next();
                    new.next();
                }
            }
        }
        for group in old.chain(new) {
            visit(group[0].column);
        }
    }

    pub fn column(&self, column: [i64; 2]) -> &[Interval] {
        let start = self.0.partition_point(|s| s.column < column);
        let rest = &self.0[start..];
        &rest[..rest.partition_point(|s| s.column == column)]
    }

    pub fn material(&self, c: Cell) -> Option<Material> {
        let key = [c.x, c.z];
        let at = self
            .0
            .partition_point(|s| s.column < key || (s.column == key && s.high < c.y));
        self.0
            .get(at)
            .filter(|s| s.column == key && s.low <= c.y)
            .map(|s| s.material)
    }
}

impl FallingBody {
    // Use the same outward rounding as the walking contact broad phase.
    // The vertical range is intentionally unrestricted by current water
    // height. A parcel may meet an overhang from above or from the side.
    fn clipped_bricks(&self, bounds: &[Bounds], mut visit: impl FnMut(Cell, Cell) -> bool) {
        let (origin, rotation) = self.model_pose();
        let edge = voxel_size();
        let pad = edge * 0.001;
        let radius = f64::from(self.radius) + edge;
        let min = Cell::from_meters((self.center - DVec3::splat(radius)).to_array());
        let max = Cell::from_meters((self.center + DVec3::splat(radius)).to_array());
        if !bounds
            .iter()
            .any(|&[[l, t], [r, b]]| min.x < r && max.x >= l && min.z < b && max.z >= t)
        {
            return;
        }
        for grid in &self.grids.grid {
            let (lo, [sx, sy, sz, _]) = grid.block();
            let mut min = DVec3::splat(f64::INFINITY);
            let mut max = DVec3::splat(f64::NEG_INFINITY);
            for corner in 0..8 {
                let p = lo.as_vec3() - Vec3::splat(0.5)
                    + Vec3::new(
                        if corner & 1 != 0 { sx as f32 } else { 0. },
                        if corner & 2 != 0 { sy as f32 } else { 0. },
                        if corner & 4 != 0 { sz as f32 } else { 0. },
                    );
                let point = origin + (rotation * p).as_dvec3() * edge;
                min = min.min(point);
                max = max.max(point);
            }
            let a = Cell::from_meters((min - pad).to_array());
            let b = Cell::from_meters((max + pad).to_array());
            for &[[left, top], [right, bottom]] in bounds {
                let start = Cell {
                    x: a.x.max(left),
                    z: a.z.max(top),
                    ..a
                };
                let end = Cell {
                    x: b.x.min(right - 1),
                    z: b.z.min(bottom - 1),
                    ..b
                };
                if start.x <= end.x && start.z <= end.z && !visit(start, end) {
                    return;
                }
            }
        }
    }

    pub(crate) fn projection_work(&self, bounds: &[Bounds], budget: usize) -> usize {
        // Count clipped candidate samples, stopping as soon as a worker
        // is warranted. Overlapping bricks can only overestimate work.
        let mut samples = 0usize;
        self.clipped_bricks(bounds, |a, b| {
            samples = samples
                .saturating_add(((b.x - a.x + 1) * (b.z - a.z + 1) * (b.y - a.y + 1)) as usize);
            samples < budget
        });
        samples
    }

    pub(crate) fn project_rubble(&self, bounds: &[Bounds]) -> Rubble {
        debug_assert!(self.resting);
        if self.rotation == Quat::IDENTITY {
            if let Some(spans) = &self.stone {
                return self.project_upright(spans, bounds);
            }
        }
        // Sweep X so a rotated mountain never needs a temporary entry for
        // every column of every brick at once. Only one slab is rasterized.
        let mut bricks = Vec::new();
        self.clipped_bricks(bounds, |a, b| {
            bricks.push((a, b));
            true
        });
        bricks.sort_unstable_by_key(|(a, _)| a.x);
        let mut pending = bricks.into_iter().peekable();
        let mut active: Vec<(Cell, Cell)> = Vec::new();
        let mut spans = Vec::new();
        let mut x = 0;
        let collider = self.collider();
        let mut intervals: Vec<Interval> = Vec::new();
        loop {
            active.retain(|(_, b)| b.x >= x);
            if active.is_empty() {
                let Some((start, _)) = pending.peek() else {
                    break;
                };
                x = start.x;
            }
            while let Some(pair) = pending.next_if(|(a, _)| a.x == x) {
                active.push(pair);
            }
            spans.clear();
            for &(a, b) in &active {
                for z in a.z..=b.z {
                    spans.push((z, a.y, b.y));
                }
            }
            spans.sort_unstable();
            for group in spans.chunk_by(|a, b| a.0 == b.0) {
                let mut through = i64::MIN;
                for &(z, lo, hi) in group {
                    for y in lo.max(through + 1)..=hi {
                        let Some(material) = collider.material(Cell { x, y, z }) else {
                            continue;
                        };
                        if let Some(prev) = intervals.last_mut() {
                            if prev.column == [x, z]
                                && prev.high + 1 == y
                                && prev.material == material
                            {
                                prev.high = y;
                                continue;
                            }
                        }
                        intervals.push(Interval {
                            column: [x, z],
                            low: y,
                            high: y,
                            material,
                        });
                    }
                    through = through.max(hi);
                }
            }
            x += 1;
        }
        Rubble(intervals.into())
    }

    fn project_upright(&self, spans: &[rock_runs::Span], bounds: &[Bounds]) -> Rubble {
        // With no rotation the SAT reduces to three independent unit
        // intervals. Compute local coordinates with the collider's exact
        // f32 order, including its tolerance at a grazing cell boundary.
        let edge = voxel_size();
        let origin = Cell::from_meters(self.model_pose().0.to_array());
        let overlap = |axis: usize, world: i64, lo: i32, hi: i32| {
            let offset = ((world as f64 + 0.5) * edge - self.center[axis]) as f32;
            let p = (offset + self.center_local[axis]) / edge as f32;
            let nearest = p.round().clamp(lo as f32, hi as f32);
            (nearest - p).abs() < 1. - 1e-5
                && nearest >= (p - 1. + 1e-5).ceil()
                && nearest <= (p + 1. - 1e-5).floor()
        };
        let mut contacts = Vec::new();
        for &[[l, t], [r, b]] in bounds {
            // Spans are ordered by local (x,z,low). Keep one extra
            // column on both sides for sub-cell translations.
            let left = spans.partition_point(|s| origin.x + i64::from(s.x) < l - 1);
            let right = spans.partition_point(|s| origin.x + i64::from(s.x) <= r);
            for s in &spans[left..right] {
                let cx = origin.x + i64::from(s.x);
                let cz = origin.z + i64::from(s.z);
                if cz < t - 1 || cz > b {
                    continue;
                }
                let mut low = origin.y + i64::from(s.low) - 1;
                let mut high = origin.y + i64::from(s.high) + 1;
                while low <= high && !overlap(1, low, s.low, s.high) {
                    low += 1;
                }
                while low <= high && !overlap(1, high, s.low, s.high) {
                    high -= 1;
                }
                if low > high {
                    continue;
                }
                for x in (cx - 1).max(l)..=(cx + 1).min(r - 1) {
                    if !overlap(0, x, s.x, s.x) {
                        continue;
                    }
                    for z in (cz - 1).max(t)..=(cz + 1).min(b - 1) {
                        if overlap(2, z, s.z, s.z) {
                            contacts.push(Interval {
                                column: [x, z],
                                low,
                                high,
                                material: s.material,
                            });
                        }
                    }
                }
            }
        }
        Rubble::union(contacts)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn packed_dam_schedules_by_footprint_and_matches_the_walking_collider() {
        let mut spans = Vec::new();
        for x in -16..16 {
            for z in -16..16 {
                for (low, high) in [(0, 31), (48, 79)] {
                    spans.push(rock_runs::Span {
                        x,
                        z,
                        low,
                        high,
                        material: Material::Stone,
                    });
                }
            }
        }
        let mut body = rock_runs::rebuild(&spans, Vec3::ZERO);
        body.resting = true;
        body.refresh_axes();
        assert!(body.grids.cells.len() < 65536);
        assert!(body.projection_work(&[[[-40, -40], [40, 40]]], 65536) >= 65536);
        assert_eq!(body.projection_work(&[[[500, 500], [550, 550]]], 65536), 0);
        let clipped = [[[-3, -2], [1, 3]], [[0, -1], [4, 1]]];
        assert!(body.projection_work(&clipped, 65536) < 65536);
        let original = body.project_rubble(&clipped);
        assert_eq!(original.column([0, 0]).len(), 2);
        let edge = voxel_size();
        for (phase, rotation) in [
            (0., Quat::IDENTITY),
            (0.499999, Quat::IDENTITY),
            (
                0.125,
                Quat::from_rotation_x(0.17) * Quat::from_rotation_y(-0.36),
            ),
        ] {
            body.set_model_pose(DVec3::splat((0.5 + phase) * edge), rotation);
            body.refresh_axes();
            let projected = body.project_rubble(&clipped);
            let both = Rubble::combine(&[original.clone(), projected.clone()]);
            for x in -5..6 {
                for z in -4..5 {
                    let inside = clipped
                        .iter()
                        .any(|&[[l, t], [r, b]]| x >= l && x < r && z >= t && z < b);
                    for y in -8..90 {
                        let c = Cell { x, y, z };
                        let expected = if inside {
                            body.collider().material(c)
                        } else {
                            None
                        };
                        assert_eq!(projected.material(c), expected, "phase {phase} {c:?}");
                        assert_eq!(both.material(c), expected.or_else(|| original.material(c)));
                    }
                }
            }
        }
    }
}
