//! Persistent, globally ordered terrain overrides. Snapshots share leaves,
//! so a new cut copies only a short directory and the leaves it changes.
use crate::{Cell, Material};
use std::{ops::Index, slice, sync::Arc};

const LEAF_CAPACITY: usize = 512;
type Edit = (Cell, Material);

// X is already ordered by the leaf directory. These are inclusive.
#[derive(Clone, Copy, Debug)]
struct BlockerSpan {
    y: [i64; 2],
    z: [i64; 2],
}

impl BlockerSpan {
    const EMPTY: Self = Self { y: [i64::MAX, i64::MIN], z: [i64::MAX, i64::MIN] };

    fn include(&mut self, c: Cell) {
        self.y = [self.y[0].min(c.y), self.y[1].max(c.y)];
        self.z = [self.z[0].min(c.z), self.z[1].max(c.z)];
    }

    fn intersects(self, lo: Cell, hi: Cell) -> bool {
        self.y[0] <= hi.y && self.y[1] >= lo.y && self.z[0] <= hi.z && self.z[1] >= lo.z
    }
}

#[derive(Clone, Debug)]
struct Contents {
    ordered: Vec<Edit>,
    // Zero marks an empty slot. The other values are one-based indices into
    // ordered. Native ray and collision queries need just one material.
    slots: Vec<u16>,
    water: usize,
    blockers: BlockerSpan,
}

impl Contents {
    fn new(ordered: Vec<Edit>) -> Self {
        let mut data = Self {
            ordered,
            slots: Vec::new(),
            water: 0,
            blockers: BlockerSpan::EMPTY,
        };
        data.index();
        data
    }

    fn slot(&self, cell: Cell) -> usize {
        let x = (cell.x as u64).wrapping_mul(0x9e37_79b1_85eb_ca87);
        let y = (cell.y as u64).wrapping_mul(0xc2b2_ae3d_27d4_eb4f);
        let z = (cell.z as u64).wrapping_mul(0x1656_67b1_9e37_79f9);
        let mix = x ^ y.rotate_left(19) ^ z.rotate_left(41);
        let mask = self.slots.len() - 1;
        let mut slot = (mix ^ (mix >> 32)) as usize & mask;
        loop {
            let entry = self.slots[slot] as usize;
            if entry == 0 || self.ordered[entry - 1].0 == cell {
                return slot;
            }
            slot = (slot + 1) & mask;
        }
    }

    fn index(&mut self) {
        let capacity = (2 * self.ordered.len()).max(8).next_power_of_two();
        self.slots.clear();
        self.slots.resize(capacity, 0);
        self.water = 0;
        self.blockers = BlockerSpan::EMPTY;
        for (i, &(cell, material)) in self.ordered.iter().enumerate() {
            self.water += usize::from(material == Material::Water);
            if material.is_blocking() { self.blockers.include(cell); }
            let slot = self.slot(cell);
            self.slots[slot] = i as u16 + 1;
        }
    }

    fn insert_new(&mut self, edit: Edit) {
        let i = self.ordered.partition_point(|e| e.0 < edit.0);
        if i != self.ordered.len() {
            for entry in &mut self.slots {
                if usize::from(*entry) > i {
                    *entry += 1;
                }
            }
        }
        self.ordered.insert(i, edit);
        if self.ordered.len() * 2 > self.slots.len() {
            self.index();
        } else {
            self.water += usize::from(edit.1 == Material::Water);
            if edit.1.is_blocking() { self.blockers.include(edit.0); }
            let slot = self.slot(edit.0);
            self.slots[slot] = i as u16 + 1;
        }
    }
}

#[derive(Clone, Debug)]
struct Leaf {
    last: Cell,
    data: Arc<Contents>,
}

impl Leaf {
    fn new(edits: Vec<Edit>) -> Self {
        Self {
            last: edits.last().unwrap().0,
            data: Arc::new(Contents::new(edits)),
        }
    }
}

#[derive(Clone, Debug, Default)]
pub(crate) struct TerrainEdits {
    leaves: Vec<Leaf>,
    count: usize,
    water: usize,
    blocking: usize,
    // Inclusive endpoints are also point edits. This keeps the spatial
    // index, native profile edges and column invalidation proportional to
    // the number of runs, while newer point writes can refill any voxel.
    pub(crate) cavities: Arc<Vec<Cavity>>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub(crate) struct Cavity {
    pub x: i64,
    pub z: i64,
    pub low: i64,
    pub high: i64,
}

impl Cavity {
    pub fn endpoints(self) -> [Cell; 2] {
        [self.low, self.high].map(|y| Cell { x: self.x, y, z: self.z })
    }
}

impl TerrainEdits {
    pub fn is_empty(&self) -> bool {
        self.count == 0
    }

    pub fn has_blockers(&self) -> bool {
        self.blocking != 0
    }

    fn leaf(&self, cell: &Cell) -> usize {
        self.leaves.partition_point(|leaf| leaf.last < *cell)
    }

    pub fn get(&self, cell: &Cell) -> Option<&Material> {
        self.point(cell).or_else(|| {
            let n = self.cavities.partition_point(|s| (s.x, s.z, s.low) <= (cell.x, cell.z, cell.y));
            let s = self.cavities.get(n.checked_sub(1)?)?;
            (s.x == cell.x && s.z == cell.z && cell.y <= s.high).then_some(&Material::Air)
        })
    }

    pub fn overlaps_void(&self, x: i64, z: i64, low: i64, high: i64) -> bool {
        let n = self.cavities.partition_point(|c| (c.x,c.z,c.high) < (x,z,low));
        self.cavities.get(n).is_some_and(|c| c.x == x && c.z == z && c.low <= high)
    }

    pub(crate) fn point(&self, cell: &Cell) -> Option<&Material> {
        let leaf = self.leaves.get(self.leaf(cell))?;
        let data = &leaf.data;
        let index = data.slots[data.slot(*cell)].checked_sub(1)?;
        Some(&data.ordered[usize::from(index)].1)
    }

    /// Conservative rejection for a half-open native box. Points are
    /// ordered X,Y,Z, cavities X,Z,Y. Only the first overlapping key in
    /// each index is needed to disprove a possible intersection.
    pub(crate) fn may_intersect(&self, lo: Cell, hi: Cell) -> bool {
        let cavity = self.cavities.partition_point(|c| c.x < lo.x);
        if self.cavities.get(cavity).is_some_and(|c| c.x < hi.x) {
            return true;
        }
        let Some(leaf) = self.leaves.get(self.leaf(&lo)) else {
            return false;
        };
        let points = &leaf.data.ordered;
        let i = points.partition_point(|(c, _)| *c < lo);
        let last = Cell { x: hi.x - 1, y: hi.y - 1, z: hi.z - 1 };
        points.get(i).is_some_and(|(c, _)| *c <= last)
    }

    pub fn contains_key(&self, cell: &Cell) -> bool {
        self.get(cell).is_some()
    }

    // Placed water also lives in terrain snapshots. Skip unrelated leaves
    // by key and dry leaves by count. Running out of work budget must
    // request a narrow-phase check, never discard a possible contact.
    pub(crate) fn may_touch_water(&self, lo: Cell, hi: Cell) -> bool {
        if self.water == 0 { return false; }
        self.may_touch(lo, hi, 1024, |leaf| leaf.water != 0, |m| m == Material::Water)
    }

    pub(crate) fn may_touch_blocker(&self, lo: Cell, hi: Cell) -> bool {
        if !self.has_blockers() { return false; }
        self.may_touch(lo, hi, 256, |leaf| leaf.blockers.intersects(lo, hi), Material::is_blocking)
    }

    fn may_touch(
        &self, lo: Cell, hi: Cell, mut budget: usize,
        possible: impl Fn(&Contents) -> bool, accepts: impl Fn(Material) -> bool,
    ) -> bool {
        let begin = self.leaf(&lo);
        let end = (self.leaf(&hi) + 1).min(self.leaves.len());
        for leaf in &self.leaves[begin..end] {
            if budget == 0 { return true; }
            budget -= 1;
            if !possible(&leaf.data) { continue; }
            let entries = &leaf.data.ordered;
            let first = entries.partition_point(|e| e.0 < lo);
            let last = entries.partition_point(|e| e.0 <= hi);
            for &(c, material) in &entries[first..last] {
                if budget == 0 { return true; }
                budget -= 1;
                if accepts(material)
                    && (lo.y..=hi.y).contains(&c.y)
                    && (lo.z..=hi.z).contains(&c.z)
                {
                    return true;
                }
            }
        }
        false
    }

    pub fn keys(&self) -> impl Iterator<Item = &Cell> {
        self.iter().map(|(cell, _)| cell)
    }

    pub fn keys_between(&self, first: Cell, last: Cell) -> impl Iterator<Item = &Cell> {
        let begin = self.leaf(&first);
        let end = (self.leaf(&last) + 1).min(self.leaves.len());
        self.leaves[begin..end].iter().flat_map(move |leaf| {
            let entries = &leaf.data.ordered;
            let lo = entries.partition_point(|e| e.0 < first);
            let hi = entries.partition_point(|e| e.0 <= last);
            entries[lo..hi].iter().map(|e| &e.0)
        })
    }

    pub fn leaves(&self) -> impl ExactSizeIterator<Item = &[Edit]> {
        self.leaves.iter().map(|leaf| leaf.data.ordered.as_slice())
    }

    pub fn iter(&self) -> impl ExactSizeIterator<Item = (&Cell, &Material)> {
        Entries {
            leaves: self.leaves.iter(),
            items: [].iter(),
            remaining: self.count,
        }
    }

    /// Every cell in a disconnected component is distinct and receives the
    /// same material. No ordering between writes or duplicate resolution.
    pub fn clear_disjoint(&mut self, cells: &mut [Cell]) {
        if cells.len() < LEAF_CAPACITY {
            for &c in cells.iter() { self.insert((c,Material::Air)); }
        } else {
            cells.sort_unstable();
            debug_assert!(cells.windows(2).all(|w| w[0] < w[1]));
            let updates:Vec<_> = cells.iter().map(|&c|(c,Material::Air)).collect();
            self.merge(&updates);
        }
    }

    pub fn extend(&mut self, mut updates: Vec<Edit>) {
        if updates.len() < LEAF_CAPACITY {
            for edit in updates {
                self.insert(edit);
            }
            return;
        }
        Self::sort_updates(&mut updates);
        self.merge(&updates);
    }

    pub fn sort_updates(updates: &mut Vec<Edit>) {
        updates.sort_by_key(|e| e.0);
        updates.dedup_by(|new, prior| {
            let same_cell = new.0 == prior.0;
            if same_cell {
                prior.1 = new.1;
            }
            same_cell
        });
    }

    fn insert(&mut self, edit: Edit) {
        self.water += usize::from(edit.1 == Material::Water);
        self.blocking += usize::from(edit.1.is_blocking());
        let index = self.leaf(&edit.0);
        if index == self.leaves.len() {
            if let Some(last) = self
                .leaves
                .last_mut()
                .filter(|l| l.data.ordered.len() < LEAF_CAPACITY)
            {
                Arc::make_mut(&mut last.data).insert_new(edit);
                last.last = edit.0;
            } else {
                self.leaves.push(Leaf::new(vec![edit]));
            }
            self.count += 1;
            return;
        }
        let leaf = &mut self.leaves[index];
        let values = Arc::make_mut(&mut leaf.data);
        let entry = values.slots[values.slot(edit.0)];
        if entry != 0 {
            let material = &mut values.ordered[usize::from(entry - 1)].1;
            self.water -= usize::from(*material == Material::Water);
            self.blocking -= usize::from(material.is_blocking());
            let was_blocking = material.is_blocking();
            values.water -= usize::from(*material == Material::Water);
            values.water += usize::from(edit.1 == Material::Water);
            *material = edit.1;
            if edit.1.is_blocking() {
                values.blockers.include(edit.0);
            } else if was_blocking
                && (values.blockers.y.contains(&edit.0.y) || values.blockers.z.contains(&edit.0.z))
            {
                // Removing the last nearby block must restore the distant
                // exclusion. Only a boundary removal can shrink this leaf.
                values.blockers = BlockerSpan::EMPTY;
                for &(c, m) in &values.ordered {
                    if m.is_blocking() { values.blockers.include(c); }
                }
            }
            return;
        }
        self.count += 1;
        if values.ordered.len() < LEAF_CAPACITY {
            values.insert_new(edit);
            return;
        }
        let mut right = Leaf::new(values.ordered.split_off(LEAF_CAPACITY / 2));
        leaf.last = values.ordered.last().unwrap().0;
        values.index();
        if edit.0 > leaf.last {
            Arc::make_mut(&mut right.data).insert_new(edit);
        } else {
            values.insert_new(edit);
        }
        self.leaves.insert(index + 1, right);
    }

    // Replay and excavation can deliver hundreds of thousands of edits in
    // one revision. Merge each affected sorted range once.
    fn merge(&mut self, mut updates: &[Edit]) {
        let mut leaves = Vec::with_capacity(self.leaves.len() + updates.len() / LEAF_CAPACITY);
        for leaf in self.leaves.drain(..) {
            let end = updates.partition_point(|e| e.0 <= leaf.last);
            if end == 0 {
                leaves.push(leaf);
                continue;
            }
            let (changed, rest) = updates.split_at(end);
            updates = rest;
            let mut source = leaf.data.ordered.as_slice();
            let mut merged = Vec::with_capacity(source.len() + changed.len());
            for &replacement in changed {
                self.water += usize::from(replacement.1 == Material::Water);
                self.blocking += usize::from(replacement.1.is_blocking());
                while source.first().is_some_and(|e| e.0 < replacement.0) {
                    merged.push(source[0]);
                    source = &source[1..];
                }
                if source.first().is_some_and(|e| e.0 == replacement.0) {
                    self.water -= usize::from(source[0].1 == Material::Water);
                    self.blocking -= usize::from(source[0].1.is_blocking());
                    source = &source[1..];
                } else {
                    self.count += 1;
                }
                merged.push(replacement);
            }
            merged.extend_from_slice(source);
            let pages = merged.len().div_ceil(LEAF_CAPACITY);
            leaves.extend(
                merged
                    .chunks(merged.len().div_ceil(pages))
                    .map(|part| Leaf::new(part.to_vec())),
            );
        }
        self.count += updates.len();
        self.water += updates.iter().filter(|e| e.1 == Material::Water).count();
        self.blocking += updates.iter().filter(|e| e.1.is_blocking()).count();
        if let Some(last) = leaves.last_mut().filter(|_| !updates.is_empty()) {
            let n = updates.len().min(LEAF_CAPACITY - last.data.ordered.len());
            if n != 0 {
                let data = Arc::make_mut(&mut last.data);
                data.ordered.extend_from_slice(&updates[..n]);
                data.index();
                last.last = updates[n - 1].0;
                updates = &updates[n..];
            }
        }
        leaves.extend(
            updates
                .chunks(LEAF_CAPACITY)
                .map(|part| Leaf::new(part.to_vec())),
        );
        self.leaves = leaves;
    }
}

struct Entries<'a> {
    leaves: slice::Iter<'a, Leaf>,
    items: slice::Iter<'a, Edit>,
    remaining: usize,
}

impl<'a> Iterator for Entries<'a> {
    type Item = (&'a Cell, &'a Material);
    fn next(&mut self) -> Option<Self::Item> {
        loop {
            if let Some((cell, material)) = self.items.next() {
                self.remaining -= 1;
                return Some((cell, material));
            }
            self.items = self.leaves.next()?.data.ordered.iter();
        }
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        (self.remaining, Some(self.remaining))
    }
}

impl ExactSizeIterator for Entries<'_> {}

impl Index<&Cell> for TerrainEdits {
    type Output = Material;
    fn index(&self, cell: &Cell) -> &Self::Output {
        self.get(cell).expect("indexed terrain override")
    }
}

impl PartialEq for TerrainEdits {
    fn eq(&self, other: &Self) -> bool {
        self.count == other.count && self.cavities == other.cavities && self.iter().eq(other.iter())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    #[test]
    fn snapshots_and_order_match_independent_maps_after_splits_and_bulk_replay() {
        let mut edits = TerrainEdits::default();
        let mut reference = BTreeMap::new();
        let mut random = 83u64;
        let mut snapshots = Vec::new();
        for batch in [0, 1, 512, 1936, 80, 4000, 1, 9000] {
            let mut changes = Vec::new();
            for _ in 0..batch {
                random = random.wrapping_mul(6364136223846793005).wrapping_add(1);
                let cell = Cell {
                    x: ((random >> 32) % 61) as i64 - 30,
                    y: ((random >> 41) % 11) as i64 - 5,
                    z: ((random >> 48) % 7) as i64 - 3,
                };
                changes.push((cell, Material::ALL[random as usize % Material::ALL.len()]));
            }
            changes.extend([
                (
                    Cell {
                        x: i64::MIN,
                        y: i64::MAX,
                        z: 0,
                    },
                    Material::Wood,
                ),
                (
                    Cell {
                        x: i64::MAX,
                        y: i64::MIN,
                        z: 0,
                    },
                    Material::Ice,
                ),
            ]);
            reference.extend(changes.iter().copied());
            edits.extend(changes);
            snapshots.push((edits.clone(), reference.clone()));
        }
        for (snapshot, expected) in snapshots {
            assert_eq!(snapshot.iter().len(), expected.len());
            assert_eq!(snapshot.water, expected.values().filter(|&&m| m == Material::Water).count());
            assert_eq!(snapshot.blocking, expected.values().filter(|m| m.is_blocking()).count());
            assert!(snapshot.iter().eq(expected.iter()));
            assert!(snapshot
                .leaves
                .iter()
                .all(|l| l.data.ordered.len() <= LEAF_CAPACITY));
            for (key, material) in expected {
                assert_eq!(snapshot.get(&key), Some(&material));
                assert_eq!(snapshot.may_touch_water(key, key), material == Material::Water);
                assert_eq!(snapshot.may_touch_blocker(key, key), material.is_blocking());
            }
        }
    }

    #[test]
    fn a_local_edit_clones_only_its_leaf_and_preserves_old_snapshot() {
        let mut source = TerrainEdits::default();
        let key = |x| Cell { x, y: 0, z: -1 };
        source.extend((0..16384).map(|x| (key(x), Material::Air)).collect());
        let mut live = source.clone();
        live.extend(vec![(key(771), Material::Stone)]);
        assert_eq!(source.get(&key(771)), Some(&Material::Air));
        assert_eq!(live.get(&key(771)), Some(&Material::Stone));
        let copied = source
            .leaves
            .iter()
            .zip(&live.leaves)
            .filter(|(a, b)| !Arc::ptr_eq(&a.data, &b.data))
            .count();
        assert_eq!(copied, 1);
    }
}
