//! Native occupancy adapter for Highlands. The game places mean sea level at
//! zero. In the standalone field the same plane is 90 m below the origin.
use crate::{
    terrain::TerrainColumn,
    volume_fbm::{self as field, Recipe, Sampler},
    Cell, Material,
};
use std::{cell::RefCell, collections::HashMap};

/// Native flora in game coordinates, shared with the procedural renderer.
pub trait HighlandsFlora: Send + Sync + std::fmt::Debug {
    fn voxel(&self, cell: Cell) -> Option<crate::vegetation::PlantVoxel>;
    /// Ground plants may depend on edited support cells below the query.
    fn voxel_in_world(&self, cell: Cell, _world: &crate::World) -> Option<crate::vegetation::PlantVoxel> {
        self.voxel(cell)
    }
    /// Occupancy for solid rays. Implementations may skip only materials
    /// that never block a ray, including after support edits.
    fn blocking_material(&self, cell: Cell, world: &crate::World) -> Option<Material> {
        self.voxel_in_world(cell, world)
            .map(|v| v.material)
            .filter(|m| m.is_blocking())
    }
    /// Optional immutable source occupancy, independent of point edits.
    /// Implement only if edits cannot add blocking flora at other cells.
    /// The origin and bit layout are the same as `rock_page`.
    fn blocking_page(&self, _origin: Cell) -> Option<[u64; 8]> {
        None
    }
    /// Conservative mask of all plant cells, including nonblocking shoots,
    /// in an 8³ page before edits. A clear bit must guarantee absence even
    /// after edits. The default leaves every non-rock cell for point queries.
    /// Mask layout and ungraded rock input follow `rock_page`.
    fn excavation_candidates(&self, _origin: Cell, _rock: [u64; 8]) -> [u64; 8] {
        [u64::MAX; 8]
    }
    /// True only if an aligned 32³ source tile has no blocking plants.
    fn clear_blocking_tile(&self, _origin: Cell) -> bool {
        false
    }
    /// True proves that no cell in this aligned 32³ tile has an atlas
    /// owner, including nonblocking leaves, flowers and severed tissue.
    /// Independently rooted ground cover is outside the atlas.
    fn clear_atlas_tile(&self, _origin: Cell) -> bool {
        false
    }
    /// If provided, each blocking or water voxel has a solid voxel of
    /// `highlands::material` for this world's seed within the per-axis
    /// radius, before runway grades, edits and vegetation. Unknown providers
    /// disable skipping.
    fn support_radius(&self) -> Option<[u32; 3]> {
        None
    }
    /// False certifies that the provider has no cells in the half-open box.
    fn may_intersect(&self, _region: crate::volume_summary::CellBounds) -> bool {
        true
    }
    /// Find the owner in the untouched atlas, even after a cut.
    fn tree_root(&self, _cell: Cell) -> Option<Cell> {
        None
    }
    /// Expand one affected tree in root-relative axes, already rotated.
    fn tree_model(&self, _cell: Cell) -> Option<crate::vegetation::PlantModel> {
        None
    }
    /// Owner and unedited material of an occupied instance sample. This
    /// excludes the independently rooted ground shoots. Old providers can
    /// continue to expose trees alone.
    fn atlas_owner(&self, cell: Cell) -> Option<(Cell, Material)> {
        Some((self.tree_root(cell)?, self.voxel(cell)?.material))
    }
    /// The same instance as atlas_owner, in rotated root-relative axes.
    /// Return its whole template, even when the query sample was just cut.
    fn atlas_model(&self, cell: Cell) -> Option<crate::vegetation::PlantModel> {
        self.tree_model(cell)
    }
}

pub const DATUM: i32 = 90 * 16;
/// A change in native occupancy, including ground cover or a new root
/// distribution, changes the world against which edits are replayed.
pub const CLASSIC_SOURCE_VERSION: u32 = 0x1_001e;
pub const EARTH_SOURCE_VERSION: u32 = 0x1_002a;

/// Both generators use the Highlands renderer. The selected generator is
/// fixed for the lifetime of the process by the same switch as the field.
pub fn source_name() -> &'static str {
    if field::earth::enabled() { "Earth" } else { "Highlands" }
}

pub fn source_version() -> u32 {
    if field::earth::enabled() { EARTH_SOURCE_VERSION } else { CLASSIC_SOURCE_VERSION }
}

const FLOOR: i32 = -24064;
fn ceiling() -> i32 { field::earth::top()*1024 }
pub fn height_range() -> [f64;2] {
    [HEIGHT_RANGE[0], (ceiling()+DATUM) as f64 /16.]
}
pub const HEIGHT_RANGE: [f64; 2] = [(FLOOR + DATUM) as f64 / 16., (24576 + DATUM) as f64 / 16.];

pub fn recipe(seed: u64) -> Recipe {
    Recipe {
        seed: seed as u32,
        oblique: true,
        wild: true,
        highlands: true,
    }
}

struct Cache {
    seed: u64,
    field: Sampler,
    tiles: HashMap<[i32; 2], [i8; field::earth::TOP as usize + 24]>,
    columns: HashMap<[i32; 2], Box<[i32]>>,
}
thread_local! {
    static LOCAL:RefCell<Option<Cache>>=const{RefCell::new(None)};
}
fn cached<T>(seed: u64, query: impl FnOnce(&mut Cache) -> T) -> T {
    LOCAL.with_borrow_mut(|cache| {
        if cache.as_ref().is_none_or(|c| c.seed != seed) {
            *cache = Some(Cache {
                seed,
                field: Sampler::new(recipe(seed)),
                tiles: HashMap::new(),
                columns: HashMap::new(),
            });
        }
        let cache = cache.as_mut().unwrap();
        cache.field.trim_controls();
        query(cache)
    })
}

pub fn material(seed: u64, c: Cell) -> Material {
    let y = c.y.saturating_sub(i64::from(DATUM));
    if y < i64::from(FLOOR) {
        return Material::Stone;
    }
    if y >= i64::from(ceiling()) {
        return Material::Air;
    }
    let point = [c.x as i32, y as i32, c.z as i32];
    if cached(seed, |cache| cache.field.highlands_solid(point)) {
        Material::Stone
    } else if c.y < 0 {
        Material::Water
    } else {
        Material::Air
    }
}

/// Unedited stone in an aligned 8³ game-space page, before runway grading
/// or plants. Word z, bit x + 8*y. Unsupported addresses require point queries.
pub fn rock_page(seed: u64, origin: Cell) -> Option<[u64; 8]> {
    const _: () = assert!((DATUM | FLOOR) & 7 == 0);
    if (origin.x | origin.y | origin.z) & 7 != 0
        || origin.x.unsigned_abs() > 1 << 26 || origin.z.unsigned_abs() > 1 << 26
    {
        return None;
    }
    let y = origin.y.saturating_sub(i64::from(DATUM));
    if y < i64::from(FLOOR) { return Some([u64::MAX; 8]); }
    if y >= i64::from(ceiling()) { return Some([0; 8]); }
    Some(cached(seed, |cache| cache.field.solid_page([origin.x as i32, y as i32, origin.z as i32])))
}

/// Blocking source before player edits. Callers must test authored additions
/// separately and confirm a surviving hit after cuts with World::blocking_hit.
/// None requires scalar sampling, never an assumption of clear space.
pub fn generated_blocking_page(world: &crate::World, origin: Cell) -> Option<[u64; 8]> {
    let terrain = world.fbm_terrain().filter(|t| t.is_highlands())?;
    if world.topology_base.is_some() || !world.rock_formations.is_empty()
        || world.vegetation_enabled() || (origin.x | origin.y | origin.z) & 7 != 0
    {
        return None;
    }
    // The runway replaces both source geometry and vegetation, even at a
    // partial side or corner. Its paint and cap are all blocking below top.
    let mut grade = [0u64; 8];
    let mut fill = 0;
    if let Some(strip) = terrain.dirt_runway() {
        let ([x0, z0], [x1, z1]) = strip.native_bounds();
        let column = |x: i64| 1u64 << x.saturating_sub(origin.x).clamp(0, 8);
        let row = (column(x1) - column(x0)) * 0x0101_0101_0101_0101;
        let rows = strip.top_cells().saturating_sub(origin.y).clamp(0, 8) as u32;
        fill = u64::MAX.checked_shr(64 - rows * 8).unwrap_or(0);
        for (z, word) in grade.iter_mut().enumerate() {
            if (z0..z1).contains(&(origin.z + z as i64)) { *word = row; }
        }
        if grade == [u64::MAX; 8] { return Some([fill; 8]); }
    }
    let mut bits = rock_page(world.seed(), origin)?;
    if let Some(flora) = world.highlands_flora.as_ref().filter(|_| bits != [u64::MAX; 8]) {
        let plants = flora.blocking_page(origin)?;
        for i in 0..8 { bits[i] |= plants[i]; }
    }
    for i in 0..8 {
        bits[i] = (bits[i] & !grade[i]) | (fill & grade[i]);
    }
    Some(bits)
}

/// Conservative rejection for 4×4×4 neighbouring source pages. A false
/// result retains the exact page tests. As for generated_blocking_page,
/// explicit solid placements must be tested independently.
pub fn generated_tile_clear(world: &crate::World, origin: Cell) -> bool {
    use crate::volume_summary::CellBounds;
    const _: () = assert!(DATUM & 31 == 0);
    if !world.is_highlands() || world.topology_base.is_some()
        || !world.rock_formations.is_empty() || world.vegetation_enabled()
        || [origin.x, origin.y, origin.z].iter().any(|n| n & 31 != 0 || n.unsigned_abs() > 1 << 26)
    {
        return false;
    }
    let max = Cell { x: origin.x + 32, y: origin.y + 32, z: origin.z + 32 };
    if let Some(strip) = world.fbm_terrain().and_then(|t| t.dirt_runway()) {
        let ([x0, z0], [x1, z1]) = strip.native_bounds();
        if origin.x < x1 && max.x > x0 && origin.z < z1 && max.z > z0 {
            if origin.y < strip.top_cells() { return false; }
            if origin.x >= x0 && max.x <= x1 && origin.z >= z0 && max.z <= z1 { return true; }
        }
    }
    let b = CellBounds { min: origin, max };
    matches!(uniform(world.seed(), b), Some(Material::Air | Material::Water))
        && world.highlands_flora.as_ref().is_none_or(|f| !f.may_intersect(b) || f.clear_blocking_tile(origin))
}

/// Conservative broad phase for a moving rigid body. A true result proves
/// every native cell touched by the swept sphere is nonblocking. A false
/// result leaves the ordinary contact tests in charge.
pub fn clear_sweep(world: &crate::World, from: [f64; 3], to: [f64; 3], radius: f64) -> bool {
    use crate::volume_summary::CellBounds;
    if !world.is_highlands()
        || world.topology_base.is_some()
        || !world.rock_formations.is_empty()
        || world.vegetation_enabled()
        || !radius.is_finite()
        || radius < 0.
        || !from.iter().chain(&to).all(|v| v.is_finite())
    {
        return false;
    }
    // Include both cells at endpoint planes and leave one cell for roundoff.
    let edge = crate::voxel_size();
    let low = std::array::from_fn(|i| from[i].min(to[i]) - radius - edge);
    let high = std::array::from_fn(|i| from[i].max(to[i]) + radius + 2. * edge);
    let (Some(min), Some(max)) = (crate::checked_cell(low), crate::checked_cell(high)) else {
        return false;
    };
    min.y >= 0 && clear_box(world, CellBounds { min, max })
}

/// Check an unedited launch volume on either side of sea level. A proof of
/// empty rock and plant occupancy means water below zero and air above it.
/// This deliberately rejects uncertain locations instead of probing a few
/// points under the hull and missing a thin ridge or an overhang.
pub fn open_sea_launch(world: &crate::World, b: crate::volume_summary::CellBounds) -> bool {
    world.is_highlands()
        && world.topology_base.is_none()
        && world.rock_formations.is_empty()
        && !world.vegetation_enabled()
        && !world.module_flora_enabled()
        && world.edits.is_empty()
        && world.edits.cavities.is_empty()
        && world.fluid.is_empty()
        && world.fbm_terrain().is_some_and(|t| t.dirt_runway().is_none())
        && b.min.y < 0 && b.max.y > 0
        && b.min.y >= i64::from(FLOOR + DATUM)
        // The fine proof spans at most eight control cubes per axis,
        // including the vertical reach of a tree or hanging stone. Split
        // tall rigs so they can still use the tighter 16 m bound.
        && if b.max.y > 256 {
            clear_box(world, crate::volume_summary::CellBounds {
                max: Cell { y: 256, ..b.max }, ..b
            }) && clear_box(world, crate::volume_summary::CellBounds {
                min: Cell { y: 256, ..b.min }, ..b
            })
        } else {
            clear_box(world, b)
        }
}

fn clear_box(world: &crate::World, b: crate::volume_summary::CellBounds) -> bool {
    let crate::volume_summary::CellBounds { min, max } = b;
    let lo = [min.x, min.y, min.z];
    let hi = [max.x, max.y, max.z];
    if (0..3).any(|i| {
            lo[i].unsigned_abs() > (1 << 26) || hi[i].unsigned_abs() > (1 << 26)
                || lo[i] >= hi[i] || hi[i] - lo[i] > 4096
        })
    {
        return false;
    }
    if let Some(strip) = world.fbm_terrain().and_then(|t| t.dirt_runway()) {
        let ([x0, z0], [x1, z1]) = strip.native_bounds();
        if min.y < strip.top_cells() && min.x < x1 && min.z < z1 && max.x > x0 && max.z > z0 {
            return false;
        }
    }
    // Cavities only remove matter. New solids are point edits. Never let
    // a large edit set turn the broad phase into an unbounded scan.
    if world.may_have_blocking_overrides(min, max) {
        return false;
    }
    let pad = match &world.highlands_flora {
        Some(f) if f.may_intersect(b) => match f.support_radius() {
            Some(pad) if pad.iter().all(|&n| n <= 1024) => pad.map(i64::from),
            _ => return false,
        },
        _ => [0; 3],
    };
    let datum = [0, i64::from(DATUM), 0];
    let low: [i32; 3] = std::array::from_fn(|i| (lo[i] - pad[i] - datum[i]) as i32);
    let high: [i32; 3] = std::array::from_fn(|i| (hi[i] - 1 + pad[i] - datum[i]) as i32);
    if low[1] >= ceiling() {
        return true;
    }
    cached(world.seed(), |cache| {
        // As in Cache::profile, sculpt cannot exceed the signed 64 m
        // corner range. Resolve uncertain regions at the 16 m controls.
        // Account for all missing octaves before accepting either proof.
        'scale: for k in [10, 8] {
            let first = low.map(|q| q >> k);
            let mut last = high.map(|q| (q >> k) + 1);
            last[1] = last[1].min(ceiling() >> k);
            if k == 8 && (0..3).any(|i| last[i] - first[i] > 8) {
                return false;
            }
            let tail = i64::from(field::bound(k));
            for x in first[0]..=last[0] {
                for z in first[2]..=last[2] {
                    for y in first[1]..=last[1] {
                        let d = if k == 10 {
                            i64::from(cache.field.control([x, y, z]) - field::TREND * y) * 1024
                        } else {
                            cache.field.partial([x << 8, y << 8, z << 8], 8)
                        };
                        if d > -tail {
                            continue 'scale;
                        }
                    }
                }
            }
            return true;
        }
        false
    })
}

/// Uniform native occupancy for a half-open box, before local edits or
/// plants. The dyadic simplex subdivisions agree at every scale. Over each
/// aligned cube, the retained field has extrema at its eight vertices.
/// Include the entire unresolved amplitude before deciding either sign.
pub(crate) fn uniform(seed: u64, b: crate::volume_summary::CellBounds) -> Option<Material> {
    let y0 = b.min.y.saturating_sub(i64::from(DATUM));
    let y1 = b.max.y.saturating_sub(i64::from(DATUM));
    if y1 <= i64::from(FLOOR) { return Some(Material::Stone); }
    if y0 >= i64::from(ceiling()) { return Some(Material::Air); }
    if y0 < i64::from(FLOOR) || y1 > i64::from(ceiling()) { return None; }

    let lo = [b.min.x, y0, b.min.z];
    let hi = [b.max.x, y1, b.max.z];
    let side = (0..3).map(|i| lo[i].abs_diff(hi[i])).max()?;
    if !(2..=256).contains(&side)
        || lo.iter().chain(&hi).any(|v| v.unsigned_abs() > (1 << 26))
    {
        return None;
    }
    // Highlands' sculpted controls are sampled at 2^8. At most two
    // adjacent cubes per axis cover even a misaligned query.
    let k = side.next_power_of_two().ilog2().max(field::LAST);
    let step = 1i32 << k;
    let first = lo.map(|v| (v as i32) & -step);
    let last = hi.map(|v| ((v as i32 - 1) & -step) + step);
    let tail = i64::from(field::bound(k));
    cached(seed, |cache| {
        let mut solid = true;
        let mut clear = true;
        let axis = |i: usize| (first[i]..=last[i]).step_by(step as usize);
        for x in axis(0) {
            for z in axis(2) {
                for y in axis(1) {
                    let density = cache.field.partial([x, y, z], k);
                    solid &= density > tail;
                    clear &= density <= -tail;
                    if !solid && !clear { return None; }
                }
            }
        }
        if solid { Some(Material::Stone) }
        else if b.max.y <= 0 { Some(Material::Water) }
        else if b.min.y >= 0 { Some(Material::Air) }
        else { None }
    })
}

// Sorted game-space transitions between stone and empty space. Below
// FLOOR the source is rock, so every even-numbered run is solid.
fn emit(edges: &mut Vec<i32>, y: i32, solid: bool) {
    if solid != (edges.len() % 2 == 0) {
        edges.push(y + DATUM);
    }
}

// Along a dyadically aligned vertical segment, all resolved tetrahedra
// change slope only at crossings with the x and z fractional coordinates.
// Bound the full sum using those extrema plus the entire unresolved tail.
fn scan(field: &mut Sampler, x: i32, y: i32, z: i32, k: u32, edges: &mut Vec<i32>) {
    let width = 1 << k;
    if k == field::LAST {
        for h in y..y + width {
            emit(edges, h, field.partial([x, h, z], k) > 0);
        }
        return;
    }
    let mask = width - 1;
    let bound = i64::from(field::bound(k));
    let mut lo = i64::MAX;
    let mut hi = i64::MIN;
    for t in [0, x & mask, z & mask, width] {
        let d = field.partial([x, y + t, z], k);
        lo = lo.min(d);
        hi = hi.max(d);
    }
    if lo > bound || hi <= -bound {
        emit(edges, y, lo > bound);
    } else {
        scan(field, x, y, z, k - 1, edges);
        scan(field, x, y + width / 2, z, k - 1, edges);
    }
}

impl Cache {
    fn profile(&mut self, x: i32, z: i32) -> &[i32] {
        if self.columns.len() >= 32768 {
            self.columns.clear();
        }
        if self.tiles.len() >= 1024 {
            self.tiles.clear();
        }
        self.columns.entry([x, z]).or_insert_with(|| {
            let field = &mut self.field;
            let (u, v) = (x >> 10, z >> 10);
            // Same conservative broad classification as the renderer.
            // Sculpt clamps its controls to the signed corner range.
            let tags = self.tiles.entry([u, v]).or_insert_with(|| {
                let bound = field::bound(10);
                std::array::from_fn(|j| {
                    if j >= (field::earth::top()+24) as usize {return -1; }
                    let mut lo = i32::MAX;
                    let mut hi = i32::MIN;
                    for i in 0..8 {
                        let y = j as i32 - 24 + ((i >> 1) & 1);
                        let d = (field.control([u + (i & 1), y, v + (i >> 2)]) - field::TREND * y)
                            * 1024;
                        lo = lo.min(d);
                        hi = hi.max(d);
                    }
                    if lo > bound {
                        1
                    } else if hi <= -bound {
                        -1
                    } else {
                        0
                    }
                })
            });
            let mut edges = Vec::new();
            for (j, &tag) in tags.iter().take((field::earth::top()+24) as usize).enumerate() {
                let y = (j as i32 - 24) * 1024;
                let start = y.max(FLOOR);
                if tag != 0 {
                    emit(&mut edges, start, tag > 0);
                } else {
                    for h in (start..y + 1024).step_by(256) {
                        scan(field, x, h, z, 8, &mut edges);
                    }
                }
            }
            emit(&mut edges, ceiling(), false);
            edges.into_boxed_slice()
        })
    }
}

pub(crate) fn extend_edges(seed: u64, x: i64, z: i64, out: &mut Vec<i128>) {
    cached(seed, |cache| {
        out.extend(
            cache
                .profile(x as i32, z as i32)
                .iter()
                .copied()
                .map(i128::from),
        )
    });
}

pub(crate) fn stone_interval(seed: u64, x: i64, z: i64, low: i64, high: i64) -> bool {
    cached(seed, |cache| {
        let edges = cache.profile(x as i32, z as i32);
        let n = edges.partition_point(|&y| i64::from(y) <= low);
        n % 2 == 0 && edges.get(n).is_some_and(|&y| i64::from(y) > high)
    })
}

/// Highest blocking face at or below a vessel probe. Skip whole empty
/// runs between exact field transitions. An overhanging roof above the
/// probe is never a bed. Edits, grade and blocking plants remain visible.
pub fn bed_below(world: &crate::World, probe: Cell, floor: i64) -> Option<i64> {
    use crate::volume_summary::CellBounds;
    let Cell { x, y, z } = probe;
    let end = y.checked_add(1)?;
    if floor >= end { return None; }
    let x1 = x.checked_add(1)?;
    let z1 = z.checked_add(1)?;
    let mut edges = vec![i128::from(floor), i128::from(end)];
    if let Some(strip) = world.fbm_terrain()?.dirt_runway().filter(|r| r.contains_column(x,z)) {
        edges.push(i128::from(strip.top_cells()));
    } else {
        extend_edges(world.seed(), x, z, &mut edges);
    }
    if !world.edits.is_empty() {
        for c in world.edit_boundaries_in_columns([x,z], [x1,z1]) {
            edges.extend([i128::from(c.y), i128::from(c.y) + 1]);
        }
    }
    edges.retain(|&v| v >= i128::from(floor) && v <= i128::from(end));
    edges.sort_unstable();
    edges.dedup();
    for span in edges.windows(2).rev() {
        let low = span[0] as i64;
        for y in (low..span[1] as i64).rev() {
            if world.blocking_material(Cell { x, y, z }).is_blocking() {
                return Some(y + 1);
            }
            let rest = CellBounds {
                min: Cell { x, y: low, z },
                max: Cell { x: x1, y, z: z1 },
            };
            if world.highlands_flora.as_ref().is_none_or(|f| !f.may_intersect(rest)) {
                break;
            }
        }
    }
    None
}

pub fn column(seed: u64, x: i64, z: i64) -> TerrainColumn {
    let top = cached(seed, |cache| {
        *cache.profile(x as i32, z as i32).last().unwrap()
    });
    TerrainColumn {
        ground_top: top.into(),
        visible_top: top.max(0).into(),
        ground_surface: Material::Stone,
        ground_subsurface: Material::Stone,
        cover_depth: 0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{raycast_solid, vegetation::PlantVoxel, World};
    use std::sync::Arc;

    #[test]
    fn vertical_runs_match_every_native_cell_under_arch_and_at_coast() {
        let mut saw_roof = false;
        for (seed, x, z) in [
            (554, 1600 * 16, 2048 * 16),
            (554, 1600 * 16 + 23, 2048 * 16 - 31),
            (93, -1135 * 16, 546 * 16),
        ] {
            let world = World::highlands(seed);
            let mut sampler = Sampler::new(recipe(seed));
            let mut exact = Vec::new();
            for y in FLOOR..ceiling() {
                let solid = sampler.partial([x, y, z], field::LAST) > 0;
                assert_eq!(sampler.highlands_solid([x, y, z]), solid);
                emit(&mut exact, y, solid);
            }
            emit(&mut exact, ceiling(), false);
            let edges = cached(seed, |cache| cache.profile(x, z).to_vec());
            assert_eq!(edges, exact, "{seed} {x} {z}");
            let (x, z) = (i64::from(x), i64::from(z));
            let column = world.column(x, z);
            assert_eq!(
                column.ground_height_cells(),
                i64::from(*exact.last().unwrap())
            );
            for (i, &h) in edges.iter().enumerate() {
                let c = Cell { x, y: h.into(), z };
                assert_eq!(world.material(c), column.material(c.y));
                assert_eq!(world.blocking_material(c).is_blocking(), i % 2 == 1);
                if i % 2 == 1 {
                    saw_roof = true;
                    let below = Cell { y: c.y - 1, ..c };
                    let hit = raycast_solid(&world, below.center_m(), [0., 1., 0.], 1.).unwrap();
                    assert_eq!(hit.cell, c);
                    assert!(!stone_interval(seed, x, z, c.y - 1, c.y));
                }
            }
        }
        assert!(saw_roof);
    }

    #[test]
    fn highlands_box_proofs_match_points_across_shore_arch_and_edits() {
        use crate::{volume::Volume, volume_summary::CellBounds};
        for (seed, x, z, y) in [
            (93, -1135 * 16, 546 * 16, 0),
            (554, 25600, 32768, column(554, 25600, 32768).ground_top),
            (44, 53204, -94419, 3186),
            (8, 0, -5500 * 16, i64::from(ceiling() + DATUM) + 20),
        ] {
            let mut world = World::highlands(seed);
            let b = CellBounds {
                min: Cell { x: x - 5, y: y - 7, z: z - 9 },
                max: Cell { x: x + 11, y: y + 9, z: z + 7 },
            };
            if seed == 8 { assert_eq!(world.uniform(b), Some(Material::Air)); }
            let verify = |w: &World| {
                let mut visited = 0;
                w.boxes(b, &mut |region, m| {
                    for x in region.min.x..region.max.x {
                        for z in region.min.z..region.max.z {
                            for y in region.min.y..region.max.y {
                                assert_eq!(w.material(Cell { x, y, z }), m);
                                visited += 1;
                            }
                        }
                    }
                });
                assert_eq!(visited, 4096);
            };
            verify(&world);
            let c = Cell { x, y, z };
            world.set(c, Material::Wood);
            world.set_fluid_occupancy([(Cell { x: x + 1, ..c }, true)]);
            assert_eq!(world.uniform(b), None);
            verify(&world);
        }
    }

    #[test]
    fn excavation_and_fluid_overrides_survive_snapshot_changes() {
        let mut world = World::highlands(554);
        let c = Cell {
            x: 25600,
            y: world.column(25600, 32768).ground_height_cells() - 1,
            z: 32768,
        };
        let pristine = world.clone();
        assert_eq!(world.material(c), Material::Stone);
        world.set(c, Material::Air);
        assert!(world.has_cell_override(c));
        assert_eq!(world.blocking_material(c), Material::Air);
        world.set_fluid_occupancy([(c, true)]);
        assert!(world.contains_water(c));
        assert_eq!(world.column(c.x, c.z).material(c.y), Material::Water);
        world.set(c, Material::Wood);
        assert_eq!(world.material(c), Material::Wood);
        assert!(!world.contains_water(c));
        assert_eq!(pristine.material(c), Material::Stone);
        assert!(!pristine.has_cell_override(c));
    }

    #[test]
    fn native_ocean_uses_game_datum_and_respects_dry_tombstones() {
        use crate::procedural_water::{TileGeometry, TileKey};
        let mut world = World::highlands(93);
        let c = Cell {
            x: -1135 * 16,
            y: -1,
            z: 546 * 16,
        };
        assert!(world.contains_water(c));
        assert_eq!(world.column(c.x, c.z).water_top(-2), Some(0));
        world.set_fluid_occupancy([(c, false)]);
        assert!(world.has_cell_override(c));
        assert_eq!(world.column(c.x, c.z).water_top(-2), Some(-1));
        let tile = TileGeometry::sample(&world, TileKey::containing(c)).unwrap();
        assert_eq!(tile.initially_wet(c), Some(false));
        assert_eq!(tile.initially_wet(Cell { y: -2, ..c }), Some(true));
        assert_eq!(tile.source_head_m, Some(0.));
        assert!(tile.reaches.is_empty());
    }

    #[test]
    fn atlas_flora_participates_in_collision_and_edits() {
        #[derive(Debug)]
        struct Plant(Cell);
        impl HighlandsFlora for Plant {
            fn voxel(&self, cell: Cell) -> Option<PlantVoxel> {
                (cell == self.0).then_some(PlantVoxel {
                    cell,
                    material: Material::Wood,
                    color: [1.; 3],
                })
            }
        }
        let bare = World::highlands(554);
        let c = Cell {
            x: 0,
            y: bare.column(0, 0).height_cells(),
            z: 0,
        };
        let mut world = bare.clone().with_highlands_flora(Arc::new(Plant(c)));
        assert!(!world.shares_source_lineage(&bare));
        assert!(!world.matches_edit_source(&bare.edit_cursor()));
        assert_eq!(world.material(c), Material::Wood);
        assert_eq!(world.blocking_material(c), Material::Wood);
        world.set(c, Material::Air);
        assert_eq!(world.material(c), Material::Air);
        assert_eq!(world.vegetation_voxel(c).map(|v| v.material), None);
    }
}
