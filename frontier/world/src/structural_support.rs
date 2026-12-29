//! Gravity following native edits. A node is an entire face-connected vertical
//! run, with exact horizontal connections wherever two neighbors overlap in Y.
use crate::{tree_felling::DetachedVoxelBody, vegetation::PlantVoxel, Cell, Material, World};
use std::collections::{HashMap, HashSet, VecDeque};

/// Exact vertical runs of one material. Ownership stays with the worker until
/// publication. The renderer streams the runs directly into occupied bricks.
pub struct TerrainPiece {
    runs: Vec<(Cell, i64, Material)>,
    count: usize,
}

impl TerrainPiece {
    pub fn pivot(&self) -> Cell {
        self.runs[0].0
    }
    pub fn len(&self) -> usize {
        self.count
    }
    pub fn is_empty(&self) -> bool {
        self.count == 0
    }
    /// Each interval is inclusive and uses absolute world Y.
    pub fn runs(&self) -> &[(Cell, i64, Material)] {
        &self.runs
    }
    pub fn cells(&self) -> impl Iterator<Item = PlantVoxel> + Clone + '_ {
        self.runs.iter().flat_map(|&(base, top, material)| {
            (base.y..=top).map(move |y| PlantVoxel {
                cell: Cell { y, ..base },
                material,
                color: material.color(),
            })
        })
    }
}

#[path = "beam.rs"]
mod beam;
pub use beam::{BeamAxis, BeamLoad, BeamStress, FailureMode};

#[path = "section_load.rs"]
mod section_load;

type Column = (i64, i64);

#[derive(Debug, Clone, Copy, Eq, PartialEq, Hash, Ord, PartialOrd)]
struct Span {
    x: i64,
    z: i64,
    bottom: i64,
    top: i64, // inclusive
}

impl Span {
    fn rooted(self, world: &World) -> bool {
        world.anchors.as_ref().map_or(self.bottom == i64::MIN, |anchors| {
            anchors
                .range((self.x, self.z, self.bottom)..=(self.x, self.z, self.top))
                .next()
                .is_some()
        })
    }

    // Keep connectivity independent of material, then reuse the same point
    // overrides for mass and ownership. A gap can be a generated stratum or
    // a column whose tile was invalidated. Resolve it against this snapshot.
    // True certifies that every visited voxel has an existing point edit.
    fn materials(
        self,
        world: &World,
        edits: &EditTiles,
        mut visit: impl FnMut(i64, i64, Material),
    ) -> bool {
        let runs = edited_column(edits, self.x, self.z);
        let mut y = self.bottom;
        let mut source = None;
        let mut i = runs.partition_point(|r| r.top < self.bottom);
        loop {
            let end = if let Some(r) = runs.get(i).filter(|r| r.bottom <= y) {
                i += 1;
                let end = r.top.min(self.top);
                visit(y, end, r.material);
                end
            } else {
                let end = runs.get(i).map_or(self.top, |r| self.top.min(r.bottom - 1));
                let column = source.get_or_insert_with(|| world.column(self.x, self.z));
                for h in y..=end {
                    visit(h, h, column.material_without_fluid(h));
                }
                end
            };
            if end == self.top {
                return source.is_none();
            }
            y = end + 1;
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct EditRun {
    bottom: i64,
    top: i64,
    material: Material,
}

fn append_run(runs: &mut Vec<EditRun>, y: i64, material: Material) {
    if let Some(last) = runs.last_mut() {
        debug_assert!(last.top < y);
        if last.top.checked_add(1) == Some(y) && last.material == material {
            last.top = y;
            return;
        }
    } else {
        // A crater usually has a single air interval in each column.
        runs.reserve_exact(1);
    }
    runs.push(EditRun { bottom: y, top: y, material });
}

type EditTile = HashMap<Column, Vec<EditRun>>;
type EditTiles = HashMap<Column, EditTile>;

fn edited_column(tiles: &EditTiles, x: i64, z: i64) -> &[EditRun] {
    tiles
        .get(&(x.div_euclid(16), z.div_euclid(16)))
        .and_then(|tile| tile.get(&(x, z)))
        .map_or(&[], Vec::as_slice)
}

fn edit_tile(world: &World, (tx, tz): Column) -> EditTile {
    let (x, z) = (tx * 16, tz * 16);
    let mut tile = EditTile::new();
    // Each spatial bucket and the ordered fallback enumerate the Y values
    // of any fixed X,Z in ascending order. Reject stale sibling edits and
    // fluid-only entries. A compact cavity contributes its two point ends.
    let mut record = |p: Cell| {
        let Some(&material) = world.edits.point(&p) else { return };
        let runs = tile.entry((p.x, p.z)).or_default();
        append_run(runs, p.y, material);
    };
    let (a, b) = (i128::from(x), i128::from(z));
    let (index, _) = world.edit_index.lock().unwrap().query(
        [a, i128::from(i64::MIN), b],
        [a + 16, i128::from(i64::MAX) + 1, b + 16],
        |p| {
            record(p);
            false // consume in place, without an intermediate point list
        },
    );
    if index.is_none() {
        let first = Cell { x, y: i64::MIN, z };
        let last = Cell { x: x + 15, y: i64::MAX, z: z + 15 };
        for &p in world.edits.keys_between(first, last) {
            if (z..=z + 15).contains(&p.z) {
                record(p);
            }
        }
    }
    tile
}

fn overlapping(spans: &[Span], bottom: i64, top: i64) -> impl Iterator<Item = Span> + '_ {
    let first = spans.partition_point(|s| s.top < bottom);
    spans[first..].iter().copied().take_while(move |s| s.bottom <= top)
}

fn sides(x: i64, z: i64) -> impl Iterator<Item = Column> {
    [
        x.checked_sub(1).map(|a| (a, z)),
        x.checked_add(1).map(|a| (a, z)),
        z.checked_sub(1).map(|b| (x, b)),
        z.checked_add(1).map(|b| (x, b)),
    ]
    .into_iter()
    .flatten()
}

pub(super) fn neighbors(c: Cell) -> impl Iterator<Item = Cell> {
    sides(c.x, c.z).map(move |(x, z)| Cell { x, z, ..c }).chain(
        [c.y.checked_sub(1), c.y.checked_add(1)]
            .into_iter()
            .flatten()
            .map(move |y| Cell { y, ..c }),
    )
}

/// A support path may enter a column several times at different heights.
/// Keep the first visit from the root, so an edit invalidates every later
/// step with one lookup. Other spans in the same column still need a flood.
#[derive(Default)]
struct GroundPath {
    first: HashMap<Column, (usize, Span)>,
    intact: usize,
}

impl GroundPath {
    fn contains(&self, s: Span) -> bool {
        self.first.get(&(s.x, s.z)).is_some_and(|&(i, p)| i < self.intact && p == s)
    }

    fn keep(&mut self, root: Span, frontier: &VecDeque<(Span, usize)>, mut i: usize) {
        if i + 2 <= self.intact {
            return;
        }
        let mut path = vec![root];
        while let Some(&(p, parent)) = frontier.get(i) {
            path.push(p);
            i = parent;
        }
        if path.len() > self.intact {
            self.first.clear();
            self.intact = path.len();
            for (i, p) in path.into_iter().enumerate() {
                self.first.entry((p.x, p.z)).or_insert((i, p));
            }
        }
    }
}

#[derive(Default)]
pub(crate) struct SupportSearch {
    columns: HashMap<Column, (Vec<Span>, i64)>,
    // Query the existing edit index once per metre-wide tile.
    edit_tiles: EditTiles,
    // Conservative since invalidations do not refund the retention budget.
    allocated_runs: usize,
    allocated_spans: usize,
    // A completed section with no feet is already a whole terrain component.
    // Only valid for the current search, before any intervening mutation.
    unloaded: HashMap<Span, HashSet<Span>>,
    supported: HashSet<Span>,
    released: HashSet<Span>,
    // One exact path in root-to-tip order. Never include a plant or a
    // provisional bearing. Changes invalidate the path from that column on.
    path: GroundPath,
    trace_path: bool,
    #[cfg(test)]
    flood_visits: usize,
}

/// Worker-local vertical connectivity and one witnessed path to ground.
/// A cursor avoids pinning a writable edit snapshot. No unsupported result
/// survives an edit, including an edit far from the last cut.
#[derive(Default)]
pub struct SupportCache {
    source: Option<crate::EditCursor>,
    search: SupportSearch,
    fractured_under_load: bool,
}

impl SupportCache {
    /// True if the last cached pass broke a bearing or a beam under load.
    /// Even disjoint removals can unload the span, so a worker must retry
    /// such a result if the terrain edits changed during the solve.
    pub fn fractured_under_load(&self) -> bool {
        self.fractured_under_load
    }

    fn checkout(&mut self, world: &World) -> SupportSearch {
        self.fractured_under_load = false;
        let mut search = std::mem::take(&mut self.search);
        let changes = self.source.take().and_then(|cursor| world.edit_candidates(&cursor));
        let Some(changes) = changes else {
            // Source replacement, different vegetation masks or expired
            // branch history. No guesses about which columns survived.
            return SupportSearch::default();
        };
        search.invalidate_columns(&changes);
        search
    }
}

impl SupportSearch {
    fn within_budget(&self) -> bool {
        self.columns.len() <= 8192 && self.edit_tiles.len() <= 256
            && self.allocated_runs <= 65_536 && self.allocated_spans <= 65_536
    }

    // A surface cut can expose a thin shell around millions of new air
    // overrides. Read those leaves once in canonical order, without doing
    // an index lookup for each interior voxel. Only publish complete tiles.
    // Sparse, far-apart changes keep the individual tile query.
    fn prepare_tiles(&mut self, world: &World, changed: &[Cell]) {
        if changed.len() < 32 || !self.edit_tiles.is_empty() || world.edits.is_empty() {
            return;
        }
        let (mut x0, mut x1, mut z0, mut z1) = (i64::MAX, i64::MIN, i64::MAX, i64::MIN);
        for c in changed {
            x0 = x0.min(c.x);
            x1 = x1.max(c.x);
            z0 = z0.min(c.z);
            z1 = z1.max(c.z);
        }
        x0 = x0.saturating_sub(1) & !15;
        z0 = z0.saturating_sub(1) & !15;
        x1 = x1.saturating_add(1) | 15;
        z1 = z1.saturating_add(1) | 15;
        let depth = z1.abs_diff(z0).saturating_add(1);
        let area = depth.saturating_mul(x1.abs_diff(x0).saturating_add(1));
        if area > changed.len().min(256) as u64 * 256 {
            return;
        }
        let (depth, area) = (depth as usize, area as usize);
        let first = Cell { x: x0, y: i64::MIN, z: i64::MIN };
        let last = Cell { x: x1, y: i64::MAX, z: i64::MAX };
        let Some(entries) = world.edits.bounded_span(first, last, area * 32) else {
            return;
        };
        let slot = |x: i64, z: i64| (x - x0) as usize * depth + (z - z0) as usize;
        let mut runs = vec![Vec::new(); area];
        let mut allocated = 0;
        for &(p, m) in entries {
            if (z0..=z1).contains(&p.z) {
                let v = &mut runs[slot(p.x, p.z)];
                let old = v.capacity();
                append_run(v, p.y, m);
                allocated += v.capacity() - old;
                if allocated > 262_144 {
                    return;
                }
            }
        }
        for tx in (x0 >> 4)..=(x1 >> 4) {
            for tz in (z0 >> 4)..=(z1 >> 4) {
                let mut tile = EditTile::new();
                for x in (tx << 4)..=(tx << 4) + 15 {
                    for z in (tz << 4)..=(tz << 4) + 15 {
                        let v = &mut runs[slot(x, z)];
                        if !v.is_empty() {
                            tile.insert((x, z), std::mem::take(v));
                        }
                    }
                }
                self.edit_tiles.insert((tx, tz), tile);
            }
        }
        self.allocated_runs += allocated;
    }

    fn column(&mut self, world: &World, x: i64, z: i64) -> &[Span] {
        self.columns.entry((x, z)).or_insert_with(|| {
            let tile = (x.div_euclid(16), z.div_euclid(16));
            let changes = self.edit_tiles.entry(tile).or_insert_with(|| {
                let map = edit_tile(world, tile);
                self.allocated_runs += map.values().map(Vec::capacity).sum::<usize>();
                map
            });
            let edits = changes.get(&(x, z)).map_or(&[][..], Vec::as_slice);
            let mut spans = Vec::<Span>::with_capacity(usize::from(world.is_highlands()));
            let mut extend = |bottom, top| {
                if let Some(last) = spans.last_mut().filter(|s| s.top.checked_add(1) == Some(bottom)) {
                    last.top = top;
                } else {
                    spans.push(Span { x, z, bottom, top });
                }
            };
            if world.is_empty_source() {
                for r in edits.iter().filter(|r| r.material.is_blocking()) {
                    extend(r.bottom, r.top);
                }
                self.allocated_spans += spans.capacity();
                return (spans, 0);
            }
            if world.is_highlands()
                && world.rock_formations().is_empty()
                && world.topology_base.is_none()
                && !world.fbm_terrain().and_then(|t| t.dirt_runway())
                    .is_some_and(|r| r.contains_column(x, z))
                && !world.edits.overlaps_void(x, z, i64::MIN, i64::MAX)
            {
                // Highlands profiles alternate from solid bedrock. Merge
                // overrides in one pass, including those spanning multiple
                // roofs. Water and empty source intervals carry no load.
                let mut edges = Vec::new();
                crate::highlands::extend_edges(world.seed(), x, z, &mut edges);
                let ground = *edges.last().unwrap() as i64;
                let mut low = i128::from(i64::MIN);
                let mut i = 0;
                edges.push(i128::from(i64::MAX) + 1);
                for (n, high) in edges.into_iter().enumerate() {
                    while let Some(r) = edits.get(i).filter(|r| i128::from(r.bottom) < high) {
                        if n % 2 == 0 && low < i128::from(r.bottom) {
                            extend(low as i64, r.bottom - 1);
                        }
                        if r.material.is_blocking() {
                            extend(r.bottom, r.top);
                        }
                        low = i128::from(r.top) + 1;
                        i += 1;
                    }
                    if n % 2 == 0 && low < high {
                        extend(low as i64, (high - 1) as i64);
                    }
                    low = low.max(high);
                }
                self.allocated_spans += spans.capacity();
                return (spans, ground);
            }
            let column = world.column(x, z);
            let ground = column.ground_height_cells();
            let mut edges = vec![
                i128::from(i64::MIN),
                i128::from(ground),
                i128::from(column.height_cells()),
                i128::from(i64::MAX) + 1,
            ];
            if world.is_highlands() {
                if let Some(strip) = world.fbm_terrain().and_then(|t| t.dirt_runway())
                    .filter(|r| r.contains_column(x, z))
                {
                    let top = i128::from(strip.top_cells());
                    edges.extend([top - 4, top - 1]);
                } else {
                    crate::highlands::extend_edges(world.seed(), x, z, &mut edges);
                }
            }
            if let Some(r) = world.fbm_terrain().and_then(|t| t.gallery(x,z)) {
                edges.extend([i128::from(r.start), i128::from(r.end)]);
            }
            if let Some((rock, _)) = column.natural_span.get_or_init(|| world.natural_span(x, z)) {
                edges.extend([i128::from(rock.start), i128::from(rock.end)]);
            }
            for r in edits {
                edges.extend([i128::from(r.bottom), i128::from(r.top) + 1]);
            }
            // These bounded demo volumes can have arbitrary material changes
            // inside the fixture. Sample each native layer there only.
            if let Some(base) = world
                .topology_base
                .filter(|_| world.volume_owned(Cell { x, y: 0, z }))
            {
                edges.extend(i128::from(base) - 65..=i128::from(base) + 21);
            } else if world.terrain.is_none()
                && (((-72..=-24).contains(&x) && (-192..256).contains(&z))
                    || ((32..112).contains(&x) && (-32..-16).contains(&z)))
            {
                edges.extend(0..=73);
            }
            for rock in world.rock_formations() {
                let (lo, hi) = rock.bounds();
                if (lo.x..hi.x).contains(&x) && (lo.z..hi.z).contains(&z) {
                    edges.extend(i128::from(lo.y)..=i128::from(hi.y));
                }
            }
            edges.sort_unstable();
            edges.dedup();
            let mut i = 0;
            for pair in edges.windows(2) {
                let bottom = pair[0] as i64;
                let top = (pair[1] - 1) as i64;
                while i < edits.len() && edits[i].top < bottom {
                    i += 1;
                }
                let material = edits.get(i).filter(|r| r.bottom <= bottom)
                    .map_or_else(|| column.material_without_fluid(bottom), |r| r.material);
                if material.is_blocking() {
                    extend(bottom, top);
                }
            }
            self.allocated_spans += spans.capacity();
            (spans, ground)
        }).0.as_slice()
    }

    /// A column only depends on its own edits. Index tiles list all edited
    /// heights, so a write at any height invalidates the tile as well.
    fn invalidate_columns(&mut self, broken: &[Cell]) {
        debug_assert!(self.supported.is_empty() && self.released.is_empty());
        self.unloaded.clear();
        for c in broken {
            self.columns.remove(&(c.x, c.z));
            self.edit_tiles
                .remove(&(c.x.div_euclid(16), c.z.div_euclid(16)));
            if let Some(&(i, _)) = self.path.first.get(&(c.x, c.z)) {
                self.path.intact = self.path.intact.min(i);
            }
        }
    }

    /// Terrain components can bear on rooted native wood/stone. Keep source
    /// owners independent: bearing transfers downward, while face bonds within
    /// each owner carry load in every direction. A circular support chain
    /// cannot anchor itself because only a deep terrain span ends this search.
    fn grounded_through_modules(
        &mut self,
        world: &World,
        seed: &HashSet<Span>,
        excluded: &impl Fn(crate::tree_felling::Key, Cell) -> bool,
    ) -> bool {
        if !world.vegetation_enabled() && world.highlands_flora.is_none() {
            return false;
        }
        let mut modules = HashMap::new();
        let mut seen = seed.clone();
        let mut todo: VecDeque<_> = seed.iter().copied().collect();
        while let Some(span) = todo.pop_front() {
            if !seed.contains(&span) {
                for (x, z) in sides(span.x, span.z) {
                    for next in overlapping(self.column(world, x, z), span.bottom, span.top) {
                        if next.rooted(world) {
                            return true;
                        }
                        if seen.insert(next) {
                            todo.push_back(next);
                        }
                    }
                }
            }
            let Some(y) = span.bottom.checked_sub(1) else { continue };
            let below = Cell {
                x: span.x,
                y,
                z: span.z,
            };
            if world.visit_module_footings(below, &mut modules, excluded, |p| {
                let found = self
                    .column(world, p.x, p.z)
                    .iter()
                    .copied()
                    .find(|s| s.bottom <= p.y && p.y <= s.top);
                if let Some(next) = found {
                    if next.rooted(world) || self.supported.contains(&next) {
                        return true;
                    }
                    if seen.insert(next) {
                        todo.push_back(next);
                    }
                }
                false
            }) {
                return true;
            }
        }
        false
    }

    fn terrain_flood(
        &mut self,
        world: &World,
        seed: Span,
        seen: &mut HashSet<Span>,
        frontier: &mut VecDeque<(Span, usize)>,
    ) -> bool {
        seen.clear();
        frontier.clear();
        seen.insert(seed);
        frontier.push_back((seed, usize::MAX));
        let mut trace = self.trace_path;
        let mut head = 0;
        while let Some(&(span, _)) = frontier.get(head) {
            #[cfg(test)]
            { self.flood_visits += 1; }
            if span.rooted(world) || self.supported.contains(&span) || self.path.contains(span) {
                return true;
            }
            let mut root = None;
            for (x, z) in sides(span.x, span.z) {
                for next in overlapping(self.column(world, x, z), span.bottom, span.top) {
                    if next.rooted(world) {
                        root = Some(next);
                        break;
                    }
                    if seen.insert(next) {
                        frontier.push_back((next, head));
                    }
                }
                if root.is_some() {
                    break;
                }
            }
            if let Some(root) = root {
                if trace {
                    self.path.keep(root, frontier, head);
                }
                return true;
            }
            if trace && frontier.len() <= 8192 {
                head += 1;
            } else {
                // Very large floods only need the active perimeter.
                if trace {
                    frontier.drain(..head);
                    trace = false;
                    head = 0;
                }
                frontier.pop_front();
            }
        }
        false
    }

    pub(crate) fn grounded_at(
        &mut self,
        world: &World,
        p: Cell,
        excluded: &impl Fn(crate::tree_felling::Key, Cell) -> bool,
    ) -> bool {
        let Some(seed) = self
            .column(world, p.x, p.z)
            .iter()
            .copied()
            .find(|s| s.bottom <= p.y && p.y <= s.top)
        else {
            return false;
        };
        if seed.rooted(world) || self.supported.contains(&seed) {
            return true;
        }
        if self.released.contains(&seed) {
            return false;
        }
        let mut seen = HashSet::new();
        let grounded = self.terrain_flood(world, seed, &mut seen, &mut VecDeque::new())
            || self.grounded_through_modules(world, &seen, excluded);
        if grounded {
            self.supported.extend(seen);
        } else {
            self.released.extend(seen);
        }
        grounded
    }

    fn components(
        &mut self,
        world: &World,
        changed: &mut [Cell],
        soft_seeds: &mut HashSet<Cell>,
    ) -> Vec<Vec<Span>> {
        #[cfg(test)]
        { self.flood_visits = 0; }
        self.prepare_tiles(world, changed);
        // A consecutive range has two end faces and four walls. Intersect
        // each just once, even if a large placement touched the same spans
        // thousands of times. Gaps between changed cells remain gaps.
        changed.sort_unstable_by_key(|p| (p.x, p.z, p.y));
        let mut seeds = Vec::new();
        let cavities = &world.edits.cavities;
        let mut has_soft = None;
        for column in changed.chunk_by(|a, b| (a.x, a.z) == (b.x, b.z)) {
            let Cell { x, z, .. } = column[0];
            let mut seed = |spans: &[Span], bottom, top| {
                seeds.extend(overlapping(spans, bottom, top).filter(|s| !s.rooted(world)));
            };
            for run in column.chunk_by(|a, b| b.y <= a.y.saturating_add(1)) {
                let low = run[0].y;
                let high = run.last().unwrap().y;
                seed(self.column(world, x, z), low.saturating_sub(1), high.saturating_add(1));
                for (a, b) in sides(x, z) {
                    seed(self.column(world, a, b), low, high);
                }
            }
            // cut_stone_columns reports only two endpoints. A beam (or an
            // edited leaf) can have lost its last bond halfway up the wall.
            // Require both ends so an isolated refill stays local. A refill
            // queued with the original cut changes the endpoint material,
            // but the interior wall still needs a support search on retry.
            if cavities.is_empty() || column.len() < 2 {
                continue;
            }
            let first = cavities.partition_point(|r| (r.x, r.z, r.low) < (x, z, column[0].y));
            let last = column.last().unwrap().y;
            for r in cavities[first..].iter().take_while(|r| (r.x, r.z) == (x, z) && r.high <= last) {
                if r.high - r.low < 2 || !r.endpoints().iter().all(|p| {
                    column.binary_search_by_key(&p.y, |c| c.y).is_ok()
                }) {
                    continue;
                }
                let (low, high) = (r.low + 1, r.high - 1);
                for (a, b) in sides(x, z) {
                    seed(self.column(world, a, b), low, high);
                    if *has_soft.get_or_insert_with(|| world.edits.iter().any(|(_, m)| {
                        matches!(m, Material::Leaf | Material::Flower)
                    })) {
                        let start = Cell { x: a, y: low, z: b };
                        let end = Cell { y: high, ..start };
                        soft_seeds.extend(world.edits.keys_between(start, end).copied().filter(|p| {
                            p.z == b && matches!(world.edits.point(p), Some(Material::Leaf | Material::Flower))
                        }));
                    }
                }
            }
        }
        seeds.sort_unstable();
        seeds.dedup();
        let mut pieces = Vec::new();
        let mut seen = HashSet::new();
        let mut frontier = VecDeque::new();
        for seed in seeds {
            if self.supported.contains(&seed) || self.released.contains(&seed) || self.path.contains(seed) {
                continue;
            }
            let anchored = if let Some(group) = self.unloaded.remove(&seed) {
                seen = group;
                false
            } else {
                self.terrain_flood(world, seed, &mut seen, &mut frontier)
            };
            let anchored = anchored
                || self.grounded_through_modules(world, &seen, &|_, _| false);
            if anchored {
                self.supported.extend(seen.iter().copied());
            } else {
                let mut group: Vec<_> = seen.iter().copied().collect();
                group.sort_unstable();
                self.released.extend(group.iter().copied());
                pieces.push(group);
            }
        }
        pieces
    }
}

impl World {
    /// Commit a worker's structural changes while preserving live fluid history,
    /// including hidden dry/wet tombstones which need no visible revision.
    /// For a fracture under load the caller must first verify unchanged
    /// terrain edits. Only connectivity releases tolerate disjoint cuts.
    pub fn publish_support_result(&mut self, source: &World, mut next: World) -> bool {
        if !self.shares_source_lineage(source)
            || !source.shares_terrain_source_lineage(&next)
            || !std::sync::Arc::ptr_eq(&self.tree_masks, &source.tree_masks)
            // The journal lists only cavity endpoints. Rebasing a live
            // quarry cut as point edits would fill its interior back in.
            || !std::sync::Arc::ptr_eq(&self.edits.cavities, &source.edits.cavities)
            || !std::sync::Arc::ptr_eq(&source.fluid, &next.fluid)
        {
            return false;
        }
        if !self.shares_terrain_edits(source) {
            // A second removal cannot reconnect a detached component. Only
            // rebase disjoint solid cuts. Reject edits to the new bodies
            // while allowing the player to keep cutting other trunks.
            let trees = !std::sync::Arc::ptr_eq(&source.tree_masks, &next.tree_masks);
            let Some(recent) = self
                .changes
                .lock()
                .unwrap()
                .candidates(self.change_token, source.change_token)
            else {
                return false;
            };
            if recent.len() > crate::CHANGE_JOURNAL_CELLS {
                return false;
            }
            let mut cuts = Vec::new();
            for c in recent {
                if self.edits.get(&c) == source.edits.get(&c) {
                    continue;
                }
                if self.edits.get(&c) != Some(&Material::Air)
                    || next.edits.get(&c) != source.edits.get(&c)
                    || (trees && next.newly_detached_at(source, c))
                    || !source
                        .column(c.x, c.z)
                        .canonical_material_without_fluid(c.y)
                        .is_blocking()
                {
                    return false;
                }
                cuts.push((c, Material::Air));
            }
            next.apply_terrain_overrides(cuts);
        }
        if std::sync::Arc::ptr_eq(&next.edits, &source.edits)
            && std::sync::Arc::ptr_eq(&next.tree_masks, &source.tree_masks)
        {
            return true;
        }
        // The worker already recorded all structural changes in the shared
        // lineage journal and spatial index. Adopt that branch directly. When
        // water ran ahead, rebase only the intervening fluid changes, which
        // keeps a large structure transfer off the frame thread.
        let live_fluid_changed = !std::sync::Arc::ptr_eq(&self.fluid, &source.fluid);
        let fluid_cells = if live_fluid_changed {
            self.changed_override_cells(source)
        } else {
            Vec::new()
        };
        self.edits = next.edits;
        self.tree_masks = next.tree_masks;
        self.change_token = next.change_token;
        if live_fluid_changed {
            self.record_changes(fluid_cells);
            self.bump_revision();
        } else {
            self.revision = next.revision;
        }
        true
    }

    /// Resolve an actual batch of removed or placed solids against the current
    /// world. Ground reaches the continuous deep substrate. A span crossing a
    /// search tile or render window continues at its exact neighboring column.
    pub fn detach_unsupported_voxels(&mut self, changed: &[Cell]) -> Vec<DetachedVoxelBody> {
        self.resolve_support(changed, true, None, SupportSearch::default(), None)
    }

    /// An old checkpoint may already contain several layers of a severed stem.
    /// A local path between today's neighboring cells cannot certify yesterday's
    /// support. Walk each adjacent component to an actual footing.
    pub fn recheck_unsupported_voxels(&mut self, changed: &[Cell]) -> Vec<DetachedVoxelBody> {
        self.resolve_support(changed, false, None, SupportSearch::default(), None)
    }

    pub fn detach_packed(
        &mut self,
        changed: &[Cell],
    ) -> (Vec<TerrainPiece>, Vec<DetachedVoxelBody>) {
        self.detach_scanned(changed, SupportSearch::default(), None)
    }

    pub fn detach_packed_cached(
        &mut self,
        changed: &[Cell],
        cache: &mut SupportCache,
    ) -> (Vec<TerrainPiece>, Vec<DetachedVoxelBody>) {
        let search = cache.checkout(self);
        self.detach_scanned(changed, search, Some(cache))
    }

    fn detach_scanned(
        &mut self,
        changed: &[Cell],
        search: SupportSearch,
        cache: Option<&mut SupportCache>,
    ) -> (Vec<TerrainPiece>, Vec<DetachedVoxelBody>) {
        let mut pieces = Vec::new();
        let plants = self.resolve_support(changed, true, Some(&mut pieces), search, cache);
        (pieces, plants)
    }

    fn clear_released_cells(&mut self, removed: &mut [Cell], placed: bool, order_plant_cuts: bool) {
        if !placed {
            self.edit_index.lock().unwrap().record(removed);
        }
        self.record_indexed_terrain_writes((&*removed).into());
        let edits = std::sync::Arc::make_mut(&mut self.edits);
        if placed {
            edits.clear_placed_solids(removed, order_plant_cuts);
        } else {
            edits.clear_disjoint(removed);
        }
    }

    fn resolve_support(
        &mut self,
        changed: &[Cell],
        known_previous_support: bool,
        mut packed: Option<&mut Vec<TerrainPiece>>,
        mut initial: SupportSearch,
        mut cache: Option<&mut SupportCache>,
    ) -> Vec<DetachedVoxelBody> {
        if changed.is_empty() {
            return Vec::new();
        }
        let mut dirty = changed.to_vec();
        let mut detached = Vec::new();
        let mut soft_seeds = HashSet::new();
        let plants_present = self.vegetation_enabled() || self.highlands_flora.is_some();
        while !dirty.is_empty() {
            // A subsequent cascade sees different terrain and must rescan.
            let mut search = std::mem::take(&mut initial);
            search.trace_path = cache.is_some();
            let groups = if plants_present {
                // The order of plant cuts determines each detached pivot.
                search.components(self, &mut dirty.clone(), &mut soft_seeds)
            } else {
                search.components(self, &mut dirty, &mut soft_seeds)
            };
            // Keep only bounded profiles from the initial pass. Stamp the
            // cache before any release or cascade mutates terrain, so even
            // rejected worker results are safe to reuse on sibling branches.
            let retain = cache.take().filter(|_| search.within_budget());
            let profiles = (search.columns.len() <= 65_536).then_some(search.columns);
            drop(search.supported);
            drop(search.released);
            drop(search.unloaded);
            let total: usize = groups.iter().flatten().map(|s| (s.top - s.bottom + 1) as usize).sum();
            // Deep, homogeneous generated rock can be cleared by its two
            // column boundaries. Existing point overrides, fixtures, surface
            // strata and short runs keep the ordinary exact material path.
            let compact = total >= 1_000_000 && packed.is_some()
                && self.fbm_terrain().is_some() && self.topology_base.is_none()
                && self.rock_formations().is_empty()
                && (!self.vegetation_enabled() || self.module_flora_enabled())
                && !self.edits.iter().any(|(_,m)| matches!(m, Material::Leaf | Material::Flower));
            let mut exceptions: HashMap<Column, Vec<i64>> = HashMap::new();
            if compact {
                for (&c, &m) in self.edits.iter() {
                    if m != Material::Air {
                        exceptions.entry((c.x,c.z)).or_default().push(c.y);
                    }
                }
            }
            let mut cavities = Vec::new();
            let mut removed = Vec::with_capacity(total.min(1_000_000));
            let mut placed = true;
            // nearby_plants depends only on the horizontal column. Prove a
            // whole span cannot touch a template before visiting individual
            // plant cells. Grass can start one cell above a removed support.
            let restrict_plants = total > 1024 && self.module_flora_enabled() && self.fbm_terrain().is_some();
            let mut plant_cuts = if restrict_plants { dirty.clone() } else { Vec::new() };
            for group in groups {
                let mut piece = TerrainPiece {
                    runs: Vec::with_capacity(group.len()),
                    count: 0,
                };
                for span in group {
                    let ground = || profiles.as_ref()
                        .and_then(|columns| columns.get(&(span.x, span.z)))
                        .map_or_else(|| self.column(span.x, span.z).ground_height_cells(), |p| p.1);
                    if compact && span.top.abs_diff(span.bottom) >= 63
                        && span.top.abs_diff(span.bottom) <= 65536
                        && [span.x, span.z, span.bottom, span.top].iter().all(|v| v.unsigned_abs() < 1 << 48)
                        && span.top < ground() - 160
                        && self.column(span.x, span.z).terrain_column().is_none_or(|c|
                            span.top < c.ground_top - i64::from(c.cover_depth) - 12)
                        && !exceptions.get(&(span.x, span.z)).is_some_and(|ys|
                            ys.iter().any(|&y| (span.bottom..=span.top).contains(&y)))
                        && !self.edits.overlaps_void(span.x, span.z, span.bottom, span.top)
                    {
                        let run = crate::terrain_edits::Cavity {
                            x:span.x, z:span.z, low:span.bottom, high:span.top
                        };
                        let endpoints = run.endpoints();
                        piece.runs.push((endpoints[0], span.top, Material::Stone));
                        piece.count += (span.top - span.bottom + 1) as usize;
                        removed.extend(endpoints);
                        cavities.push(run);
                        placed = false;
                        continue;
                    }
                    if restrict_plants {
                        let base = Cell{x: span.x, y: span.bottom, z: span.z};
                        // Only cuts through a template or immediately below
                        // one can affect its support. A nearby plant's broad
                        // site radius alone does not prove such a contact.
                        let all =
                            crate::module_flora::nearby_plants(self.fbm_terrain().unwrap(), base)
                                .any(|(kind, record)| {
                                    let local = record.local_cell(base);
                                    let model = &crate::module_flora::templates()[kind];
                                    if !(model.min.x..model.max.x).contains(&local.x)
                                        || !(model.min.z..model.max.z).contains(&local.z)
                                    {
                                        return false;
                                    }
                                    let end =
                                        span.top.saturating_sub(record.root.y).saturating_add(1);
                                    (local.y.max(model.min.y)..=end.min(model.max.y - 1)).any(|y| {
                                        crate::module_flora::template_voxel(
                                            kind,
                                            Cell { y, ..local },
                                        )
                                        .is_some()
                                    })
                                });
                        let range = if all {
                            span.bottom..=span.top
                        } else {
                            let ground = ground();
                            span.bottom.max(ground-1)..=span.top.min(ground+crate::module_flora::GRASS_HEIGHT-1)
                        };
                        plant_cuts.extend(range.map(|y| Cell{y,..base}));
                    }
                    let mut last = None;
                    placed &= span.materials(self, &search.edit_tiles, |bottom, top, material| {
                        let cell = Cell {
                            x: span.x,
                            y: bottom,
                            z: span.z,
                        };
                        if last == Some(material) {
                            piece.runs.last_mut().unwrap().1 = top;
                        } else {
                            piece.runs.push((cell, top, material));
                            last = Some(material);
                        }
                        piece.count += (top - bottom + 1) as usize;
                        removed.extend((bottom..=top).map(|y| Cell { y, ..cell }));
                    });
                }
                if let Some(out) = packed.as_deref_mut() {
                    out.push(piece);
                } else {
                    detached.push(DetachedVoxelBody {
                        pivot: piece.pivot(),
                        voxels: piece.cells().collect(),
                        module: None,
                    });
                }
            }
            if let (Some(cache), Some(columns)) = (retain, profiles) {
                cache.source = Some(self.edit_cursor());
                cache.search = SupportSearch {
                    columns,
                    edit_tiles: std::mem::take(&mut search.edit_tiles),
                    allocated_runs: search.allocated_runs,
                    allocated_spans: search.allocated_spans,
                    path: search.path,
                    #[cfg(test)]
                    flood_visits: search.flood_visits,
                    ..SupportSearch::default()
                };
            }
            drop(search.edit_tiles);
            if !removed.is_empty() {
                // These source cells have just been verified solid and each
                // finite component is disjoint. Avoid a second material query.
                self.clear_released_cells(&mut removed, placed, plants_present && !restrict_plants);
                if !cavities.is_empty() {
                    let edits = std::sync::Arc::make_mut(&mut self.edits);
                    let stored = std::sync::Arc::make_mut(&mut edits.cavities);
                    stored.extend(cavities);
                    stored.sort_unstable();
                }
                self.bump_revision();
                removed.append(&mut dirty);
                dirty = removed;
            }
            let plants = self.detach_affected_plants(
                if restrict_plants { &plant_cuts } else { &dirty },
                known_previous_support,
            );
            let touching_soft = |p| {
                self.edits
                    .get(&p)
                    .is_some_and(|m| matches!(m, Material::Leaf | Material::Flower))
            };
            // Bulk rock removal can otherwise issue millions of negative
            // lookups. A linear absence proof is cheap when edits are mostly
            // this very cut. A small change still uses just its neighborhood.
            if self.edits.iter().len() > dirty.len().saturating_mul(64)
                || self
                    .edits
                    .iter()
                    .any(|(_, m)| matches!(m, Material::Leaf | Material::Flower))
            {
                for &c in &dirty {
                    if touching_soft(c) {
                        soft_seeds.insert(c);
                    }
                    soft_seeds.extend(neighbors(c).filter(|&p| touching_soft(p)));
                }
            }
            dirty.clear();
            // Only player/terrain solids directly above a vacated plant cell
            // could lose a bearing. Canopy leaves carry no structural load.
            let mut columns = HashMap::new();
            for v in plants
                .iter()
                .flat_map(|body| &body.voxels)
                .filter(|v| v.material.is_blocking())
            {
                let c = v.cell;
                soft_seeds.extend(neighbors(c).filter(|&p| touching_soft(p)));
                if let Some(y) = c.y.checked_add(1) {
                    let col = columns
                        .entry((c.x, c.z))
                        .or_insert_with(|| self.column(c.x, c.z));
                    if col.material_without_fluid(y).is_blocking() {
                        dirty.push(Cell { y, ..c });
                    }
                }
            }
            detached.extend(plants);
        }
        self.detach_soft_overrides(soft_seeds, &mut detached);
        detached
    }

    // Placed foliage can cling to solid faces and to nearby foliage, but may
    // never serve as a bridge between load-bearing components.
    fn detach_soft_overrides(&mut self, seeds: HashSet<Cell>, out: &mut Vec<DetachedVoxelBody>) {
        let mut seen = HashSet::new();
        let mut air = Vec::new();
        let mut seeds: Vec<_> = seeds.into_iter().collect();
        seeds.sort_unstable();
        for seed in seeds {
            if !seen.insert(seed) {
                continue;
            }
            let mut cells = vec![seed];
            let mut grounded = false;
            let mut head = 0;
            while head < cells.len() {
                for next in neighbors(cells[head]) {
                    if self
                        .edits
                        .get(&next)
                        .is_some_and(|m| matches!(m, Material::Leaf | Material::Flower))
                    {
                        if seen.insert(next) {
                            cells.push(next);
                        }
                    } else if !grounded && self.blocking_material(next).is_blocking() {
                        grounded = true;
                    }
                }
                head += 1;
            }
            if !grounded {
                let voxels = cells
                    .iter()
                    .map(|&cell| {
                        let material = self.edits[&cell];
                        PlantVoxel {
                            cell,
                            material,
                            color: material.color(),
                        }
                    })
                    .collect();
                out.push(DetachedVoxelBody {
                    pivot: seed,
                    voxels,
                    module: None,
                });
                air.extend(cells.into_iter().map(|c| (c, Material::Air)));
            }
        }
        self.set_batch(air);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{FbmParams, FbmRecipe};

    fn c(x: i64, y: i64, z: i64) -> Cell {
        Cell { x, y, z }
    }
    fn ground() -> (World, i64) {
        let world = World::fbm(
            41,
            FbmParams {
                recipe: FbmRecipe::Legacy,
                ..Default::default()
            },
        )
        .unwrap();
        let floor = (-8..=270)
            .flat_map(|x| (-3..4).map(move |z| (x, z)))
            .map(|(x, z)| world.column(x, z).ground_height_cells())
            .max()
            .unwrap();
        (world, floor + 8)
    }

    #[test]
    fn dense_column_prefill_matches_the_point_index_across_negative_tiles_and_siblings() {
        let mut world = World::empty(44);
        let mut changed = Vec::new();
        let mut writes = Vec::new();
        for x in -17..=17 {
            for z in -18..=18 {
                changed.push(c(x, 0, z));
                for y in -6..=9 {
                    if (x + 3 * z + y) % 5 == 1 {
                        continue;
                    }
                    let material = match y {
                        -6..=-3 => Material::Wood,
                        -2..=3 => Material::Air,
                        4 => Material::Leaf,
                        _ => Material::Stone,
                    };
                    writes.push((c(x, y, z), material));
                }
            }
        }
        world.replay_terrain_edits(writes);
        let mut sibling = world.clone();
        sibling.set(c(0, 105, -1), Material::Stone);
        let mut search = SupportSearch::default();
        search.prepare_tiles(&world, &changed);
        assert_eq!(search.edit_tiles.len(), 16);
        for (&tile, actual) in &search.edit_tiles {
            assert_eq!(*actual, edit_tile(&world, tile));
        }
        let mut far = SupportSearch::default();
        changed.push(c(i64::MAX, 123, i64::MIN));
        far.prepare_tiles(&world, &changed);
        assert!(far.edit_tiles.is_empty());
    }

    #[test]
    fn highlands_support_matches_the_source_at_every_profile_and_edit_transition() {
        let mut world = World::highlands(554);
        let mut search = SupportSearch::default();
        let mut writes = Vec::new();
        let mut columns = Vec::new();
        for i in -3..=3 {
            let (x, z) = (1600 * 16 + i, 2048 * 16 - i);
            let mut edges = Vec::new();
            crate::highlands::extend_edges(world.seed(), x, z, &mut edges);
            let top = *edges.last().unwrap() as i64;
            let mut samples = vec![i64::MIN, i64::MAX];
            for edge in edges {
                let y = edge as i64;
                samples.extend([y - 1, y]);
            }
            for y in top - 9..=top + 11 {
                let m = match y - top {
                    -9..=-6 => Material::Air,
                    -4..=1 => Material::Wood,
                    3..=5 => Material::Water,
                    8..=11 => Material::Ice,
                    _ => continue,
                };
                writes.push((c(x, y, z), m));
                samples.extend([y - 1, y, y + 1]);
            }
            columns.push((x, z, samples));
        }
        world.replay_terrain_edits(writes);
        for (x, z, samples) in columns {
            let spans = search.column(&world, x, z);
            let column = world.column(x, z);
            for y in samples {
                assert_eq!(
                    spans.iter().any(|s| s.bottom <= y && y <= s.top),
                    column.material_without_fluid(y).is_blocking(),
                    "{x} {y} {z}",
                );
            }
        }
    }

    #[test]
    fn a_concurrent_compact_cut_cannot_rebase_as_two_point_edits() {
        let (mut live, surface) = ground();
        let chip = c(2, surface + 24, 0);
        live.set(chip, Material::Wood);
        let source = live.clone();
        let mut worker = source.clone();
        assert_eq!(worker.detach_packed(&[chip]).0.len(), 1);
        let y = surface - 400;
        live.cut_stone_columns(&[(c(0, y - 12, 0), y + 12)]).unwrap();
        assert!(!live.publish_support_result(&source, worker));
        assert_eq!(live.material(c(0, y, 0)), Material::Air);
        assert_eq!(live.material(chip), Material::Wood);
    }

    #[test]
    fn a_compact_quarry_wall_releases_a_mixed_beam_and_leaf_between_its_endpoints() {
        let (mut world, surface) = ground();
        let y = surface - 400;
        let beam = [
            (c(1, y, 0), Material::Wood),
            (c(2, y, 0), Material::Ice),
            (c(2, y + 1, 0), Material::Stone),
        ];
        let leaf = c(-1, y, 0);
        let model = beam.into_iter().chain([(leaf, Material::Leaf)]);
        let edge = model.clone().flat_map(|(p, _)| neighbors(p))
            .filter(|p| (p.x, p.z) != (0, 0) && !model.clone().any(|(q, _)| p == &q));
        world.set_batch(edge.map(|p| (p, Material::Air)).chain(model.clone()));
        let mut cache = SupportCache::default();
        let check = model.map(|(p, _)| p).collect::<Vec<_>>();
        let (blocks, soft) = world.detach_packed_cached(&check, &mut cache);
        assert!(blocks.is_empty() && soft.is_empty());

        let mut explicit = world.clone();
        let all = explicit.excavate_batch((y - 12..=y + 12).map(|h| c(0, h, 0)));
        let ends = world.cut_stone_columns(&[(c(0, y - 12, 0), y + 12)]).unwrap();
        let (expected, foliage) = explicit.detach_packed(&all);

        // If another writer refills a cut endpoint while the first solve
        // is running, the rejected worker retries with both edits together.
        for &end in &ends {
            let mut live = world.clone();
            let mut worker = world.clone();
            let _ = worker.detach_packed(&ends);
            live.set(end, Material::Stone);
            assert!(!live.publish_support_result(&world, worker));
            let (retry, leaves) = live.detach_packed(&ends);
            assert_eq!(retry.len(), 1);
            assert_eq!(retry[0].runs(), expected[0].runs());
            assert_eq!(leaves.len(), 1);
            assert_eq!(leaves[0].voxels, foliage[0].voxels);
            assert_eq!(live.material(end), Material::Stone);
            let (more, soft) = live.detach_packed(&ends);
            assert!(more.is_empty() && soft.is_empty());
        }
        let (blocks, soft) = world.detach_packed_cached(&ends, &mut cache);
        assert_eq!(blocks.len(), 1);
        assert_eq!(blocks[0].runs(), expected[0].runs());
        assert_eq!(blocks[0].cells().map(|v| (v.cell, v.material)).collect::<Vec<_>>(), beam);
        assert_eq!(soft.len(), 1);
        assert_eq!(soft[0].voxels, foliage[0].voxels);
        assert_eq!(soft[0].pivot, leaf);
        let (again, soft) = world.detach_packed_cached(&ends, &mut cache);
        assert!(again.is_empty() && soft.is_empty());

        // The cavity's point exception can bear on the remaining side rock.
        let refill = c(0, y, 0);
        world.set_batch(beam.into_iter().chain([(refill, Material::Stone)]));
        assert!(world.detach_packed_cached(&[refill], &mut cache).0.is_empty());
        world.set(refill, Material::Air);
        let (rebuilt, _) = world.detach_packed_cached(&[refill], &mut cache);
        assert_eq!(rebuilt[0].runs(), blocks[0].runs());
    }

    #[test]
    fn empty_world_has_no_implicit_floor_even_at_the_lattice_limit() {
        for indexed in [true, false] {
            let mut world = World::empty(3);
            if !indexed {
                world.edit_index = std::sync::Arc::new(std::sync::Mutex::new(
                    crate::edit_index::EditIndex::with_budget(0),
                ));
            }
            let bottom = c(i64::MIN, i64::MIN, i64::MAX);
            let next = Cell { y: bottom.y + 1, ..bottom };
            let top = Cell { y: i64::MAX, ..bottom };
            world.set_batch([(bottom, Material::Wood), (top, Material::Ice), (next, Material::Stone)]);
            let (parts, _) = world.detach_packed(&[bottom, top]);
            assert_eq!(parts.len(), 2);
            assert_eq!(parts[0].runs(), &[
                (bottom, bottom.y, Material::Wood), (next, next.y, Material::Stone),
            ]);
            assert_eq!(parts[1].runs(), &[(top, top.y, Material::Ice)]);
        }
    }

    #[test]
    fn long_mixed_bridge_reuses_only_the_intact_path_to_its_distant_anchor() {
        let p = |x| c(x, 2000, -1);
        let root = c(-512, -128, -1);
        let mut world = World::empty(8).with_anchors([root]).unwrap();
        world.set_batch((-128..2000).map(|y| (Cell { y, ..root }, Material::Stone))
            .chain((-512..=512).map(|x| {
                (p(x), if x % 3 == 0 { Material::Wood } else { Material::Ice })
            })));
        let mut cache = SupportCache::default();
        let tip = p(512);
        world.set(p(513), Material::Stone);
        world.set(p(513), Material::Air);
        assert!(world.detach_packed_cached(&[p(513)], &mut cache).0.is_empty());
        assert!(cache.search.flood_visits >= 1024);
        assert_eq!(cache.search.path.intact, 1025);
        let intact = world.clone();

        // A one-cell edit near the tip cannot require another walk to the
        // post. Only the unchanged prefix of the path may shortcut the flood.
        let rail = Cell { y: tip.y + 1, ..tip };
        world.set(rail, Material::Wood);
        assert!(world.detach_packed_cached(&[rail], &mut cache).0.is_empty());
        assert!(cache.search.flood_visits <= 3);

        // A cut through the far post invalidates the entire path, including
        // the part near the tip whose vertical profiles did not change.
        let notch = Cell { y: 1000, ..root };
        world.set(notch, Material::Air);
        let (parts, _) = world.detach_packed_cached(&[notch], &mut cache);
        assert_eq!(parts.len(), 1);
        assert_eq!(parts[0].len(), 999 + 1025 + 1);
        assert_eq!(world.material(root), Material::Stone);
        assert_eq!(world.material(rail), Material::Air);
        let mut branch = intact;
        assert!(branch.detach_packed_cached(&[tip], &mut cache).0.is_empty());
        branch.set(p(0), Material::Air);
        let (half, _) = branch.detach_packed_cached(&[p(0)], &mut cache);
        assert_eq!(half.len(), 1);
        assert_eq!(half[0].len(), 512);
        assert_eq!(branch.material(p(-1)), Material::Ice);
    }

    #[test]
    fn cached_mixed_material_cuts_match_a_native_face_flood_after_every_edit() {
        use std::collections::BTreeMap;
        // This oracle uses individual occupied cells and six explicit steps.
        // Compare the component partition as well as the surviving materials.
        for seed in 0..8 {
            let anchors = [c(-18, -4, 13), c(-11, -4, 19)];
            let fresh = || World::empty(seed).with_anchors(anchors).unwrap();
            let mut world = fresh();
            let mut cache = SupportCache::default();
            let mut cells = BTreeMap::new();
            for x in -18..=-11 {
                for y in -4..=2 {
                    for z in 13..=19 {
                        let m = [Material::Stone, Material::Wood, Material::Ice][
                            (x + y + z + 32) as usize % 3
                        ];
                        cells.insert(c(x, y, z), m);
                    }
                }
            }
            world.set_batch(cells.iter().map(|(&p, &m)| (p, m)));
            let mut state = seed + 1;
            for step in 0..8 {
                let mut edits = Vec::new();
                cells.retain(|&p, _| {
                    state = state.wrapping_mul(6364136223846793005).wrapping_add(1);
                    let remove = state >> 60 == 0 || match step {
                        1 => p.x == -15,
                        2 => p.y == 0 && p.x < -15,
                        3 => p == anchors[0],
                        6 => p.y == -3,
                        7 => anchors.contains(&p),
                        _ => false,
                    };
                    if remove {
                        edits.push((p, Material::Air));
                    }
                    !remove
                });
                if step == 4 {
                    // Restore on a different lineage, refill the old anchor,
                    // and place an unsupported island in the same column.
                    let mut restored = fresh();
                    restored.replay_terrain_edits(world.terrain_edits());
                    world = restored;
                    for y in [-4, -3, -2, 4, 5] {
                        let p = Cell { y, ..anchors[0] };
                        cells.insert(p, Material::Wood);
                        edits.push((p, Material::Wood));
                    }
                }
                world.set_batch(edits.iter().copied());
                let mut changed: Vec<_> = edits.iter().rev().map(|&(p, _)| p).collect();
                changed.extend_from_within(..changed.len().min(8));

                let mut pending = cells.clone();
                let mut expected = Vec::new();
                while let Some((p, m)) = pending.pop_first() {
                    let mut group = vec![(p, m)];
                    let mut head = 0;
                    while head < group.len() {
                        let Cell { x, y, z } = group[head].0;
                        head += 1;
                        for q in [
                            c(x - 1, y, z), c(x + 1, y, z), c(x, y - 1, z),
                            c(x, y + 1, z), c(x, y, z - 1), c(x, y, z + 1),
                        ] {
                            if let Some(m) = pending.remove(&q) {
                                group.push((q, m));
                            }
                        }
                    }
                    if !group.iter().any(|(p, _)| anchors.contains(p)) {
                        group.sort_unstable_by_key(|e| e.0);
                        for (p, _) in &group {
                            cells.remove(p);
                        }
                        expected.push(group);
                    }
                }
                let (parts, plants) = world.detach_packed_cached(&changed, &mut cache);
                assert!(plants.is_empty());
                let mut actual = parts.iter().map(|part| {
                    let mut group: Vec<_> = part.cells().map(|v| (v.cell, v.material)).collect();
                    assert_eq!(group.len(), part.len());
                    group.sort_unstable_by_key(|e| e.0);
                    group
                }).collect::<Vec<_>>();
                actual.sort_unstable_by_key(|group| group[0].0);
                assert_eq!(actual, expected, "seed {seed} step {step}");
                assert!(world.terrain_edits().filter(|(_, m)| m.is_blocking())
                    .eq(cells.iter().map(|(&p, &m)| (p, m))));
                assert!(world.detach_packed_cached(&changed, &mut cache).0.is_empty());
            }
        }
    }

    #[test]
    #[ignore = "paired release-mode support timings on 64 mixed-material towers"]
    fn mixed_material_collapse_pressure() {
        use std::time::Instant;
        let mut stems = Vec::new();
        let mut towers = Vec::new();
        for i in 0..64 {
            let (x0, z0) = (12 * (i % 8) - 48, 12 * (i / 8) - 48);
            stems.push(c(x0 + 3, 0, z0 + 3));
            for x in x0..x0 + 8 {
                for z in z0..z0 + 8 {
                    for y in 1..=64 {
                        let material = match y {
                            1..=16 => Material::Stone,
                            17..=48 => Material::Wood,
                            _ => Material::Ice,
                        };
                        towers.push((c(x, y, z), material));
                    }
                }
            }
        }
        let anchors = stems.iter().map(|&p| Cell { y: -1, ..p });
        let mut source = World::empty(44).with_anchors(anchors.clone()).unwrap();
        source.set_batch(towers.iter().copied()
            .chain(anchors.clone().chain(stems.iter().copied()).map(|p| (p, Material::Stone))));
        assert!(source.detach_packed(&stems).0.is_empty());
        assert_eq!(source.excavate_batch(stems.iter().copied()), stems);
        let expected = towers.into_iter().collect::<HashMap<_, _>>();
        assert_eq!(expected.len(), 262_144);

        // Only the second traversal differs within a pair. Both branches
        // already have identical column profiles from their section solve.
        let connected = |reuse: bool| {
            let mut search = SupportSearch::default();
            let mut tried = HashSet::new();
            for &cut in &stems {
                assert!(source.failed_section(cut, &mut search, &mut tried).is_none());
            }
            assert_eq!(search.unloaded.len(), 64);
            assert_eq!(search.unloaded.values().map(HashSet::len).sum::<usize>(), 4096);
            if !reuse {
                search.unloaded.clear();
            }
            let mut changed = stems.clone();
            let start = Instant::now();
            let groups = search.components(&source, &mut changed, &mut HashSet::new());
            let ms = start.elapsed().as_secs_f64() * 1e3;
            assert!(search.unloaded.is_empty());
            assert_eq!(search.flood_visits, if reuse { 0 } else { 4096 });
            assert_eq!(groups.len(), 64);
            (groups, ms)
        };

        let clear = |placed, mut cells: Vec<Cell>| {
            let mut world = source.clone();
            let start = Instant::now();
            world.clear_released_cells(&mut cells, placed, false);
            let ms = start.elapsed().as_secs_f64() * 1e3;
            (world, ms)
        };
        let mut times = [Vec::new(), Vec::new(), Vec::new(), Vec::new(), Vec::new()];
        for i in 0..=5 {
            let mut pair = [connected(i % 2 == 1), connected(i % 2 == 0)];
            if i % 2 == 1 {
                pair.swap(0, 1);
            }
            let [(control, repeat_ms), (optimized, reuse_ms)] = pair;
            assert_eq!(control, optimized);
            let released = optimized.iter().flatten().flat_map(|s| {
                (s.bottom..=s.top).map(move |y| c(s.x, y, s.z))
            }).collect::<Vec<_>>();
            let mut pair = [clear(i % 2 == 1, released.clone()), clear(i % 2 == 0, released)];
            if i % 2 == 1 {
                pair.swap(0, 1);
            }
            let [(before, merge_ms), (after, placed_ms)] = pair;
            assert!(before.terrain_edits().eq(after.terrain_edits()));
            let mut world = source.clone();
            let start = Instant::now();
            let (parts, plants) = world.excavate_loaded(&stems);
            let full_ms = start.elapsed().as_secs_f64() * 1e3;
            assert!(after.terrain_edits().eq(world.terrain_edits()));
            assert!(plants.is_empty());
            assert_eq!(parts.len(), 64);
            assert_eq!(parts.iter().map(|part| part.runs().len()).sum::<usize>(), 12_288);
            let mut pending = expected.clone();
            for part in parts {
                assert_eq!(part.len(), 4096);
                for v in part.cells() {
                    assert_eq!(pending.remove(&v.cell), Some(v.material));
                    assert_eq!(world.material(v.cell), Material::Air);
                }
            }
            assert!(pending.is_empty());
            assert!(anchors.clone().all(|p| world.material(p) == Material::Stone));
            assert!(world.excavate_loaded(&stems).0.is_empty());
            if i > 0 {
                for (series, ms) in times.iter_mut().zip([repeat_ms, reuse_ms, merge_ms, placed_ms, full_ms]) {
                    series.push(ms);
                }
            }
        }
        let medians = times.map(|mut samples| {
            samples.sort_unstable_by(f64::total_cmp);
            samples[samples.len() / 2]
        });
        eprintln!("64 towers, 262144 cells, 12288 material runs, 4096 spans. \
            Five-pair median ms [repeat flood, reuse flood, generic clear, point clear, full loaded release] {medians:.3?}");
    }

    #[test]
    #[ignore = "full-scale procedural arch excavation and 912k-voxel rigid-body transfer"]
    fn natural_arch_releases_every_exposed_voxel_at_its_last_terrain_contact() {
        let terrain = crate::FbmTerrain::new(
            5000165341421166568,
            FbmParams {
                recipe: FbmRecipe::Eroded,
                ..Default::default()
            },
        )
        .unwrap()
        .with_native_detail();
        let center = Cell::from_meters([-5997.84375, 680.9875, 31288.28125]);
        let rock = terrain.natural_rock_at(center.x, center.z).unwrap();
        let (lo, hi) = rock.overlay_columns();
        let mut ground = HashMap::new();
        for z in lo[1] - 1..=hi[1] {
            for x in lo[0] - 1..=hi[0] {
                ground.insert((x, z), terrain.column_cells(x, z).ground_top);
            }
        }
        let mut exposed = 0;
        let mut contacts = HashSet::new();
        for z in lo[1]..hi[1] {
            for x in lo[0]..hi[0] {
                let Some((run, Material::Stone)) = rock.run(x, z) else {
                    continue;
                };
                let bed = ground[&(x, z)];
                let bottom = run.start.max(bed);
                if bottom >= run.end {
                    continue;
                }
                exposed += (run.end - bottom) as usize;
                if bottom == bed {
                    contacts.insert(c(x, bed - 1, z));
                }
                for (a, b) in sides(x, z) {
                    contacts.extend((bottom..run.end.min(ground[&(a, b)])).map(|y| c(a, y, b)));
                }
            }
        }
        let last = *contacts.iter().min_by_key(|p| (p.y, p.x, p.z)).unwrap();
        contacts.remove(&last);
        let mut cuts: Vec<_> = contacts.into_iter().collect();
        cuts.sort_unstable();
        assert!(cuts.len() > 1000 && exposed > 700_000);
        let mut world = World::from_fbm_terrain(terrain)
            .with_vegetation()
            .with_module_flora(true);
        world.set_batch(cuts.iter().map(|&p| (p, Material::Air)));
        assert!(world.detach_unsupported_voxels(&cuts).is_empty());
        world.set(last, Material::Air);
        let bodies = world.detach_unsupported_voxels(&[last]);
        assert_eq!(bodies.len(), 1);
        assert_eq!(bodies[0].voxels.len(), exposed);
        assert!(bodies[0]
            .voxels
            .iter()
            .all(|v| v.material == Material::Stone));
        assert!(world.detach_unsupported_voxels(&[last]).is_empty());
    }

    #[test]
    fn cached_columns_recheck_distant_footings_and_divergent_edits() {
        let (mut world, y) = ground();
        for x in [-3, 20] {
            let bottom = world.column(x, 0).ground_height_cells();
            world.set_batch((bottom..y).map(|h| (c(x, h, 0), Material::Stone)));
        }
        world.set_batch((-3..=20).map(|x| (c(x, y, 0), Material::Stone)));
        let left = c(-3, y - 1, 0);
        let right = c(20, y - 1, 0);
        let mut sibling = world.clone();
        let mut cache = SupportCache::default();
        world.set(left, Material::Air);
        assert!(world.detach_packed_cached(&[left], &mut cache).0.is_empty());
        let middle = cache.search.columns[&(8, 0)].0.as_ptr();

        // The other branch has the opposite footing. Both edits matter.
        sibling.set(right, Material::Air);
        let mut cold = sibling.clone();
        assert!(sibling.detach_packed_cached(&[right], &mut cache).0.is_empty());
        assert!(cold.detach_packed(&[right]).0.is_empty());
        assert_eq!(cache.search.columns[&(8, 0)].0.as_ptr(), middle);

        // The last cut releases the whole span across two tile boundaries.
        sibling.set(left, Material::Air);
        cold.set(left, Material::Air);
        let (actual, _) = sibling.excavate_loaded_cached(&[left], &mut cache);
        let (expected, _) = cold.excavate_loaded(&[left]);
        assert_eq!(actual.len(), 1);
        assert_eq!(actual[0].len(), 24);
        assert_eq!(actual[0].runs(), expected[0].runs());
        assert!(sibling.changed_override_cells(&cold).is_empty());
        assert!(sibling.detach_packed_cached(&[left], &mut cache).0.is_empty());
        assert!(cache.checkout(&World::new(41)).columns.is_empty());
    }

    #[test]
    fn flowers_can_hang_from_a_beam_but_never_hold_up_a_stone() {
        let (mut world, y) = ground();
        let floor = world.column(5, 16).ground_height_cells();
        world.set_batch((floor..y).map(|h| (c(5, h, 16), Material::Wood)));
        let leaf = c(5, y, 16);
        let flower = c(6, y, 16);
        let stone = c(7, y, 16);
        world.set_batch([
            (leaf, Material::Leaf),
            (flower, Material::Flower),
            (stone, Material::Stone),
        ]);
        let released = world.detach_unsupported_voxels(&[stone, flower, leaf]);
        assert_eq!(released.len(), 1);
        assert_eq!(released[0].voxels[0].cell, stone);
        assert_eq!(world.material(flower), Material::Flower);
        let base = c(5, y - 1, 16);
        world.set(base, Material::Air);
        let released = world.detach_unsupported_voxels(&[base]);
        assert_eq!(released.len(), 1);
        assert_eq!(released[0].voxels.len(), 2);
        assert_eq!(world.material(leaf), Material::Air);
    }

    #[test]
    fn structural_publish_preserves_hidden_and_visible_fluid_updates() {
        let (mut world, y) = ground();
        let hidden = c(2, y + 10, 4);
        let wet = c(9, y + 10, 8);
        let floating = c(20, y + 10, 20);
        world.set_fluid_occupancy([(hidden, true)]);
        world.set_batch([(hidden, Material::Stone), (floating, Material::Stone)]);
        let source = world.clone();
        let mut finished = world.clone();
        assert_eq!(finished.detach_unsupported_voxels(&[floating]).len(), 1);
        world.set_fluid_occupancy([(hidden, false)]);
        assert_eq!(world.revision(), source.revision());
        world.set_fluid_occupancy([(wet, true)]);
        let live = world.clone();
        assert!(world.publish_support_result(&source, finished.clone()));
        assert_eq!(world.changed_override_cells(&live), vec![floating]);
        assert_eq!(world.material(wet), Material::Water);
        world.set(hidden, Material::Air);
        assert_eq!(world.material(hidden), Material::Air);
        assert!(!world.publish_support_result(&source, finished));
    }

    #[test]
    fn column_run_support_matches_exhaustive_small_voxel_graphs() {
        // Include multiple cut heights in the same column and edit-grid seams.
        // The oracle floods individual native cells from the supported foundation.
        for seed in 0..32u64 {
            let (mut world, y0) = ground();
            let y0 = y0 + 1;
            let mut state = seed + 1;
            let mut fixture = HashSet::new();
            for x in -3..4 {
                for z in 13..20 {
                    for y in y0..y0 + 5 {
                        state = state.wrapping_mul(6364136223846793005).wrapping_add(1);
                        if state >> 61 < 4 {
                            fixture.insert(c(x, y, z));
                        }
                    }
                }
            }
            // One column connects this otherwise suspended volume to actual ground.
            let root = c(0, y0, 16);
            fixture.insert(root);
            let floor = world.column(root.x, root.z).ground_height_cells();
            world.set_batch((floor..y0).map(|y| (c(root.x, y, root.z), Material::Stone)));
            world.set_batch(fixture.iter().copied().map(|cell| (cell, Material::Stone)));
            let mut anchored = HashSet::from([root]);
            let mut queue = VecDeque::from([root]);
            while let Some(cell) = queue.pop_front() {
                for next in sides(cell.x, cell.z)
                    .map(|(x, z)| c(x, cell.y, z))
                    .chain([c(cell.x, cell.y - 1, cell.z), c(cell.x, cell.y + 1, cell.z)])
                {
                    if fixture.contains(&next) && anchored.insert(next) {
                        queue.push_back(next);
                    }
                }
            }
            let expected: HashSet<_> = fixture.difference(&anchored).copied().collect();
            let events = fixture.iter().copied().collect::<Vec<_>>();
            let bodies = world.detach_unsupported_voxels(&events);
            let actual: Vec<_> = bodies
                .iter()
                .flat_map(|b| b.voxels.iter().map(|v| v.cell))
                .collect();
            assert_eq!(actual.len(), expected.len(), "seed {seed}");
            assert_eq!(
                actual.into_iter().collect::<HashSet<_>>(),
                expected,
                "seed {seed}"
            );
            assert!(anchored
                .iter()
                .all(|&p| world.material(p) == Material::Stone));
        }
    }

    #[test]
    fn bridge_last_abutment_releases_continuous_span_across_patch_boundaries() {
        let (mut world, y) = ground();
        let deck = (-4..=256).map(|x| c(x, y, 0)).collect::<Vec<_>>();
        for x in [-4, 256] {
            let floor = world.column(x, 0).ground_height_cells();
            world.set_batch((floor..y).map(|h| (c(x, h, 0), Material::Stone)));
        }
        world.set_batch(deck.iter().copied().map(|p| (p, Material::Wood)));
        let a = c(-4, y - 1, 0);
        let b = c(256, y - 1, 0);
        world.set(a, Material::Air);
        assert!(world.detach_unsupported_voxels(&[a]).is_empty());
        world.set(b, Material::Air);
        let all = world.detach_unsupported_voxels(&[b, b]);
        assert_eq!(all.len(), 1);
        let body = &all[0];
        assert_eq!(body.voxels.iter().map(|v| v.cell).collect::<Vec<_>>(), deck);
        assert!(body
            .voxels
            .iter()
            .all(|v| v.material == Material::Wood && world.material(v.cell) == Material::Air));
        assert!(world.detach_unsupported_voxels(&[a, b]).is_empty());
    }

    #[test]
    fn floating_placement_separates_diagonal_pieces_and_water_cannot_support_solids() {
        let (mut world, y) = ground();
        let p = c(0, y, 0);
        let q = c(1, y + 1, 0);
        world.set_batch([
            (p, Material::Ice),
            (q, Material::Stone),
            (c(0, y - 1, 0), Material::Water),
        ]);
        let all = world.detach_unsupported_voxels(&[p, q]);
        assert_eq!(all.len(), 2);
        assert!(all.iter().all(|body| body.voxels.len() == 1));
        assert_eq!(world.material(c(0, y - 1, 0)), Material::Water);
    }

    #[test]
    fn excavated_native_ceiling_falls_only_after_last_rock_bond_breaks() {
        let (mut world, _) = ground();
        let y = world.column(5, 0).ground_height_cells() - 16;
        let pillar = c(5, y - 1, 0);
        let mut cuts = Vec::new();
        for x in 3..=7 {
            for z in -2..=2 {
                for h in y - 1..=y + 1 {
                    let p = c(x, h, z);
                    if ((x - 5).abs() == 2 || z.abs() == 2 || h != y) && p != pillar {
                        cuts.push(p);
                    }
                }
            }
        }
        world.set_batch(cuts.iter().copied().map(|c| (c, Material::Air)));
        assert!(world.detach_unsupported_voxels(&cuts).is_empty());
        world.set(pillar, Material::Air);
        let pieces = world.detach_unsupported_voxels(&[pillar]);
        assert_eq!(pieces.len(), 1);
        assert_eq!(pieces[0].voxels.len(), 9);
        assert!(pieces[0].voxels.iter().all(|v| v.cell.y == y));
    }
}
