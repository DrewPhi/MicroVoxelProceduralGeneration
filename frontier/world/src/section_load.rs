//! Re-evaluate a finite overburden above an excavated horizontal section.
//! A truncated search never authorizes failure. Ordinary connectivity still
//! runs for every edit, including unbounded terrain and wide foundations.
use super::*;
use crate::mechanics::{density, weakest};

impl World {
    fn failed_section(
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
        let mut queue = VecDeque::from([start]);
        let mut feet = Vec::new();
        let mut weight = [0.; 3];
        let edge = crate::voxel_size();
        let mut count = 0usize;
        while let Some(s) = queue.pop_front() {
            let bottom = s.bottom.max(floor);
            if s.bottom == floor {
                examined.insert(Cell {
                    x: s.x,
                    y: seed.y,
                    z: s.z,
                });
            }
            let material_at = s.materials(self);
            if s.bottom < floor {
                feet.push((
                    Cell {
                        x: s.x,
                        y: seed.y,
                        z: s.z,
                    },
                    material_at(seed.y),
                ));
                if feet.len() > 512 {
                    return None;
                }
            }
            let height = usize::try_from(s.top.checked_sub(bottom)?.checked_add(1)?).ok()?;
            count = count.checked_add(height)?;
            if count > 4_194_304 || seen.len() > 65_536 {
                return None;
            }
            let mass = (bottom..=s.top)
                .map(|y| density(material_at(y)))
                .sum::<f64>()
                * edge.powi(3);
            weight[0] += mass;
            weight[1] += mass * (s.x - seed.x) as f64 * edge;
            weight[2] += mass * (s.z - seed.z) as f64 * edge;
            for (x, z) in sides(s.x, s.z) {
                for &next in search.column(self, x, z) {
                    if next.top >= bottom && next.bottom <= s.top && seen.insert(next) {
                        queue.push_back(next);
                    }
                }
            }
        }
        if feet.is_empty() {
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
        self.resolve_beam_cuts(changed, &mut pieces, &mut plants);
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
        let mut searches = 0;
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
                if searches == 8 {
                    // Bound the lifetime of the column cache. A cache
                    // boundary must never discard queued support checks.
                    search = SupportSearch::default();
                    searches = 0;
                }
                if !search
                    .column(self, seed.x, seed.z)
                    .iter()
                    .any(|s| s.bottom.checked_sub(1) == Some(seed.y))
                {
                    continue;
                }
                searches += 1;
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
            search.invalidate_columns(&broken);
            dirty.extend(broken);
            let (parts, foliage) =
                self.detach_scanned(&dirty, std::mem::take(&mut search), Some(cache));
            rocks.extend(parts);
            rocks.extend(chips);
            plants.extend(foliage);
            dirty.clear();
            searches = 0;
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
        let (pieces, _) = finished.detach_packed(&[foot]);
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
