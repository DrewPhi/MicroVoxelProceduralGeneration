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
// Palette entries occupy the low words. The last, otherwise unused,
// word points at an optional independent table in the same allocation.
const LIGHT: usize = ROOT - 1;
const _: () = {
    let mut i = 0;
    while i < Material::ALL.len() {
        assert!((Material::ALL[i] as usize) < LIGHT);
        i += 1;
    }
};
// Match view.shadow.w in trace.wgsl. The exactly representable integer
// avoids a report-buffer fetch per pixel or per shadow on untouched worlds.
const CROWN_PROBES: u32 = 255;
const LIGHT_STRIP: u32 = 1 << 8;
const LIGHT_PLACED: u32 = 1 << 9;
const LIGHT_CAVITY: u32 = 1 << 10;
const LEAF_WORDS: usize = WORDS + 128;
const DRY_PAGE: u32 = LEAF | ALL_CUT | (CUT | DRY) as u32;
const DRY_WORD: u32 = u32::from_le_bytes([CUT | DRY; 4]);

pub(super) fn point(c: Cell) -> Option<Point> {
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

fn page_at(pages: &mut Pages, p: Point) -> &mut Page {
    pages.entry(p.map(|v| v >> 3)).or_insert_with(|| {
        Box::new(Page {
            lo: p,
            hi: p,
            columns: 0,
            cells: None,
        })
    })
}

fn put(pages: &mut Pages, p: Point, update: impl FnOnce(u8) -> u8) {
    let page = page_at(pages, p);
    for (i, v) in p.into_iter().enumerate() {
        page.lo[i] = page.lo[i].min(v);
        page.hi[i] = page.hi[i].max(v);
    }
    let (word, shift) = address(p);
    let cells = page.materialize();
    let old = cells[word];
    cells[word] = (old & !(255 << shift)) | (u32::from(update((old >> shift) as u8)) << shift);
}

// Terrain leaf order is X,Y,Z. Write each contiguous row in a single
// page lookup. A gap in the row can still contain an archived cut.
fn put_terrain(pages: &mut Pages, edits: impl Iterator<Item = (Cell, u8)>) {
    let mut points = edits.filter_map(|(c, code)| Some((point(c)?, code))).peekable();
    while let Some((p @ [x, y, z], code)) = points.next() {
        let page = page_at(pages, p);
        let (word, shift) = address([x, y, 0]);
        let cells = page.materialize();
        let mut write = |h: i32, code: u8| {
            let dst = &mut cells[word + 16 * (h & 7) as usize];
            *dst = (*dst & !(255 << shift)) | (u32::from(code) << shift);
        };
        write(z, code);
        let mut end = z;
        while let Some((q, code)) = points.next_if(|(q, _)| {
            q[0] == x && q[1] == y && q[2] >> 3 == z >> 3
        }) {
            end = q[2];
            write(end, code);
        }
        for (k, v) in p.into_iter().enumerate() {
            page.lo[k] = page.lo[k].min(v);
            page.hi[k] = page.hi[k].max(v);
        }
        page.hi[2] = page.hi[2].max(end);
    }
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
        let page = page_at(pages, p);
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

// Every nonzero edit byte has a class in its high nibble. Keep one bit
// per occupied byte so multiplication by 255 expands it to a lane mask.
fn live_bytes(word: u32) -> u32 {
    ((word >> 4) | (word >> 5) | (word >> 6) | (word >> 7)) & 0x0101_0101
}

// A zeroed extremum can shrink an 8³ page. Refit once after all writes.
// Empty leaves keep reversed bounds inside their own page, so the key
// survives suffix merges and the first insertion expands to one cell.
fn live_bounds(p: Point, words: &[u32]) -> (Point, Point) {
    let base = p.map(|v| v & !7);
    let mut lo = base.map(|v| v + 7);
    let mut hi = base;
    for (i, &word) in words.iter().enumerate() {
        if word == 0 { continue; }
        let i = i as i32;
        let x = base[0] + 4 * (i & 1);
        let y = base[1] + ((i >> 1) & 7);
        let z = base[2] + (i >> 4);
        lo[0] = lo[0].min(x + (word.trailing_zeros() / 8) as i32);
        hi[0] = hi[0].max(x + 3 - (word.leading_zeros() / 8) as i32);
        lo[1] = lo[1].min(y);
        hi[1] = hi[1].max(y);
        lo[2] = lo[2].min(z);
        hi[2] = hi[2].max(z);
    }
    (lo, hi)
}

// meadowGap prunes whole subtrees by their bounds. Retired pages must
// contribute neither flags nor bounds. The runway header describes only
// the analytic strip.
fn include(node: &mut [u32; WORDS], child: &[u32]) {
    let mask = child[3] & 0xf0;
    if mask == 0 { return; }
    if node[3] & RUNWAY == 0 {
        for k in 0..3 {
            if node[3] == 0 || (child[k] as i32) < (node[k] as i32) {
                node[k] = child[k];
            }
            if node[3] == 0 || (child[k + 4] as i32) > (node[k + 4] as i32) {
                node[k + 4] = child[k + 4];
            }
        }
    }
    node[3] |= mask;
}

/// Conservative native Y interval [bottom, top) and solid ownership for
/// one half-open flight core. Water and cut-only leaves cannot add solids.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct FlightBounds {
    pub(super) bottom: i32,
    pub(super) top: i32,
    pub(super) placed: bool,
}

// A wake can change the ocean clip or the meadow's first retained shoot.
// Only those decisions affect reuse of stationary dry hits.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct DryGuard {
    opaque: bool,
    meadow: Option<[Point; 2]>,
    support_epoch: u64,
}

// A repaint inside unchanged bounds can replace just the affected words.
// Coalesce on the original leaf regions before trimming the outer writes,
// so even adjacent one-word updates do not multiply queue submissions.
#[derive(Default)]
struct Touched {
    bounds: bool,
    shrink: bool,
    payload: Option<std::ops::Range<u8>>,
}

impl Touched {
    fn record(&mut self, word: usize, occupancy_changed: bool) {
        self.bounds |= occupancy_changed;
        if !self.bounds {
            let w = word as u8;
            let r = self.payload.get_or_insert(w..w + 1);
            r.start = r.start.min(w);
            r.end = r.end.max(w + 1);
        }
    }
}

struct Dirty {
    record: std::ops::Range<usize>,
    payload: Option<std::ops::Range<u8>>,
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
    dirty: Vec<Dirty>,
    empty: usize,
    // A transient overlay on top of the journal. Changes here do not
    // advance the world cursor.
    displaced: HashMap<Cell, bool>,
    // A wake can change the nearest live edit leaf without moving the
    // root bounds. Wet/dry flips at the same addresses keep this key.
    support_epoch: u64,
    lighting: Vec<u32>,
    relight: bool,
}

impl Edits {
    pub(super) fn new(world: &World) -> Self {
        let mut pages = Pages::new();
        for (low, high) in world.stone_cuts() {
            cut_column(&mut pages, low, high);
        }
        put_terrain(&mut pages, world.terrain_edits().map(|(c, m)| (c, terrain(m))));
        let strip = world.fbm_terrain().and_then(|t| t.dirt_runway());
        for (c, wet) in world.fluid_edits() {
            if let Some(p) = point(c) {
                if fluid(0, wet, strip, c) == 0 && world.cell_overrides(c).0.is_none() {
                    continue;
                }
                put(&mut pages, p, |old| fluid(old, wet, strip, c));
            }
        }
        let mut words = vec![0; 3 * WORDS];
        for m in Material::ALL {
            let [r, g, b] = m.color().map(|v| (v * 255.).round() as u32);
            words[m as usize] = r | (g << 8) | (b << 16);
        }
        let mut edits = Self {
            words,
            strip,
            cursor: world.edit_cursor(),
            leaves: HashMap::new(),
            parents: HashMap::new(),
            roots: Vec::new(),
            dirty: Vec::new(),
            empty: 0,
            displaced: HashMap::new(),
            support_epoch: 0,
            lighting: Vec::new(),
            relight: false,
        };
        if !pages.is_empty() {
            edits.append(pages);
        }
        edits.root();
        edits.dirty.clear();
        edits.mark(0..edits.words.len());
        edits
    }

    fn mark(&mut self, record: std::ops::Range<usize>) {
        self.dirty.push(Dirty { record, payload: None });
    }

    fn emit(&mut self, pages: &mut [Box<Page>], parent: usize) {
        let start = self.words.len();
        self.parents.insert(start, parent);
        let mut lo = pages[0].lo;
        let mut hi = pages[0].hi;
        for page in &pages[1..] {
            // Appending may merge a suffix containing reusable empty pages.
            if page.lo[0] > page.hi[0] { continue; }
            if lo[0] > hi[0] {
                (lo, hi) = (page.lo, page.hi);
                continue;
            }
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
            // Suffix merges also understand implicit dry pages. A complete
            // excavation saves the same 512 payload bytes in every tree.
            if flags != DRY_PAGE {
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
        self.leaves.reserve(pages.len());
        while self.roots.len() > 1 && self.roots.last().unwrap().1.ilog2() <= pages.len().ilog2() {
            let (start, _) = self.roots.pop().unwrap();
            let mut i = start;
            while i < self.words.len() {
                self.parents.remove(&i);
                if self.words[i + 3] & LEAF == 0 {
                    i += WORDS;
                    continue;
                }
                let next = self.words[i + 7] as usize * WORDS;
                let compressed = next == i + WORDS;
                if compressed && self.words[i + 3] == LEAF {
                    // A refill retired this skip slot. Its replacement is
                    // already present in pages or in a more recent suffix.
                    i = next;
                    continue;
                }
                let lo = std::array::from_fn(|k| self.words[i + k] as i32);
                let hi = std::array::from_fn(|k| self.words[i + 4 + k] as i32);
                let cells = (!compressed).then(|| {
                    debug_assert_eq!(next, i + LEAF_WORDS);
                    Box::new(self.words[i + WORDS..next].try_into().unwrap())
                });
                pages.insert(
                    lo.map(|v| v >> 3),
                    Box::new(Page {
                        lo,
                        hi,
                        columns: if compressed { u64::MAX } else { 0 },
                        cells,
                    }),
                );
                i = next;
            }
            self.words.truncate(start);
        }
        let start = self.words.len();
        let nodes = 2 * pages.len() - 1;
        let payloads = pages.values().filter(|p| !p.full()).count();
        self.parents.reserve(nodes);
        self.words.reserve(nodes * WORDS + payloads * 128);
        self.roots.push((start, pages.len()));
        self.emit(&mut pages.into_values().collect::<Vec<_>>(), ROOT);
        self.mark(start..self.words.len());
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
        for &(start, _) in &self.roots {
            include(&mut header, &self.words[start..start + WORDS]);
        }
        header[7] = (self.words.len() / WORDS) as u32;
        if self.words[ROOT..ROOT + WORDS] != header {
            self.words[ROOT..ROOT + WORDS].copy_from_slice(&header);
            self.mark(ROOT..ROOT + WORDS);
        }
    }

    pub(super) fn dry_guard(&self, opaque: bool, meadow: bool) -> DryGuard {
        let root = &self.words[ROOT..ROOT + WORDS];
        let meadow = (meadow && root[3] != 0).then(|| [
            std::array::from_fn(|k| root[k] as i32),
            std::array::from_fn(|k| root[k + 4] as i32),
        ]);
        DryGuard {
            opaque,
            meadow,
            support_epoch: if meadow.is_some() { self.support_epoch } else { 0 },
        }
    }

    fn rebuild(&mut self, world: &World) {
        // Fluid migration can compact the forest while the solid snapshot
        // is unchanged. Leave the independent lighting intact in that case.
        let lighting = std::mem::take(&mut self.lighting);
        let epoch = self.support_epoch;
        *self = Self::new(world);
        self.support_epoch = epoch.wrapping_add(1);
        self.replace_lighting(lighting);
    }

    pub(super) fn replace_lighting(&mut self, words: Vec<u32>) {
        self.relight |= !self.lighting.is_empty() || !words.is_empty();
        self.lighting = words;
    }

    /// Only survey the optional payload after the GPU allocation admitted it.
    pub(super) fn uploaded_lighting(&self) -> Option<&[u32]> {
        (!self.relight && (self.words[LIGHT] != 0) == !self.lighting.is_empty())
            .then_some(self.lighting.as_slice())
    }

    pub(super) fn light_flags(&self, probes: u32) -> f32 {
        debug_assert!(probes <= CROWN_PROBES);
        let mut flags = probes;
        if self.strip.is_some() {
            flags |= LIGHT_STRIP;
        }
        // The grade is independent of the point forest. A fluid-only
        // tree must not force a shadow ray above the runway.
        if self
            .roots
            .iter()
            .any(|&(i, _)| self.words[i + 3] & u32::from(PLACED) != 0)
        {
            flags |= LIGHT_PLACED;
        }
        // Only advertise a cavity directory that was actually uploaded.
        if self.words[LIGHT] != 0 && self.lighting.get(7).is_some_and(|n| *n != 0) {
            flags |= LIGHT_CAVITY;
        }
        flags as f32
    }

    pub(super) fn update(&mut self, world: &World) -> bool {
        if self.strip != world.fbm_terrain().and_then(|t| t.dirt_runway()) {
            self.rebuild(world);
            return true;
        }
        let changed = if let Some(cells) = world.edit_candidates(&self.cursor) {
            if cells.is_empty() {
                return false;
            }
            self.apply_cells(world, cells.into_iter().map(|c| (c, None)))
        } else if let Some(writes) = world.terrain_write_span(&self.cursor) {
            let mut pages = Pages::new();
            put_terrain(&mut pages, writes.map(|(c, m, wet)| {
                let base = terrain(m);
                let code = wet.or_else(|| self.displaced.get(&c).copied())
                    .map_or(base, |wet| fluid(base, wet, self.strip, c));
                (c, code)
            }));
            self.apply_pages(pages)
        } else if let Some(cells) = world.dense_edit_candidates(&self.cursor)
            .filter(|c| c.len() * 4 <= world.terrain_edits().len() + world.fluid_edits().len())
        {
            self.apply_cells(world, cells.iter().map(|&c| (c, None)))
        } else {
            self.rebuild(world);
            return true;
        };
        self.cursor = world.edit_cursor();
        // Compact tombstones after substantial rollback or fluid migration.
        // A rebuild resets the transient overlay, which is applied next.
        if self.needs_compaction() {
            self.rebuild(world);
            return true;
        }
        changed
    }

    fn needs_compaction(&self) -> bool {
        self.empty > 64 && self.empty > self.leaves.len() / 4
    }

    fn retire_compressed(&mut self, key: Point, leaf: usize) {
        self.leaves.remove(&key);
        self.words[leaf + 3] = LEAF;
        self.words[leaf + 4] = ((self.words[leaf] as i32) - 1) as u32;
        self.mark(leaf..leaf + WORDS);
    }

    // Only point writes reach here. A zero lane means untouched, so the
    // bounds can grow but never shrink. Rollback, wake migration and other
    // deletions use the ordinary per-cell path or a fresh tree.
    fn apply_pages(&mut self, mut pages: Pages) -> bool {
        let mut touched = HashMap::<usize, Touched>::new();
        let mut support_changed = false;
        pages.retain(|&key, page| {
            let Some(&leaf) = self.leaves.get(&key) else {
                support_changed = true;
                return true;
            };
            if self.words[leaf + 7] as usize * WORDS == leaf + WORDS {
                let mut changed = false;
                for dst in page.materialize() {
                    *dst |= DRY_WORD & !(live_bytes(*dst) * 255);
                    changed |= *dst != DRY_WORD;
                }
                if !changed {
                    return false;
                }
                self.retire_compressed(key, leaf);
                touched.insert(leaf, Touched::default());
                page.lo = key.map(|v| v << 3);
                page.hi = key.map(|v| (v << 3) + 7);
                return true;
            }
            let mut change = Touched::default();
            let payload = &mut self.words[leaf + WORDS..leaf + LEAF_WORDS];
            for (word, (dst, &src)) in payload.iter_mut().zip(page.materialize().iter()).enumerate() {
                if src == 0 {
                    continue;
                }
                let live = live_bytes(src);
                let next = (*dst & !(live * 255)) | src;
                if next != *dst {
                    change.record(word, live & !live_bytes(*dst) != 0);
                    *dst = next;
                }
            }
            if change.bounds {
                support_changed = true;
                for k in 0..3 {
                    self.words[leaf + k] = (self.words[leaf + k] as i32).min(page.lo[k]) as u32;
                    self.words[leaf + k + 4] = (self.words[leaf + k + 4] as i32).max(page.hi[k]) as u32;
                }
            }
            if change.bounds || change.payload.is_some() {
                touched.insert(leaf, change);
            }
            false
        });
        self.finish_updates(pages, touched, false, support_changed)
    }

    /// Apply only changed wet/dry cells. A departing wake restores the
    /// current journal value, including any edit made during its lifetime.
    pub(super) fn update_water(
        &mut self,
        world: &World,
        cells: &HashMap<Cell, bool>,
        edited: bool,
    ) {
        // Migrating wakes also retire pages when there are no solid edits.
        // Compact before diffing so the whole current wake gets reapplied
        // without turning a temporary displacement into a camera cut.
        if self.needs_compaction() {
            self.rebuild(world);
        }
        if self.displaced.is_empty() && cells.is_empty() { return; }
        if !edited && &self.displaced == cells { return; }
        let mut previous = std::mem::take(&mut self.displaced);
        let removed = previous.keys().copied().filter(|c| !cells.contains_key(c))
            .map(|c| (c, None));
        let moved = cells.iter().filter_map(|(&c, &wet)| {
            (edited || previous.get(&c) != Some(&wet)).then_some((c, Some(wet)))
        });
        self.apply_cells(world, removed.chain(moved));
        previous.clone_from(cells);
        self.displaced = previous;
    }

    fn apply_cells(
        &mut self,
        world: &World,
        changes: impl Iterator<Item = (Cell, Option<bool>)>,
    ) -> bool {
        let mut added = Pages::new();
        let mut refit_added = false;
        let mut support_changed = false;
        let mut touched = HashMap::<usize, Touched>::new();
        for (c, displaced) in changes {
            let Some(p) = point(c) else { continue };
            let (m, wet) = world.cell_overrides(c);
            let base = m.map(terrain).unwrap_or(0);
            let code = wet.or(displaced).map_or(base, |wet| fluid(base, wet, self.strip, c));
            let key = p.map(|v| v >> 3);
            let Some(&leaf) = self.leaves.get(&key) else {
                if code != 0 || added.contains_key(&key) {
                    support_changed = true;
                    refit_added |= code == 0;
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
                support_changed |= code == 0;
                self.retire_compressed(key, leaf);
                touched.insert(leaf, Touched::default());
                refit_added |= code == 0;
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
            let old = (*value >> shift) as u8;
            if old == code {
                continue;
            }
            support_changed |= old == 0 || code == 0;
            *value = (*value & !(255 << shift)) | (u32::from(code) << shift);
            let change = touched.entry(leaf).or_default();
            change.record(word, old == 0 || code == 0);
            if code == 0 && !change.shrink {
                change.shrink = (0..3).any(|k| self.words[leaf + k] as i32 == p[k]
                    || self.words[leaf + k + 4] as i32 == p[k]);
            } else if old == 0 {
                for (k, v) in p.into_iter().enumerate() {
                    self.words[leaf + k] = (self.words[leaf + k] as i32).min(v) as u32;
                    self.words[leaf + k + 4] = (self.words[leaf + k + 4] as i32).max(v) as u32;
                }
            }
        }
        self.finish_updates(added, touched, refit_added, support_changed)
    }

    fn finish_updates(
        &mut self,
        mut added: Pages,
        touched: HashMap<usize, Touched>,
        refit_added: bool,
        support_changed: bool,
    ) -> bool {
        if touched.is_empty() && added.is_empty() {
            return false;
        }
        if support_changed {
            self.support_epoch = self.support_epoch.wrapping_add(1);
        }
        let mut inner = std::collections::BTreeSet::new();
        for (i, change) in touched {
            if self.words[i + 7] as usize * WORDS != i + WORDS {
                let flags = leaf_flags(&self.words[i + WORDS..i + LEAF_WORDS]);
                if !change.bounds && self.words[i + 3] == flags {
                    // These are the only child fields ancestors inspect.
                    // Unchanged bounds and flags also certify every parent.
                    self.dirty.push(Dirty { record: i..i + LEAF_WORDS, payload: change.payload });
                    continue;
                }
                if change.shrink {
                    let p = std::array::from_fn(|k| self.words[i + k] as i32);
                    let end = if flags == LEAF { i + WORDS } else { i + LEAF_WORDS };
                    let (lo, hi) = live_bounds(p, &self.words[i + WORDS..end]);
                    self.words[i..i + 3].copy_from_slice(&lo.map(|v| v as u32));
                    self.words[i + 4..i + 7].copy_from_slice(&hi.map(|v| v as u32));
                }
                self.empty -= usize::from(self.words[i + 3] == LEAF);
                self.empty += usize::from(flags == LEAF);
                self.words[i + 3] = flags;
                self.mark(i..i + LEAF_WORDS);
            }
            let mut node = self.parents[&i];
            while node != ROOT && inner.insert(node) {
                node = self.parents[&node];
            }
        }
        // Reversing a compressed page can remove cells as the replacement
        // is materialized. Ordinary new pages have only nonzero inserts.
        if refit_added {
            for page in added.values_mut() {
                (page.lo, page.hi) = live_bounds(page.lo, page.materialize());
                self.empty += usize::from(page.lo[0] > page.hi[0]);
            }
        }
        // Reverse preorder ensures both children are current before refit.
        for i in inner.into_iter().rev() {
            let a = i + WORDS;
            let b = self.words[a + 7] as usize * WORDS;
            let mut node = [0; WORDS];
            include(&mut node, &self.words[a..a + WORDS]);
            include(&mut node, &self.words[b..b + WORDS]);
            node[7] = self.words[i + 7];
            if self.words[i..i + WORDS] != node {
                self.words[i..i + WORDS].copy_from_slice(&node);
                self.mark(i..i + WORDS);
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
        self.dirty.sort_unstable_by_key(|d| d.record.start);
        let mut covered = 0;
        for Dirty { record, payload } in self.dirty.drain(..) {
            let mut r = if let Some(p) = payload {
                let base = record.start + WORDS;
                base + usize::from(p.start)..base + usize::from(p.end)
            } else {
                record.clone()
            };
            // Several ticks can precede an upload. A suffix recompressed
            // on the final tick may be shorter than a previous dirty range.
            r.end = r.end.min(self.words.len());
            if r.is_empty() {
                continue;
            }
            if let Some(last) = out.last_mut().filter(|_| record.start <= covered + 32) {
                last.start = last.start.min(r.start);
                last.end = last.end.max(r.end);
            } else {
                out.push(r);
            }
            covered = covered.max(record.end);
        }
        out
    }

    pub(super) fn has_flight_edits(&self) -> bool {
        self.strip.is_some() || !self.roots.is_empty()
    }

    /// Visit intersecting edit groups in an inclusive native box. Skip
    /// disjoint subtrees and accept contained ones as a unit. Stop early
    /// when the caller has enough evidence. A skipped subtree is either
    /// disjoint, missing the requested flags or covered by its ancestor.
    fn visit_groups(
        &self,
        lo: Point,
        hi: Point,
        mask: u32,
        mut accept: impl FnMut(&[u32]) -> bool,
    ) -> bool {
        // A tall quarry can straddle a seam through every BVH level.
        // After 128 splits retain the whole intersecting branch, exactly
        // as for a partial intersection with a legacy or compressed leaf.
        let mut splits = 128;
        let mut i = ROOT;
        let end = self.words[ROOT + 7] as usize * WORDS;
        while i < end {
            let node = &self.words[i..i + WORDS];
            let flags = node[3];
            // The analytic runway is a cut-and-fill grade. Its header
            // includes fluid flags from independent trees but its own
            // bounds may never stand in for those trees or their flags.
            let strip = flags & RUNWAY != 0;
            let next = if strip {
                i + WORDS
            } else {
                node[7] as usize * WORDS
            };
            let classes = if strip {
                u32::from(CUT | PLACED)
            } else {
                flags
            };
            if classes & mask == 0
                || (0..3).any(|a| node[a] as i32 > hi[a] || (node[a + 4] as i32) < lo[a])
            {
                i = next;
                continue;
            }
            if splits > 0
                && flags & LEAF == 0
                && (0..3).any(|a| (node[a] as i32) < lo[a] || node[a + 4] as i32 > hi[a])
            {
                splits -= 1;
                i += WORDS;
                continue;
            }
            if accept(node) {
                return true;
            }
            i = next;
        }
        false
    }

    // A dry tunnel can invalidate the ocean extinction bound. Require
    // below-sea height and a dry bit within the same intersecting group.
    // Air above a spring and water on its bed must not combine into a
    // fictitious submarine tunnel. Round outwards for the subcell eye
    // and long-range f32 comparisons. Partial leaves can only overreport.
    pub(super) fn cuts_deep_water(&self, eye: Point, range: f32) -> bool {
        let reach = range.ceil() as i32 + 16;
        let lo = eye.map(|v| v.saturating_sub(reach));
        let mut hi = eye.map(|v| v.saturating_add(reach));
        hi[1] = hi[1].min(-frontier_world::highlands::DATUM - 1);
        lo[1] <= hi[1] && self.visit_groups(lo, hi, u32::from(DRY), |_| true)
    }

    /// Conservative extent of a half-open flight core. Cores are aligned
    /// to the 8³ leaves, and the GPU expects an exclusive upper Y bound.
    pub(super) fn flight_bounds(&self, x: i32, z: i32, side: i32) -> Option<FlightBounds> {
        let lo = [x, i32::MIN, z];
        let hi = [x + side - 1, i32::MAX, z + side - 1];
        let mut bounds = FlightBounds {
            bottom: i32::MAX,
            top: i32::MIN,
            placed: false,
        };
        self.visit_groups(lo, hi, 0xf0, |node| {
            bounds.bottom = bounds.bottom.min(node[1] as i32);
            bounds.top = bounds.top.max(node[5] as i32 + 1);
            bounds.placed |= node[3] & u32::from(PLACED) != 0;
            false
        });
        (bounds.bottom < bounds.top).then_some(bounds)
    }

    /// Delay uploads until encode so multiple simulation ticks produce just
    /// one set of writes. The root's skip index excludes spare capacity.
    pub(super) fn upload(
        &mut self,
        d: &wgpu::Device,
        q: &wgpu::Queue,
        buffer: &mut Option<wgpu::Buffer>,
    ) -> crate::Result<bool> {
        if self.dirty.is_empty() && !self.relight {
            return Ok(false);
        }
        let bytes = self.words.len() as u64 * 4;
        let limit =
            u64::from(d.limits().max_storage_buffer_binding_size).min(d.limits().max_buffer_size);
        if bytes > limit {
            return Err("Highlands edits exceed the GPU storage binding limit".into());
        }
        // A lighting cache can never consume the last bytes needed for
        // actual edits. Both sections occupy whole 32-byte reports.
        let extra = self.lighting.len() as u64 * 4;
        debug_assert_eq!(extra % 32, 0);
        let include = extra > 0 && bytes + extra <= limit;
        let required = if include { bytes + extra } else { bytes };
        let grow = buffer.as_ref().is_none_or(|b| b.size() < required);
        if grow {
            *buffer = Some(
                d.create_buffer(&wgpu::BufferDescriptor {
                    label: Some("Highlands edits"),
                    size: (required + required / 4 + 16_384)
                        .next_multiple_of(32)
                        .min(limit),
                    usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
                    mapped_at_creation: false,
                }),
            );
            self.dirty.clear();
            self.mark(0..self.words.len());
        }
        // Keep the optional section anchored to the end. A moving water
        // front can append or retire ordinary leaves without recopying it.
        let buffer = buffer.as_ref().unwrap();
        let base = if include {
            ((buffer.size() - extra) / 32) as u32
        } else {
            0
        };
        if self.words[LIGHT] != base {
            self.words[LIGHT] = base;
            self.mark(LIGHT..LIGHT + 1);
            self.relight = true;
        }
        if base != 0 && (grow || self.relight) {
            q.write_buffer(
                buffer,
                u64::from(base) * 32,
                bytemuck::cast_slice(&self.lighting),
            );
        }
        self.relight = false;
        for range in self.ranges() {
            q.write_buffer(
                buffer,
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

// Mirror meadowGap in report units, counting visited nodes. Exercise
// the actual packed skip links, including omitted payloads and tombstones.
#[cfg(test)]
fn meadow_gap(tree: &Edits, at: Cell, stop: i32, limit: i32) -> (i32, usize) {
    let p = point(at).unwrap();
    let words = &tree.words;
    let gap = |i: usize, k: usize| (words[i + k] as i32 - p[k]).max(p[k] - words[i + 4 + k] as i32);
    let mut best = limit;
    if words[ROOT + 3] & 0xf0 == 0 {
        return (limit, 0);
    }
    if words[ROOT + 3] & RUNWAY != 0 {
        best = best.min(gap(ROOT, 0).max(gap(ROOT, 2)));
        if best <= stop { return (stop, 0); }
    } else if (0..3).any(|k| gap(ROOT, k) >= limit) {
        return (limit, 0);
    }
    let mut visited = 0;
    let mut i = ROOT / WORDS + 1;
    let end = words[ROOT + 7] as usize;
    assert_eq!(end * WORDS, words.len());
    while i < end {
        visited += 1;
        let j = i * WORDS;
        let next = words[j + 7] as usize;
        assert!(next > i && next <= end);
        let lower = (0..3).map(|k| gap(j, k)).max().unwrap();
        if lower >= best || words[j + 3] & 0xf0 == 0 {
            i = next;
        } else if words[j + 3] & LEAF != 0 {
            if lower <= stop { return (stop, visited); }
            best = lower;
            i = next;
        } else if (0..3).all(|k| {
            p[k] - words[j + k] as i32 <= stop && words[j + 4 + k] as i32 - p[k] <= stop
        }) {
            return (stop, visited);
        } else {
            i += 1;
        }
    }
    (best, visited)
}

#[test]
fn highlands_edits_preserve_filtering_between_distant_bites() {
    let at = |x| Cell { x, y: 123, z: -21 };
    let mut world = World::highlands(17);
    let mut tree = Edits::new(&world);
    // Independent leaves, each a single live voxel. Include signed
    // boundaries and suffix merges, then compare with a fresh tree.
    let bites = [-1024, 1024, 1700, -1777, 2311, -2800];
    for x in bites {
        world.replay_terrain_edits([(at(x), Material::Air)]);
        assert!(tree.update(&world));
    }
    for journal in [&tree, &Edits::new(&world)] {
        assert_eq!(meadow_gap(journal, at(0), 256, 512).0, 512);
        for pad in [0, 13, 128] {
            for x in (-3500_i64..=3100).step_by(7) {
                let p = Cell { y: 123 + x % 337, ..at(x) };
                let nearest = bites.iter()
                    .map(|&b| (x - b).abs().max((p.y - 123).abs()))
                    .min().unwrap() as i32;
                let (stop, limit) = (256 + pad, 512 + pad);
                assert_eq!(meadow_gap(journal, p, stop, limit).0, nearest.clamp(stop, limit));
                assert_eq!(meadow_gap(journal, p, limit - 1, limit).0 == limit, nearest >= limit);
            }
        }
    }
    let mut dense = World::highlands(17);
    dense.replay_terrain_edits((0..2048).map(|n| {
        let x = (1024 + 8 * (n / 2)) * if n % 2 == 0 { 1 } else { -1 };
        (at(x), Material::Air)
    }));
    // A single branch and two disjoint child bounds suffice for 2048 pages.
    assert_eq!(meadow_gap(&Edits::new(&dense), at(0), 256, 512), (512, 3));
}

#[test]
fn highlands_edits_preserve_local_water_guard_even_inside_unchanged_root() {
    let strip = frontier_world::DirtRunway::new([0, 0], 4, true);
    let end = strip.native_bounds().1[0] - 1;
    let at = |x: i64| Cell { x: end + 3000 + x, y: 4000, z: 0 };
    for mut world in [World::highlands(8), frontier_habitat::airfield(8, strip)] {
        world.replay_terrain_edits([(at(-1500), Material::Air), (at(1500), Material::Stone)]);
        let mut tree = Edits::new(&world);
        if tree.strip.is_some() {
            // Far above the paved grade is still an analytic cut.
            assert_eq!(meadow_gap(&tree, at(-3000), 256, 512).0, 256);
            assert_eq!(meadow_gap(&tree, at(-2600), 256, 512).0, 400);
        }
        let old = tree.dry_guard(true, true);
        let native = tree.dry_guard(true, false);
        assert_eq!(meadow_gap(&tree, at(0), 256, 512).0, 512);
        tree.update_water(&world, &HashMap::from([(at(0), true)]), false);
        let wet = tree.dry_guard(true, true);
        assert_eq!(old.meadow, wet.meadow);
        assert_ne!(old, wet);
        assert_eq!(meadow_gap(&tree, at(0), 256, 512).0, 256);
        tree.update_water(&world, &HashMap::from([(at(0), false)]), false);
        assert_eq!(wet, tree.dry_guard(true, true));
        tree.update_water(&world, &HashMap::from([(at(400), false)]), false);
        assert_ne!(wet, tree.dry_guard(true, true));
        assert_eq!(meadow_gap(&tree, at(0), 256, 512).0, 400);
        tree.update_water(&world, &HashMap::new(), false);
        assert_eq!(meadow_gap(&tree, at(0), 256, 512).0, 512);
        assert_eq!(native, tree.dry_guard(true, false));
    }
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
    assert_eq!(
        incremental.flight_bounds(-8, 0, 8),
        Some(FlightBounds {
            bottom: -datum,
            top: 8 - datum,
            placed: false
        })
    );
    // Even a partial intersection retains the compressed leaf.
    assert_eq!(
        incremental.flight_bounds(-4, 4, 4),
        incremental.flight_bounds(-8, 0, 8)
    );
    assert_eq!(incremental.flight_bounds(0, 0, 8), None);
    assert_eq!(incremental.flight_bounds(-8, -8, 8), None);
    assert_eq!(page[16] as i32, -8);
    assert_eq!(page[17] as i32, -frontier_world::highlands::DATUM);
    assert_eq!(page[23] as usize * WORDS, page.len());
    world.set_fluid_occupancy([(cell(0), true), (cell(1), true)]);
    world.replay_terrain_edits([(cell(1), Material::Wood)]);
    let page = pack(&world);
    assert_eq!(page[27] & ALL_CUT, 0);
    assert!(incremental.update(&world));
    assert!(incremental.flight_bounds(-8, 0, 8).unwrap().placed);
    assert_eq!(incremental.flight_bounds(0, 0, 8), None);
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
fn highlands_edits_preserve_meadow_bounds_after_rollback() {
    let empty = World::highlands(17);
    let at = |x| Cell { x, y: 123, z: -21 };
    let mut one = empty.clone();
    one.replay_terrain_edits([(at(1024), Material::Air)]);
    let mut both = one.clone();
    both.replay_terrain_edits([
        (at(-1024), Material::Stone),
        (at(-1032), Material::Water),
        // Remove two extrema of the surviving page at the same time.
        (Cell { x: 1027, y: 120, z: -24 }, Material::Wood),
        (Cell { x: 1031, y: 127, z: -17 }, Material::Air),
    ]);

    // The root gap is a lower bound for meadowGap. Rollback can move it
    // past both ends of the 256..512 ramp, enabling the fast rejection.
    let gap = |tree: &Edits| {
        let [lo, hi] = tree.dry_guard(true, true).meadow.unwrap();
        let p = point(at(0)).unwrap();
        (0..3).map(|k| (lo[k] - p[k]).max(p[k] - hi[k])).max().unwrap()
    };
    let mut tree = Edits::new(&both);
    assert!(gap(&tree) <= 256);
    let mut gpu = tree.words.clone();
    tree.ranges();
    for world in [&one, &empty, &one, &both, &one] {
        assert!(tree.update(world));
        assert_eq!(tree.words.len(), gpu.len());
        for r in tree.ranges() {
            gpu[r.clone()].copy_from_slice(&tree.words[r]);
        }
        assert_eq!(gpu, tree.words);
        let fresh = Edits::new(world);
        // Skip addresses differ because the incremental tree keeps slots.
        assert_eq!(&gpu[ROOT..ROOT + 7], &fresh.words[ROOT..ROOT + 7]);
        assert_eq!(tree.light_flags(0), fresh.light_flags(0));
        for x in [-1032, -1024, 1024] {
            assert_eq!(tree.flight_bounds(x, -24, 8), fresh.flight_bounds(x, -24, 8));
        }
    }
    assert_eq!(gap(&tree), 1024);
}

#[test]
fn highlands_edits_preserve_extrema_on_compressed_rollback() {
    let at = |i: i64| Cell { x: -8 + (i & 7), y: -16 + ((i >> 3) & 7), z: -8 + (i >> 6) };
    let mut one = World::highlands(18);
    one.replay_terrain_edits([(at(317), Material::Air)]);
    let mut full = one.clone();
    full.replay_terrain_edits((0..512).map(|i| (at(i), Material::Air)));
    let mut tree = Edits::new(&full);
    assert_eq!(tree.words.len(), 4 * WORDS);
    let probe = Cell { x: -400, ..at(0) };
    assert_eq!(meadow_gap(&tree, probe, 256, 512).0, 392);
    for world in [&one, &full, &one] {
        assert!(tree.update(world));
        let fresh = Edits::new(world);
        assert_eq!(&tree.words[ROOT..ROOT + 7], &fresh.words[ROOT..ROOT + 7]);
        assert_eq!(meadow_gap(&tree, probe, 256, 512).0, meadow_gap(&fresh, probe, 256, 512).0);
        assert!(tree.cuts_deep_water(point(at(317)).unwrap(), 1.));
    }
    // Every byte lane can be the last live cell, including the high bit.
    for i in 0..512 {
        let p = point(at(i)).unwrap();
        let (word, shift) = address(p);
        let mut cells = [0; 128];
        cells[word] = u32::from([WET, DRY, PLACED | 3][i as usize % 3]) << shift;
        assert_eq!(live_bounds(point(at(0)).unwrap(), &cells), (p, p));
    }
}

#[test]
fn highlands_edits_preserve_moving_water_without_retaining_its_entire_path() {
    let world = World::empty(3);
    let mut tree = Edits::new(&world);
    for x in 0..240 {
        let c = Cell { x: x * 8, y: 1, z: 1 };
        let wake = HashMap::from([(c, true)]);
        assert!(!tree.update(&world));
        let old = tree.dry_guard(true, true);
        let native = tree.dry_guard(true, false);
        tree.update_water(&world, &wake, false);
        assert!(tree.leaves.len() <= 66);
        let p = point(c).unwrap();
        assert_ne!(old, tree.dry_guard(true, true));
        assert_eq!(tree.dry_guard(true, true).meadow, Some([p, p]));
        assert_eq!(native, tree.dry_guard(true, false));
        let i = tree.leaves[&p.map(|v| v >> 3)];
        let (word, shift) = address(p);
        assert_eq!((tree.words[i + WORDS + word] >> shift) as u8, WET);
        tree.ranges();
    }
    tree.update_water(&world, &HashMap::new(), false);
    assert!(tree.displaced.is_empty());
    assert_eq!(tree.dry_guard(true, true).meadow, None);
    assert_eq!(world.terrain_edits().len(), 0);
}

#[test]
fn highlands_edits_preserve_dry_reuse_for_equivalent_water_guards() {
    let world = World::highlands(20);
    let mut tree = Edits::new(&world);
    let cell = Cell { x: -4, y: -2, z: 3 };
    let eye = point(cell).unwrap();
    let wake = |wet| HashMap::from([(cell, wet)]);
    let key = |t: &Edits| t.dry_guard(!t.cuts_deep_water(eye, 100.), true);
    tree.update_water(&world, &wake(true), false);
    let wet = key(&tree);
    assert!(wet.opaque);
    tree.update_water(&world, &wake(false), false);
    assert_eq!(wet.meadow, key(&tree).meadow);
    assert!(!key(&tree).opaque);
    tree.update_water(&world, &wake(true), false);
    assert_eq!(wet, key(&tree));
    tree.ranges();
    tree.update_water(&world, &wake(true), false);
    assert!(tree.ranges().is_empty());
}

#[test]
fn highlands_edits_preserve_new_obstructions_when_water_recedes() {
    let mut world = World::highlands(44);
    let low = Cell { x: -9, y: 159, z: 12 };
    let high = Cell { x: -8, y: 160, ..low };
    world.replay_terrain_edits([(low, Material::Water), (high, Material::Air)]);
    let mut tree = Edits::new(&world);
    let read = |tree: &Edits, c: Cell| {
        let p = point(c).unwrap();
        let i = tree.leaves[&p.map(|v| v >> 3)];
        let (word, shift) = address(p);
        (tree.words[i + WORDS + word] >> shift) as u8
    };
    let moved = HashMap::from([(low, false), (high, true)]);
    tree.update_water(&world, &moved, false);
    assert_eq!(read(&tree, low), CUT | DRY);
    assert_eq!(read(&tree, high), CUT | WET);
    tree.ranges();
    assert!(!tree.update(&world));
    tree.update_water(&world, &moved, false);
    assert!(tree.ranges().is_empty());
    world.set(high, Material::Stone);
    assert!(tree.update(&world));
    tree.update_water(&world, &HashMap::new(), true);
    assert_eq!(read(&tree, low), CUT | WET);
    assert_eq!(read(&tree, high), PLACED | Material::Stone as u8);
}

#[cfg(test)]
impl Edits {
    // Model one flush with enough existing capacity and no lighting data.
    pub(super) fn take_queued_edit_bytes(&mut self) -> usize {
        self.ranges().iter().map(|r| r.len() * 4).sum()
    }

    pub(super) fn assert_terrain_edit(&self, c: Cell, material: Material) {
        assert_eq!(Self::read(&self.words, c) as u8, terrain(material), "packed edit at {c:?}");
    }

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
}

#[test]
fn highlands_incremental_edits_match_fresh_traversal() {
    let read = Edits::read;
    let cell = |x| Cell { x, y: 3, z: -1 };
    for mut world in [
        World::highlands(8),
        frontier_habitat::airfield(8, frontier_world::DirtRunway::new([0, 0], 4, true)),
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
            assert_eq!(&gpu[ROOT..ROOT + 7], &fresh[ROOT..ROOT + 7]);
            for &c in &probes {
                assert_eq!(read(&gpu, c), read(&fresh, c));
            }
            assert!(!edits.update(&world));
        }
        assert!(edits.update(&snapshot));
        let fresh = pack(&snapshot);
        assert_eq!(&edits.words[ROOT..ROOT + 7], &fresh[ROOT..ROOT + 7]);
        for c in probes {
            assert_eq!(read(&edits.words, c), read(&fresh, c));
        }
    }

    // A cut larger than the ordinary journal inside an already built world.
    // Compare only the uploaded ranges, including cross-page holes and a
    // complete rollback. A stale or branched cursor must force a rebuild.
    let mut world = World::empty(17);
    let at = |i: i64| Cell { x: i % 64 - 32, y: i / 4096, z: i / 64 % 64 - 32 };
    world.replay_terrain_edits((0..32768).map(|i| (at(i), Material::Stone)));
    let base = world.clone();
    let mut edits = Edits::new(&world);
    let mut gpu = edits.words.clone();
    edits.ranges();
    let cursor = world.edit_cursor();
    let cut = (0..6144).map(|i| at(5 + i % 12 + 64 * (i / 12)));
    assert_eq!(world.excavate_batch(cut).len(), 6144);
    assert!(world.edit_candidates(&cursor).is_none());
    assert_eq!(world.dense_edit_candidates(&cursor).unwrap().len(), 6144);
    assert!(edits.update(&world));
    let writes = edits.ranges();
    assert!(writes.iter().map(|r| r.len()).sum::<usize>() < gpu.len());
    for r in writes {
        gpu[r.clone()].copy_from_slice(&edits.words[r]);
    }
    let fresh = pack(&world);
    for i in 0..32768 {
        assert_eq!(read(&gpu, at(i)), read(&fresh, at(i)));
    }
    let mut branch = base.clone();
    branch.set(at(7), Material::Wood);
    assert!(world.dense_edit_candidates(&branch.edit_cursor()).is_none());
    assert!(base.dense_edit_candidates(&world.edit_cursor()).is_none());
    assert!(edits.update(&base));
    assert_eq!(edits.words, pack(&base));
    world.set(at(9000), Material::Wood);
    assert!(world.dense_edit_candidates(&cursor).is_none());

    // Recreate F9's fork from the authored world with enough edits to
    // overflow both journals. Reuse the old GPU allocation, including
    // its unmodified tail. The new root must hide every retired leaf.
    let water = |x, y| Cell { x, y, z: -1 };
    let mut source = World::highlands(44);
    source.replay_terrain_edits([-9, -8].into_iter().flat_map(|x| [
        (water(x, 159), Material::Water), (water(x, 160), Material::Air),
    ]));
    let far = |i: i64| Cell { x: i % 64 + 512, y: 128 + i / 4096, z: i / 64 % 64 };
    let mut saved = source.clone();
    saved.replay_terrain_edits((0..65_537).map(|i| (far(i), Material::Air)));
    let mut live = saved.clone();
    live.replay_terrain_edits((0..65_537).map(|i| (far(i), Material::Stone)));
    let mut restored = source.clone();
    restored.replay_terrain_edits(saved.terrain_edits());
    let mut tree = Edits::new(&live);
    assert!(restored.edit_candidates(&tree.cursor).is_none());
    assert!(restored.dense_edit_candidates(&tree.cursor).is_none());
    let mut allocation = Vec::new();
    let wave = |x| HashMap::from([(water(x, 159), false), (water(x, 160), true)]);
    for (world, moved) in [(&live, wave(-9)), (&restored, wave(-8)), (&restored, HashMap::new())] {
        let changed = tree.update(world);
        tree.update_water(world, &moved, changed);
        allocation.resize(allocation.len().max(tree.words.len()), u32::MAX);
        for range in tree.ranges() {
            allocation[range.clone()].copy_from_slice(&tree.words[range]);
        }
        let end = allocation[ROOT + 7] as usize * WORDS;
        let mut expected = world.clone();
        expected.restore_fluid_edits(moved.into_iter().collect());
        let fresh = pack(&expected);
        assert_eq!(&allocation[ROOT..ROOT + 7], &fresh[ROOT..ROOT + 7]);
        for c in [water(-9,159), water(-9,160), water(-8,159), water(-8,160),
                  far(0), far(63), far(64), far(65_535), far(65_536)] {
            assert_eq!(read(&allocation[..end], c), read(&fresh, c), "{c:?}");
        }
        assert_eq!(world.fluid_edits().len(), 0);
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

#[test]
fn highlands_edits_preserve_underwater_clipping_guard() {
    let mut world = frontier_habitat::airfield(8, frontier_world::DirtRunway::new([0, 0], 4, true));
    let cell = Cell { x: 250_000, y: -100, z: 0 };
    let eye = point(cell).unwrap();
    world.replay_terrain_edits([(Cell { y: 90, ..cell }, Material::Air)]);
    let mut edits = Edits::new(&world);
    assert!(!edits.cuts_deep_water(eye, 96000.));
    world.replay_terrain_edits([(cell, Material::Air)]);
    assert!(edits.update(&world));
    assert!(edits.cuts_deep_water(eye, 100.));
    assert!(!edits.cuts_deep_water([0, eye[1], 0], 96000.));
    world.replay_terrain_edits([(cell, Material::Stone)]);
    assert!(edits.update(&world));
    assert!(!edits.cuts_deep_water(eye, 100.));
}

#[test]
fn highlands_edits_preserve_flight_ownership_at_negative_seams_and_rollback() {
    use frontier_world::highlands::DATUM;
    const SIDE: i32 = 192 * 1024;
    let left = -SIDE / 2;
    let cell = |x: i32, y: i32, z: i32| Cell {
        x: x.into(),
        y: (y + DATUM).into(),
        z: z.into(),
    };
    let mut world = World::highlands(8);
    let tower = cell(left - 1, 82_000, -1);
    let cut = cell(left, 20, left);
    let water = cell(left + 2 * SIDE, -2_000, left + SIDE - 1);
    let shaft = cell(left, -22_000, left - 1);
    world.replay_terrain_edits([
        (tower, Material::Wood),
        (cut, Material::Air),
        (water, Material::Water),
        (shaft, Material::Air),
    ]);
    let original = world.clone();
    let mut edits = Edits::new(&world);
    let core =
        |edits: &Edits, x: i32, z: i32| edits.flight_bounds(left + x * SIDE, left + z * SIDE, SIDE);
    let one = |y, placed| {
        Some(FlightBounds {
            bottom: y,
            top: y + 1,
            placed,
        })
    };
    assert_eq!(core(&edits, -1, 0), one(82_000, true));
    assert_eq!(core(&edits, 0, 0), one(20, false));
    assert_eq!(core(&edits, 1, 0), None);
    assert_eq!(core(&edits, 2, 0), one(-2_000, false));
    assert_eq!(core(&edits, 0, -1), one(-22_000, false));

    world.replay_terrain_edits([(cell(left + SIDE, 74_000, 0), Material::Stone)]);
    assert!(edits.update(&world));
    assert_eq!(core(&edits, 1, 0), one(74_000, true));
    assert_eq!(core(&edits, 0, 0), one(20, false));
    assert!(edits.update(&original));
    assert_eq!(core(&edits, 1, 0), None);
    assert_eq!(core(&edits, 0, 0), one(20, false));

    let runway = frontier_world::DirtRunway::new([0, 0], DATUM.into(), true);
    let mut world = frontier_habitat::airfield(8, runway);
    world.replay_terrain_edits([(tower, Material::Wood), (water, Material::Water)]);
    let edits = Edits::new(&world);
    assert_eq!(
        core(&edits, 0, 0),
        Some(FlightBounds {
            bottom: -24064,
            top: 0,
            placed: true
        })
    );
    assert_eq!(core(&edits, -1, 0), one(82_000, true));
    assert_eq!(core(&edits, 1, 0), None);
    assert_eq!(core(&edits, 2, 0), one(-2_000, false));
}

#[test]
fn highlands_edits_preserve_conservative_bounds_when_seam_work_is_capped() {
    // Split along height at nearly every interior node. The two leaves
    // at each level belong to opposite sides of the X seam.
    let mut world = World::highlands(8);
    world.replay_terrain_edits((0..1024).map(|n| {
        let x = (n % 2) - 1;
        let y = (n / 2) * 8;
        let m = if n > 1020 {
            Material::Stone
        } else {
            Material::Air
        };
        (Cell { x, y, z: 1 }, m)
    }));
    let edits = Edits::new(&world);
    let datum = frontier_world::highlands::DATUM;
    for x in [-8, 0] {
        let b = edits.flight_bounds(x, 0, 8).unwrap();
        assert!(b.placed && b.bottom <= -datum && b.top > 511 * 8 - datum);
    }
}

#[test]
fn highlands_edits_preserve_underwater_clipping_for_unrelated_dry_and_wet_cells() {
    let eye = point(Cell { x: 0, y: 20, z: 0 }).unwrap();
    let mut world = World::highlands(8);
    let at = |x, y| Cell { x, y, z: 0 };
    // The initial immutable tree spans both sea level and the camera
    // but has no dry override below sea level near the eye.
    world.replay_terrain_edits([
        (at(0, 0), Material::Air),
        (at(0, -1), Material::Water),
        (at(-150_000, -20), Material::Air),
        (at(150_000, -20), Material::Air),
    ]);
    let mut edits = Edits::new(&world);
    assert!(!edits.cuts_deep_water(eye, 96_000.));
    assert!(edits.cuts_deep_water(eye, 150_000.));
    let before = world.clone();
    world.restore_fluid_edits([(at(-116, -1), false)].into());
    assert!(edits.update(&world));
    // Reach includes 16 cells of outward padding, on both sides.
    assert!(edits.cuts_deep_water(eye, 100.));
    assert!(!edits.cuts_deep_water(eye, 99.));
    assert!(edits.update(&before));
    assert!(!edits.cuts_deep_water(eye, 96_000.));
}

#[test]
fn highlands_edits_preserve_archived_underwater_cuts_and_refills() {
    let mut world = World::highlands(8);
    let at = |y| Cell { x: -3, y, z: 4 };
    world.cut_stone_columns(&[(at(-23000), -22980)]).unwrap();
    let mut edits = Edits::new(&world);
    let eye = point(at(-22990)).unwrap();
    assert!(edits.cuts_deep_water(eye, 100.));
    world.replay_terrain_edits((-23000..=-22980).map(|y| (at(y), Material::Stone)));
    assert!(edits.update(&world));
    assert!(!edits.cuts_deep_water(eye, 100.));
}

#[test]
fn highlands_edits_preserve_all_underwater_hazards_against_point_scan() {
    let mut world = World::highlands(8);
    let mut edits = Edits::new(&world);
    for batch in 0..6 {
        let first = 173 * batch;
        world.replay_terrain_edits((first..first + 173).map(|i| {
            let c = Cell {
                x: (233 * i) % 1409 - 704,
                y: (67 * i) % 97 - 48,
                z: (151 * i) % 1103 - 551,
            };
            let m = [Material::Air, Material::Stone, Material::Water][(i % 3) as usize];
            (c, m)
        }));
        assert!(edits.update(&world));
        for x in [-640, -97, 0, 499] {
            for z in [-99, 0, 444] {
                let eye = point(Cell { x, y: 2, z }).unwrap();
                for range in [1, 32, 130, 512] {
                    let actual = world.terrain_edits().any(|(c, m)| {
                        let p = point(c).unwrap();
                        m == Material::Air && c.y < 0 &&
                            (0..3).all(|j| (p[j] - eye[j]).abs() <= range + 16)
                    });
                    assert!(!actual || edits.cuts_deep_water(eye, range as f32));
                }
            }
        }
    }
}

#[test]
fn highlands_edits_preserve_lighting_payload_when_fluid_compacts_the_forest() {
    let mut world = World::highlands(9);
    let at = Cell { x: -3, y: 40_000, z: 5 };
    let mut journal = Edits::new(&world);
    assert_eq!(journal.light_flags(0), 0.);
    let mut payload = vec![0; 144];
    payload[7] = 1;
    journal.replace_lighting(payload.clone());
    assert!(journal.relight);
    assert_eq!(journal.light_flags(2), 2.);
    journal.words[LIGHT] = 100;
    assert_eq!(journal.light_flags(2), (2 | LIGHT_CAVITY) as f32);

    world.set_fluid_occupancy([(at, true)]);
    journal.update(&world);
    assert_eq!(journal.lighting, payload);
    journal.rebuild(&world);
    assert_eq!(journal.lighting, payload);
    assert_eq!(
        journal.words[ROOT + 7] as usize * WORDS,
        journal.words.len()
    );
    assert_eq!(journal.words[LIGHT], 0);
    assert!(journal.relight);

    world.replay_terrain_edits([(at, Material::Flower)]);
    journal.update(&world);
    assert_eq!(journal.light_flags(0), LIGHT_PLACED as f32);
    journal.replace_lighting(Vec::new());
    assert!(journal.lighting.is_empty());
    let strip = frontier_world::DirtRunway::new([0, 0], 0, true);
    let runway = Edits::new(&frontier_habitat::airfield(11, strip));
    assert_eq!(runway.light_flags(3), (3 | LIGHT_STRIP) as f32);
}

#[cfg(test)]
#[path = "construction_regression.rs"]
mod construction_regression;

#[cfg(test)]
#[path = "highland_edit_batches.rs"]
mod batches;
