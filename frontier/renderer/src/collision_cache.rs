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
            let page = &mut self.pages[index as usize];
            if page.origin != origin {
                page.known = 0;
                page.origin = origin;
            }
            let bit = ((cell.x & 3) + 4 * (cell.z & 3) + 16 * (cell.y & 3)) as usize;
            if page.known & (1 << bit) == 0 {
                page.values[bit] = world.blocking_material(cell);
                page.known |= 1 << bit;
            }
            let m = page.values[bit];
            m.is_blocking().then_some(m)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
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
