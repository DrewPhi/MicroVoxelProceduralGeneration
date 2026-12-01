// Empty 16³ directory entries have no child occupancy mask. Their 24 free
// address bits can describe a larger, entirely empty axis-aligned box.
use super::{address, HEADER};
use frontier_world::module_flora::TEMPLATE_COUNT;

/// Prefix sums let each failed extension cost eight loads irrespective of size.
fn occupied(prefix: &[u32], dims: [usize; 3], lo: [usize; 3], hi: [usize; 3]) -> bool {
    let s = |x, y, z| i64::from(prefix[address([x, y, z], dims)]);
    let [a, b, c] = lo;
    let [x, y, z] = hi;
    s(x, y, z) - s(a, y, z) - s(x, b, z) - s(x, y, c) + s(a, b, z) + s(a, y, c) + s(x, b, c)
        - s(a, b, c)
        != 0
}

pub(super) fn encode(atlas: &mut [u32]) {
    for kind in 0..TEMPLATE_COUNT {
        let h = &atlas[kind * HEADER..];
        let dirs = h[3] as usize;
        let dims: [usize; 3] = std::array::from_fn(|i| h[4 + i] as usize);
        let prefix_dims = dims.map(|size| size + 1);
        let mut prefix = vec![0u32; prefix_dims.iter().product()];
        let entries = &mut atlas[dirs..dirs + dims.iter().product::<usize>()];
        for y in 0..dims[1] {
            for z in 0..dims[2] {
                for x in 0..dims[0] {
                    let p = [x + 1, y + 1, z + 1];
                    prefix[address(p, prefix_dims)] =
                        u32::from(entries[address([x, y, z], dims)] != 0);
                }
            }
        }
        for axis in 0..3 {
            for y in 1..prefix_dims[1] {
                for z in 1..prefix_dims[2] {
                    for x in 1..prefix_dims[0] {
                        let mut p = [x, y, z];
                        let at = address(p, prefix_dims);
                        p[axis] -= 1;
                        prefix[at] += prefix[address(p, prefix_dims)];
                    }
                }
            }
        }
        for y in 0..dims[1] {
            for z in 0..dims[2] {
                for x in 0..dims[0] {
                    let p = [x, y, z];
                    let row = &mut entries[address(p, dims)];
                    if *row != 0 {
                        continue;
                    }
                    // Choose the largest of three axis orderings. They differ most
                    // underneath an umbrella canopy and alongside a narrow conifer.
                    let mut best = 1;
                    for first in 0..3 {
                        let mut lo = p;
                        let mut hi = p.map(|v| v + 1);
                        for next in 0..3 {
                            let axis = (first + next) % 3;
                            let mut a = p[axis].saturating_sub(15);
                            let mut b = lo[axis];
                            while a < b {
                                let m = (a + b) / 2;
                                let mut corner = lo;
                                corner[axis] = m;
                                if occupied(&prefix, prefix_dims, corner, hi) {
                                    a = m + 1;
                                } else {
                                    b = m;
                                }
                            }
                            lo[axis] = a;
                            let mut a = hi[axis];
                            let mut b = dims[axis].min(a + 15);
                            while a < b {
                                let m = (a + b).div_ceil(2);
                                let mut corner = hi;
                                corner[axis] = m;
                                if occupied(&prefix, prefix_dims, lo, corner) {
                                    b = m - 1;
                                } else {
                                    a = m;
                                }
                            }
                            hi[axis] = a;
                        }
                        let volume = (hi[0] - lo[0]) * (hi[1] - lo[1]) * (hi[2] - lo[2]);
                        if volume > best {
                            best = volume;
                            *row = (0..3).fold(0u32, |word, axis| {
                                let before = (p[axis] - lo[axis]) as u32;
                                let after = (hi[axis] - p[axis] - 1) as u32;
                                word | (before << (4 * axis)) | (after << (12 + 4 * axis))
                            });
                        }
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn boxes_only_contain_empty_native_tiles() {
        let source = super::super::build_atlas();
        let mut packed = source.clone();
        encode(&mut packed);
        let mut wide = 0;
        for kind in 0..TEMPLATE_COUNT {
            let h = &source[kind * HEADER..];
            let dir = h[3] as usize;
            let dims = std::array::from_fn(|i| h[4 + i] as usize);
            for y in 0..dims[1] {
                for z in 0..dims[2] {
                    for x in 0..dims[0] {
                        let p = [x, y, z];
                        let at = dir + address(p, dims);
                        let word = packed[at];
                        if source[at] != 0 {
                            assert_eq!(word, source[at]);
                            continue;
                        }
                        assert_eq!(word >> 24, 0);
                        let lo: [usize; 3] =
                            std::array::from_fn(|i| p[i] - ((word >> (4 * i)) & 15) as usize);
                        let hi: [usize; 3] = std::array::from_fn(|i| {
                            p[i] + ((word >> (12 + 4 * i)) & 15) as usize + 1
                        });
                        if hi[0] - lo[0] >= 3 {
                            wide += 1;
                        }
                        for a in lo[1]..hi[1] {
                            for b in lo[2]..hi[2] {
                                for c in lo[0]..hi[0] {
                                    assert_eq!(source[dir + address([c, a, b], dims)], 0);
                                }
                            }
                        }
                    }
                }
            }
        }
        assert!(wide > 0);
    }
}
