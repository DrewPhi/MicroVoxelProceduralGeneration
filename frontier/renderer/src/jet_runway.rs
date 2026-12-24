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
