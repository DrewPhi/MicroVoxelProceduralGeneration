//! Support for rotated Highlands instances. The atlas is immutable. Active
//! cells belong to one site and releases are ordinary persistent air edits.
use super::*;
use crate::{highlands::HighlandsFlora, structural_support::neighbors};

fn record(root: Cell, seed: u64) -> PlantRecord {
    // The provider already rotated the model, including reflections.
    PlantRecord { root, rotation: 0, seed, species: Species::Rowan, variant: 0 }
}

impl World {
    // The source atlas cannot own a terrain voxel or graded runway column.
    // The point walk checks individual edits. Whole-model fracture uses the
    // same spatial edit query as legacy models, including compact cavities.
    fn atlas_source_open(&self, p: Cell) -> bool {
        !self.fbm_terrain().and_then(|t| t.dirt_runway())
                .is_some_and(|r| r.contains_column(p.x, p.z))
            && matches!(self.source(p), Material::Air | Material::Water)
    }

    /// A placed load needs a path through actual blocking cells to terrain.
    /// Trace the one loaded component without expanding its whole canopy.
    /// The outer terrain search owns cycle detection across components.
    pub(super) fn visit_atlas_footings(
        &self,
        atlas: &dyn HighlandsFlora,
        at: Cell,
        visited: &mut HashMap<Key, HashSet<Cell>>,
        excluded: &impl Fn(Key, Cell) -> bool,
        mut anchored: impl FnMut(Cell) -> bool,
    ) -> bool {
        if self.edits.contains_key(&at) {
            return false;
        }
        let Some((root, material)) = atlas.atlas_owner(at) else { return false };
        if !material.is_blocking() {
            return false;
        }
        let record = record(root, self.seed);
        let key = (root, LEGACY_TREE, 0);
        let seen = visited.entry(key).or_default();
        let mut queue = vec![at];
        while let Some(p) = queue.pop() {
            if !seen.insert(p) {
                continue;
            }
            if p != at && !atlas.atlas_owner(p).is_some_and(|(owner, m)| {
                owner == root && m.is_blocking()
            }) {
                continue;
            }
            if self.edits.contains_key(&p) || !self.atlas_source_open(p)
                || excluded(key, record.local_cell(p))
            {
                continue;
            }
            let [west, east, down, up, north, south] = adjacent(p);
            let mut bears = |c: Cell| {
                self.edits.get(&c).copied().unwrap_or_else(|| self.source(c)).is_blocking()
                    && anchored(c)
            };
            if bears(down) || (material == Material::Stone
                && [up, west, east, north, south].into_iter().any(bears))
            {
                return true;
            }
            // Descend first on the common path through an upright trunk.
            queue.extend([up, west, east, north, south, down].into_iter().filter(|n| !seen.contains(n)));
        }
        false
    }

    pub(super) fn detach_atlas(&mut self, removed: &[Cell]) -> Vec<DetachedTree> {
        let atlas = self.highlands_flora.as_deref().unwrap();
        let mut hits = BTreeMap::<Cell, (Cell, Vec<Cell>)>::new();
        // A large cut often has thousands of exposed faces in the same
        // empty source tile. Only the atlas provider can certify absence.
        let tile = |p: Cell| Cell { x: p.x & !31, y: p.y & !31, z: p.z & !31 };
        let mut empty = HashMap::new();
        let mut clear = |origin: Cell| {
            if removed.len() < 512 || origin.x.unsigned_abs() > 1 << 26
                || origin.z.unsigned_abs() > 1 << 26 || empty.len() >= 1024
            {
                return false;
            }
            *empty.entry(origin).or_insert_with(|| atlas.clear_atlas_tile(origin))
        };
        for &cut in removed {
            let origin = tile(cut);
            let vacant = clear(origin);
            if vacant && self.edits.cavities.is_empty()
                && [cut.x, cut.y, cut.z].iter().all(|p| (1..31).contains(&(p & 31)))
            {
                continue;
            }
            if !self.edits.contains_key(&cut) {
                continue;
            }
            // Every severed component has a surviving face against a cut.
            // One support can touch multiple roots. Ignore the interiors of
            // large excavations and expand each affected owner only once.
            let endpoint = cut;
            let mut direct = None;
            let mut visit = |cut: Cell, q: Cell| {
                if removed.len() >= 512 {
                    let key = tile(q);
                    let vacant = if key == origin { vacant } else { clear(key) };
                    if vacant {
                        return;
                    }
                }
                if self.edits.contains_key(&q) {
                    return;
                }
                let Some((root, material)) = atlas.atlas_owner(q) else { return };
                if material != Material::Stone && q.y <= cut.y {
                    // A woody branch only loses a lateral bond to its own
                    // cut tissue. Compact runs were entirely terrain.
                    if cut != endpoint
                        || *direct.get_or_insert_with(|| atlas.atlas_owner(cut).map(|v| v.0))
                            != Some(root)
                    {
                        return;
                    }
                }
                let (_, cuts) = hits.entry(root).or_insert_with(|| (q, Vec::new()));
                if cuts.last() != Some(&cut) {
                    cuts.push(cut);
                }
            };
            for q in neighbors(cut) {
                visit(cut, q);
            }
            self.visit_cavity_walls(cut, visit);
        }
        let mut pieces = Vec::new();
        for (root, (hit, mut cuts)) in hits {
            let Some(mut model) = atlas.atlas_model(hit) else { continue };
            let record = record(root, self.seed);
            // Classify before clipping. A severed crown stays foliage even
            // after the last woody voxel has been removed.
            let kind = if model.voxels.iter().any(|v| v.material.is_blocking()) {
                LEGACY_TREE
            } else {
                LEGACY_GRASS
            };
            model.voxels.retain(|v| self.atlas_source_open(record.world_cell(v.cell)));
            if model.voxels.is_empty() {
                continue;
            }
            for cut in &mut cuts {
                *cut = record.local_cell(*cut);
            }
            if let Some((bodies, _)) = split_tree(self, &record, kind, &model, &cuts, None) {
                pieces.extend(bodies);
            }
        }
        self.replay_terrain_edits(pieces.iter().flat_map(|body| &body.voxels)
            .map(|v| (v.cell, Material::Air)));
        pieces
    }

    // Very large excavations only report the inclusive endpoints of each
    // compact run. Its interior can sever a stone formation on a side wall.
    // Skip neighbors inside other compact runs without expanding the volume.
    fn visit_cavity_walls(&self, cut: Cell, mut visit: impl FnMut(Cell, Cell)) {
        let runs = self.edits.cavities.as_slice();
        if runs.is_empty() {
            return;
        }
        let key = (cut.x, cut.z, cut.y);
        let i = runs.partition_point(|r| (r.x, r.z, r.low) < key);
        let Some(run) = runs.get(i).filter(|r| (r.x, r.z, r.low) == key) else { return };
        for q in neighbors(cut).filter(|q| q.y == cut.y) {
            let mut y = cut.y + 1;
            let mut j = runs.partition_point(|r| (r.x, r.z, r.high) < (q.x, q.z, y));
            while y < run.high {
                if let Some(r) = runs.get(j).filter(|r| (r.x, r.z) == (q.x, q.z) && r.low <= y) {
                    y = r.high + 1;
                    j += 1;
                } else {
                    visit(Cell { y, ..cut }, Cell { y, ..q });
                    y += 1;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use Material::{Air, Flower, Leaf, Stone, Wood};

    fn p(x: i64, y: i64) -> Cell {
        Cell { x, y, z: -257 }
    }

    // Native provider on authored air. This isolates exact face contacts,
    // including negative coordinates and repeated copies of one template.
    #[derive(Debug)]
    struct Atlas(Vec<(Cell, PlantModel)>);

    impl Atlas {
        fn sample(&self, p: Cell) -> Option<(Cell, &PlantModel, PlantVoxel)> {
            self.0.iter().find_map(|(root, model)| {
                let v = model.voxel(record(*root, 44).local_cell(p))?;
                Some((*root, model, PlantVoxel { cell: p, ..v }))
            })
        }
    }

    impl HighlandsFlora for Atlas {
        fn voxel(&self, p: Cell) -> Option<PlantVoxel> {
            Some(self.sample(p)?.2)
        }
        fn atlas_owner(&self, p: Cell) -> Option<(Cell, Material)> {
            let (root, _, v) = self.sample(p)?;
            Some((root, v.material))
        }
        fn atlas_model(&self, p: Cell) -> Option<PlantModel> {
            Some(self.sample(p)?.1.clone())
        }
        fn clear_atlas_tile(&self, origin: Cell) -> bool {
            self.0.iter().all(|(root, model)| {
                model.voxels.iter().all(|v| {
                    let q = record(*root, 44).world_cell(v.cell);
                    (q.x & !31, q.y & !31, q.z & !31) != (origin.x, origin.y, origin.z)
                })
            })
        }
    }

    fn scene(roots: &[Cell], cells: &[(i64, i64, Material)], anchors: &[Cell]) -> World {
        let mut model = PlantModel { min: Cell::default(), max: Cell::default(), voxels: Vec::new() };
        for &(x, y, material) in cells {
            let cell = Cell { x, y, z: 0 };
            model.max.x = model.max.x.max(x + 1);
            model.max.y = model.max.y.max(y + 1);
            model.max.z = 1;
            model.voxels.push(PlantVoxel { cell, material, color: [0.2, 0.4, 0.8] });
        }
        model.voxels.sort_by_key(|v| v.cell);
        let mut w = World::empty(44).with_anchors(anchors.iter().copied()).unwrap();
        w.highlands_flora = Some(Arc::new(Atlas(
            roots.iter().map(|&root| (root, model.clone())).collect(),
        )));
        w.replay_terrain_edits(anchors.iter().map(|&c| (c, Stone)));
        w
    }

    #[test]
    fn a_large_cut_finds_nonblocking_tissue_across_an_empty_tile_face() {
        let soil = p(-32, -1);
        let mut dense = scene(&[p(-32, 0)], &[(0, 0, Leaf), (0, 1, Flower)], &[soil]);
        let mut points: Vec<_> = (136..160)
            .flat_map(|x| (8..31).map(move |z| Cell { x, y: -7, z }))
            .collect();
        points.push(soil);
        dense.replay_terrain_edits(points.iter().map(|&p| (p, Air)));
        let mut scalar = dense.clone();
        let expected = scalar.detach_cut_trees(&[soil]);
        let actual = dense.detach_cut_trees(&points);
        assert_eq!(actual.len(), 1);
        assert_eq!(actual[0].voxels, expected[0].voxels);
        assert_eq!(actual[0].pivot, expected[0].pivot);
        assert!(dense.terrain_edits().eq(scalar.terrain_edits()));
        assert!(dense.detach_cut_trees(&points).is_empty());
    }

    #[test]
    fn shared_ceiling_and_side_wall_release_only_their_own_stone_once() {
        let shared = p(0, 2);
        let side = p(1, 1);
        let ceiling = p(-7, 2);
        let original = scene(
            &[p(0, 0), p(0, 3), p(-7, 0)],
            &[(0, 0, Stone), (0, 1, Stone)],
            &[shared, side, ceiling],
        );
        let mut w = original.clone();
        w.set(shared, Air);
        let (terrain, bodies) = w.detach_packed(&[shared]);
        assert!(terrain.is_empty());
        assert_eq!(bodies.len(), 1);
        assert_eq!(bodies[0].voxels.len(), 2);
        assert!(bodies[0].voxels.iter().all(|v| {
            v.material == Stone && v.color == [0.2, 0.4, 0.8] && v.cell.y >= 3
        }));
        assert_eq!(w.material(p(0, 0)), Stone);
        // A side cut is outside the model bounds. The ceiling alone holds.
        let mut ceiling_only = original.clone();
        ceiling_only.set(side, Air);
        assert!(ceiling_only.detach_unsupported_voxels(&[side]).is_empty());
        w.set(side, Air);
        assert_eq!(w.detach_cut_trees(&[side])[0].voxels.len(), 2);
        assert!(w.detach_cut_trees(&[shared, side]).is_empty());
        assert_eq!(w.tree_masks().len(), 0);

        let mut loaded = original;
        let mut bytes = Vec::new();
        w.write_tree_history(&mut bytes);
        let (history, rest) = loaded.read_tree_history(&bytes).unwrap();
        assert!(rest.is_empty());
        assert!(loaded.restore_terrain_and_tree_history(history, w.terrain_edits()).is_empty());
        for y in 0..=4 {
            assert_eq!(loaded.material(p(0, y)), Air);
        }
        assert_eq!(loaded.material(p(-7, 0)), Stone);
        loaded.set(ceiling, Air);
        assert_eq!(loaded.detach_cut_trees(&[ceiling])[0].voxels.len(), 2);
    }

    #[test]
    fn only_live_wood_carries_a_load_then_releases_it_with_the_crown() {
        let soil = p(0, -1);
        let mut w = scene(
            &[p(0, 0)],
            &[(0, 0, Wood), (0, 1, Wood), (0, 2, Wood), (1, 2, Wood), (2, 2, Leaf)],
            &[soil],
        );
        let load = p(1, 3);
        let mut on_leaf = w.clone();
        let unsupported = p(2, 3);
        on_leaf.set(unsupported, Stone);
        assert_eq!(on_leaf.detach_packed(&[unsupported]).0[0].len(), 1);
        assert_eq!(on_leaf.material(p(2, 2)), Leaf);
        w.set(load, Stone);
        assert!(w.detach_unsupported_voxels(&[load]).is_empty());
        assert_eq!(w.material(load), Stone);
        w.set(soil, Air);
        let (blocks, plants) = w.excavate_loaded(&[soil]);
        assert_eq!(blocks.len(), 1);
        assert_eq!(blocks[0].pivot(), load);
        assert_eq!(plants.len(), 1);
        assert_eq!(plants[0].voxels.len(), 5);
        assert_eq!(w.material(load), Air);
        assert!(w.detach_unsupported_voxels(&[soil, load]).is_empty());
    }

    #[test]
    fn authored_beam_uses_rooted_native_bearings_only() {
        let left = p(-2, -1);
        let right = p(2, -1);
        let mut w = scene(&[p(-2, 0), p(2, 0)], &[(0, 0, Wood)], &[left, right]);
        let deck = p(0, 1);
        w.set_batch((-2..=2).map(|x| (p(x, 1), Wood)));
        let before = w.inspect_beam(deck, crate::BeamAxis::X, &[]).unwrap();
        w.set(right, Air);
        // The pending right-hand release has no proven reaction.
        assert!(w.inspect_beam(deck, crate::BeamAxis::X, &[]).is_none());
        let (loose, trunks) = w.detach_packed(&[right]);
        assert!(loose.is_empty());
        assert_eq!(trunks.len(), 1);
        let after = w.inspect_beam(deck, crate::BeamAxis::X, &[]).unwrap();
        assert!(after.utilization > before.utilization);
    }

    #[test]
    fn a_stone_and_its_own_load_cannot_anchor_each_other() {
        let soil = p(0, -1);
        let mut w = scene(&[p(0, 0)], &[(0, 0, Stone)], &[soil]);
        w.set(p(0, 1), Stone);
        assert!(w.detach_unsupported_voxels(&[p(0, 1)]).is_empty());
        w.set(soil, Air);
        let (blocks, stones) = w.detach_packed(&[soil]);
        assert_eq!(blocks[0].pivot(), p(0, 1));
        assert_eq!(stones[0].pivot, p(0, 0));
    }

    #[test]
    fn same_material_player_replacement_keeps_separate_ownership() {
        let soil = p(0, -1);
        let replacement = p(0, 2);
        let mut w = scene(
            &[p(0, 0)],
            &[(0, 0, Wood), (0, 1, Wood), (0, 2, Wood)],
            &[soil, replacement],
        );
        w.replay_terrain_edits([(replacement, Wood), (soil, Air)]);
        let pieces = w.detach_unsupported_voxels(&[soil]);
        assert_eq!(pieces.len(), 1);
        assert_eq!(pieces[0].voxels.len(), 2);
        assert_eq!(w.material(replacement), Wood);
        assert_eq!(w.material(p(0, 1)), Air);
    }

    #[test]
    fn soft_clump_loses_its_footing_without_holding_an_external_load() {
        let soil = p(0, -1);
        let mut w = scene(&[p(0, 0)], &[(0, 0, Leaf), (0, 1, Flower)], &[soil]);
        w.set(p(0, 2), Stone);
        assert_eq!(w.detach_packed(&[p(0, 2)]).0[0].len(), 1);
        assert_eq!(w.material(p(0, 1)), Flower);
        w.set(soil, Air);
        assert_eq!(w.detach_cut_trees(&[soil])[0].voxels.len(), 2);
    }

    #[test]
    fn compact_excavation_severs_attachments_between_the_endpoints() {
        let mut w = scene(&[p(0, 0)], &[(0, 0, Stone)], &[]);
        let run = crate::terrain_edits::Cavity { x: 1, z: -257, low: -64, high: 64 };
        let ends = run.endpoints();
        let history = TreeHistory(TreeMasks::new(), false, vec![run]);
        w.restore_terrain_and_tree_history(history, ends.map(|c| (c, Air)));
        assert_eq!(w.detach_cut_trees(&ends)[0].pivot, p(0, 0));
        assert!(w.detach_cut_trees(&ends).is_empty());
    }
}
