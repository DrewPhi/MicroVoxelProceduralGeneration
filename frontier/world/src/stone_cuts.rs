//! Native quarry cuts in deep generated stone. Ends enter the ordinary
//! point journal. A compact, immutable archive owns the intervening air.
//! Later point writes always take precedence, including a one-cell refill.
use super::{terrain_edits::Cavity, Cell, Material, World};
use std::sync::Arc;

impl World {
    pub(super) fn expand_cavities(&self, cells: &mut Vec<Cell>, min: Cell, max: Cell) {
        let before = cells.len();
        let spans = &self.edits.cavities;
        let first = spans.partition_point(|s| s.x < min.x);
        for s in spans[first..].iter().take_while(|s| s.x < max.x) {
            if s.z < min.z || s.z >= max.z {
                continue;
            }
            cells.extend((min.y.max(s.low)..max.y.min(s.high + 1)).map(|y| Cell {
                x: s.x,
                y,
                z: s.z,
            }));
        }
        if cells.len() > before {
            cells.sort_unstable();
            cells.dedup();
        }
    }

    /// Carve disjoint inclusive intervals in untouched deep stone, atomically.
    /// The returned endpoints seed a support search. Surface, mixed and
    /// previously edited intervals must use the normal point-edit API.
    pub fn cut_stone_columns(&mut self, runs: &[(Cell, i64)]) -> Result<Vec<Cell>, &'static str> {
        if runs.is_empty() {
            return Ok(Vec::new());
        }
        if self.fbm_terrain().is_none()
            || self.topology_base.is_some()
            || !self.rock_formations().is_empty()
        {
            return Err("requires generated stone");
        }
        let mut cuts: Vec<_> = runs
            .iter()
            .map(|&(p, high)| Cavity {
                x: p.x,
                z: p.z,
                low: p.y,
                high,
            })
            .collect();
        cuts.sort_unstable();
        for (i, &c) in cuts.iter().enumerate() {
            if c.high <= c.low
                || c.high.abs_diff(c.low) > 65536
                || [c.x, c.z, c.low, c.high]
                    .iter()
                    .any(|a| a.unsigned_abs() >= 1 << 48)
                || i > 0
                    && (cuts[i - 1].x, cuts[i - 1].z) == (c.x, c.z)
                    && cuts[i - 1].high >= c.low
                || self.edits.overlaps_void(c.x, c.z, c.low, c.high)
            {
                return Err("invalid or overlapping rock interval");
            }
            let col = self.column(c.x, c.z);
            let cover = col.terrain_column().map_or(0, |t| i64::from(t.cover_depth));
            if c.high >= col.ground_height_cells() - 160.max(cover + 12)
                || (self.is_highlands()
                    && !self.fbm_terrain().and_then(|t| t.dirt_runway()).is_some_and(|r| r.contains_column(c.x, c.z))
                    && !crate::highlands::stone_interval(self.seed(), c.x, c.z, c.low, c.high))
                || self.fbm_terrain().and_then(|t|t.gallery(c.x,c.z)).is_some_and(|r|r.start <= c.high && c.low < r.end)
                || self
                    .natural_span(c.x, c.z)
                    .is_some_and(|(r, _)| r.start <= c.high && c.low < r.end)
            {
                return Err("interval crosses surface layers");
            }
        }
        for (&p, _) in self.edits.iter() {
            let n = cuts.partition_point(|c| (c.x, c.z, c.high) < (p.x, p.z, p.y));
            if cuts
                .get(n)
                .is_some_and(|c| c.x == p.x && c.z == p.z && c.low <= p.y)
            {
                return Err("interval crosses point edits");
            }
        }
        let ends: Vec<_> = cuts.iter().flat_map(|s| s.endpoints()).collect();
        let edits = Arc::make_mut(&mut self.edits);
        edits.extend(ends.iter().map(|&p| (p, Material::Air)).collect());
        let stored = Arc::make_mut(&mut edits.cavities);
        stored.extend(cuts);
        stored.sort_unstable();
        self.record_changes(ends.clone());
        self.bump_revision();
        Ok(ends)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{FbmParams, FbmRecipe, FbmTerrain};

    fn mountain() -> World {
        let t = FbmTerrain::new(
            19,
            FbmParams {
                recipe: FbmRecipe::Eroded,
                ..Default::default()
            },
        )
        .unwrap()
        .with_native_detail()
        .with_physical_waterfalls();
        World::from_fbm_terrain(t)
    }

    #[test]
    fn interval_cut_preserves_point_exceptions_neighbors_and_history() {
        let mut w = mountain();
        let p = Cell {
            x: 30000,
            y: 8000,
            z: -4000,
        };
        let at = |y| Cell { y, ..p };
        let original = w.clone();
        assert!(w.cut_stone_columns(&[(p, 8100), (at(8100), 8102)]).is_err());
        assert_eq!(w.revision(), original.revision());
        w.cut_stone_columns(&[(p, 8100)]).unwrap();
        assert_eq!(
            w.edit_cells_in_bounds(
                at(8040),
                Cell {
                    x: p.x + 1,
                    y: 8043,
                    z: p.z + 1
                }
            ),
            [at(8040), at(8041), at(8042)]
        );
        for y in 7999..=8101 {
            let value = if (8000..=8100).contains(&y) {
                Material::Air
            } else {
                Material::Stone
            };
            assert_eq!(w.blocking_material(at(y)), value);
            assert_eq!(w.column(p.x, p.z).material(y), value);
            assert_eq!(original.material(at(y)), Material::Stone);
        }
        w.set(at(8042), Material::Wood);
        w.set(at(8000), Material::Stone);
        let mut bytes = Vec::new();
        w.write_tree_history(&mut bytes);
        let mut next = mountain();
        assert!(next.read_tree_history(&bytes[..bytes.len() - 1]).is_err());
        let (history, tail) = next.read_tree_history(&bytes).unwrap();
        assert!(tail.is_empty());
        next.restore_terrain_and_tree_history(history, w.terrain_edits());
        for y in 7999..=8101 {
            assert_eq!(next.material(at(y)), w.material(at(y)));
        }
        assert_eq!(next.material(at(8042)), Material::Wood);
        assert_eq!(next.material(at(8043)), Material::Air);
    }

    #[test]
    #[ignore = "native 100 by 50 by 20 metre generated quarry"]
    fn generated_mountain_detaches_409600000_native_cells() {
        let mut world = mountain();
        let (x0, z0, y) = (29200, -4160, 8000);
        let (nx, nz, h) = (1600, 320, 800);
        let point = |x: i64, dy: i64, z: i64| Cell {
            x: x + x0,
            y: y + dy,
            z: z + z0,
        };
        let mut cuts = Vec::new();
        let mut gaps = Vec::new();
        for x in -1..=nx {
            for z in -1..=nz {
                if x < 0 || z < 0 || x == nx || z == nz {
                    cuts.push((point(x, -1, z), y + h));
                } else {
                    gaps.push((point(x, h, z), Material::Air));
                    if (x, z) != (nx / 2, nz / 2) {
                        gaps.push((point(x, -1, z), Material::Air));
                    }
                }
            }
        }
        world.cut_stone_columns(&cuts).unwrap();
        world.replay_terrain_edits(gaps);
        let prop = point(nx / 2, -1, nz / 2);
        assert_eq!(world.material(prop), Material::Stone);
        world.set(prop, Material::Air);
        let snapshot = world.clone();
        let t = std::time::Instant::now();
        let (pieces, plants) = world.detach_packed(&[prop]);
        eprintln!(
            "quarry {:?}, {} point entries and {} cavities",
            t.elapsed(),
            world.terrain_edits().len(),
            world.edits.cavities.len()
        );
        assert!(plants.is_empty());
        assert_eq!(pieces.len(), 1);
        assert_eq!(pieces[0].len(), 409_600_000);
        assert_eq!(pieces[0].runs().len(), 512_000);
        assert!(pieces[0]
            .runs()
            .iter()
            .all(|&(p, high, m)| high - p.y == 799 && m == Material::Stone));
        assert!(world.terrain_edits().len() < 2_100_000);
        for x in [0, 799, 1599] {
            for z in [0, 160, 319] {
                for dy in [0, 400, 799] {
                    let p = point(x, dy, z);
                    assert_eq!(snapshot.material(p), Material::Stone);
                    assert_eq!(world.material(p), Material::Air);
                }
            }
        }
    }
}
