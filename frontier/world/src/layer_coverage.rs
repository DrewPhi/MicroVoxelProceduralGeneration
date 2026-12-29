//! First-visible radiance intervals for ordered slabs with uniform emission.
//! The diagnostic uses 0..255 as *linear* units. No tone mapping or history.
use super::{earth, native, project, sample, Coverage, Edit, Mask, Sampler, Work, LAST, N};

struct Layer {
    cover: Coverage,
    intensity: u32,
}

fn exact(mask: Mask, intensity: u32) -> Layer {
    Layer {
        cover: Coverage {
            certain: mask,
            possible: mask,
        },
        intensity,
    }
}

// Layer cake integral. At each distinct intensity threshold, propagate
// possible and guaranteed brightness from back to front. An uncertain
// blocker costs nothing where the background has the same brightness.
// Keep all masks aligned until the last popcount.
fn bounds(front_to_back: &[Layer], sky: u32) -> [u32; 2] {
    let mut levels: Vec<_> = front_to_back.iter().map(|l| l.intensity).collect();
    levels.push(sky);
    levels.sort_unstable();
    levels.dedup();
    let mut sum = [0; 2];
    let mut last = 0;
    for level in levels {
        for y in 0..N {
            let mut lo = if sky >= level { u128::MAX } else { 0 };
            let mut hi = lo;
            for l in front_to_back.iter().rev() {
                if l.intensity >= level {
                    lo |= l.cover.certain[y];
                    hi |= l.cover.possible[y];
                } else {
                    lo &= !l.cover.possible[y];
                    hi &= !l.cover.certain[y];
                }
            }
            sum[0] += (level - last) * lo.count_ones();
            sum[1] += (level - last) * hi.count_ones();
        }
        last = level;
    }
    sum
}

#[test]
#[ignore = "run ./eval quick optics"]
fn correlated_screens_and_wire() {
    let a = || exact([0x33333333333333333333333333333333; N], 0);
    let b = || exact([0x55555555555555555555555555555555; N], 0);
    let c = |m| exact([m; N], 0);
    let all = N as u32 * N as u32 * 255;
    assert_eq!(bounds(&[a(), a()], 255), [all / 2; 2]);
    assert_eq!(bounds(&[a(), c(!a().cover.certain[0])], 255), [0; 2]);
    // Same individual and pairwise coverage, different triple intersection.
    let parity = 0x66666666666666666666666666666666u128;
    assert_eq!(bounds(&[a(), b(), c(parity)], 255), [all / 4; 2]);
    assert_eq!(bounds(&[a(), b(), c(!parity)], 255), [0; 2]);
    assert_eq!(bounds(&[exact([1; N], 255)], 0), [N as u32 * 255; 2]);
    let unknown = Layer {
        cover: Coverage {
            certain: [0; N],
            possible: [u128::MAX; N],
        },
        intensity: 128,
    };
    assert_eq!(bounds(&[unknown], 128), [N as u32 * N as u32 * 128; 2]);
}

#[test]
#[ignore = "requires Earth. Run ./eval quick optics"]
fn edited_earth_first_visible_layer() {
    assert!(earth::enabled());
    let mut counts = [0; 4];
    let mut total = 0;
    for seed in [0, 1, 1139517886, 3744885251, u32::MAX] {
        let mut field = Sampler::new(crate::highlands::recipe(seed.into()));
        let [x, y, z] = sample(&mut field, [-3001, 542]);
        let origins = [[x, y, z], [x, y, z + 128], [x, y, z + 256]];
        let colors = [14, 210, 37];
        // A through cut across the first two blocks, then a one-cell
        // upright, then a window cut into that upright. The far block
        // and sky can become visible through any newly cleared cell.
        let edits = [
            Edit {
                lo: [16, 32, 0],
                hi: [112, 88, N],
                fill: false,
            },
            Edit {
                lo: [53, 0, 1],
                hi: [54, N, 2],
                fill: true,
            },
            Edit {
                lo: [53, 41, 1],
                hi: [54, 68, 2],
                fill: false,
            },
        ];
        for step in 0..=edits.len() {
            let active = [&edits[..step], &edits[..step.min(1)], &edits[..0]];
            let masks: [_; 3] = std::array::from_fn(|i| native(&mut field, origins[i], active[i]));
            let mut reference = 0;
            for j in 0..N {
                for k in 0..N {
                    reference += masks
                        .iter()
                        .position(|m| m[j] & (1 << k) != 0)
                        .map_or(255, |i| colors[i]);
                }
            }
            let mut chosen = false;
            for (bin, level) in [8, 7, 5, LAST].into_iter().enumerate() {
                let layers: [_; 3] = std::array::from_fn(|i| {
                    let mut cover = project(&mut field, origins[i], level, &mut Work::default());
                    cover.repair(&mut field, origins[i], active[i]);
                    Layer {
                        cover,
                        intensity: colors[i],
                    }
                });
                let [lo, hi] = bounds(&layers, 255);
                assert!((lo..=hi).contains(&reference));
                if level == LAST {
                    assert_eq!(lo, hi);
                }
                if !chosen && hi - lo <= (N * N) as u32 {
                    counts[bin] += 1;
                    chosen = true;
                }
            }
            total += 1;
        }
    }
    assert_eq!(counts.iter().sum::<usize>(), total);
    println!("Three-slab linear radiance, {total} states. First interval width <= 1/255 at 16/8/2/0.5 m: {counts:?}");
}
