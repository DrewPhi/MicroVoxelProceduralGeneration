//! Bounded, lazily populated exact native-cell cache. Cache a 4×4×4
//! neighbourhood under each tag to reduce conflict misses on coherent
//! sweep queries. Unobserved cells must never be assumed empty.
use frontier_world::{Cell, Material, World};

#[derive(Clone, Copy)]
struct Page {
    origin: [i64; 3],
    known: u64,
    values: [Material; 64],
}
impl Page {
    const EMPTY: Self = Self {
        origin: [0; 3],
        known: 0,
        values: [Material::Air; 64],
    };
}

impl Page {
    #[inline]
    fn sample(
        &mut self,
        cell: Cell,
        origin: [i64; 3],
        load: impl FnOnce() -> Material,
    ) -> Material {
        if self.origin != origin {
            self.known = 0;
            self.origin = origin;
        }
        let bit = ((cell.x & 3) + 4 * (cell.z & 3) + 16 * (cell.y & 3)) as usize;
        if self.known & (1 << bit) == 0 {
            self.values[bit] = load();
            self.known |= 1 << bit;
        }
        self.values[bit]
    }
}

// Long airborne trajectories repeatedly cross the same small collection
// of bed cells. A second way avoids thrashing between spatially separated
// streams. 8192 pages use less space than 32768 full 64-bit cell tags.
#[derive(Default)]
pub(crate) struct BedPages {
    sets: Vec<[Page; 2]>,
    evict: Vec<u8>,
}
impl BedPages {
    pub fn clear(&mut self) {
        for pair in &mut self.sets {
            for page in pair {
                page.known = 0;
            }
        }
    }
    pub(crate) fn invalidate(&mut self, cell: Cell) {
        if self.sets.is_empty() {
            return;
        }
        let (origin, index) = Self::location(cell);
        for page in &mut self.sets[index] {
            if page.origin == origin {
                page.known = 0;
            }
        }
    }

    fn location(cell: Cell) -> ([i64; 3], usize) {
        let origin = [cell.x >> 2, cell.y >> 2, cell.z >> 2];
        let key = (origin[0] as u64).wrapping_mul(0x9e37_79b9_7f4a_7c15)
            ^ (origin[1] as u64).wrapping_mul(0xc2b2_ae3d_27d4_eb4f)
            ^ (origin[2] as u64).wrapping_mul(0x1656_67b1_9e37_79f9);
        (origin, (key >> 52) as usize)
    }

    #[cfg(test)]
    pub fn sample(&mut self, world: &World, cell: Cell) -> Material {
        self.sample_with(cell, || world.material(cell))
    }

    #[inline]
    pub fn sample_with(&mut self, cell: Cell, load: impl FnOnce() -> Material) -> Material {
        const N: usize = 4096;
        if self.sets.is_empty() {
            self.sets.resize(N, [Page::EMPTY; 2]);
            self.evict.resize(N, 0);
        }
        let (origin, index) = Self::location(cell);
        let ways = &mut self.sets[index];
        let way = if ways[0].origin == origin {
            0
        } else if ways[1].origin == origin {
            1
        } else {
            usize::from(self.evict[index])
        };
        self.evict[index] = 1 - way as u8;
        ways[way].sample(cell, origin, load)
    }
}

#[derive(Default)]
pub(crate) struct CollisionCache {
    pages: Vec<Page>,
    source: Option<World>,
}

impl CollisionCache {
    pub fn begin<'a>(&'a mut self, world: &'a World) -> impl FnMut(Cell) -> Option<Material> + 'a {
        if self.source.as_ref().is_none_or(|old| {
            old.revision() != world.revision() || !world.shares_terrain_source_lineage(old)
        }) {
            self.pages.resize(16 * 16 * 8, Page::EMPTY);
            for page in &mut self.pages {
                page.known = 0;
            }
            self.source = Some(world.clone());
        }
        move |cell| {
            let c = [cell.x, cell.y, cell.z];
            let origin = c.map(|v| v >> 2);
            let index = (origin[0] & 15) + 16 * (origin[2] & 15) + 256 * (origin[1] & 7);
            let m =
                self.pages[index as usize].sample(cell, origin, || world.blocking_material(cell));
            m.is_blocking().then_some(m)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn wet_and_dry_cells_never_alias_across_pages_or_edits() {
        let mut cache = BedPages::default();
        let mut w = World::new(19);
        let point = |i: i64| Cell {
            x: -1 - i * 7,
            y: 1200 + i % 4,
            z: -7 + i % 193,
        };
        w.set_batch((0..24000).step_by(13).map(|i| (point(i), Material::Water)));
        for i in (0..24000).chain((0..24000).rev()) {
            assert_eq!(cache.sample(&w, point(i)), w.material(point(i)));
        }
        w.set(point(0), Material::Stone);
        cache.invalidate(point(0));
        assert_eq!(cache.sample(&w, point(0)), Material::Stone);
        w.set(point(0), Material::Air);
        cache.clear();
        assert_eq!(cache.sample(&w, point(0)), Material::Air);
    }

    #[test]
    fn negative_coordinates_tag_conflicts_edits_and_new_worlds() {
        let mut cache = CollisionCache::default();
        let mut a = World::new(7);
        let mut b = World::new(19);
        let p = Cell {
            x: -65,
            y: 2003,
            z: -81,
        };
        let q = Cell { x: -1, ..p };
        a.set(p, Material::Stone);
        b.set(q, Material::Wood);
        for w in [&a, &b, &a] {
            let mut get = cache.begin(w);
            for x in [p, q, p, q, Cell { y: p.y - 1, ..p }] {
                let m = w.blocking_material(x);
                assert_eq!(get(x), m.is_blocking().then_some(m));
            }
        }
        a.set(p, Material::Air);
        assert_eq!(cache.begin(&a)(p), None);
    }
}
