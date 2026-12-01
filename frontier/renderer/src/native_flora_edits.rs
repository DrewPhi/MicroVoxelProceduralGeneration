//! The three flora ray paths share one exact tombstone table. Immutable world
//! leaves keep stable device addresses while cuts replace only their native runs.
//! Header words 0 and 1 contain XYZ bounds and leaf/mask counts. Word 2 points
//! to the ordered leaf directory and mask table. Each directory pair holds the
//! last key and run address, followed by the first key and run count. A run is
//! [x, y, first_z, last_z], inclusive at both ends.
use frontier_world::{Cell, Material, World};
use std::collections::BTreeMap;

type Word = [i32; 4];
const HEADER: usize = 3;
const WORD_BYTES: u64 = size_of::<Word>() as u64;

#[derive(Clone, Copy, Default, PartialEq)]
struct Slot {
    at: usize,
    len: usize,
}

struct Arena {
    end: usize,
    free: BTreeMap<usize, usize>,
}

impl Default for Arena {
    fn default() -> Self {
        Self {
            end: HEADER,
            free: BTreeMap::new(),
        }
    }
}

impl Arena {
    fn release(&mut self, slot: Slot) {
        if slot.len == 0 {
            return;
        }
        let mut start = slot.at;
        let mut end = start + slot.len;
        if let Some((&p, &len)) = self.free.range(..start).next_back() {
            if p + len == start {
                self.free.remove(&p);
                start = p;
            }
        }
        if let Some(len) = self.free.remove(&end) {
            end += len;
        }
        if end == self.end {
            self.end = start;
        } else {
            self.free.insert(start, end - start);
        }
    }
    fn allocate(&mut self, len: usize) -> Slot {
        if len == 0 {
            return Slot::default();
        }
        if let Some((&at, &space)) = self.free.iter().find(|(_, space)| **space >= len) {
            self.free.remove(&at);
            if space > len {
                self.free.insert(at + len, space - len);
            }
            return Slot { at, len };
        }
        let at = self.end;
        self.end += len;
        Slot { at, len }
    }
    fn resize(&mut self, old: Slot, len: usize) -> Slot {
        if old.len >= len {
            self.release(Slot {
                at: old.at + len,
                len: old.len - len,
            });
            if len == 0 {
                return Slot::default();
            }
            return Slot { at: old.at, len };
        }
        self.release(old);
        self.allocate(len)
    }
}

#[derive(Clone, Copy)]
struct Leaf {
    slot: Slot,
    first: [i32; 3],
    last: [i32; 3],
    min: [i32; 3],
    max: [i32; 3],
    count: usize,
}

fn pack(records: &[(Cell, Material)]) -> (Leaf, Vec<Word>) {
    let mut rows: Vec<Word> = Vec::new();
    let mut leaf = Leaf {
        slot: Slot::default(),
        first: [0; 3],
        last: [0; 3],
        min: [i32::MAX; 3],
        max: [i32::MIN; 3],
        count: 0,
    };
    for &(c, _) in records {
        let (Ok(x), Ok(y), Ok(z)) = (i32::try_from(c.x), i32::try_from(c.y), i32::try_from(c.z))
        else {
            continue;
        };
        let p = [x, y, z];
        if leaf.count == 0 {
            leaf.first = p;
        }
        leaf.last = p;
        for d in 0..3 {
            leaf.min[d] = leaf.min[d].min(p[d]);
            leaf.max[d] = leaf.max[d].max(p[d]);
        }
        leaf.count += 1;
        if let Some(r) = rows.last_mut() {
            if r[0] == x && r[1] == y && r[3].checked_add(1) == Some(z) {
                r[3] = z;
                continue;
            }
        }
        rows.push([x, y, z, z]);
    }
    (leaf, rows)
}

#[derive(Default)]
struct Plan {
    writes: Vec<(usize, Vec<Word>)>,
    fresh: bool,
    scanned: usize,
}
impl Plan {
    fn add(&mut self, at: usize, data: Vec<Word>) {
        if !data.is_empty() {
            self.writes.push((at, data));
        }
    }
    fn bytes(&self) -> u64 {
        self.writes
            .iter()
            .map(|(_, d)| d.len() as u64 * WORD_BYTES)
            .sum()
    }
}

struct IndexedLeaf {
    end: Cell,
    identity: (usize, usize),
    data: Leaf,
}

#[derive(Default)]
struct Table {
    // The prior snapshot keeps all slice identities alive through comparison.
    source: Option<World>,
    arena: Arena,
    leaves: Vec<IndexedLeaf>,
    range_words: usize,
    directory: Vec<Word>,
    dir: Slot,
    masks: Slot,
    header: [Word; HEADER],
    flat: bool,
    count: usize,
}

fn root_masks(world: &World) -> (usize, Vec<Word>) {
    let mut sorted: Vec<_> = world
        .tree_masks()
        .filter_map(|((root, kind, rot), m)| {
            if kind >= frontier_world::module_flora::TEMPLATE_COUNT {
                return None;
            }
            Some((
                [
                    i32::try_from(root.x).ok()?,
                    i32::try_from(root.y).ok()?,
                    i32::try_from(root.z).ok()?,
                    kind as i32 | (i32::from(rot) << 5),
                ],
                m,
            ))
        })
        .collect();
    sorted.sort_unstable_by_key(|&(key, _)| key);
    let count = sorted.len();
    let mut rows = vec![[0; 4]; count * 2];
    for (i, (key, m)) in sorted.into_iter().enumerate() {
        rows[2 * i] = key;
        // Exception offsets are relative to the tree-mask block.
        rows[2 * i + 1] = [m.from_y, rows.len() as i32, m.exceptions.len() as i32, 0];
        for chunk in m.exceptions.chunks(4) {
            let mut word = [0; 4];
            for (dst, &value) in word.iter_mut().zip(chunk) {
                *dst = value as i32;
            }
            rows.push(word);
        }
    }
    (count, rows)
}

impl Table {
    // An archive with many shrinking or replaced leaves can strand separated
    // holes. Repack once when the used extent crosses twice the live size.
    fn stage(&mut self, world: &World, limit: usize) -> Plan {
        if self.flat {
            if self
                .source
                .as_ref()
                .is_some_and(|s| s.shares_source_lineage(world) && s.shares_terrain_edits(world))
            {
                return Plan::default();
            }
            *self = Self::default();
            if world.terrain_edits().len() > limit / 2 {
                return self.flat_table(world);
            }
        }
        let mut plan = self.update(world);
        let used = HEADER + self.dir.len + self.masks.len + self.range_words;
        if self.arena.end > used.saturating_mul(2).saturating_add(4096)
            || (self.arena.end > limit && self.arena.end > used)
        {
            *self = Self::default();
            plan = self.update(world);
        }
        if self.arena.end > limit {
            drop(plan);
            *self = Self::default();
            return self.flat_table(world);
        }
        plan
    }
    // A fully scattered archive at the binding limit may fit its native runs
    // but not the directory. Preserve the old single-buffer capacity in that case.
    fn flat_table(&mut self, world: &World) -> Plan {
        let mut rows = vec![[i32::MAX; 4], [i32::MIN; 4]];
        let mut plan = Plan {
            fresh: true,
            ..Default::default()
        };
        for slice in world.terrain_edit_leaves() {
            let (leaf, runs) = pack(slice);
            plan.scanned += slice.len();
            self.count += leaf.count;
            for axis in 0..3 {
                rows[0][axis] = rows[0][axis].min(leaf.min[axis]);
                rows[1][axis] = rows[1][axis].max(leaf.max[axis]);
            }
            rows.extend(runs);
        }
        rows[0][3] = -1 - (rows.len() - 2) as i32;
        let (masks, mask_rows) = root_masks(world);
        rows[1][3] = masks as i32;
        rows.extend(mask_rows);
        self.flat = true;
        self.source = Some(world.clone());
        self.arena.end = rows.len();
        plan.add(0, rows);
        plan
    }

    fn update(&mut self, world: &World) -> Plan {
        let fresh = self.source.is_none();
        let mut plan = Plan {
            fresh,
            ..Default::default()
        };
        let mut header = self.header;
        if self
            .source
            .as_ref()
            .is_none_or(|prior| !prior.shares_terrain_edits(world))
        {
            // Release replaced slots before encoding replacements. Splitting or
            // removing a leaf can reuse the space immediately.
            let mut old = self.leaves.drain(..).peekable();
            let mut prior = Vec::with_capacity(world.terrain_edit_leaves().len());
            for s in world.terrain_edit_leaves() {
                let end = s.last().unwrap().0;
                while old.peek().is_some_and(|l| l.end < end) {
                    self.arena.release(old.next().unwrap().data.slot);
                }
                let matched = if old.peek().is_some_and(|l| l.end == end) {
                    let previous = old.next().unwrap();
                    if previous.identity == (s.as_ptr() as usize, s.len()) {
                        Some(previous.data)
                    } else {
                        self.arena.release(previous.data.slot);
                        None
                    }
                } else {
                    None
                };
                prior.push(matched);
            }
            for previous in old {
                self.arena.release(previous.data.slot);
            }
            self.range_words = 0;
            let mut directory = Vec::with_capacity(prior.len() * 2);
            let mut min = [i32::MAX; 3];
            let mut max = [i32::MIN; 3];
            let mut count = 0;
            self.leaves.reserve(prior.len());
            for (s, old) in world.terrain_edit_leaves().zip(prior) {
                let leaf = old.unwrap_or_else(|| {
                    plan.scanned += s.len();
                    let (mut l, rows) = pack(s);
                    l.slot = self.arena.allocate(rows.len());
                    plan.add(l.slot.at, rows);
                    l
                });
                if leaf.count != 0 {
                    directory.push([
                        leaf.last[0],
                        leaf.last[1],
                        leaf.last[2],
                        leaf.slot.at as i32,
                    ]);
                    directory.push([
                        leaf.first[0],
                        leaf.first[1],
                        leaf.first[2],
                        leaf.slot.len as i32,
                    ]);
                    for d in 0..3 {
                        min[d] = min[d].min(leaf.min[d]);
                        max[d] = max[d].max(leaf.max[d]);
                    }
                    count += leaf.count;
                }
                self.range_words += leaf.slot.len;
                self.leaves.push(IndexedLeaf {
                    end: s.last().unwrap().0,
                    identity: (s.as_ptr() as usize, s.len()),
                    data: leaf,
                });
            }
            self.count = count;
            let old = self.dir;
            self.dir = self.arena.resize(old, directory.len());
            if old.at != self.dir.at || fresh {
                plan.add(self.dir.at, directory.clone());
            } else {
                let mut i = 0;
                while i < directory.len() {
                    if self.directory.get(i) == Some(&directory[i]) {
                        i += 1;
                        continue;
                    }
                    let start = i;
                    i += 1;
                    while i < directory.len() && self.directory.get(i) != Some(&directory[i]) {
                        i += 1
                    }
                    plan.add(self.dir.at + start, directory[start..i].to_vec());
                }
            }
            header[0] = [min[0], min[1], min[2], (directory.len() / 2) as i32];
            header[1][..3].copy_from_slice(&max);
            header[2][0] = self.dir.at as i32;
            self.directory = directory;
        }
        if self.source.as_ref().is_none_or(|prior| {
            prior.tree_masks().len() != world.tree_masks().len()
                || !prior.shares_source_lineage(world)
        }) {
            let (count, rows) = root_masks(world);
            self.masks = self.arena.resize(self.masks, rows.len());
            plan.add(self.masks.at, rows);
            header[1][3] = count as i32;
            header[2][1] = self.masks.at as i32;
        }
        if fresh || header != self.header {
            plan.add(0, header.to_vec());
        }
        self.header = header;
        self.source = Some(world.clone());
        plan
    }
}

#[derive(Default)]
pub(super) struct FloraEdits {
    table: Table,
    buffer: Option<wgpu::Buffer>,
    pub(super) last_upload: u64,
    pub(super) last_copy: u64,
}

impl FloraEdits {
    pub(super) fn bytes(&self) -> u64 {
        self.buffer.as_ref().map_or(0, wgpu::Buffer::size)
    }
    pub(super) fn ready(&self) -> bool {
        self.table.source.is_some() && self.buffer.is_some()
    }
    pub(super) fn count(&self) -> usize {
        self.table.count
    }
    pub(super) fn buffer(&self) -> &wgpu::Buffer {
        self.buffer.as_ref().expect("published flora tombstones")
    }

    pub(super) fn publish(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        world: &World,
    ) -> crate::Result<bool> {
        let limits = device.limits();
        let limit = limits
            .max_buffer_size
            .min(u64::from(limits.max_storage_buffer_binding_size))
            / WORD_BYTES;
        let mut plan = self.table.stage(world, limit as usize);
        let need = self.table.arena.end as u64;
        if need > limit {
            self.table = Table::default();
            return Err(format!(
                "exact vegetation edit table requires {} bytes, device binding limit is {}",
                need * WORD_BYTES,
                limit * WORD_BYTES
            )
            .into());
        }
        let old = self.bytes() / WORD_BYTES;
        let replace = old < need || (plan.fresh && old > need.saturating_mul(2) + 4096);
        self.last_upload = plan.bytes();
        self.last_copy = 0;
        if replace {
            let capacity = if need == HEADER as u64 {
                need
            } else {
                (need + need.div_ceil(8).max(16)).min(limit)
            };
            let buffer = device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("native woody edit directory, runs and masks"),
                size: capacity * WORD_BYTES,
                usage: wgpu::BufferUsages::STORAGE
                    | wgpu::BufferUsages::COPY_SRC
                    | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            if !plan.fresh {
                if let Some(previous) = &self.buffer {
                    let mut encoder =
                        device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
                            label: Some("grow vegetation edit storage"),
                        });
                    self.last_copy = previous.size();
                    encoder.copy_buffer_to_buffer(previous, 0, &buffer, 0, self.last_copy);
                    queue.submit([encoder.finish()]);
                }
            }
            self.buffer = Some(buffer);
        }
        let buffer = self.buffer();
        plan.writes.sort_unstable_by_key(|w| w.0);
        let mut writes = plan.writes.as_slice();
        while let Some((first, words)) = writes.first() {
            let mut len = words.len();
            let mut n = 1;
            while n < writes.len()
                && writes[n].0 == first + len
                && len + writes[n].1.len() <= 16_384
            {
                len += writes[n].1.len();
                n += 1;
            }
            let offset = *first as u64 * WORD_BYTES;
            if n == 1 {
                queue.write_buffer(buffer, offset, bytemuck::cast_slice(words));
            } else {
                let mut upload = queue
                    .write_buffer_with(
                        buffer,
                        offset,
                        wgpu::BufferSize::new(len as u64 * WORD_BYTES).unwrap(),
                    )
                    .expect("valid vegetation upload");
                let mut cursor = 0;
                for (_, words) in &writes[..n] {
                    let bytes = bytemuck::cast_slice(words);
                    upload[cursor..cursor + bytes.len()].copy_from_slice(bytes);
                    cursor += bytes.len();
                }
            }
            writes = &writes[n..];
        }
        Ok(replace)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;

    fn apply(image: &mut Vec<Word>, table: &Table, plan: &Plan) {
        image.resize(table.arena.end, [0; 4]);
        for (at, rows) in &plan.writes {
            image[*at..*at + rows.len()].copy_from_slice(rows);
        }
    }
    fn contains(image: &[Word], p: [i32; 3]) -> bool {
        if image[0][3] < 0 {
            let end = (1 - image[0][3]) as usize;
            let runs = &image[2..end];
            let i = runs.partition_point(|r| [r[0], r[1], r[3]] < p);
            return runs.get(i).is_some_and(|r| r[..3] <= p[..]);
        }
        let count = image[0][3] as usize;
        let start = image[2][0] as usize;
        let directory = &image[start..start + count * 2];
        let mut lo = 0;
        let mut hi = count;
        while lo < hi {
            let m = (lo + hi) / 2;
            if directory[2 * m][..3] < p[..] {
                lo = m + 1
            } else {
                hi = m
            }
        }
        if lo == count {
            return false;
        }
        let a = directory[2 * lo][3] as usize;
        let n = directory[2 * lo + 1][3] as usize;
        let runs = &image[a..a + n];
        let i = runs.partition_point(|r| [r[0], r[1], r[3]] < p);
        runs.get(i).is_some_and(|r| r[..3] <= p[..])
    }
    fn archived(i: i64, spacing: i64) -> Cell {
        Cell {
            x: i / 1000 - 500,
            y: 2048 + i / 100 % 10,
            z: spacing * (i % 100) - 80,
        }
    }
    fn archive(n: i64, spacing: i64) -> World {
        let mut w = World::new(17).with_vegetation().with_module_flora(true);
        w.replay_terrain_edits((0..n).map(|i| (archived(i, spacing), Material::Air)));
        w
    }
    fn stroke(i: i64) -> Vec<(Cell, Material)> {
        (0..8)
            .map(|z| {
                (
                    Cell {
                        x: i * 29 % 997 - 496,
                        y: 2049,
                        z: 1260 + z,
                    },
                    Material::Stone,
                )
            })
            .collect()
    }
    fn mask(world: &mut World) {
        let mut data = b"FVFELL02".to_vec();
        data.extend(world.seed().to_le_bytes());
        data.extend(1u32.to_le_bytes());
        for n in [-16i64, 42, 17] {
            data.extend(n.to_le_bytes());
        }
        data.extend([10, 2]);
        data.extend(4i32.to_le_bytes());
        data.extend(1u32.to_le_bytes());
        let exception = (512u32 << 20) | (515u32 << 10) | 512;
        data.extend(exception.to_le_bytes());
        let (m, _) = world.read_tree_history(&data).unwrap();
        world.restore_tree_history(m);
    }

    #[test]
    fn directory_reuses_only_live_snapshots_and_keeps_range_endpoints_exact() {
        let mut w = archive(10240, 2);
        let mut table = Table::default();
        let mut image = Vec::new();
        let plan = table.stage(&w, usize::MAX);
        apply(&mut image, &table, &plan);
        let old = w.clone();
        for t in 0..9 {
            w.replay_terrain_edits(stroke(t));
            let plan = table.stage(&w, usize::MAX);
            assert!(plan.scanned <= 1024);
            apply(&mut image, &table, &plan);
        }
        for i in 0..10240 {
            let c = archived(i, 2);
            let p = [c.x as i32, c.y as i32, c.z as i32];
            assert!(contains(&image, p));
            assert!(!contains(&image, [p[0], p[1], p[2] + 1]));
        }
        for t in 0..9 {
            for (c, _) in stroke(t) {
                assert!(contains(&image, [c.x as i32, c.y as i32, c.z as i32]));
            }
        }
        let plan = table.stage(&old, usize::MAX);
        apply(&mut image, &table, &plan);
        for t in 0..9 {
            let c = stroke(t)[0].0;
            assert!(!contains(&image, [c.x as i32, c.y as i32, c.z as i32]));
        }
        let mut mixed = w.clone();
        mixed.replay_terrain_edits(
            [
                i64::from(i32::MIN) - 1,
                i64::from(i32::MAX) + 1,
                i64::from(i32::MIN),
                i64::from(i32::MAX),
            ]
            .map(|z| (Cell { x: -5, y: 1000, z }, Material::Wood)),
        );
        let plan = table.stage(&mixed, usize::MAX);
        apply(&mut image, &table, &plan);
        assert_eq!(table.count, w.terrain_edits().count() + 2);
        assert!(contains(&image, [-5, 1000, i32::MAX]));
        assert!(contains(&image, [-5, 1000, i32::MIN]));
        mask(&mut mixed);
        let plan = table.stage(&mixed, usize::MAX);
        assert_eq!(plan.scanned, 0);
        apply(&mut image, &table, &plan);
        let root = image[2][1] as usize;
        assert_eq!(image[root], [-16, 42, 17, 74]);
        assert_eq!(image[root + 1], [4, 2, 1, 0]);
        assert_eq!(image[root + 2][0], (512 << 20) | (515 << 10) | 512);
        assert_eq!(table.stage(&mixed, usize::MAX).bytes(), 0);
        let plan = table.stage(&World::new(888), usize::MAX);
        apply(&mut image, &table, &plan);
        assert_eq!(table.count, 0);
        assert_eq!(image[1][3], 0);
        assert_eq!(table.arena.end, HEADER);
    }

    #[test]
    fn directory_overhead_never_reduces_the_old_device_edit_capacity() {
        let mut world = archive(4096, 2);
        mask(&mut world);
        let limit = 2 + 4096 + 3;
        let mut table = Table::default();
        let plan = table.stage(&world, limit);
        assert!(table.flat);
        assert_eq!(table.arena.end, limit);
        let mut image = Vec::new();
        apply(&mut image, &table, &plan);
        for i in 0..4096 {
            let c = archived(i, 2);
            let p = [c.x as i32, c.y as i32, c.z as i32];
            assert!(contains(&image, p));
            assert!(!contains(&image, [p[0], p[1], p[2] + 1]));
        }
        assert_eq!(image[4098], [-16, 42, 17, 74]);
        assert_eq!(table.stage(&world, limit).bytes(), 0);
    }

    fn old_publication(world: &World) -> Vec<Word> {
        let mut rows = vec![[i32::MAX; 4], [i32::MIN; 4]];
        for (c, _) in world.terrain_edits() {
            let (Ok(x), Ok(y), Ok(z)) =
                (i32::try_from(c.x), i32::try_from(c.y), i32::try_from(c.z))
            else {
                continue;
            };
            let p = [x, y, z, 0];
            for j in 0..3 {
                rows[0][j] = rows[0][j].min(p[j]);
                rows[1][j] = rows[1][j].max(p[j]);
            }
            rows.push(p);
        }
        rows[0][3] = (rows.len() - 2) as i32;
        rows[1][3] = 0;
        rows
    }

    #[test]
    #[ignore = "million-edit contiguous and scattered archives, incremental publication bytes and CPU time"]
    fn million_archived_flora_tombstones_upload_only_changed_leaves() {
        for spacing in [1, 2] {
            let mut w = archive(1_000_000, spacing);
            let mut table = Table::default();
            let t = Instant::now();
            let packed = table.stage(&w, usize::MAX);
            let cold = t.elapsed();
            let mut image = Vec::new();
            apply(&mut image, &table, &packed);
            let initial = packed.bytes();
            let mut current_ms = Vec::new();
            let mut previous_ms = Vec::new();
            let mut sent = Vec::new();
            let mut scans = Vec::new();
            for i in 0..32 {
                let changes = stroke(i);
                w.replay_terrain_edits(changes.iter().copied());
                let t = Instant::now();
                let old = std::hint::black_box(old_publication(&w));
                previous_ms.push(t.elapsed().as_secs_f64() * 1000.);
                assert_eq!(old.len(), 1_000_000 + 8 * (i as usize + 1) + 2);
                let t = Instant::now();
                let plan = table.stage(&w, usize::MAX);
                current_ms.push(t.elapsed().as_secs_f64() * 1000.);
                assert!(plan.scanned <= 1024 && plan.bytes() < 100_000);
                sent.push(plan.bytes());
                scans.push(plan.scanned);
                apply(&mut image, &table, &plan);
                for (c, _) in changes {
                    assert!(contains(&image, [c.x as i32, c.y as i32, c.z as i32]));
                }
            }
            assert_eq!(table.count, 1_000_256);
            for i in 0..1_000_000 {
                let c = archived(i, spacing);
                let p = [c.x as i32, c.y as i32, c.z as i32];
                assert!(contains(&image, p));
                if spacing == 2 {
                    assert!(!contains(&image, [p[0], p[1], p[2] + 1]));
                }
            }
            current_ms.sort_by(f64::total_cmp);
            previous_ms.sort_by(f64::total_cmp);
            sent.sort_unstable();
            scans.sort_unstable();
            eprintln!("flora 1M spacing {spacing}: cold {:.3}ms, {initial} bytes, {} reserved words; 32 strokes p50/p95 legacy {:.3}/{:.3}ms 16.0MB each, incremental {:.3}/{:.3}ms {} / {} bytes, max {} scanned records",cold.as_secs_f64()*1000.,table.arena.end,previous_ms[16],previous_ms[30],current_ms[16],current_ms[30],sent[16],sent[30],scans[31]);
        }
    }
    #[test]
    #[ignore = "Vulkan million-edit flora lookup, incremental queue writes, tree-mask relocation and buffer growth"]
    fn gpu_flora_archive_ranges_and_mask_exceptions_match_native_cells() {
        use wgpu::util::DeviceExt;
        let instance = wgpu::Instance::default();
        let adapter =
            pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions::default()))
                .expect("GPU test requires adapter");
        let (device, queue) =
            pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor::default(), None))
                .unwrap();
        let shader = include_str!("module_flora.wgsl");
        let lookup = &shader[shader.find("fn flora_before(").unwrap()
            ..shader.find("fn flora_enter_cell(").unwrap()];
        let code = format!(
            "{}{}",
            r#"
            @group(0) @binding(45) var<storage,read> flora_edits:array<vec4i>;
            @group(0) @binding(0) var<storage,read> query:array<vec4i>;
            @group(0) @binding(1) var<storage,read_write> result:array<u32>;
            @compute @workgroup_size(64) fn check(@builtin(global_invocation_id) id:vec3u) {
                if id.x>=arrayLength(&query) {return;}
                let q=query[id.x];
                if q.w==0 {result[id.x]=u32(flora_edit_at(q.xyz));}
                else {
                    let key=vec4i(-16,42,17,select(74,75,q.w==2));
                    result[id.x]=u32(flora_detached(flora_tree_mask(key),q.xyz));
                }
            }
        "#,
            lookup
        );
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("production flora edit lookup parity"),
            source: wgpu::ShaderSource::Wgsl(code.into()),
        });
        let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: None,
            layout: None,
            module: &shader,
            entry_point: Some("check"),
            compilation_options: Default::default(),
            cache: None,
        });
        let mut edits = FloraEdits::default();
        let empty = World::new(17).with_vegetation().with_module_flora(true);
        edits.publish(&device, &queue, &empty).unwrap();
        let mut w = archive(1_000_000, 2);
        edits.publish(&device, &queue, &w).unwrap();
        let cold = (edits.last_upload, edits.bytes(), edits.last_copy);
        let mut strokes = Vec::new();
        for turn in 0..=32 {
            if turn != 0 {
                w.replay_terrain_edits(stroke(turn - 1));
                if turn == 16 {
                    mask(&mut w);
                }
                let changed = edits.publish(&device, &queue, &w).unwrap();
                assert!(!changed);
                assert_eq!(edits.last_copy, 0);
                assert!(edits.last_upload < 100_000);
                strokes.push(edits.last_upload);
            }
            if ![0, 16, 32].contains(&turn) {
                continue;
            }
            let mut query = Vec::<Word>::new();
            let mut expected = Vec::<u32>::new();
            for i in 0..2048 {
                let c = archived((i * 52711) % 1_000_000, 2);
                let p = [c.x as i32, c.y as i32, c.z as i32, 0];
                query.extend([p, [p[0], p[1], p[2] + 1, 0]]);
                expected.extend([1, 0]);
            }
            for t in 0..32 {
                for (c, _) in stroke(t) {
                    query.push([c.x as i32, c.y as i32, c.z as i32, 0]);
                    expected.push(u32::from(t < turn));
                }
            }
            for key in [1, 2] {
                for (y, cut) in [(2, false), (3, true), (4, true), (7, true)] {
                    query.push([0, y, 0, key]);
                    expected.push(u32::from(turn >= 16 && key == 1 && cut));
                }
            }
            let q = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: None,
                contents: bytemuck::cast_slice(&query),
                usage: wgpu::BufferUsages::STORAGE,
            });
            let bytes = (query.len() * 4) as u64;
            let output = device.create_buffer(&wgpu::BufferDescriptor {
                label: None,
                size: bytes,
                usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
                mapped_at_creation: false,
            });
            let read = device.create_buffer(&wgpu::BufferDescriptor {
                label: None,
                size: bytes,
                usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
                mapped_at_creation: false,
            });
            let bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: None,
                layout: &pipeline.get_bind_group_layout(0),
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: q.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: output.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 45,
                        resource: edits.buffer().as_entire_binding(),
                    },
                ],
            });
            let mut enc = device.create_command_encoder(&Default::default());
            {
                let mut pass = enc.begin_compute_pass(&Default::default());
                pass.set_pipeline(&pipeline);
                pass.set_bind_group(0, &bind, &[]);
                pass.dispatch_workgroups((query.len() as u32).div_ceil(64), 1, 1);
            }
            enc.copy_buffer_to_buffer(&output, 0, &read, 0, bytes);
            queue.submit([enc.finish()]);
            let (tx, rx) = std::sync::mpsc::channel();
            read.slice(..)
                .map_async(wgpu::MapMode::Read, move |v| tx.send(v).unwrap());
            device.poll(wgpu::Maintain::Wait);
            rx.recv().unwrap().unwrap();
            let mapped = read.slice(..).get_mapped_range();
            let got: &[u32] = bytemuck::cast_slice(&mapped);
            if let Some(i) = got.iter().zip(&expected).position(|(a, b)| a != b) {
                panic!(
                    "turn {turn}, {:?}: GPU {}, expected {}",
                    query[i], got[i], expected[i]
                );
            }
        }
        strokes.sort_unstable();
        eprintln!("GPU vegetation archive: initial upload {} bytes, bound buffer {} bytes, {} old bytes copied locally; incremental p50/p95 {}/{} uploaded bytes, zero reallocations for 32 strokes",cold.0,cold.1,cold.2,strokes[16],strokes[30]);
    }
}
