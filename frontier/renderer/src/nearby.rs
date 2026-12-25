//! Exact vertical occupancy of unmodified native plant models.
//! Used only to prove empty cells near a walking eye. A set bit means
//! "consult the normal classifier", so the journal remains authoritative.
use super::habitat::{Site, ATLAS_VARIANTS};
use glam::{IVec3, Vec3};

const SIDE: usize = 112;
const AREA: usize = SIDE * SIDE;
const HEIGHT_WORDS: usize = 224 / 32;
// Four one-byte surf distance fields immediately precede the shadows.
const SURF: usize = 88 * 88 * 48;

#[test]
fn highlands_camera_sector_masks_cover_every_native_stencil() {
    let mut seen = [0u32; 21];
    for vertex in 0..81 {
        let word = vertex % 21;
        for root in 0..4 {
            for half in 0..2 {
                let bit = 1u32 << (8 * (vertex / 21) + 4 * half + root);
                assert_eq!(seen[word] & bit, 0);
                seen[word] |= bit;
                for y in [half*512, half*512 + 255, half*512 + 256, half*512 + 511] {
                    let shift = 8 * (vertex / 21) + ((y >> 7) & 4);
                    assert_eq!((bit >> shift) & 15, 1 << root);
                }
            }
        }
    }
    // Test both sides of all 512-cell cuts, including crowns attached
    // to the tile below. Bounds are half open.
    for lift in -512..1024 {
        for height in [1, 12, 56, 224] {
            for half in 0..2 {
                let low = half * 512;
                let present = lift < low + 512 && lift + height > low;
                assert_eq!(present, (lift..lift + height).any(|y| (low..low+512).contains(&y)));
            }
        }
    }
}

// Native terrain occupies one word per XZ column. In almost every
// column at most one plant can reach either slab. Use a 20-bit column
// index, two presence bits and a signed ten-bit lift. An ambiguous
// pair requests the original classifier at the leaf.
const PATCH: usize = 2048;
// A moving edge can bisect a 4 m group. Retain both end groups in
// separate slots. Their masks may share a word but their bases differ.
const FLOORS: usize = 64 * 64;
fn mask_words(side: usize) -> usize {
    FLOORS + side * side + 16 * ((side / 4).pow(2) + (side / 16).pow(2) + (side / 64).pow(2))
}

// The near volume is strictly optional. Reserve the complete terrain
// and planting data first, then the largest power of two that fits.
// A zero side uses the ordinary native ray walk for every cell.
pub(super) fn allocation(budget_bytes: u64) -> (u32, usize) {
    let mut side = PATCH;
    while side >= 256 {
        let words = side * side + mask_words(side);
        if 4 * words as u64 <= budget_bytes {
            return (side as u32, words);
        }
        side /= 2;
    }
    (0, 0)
}
const _: () = assert!(PATCH / 64 < 64);
const _: () = assert!(ATLAS_VARIANTS * AREA < 1 << 20);
const _: () = assert!(PATCH.is_power_of_two() && PATCH >= 64);

// Placement heuristic only. Estimate the local ground from four 64 m
// columns. A cave or a folded ceiling may fool this estimate. Every
// jump is checked against the actual 3D slab independently.
fn ground_estimate(cell: IVec3, origin: IVec3, grid: &super::Grid) -> Option<i32> {
    let q = (cell >> 10u32) - origin;
    let row = |y: i32| -> Option<i64> {
        let i = super::grid_index(q.with_y(y))?;
        let at = |offset: usize| i64::from(grid.density[i + offset] as i16);
        let u = i64::from(cell.x & 1023);
        let v = i64::from(cell.z & 1023);
        let line = |z| (1024 - u) * at(z) + u * at(z + 1);
        Some((1024 - v) * line(0) + v * line(super::SIDE))
    };
    if q.x < 0 || q.z < 0 || q.x >= super::SIDE as i32 - 1 || q.z >= super::SIDE as i32 - 1 {
        return None;
    }
    let first = (q.y + 1).min(super::layers() as i32 - 1);
    let mut higher = row(first)?;
    if higher >= 0 {
        return Some(cell.y);
    }
    for y in ((q.y - 2).max(0)..first).rev() {
        let here = row(y)?;
        if here >= 0 {
            return Some((origin.y + y) * 1024 + (1024 * here / (here - higher)) as i32);
        }
        higher = here;
    }
    None
}

fn anchor(cell: IVec3, forward: Vec3, ground: Option<i32>, side: i32) -> [i32; 4] {
    let Some(ground) = ground else { return [0; 4] };
    if side == 0 || cell.y - ground > side * 3 / 4 {
        return [0; 4];
    }
    // One metre steps ensure complete groups for the cached vertical
    // bit masks. A yaw can replace at most half a window in one frame.
    let reach = side / 64;
    let start = |x: i32, d: f32| {
        let lead = (d.clamp(-1., 1.) * reach as f32).round() as i32;
        (x & !15) - side / 2 + lead * 16
    };
    // Only horizontal movement changes residency. Every world-space
    // 4 m group selects its own pair of 16 m vertical intervals.
    [start(cell.x, forward.x), 0, start(cell.z, forward.z), side]
}

pub(super) fn window(
    cell: IVec3, forward: Vec3, origin: IVec3, grid: &super::Grid, side: u32,
) -> [i32; 4] {
    if side == 0 { return [0; 4]; }
    anchor(cell, forward, ground_estimate(cell, origin, grid), side as i32)
}

#[test]
fn highlands_camera_cache_respects_every_binding_boundary() {
    let mut prev = 0;
    let mut size = 0;
    for side in [256, 512, 1024, 2048] {
        let area = side * side;
        // Two native words and 16 independent Y bands of masks
        // at three coarser spacings, plus the toroidal base table.
        let words = 2 * area + area + area / 16 + area / 256 + 4096;
        let bytes = 4 * words as u64;
        assert_eq!(allocation(bytes - 1), (prev, size));
        assert_eq!(allocation(bytes), (side as u32, words));
        prev = side as u32;
        size = words;
    }
    assert_eq!(allocation(u64::MAX), (prev, size));
    assert_eq!(allocation(0), (0, 0));
    assert_eq!(anchor(IVec3::ZERO, Vec3::Z, Some(0), 0), [0; 4]);
}

#[test]
fn highlands_camera_lookahead_bounds_both_edges_for_every_size() {
    for degree in 0..360 {
        let (x, z) = (degree as f32).to_radians().sin_cos();
        for c in -32..32 {
            for side in [256, 512, 1024, 2048] {
                let [a, _, b, n] = anchor(IVec3::new(c, 0, -c), Vec3::new(x, 0., z), Some(0), side);
                assert_eq!(n, side);
                assert_eq!((a | b) & 15, 0);
                for delta in [c - a, -c - b] {
                    // The origin rounds down by at most 15 cells. The
                    // far end is exclusive, so the shorter side has
                    // side/4 - 16 complete cells in the worst case.
                    assert!((side / 4..=3 * side / 4 + 15).contains(&delta));
                    let reach = side / 4 - 16;
                    assert!(delta >= reach && delta + reach < side);
                    if side >= 1024 {
                        assert!(delta >= 225 && delta + 225 < side);
                    }
                }
            }
        }
    }
}

#[test]
fn highlands_camera_estimate_tracks_surface_only_while_nearby() {
    let mut grid = super::Grid {
        density: vec![0; 4 * super::SIDE.pow(2)],
        map: vec![],
        foundation: None,
    };
    let origin = IVec3::new(-2, -2, -2);
    for y in -2..2 {
        for x in -2..=0 {
            for z in -2..=0 {
                let index = super::grid_index(IVec3::new(x, y, z) - origin).unwrap();
                // Sloping plane with Y intersection (X + Z) / 4.
                let v = x + z - 4 * y;
                grid.density[index] = v as u16 as u32 | 0xabcd_0000;
            }
        }
    }
    for x in [-1025, -1024, -1023, -127, -1] {
        let p = IVec3::new(x, 64, -1024);
        let h = ground_estimate(p, origin, &grid);
        assert_eq!(h, Some((x - 1024) >> 2));
        let here = anchor(p, Vec3::X, h, 2048);
        assert_eq!(here[3], 2048);
        assert_eq!(here, anchor(p + IVec3::Y * 384, Vec3::X, h, 2048));
        assert_eq!(anchor(p, Vec3::X, None, 2048)[3], 0);
        assert_eq!(anchor(p, Vec3::X, Some(-4096), 2048)[3], 0);
    }
}

#[test]
fn highlands_camera_cache_survives_six_metre_crossing_and_torus_wrap() {
    let eye = IVec3::new(-1, 6 * 16 - frontier_world::highlands::DATUM, 127);
    let h = Some(eye.y - 34);
    assert_eq!(anchor(eye, Vec3::X, h, 2048), anchor(eye - IVec3::Y, Vec3::X, h, 2048));
    for first in (-4112..=-3856).step_by(16) {
        let last = first + PATCH as i32 - 1;
        let mut used = std::collections::HashSet::new();
        for tile in (first >> 6)..=(last >> 6) {
            let representative = (tile * 64).max(first);
            assert!((first..=last).contains(&representative));
            assert!(used.insert(tile & 63));
        }
        for slab in -6..127 {
            let mut words = std::collections::HashSet::new();
            for band in 0..16 {
                assert!(words.insert((8 * slab + band) & 15));
            }
        }
    }
}

#[test]
fn highlands_camera_column_pointers_preserve_both_sides_of_a_seam() {
    for offset in [1usize, 19, ATLAS_VARIANTS * AREA] {
        for lift in -256i32..=511 {
            for presence in 1..=3 {
                let code = (lift << 22) | (presence << 20) | offset as i32;
                assert_eq!(code >> 22, lift);
                assert_eq!(code as usize & 0xfffff, offset);
                assert_eq!((code >> 20) & 3, presence);
                for layer in 0..=1 {
                    let column = (code >> 22) - 256 * layer;
                    assert_eq!(column, lift - 256 * layer);
                }
            }
        }
    }
    for origin in [-2 * PATCH as i32, -16, 0, 48] {
        for y in -7i32..130 {
            let mut words = std::collections::HashSet::new();
            for slab in [y, y + 1] {
                for z in [origin, origin + PATCH as i32 - 16] {
                    for x in [origin, origin + PATCH as i32 - 16] {
                        let tx = x as usize & (PATCH - 1);
                        let tz = z as usize & (PATCH - 1);
                        let slot = tx + PATCH * tz;
                        assert!(slot < PATCH * PATCH);
                        assert_eq!(words.insert(slot), slab == y);
                        for level in [2, 4] {
                            let offset = PATCH * PATCH +
                                if level == 2 { 0 } else { 16 * (PATCH / 4).pow(2) };
                            let side = PATCH >> level;
                            for j in 0..8 {
                                let plane = (slab as usize & 1) * 8 + j;
                                let index = offset + (tx >> level) + side * ((tz >> level) + side * plane);
                                assert!(index < mask_words(PATCH) && words.insert(index));
                            }
                        }
                    }
                }
            }
        }
    }
}

/// Insert sparse columns, followed by their absolute offsets. Keep all
/// original page pointers and all end-relative suffix offsets intact.
pub(super) fn add_columns(atlas: &mut Vec<u32>) {
    let suffix = atlas.split_off(atlas.len() - ATLAS_VARIANTS - SURF);
    let mut offsets = vec![0; ATLAS_VARIANTS * AREA];
    let mut columns = vec![[0u32; HEIGHT_WORDS]; AREA];
    for kind in 0..ATLAS_VARIANTS {
        columns.fill([0; HEIGHT_WORDS]);
        Site::visit_model(kind, atlas, |p, _| {
            let i = (p.x + 56) as usize + SIDE * (p.z + 56) as usize;
            columns[i][p.y as usize / 32] |= 1 << (p.y & 31);
        });
        for (i, words) in columns.iter().enumerate() {
            if *words != [0; HEIGHT_WORDS] {
                offsets[kind * AREA + i] = u32::try_from(atlas.len()).unwrap();
                atlas.extend_from_slice(words);
            }
        }
    }
    atlas.extend(offsets);
    atlas.extend(suffix);
}

#[test]
fn highlands_camera_sparse_columns_match_every_model_and_leave_offsets_intact() {
    let original = super::atlas();
    let mut packed = original.to_vec();
    add_columns(&mut packed);
    let end = packed.len() - SURF - ATLAS_VARIANTS;
    let offset = end - ATLAS_VARIANTS * AREA;
    let start = original.len() - SURF - ATLAS_VARIANTS;
    assert_eq!(&packed[..start], &original[..start]);
    assert_eq!(&packed[end..], &original[start..]);
    for kind in 0..ATLAS_VARIANTS {
        let mut count = 0;
        let mut radius = 0;
        let mut disk = 0;
        Site::visit_model(kind, original, |p, _| {
            radius = radius.max(p.x.abs().max(p.z.abs()));
            disk = disk.max(p.x * p.x + p.z * p.z);
            let i = (p.x + 56) as usize + SIDE * (p.z + 56) as usize;
            let block = packed[offset + kind * AREA + i] as usize;
            assert!((start..offset).contains(&block));
            assert_ne!(packed[block + p.y as usize / 32] & (1 << (p.y & 31)), 0);
            count += 1;
        });
        let mut bits = 0;
        for &b in &packed[offset + kind * AREA..offset + (kind + 1) * AREA] {
            if b > 0 {
                bits += packed[b as usize..][..HEIGHT_WORDS].iter().map(|v| v.count_ones()).sum::<u32>();
            }
        }
        assert_eq!(bits, count);
        assert_eq!(original[original.len() - ATLAS_VARIANTS + kind] & 255, radius as u32);
        println!("native_profile {kind} cells={count} box={radius} radius2={disk}");
    }
}
