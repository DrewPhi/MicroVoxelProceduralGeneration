//! Native understorey shared with the trace.wgsl coverPigment kernel.
//! A shoot occupies only cells with an uninterrupted path down to soil.
//! No instances are stored, including in the simulation.
use super::*;
use frontier_world::{vegetation::PlantVoxel, Cell, Material};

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

fn holds_soil(sampler: &mut field::Sampler, p: IVec3, site: u32) -> bool {
    let base = p & IVec3::splat(-256);
    let mut plane = |y| {
        [0, 1, 2, 3].map(|n| {
            let knot = base + IVec3::new(n & 1, y, n >> 1) * 256;
            (sampler.partial(knot.to_array(), 8) / 256) as i32
        })
    };
    let lo = plane(0);
    let hi = plane(1);
    let [a, b, c, d] = [0, 1, 2, 3].map(|i| lo[i] + hi[i]);
    let (sx, sz) = ((b + d - a - c).abs(), (c + d - a - b).abs());
    let normal = lo.iter().sum::<i32>() - hi.iter().sum::<i32>();
    let tolerance = 13 + ((site >> 19) & 31) as i32;
    normal > 0 && 32 * sx.max(sz) + 13 * sx.min(sz) < normal * tolerance
}

pub(super) fn shoot(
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
    let site = a.recipe.site_hash((col >> 2u32).to_array(), 272);
    let draw = (h & 255) as i32;
    if draw >= 225 {
        return None;
    }
    // The fine residual has magnitude <=3776. Reject most high-air
    // queries before sampling climate and the five native octaves.
    let coarse = sampler.partial(p.to_array(), 8);
    if coarse <= -3776 - 16384 || coarse > 3776 {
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
    let noise = |d: IVec3, k: u32, scale: i32| {
        (a.recipe.habitat_noise((col + d).to_array(), k) * scale as f32).floor() as i32
    };
    let growth = noise(IVec3::new(853, 198, 738), 9, 128);
    let tuft = noise(IVec3::new(109, 41, 57), 5, 64);
    let stand = noise(IVec3::new(711, 1179, 5513), 11, 128);
    let rain = wet + growth / 3 + tuft / 3;
    // Light released in gaps between groves lets flowering shoots
    // displace taller grasses. Keep the draw horizontal along a stem.
    let opening = ((-stand - growth / 2 - 18) * 3).clamp(0, 154);
    let flush = (wet - 40).min(206 - wet) * 5;
    let colony = opening.min(flush.max(0));
    let cover = (27 + rain + tuft + stand / 3 + colony / 2 + (site & 63) as i32).clamp(0, 225);
    if draw >= cover || rain < 31 {
        return None;
    }
    let mut height = 2 + ((h >> 8) & 3) as i32 + ((rain + tuft - 54) / 33).clamp(0, 5);
    let rosette = (((site >> 8) & 255) as i32)
        < flush.min((24 - growth - stand - tuft + colony).clamp(0, 236));
    let x = (p.x & 3) - 1 - ((site >> 16) & 1) as i32;
    let z = (p.z & 3) - 1 - ((site >> 17) & 1) as i32;
    let spike = rain + stand / 4 > 102 + ((site >> 24) & 127) as i32 && site & 64 == 0;
    let radius = if spike {
        0
    } else if site & 0x4000 != 0 {
        2
    } else {
        1
    };
    let petals = rosette && x * x + z * z <= radius;
    let centre = x == 0 && z == 0;
    if petals {
        height = 11.min(
            6 + ((site >> 20) & 3) as i32
                + ((rain - 79) / 40).clamp(0, 2)
                + i32::from(centre)
                + 2 * i32::from(spike)
                + colony / 54,
        );
    } else if rain > 145 {
        let rib = if site & 4 != 0 { z } else { x };
        height = 11.min(height + 2 * i32::from(rib == 0));
    }
    let reach = i64::from(height * 896);
    let density = sampler.partial(p.to_array(), field::LAST);
    if density <= -reach || density > 0 {
        return None;
    }
    if !holds_soil(sampler, p, site) {
        return None;
    }
    let mut rooted = false;
    for j in 1..=18 {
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
            if j > (p.y & 255) + 1 && !holds_soil(sampler, q + IVec3::Y, site) {
                return None;
            }
            rooted = true;
            break;
        }
    }
    if !rooted {
        return None;
    }
    let tip = petals
        && density
            <= (if spike {
                3640
            } else if centre {
                1920
            } else {
                1420
            }) + i64::from(colony * 5)
                - reach
        && thermal > 24
        && thermal < 225;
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
        let niche = rain + tuft / 2 - thermal / 4 + (site >> 28) as i32;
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
        if thermal < 79 {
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
