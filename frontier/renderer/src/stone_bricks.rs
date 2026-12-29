//! Exact storage for repeated vertical sections of fractured terrain.
//! Reuse a vertical section until the next material or occupancy boundary.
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
    let mut grids = Grids::default();
    let mut payloads = Payloads::default();
    // Process one 16-cell strip at a time. Ordered tiles keep the original
    // payload offsets even when many layers share an address.
    debug_assert!(spans.is_sorted_by_key(Span::key));
    let mut active = Vec::new();
    for strip in spans.chunk_by(|a, b| a.x >> 4 == b.x >> 4) {
        let mut tiles = std::collections::BTreeMap::<i32, Vec<Span>>::new();
        for part in strip.chunk_by(|a, b| a.z >> 4 == b.z >> 4) {
            tiles.entry(part[0].z >> 4).or_default().extend_from_slice(part);
        }
        for mut tile in tiles.into_values() {
            tile.sort_unstable_by_key(|s| s.low >> 4);
            let mut starts = tile.as_slice();
            let mut by = starts[0].low >> 4;
            loop {
                let y = by * 16;
                let count = starts.partition_point(|s| s.low <= y + 15);
                active.extend_from_slice(&starts[..count]);
                starts = &starts[count..];
                // A partial start or end belongs to just this slab. Between
                // boundaries every occupied column spans all 16 rows, so
                // even a mixed, perforated brick repeats byte for byte.
                let mut next = starts.first().map_or(i32::MAX, |s| s.low >> 4);
                for s in &active {
                    if s.low > y || s.high < y + 15 {
                        next = by + 1;
                        break;
                    }
                    next = next.min((s.high + 1) >> 4);
                }
                payloads.write(&mut grids, &active, y, y + 15, words, edge);
                if next > by + 1 {
                    let template = *grids.grid.last().unwrap();
                    grids.grid.extend((by + 1..next).map(|b| template.at_y(b * 16)));
                }
                by = next;
                active.retain(|s| s.high >= by * 16);
                if active.is_empty() {
                    let Some(s) = starts.first() else { break };
                    by = s.low >> 4;
                }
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

/// Reference layout for differential tests. Give every intersected slab
/// its own copy of each column and pack them one layer at a time.
#[cfg(test)]
pub(super) fn expanded(spans: &[Span], words: &Words, edge: f32) -> Grids {
    let mut tiles = HashMap::<_, Vec<_>>::new();
    for &s in spans {
        tiles.entry((s.x >> 4, s.z >> 4)).or_default().push(s);
    }
    let mut tiles: Vec<_> = tiles.into_iter().collect();
    tiles.sort_unstable_by_key(|t| t.0);
    let mut grids = Grids::default();
    let mut payloads = Payloads::default();
    for (_, tile) in tiles {
        let mut layers = std::collections::BTreeMap::<_, Vec<_>>::new();
        for s in tile {
            for by in (s.low >> 4)..=(s.high >> 4) {
                layers.entry(by).or_default().push(s);
            }
        }
        for (by, columns) in layers {
            payloads.write(&mut grids, &columns, by * 16, by * 16 + 15, words, edge);
        }
    }
    grids.grid.sort_unstable_by_key(|g| g.block().0.to_array());
    grids
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layered_columns_match_expanded_footprints_prefixes_and_uploads() {
        let mut spans = Vec::new();
        for x in -20i32..20 {
            for z in -18i32..18 {
                let i = (x * 3 + z * 7).rem_euclid(29);
                if i == 0 {
                    continue;
                }
                let material = if i < 9 { Material::Wood } else { Material::Stone };
                for (low, high, material) in [
                    (-203 + i, -65, material),
                    (-63, 7 - i, Material::Soil),
                    (8 - i, 158 + i, material),
                    (400, 479, Material::Ice),
                ] {
                    spans.push(Span { x, z, low, high, material });
                }
            }
        }
        let words = Material::ALL.map(|m| (m as u32) << 24 | 19);
        let edge = voxel_size() as f32;
        let (actual, index) = pack(&spans, &words, edge);
        let reference = expanded(&spans, &words, edge);
        assert_eq!(actual.cells, reference.cells);
        assert_eq!(actual.grid.len(), reference.grid.len());
        for (i, (a, b)) in actual.grid.iter().zip(&reference.grid).enumerate() {
            assert_eq!(a.block(), b.block());
            assert_eq!(index[&(a.block().0 >> 4)], i);
        }

        // Repeated nonzero offsets with different prefix lengths must
        // remain distinct when a smaller upload is worthwhile.
        let mut skinny = Vec::new();
        for (x, material) in [
            (-16, Material::Soil),
            (0, Material::Stone),
            (16, Material::Ice),
            (32, Material::Wood),
        ] {
            skinny.push(Span { x, z: 0, low: -99, high: 104, material });
        }
        let (source, _) = pack(&skinny, &words, edge);
        let upload = source.shared_blocks().unwrap();
        assert_eq!(upload.cells.len(), 4 * (3 + 16 + 9));
        for (a, b) in source.grid.iter().zip(&upload.grid) {
            let (lo, [_, sy, _, _]) = a.block();
            for y in 0..sy {
                let p = lo + IVec3::Y * y as i32;
                assert_eq!(a.sample(p, &source.cells), b.sample(p, &upload.cells));
            }
        }
    }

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
