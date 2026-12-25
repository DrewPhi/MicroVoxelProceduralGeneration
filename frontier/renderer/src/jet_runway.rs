//! Survey both axes on the native terrain before installing the runway.
use frontier_world::{highlands, Cell, DirtRunway};

pub(crate) fn jet_runway(seed: u64, near: [f64; 2]) -> DirtRunway {
    let height = |x: f64, z: f64| {
        let c = Cell::from_meters([x, 0., z]);
        highlands::column(seed, c.x, c.z).ground_top as f64 / 16.
    };
    let mut best = None;
    let mut state = seed;
    let mut offset = || {
        state = state
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        ((state >> 32) as i32 as f64 / 2147483648.) * 58000.
    };
    for i in 0..40 {
        let [x, z] = if i == 0 {
            near
        } else {
            [near[0] + offset(), near[1] + offset()]
        };
        for along_x in [true, false] {
            let at = |d: f64, w: f64| {
                if along_x {
                    height(x + d, z + w)
                } else {
                    height(x + w, z + d)
                }
            };
            let mut low = f64::INFINITY;
            let mut high = f64::NEG_INFINITY;
            for k in -10..=10 {
                let h = at(k as f64 * 210., 0.);
                low = low.min(h);
                high = high.max(h);
            }
            if high - low > 95. && i < 39 {
                continue;
            }
            for k in -42..=42 {
                for w in [-30., 0., 30.] {
                    let h = at(k as f64 * 50., w);
                    low = low.min(h);
                    high = high.max(h);
                }
            }
            // A continuous grade clears the local high point. Screen both
            // departure corridors with a shallow climb profile.
            let top = (high.ceil() + 2.).max(6.);
            let climb = |sign: f64| {
                let mut obstacle = 0f64;
                for k in 0..=30 {
                    let d = k as f64 * 100.;
                    for w in [-55., 0., 55.] {
                        obstacle = obstacle.max(at(sign * (2100. + d), w) - top - d * 0.065);
                    }
                }
                obstacle
            };
            let penalty = climb(1.).max(climb(-1.));
            let score =
                top - low.max(0.) + penalty * 8. + if low < 0. { 75. } else { 0. } + top * 0.003;
            if best.is_none_or(|(s, _)| score < s) {
                let c = Cell::from_meters([x, top, z]);
                let mut runway = DirtRunway::new([c.x, c.z], c.y, along_x);
                runway.paved = true;
                best = Some((score, runway));
            }
            if score < 23. {
                return best.unwrap().1;
            }
        }
    }
    best.expect("last search candidate always graded").1
}

/// Desktop Earth uses one surveyed paved site for every aircraft. Test the
/// actual column immediately outside the grade, where the uncut field resumes.
/// Never use the last rejected candidate as a fallback.
pub(crate) fn surface_runway(seed: u64, near: [f64; 2]) -> Option<DirtRunway> {
    let mut state = seed;
    let mut offset = || {
        state = state
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        ((state >> 32) as i32 as f64 / 2147483648.) * 58000.
    };
    let mut best = None;
    for i in 0..512 {
        let [x, z] = if i == 0 {
            near
        } else {
            [near[0] + offset(), near[1] + offset()]
        };
        let c = Cell::from_meters([x, 0., z]);
        'axis: for along_x in [true, false] {
            let at = |d: i64, w: i64| {
                let (dx, dz) = if along_x { (d, w) } else { (w, d) };
                highlands::column(seed, c.x + dx, c.z + dz).visible_top
            };
            // Reject steep or wet sites cheaply before the denser survey.
            let mut lo = i64::MAX;
            let mut hi = i64::MIN;
            // Prefer land. On rough seeds allow a coastal causeway above
            // the sea surface rather than excavating mountainous terrain.
            let limit = 22 * 16;
            let floor = if i < 256 { 16 } else { 0 };
            for k in -10..=10 {
                let h = at(k * 210 * 16, 0);
                lo = lo.min(h);
                hi = hi.max(h);
                if lo < floor || hi - lo > limit {
                    continue 'axis;
                }
            }
            // Avoid an isolated offshore start. For a causeway seek a
            // nearby shoreline before doing thousands of detailed probes.
            if hi == 0
                && i < 384
                && ![-1800, 0, 1800].into_iter().any(|d| {
                    [-1500, -500, 500, 1500]
                        .into_iter()
                        .any(|w| at(d * 16, w * 16) > 0)
                })
            {
                continue 'axis;
            }
            if hi == 0 && best.is_some() {
                continue 'axis;
            }
            for k in -42..=42 {
                for w in [-80, 80] {
                    let h = at(k * 50 * 16, w * 16);
                    if h > hi + 6 * 16 || h < lo - 8 * 16 {
                        continue 'axis;
                    }
                }
            }
            for k in -210..=210 {
                for w in [-481, -240, 0, 240, 480] {
                    let h = at(k * 10 * 16, w);
                    hi = hi.max(h);
                    lo = lo.min(h);
                    if lo < floor || hi - lo > limit {
                        continue 'axis;
                    }
                }
            }
            // Both thresholds and departure corridors must clear the
            // unmodified terrain. The plane can face either direction.
            let mut top = (hi + 8).max(3 * 16);
            for sign in [-1, 1] {
                for k in 0..=60 {
                    for w in [-60, -30, 0, 30, 60] {
                        let h = at(sign * ((2100 + k * 50) * 16 + 1), w * 16);
                        top = top.max(h - k * 40 + 4);
                        if top - lo > 23 * 16 || (lo == 0 && top > 3 * 16) {
                            continue 'axis;
                        }
                    }
                }
            }
            let score = top - lo
                + if hi == 0 {
                    32 * 16
                } else if lo == 0 {
                    8 * 16
                } else {
                    0
                };
            if best.is_none_or(|(range, _)| score < range) {
                let mut strip = DirtRunway::new([c.x, c.z], top, along_x);
                strip.paved = true;
                best = Some((score, strip));
            }
            if score <= 8 * 16 || i >= 320 {
                break;
            }
        }
        if best.is_some_and(|(range, _)| range <= 8 * 16 || i >= 320) {
            break;
        }
    }
    if let Some((relief, strip)) = best {
        eprintln!("Runway site score {:.2}", relief as f64 / 16.);
        Some(strip)
    } else {
        None
    }
}

#[test]
#[ignore = "Earth generator only"]
fn desktop_runway_surface() {
    check_runways().unwrap();
}

pub(crate) fn check_runways() -> crate::Result<()> {
    if !frontier_world::volume_fbm::earth::enabled() {
        return Err("Earth terrain required for runway check".into());
    }
    for seed in [0, 8, 44, 12345, 686158150, 4144516347, 4294967295] {
        let strip = surface_runway(seed, [0., 0.]).ok_or_else(|| format!("no site for {seed}"))?;
        let ([x, z], _) = strip.native_bounds();
        let mut max_cut = 0;
        let mut max_fill = 0;
        // Independent spacing, including the exact column on both sides.
        for k in (0..67200).step_by(64) {
            for w in [-1, 960] {
                let (a, b) = if strip.along_x() { (k, w) } else { (w, k) };
                let h = highlands::column(seed, x + a, z + b).visible_top;
                max_cut = max_cut.max(h - strip.top_cells());
                max_fill = max_fill.max(strip.top_cells() - h);
            }
        }
        eprintln!("seed {seed} max cut {max_cut} cells, fill {max_fill} cells");
        if max_cut >= 2 * 16
            || max_fill >= 24 * 16
            || (max_fill == strip.top_cells() && max_fill > 3 * 16)
        {
            return Err(format!("runway clearance failed for {seed}").into());
        }
    }
    Ok(())
}
