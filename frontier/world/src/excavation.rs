//! Dense cuts read a frozen scene. The cache below is local to one operation.
//! It only accelerates source queries. Neither a page nor a sample is allowed
//! to outlive the edits that determined its answer.
use crate::{highlands, Cell, CutMask, Material, World};

#[derive(Clone, Copy)]
struct Page {
    origin: Cell,
    stone: [u64; 8],
    flora: [u64; 8],
    edited: bool,
}

impl Page {
    fn load(world: &World, origin: Cell) -> Option<Self> {
        let hi = Cell {
            x: origin.x.checked_add(8)?,
            y: origin.y.checked_add(8)?,
            z: origin.z.checked_add(8)?,
        };
        if let Some(strip) = world.fbm_terrain().and_then(|t| t.dirt_runway()) {
            if strip.contains_column(origin.x, origin.z)
                && strip.contains_column(hi.x - 1, hi.z - 1)
            {
                // A grade replaces all unedited rock, air and flora. Avoid
                // building either procedural page under a construction pad.
                return Some(Self {
                    origin,
                    stone: [0; 8],
                    flora: [0; 8],
                    edited: world.edits.may_intersect(origin, hi),
                });
            }
        }
        let stone = highlands::rock_page(world.seed(), origin)?;
        let flora = match &world.highlands_flora {
            Some(f) if stone != [u64::MAX; 8] => f.excavation_candidates(origin, stone),
            _ => [0; 8],
        };
        Some(Self {
            origin,
            stone,
            flora,
            edited: world.edits.may_intersect(origin, hi),
        })
    }
}

const SLOTS: usize = 2048;
type Sample = (Material, Option<[f32; 3]>);

fn scalar(world: &World, c: Cell) -> Sample {
    if let Some(&m) = world.edits.get(&c) {
        return (m, None);
    }
    let source = world.source(c);
    if source == Material::Air || (source == Material::Water && world.highlands_flora.is_some()) {
        if let Some(v) = world.vegetation_voxel(c) {
            return (v.material, Some(v.color));
        }
    }
    (source, None)
}

fn sample(world: &World, pages: &mut [Option<Page>], c: Cell) -> Sample {
    if pages.is_empty() {
        return scalar(world, c);
    }
    let origin = Cell {
        x: c.x & !7,
        y: c.y & !7,
        z: c.z & !7,
    };
    // A 1-D cut can visit arbitrarily many pages. Limit scratch space and
    // compare full coordinates on every lookup, including negative pages.
    let index = ((origin.x >> 3)
        .wrapping_mul(73)
        .wrapping_add((origin.y >> 3).wrapping_mul(11))
        .wrapping_add((origin.z >> 3).wrapping_mul(563))) as usize
        & (pages.len() - 1);
    let slot = &mut pages[index];
    if slot.as_ref().is_none_or(|p| p.origin != origin) {
        *slot = Page::load(world, origin);
    }
    let Some(page) = slot else {
        return scalar(world, c);
    };
    if page.edited {
        if let Some(&m) = world.edits.get(&c) {
            return (m, None);
        }
    }
    if let Some(r) = world
        .fbm_terrain()
        .and_then(|t| t.dirt_runway())
        .filter(|r| r.contains_column(c.x, c.z))
    {
        return (r.grade(c), None);
    }
    let z = (c.z & 7) as usize;
    let bit = 1_u64 << ((c.x & 7) + 8 * (c.y & 7));
    if page.stone[z] & bit != 0 {
        return (Material::Stone, None);
    }
    if page.flora[z] & bit != 0 {
        if let Some(v) = world
            .highlands_flora
            .as_ref()
            .and_then(|f| f.voxel_in_world(c, world))
        {
            return (v.material, Some(v.color));
        }
    }
    (
        if c.y < 0 {
            Material::Water
        } else {
            Material::Air
        },
        None,
    )
}

impl World {
    fn excavation_pages(&self, count: usize) -> Vec<Option<Page>> {
        if count < 512
            || !self.is_highlands()
            || self.vegetation_enabled()
            || self.topology_base.is_some()
            || !self.rock_formations.is_empty()
        {
            return Vec::new();
        }
        // Few pages are live for small previews. Bound power-of-two sizing
        // before rounding so even an untrusted size hint cannot overflow.
        vec![None; (count / 32).min(SLOTS).next_power_of_two()]
    }

    /// A short-lived, immutable material_without_fluid sampler for box tools.
    pub(crate) fn sample_region(&self, count: usize) -> impl FnMut(Cell) -> Material + '_ {
        let mut pages = self.excavation_pages(count);
        move |c| sample(self, &mut pages, c).0
    }

    /// Above a completely graded pad no generated material (including
    /// foliage) can be present. Only stored point edits can own matter.
    /// Visit these in Cell order instead of probing a mostly empty sphere.
    /// None means the proof or the work budget failed, with no side effects.
    pub fn excavate_graded_ball(
        &mut self,
        center: Cell,
        squared: i64,
        mut observe: impl FnMut(Cell, Material),
    ) -> Option<Vec<Cell>> {
        if squared < 0
            || !self.is_highlands()
            || self.vegetation_enabled()
            || self.topology_base.is_some()
            || !self.rock_formations.is_empty()
        {
            return None;
        }
        let r = squared.isqrt();
        let pad = self.fbm_terrain()?.dirt_runway()?;
        let lo = Cell {
            x: center.x.checked_sub(r)?,
            y: center.y.checked_sub(r)?,
            z: center.z.checked_sub(r)?,
        };
        let hi = Cell {
            x: center.x.checked_add(r)?,
            y: center.y.checked_add(r)?,
            z: center.z.checked_add(r)?,
        };
        if lo.y < pad.top_cells()
            || !pad.contains_column(lo.x, lo.z)
            || !pad.contains_column(hi.x, hi.z)
        {
            return None;
        }
        let mut candidates = Vec::new();
        let mut work = 1usize << 20;
        for leaf in self.edits.leaves() {
            if leaf.first()?.0 > hi {
                break;
            }
            if leaf.last()?.0 < lo {
                continue;
            }
            work = work.checked_sub(leaf.len())?;
            for &(c, m) in leaf {
                if c < lo
                    || c > hi
                    || !(lo.y..=hi.y).contains(&c.y)
                    || !(lo.z..=hi.z).contains(&c.z)
                    || matches!(m, Material::Water | Material::Air)
                {
                    continue;
                }
                let d = [c.x - center.x, c.y - center.y, c.z - center.z];
                if d.into_iter().map(|v| v * v).sum::<i64>() <= squared {
                    // Mixed nonblocking edits use the general sampler.
                    if !m.is_blocking() || candidates.len() >= 131072 {
                        return None;
                    }
                    candidates.push((c, m));
                }
            }
        }
        let mut hits = Vec::with_capacity(candidates.len());
        for (c, m) in candidates {
            observe(c, m);
            hits.push(c);
        }
        if !hits.is_empty() {
            self.record_terrain_writes(hits.clone());
            std::sync::Arc::make_mut(&mut self.edits).clear_placed_solids(&mut hits, false);
            self.bump_revision();
        }
        Some(hits)
    }

    /// Excavate a dense region in one revision. Observe the original material
    /// and optional plant pigment before any writes. As with `excavate_batch`,
    /// input order and repeated samples are preserved. Supply unique addresses
    /// for mass accounting. Fluid is never transferred into solid debris.
    pub fn excavate_dense(
        &mut self,
        cells: impl IntoIterator<Item = Cell>,
        observe: impl FnMut(Cell, Material, Option<[f32; 3]>),
    ) -> Vec<Cell> {
        self.excavate_indexed(cells, observe).0
    }

    /// Return the temporary exact membership index too, when dense enough.
    /// This lets physics wake nearby fragments without scanning every cut.
    pub fn excavate_indexed(
        &mut self,
        cells: impl IntoIterator<Item = Cell>,
        mut observe: impl FnMut(Cell, Material, Option<[f32; 3]>),
    ) -> (Vec<Cell>, Option<CutMask>) {
        let mut pages = self.excavation_pages(usize::MAX);
        let hits: Vec<_> = cells
            .into_iter()
            .filter(|&c| {
                let (material, color) = sample(self, &mut pages, c);
                if matches!(material, Material::Air | Material::Water) {
                    return false;
                }
                observe(c, material, color);
                true
            })
            .collect();
        let mask = CutMask::new(&hits);
        if let Some(index) = &mask {
            let sorted = index.sorted();
            let entries: Vec<_> = sorted.iter().map(|&c| (c, Material::Air)).collect();
            self.record_terrain_writes(sorted);
            std::sync::Arc::make_mut(&mut self.edits).extend_sorted(&entries);
            self.bump_revision();
        } else {
            self.commit_excavation(&hits);
        }
        (hits, mask)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn graded_air_only_skips_certified_empty_generated_cells() {
        let strip = crate::DirtRunway::new([-112, 32], 6, false);
        let mut w = World::from_fbm_terrain(
            World::highlands(13)
                .fbm_terrain()
                .unwrap()
                .clone()
                .with_dirt_runway(strip),
        );
        let origin = Cell {
            x: -112,
            y: 106,
            z: 32,
        };
        let at = |x| Cell {
            x: origin.x + x,
            ..origin
        };
        w.replay_terrain_edits([
            (at(-101), Material::Stone),
            (at(-100), Material::Wood),
            (at(0), Material::Air),
            (at(14), Material::Water),
            (at(100), Material::Sand),
            (at(101), Material::Stone),
        ]);
        let before = w.revision();
        assert!(w
            .excavate_graded_ball(origin, 101 * 101, |_, _| panic!())
            .is_none());
        assert_eq!(w.revision(), before);
        let mut seen = vec![];
        let hits = w
            .excavate_graded_ball(origin, 100 * 100, |c, m| seen.push((c, m)))
            .unwrap();
        assert_eq!(
            seen,
            [(at(-100), Material::Wood), (at(100), Material::Sand)]
        );
        assert_eq!(hits, [at(-100), at(100)]);
        assert_eq!(w.material(at(14)), Material::Water);
        assert_eq!(w.material(at(101)), Material::Stone);
        assert_eq!(w.material(at(-100)), Material::Air);
        w.set(at(0), Material::Leaf);
        assert!(w
            .excavate_graded_ball(origin, 10000, |_, _| panic!())
            .is_none());
        assert_eq!(w.material(at(0)), Material::Leaf);
    }

    #[test]
    fn scalar_and_paged_excavation_agree_at_runway_edges_and_in_an_empty_world() {
        let strip = crate::DirtRunway::new([-72, 3], 65, false);
        let runway = World::from_fbm_terrain(
            World::highlands(33)
                .fbm_terrain()
                .unwrap()
                .clone()
                .with_dirt_runway(strip),
        );
        let [x, z] = strip.native_bounds().0;
        for mut w in [World::empty(33), World::highlands(33), runway] {
            let c = Cell { x, y: 65, z };
            let d = Cell { x: x - 2, ..c };
            let water = Cell { y: 63, ..d };
            w.replay_terrain_edits([
                (c, Material::Wood),
                (d, Material::Air),
                (water, Material::Water),
            ]);
            let mut cells = vec![c, d, c, water];
            for dx in -8..8 {
                for dz in -8..8 {
                    for y in 56..72 {
                        cells.push(Cell {
                            x: x + dx,
                            y,
                            z: z + dz,
                        });
                    }
                }
            }
            // Stale pages with matching low bits must never be reused.
            cells.extend([
                Cell {
                    x: x + 8 * SLOTS as i64,
                    ..c
                },
                c,
            ]);
            let mut control = w.clone();
            let mut samples = Vec::new();
            let hits = w.excavate_dense(cells.iter().copied(), |p, m, _| {
                assert_eq!(control.material_without_fluid(p), m);
                samples.push(p);
            });
            assert_eq!(samples, hits);
            assert_eq!(control.excavate_batch(cells), hits);
            assert!(control.terrain_edits().eq(w.terrain_edits()));
            assert!(control.fluid_edits().eq(w.fluid_edits()));
        }
    }
}
