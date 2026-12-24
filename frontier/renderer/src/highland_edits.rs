//! Sparse overrides for the Highlands game pass. The diagnostic report binding
//! is free in game mode. Use its 32-byte stride for a stackless bounding tree
//! over 8³ native pages, with one material/occupancy byte per edited cell.
//! A pure cut never needs an extra ray search; it only changes a terrain hit.
use frontier_world::{Cell, Material, World};
use std::collections::HashMap;

const CUT: u8 = 16;
const PLACED: u8 = 32;
const WET: u8 = 64;
const DRY: u8 = 128;
const LEAF: u32 = 256;
const ALL_CUT: u32 = 512;
const RUNWAY: u32 = 1024;
const WORDS: usize = 8;

type Point = [i32; 3];

const ROOT: usize = 2 * WORDS;
const LEAF_WORDS: usize = WORDS + 128;
const DRY_PAGE: u32 = LEAF | ALL_CUT | (CUT | DRY) as u32;
const DRY_WORD: u32 = u32::from_le_bytes([CUT | DRY; 4]);

fn point(c: Cell) -> Option<Point> {
    // Reject distant journal entries before narrowing. Include a wide
    // margin around the ±500 km player range for the 6 km view.
    [c.x, c.y, c.z]
        .iter()
        .all(|v| v.unsigned_abs() <= (1 << 24))
        .then(|| {
            [
                c.x as i32,
                c.y as i32 - frontier_world::highlands::DATUM,
                c.z as i32,
            ]
        })
}
fn terrain(m: Material) -> u8 {
    match m {
        Material::Air => CUT | DRY,
        Material::Water => CUT | WET,
        _ => PLACED | m as u8,
    }
}
fn fluid(old: u8, wet: bool, strip: Option<frontier_world::DirtRunway>, c: Cell) -> u8 {
    if old & PLACED != 0 {
        return old;
    }
    let state = if wet { WET } else { DRY };
    if old == 0 {
        if let Some(strip) = strip {
            let ([x0, z0], [x1, z1]) = strip.native_bounds();
            if (x0..x1).contains(&c.x) && (z0..z1).contains(&c.z) {
                // editAt checks pages before the analytic runway. An old
                // fluid tombstone under the grade may not erase the runway,
                // and fluid above it must still cut the natural hillside.
                return if c.y < strip.top_cells() {
                    0
                } else {
                    CUT | state
                };
            }
        }
    }
    (old & CUT) | state
}
fn address(p: Point) -> (usize, usize) {
    let [x, y, z] = p.map(|v| (v & 7) as usize);
    ((x >> 2) + 2 * (y + 8 * z), (x & 3) * 8)
}

struct Page {
    lo: Point,
    hi: Point,
    // One bit per complete vertical quarry run. Leave uniform interiors
    // implicit from archive ingestion all the way to GPU publication.
    columns: u64,
    cells: Option<Box<[u32; 128]>>,
}
impl Page {
    fn materialize(&mut self) -> &mut [u32; 128] {
        let cells = self.cells.get_or_insert_with(|| Box::new([0; 128]));
        let mut mask = std::mem::take(&mut self.columns);
        if mask == u64::MAX {
            cells.fill(DRY_WORD);
        } else {
            while mask != 0 {
                let bit = mask.trailing_zeros() as usize;
                mask &= mask - 1;
                let first = (bit / 8) * 16 + ((bit & 7) / 4);
                let byte = u32::from(CUT | DRY) << ((bit & 3) * 8);
                for y in 0..8 {
                    cells[first + 2 * y] |= byte;
                }
            }
        }
        cells
    }
    fn full(&self) -> bool {
        self.columns == u64::MAX
            || self
                .cells
                .as_ref()
                .is_some_and(|c| c.iter().all(|&v| v == DRY_WORD))
    }
}
type Pages = HashMap<Point, Box<Page>>;

fn put(pages: &mut Pages, p: Point, update: impl FnOnce(u8) -> u8) {
    let page = pages.entry(p.map(|v| v >> 3)).or_insert_with(|| {
        Box::new(Page {
            lo: p,
            hi: p,
            columns: 0,
            cells: None,
        })
    });
    for (i, v) in p.into_iter().enumerate() {
        page.lo[i] = page.lo[i].min(v);
        page.hi[i] = page.hi[i].max(v);
    }
    let (word, shift) = address(p);
    let cells = page.materialize();
    let old = cells[word];
    cells[word] = (old & !(255 << shift)) | (u32::from(update((old >> shift) as u8)) << shift);
}

// The point journal stores only the endpoints of archived quarry runs.
// Expand one 8-cell page segment per lookup and apply the point journal
// afterwards, preserving refills, subsequently placed blocks and water.
fn cut_column(pages: &mut Pages, low: Cell, high: i64) {
    let Some(mut p) = point(Cell {
        y: low.y.max(-(1 << 24)),
        ..low
    }) else {
        return;
    };
    let Some(top) = point(Cell {
        y: high.min(1 << 24),
        ..low
    }) else {
        return;
    };
    while p[1] <= top[1] {
        let end = (p[1] | 7).min(top[1]);
        let page = pages.entry(p.map(|v| v >> 3)).or_insert_with(|| {
            Box::new(Page {
                lo: p,
                hi: p,
                columns: 0,
                cells: None,
            })
        });
        for (k, v) in p.into_iter().enumerate() {
            page.lo[k] = page.lo[k].min(v);
            page.hi[k] = page.hi[k].max(v);
        }
        page.hi[1] = page.hi[1].max(end);
        if end - p[1] == 7 {
            page.columns |= 1 << ((p[0] & 7) + 8 * (p[2] & 7));
            p[1] += 8;
            continue;
        }
        let cells = page.cells.get_or_insert_with(|| Box::new([0; 128]));
        while p[1] <= end {
            let (word, shift) = address(p);
            cells[word] |= u32::from(CUT | DRY) << shift;
            p[1] += 1;
        }
    }
}

fn leaf_flags(words: &[u32]) -> u32 {
    let mut mask = 0;
    let mut common = !0u32;
    for &word in words {
        mask |= word;
        common &= word;
    }
    mask |= mask >> 16;
    mask |= mask >> 8;
    let cut = u32::from(CUT) * 0x01010101;
    let full = if common & cut == cut { ALL_CUT } else { 0 };
    LEAF | full | (mask & 0xf0)
}

// The initial save tree stays in place. New pages form a forest of balanced
// trees in the same preorder stream. Merge only a suffix of smaller trees
// when appending a batch. Each absorbed tree grows by at least half its
// size, so the number of roots and merges per page stay logarithmic.
pub(super) struct Edits {
    words: Vec<u32>,
    strip: Option<frontier_world::DirtRunway>,
    cursor: frontier_world::EditCursor,
    leaves: HashMap<Point, usize>,
    parents: HashMap<usize, usize>,
    roots: Vec<(usize, usize)>, // word offset, number of pages
    dirty: Vec<std::ops::Range<usize>>,
    empty: usize,
}

impl Edits {
    pub(super) fn new(world: &World) -> Self {
        let mut pages = Pages::new();
        for (low, high) in world.stone_cuts() {
            cut_column(&mut pages, low, high);
        }
        for (c, m) in world.terrain_edits() {
            if let Some(p) = point(c) {
                put(&mut pages, p, |_| terrain(m));
            }
        }
        let strip = world.fbm_terrain().and_then(|t| t.dirt_runway());
        for (c, wet) in world.fluid_edits() {
            if let Some(p) = point(c) {
                if fluid(0, wet, strip, c) == 0 && world.cell_overrides(c).0.is_none() {
                    continue;
                }
                put(&mut pages, p, |old| fluid(old, wet, strip, c));
            }
        }
        let full = pages.values().filter(|p| p.full()).count();
        let mut words = Vec::with_capacity(3 * WORDS + pages.len() * 18 * WORDS - full * 128);
        words.resize(3 * WORDS, 0);
        for m in Material::ALL {
            let [r, g, b] = m.color().map(|v| (v * 255.).round() as u32);
            words[m as usize] = r | (g << 8) | (b << 16);
        }
        let mut edits = Self {
            words,
            strip,
            cursor: world.edit_cursor(),
            leaves: HashMap::with_capacity(pages.len()),
            parents: HashMap::new(),
            roots: Vec::new(),
            dirty: Vec::new(),
            empty: 0,
        };
        if !pages.is_empty() {
            edits.append(pages);
        }
        edits.root();
        edits.dirty.clear();
        edits.dirty.push(0..edits.words.len());
        edits
    }

    fn emit(&mut self, pages: &mut [Box<Page>], parent: usize) {
        let start = self.words.len();
        self.parents.insert(start, parent);
        let mut lo = pages[0].lo;
        let mut hi = pages[0].hi;
        for page in &pages[1..] {
            for i in 0..3 {
                lo[i] = lo[i].min(page.lo[i]);
                hi[i] = hi[i].max(page.hi[i]);
            }
        }
        self.words.extend(lo.map(|v| v as u32));
        self.words.push(0);
        self.words.extend(hi.map(|v| v as u32));
        self.words.push(0);
        let flags = if pages.len() == 1 {
            self.leaves.insert(lo.map(|v| v >> 3), start);
            let flags = if pages[0].full() {
                DRY_PAGE
            } else {
                leaf_flags(pages[0].materialize())
            };
            // The immutable base tree can omit the payload when all 512
            // cells agree. Mutable suffix trees always have fixed-size leaves.
            if self.roots.len() != 1 || flags != DRY_PAGE {
                self.words.extend_from_slice(pages[0].materialize());
            }
            flags
        } else {
            let axis = (0..3).max_by_key(|&i| hi[i] - lo[i]).unwrap();
            let mid = pages.len() / 2;
            pages.select_nth_unstable_by_key(mid, |p| (p.lo[axis], p.lo));
            let (left, right) = pages.split_at_mut(mid);
            self.emit(left, start);
            let second = self.words.len();
            self.emit(right, start);
            (self.words[start + WORDS + 3] | self.words[second + 3]) & 0xf0
        };
        self.words[start + 3] = flags;
        self.words[start + 7] = (self.words.len() / WORDS) as u32;
    }

    fn append(&mut self, mut pages: Pages) {
        while self.roots.len() > 1 && self.roots.last().unwrap().1.ilog2() <= pages.len().ilog2() {
            let (start, _) = self.roots.pop().unwrap();
            let mut i = start;
            while i < self.words.len() {
                self.parents.remove(&i);
                if self.words[i + 3] & LEAF == 0 {
                    i += WORDS;
                    continue;
                }
                let lo = std::array::from_fn(|k| self.words[i + k] as i32);
                let hi = std::array::from_fn(|k| self.words[i + 4 + k] as i32);
                let cells = self.words[i + WORDS..i + LEAF_WORDS].try_into().unwrap();
                pages.insert(
                    lo.map(|v| v >> 3),
                    Box::new(Page {
                        lo,
                        hi,
                        columns: 0,
                        cells: Some(Box::new(cells)),
                    }),
                );
                i += LEAF_WORDS;
            }
            self.words.truncate(start);
        }
        let start = self.words.len();
        self.roots.push((start, pages.len()));
        self.emit(&mut pages.into_values().collect::<Vec<_>>(), ROOT);
        self.dirty.push(start..self.words.len());
    }

    fn root(&mut self) {
        let mut header = [0; WORDS];
        if let Some(strip) = self.strip {
            // The analytic runway leaf spans the forest. Its own bounds must
            // never expand, even when adding solid edits outside the strip.
            let ([x0, z0], [x1, z1]) = strip.native_bounds();
            let top = strip.top_cells() as i32 - frontier_world::highlands::DATUM;
            header = [
                x0 as u32,
                (-24064i32) as u32,
                z0 as u32,
                RUNWAY | LEAF | u32::from(PLACED | CUT),
                (x1 - 1) as u32,
                (top - 1) as u32,
                (z1 - 1) as u32,
                0,
            ];
        }
        for (index, &(start, _)) in self.roots.iter().enumerate() {
            let node = &self.words[start..start + WORDS];
            header[3] |= node[3] & 0xf0;
            if self.strip.is_none() {
                for k in 0..3 {
                    if index == 0 || (node[k] as i32) < (header[k] as i32) {
                        header[k] = node[k];
                    }
                    if index == 0 || (node[k + 4] as i32) > (header[k + 4] as i32) {
                        header[k + 4] = node[k + 4];
                    }
                }
            }
        }
        header[7] = (self.words.len() / WORDS) as u32;
        if self.words[ROOT..ROOT + WORDS] != header {
            self.words[ROOT..ROOT + WORDS].copy_from_slice(&header);
            self.dirty.push(ROOT..ROOT + WORDS);
        }
    }

    pub(super) fn update(&mut self, world: &World) -> bool {
        let Some(changes) = world
            .edit_candidates(&self.cursor)
            .filter(|_| self.strip == world.fbm_terrain().and_then(|t| t.dirt_runway()))
        else {
            *self = Self::new(world);
            return true;
        };
        if changes.is_empty() {
            return false;
        }
        self.cursor = world.edit_cursor();
        let mut added = Pages::new();
        let mut touched = std::collections::HashSet::new();
        for c in changes {
            let Some(p) = point(c) else { continue };
            let (m, wet) = world.cell_overrides(c);
            let base = m.map(terrain).unwrap_or(0);
            let code = wet.map_or(base, |wet| fluid(base, wet, self.strip, c));
            let key = p.map(|v| v >> 3);
            let Some(&leaf) = self.leaves.get(&key) else {
                if code != 0 || added.contains_key(&key) {
                    put(&mut added, p, |_| code);
                }
                continue;
            };
            if self.words[leaf + 7] as usize * WORDS == leaf + WORDS {
                if code == (CUT | DRY) {
                    continue;
                }
                // Refill of a compressed base leaf. Retire the old bounds and
                // append the materialized page, keeping all skip links stable.
                self.leaves.remove(&key);
                self.words[leaf + 3] = LEAF;
                self.words[leaf + 4] = ((self.words[leaf] as i32) - 1) as u32;
                self.dirty.push(leaf..leaf + WORDS);
                touched.insert(leaf);
                added.insert(
                    key,
                    Box::new(Page {
                        lo: key.map(|v| v << 3),
                        hi: key.map(|v| (v << 3) + 7),
                        columns: u64::MAX,
                        cells: None,
                    }),
                );
                put(&mut added, p, |_| code);
                continue;
            }
            let (word, shift) = address(p);
            let value = &mut self.words[leaf + WORDS + word];
            if (*value >> shift) as u8 == code {
                continue;
            }
            *value = (*value & !(255 << shift)) | (u32::from(code) << shift);
            // Bounds may remain conservative on removal, never on insertion.
            for (k, v) in p.into_iter().enumerate() {
                self.words[leaf + k] = (self.words[leaf + k] as i32).min(v) as u32;
                self.words[leaf + k + 4] = (self.words[leaf + k + 4] as i32).max(v) as u32;
            }
            touched.insert(leaf);
        }
        if touched.is_empty() && added.is_empty() {
            return false;
        }
        let mut inner = std::collections::BTreeSet::new();
        for i in touched {
            if self.words[i + 7] as usize * WORDS != i + WORDS {
                let flags = leaf_flags(&self.words[i + WORDS..i + LEAF_WORDS]);
                self.empty -= usize::from(self.words[i + 3] == LEAF);
                self.empty += usize::from(flags == LEAF);
                self.words[i + 3] = flags;
                self.dirty.push(i..i + LEAF_WORDS);
            }
            let mut node = self.parents[&i];
            while node != ROOT && inner.insert(node) {
                node = self.parents[&node];
            }
        }
        self.empty += added
            .values()
            .filter(|p| p.cells.as_ref().is_some_and(|c| c.iter().all(|&w| w == 0)))
            .count();
        // Compact tombstones after substantial rollback or fluid migration.
        if self.empty > 64 && self.empty > self.leaves.len() / 4 {
            *self = Self::new(world);
            return true;
        }
        // Reverse preorder ensures both children are current before refit.
        for i in inner.into_iter().rev() {
            let a = i + WORDS;
            let b = self.words[a + 7] as usize * WORDS;
            let mut node = [0; WORDS];
            for k in 0..3 {
                node[k] = (self.words[a + k] as i32).min(self.words[b + k] as i32) as u32;
                node[k + 4] =
                    (self.words[a + k + 4] as i32).max(self.words[b + k + 4] as i32) as u32;
            }
            node[3] = (self.words[a + 3] | self.words[b + 3]) & 0xf0;
            node[7] = self.words[i + 7];
            if self.words[i..i + WORDS] != node {
                self.words[i..i + WORDS].copy_from_slice(&node);
                self.dirty.push(i..i + WORDS);
            }
        }
        if !added.is_empty() {
            self.append(added);
        }
        self.root();
        true
    }

    fn ranges(&mut self) -> Vec<std::ops::Range<usize>> {
        let mut out: Vec<std::ops::Range<usize>> = Vec::new();
        self.dirty.sort_unstable_by_key(|r| r.start);
        for r in self.dirty.drain(..) {
            if let Some(last) = out.last_mut().filter(|last| r.start <= last.end + 32) {
                last.end = last.end.max(r.end);
            } else {
                out.push(r);
            }
        }
        out
    }

    pub(super) fn has_flight_edits(&self) -> bool {
        self.strip.is_some() || !self.roots.is_empty()
    }

    // A runway has its own header even when there are no dynamic
    // edits. The GPU bounds are inclusive. Return an exclusive ceiling
    // and touch only roots whose XZ bounds overlap this half-open core.
    pub(super) fn flight_heights(&self, x: i32, z: i32, side: i32) -> Option<(i32, i32)> {
        self.roots
            .iter()
            .map(|&(i, _)| i)
            .chain(self.strip.map(|_| ROOT))
            .filter(|&i| {
                (self.words[i] as i32) < x + side
                    && (self.words[i + 2] as i32) < z + side
                    && self.words[i + 4] as i32 >= x
                    && self.words[i + 6] as i32 >= z
            })
            .map(|i| (self.words[i + 1] as i32, self.words[i + 5] as i32 + 1))
            .reduce(|a, b| (a.0.min(b.0), a.1.max(b.1)))
    }

    /// Delay uploads until encode so multiple simulation ticks produce just
    /// one set of writes. The root's skip index excludes spare capacity.
    pub(super) fn upload(
        &mut self,
        d: &wgpu::Device,
        q: &wgpu::Queue,
        buffer: &mut Option<wgpu::Buffer>,
    ) -> crate::Result<bool> {
        if self.dirty.is_empty() {
            return Ok(false);
        }
        let bytes = self.words.len() as u64 * 4;
        let limit =
            u64::from(d.limits().max_storage_buffer_binding_size).min(d.limits().max_buffer_size);
        if bytes > limit {
            return Err("Highlands edits exceed the GPU storage binding limit".into());
        }
        let grow = buffer.as_ref().is_none_or(|b| b.size() < bytes);
        if grow {
            *buffer = Some(d.create_buffer(&wgpu::BufferDescriptor {
                label: Some("Highlands edits"),
                size: (bytes + bytes / 4 + 16_384).next_multiple_of(32).min(limit),
                usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }));
            self.dirty.clear();
            self.dirty.push(0..self.words.len());
        }
        for range in self.ranges() {
            q.write_buffer(
                buffer.as_ref().unwrap(),
                range.start as u64 * 4,
                bytemuck::cast_slice(&self.words[range]),
            );
        }
        Ok(grow)
    }
}

#[cfg(test)]
pub fn pack(world: &World) -> Vec<u32> {
    Edits::new(world).words
}
#[test]
fn highlands_edits_preserve_ownership_and_full_cut_proofs() {
    let mut world = World::highlands(19);
    assert_eq!(pack(&world)[19], 0);
    let cell = |i: i64| Cell {
        x: (i & 7) - 8,
        y: (i >> 3) & 7,
        z: i >> 6,
    };
    world.replay_terrain_edits((0..512).map(|i| (cell(i), Material::Air)));
    let page = pack(&world);
    assert_ne!(page[27] & ALL_CUT, 0);
    assert_eq!(page.len(), 4 * WORDS);
    let mut incremental = Edits::new(&world);
    let datum = frontier_world::highlands::DATUM;
    assert_eq!(incremental.flight_heights(-8, 0, 8), Some((-datum, 8 - datum)));
    assert_eq!(incremental.flight_heights(0, 0, 8), None);
    assert_eq!(incremental.flight_heights(-8, -8, 8), None);
    assert_eq!(page[16] as i32, -8);
    assert_eq!(page[17] as i32, -frontier_world::highlands::DATUM);
    assert_eq!(page[23] as usize * WORDS, page.len());
    world.set_fluid_occupancy([(cell(0), true), (cell(1), true)]);
    world.replay_terrain_edits([(cell(1), Material::Wood)]);
    let page = pack(&world);
    assert_eq!(page[27] & ALL_CUT, 0);
    assert!(incremental.update(&world));
    let retired = &incremental.words[24..32];
    assert!((retired[4] as i32) < (retired[0] as i32));
    assert_eq!(&incremental.words[40..], &page[32..]);
    assert_eq!(
        page[32].to_le_bytes(),
        [
            CUT | WET,
            PLACED | Material::Wood as u8,
            CUT | DRY,
            CUT | DRY
        ]
    );
    world.replay_terrain_edits([(Cell { x: 120, ..cell(1) }, Material::Water)]);
    let tree = pack(&world);
    assert_eq!(tree[19], u32::from(CUT | PLACED | WET | DRY));
    assert_eq!(tree[23] as usize * WORDS, tree.len());
    assert_eq!(tree[39], 21);
}

#[test]
fn highlands_incremental_edits_match_fresh_traversal() {
    // Mirror the shader's stackless walk including skip links and bounds.
    fn read(words: &[u32], c: Cell) -> u32 {
        let p = point(c).unwrap();
        let mut i = ROOT;
        if words[ROOT + 3] & RUNWAY != 0 {
            i += WORDS;
        }
        let end = words[ROOT + 7] as usize * WORDS;
        assert_eq!(end, words.len());
        while i < end {
            let next = words[i + 7] as usize * WORDS;
            assert!(next > i && next <= end);
            if (0..3).any(|k| p[k] < words[i + k] as i32 || p[k] > words[i + 4 + k] as i32) {
                i = next;
            } else if words[i + 3] & LEAF != 0 {
                if next == i + WORDS {
                    return u32::from(CUT | DRY) | ALL_CUT;
                }
                let (word, shift) = address(p);
                return (words[i + WORDS + word] >> shift) & 255 | (words[i + 3] & ALL_CUT);
            } else {
                i += WORDS;
            }
        }
        0
    }

    let cell = |x| Cell { x, y: 3, z: -1 };
    for mut world in [
        World::highlands(8),
        crate::highlands::airfield(8, frontier_world::DirtRunway::new([0, 0], 4, true)),
    ] {
        world.replay_terrain_edits((0..256).map(|i| (cell(i * 8), Material::Air)));
        let snapshot = world.clone();
        let mut edits = Edits::new(&world);
        let mut gpu = edits.words.clone();
        edits.ranges();
        let mut probes = vec![cell(0), cell(7), cell(255 * 8)];
        for step in 1..=17 {
            let new = cell(-step * 8);
            probes.push(new);
            world.replay_terrain_edits([(new, Material::Wood), (cell(7), Material::Air)]);
            world.set_fluid_occupancy([(cell(0), step % 2 == 1)]);
            assert!(edits.update(&world));
            gpu.resize(edits.words.len(), 0);
            let writes = edits.ranges();
            // First insertion and two old-cell changes must not upload the save.
            if step == 1 {
                assert!(writes.iter().map(|r| r.len()).sum::<usize>() < 1024);
            }
            for range in writes {
                gpu[range.clone()].copy_from_slice(&edits.words[range]);
            }
            assert_eq!(gpu, edits.words);
            let fresh = pack(&world);
            assert_eq!(gpu[ROOT + 3], fresh[ROOT + 3]);
            for &c in &probes {
                assert_eq!(read(&gpu, c), read(&fresh, c));
            }
            assert!(!edits.update(&world));
        }
        assert!(edits.update(&snapshot));
        let fresh = pack(&snapshot);
        for c in probes {
            assert_eq!(read(&edits.words, c), read(&fresh, c));
        }
    }
}

#[test]
fn highlands_archive_interiors_survive_point_refill_and_rollback() {
    let mut world = World::highlands(8);
    let at = |y| Cell { x: -3, y, z: 4 };
    let mut edits = Edits::new(&world);
    let original = world.clone();
    world.cut_stone_columns(&[(at(-23000), -22980)]).unwrap();
    assert!(edits.update(&world));
    let read = |edits: &Edits, y| {
        let p = point(at(y)).unwrap();
        let Some(&i) = edits.leaves.get(&p.map(|v| v >> 3)) else {
            return 0u8;
        };
        let (word, shift) = address(p);
        (edits.words[i + WORDS + word] >> shift) as u8
    };
    assert_eq!(read(&edits, -22990), CUT | DRY);
    world.replay_terrain_edits([(at(-22990), Material::Wood)]);
    assert!(edits.update(&world));
    assert_eq!(read(&edits, -22990), PLACED | Material::Wood as u8);
    assert_eq!(read(&edits, -22991), CUT | DRY);
    assert_eq!(
        read(&Edits::new(&world), -22990),
        PLACED | Material::Wood as u8
    );
    assert!(edits.update(&original));
    assert_eq!(read(&edits, -22991), 0);
}

#[test]
fn highlands_archive_skips_full_page_allocations_and_expands_mixed_runs() {
    let mut pages = Pages::new();
    for x in -8..0 {
        for z in 0..8 {
            cut_column(
                &mut pages,
                Cell { x, y: -23, z },
                if x == -1 { -5 } else { -1 },
            );
        }
    }
    let key = |y| point(Cell { x: -8, y, z: 0 }).unwrap().map(|v| v >> 3);
    let middle = &pages[&key(-16)];
    assert!(middle.full() && middle.cells.is_none());
    let at = |x, y, z| point(Cell { x, y, z }).unwrap();
    put(&mut pages, at(-5, -14, 2), |_| {
        PLACED | Material::Wood as u8
    });
    for x in -8..0 {
        for y in -24..0 {
            for z in 0..8 {
                let (i, shift) = address(at(x, y, z));
                let got = (pages.get_mut(&key(y)).unwrap().materialize()[i] >> shift) as u8;
                let expected = if (x, y, z) == (-5, -14, 2) {
                    PLACED | Material::Wood as u8
                } else if y == -24 || (x == -1 && y > -5) {
                    0
                } else {
                    CUT | DRY
                };
                assert_eq!(got, expected);
            }
        }
    }
}
