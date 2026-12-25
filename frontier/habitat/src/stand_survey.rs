//! Regression survey of the narrow tree band in the low river terrace view.
//! The observer exists only in habitat unit tests. Capture the real native
//! eligibility inputs even for stands which the final draw rejects.
use super::{climate, Audit, IVec3, UNIT};
use crate::field::{Sampler, LAST};
use frontier_world::highlands;
use glam::DVec3;

#[derive(Clone, Copy)]
struct Draw {
    patch: IVec3,
    h: u32,
    conditions: [i32; 4],
    scores: [i32; 3],
}

thread_local! {
    static LAST_DRAW: std::cell::Cell<Option<Draw>> = const { std::cell::Cell::new(None) };
}

pub(super) fn note(patch: IVec3, h: u32, conditions: [i32; 4], scores: [i32; 3]) {
    LAST_DRAW.set(Some(Draw { patch, h, conditions, scores }));
}

// Approximate the ground under a survey pixel. This selects test sites,
// not a visibility reference. Step eight metres along the forward axis,
// then bracket a surface with the full signed field at native precision.
fn terrace(sampler: &mut Sampler, x: i32, y: i32) -> Option<IVec3> {
    let eye = DVec3::new(26569.16, 445.75 - 90., -5632.64);
    let forward = DVec3::new(-0.54639095, -0.54488784, 0.63604569);
    let right = forward.cross(DVec3::Y).normalize();
    let up = right.cross(forward);
    let focal = 360. / 30f64.to_radians().tan();
    let d = forward + (right * (f64::from(x) - 639.5) + up * (359.5 - f64::from(y))) / focal;
    let point = |t: i32| (eye * 16. + d * f64::from(t)).floor().as_ivec3();
    for mut hi in (128..=1800 * 16).step_by(128) {
        let p = point(hi).to_array();
        if sampler.partial(p, 8) <= -3528 || sampler.partial(p, LAST) <= 0 {
            continue;
        }
        let mut lo = hi - 128;
        while hi - lo > 1 {
            let mid = (hi + lo) >> 1;
            if sampler.partial(point(mid).to_array(), LAST) > 0 {
                hi = mid;
            } else {
                lo = mid;
            }
        }
        return Some(point(hi));
    }
    None
}

#[test]
#[ignore = "requires FRONTIER_EARTH=1"]
fn highlands_local_climate_terrace_trees_follow_the_native_draw() {
    assert!(crate::field::earth::enabled());
    let recipe = highlands::recipe(3563545190);
    let origin = IVec3::new(415 - 112, -24, -89 - 112);
    let mut grid = Vec::new();
    climate(origin, &mut grid, recipe.seed);
    let audit = Audit { recipe, origin, climate: &grid, atlas: &[] };
    let mut sampler = Sampler::new(recipe);
    let mut counts = [0; 2];
    // In a 1280x720 view, the left-hand band is around y=260. Contrast
    // the same angular strip on both sides. Count each owner once per row.
    println!("terrace y candidates trees passed no_area no_grove no_shelter no_rain dry cold mean_m area% grove% rain% heat%");
    for y in (152..=368).step_by(8) {
        let mut seen = std::collections::BTreeSet::new();
        let mut row = [0i32; 14];
        for x in (112..=535).step_by(9) {
            let Some(p) = terrace(&mut sampler, x, y) else { continue };
            let key = audit.site_key(p);
            if !seen.insert((key.x, key.z)) { continue; }
            let mut last = false;
            let mut nearest: Option<(Draw, bool)> = None;
            for j in -1..=1 {
                let k = key + IVec3::Y * j;
                LAST_DRAW.take();
                let live = audit.site(k, &mut sampler);
                assert!(!last || live.is_none(), "adjacent stand owners at {k:?}");
                last = live.is_some();
                let tree = live.is_some_and(|s| s.is_tree());
                let Some(draw) = LAST_DRAW.take() else {
                    assert!(!tree, "tree without a draw at {k:?}");
                    continue;
                };
                if let Some(s) = live {
                    assert_eq!(audit.site_key(s.root), k);
                }
                if nearest.is_none_or(|(d, _)| (draw.patch.y - p.y).abs() < (d.patch.y - p.y).abs()) {
                    nearest = Some((draw, tree));
                }
            }
            let Some((draw, tree)) = nearest else { continue };
            if (draw.h >> 8) & 15 < 4 { continue; }
            let [area, grove, wet, warmth] = draw.conditions;
            let [sites, floor, cap] = draw.scores;
            let threshold = (draw.h >> 24) as i32 * UNIT;
            let accepts = |d: i32| i32::from(threshold <= d.max(floor).min(cap));
            let bare = sites - 688 * ((25 * area + 65 * grove) / 100);
            assert!(!tree || accepts(sites) == 1, "unearned tree at {key:?}");
            // Counterfactuals hold the actual nursery floor, capacity,
            // stand, weather and draw fixed. Remove one adult term only.
            let values = [
                1, i32::from(tree), accepts(sites),
                accepts(bare + 688 * (65 * grove / 100)),
                accepts(bare + 688 * (25 * area / 100)),
                accepts(bare), accepts(sites - 574 * wet),
                i32::from(100 * wet < -20 * UNIT && 100 * warmth > 54 * UNIT),
                i32::from(100 * warmth < 10 * UNIT),
                (draw.patch.y + highlands::DATUM) >> 4,
                25 * area / UNIT, 100 * grove / UNIT, 100 * wet / UNIT, 100 * warmth / UNIT,
            ];
            for (sum, value) in row.iter_mut().zip(values) { *sum += value; }
        }
        let n = row[0].max(1);
        for total in &mut row[9..] { *total /= n; }
        counts[0] += row[0];
        counts[1] += row[1];
        println!("terrace {y} {row:?}");
    }
    assert!(counts[0] > 0 && counts[1] > 0 && counts[1] < counts[0], "fixture lost the grove margin {counts:?}");
}
