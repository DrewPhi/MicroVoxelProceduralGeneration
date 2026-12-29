//! Re-evaluate a finite overburden above an excavated horizontal section.
//! A truncated search never authorizes failure. Ordinary connectivity still
//! runs for every edit, including unbounded terrain and wide foundations.
use super::*;
use crate::mechanics::{density, weakest};

impl World {
    pub(super) fn failed_section(
        &self,
        seed: Cell,
        search: &mut SupportSearch,
        examined: &mut HashSet<Cell>,
    ) -> Option<Vec<Cell>> {
        let floor = seed.y.checked_add(1)?;
        let start = search
            .column(self, seed.x, seed.z)
            .iter()
            .find(|s| s.bottom == floor)
            .copied()?;
        let mut seen = HashSet::from([start]);
        let mut cap = vec![start];
        let mut feet = Vec::new();
        let mut count = 0usize;
        let mut head = 0;
        while head < cap.len() {
            let s = cap[head];
            head += 1;
            let bottom = s.bottom.max(floor);
            if s.bottom == floor {
                examined.insert(Cell {
                    x: s.x,
                    y: seed.y,
                    z: s.z,
                });
            }
            // A fixed site *in* the cap carries its own reaction. A solve
            // using only feet on the cut plane would invent a bending load.
            if (Span { bottom, ..s }).rooted(self) {
                return None;
            }
            if s.bottom < floor {
                let foot = Cell { x: s.x, y: seed.y, z: s.z };
                feet.push((foot, self.edits.get(&foot).copied().unwrap_or_else(|| {
                    self.column(s.x, s.z).material_without_fluid(seed.y)
                })));
                if feet.len() > 512 {
                    return None;
                }
            }
            let height = usize::try_from(s.top.checked_sub(bottom)?.checked_add(1)?).ok()?;
            count = count.checked_add(height)?;
            if count > 4_194_304 || seen.len() > 65_536 {
                return None;
            }
            for (x, z) in sides(s.x, s.z) {
                for next in overlapping(search.column(self, x, z), bottom, s.top) {
                    if seen.insert(next) {
                        cap.push(next);
                    }
                }
            }
        }
        if feet.is_empty() {
            // No span crossed the clipping plane. This was an exact flood
            // of the entire component. Reuse it before any more edits, but
            // let connectivity still check live module bearings.
            search.unloaded.insert(start, seen);
            return None;
        }
        // A planted support outside the terrain graph can carry the load.
        // Never cut through an unaccounted footing.
        if self.vegetation_enabled() || self.highlands_flora.is_some() {
            let mut modules = HashMap::new();
            for span in &seen {
                let below = Cell {
                    x: span.x,
                    y: span.bottom.max(floor) - 1,
                    z: span.z,
                };
                if span.bottom >= floor
                    && self.visit_module_footings(below, &mut modules, &|_, _| false, |_| true)
                {
                    return None;
                }
            }
        }
        // Only complete, loaded sections need a mass integral. Preserve BFS
        // order for moments and sum density in native units before scaling.
        let edge = crate::voxel_size();
        let mut weight = [0.; 3];
        for s in cap {
            let span = Span { bottom: s.bottom.max(floor), ..s };
            let mut mass = 0.;
            span.materials(self, &search.edit_tiles, |low, high, material| {
                mass += (high - low + 1) as f64 * density(material);
            });
            mass *= edge.powi(3);
            weight[0] += mass;
            weight[1] += mass * (s.x - seed.x) as f64 * edge;
            weight[2] += mass * (s.z - seed.z) as f64 * edge;
        }
        feet.sort_unstable_by_key(|f| f.0);
        let mut broken = Vec::new();
        while let Some(&(base, _)) = feet.first() {
            let com = [
                weight[1] / weight[0] - (base.x - seed.x) as f64 * edge,
                weight[2] / weight[0] - (base.z - seed.z) as f64 * edge,
            ];
            let Some(i) = weakest(weight[0], com, &feet) else {
                break;
            };
            broken.push(feet.remove(i).0);
        }
        Some(broken)
    }

    /// Worker entry point. An overloaded joint becomes an occupied chip, so
    /// releasing a slab never discards the mass of its original support.
    pub fn excavate_loaded(
        &mut self,
        changed: &[Cell],
    ) -> (Vec<TerrainPiece>, Vec<DetachedVoxelBody>) {
        self.excavate_loaded_cached(changed, &mut SupportCache::default())
    }

    pub fn excavate_loaded_cached(
        &mut self,
        changed: &[Cell],
        cache: &mut SupportCache,
    ) -> (Vec<TerrainPiece>, Vec<DetachedVoxelBody>) {
        let (mut pieces, mut plants) = self.excavate_bearings(changed, cache);
        if self.resolve_beam_cuts(changed, &mut pieces, &mut plants) {
            cache.fractured_under_load = true;
        }
        (pieces, plants)
    }

    fn excavate_bearings(
        &mut self,
        changed: &[Cell],
        cache: &mut SupportCache,
    ) -> (Vec<TerrainPiece>, Vec<DetachedVoxelBody>) {
        let mut candidates = changed.to_vec();
        candidates.sort_unstable_by_key(|c| (c.y, c.x, c.z));
        candidates.dedup();
        let mut rocks = Vec::new();
        let mut plants = Vec::new();
        let mut dirty = candidates.clone();
        let mut search = cache.checkout(self);
        search.prepare_tiles(self, &candidates);
        // Disjoint caps at the same level share no loaded columns. Settle
        // each failing horizon before considering the next one. A lower
        // break may invalidate both the support map and the whole upper cap.
        for layer in candidates.chunk_by(|a, b| a.y == b.y) {
            let mut broken = Vec::new();
            let mut tried = HashSet::new();
            for &seed in layer {
                if tried.contains(&seed) || self.edits.get(&seed) != Some(&Material::Air) {
                    continue;
                }
                if !search
                    .column(self, seed.x, seed.z)
                    .iter()
                    .any(|s| s.bottom.checked_sub(1) == Some(seed.y))
                {
                    continue;
                }
                // Allow the working set of one complete 65,536-column
                // cap. The smaller cache budget still controls retention.
                if search.columns.len() > 65_536 || search.edit_tiles.len() > 1024
                    || search.allocated_runs > 262_144 || search.allocated_spans > 262_144
                {
                    search = SupportSearch::default();
                }
                if let Some(failures) = self.failed_section(seed, &mut search, &mut tried) {
                    broken.extend(failures);
                }
            }
            if broken.is_empty() {
                continue;
            }
            let chips = broken
                .iter()
                .map(|&p| TerrainPiece {
                    runs: vec![(p, p.y, self.column(p.x, p.z).material_without_fluid(p.y))],
                    count: 1,
                })
                .collect::<Vec<_>>();
            self.set_batch(broken.iter().map(|&p| (p, Material::Air)));
            cache.fractured_under_load = true;
            search.invalidate_columns(&broken);
            dirty.extend(broken);
            let (parts, foliage) =
                self.detach_scanned(&dirty, std::mem::take(&mut search), Some(cache));
            rocks.extend(parts);
            rocks.extend(chips);
            plants.extend(foliage);
            dirty.clear();
        }
        if !dirty.is_empty() {
            return self.detach_scanned(&dirty, search, Some(cache));
        }
        (rocks, plants)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn slab(wide: bool) -> (World, Cell) {
        let mut w = World::new(7);
        let cut = Cell {
            x: 240,
            y: 500,
            z: 260,
        };
        let ground = w.column(cut.x, cut.z).ground_height_cells();
        for x in if wide { vec![0, 48] } else { vec![0] } {
            w.set_batch((ground - 32..=cut.y).map(|y| {
                (
                    Cell {
                        x: cut.x + x,
                        y,
                        ..cut
                    },
                    Material::Stone,
                )
            }));
        }
        w.set_batch((0..=48).flat_map(|x| {
            (1..=8).flat_map(move |y| {
                (-4..=4).map(move |z| {
                    (
                        Cell {
                            x: cut.x + x,
                            y: cut.y + y,
                            z: cut.z + z,
                        },
                        Material::Stone,
                    )
                })
            })
        }));
        let cut = Cell {
            x: cut.x + 24,
            ..cut
        };
        w.set(cut, Material::Stone);
        w.set(cut, Material::Air);
        (w, cut)
    }

    #[test]
    fn a_fixed_site_above_the_cut_carries_the_cap_until_excavated() {
        let p = |x, y, z| Cell { x, y, z };
        let pin = p(48, 8, 0);
        let foot = p(0, 0, 0);
        let post = p(1, 0, 0);
        let cut = p(24, 0, 0);
        let mut world = World::empty(7).with_anchors([p(0, -1, 0), p(1, -1, 0), pin]).unwrap();
        let slab = (0..=48).flat_map(|x| {
            (1..=8).flat_map(move |y| (-4..=4).map(move |z| (p(x, y, z), Material::Stone)))
        });
        world.set_batch(slab.chain([
            (p(0, -1, 0), Material::Stone),
            (p(1, -1, 0), Material::Stone),
            (foot, Material::Wood),
            (post, Material::Wood),
            (cut, Material::Stone),
        ]));
        world.set(cut, Material::Air);
        let mut cache = SupportCache::default();
        assert!(world.excavate_loaded_cached(&[cut], &mut cache).0.is_empty());
        assert!(!cache.fractured_under_load());
        assert_eq!(world.material(foot), Material::Wood);
        world.set_batch([(pin, Material::Air), (post, Material::Air)]);
        let (parts, _) = world.excavate_loaded_cached(&[pin, post], &mut cache);
        assert!(cache.fractured_under_load());
        assert_eq!(parts.iter().map(TerrainPiece::len).sum::<usize>(), 49 * 8 * 9);
        assert_eq!(world.material(foot), Material::Air);
        assert!(world.excavate_loaded_cached(&[pin, post], &mut cache).0.is_empty());
        assert!(!cache.fractured_under_load());
    }

    #[test]
    fn bending_releases_overhang_but_balanced_span_survives() {
        let (mut w, c) = slab(false);
        let (parts, _) = w.excavate_loaded(&[c]);
        assert_eq!(parts.len(), 2);
        assert_eq!(
            parts.iter().map(TerrainPiece::len).sum::<usize>(),
            49 * 8 * 9 + 1
        );
        assert_eq!(parts[0].runs.len(), 49 * 9);
        assert!(parts
            .iter()
            .flat_map(|p| p.cells())
            .all(|v| w.material(v.cell) == Material::Air));
        let (mut w, c) = slab(true);
        assert!(w.excavate_loaded(&[c]).0.is_empty());
    }

    #[test]
    fn same_level_disjoint_overhangs_fail_together_in_either_input_order() {
        let (mut w, c) = slab(false);
        let shift = |p: Cell| Cell { z: p.z + 20, ..p };
        let other = w
            .terrain_edits()
            .map(|(p, m)| (shift(p), m))
            .collect::<Vec<_>>();
        w.set_batch(other);
        let d = shift(c);
        // Setting an already empty cell is a no-op. Excavate the second
        // prop as well so both seeds have a real removal in the edit map.
        w.set(d, Material::Stone);
        w.set(d, Material::Air);
        let mut copy = w.clone();
        let (parts, _) = w.excavate_loaded(&[c, d]);
        let (reverse, _) = copy.excavate_loaded(&[d, c]);
        assert_eq!(parts.len(), 4);
        assert_eq!(
            parts.iter().map(TerrainPiece::len).sum::<usize>(),
            2 * (49 * 8 * 9 + 1)
        );
        assert!(parts
            .iter()
            .map(TerrainPiece::runs)
            .eq(reverse.iter().map(TerrainPiece::runs)));
        assert!(w.terrain_edits().eq(copy.terrain_edits()));
    }

    #[test]
    fn every_loaded_horizon_survives_worker_cache_rollover() {
        let (mut w, c) = slab(false);
        let template = w.terrain_edits().collect::<Vec<_>>();
        // Nine at the first height, one higher. Previously only the first
        // eight load paths were considered even after the worker drained.
        let mut cuts = vec![c];
        for i in 1..10 {
            let shift = |p: Cell| Cell {
                z: p.z + i * 20,
                y: p.y + if i == 9 { 2 } else { 0 },
                ..p
            };
            w.set_batch(template.iter().map(|&(p, m)| (shift(p), m)));
            let seed = shift(c);
            w.set(seed, Material::Stone);
            w.set(seed, Material::Air);
            cuts.push(seed);
        }
        cuts.reverse();
        let (rocks, _) = w.excavate_loaded(&cuts);
        assert_eq!(rocks.len(), 20);
        assert_eq!(
            rocks.iter().map(TerrainPiece::len).sum::<usize>(),
            10 * (49 * 8 * 9 + 1)
        );
        assert!(w.excavate_loaded(&cuts).0.is_empty());
    }

    #[test]
    fn distant_cut_rebases_but_replacement_and_overlap_retry() {
        let (mut source, c) = slab(false);
        let foot = Cell { x: c.x - 24, ..c };
        source.set(foot, Material::Air);
        let mut finished = source.clone();
        let mut cache = SupportCache::default();
        let (pieces, _) = finished.excavate_loaded_cached(&[foot], &mut cache);
        assert!(!cache.fractured_under_load());
        assert_eq!(pieces.len(), 1);
        let mut live = source.clone();
        let far = Cell {
            x: 900,
            y: -100,
            z: 300,
        };
        live.set(far, Material::Air);
        assert!(live.publish_support_result(&source, finished.clone()));
        assert_eq!(live.material(far), Material::Air);
        assert_eq!(live.material(pieces[0].pivot()), Material::Air);
        for (p, m) in [(foot, Material::Stone), (pieces[0].pivot(), Material::Air)] {
            let mut conflict = source.clone();
            conflict.set(p, m);
            assert!(!conflict.publish_support_result(&source, finished.clone()));
        }
    }
}
