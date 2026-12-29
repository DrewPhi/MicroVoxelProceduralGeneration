//! Native understorey shared with the trace.wgsl coverPigment kernel.
//! A shoot occupies only cells with an uninterrupted path down to soil.
//! No instances are stored, including in the simulation.
use super::{field, habitat};
use frontier_world::{vegetation::PlantVoxel, Cell, Material, World};
use glam::IVec3;

fn climate(a: &habitat::Audit<'_>, p: IVec3) -> [i32; 2] {
    let c = (p >> 13u32) - (a.origin >> 3u32);
    let i = (c.x + 30 * c.z) as usize;
    let x = (p.x & 8191) >> 5;
    let z = (p.z & 8191) >> 5;
    [8, 24].map(|shift| {
        let at = |offset: usize| ((a.climate[i + offset] >> shift) & 255u32) as i32;
        let row = |j| at(j) * (256 - x) + at(j + 1) * x;
        (row(0) * (256 - z) + row(30) * z) >> 16
    })
}

// Moisture above the dry meadow threshold extends stems by up to six
// levels. Use the full fixed-point value in both generators. The GPU's
// coarser per-stencil reach bound is only used for empty-space proofs.
fn shoot_bonus(wet: i32) -> i32 {
    (12 * (wet - 64)).clamp(0, 6 * 256)
}

// The signed field measures rock, not metres. In a shallow vertical
// gradient the same density interval can span several times the
// intended shoot height. Clip to a physical height in native cells.
const MAX_SHOOT: i32 = 11;

/// Dilate an 8 x 24 slice vertically towards the sky, keeping only the
/// top page. Each byte is a horizontal row and each bit a native X column.
/// The range is exactly 1..=MAX_SHOOT below, including on a page boundary.
pub(super) fn above_rock(top: u64, middle: u64, bottom: u64) -> u64 {
    const _: () = assert!(MAX_SHOOT >= 8 && MAX_SHOOT <= 16);
    let upper = (u128::from(top) << 64) | u128::from(middle);
    let lower = (u128::from(middle) << 64) | u128::from(bottom);
    let mut mask = 0;
    for step in 1..=8 {
        mask |= (upper >> (64 - 8 * step)) as u64;
    }
    for step in 9..=MAX_SHOOT {
        mask |= (lower >> (128 - 8 * step)) as u64;
    }
    mask
}

#[test]
fn earth_shoot_excavation_reach_is_exact_across_three_pages() {
    for y in 0..24 {
        for x in 0..8 {
            let mut pages = [0u64; 3];
            pages[y / 8] = 1 << (8 * (y % 8) + x);
            let mask = above_rock(pages[2], pages[1], pages[0]);
            let mut expected = 0;
            for row in 16..24 {
                if y < row && row <= y + MAX_SHOOT as usize {
                    expected |= 1_u64 << ((row-16)*8 + x);
                }
            }
            assert_eq!(mask, expected);
        }
    }
}

fn flower_height(limit: i32, rank: i32) -> i32 {
    limit - ((5 - rank).max(0) * (limit - 1) + 5) / 10
}

// Proposals can occupy every XZ phase, including either side of a
// quarter-metre boundary. Only the one to four sites whose boxes
// touch this column can contribute a petal. An overlap belongs to the
// nearest centre, with a deterministic tie break. Neither candidate
// selection nor the resulting stem reach depends on the query height.
fn flower_site(recipe: field::Recipe, col: IVec3, flush: i32, water: i32) -> (i32, u32) {
    let mut best = (3, 0);
    if flush <= 0 {
        return best;
    }
    for z in ((col.z - 1) >> 2)..=((col.z + 1) >> 2) {
        for x in ((col.x - 1) >> 2)..=((col.x + 1) >> 2) {
            let site = recipe.site_hash([x, 0, z], 272);
            if ((site >> 8) & 255) as i32 >= flush {
                continue;
            }
            let dx = col.x - (4 * x + ((site >> 16) & 3) as i32);
            let dz = col.z - (4 * z + ((site >> 18) & 3) as i32);
            let distance = dx * dx + dz * dz;
            let spike = water > 102 + ((site >> 24) & 127) as i32 && site & 64 == 0;
            let radius = if spike { 0 } else { 1 + ((site >> 7) & 1) as i32 };
            if distance <= radius {
                best = best.min((distance, site));
            }
        }
    }
    best
}

// One fixed-point slope cost at each shared 16 m control. Center the
// difference across the control. At a 64 m face, the two bricks do not
// own each other's interior knots, so use the shared 64 m stencil for
// the face-normal component. Its units of density per cell are the same.
fn soil_cost(sampler: &mut field::Sampler, q: IVec3) -> i32 {
    let f = q & IVec3::splat(3);
    let mut delta = IVec3::ZERO;
    for (axis, d) in [IVec3::X, IVec3::Y, IVec3::Z].into_iter().enumerate() {
        if f[axis] != 0 {
            let mut at = |v: IVec3| (sampler.partial((v * 256).to_array(), 8) / 256) as i32;
            delta[axis] = at(q + d) - at(q - d);
        } else {
            let mut total = 0;
            for j in 0..8 {
                let b = IVec3::new(j & 1, (j >> 1) & 1, j >> 2);
                let w = IVec3::splat(4) - f + b * (f * 2 - 4);
                let weight = w.x * w.y * w.z;
                if weight > 0 {
                    let c = (q >> 2u32) + b;
                    let mut at = |v: IVec3| sampler.control(v.to_array()) - v.y * field::TREND;
                    total += weight * (at(c + d) - at(c - d));
                }
            }
            delta[axis] = (total + 32) >> 6;
        }
    }
    slope_cost(delta)
}

fn slope_cost(delta: IVec3) -> i32 {
    if delta.y >= 0 {
        return 15;
    }
    let (x, z) = (delta.x.abs(), delta.z.abs());
    let slope = 32 * x.max(z) + 13 * x.min(z);
    // Round the old slope metric in units of four. Keep headroom above
    // the steepest colonisable slope so cliffs stay bare when blended.
    ((slope - 2 * delta.y) / (-4 * delta.y)).min(15)
}

// A stream survey or a collision sweep probes thousands of cells in the
// same soil stencil. Cache only immutable corner costs. No occupancy or
// edit result survives a query. Full tags also distinguish negative tiles.
#[derive(Clone, Copy)]
struct Soil {
    seed: u32,
    q: IVec3,
    costs: [i32; 8],
}

fn soil_stencil(sampler: &mut field::Sampler, q: IVec3, seed: u32) -> [i32; 8] {
    thread_local! {
        static CACHE: [std::cell::Cell<Option<Soil>>; 64] =
            const { [const { std::cell::Cell::new(None) }; 64] };
    }
    let index = (q.x & 3) + 4 * (q.z & 3) + 16 * (q.y & 3);
    CACHE.with(|cache| {
        let slot = &cache[index as usize];
        if let Some(s) = slot.get() {
            if s.q == q && s.seed == seed {
                return s.costs;
            }
        }
        let costs = std::array::from_fn(|i| {
            let n = i as i32;
            soil_cost(sampler, q + IVec3::new(n & 1, n >> 2, (n >> 1) & 1))
        });
        slot.set(Some(Soil { seed, q, costs }));
        costs
    })
}

// The trilinear interpolant along a stem is affine. Its margin must be
// strictly positive in every air cell down to the root. The second
// component is the margin's change per cell of ascent inside this cube.
fn soil_margin(sampler: &mut field::Sampler, p: IVec3, site: u32, seed: u32) -> [i32; 2] {
    let costs = soil_stencil(sampler, p >> 8u32, seed);
    let f = p & IVec3::splat(255);
    let [lo, hi] = [0, 1].map(|y| {
        let mut total = 0;
        for i in 0..4 {
            let x = i & 1;
            let z = i >> 1;
            let wx = if x == 0 { 256 - f.x } else { f.x };
            let wz = if z == 0 { 256 - f.z } else { f.z };
            total += wx * wz * costs[4 * y + i];
        }
        total
    });
    let tolerance = 13 + ((site >> 19) & 31) as i32;
    [(tolerance << 22) - lo * 256 + (lo - hi) * f.y, lo - hi]
}

/// Probe ground cover after excluding any atlas site. The optional world
/// supplies edits to the supporting column. Use `World::material` for the
/// final material, which also accounts for an edit at the queried cell.
pub fn shoot(
    a: &habitat::Audit<'_>,
    sampler: &mut field::Sampler,
    p: IVec3,
    cell: Cell,
    world: Option<&World>,
) -> Option<PlantVoxel> {
    if !field::earth::enabled() || p.y <= -1440 || p.y >= 32768 {
        return None;
    }
    let col = p.with_y(0);
    let h = a.recipe.site_hash(col.to_array(), 271);
    // A blade's viability is independent of the placement lattice of flowers.
    let blade = h.wrapping_mul(0x9e37_79b9);
    let draw = (h & 255) as i32;
    if draw >= 225 {
        return None;
    }
    // Reject air and solid interiors before sampling climate or the
    // detail bands. Zero density is air, including at the lower bound.
    let [neg, pos, _] = field::earth_remainder(8).map(i64::from);
    let coarse = sampler.partial(p.to_array(), 8);
    if coarse <= -pos - 11 * 896 || coarse > neg {
        return None;
    }
    let [heat, wet] = climate(a, p);
    if wet < 26 || heat < 18 {
        return None;
    }
    let thermal = heat - (p.y + 1120).max(0) / 157;
    if thermal < 10 || draw >= 225.min(thermal * 5) {
        return None;
    }
    let bonus = (shoot_bonus(wet) + (h >> 24) as i32) >> 8;
    let limit = 5 + bonus;
    debug_assert!(limit <= MAX_SHOOT);
    if coarse <= -pos - i64::from(limit * 896) {
        return None;
    }
    let noise = |d: IVec3, k| a.recipe.habitat_scalar((col + d).to_array(), k);
    let growth = noise(IVec3::new(853, 198, 738), 9) >> 8;
    let tuft = noise(IVec3::new(109, 41, 57), 5) >> 5;
    let stand = noise(IVec3::new(711, 1179, 5513), 11) >> 10;
    let rain = wet + growth / 3 + tuft / 3;
    // Light released in gaps between groves lets flowering shoots
    // displace taller grasses. Keep the draw horizontal along a stem.
    let opening = ((-stand - growth / 2 - 18) * 3).clamp(0, 154);
    let flush = (wet - 40).min(206 - wet) * 5;
    let colony = opening.min(flush.max(0));
    let cover = (27 + rain + tuft + stand / 3 + colony / 2 + ((h >> 10) & 63) as i32).clamp(0, 225);
    if draw >= cover || rain < 31 {
        return None;
    }
    let mut height = 2 + ((h >> 8) & 3) as i32 + ((rain + tuft - 54) / 33).clamp(0, bonus.min(5));
    let chance = flush.min((24 - growth - stand - tuft + colony).clamp(0, 216));
    let (distance, site) = flower_site(a.recipe, col, chance, rain + stand / 4);
    let spike = rain + stand / 4 > 102 + ((site >> 24) & 127) as i32 && site & 64 == 0;
    let petals = distance < 3;
    let centre = distance == 0;
    if petals {
        let rank = ((site >> 20) & 3) as i32
            + ((rain - 79) / 40).clamp(0, 2)
            + i32::from(centre)
            + 2 * i32::from(spike)
            + colony / 54;
        height = flower_height(limit, rank);
    } else if rain > 145 {
        height = limit.min(height + 2 * i32::from(blade & 0x3000 == 0));
    }
    // Stagger the rim within a density step. The reach remains below
    // the full, integral height used by the shared terrain certificates.
    let rim = if petals && !centre {
        212 * distance + ((blade >> 5) & 511) as i32
    } else {
        0
    };
    let reach = i64::from(height * 896 - rim);
    let density = sampler.partial(p.to_array(), field::LAST);
    if density <= -reach || density > 0 {
        return None;
    }
    let mut margin = soil_margin(sampler, p, blade, a.recipe.seed);
    if margin[0] <= 0 {
        return None;
    }
    let mut rise_from_ground = 0;
    for j in 1..=height {
        let q = p - IVec3::Y * j;
        if q.y < -1440 {
            return None;
        }
        let soil = sampler.partial(q.to_array(), field::LAST);
        if soil <= -reach {
            return None;
        }
        if let Some(world) = world {
            if matches!(
                world
                    .cell_overrides(Cell {
                        y: cell.y - i64::from(j),
                        ..cell
                    })
                    .0,
                Some(Material::Air | Material::Water)
            ) {
                return None;
            }
        }
        if soil > 0 {
            rise_from_ground = j;
            break;
        }
        if q.y & 255 == 255 {
            margin = soil_margin(sampler, q, blade, a.recipe.seed);
        } else {
            margin[0] -= margin[1];
        }
        if margin[0] <= 0 {
            return None;
        }
    }
    if rise_from_ground == 0 {
        return None;
    }
    let head = if spike { 2580 } else if centre { 1320 } else { 872 };
    let depth = (reach - 896).min(i64::from(head + colony * 2));
    let head_cells = if spike { 3 } else if centre && colony >= 96 { 2 } else { 1 };
    let tip = petals
        && (density <= depth - reach || rise_from_ground > (height - head_cells).max(1))
        && thermal > 24 && thermal < 225;
    let rise = 1 + (-density as i32) / 896;
    let tone = ((h >> 16) & 15) as i32;
    let mut rgb = [11 + tone, 27 + tone, 4 + tone / 3];
    let dry = (109 - rain).clamp(0, 36);
    let damp = (rain - 139).clamp(0, 36);
    let straw = [53 + tone, 43 + tone, 9 + tone / 2];
    let fern = [5 + tone / 2, 24 + tone, 7 + tone / 3];
    let chill = thermal + stand / 4 + growth / 6 + tuft / 4 + tone - 8;
    let fall = (65 - chill).clamp(0, 42);
    let amber = if tuft + growth > 0 {
        [112, 56, 14]
    } else {
        [84, 25, 5]
    };
    for k in 0..3 {
        let green = (rgb[k] * (36 - dry - damp) + dry * straw[k] + damp * fern[k]) / 36;
        rgb[k] = (green * (42 - fall) + amber[k] * fall) / 42;
    }
    if tip {
        let niche = rain + tuft / 2 - thermal / 4 + (site >> 28) as i32
            + ((site >> 20) & 15) as i32 - 7;
        rgb = if stand + tuft > -16 {
            [243, 88, 3]
        } else {
            [183, 13, 2]
        };
        if niche > 64 {
            rgb = [246, 170, 15];
        }
        if niche > 88 {
            rgb = if growth > -16 {
                [113, 52, 164]
            } else {
                [48, 19, 132]
            };
        }
        if thermal + (((site >> 1) & 15) as i32) < 86 {
            rgb = [157, 18, 54];
        }
        if site >> 28 == 0 || niche > 135 {
            rgb = [218, 204, 161];
        }
        if spike {
            let bud = (3 + rise - height).clamp(0, 3);
            for k in 0..3 {
                rgb[k] = (rgb[k] * (9 - bud) + [211, 152, 223][k] * bud) / 9;
            }
        } else if centre {
            rgb = if niche > 88 {
                [249, 135, 10]
            } else {
                [51, 14, 1]
            };
        }
    } else {
        rgb = rgb.map(|v| v * (4 + rise * 7 / height) / 9);
    }
    Some(PlantVoxel {
        cell,
        material: if tip {
            Material::Flower
        } else {
            Material::Leaf
        },
        color: rgb.map(|v| v as f32 / 255.),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use frontier_world::highlands;

    #[test]
    fn shoot_band_flower_sites_use_all_phases_and_cross_boundaries() {
        let mut phases = [0; 16];
        let mut crossing = 0;
        let mut ties = 0;
        for seed in [0, 44, 3744885251, u32::MAX as u64] {
            let recipe = highlands::recipe(seed);
            // Independently stamp each flower disc onto a patch crossing
            // the origin. Compare every cell to the inverse point query.
            for (chance, water) in [(0, 32), (123, 188), (216, 85)] {
                let mut patch = vec![(3i32, 0u32); 128 * 128];
                for z in -17..=16 {
                    for x in -17..=16 {
                        let h = recipe.site_hash([x, 0, z], 272);
                        if ((h >> 8) & 255) as i32 >= chance {
                            continue;
                        }
                        let centre = (h >> 16) & 15;
                        let cx = 4 * x + (centre % 4) as i32;
                        let cz = 4 * z + (centre / 4) as i32;
                        phases[centre as usize] += 1;
                        let spike = h & 64 == 0 && water - 102 > ((h >> 24) & 127) as i32;
                        for dz in -1..=1 {
                            for dx in -1..=1 {
                                let d = dx * dx + dz * dz;
                                if (spike && d > 0) || (d == 2 && h & 128 == 0) {
                                    continue;
                                }
                                let (u, v) = (cx + dx, cz + dz);
                                crossing += usize::from((u >> 2, v >> 2) != (x, z));
                                if (-64..64).contains(&u) && (-64..64).contains(&v) {
                                    let i = (u + 64 + 128 * (v + 64)) as usize;
                                    ties += usize::from(patch[i].0 == d);
                                    patch[i] = patch[i].min((d, h));
                                }
                            }
                        }
                    }
                }
                for (i, expected) in patch.into_iter().enumerate() {
                    let col = IVec3::new(i as i32 % 128 - 64, 0, i as i32 / 128 - 64);
                    assert_eq!(flower_site(recipe, col, chance, water), expected);
                }
            }
        }
        assert!(phases.into_iter().all(|n| n > 180));
        assert!(crossing > 1024 && ties > 64);
    }

    #[test]
    fn shoot_band_bounds_extreme_bilinear_climates() {
        // A bilinear field on each 16 m square has extrema at corners.
        // Before flooring, each difference from the centre is linear in
        // the four climate samples. Check every extreme assignment and
        // every 16 m phase within a negative 512 m climate interval.
        for pattern in 0..16 {
            let mut grid = [0u32; 32];
            for (i, index) in [0, 1, 30, 31].into_iter().enumerate() {
                if pattern & (1 << i) != 0 {
                    grid[index] = 255 << 24;
                }
            }
            let a = habitat::Audit {
                recipe: highlands::recipe(44),
                origin: IVec3::new(-8, -24, -8),
                climate: &grid,
                atlas: &[],
            };
            for x in -32..0 {
                for z in -32..0 {
                    let base = IVec3::new(x, 0, z) * 256;
                    let upper = climate(&a, base + IVec3::splat(128))[1] + 8;
                    for dx in [0, 255] {
                        for dz in [0, 255] {
                            let p = base + IVec3::new(dx, 0, dz);
                            assert!(climate(&a, p)[1] <= upper);
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn shoot_band_includes_every_stochastic_height() {
        for wet in 0..=255 {
            let level = (shoot_bonus(wet) + 511) >> 9;
            assert!((0..=3).contains(&level));
            for draw in 0..=255 {
                let bonus = (shoot_bonus(wet) + draw) >> 8;
                let limit = 5 + bonus;
                assert!((5..=5 + 2 * level).contains(&limit));
                assert!(2 + 3 + bonus.min(5) <= limit);
                for rank in 0..=10 {
                    let height = flower_height(limit, rank);
                    assert!((3..=limit).contains(&height));
                    if wet >= 192 {
                        assert_eq!(height, (6 + rank).min(11));
                    }
                }
            }
        }
    }

    #[test]
    fn soil_cache_handles_seed_changes_and_coordinate_collisions() {
        let origin = IVec3::new(-3299, 36, 3321);
        for (seed, q) in [(44, origin), (45, origin), (44, origin - IVec3::X * 4), (44, origin)] {
            let mut sampler = field::Sampler::new(highlands::recipe(seed));
            let cached = soil_stencil(&mut sampler, q, seed as u32);
            for (i, cost) in cached.into_iter().enumerate() {
                let n = i as i32;
                let vertex = q + IVec3::new(n & 1, n >> 2, (n >> 1) & 1);
                assert_eq!(cost, soil_cost(&mut sampler, vertex));
            }
        }
    }

    #[test]
    fn soil_margin_is_continuous_across_control_and_brick_faces() {
        let mut sampler = field::Sampler::new(highlands::recipe(44));
        // Seed 44 cave, including the 666 m plane through the old seam.
        for (p, axis) in [
            (IVec3::new(-844800, 8936, 850314), IVec3::X),
            (IVec3::new(-844471, 9216, 850349), IVec3::Y),
            (IVec3::new(-844783, 8882, 849920), IVec3::Z),
        ] {
            for j in -4..=4 {
                let face = p + axis * (j * 256);
                let [left, dy] = soil_margin(&mut sampler, face - axis, 0, 44);
                let [right, _] = soil_margin(&mut sampler, face, 0, 44);
                // A one-cell step blends two 0..15 costs over 256 cells.
                assert!((right - left).abs() <= 15 * 65536);
                if axis == IVec3::Y {
                    assert_eq!(right, left + dy);
                }
            }
        }
    }

    #[test]
    #[ignore = "requires FRONTIER_EARTH=1"]
    fn earth_shoot_support_intervals_retain_every_rock_crossing() {
        assert!(field::earth::enabled());
        let mut sampler = field::Sampler::new(highlands::recipe(0x03ed_f01d));
        // Recenter the sign threshold to exercise an interval near a
        // surface even in entirely solid or vacant portions of a cliff.
        // Every derivative, tie and distance is from the real field.
        let mut successes = 0;
        let mut rejections = 0;
        for i in 0..4096 {
            let p = IVec3::new(i * 317 - 980221, 18 + i * 19 % 238 - 512, 453299 - i * 113 + i / 64);
            let mut column = |k| -> [i64; MAX_SHOOT as usize + 1] {
                std::array::from_fn(|j| sampler.partial((p - IVec3::Y * j as i32).to_array(), k))
            };
            let coarse = column(8);
            let full = column(field::LAST);
            let bound = coarse.windows(2).map(|v| v[1] - v[0]);
            let residual = i64::from(field::earth_remainder(8)[2]);
            let rise = (bound.clone().max().unwrap() + residual).max(1);
            let fall = (residual - bound.min().unwrap()).max(0);
            let mut j = 0;
            while j < MAX_SHOOT as usize {
                let y = p.y - j as i32 - 1;
                let extra = ((y - p.x) & 7).min((y - p.z) & 7).min(y & 7);
                let end = (j + 1 + extra as usize).min(MAX_SHOOT as usize);
                let slope = full[j + 1] - full[j];
                assert!((-fall..=rise).contains(&slope));
                for k in j + 1..=end {
                    assert_eq!(full[k] - full[k - 1], slope, "{p}, offset {k}");
                }
                j = end;
            }
            for gap in [0, 1, residual, 123, 896, 3555, 8591] {
                let density = full.map(|v| v - full[0] - gap);
                for height in 2..=i64::from(MAX_SHOOT) {
                    let last = density[height as usize];
                    if last <= 0 && last.max(-9984) <= -(height - 1 - (gap / rise).min(height - 1)) * fall {
                        // Verify the full upper bound reused for the next
                        // traversal step. Both endpoints can constrain it.
                        let end = last.max(-9984);
                        let span = ((end + height * fall + gap) / (rise + fall)).clamp(0, height - 1);
                        let top = -gap + span * rise;
                        let bottom = end + (height - 1 - span) * fall;
                        let upper = top.max(bottom).min(end + height * fall);
                        assert!(upper <= 0 && density[..=height as usize].iter().all(|&d| d <= upper));
                        let shared = upper.max(end + (i64::from(MAX_SHOOT) - height) * rise);
                        assert!(density.iter().all(|&d| d <= shared));
                        rejections += 1;
                    } else if last > 0 && -gap - (height - 1) * fall > -8960 {
                        assert!(density[..=height as usize].iter().all(|&d| d > -8960));
                        successes += 1;
                    }
                }
            }
        }
        assert!(successes > 128 && rejections > 128);
    }

    #[test]
    #[ignore = "requires FRONTIER_EARTH=1"]
    fn earth_shoot_prefix_in_certified_slabs() {
        assert!(field::earth::enabled());
        let mut checked = 0;
        let mut with_shoots = 0;
        for (seed, sample) in [
            (2715813613, IVec3::new(-6829 * 16, 406, -36959 * 16)),
            (3744885251, IVec3::new(11150 * 16, -1376, 19104 * 16)),
            (44, IVec3::new(-847733, 9212, 853629)),
        ] {
            let recipe = highlands::recipe(seed);
            let mut sampler = field::Sampler::new(recipe);
            let origin = ((sample >> 10u32) - IVec3::splat(112)).with_y(-24);
            let mut climate = Vec::new();
            habitat::climate(origin, &mut climate, recipe.seed);
            let audit = habitat::Audit { recipe, origin, climate: &climate, atlas: &[] };
            for i in 0..384 {
                let slab = (sample.y >> 8) + i % 3 - 1;
                let base = IVec3::new(sample.x + (i * 177 % 512) - 256, slab * 256,
                                      sample.z + (i * 311 % 512) - 256);
                let a = base & IVec3::splat(-256);
                let mut edge = |f: IVec3| sampler.partial((a + 256 * f).to_array(), 8) / 256;
                let residual = i64::from(field::earth_remainder(8)[2]);
                let certified = [IVec3::ZERO, IVec3::X, IVec3::Z, IVec3::X + IVec3::Z]
                    .into_iter().all(|f| edge(f) - edge(f + IVec3::Y) > residual);
                if !certified || sampler.partial(base.to_array(), field::LAST) <= 0
                    || sampler.partial((base + IVec3::Y * 256).to_array(), field::LAST) > 0 {
                    continue;
                }
                let mut floor = 0;
                for shift in (0..8).rev() {
                    let h = floor + (1 << shift);
                    if sampler.partial((base + IVec3::Y * h).to_array(), field::LAST) > 0 {
                        floor = h;
                    }
                }
                let mut stopped = false;
                let mut covered = 0;
                for y in 0..256 {
                    let p = base + IVec3::Y * y;
                    let solid = sampler.partial(p.to_array(), field::LAST) > 0;
                    assert_eq!(solid, y <= floor, "seed {seed}, {p}");
                    if solid { continue; }
                    let cell = Cell { x: p.x.into(), y: (p.y + highlands::DATUM).into(), z: p.z.into() };
                    if shoot(&audit, &mut sampler, p, cell, None).is_some() {
                        assert!(!stopped && y - floor <= MAX_SHOOT, "seed {seed}, {p}");
                        covered += 1;
                    } else {
                        stopped = true;
                    }
                }
                checked += 1;
                with_shoots += usize::from(covered > 0);
            }
        }
        assert!(checked > 32 && with_shoots > 8, "{checked}, {with_shoots}");
    }

    #[test]
    #[ignore = "requires FRONTIER_EARTH=1"]
    fn earth_stem_crosses_666m_and_breaks_at_a_native_cut() {
        assert!(field::earth::enabled());
        let recipe = highlands::recipe(44);
        let mut sampler = field::Sampler::new(recipe);
        let center = IVec3::new(-847733, 9212, 853629);
        let origin = ((center >> 10u32) - IVec3::splat(112)).with_y(-24);
        let mut climate = Vec::new();
        habitat::climate(origin, &mut climate, recipe.seed);
        let audit = habitat::Audit {
            recipe,
            origin,
            climate: &climate,
            atlas: &[],
        };
        let cell = |p: IVec3| Cell {
            x: p.x.into(),
            y: (p.y + highlands::DATUM).into(),
            z: p.z.into(),
        };
        // Keep the cut exactly on the 666 m control face even if a
        // change to the detail bands moves the soil horizontally.
        let root = (-64..=64)
            .flat_map(|z| (-64..=64).map(move |x| center + IVec3::new(x, 0, z)))
            .find(|&p| {
                sampler.partial((p - IVec3::Y).to_array(), field::LAST) > 0
                    && (0..=5).all(|j| {
                        let q = p + IVec3::Y * j;
                        shoot(&audit, &mut sampler, q, cell(q), None).is_some()
                    })
            })
            .expect("a rooted stem spanning 666 m in the seed 44 patch");
        assert_eq!((root.y + 4 + highlands::DATUM), 666 * 16);
        let mut world = World::highlands(44);
        let mut present = |j, w: &World| {
            let p = root + IVec3::Y * j;
            shoot(&audit, &mut sampler, p, cell(p), Some(w)).is_some()
        };
        // The moisture-dependent height can change. Require one complete
        // shoot both across the control face and above the intended cut.
        assert!((0..=5).all(|j| present(j, &world)));
        let tip = (6..18).find(|&j| !present(j, &world)).unwrap_or(18);
        assert!((tip..18).all(|j| !present(j, &world)));
        world.replay_terrain_edits([(cell(root + IVec3::Y * 4), Material::Air)]);
        assert!(present(3, &world));
        assert!((5..18).all(|j| !present(j, &world)));
        world.replay_terrain_edits([(cell(root - IVec3::Y), Material::Water)]);
        assert!(!present(0, &world));
    }
}

#[cfg(test)]
#[path = "flower_optics.rs"]
mod flower_optics;
