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
        self.bottom == i64::MIN || world.anchors.as_ref().is_some_and(|anchors| {
            anchors.range((self.x, self.z, self.bottom)..=(self.x, self.z, self.top))
                .next().is_some()
        })
    }

    // Authored spans often contain only overrides. Resolve a procedural
    // column lazily, once per span, only for missing materials. This uses
    // the same precedence as WorldColumn::material_without_fluid.
    fn materials(self, world: &World) -> impl Fn(i64) -> Material + '_ {
        let source = std::cell::OnceCell::<crate::WorldColumn<'_>>::new();
        move |y| {
            if let Some(column) = source.get() {
                return column.material_without_fluid(y);
            }
            let c = Cell {
                x: self.x,
                y,
                z: self.z,
            };
            world.edits.get(&c).copied().unwrap_or_else(|| {
                source
                    .get_or_init(|| world.column(self.x, self.z))
                    .material_without_fluid(y)
            })
        }
    }
}

fn structural(m: Material) -> bool {
    m.is_blocking()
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

#[derive(Default)]
pub(crate) struct SupportSearch {
    columns: HashMap<Column, (Vec<Span>, i64)>,
    // Query the existing edit index once per metre-wide tile.
    edit_tiles: HashMap<Column, HashMap<Column, Vec<i64>>>,
    // Conservative since invalidations do not refund the retention budget.
    allocated_heights: usize,
    allocated_spans: usize,
    supported: HashSet<Span>,
    released: HashSet<Span>,
}

/// Worker-local vertical connectivity. Changing one column can unground a
/// structure kilometres away, so horizontal paths and grounding decisions
/// are always recomputed. A cursor avoids pinning a writable edit snapshot.
#[derive(Default)]
pub struct SupportCache {
    source: Option<crate::EditCursor>,
    search: SupportSearch,
}

impl SupportCache {
    fn checkout(&mut self, world: &World) -> SupportSearch {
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
    fn column(&mut self, world: &World, x: i64, z: i64) -> &[Span] {
        self.columns.entry((x, z)).or_insert_with(|| {
            let tile = (x.div_euclid(16), z.div_euclid(16));
            let changes = self.edit_tiles.entry(tile).or_insert_with(|| {
                let (a, b) = (i128::from(tile.0) * 16, i128::from(tile.1) * 16);
                let mut map = HashMap::<Column, Vec<i64>>::new();
                for cell in world
                    .indexed_edit_cells(
                        [a, i128::from(i64::MIN), b],
                        [a + 16, i128::from(i64::MAX) + 1, b + 16],
                        false,
                    )
                    .0
                {
                    map.entry((cell.x, cell.z)).or_default().push(cell.y);
                }
                self.allocated_heights += map.values().map(Vec::capacity).sum::<usize>();
                map
            });
            let column = world.column(x, z);
            let mut edges = vec![
                i128::from(i64::MIN),
                i128::from(column.ground_height_cells()),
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
            if let Some(changes) = changes.get(&(x, z)) {
                for &y in changes {
                    edges.extend([i128::from(y), i128::from(y) + 1]);
                }
            }
            // These bounded demo volumes can have arbitrary material changes
            // inside the fixture. Sample each native layer there only.
            if let Some(base) = world
                .topology_base
                .filter(|_| world.volume_owned(Cell { x, y: 0, z }))
            {
                edges.extend(i128::from(base) - 65..=i128::from(base) + 21);
            } else if world.terrain.is_none() && !world.is_empty_source()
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
            let mut spans = Vec::<Span>::new();
            for pair in edges.windows(2) {
                let bottom = pair[0] as i64;
                let top = (pair[1] - 1) as i64;
                if structural(column.material_without_fluid(bottom)) {
                    if let Some(last) = spans
                        .last_mut()
                        .filter(|run| run.top.checked_add(1) == Some(bottom))
                    {
                        last.top = top;
                    } else {
                        spans.push(Span { x, z, bottom, top });
                    }
                }
            }
            self.allocated_spans += spans.capacity();
            (spans, column.ground_height_cells())
        }).0.as_slice()
    }

    /// A column only depends on its own edits. Index tiles list all edited
    /// heights, so a write at any height invalidates the tile as well.
    fn invalidate_columns(&mut self, broken: &[Cell]) {
        debug_assert!(self.supported.is_empty() && self.released.is_empty());
        for c in broken {
            self.columns.remove(&(c.x, c.z));
            self.edit_tiles
                .remove(&(c.x.div_euclid(16), c.z.div_euclid(16)));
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
                    for next in self.column(world, x, z).iter().copied() {
                        if next.top < span.bottom || next.bottom > span.top {
                            continue;
                        }
                        if next.rooted(world) {
                            return true;
                        }
                        if seen.insert(next) {
                            todo.push_back(next);
                        }
                    }
                }
            }
            let below = Cell {
                x: span.x,
                y: span.bottom - 1,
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
        frontier: &mut VecDeque<Span>,
    ) -> bool {
        seen.clear();
        frontier.clear();
        seen.insert(seed);
        frontier.push_back(seed);
        while let Some(span) = frontier.pop_front() {
            if span.rooted(world) || self.supported.contains(&span) {
                return true;
            }
            for (x, z) in sides(span.x, span.z) {
                for &next in self.column(world, x, z) {
                    if next.top < span.bottom || next.bottom > span.top {
                        continue;
                    }
                    if next.rooted(world) {
                        return true;
                    }
                    if seen.insert(next) {
                        frontier.push_back(next);
                    }
                }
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

    fn components(&mut self, world: &World, changed: &[Cell]) -> Vec<Vec<Span>> {
        // Only faces touching an edited cell can have lost or gained a bond.
        let mut seeds = Vec::new();
        for &Cell { x, y, z } in changed {
            seeds.extend(self.column(world, x, z).iter().copied().filter(|r| {
                r.bottom <= y.saturating_add(1)
                    && r.top >= y.saturating_sub(1)
                    && r.bottom != i64::MIN
            }));
            for (a, b) in sides(x, z) {
                seeds.extend(
                    self.column(world, a, b)
                        .iter()
                        .copied()
                        .filter(|r| r.bottom <= y && y <= r.top && r.bottom != i64::MIN),
                );
            }
        }
        seeds.sort_unstable();
        seeds.dedup();
        let mut pieces = Vec::new();
        let mut seen = HashSet::new();
        let mut frontier = VecDeque::new();
        for seed in seeds {
            if self.supported.contains(&seed) || self.released.contains(&seed) {
                continue;
            }
            let anchored = self.terrain_flood(world, seed, &mut seen, &mut frontier)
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
    pub fn publish_support_result(&mut self, source: &World, mut next: World) -> bool {
        if !self.shares_source_lineage(source)
            || !source.shares_terrain_source_lineage(&next)
            || !std::sync::Arc::ptr_eq(&self.tree_masks, &source.tree_masks)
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
        while !dirty.is_empty() {
            // A subsequent cascade sees different terrain and must rescan.
            let mut search = std::mem::take(&mut initial);
            let groups = search.components(self, &dirty);
            // Keep only bounded profiles from the initial pass. Stamp the
            // cache before any release or cascade mutates terrain, so even
            // rejected worker results are safe to reuse on sibling branches.
            let retain = cache.take().filter(|_| {
                search.columns.len() <= 8192 && search.edit_tiles.len() <= 256
                    && search.allocated_heights <= 131_072
                    && search.allocated_spans <= 65_536
            });
            let profiles = (search.columns.len() <= 65_536).then_some(search.columns);
            let tiles = retain.is_some().then_some(search.edit_tiles);
            drop(search.supported);
            drop(search.released);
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
                    let material_at = span.materials(self);
                    let mut last = None;
                    for y in span.bottom..=span.top {
                        let cell = Cell {
                            x: span.x,
                            y,
                            z: span.z,
                        };
                        let material = material_at(y);
                        if last == Some(material) {
                            piece.runs.last_mut().unwrap().1 = y;
                        } else {
                            piece.runs.push((cell, y, material));
                            last = Some(material);
                        }
                        piece.count += 1;
                        removed.push(cell);
                    }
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
            if let (Some(cache), Some(columns), Some(edit_tiles)) = (retain, profiles, tiles) {
                cache.source = Some(self.edit_cursor());
                cache.search = SupportSearch {
                    columns,
                    edit_tiles,
                    allocated_heights: search.allocated_heights,
                    allocated_spans: search.allocated_spans,
                    ..SupportSearch::default()
                };
            }
            if !removed.is_empty() {
                // These source cells have just been verified solid and each
                // finite component is disjoint. Avoid a second material query.
                self.record_changes(removed.clone());
                let edits = std::sync::Arc::make_mut(&mut self.edits);
                edits.clear_disjoint(&mut removed);
                if !cavities.is_empty() {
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
            if self.edits.iter().len() > dirty.len().saturating_mul(8)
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
