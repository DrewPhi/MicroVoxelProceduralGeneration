//! Exact storage for repeated vertical sections of fractured terrain.
//! A column tile can reuse its footprint along Y only when every occupied
//! column in that tile has the same endpoints. Otherwise pack each slab.
use super::*;
use rock_runs::Span;
use std::hash::{DefaultHasher, Hash, Hasher};

type Words = [u32; Material::ALL.len()];

#[derive(Default)]
struct Payloads {
    uniform: [Option<u32>; Material::ALL.len()],
    mixed: HashMap<u64, (usize, usize)>,
}

pub(super) fn pack(spans: &[Span], words: &Words, edge: f32) -> (Grids, HashMap<IVec3, usize>) {
    let mut tiles: HashMap<(i32, i32), Vec<Span>> = HashMap::new();
    for &s in spans {
        tiles.entry((s.x >> 4, s.z >> 4)).or_default().push(s);
    }
    // Column order fixes payload offsets as well as native hit tie order.
    let mut tiles: Vec<_> = tiles.into_iter().collect();
    tiles.sort_unstable_by_key(|t| t.0);
    let mut grids = Grids::default();
    let mut payloads = Payloads::default();
    for (_, tile) in tiles {
        let first = tile[0];
        if tile
            .iter()
            .all(|s| s.low == first.low && s.high == first.high)
        {
            let mut template = None;
            for by in (first.low >> 4)..=(first.high >> 4) {
                let y = by * 16;
                let lo = y.max(first.low);
                let hi = (y + 15).min(first.high);
                if hi - lo == 15 {
                    if let Some(index) = template {
                        let g: crate::pickaxe_demo::Grid = grids.grid[index];
                        grids.grid.push(g.at_y(y));
                        continue;
                    }
                    template = Some(grids.grid.len());
                }
                payloads.write(&mut grids, &tile, lo, hi, words, edge);
            }
        } else {
            let mut layers = std::collections::BTreeMap::<i32, Vec<Span>>::new();
            for s in tile {
                for by in (s.low >> 4)..=(s.high >> 4) {
                    layers.entry(by).or_default().push(s);
                }
            }
            for (by, columns) in layers {
                payloads.write(&mut grids, &columns, by * 16, by * 16 + 15, words, edge);
            }
        }
    }
    grids.grid.sort_unstable_by_key(|g| g.block().0.to_array());
    let addresses = grids
        .grid
        .iter()
        .enumerate()
        .map(|(i, g)| (g.block().0 >> 4, i))
        .collect();
    (grids, addresses)
}

impl Payloads {
    fn write(
        &mut self,
        grids: &mut Grids,
        spans: &[Span],
        low: i32,
        high: i32,
        words: &Words,
        edge: f32,
    ) {
        let mut a = IVec3::splat(i32::MAX);
        let mut b = IVec3::splat(i32::MIN);
        let mut count = 0;
        for s in spans {
            let start = low.max(s.low);
            let stop = high.min(s.high);
            a = a.min(IVec3::new(s.x, start, s.z));
            b = b.max(IVec3::new(s.x, stop, s.z));
            count += stop - start + 1;
        }
        let size = b - a + IVec3::ONE;
        let material = spans[0].material;
        if count == size.element_product() && spans.iter().all(|s| s.material == material) {
            let start = *self.uniform[material as usize].get_or_insert_with(|| {
                let start = grids.cells.len();
                grids.cells.resize(start + 4096, words[material as usize]);
                start as u32
            });
            grids.share_first_block(edge, a, b);
            let grid = grids.grid.last_mut().unwrap();
            *grid = grid.with_offset(start);
            return;
        }
        let offset = grids.cells.len();
        grids.reserve_block(
            pickaxe::Pose {
                position: Vec3::ZERO,
                rotation: Quat::IDENTITY,
            },
            edge,
            a,
            b,
        );
        let cells = &mut grids.cells[..];
        for s in spans {
            let word = words[s.material as usize];
            let base = s.x - a.x + (s.z - a.z) * size.x * size.y;
            for y in low.max(s.low)..=high.min(s.high) {
                cells[offset + (base + (y - a.y) * size.x) as usize] = word;
            }
        }
        // Words include pigment, material and holes. A hash hit only proposes
        // a candidate; byte equality is required before sharing its storage.
        let payload = &grids.cells[offset..];
        let mut hash = DefaultHasher::new();
        payload.hash(&mut hash);
        let (start, len) = *self
            .mixed
            .entry(hash.finish())
            .or_insert((offset, payload.len()));
        if start != offset && &grids.cells[start..start + len] == payload {
            grids.cells.truncate(offset);
            let grid = grids.grid.last_mut().unwrap();
            *grid = grid.with_offset(start as u32);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn repeated_wedges_and_a_split_column_match_every_cell() {
        let mut spans = Vec::new();
        for x in -16..16 {
            for z in -16..=x {
                if x == 3 && z == 0 {
                    spans.push(Span {
                        material: Material::Stone,
                        x,
                        z,
                        low: -37,
                        high: -1,
                    });
                    spans.push(Span {
                        material: Material::Stone,
                        x,
                        z,
                        low: 1,
                        high: 65,
                    });
                } else {
                    spans.push(Span {
                        material: Material::Stone,
                        x,
                        z,
                        low: -37,
                        high: 65,
                    });
                }
            }
        }
        let (grid, index) = pack(&spans, &[123; Material::ALL.len()], voxel_size() as f32);
        assert_eq!(grid.grid.len(), index.len());
        assert!(grid
            .grid
            .windows(2)
            .all(|w| w[0].block().0.to_array() < w[1].block().0.to_array()));
        let address = |y| grid.grid[index[&IVec3::new(-1, y, -1)]].block().1[3];
        assert_eq!(address(-2), address(2));
        for x in -17..17 {
            for z in -17..17 {
                for y in -38..67 {
                    let p = IVec3::new(x, y, z);
                    let got = index
                        .get(&(p >> 4))
                        .map_or(0, |&i| grid.grid[i].sample(p, &grid.cells));
                    let inside = (-16..16).contains(&x)
                        && (-16..=x).contains(&z)
                        && (-37..=65).contains(&y)
                        && (x, y, z) != (3, 0, 0);
                    assert_eq!(got, if inside { 123 } else { 0 }, "{p:?}");
                }
            }
        }
    }
}
