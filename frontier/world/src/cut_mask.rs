//! Compact exact membership for dense native cuts. The bit order matches
//! Cell::Ord, so walking the set bits produces a sorted, duplicate-free journal.
use crate::Cell;

pub struct CutMask {
    lo: Cell,
    hi: Cell,
    dy: usize,
    dz: usize,
    bits: Vec<u64>,
}

impl CutMask {
    pub(crate) fn new(cells: &[Cell]) -> Option<Self> {
        if cells.len() < 512 {
            return None;
        }
        let mut lo = cells[0];
        let mut hi = lo;
        for c in cells {
            lo.x = lo.x.min(c.x);
            lo.y = lo.y.min(c.y);
            lo.z = lo.z.min(c.z);
            hi.x = hi.x.max(c.x);
            hi.y = hi.y.max(c.y);
            hi.z = hi.z.max(c.z);
        }
        let extent = |a: i64, b: i64| usize::try_from(b.checked_sub(a)?).ok()?.checked_add(1);
        let dx = extent(lo.x, hi.x)?;
        let dy = extent(lo.y, hi.y)?;
        let dz = extent(lo.z, hi.z)?;
        let size = dx.checked_mul(dy)?.checked_mul(dz)?;
        // Sparse or enormous edits keep the existing comparison sort. At
        // most two bytes per input cell, with a 2 MiB absolute scratch cap.
        if size > (1 << 24) || size > cells.len().saturating_mul(16) {
            return None;
        }
        let mut mask = Self {
            lo,
            hi,
            dy,
            dz,
            bits: vec![0; size.div_ceil(64)],
        };
        for &c in cells {
            let i = mask.index(c);
            mask.bits[i >> 6] |= 1 << (i & 63);
        }
        Some(mask)
    }

    fn index(&self, c: Cell) -> usize {
        (((c.x - self.lo.x) as usize * self.dy) + (c.y - self.lo.y) as usize) * self.dz
            + (c.z - self.lo.z) as usize
    }

    pub fn contains(&self, c: Cell) -> bool {
        if !(self.lo.x..=self.hi.x).contains(&c.x)
            || !(self.lo.y..=self.hi.y).contains(&c.y)
            || !(self.lo.z..=self.hi.z).contains(&c.z)
        {
            return false;
        }
        let i = self.index(c);
        self.bits[i >> 6] & (1 << (i & 63)) != 0
    }

    /// Emit a row at a time to avoid integer division per occupied cell.
    pub(crate) fn sorted(&self) -> Vec<Cell> {
        let count = self.bits.iter().map(|w| w.count_ones() as usize).sum();
        let mut out = Vec::with_capacity(count);
        let mut start = 0;
        for x in self.lo.x..=self.hi.x {
            for y in self.lo.y..=self.hi.y {
                let end = start + self.dz;
                let mut i = start;
                while i < end {
                    let mut mask = self.bits[i >> 6] >> (i & 63);
                    if end - i < 64 {
                        mask &= (1u64 << (end - i)) - 1;
                    }
                    while mask != 0 {
                        let z = self.lo.z + (i - start + mask.trailing_zeros() as usize) as i64;
                        out.push(Cell { x, y, z });
                        mask &= mask - 1;
                    }
                    i = (i | 63) + 1;
                }
                start = end;
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn dense_rows_and_reverse_duplicates_match_btree_iteration() {
        for depth in [1, 2, 7, 63, 64, 65, 79, 127, 201] {
            let mut cells = vec![];
            for i in (0..(19 * 35 * depth)).rev() {
                if (i * 51 + i / 31) % 7 == 3 {
                    continue;
                }
                cells.push(Cell {
                    x: i64::MAX - i / depth / 35,
                    y: (i / depth) % 35 - 21,
                    z: i64::MIN + i % depth,
                });
            }
            cells.push(cells[0]);
            let mask = CutMask::new(&cells).unwrap();
            cells.sort_unstable();
            cells.dedup();
            assert_eq!(mask.sorted(), cells);
            assert!(cells.iter().all(|&c| mask.contains(c)));
            assert!(!mask.contains(Cell::default()));
            cells.push(Cell {
                x: i64::MIN,
                ..Cell::default()
            });
            assert!(CutMask::new(&cells).is_none());
        }
    }
}
