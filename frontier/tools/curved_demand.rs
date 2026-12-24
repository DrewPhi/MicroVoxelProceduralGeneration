//! Independent exact shell/page demand model for Q22 primary sightlines.
//! rustc -O --edition=2021 tools/curved_demand.rs -o /tmp/curved-demand
//! A sphere at datum is assumed opaque. Ignores all relief occlusion.
//! The lower shell is a workload assumption, not a bound for game water.
use std::collections::HashSet;
pub(crate) const R: i128 = 6371000 * 16;
pub(crate) const H: i128 = 24000 * 16;
pub(crate) const EYE: i128 = R + H;
const STRIDE: i128 = 12288 * 16;
#[derive(Copy, Clone)]
pub(crate) struct Event {
    pub(crate) n: i128,
    pub(crate) m: i128,
}
impl Event {
    pub(crate) fn before(self, b: Self) -> bool {
        self.n * b.m < b.n * self.m
    }
}
pub(crate) struct Ray {
    pub(crate) v: i128,
    pub(crate) norm: i128,
}
impl Ray {
    // Sign of radial altitude minus wall/2, including half-cell walls.
    pub(crate) fn sign(&self, t: Event, wall: i128) -> i128 {
        let b = 2 * R + wall;
        4 * self.norm * t.n * t.n
            + 8 * EYE * self.v * t.n * t.m
            + (2 * EYE - b) * (2 * EYE + b) * t.m * t.m
    }
    pub(crate) fn minimum(&self, wall: i128) -> i128 {
        let b = 2 * R + wall;
        4 * EYE * EYE * (self.norm - self.v * self.v) - b * b * self.norm
    }
    pub(crate) fn rising(&self, e: Event) -> bool {
        self.norm * e.n + EYE * self.v * e.m >= 0
    }
}
#[derive(Default)]
struct Stats {
    pages: HashSet<(i32, i32)>,
    visits: u64,
    sea: u64,
    possible: u64,
    beyond: u64,
}
fn demand(d: [i128; 3], roof: i128, stats: &mut Stats) {
    let [x, v, z] = d;
    let ray = Ray {
        v,
        norm: x * x + v * v + z * z,
    };
    if v >= 0 || ray.minimum(roof) > 0 {
        return;
    }
    stats.possible += 1;
    let sea = ray.minimum(0) <= 0;
    stats.sea += u64::from(sea);
    if x == 0 && z == 0 {
        stats.pages.insert((0, 0));
        stats.visits += 1;
        return;
    }
    // Eye is at the central cell of the origin page. The positive
    // boundary precedes the negative boundary by one native cell.
    let mut wall = [x, z].map(|u| Event {
        n: STRIDE - u.signum(),
        m: 2 * u.abs(),
    });
    let mut page = [0; 2];
    let mut start = Event { n: 0, m: 1 };
    loop {
        let stop = if wall[0].before(wall[1]) {
            wall[0]
        } else {
            wall[1]
        };
        // A zero direction has denominator zero, i.e. infinite time.
        let past = ray.rising(stop);
        if past || ray.sign(stop, roof) <= 0 {
            stats.pages.insert((page[0], page[1]));
            stats.visits += 1;
            if ray.rising(start) {
                stats.beyond += 1;
            }
        }
        if sea && (past || ray.sign(stop, 0) <= 0) {
            break;
        }
        if past && ray.sign(stop, roof) >= 0 {
            break;
        }
        for i in 0..2 {
            if !stop.before(wall[i]) {
                page[i] += [x, z][i].signum() as i32;
                wall[i].n += 2 * STRIDE;
            }
        }
        start = stop;
    }
}
fn main() {
    let focal = 270. / (30f64.to_radians()).tan();
    println!(
        "down_deg,roof_m,possible_pixels,sea_pixels,unique_pages,page_visits,ascending_visits"
    );
    for angle in [0f64, 5., 15., 33.] {
        let (s, c) = angle.to_radians().sin_cos();
        for roof in [128, 1024, 3674] {
            let mut stats = Stats::default();
            for j in 0..540 {
                for i in 0..960 {
                    let x = (i as f64 - 479.5) / focal;
                    let y = (j as f64 - 269.5) / focal;
                    let scale = 4194304. / (1. + x * x + y * y).sqrt();
                    demand(
                        [x, -s - c * y, c - s * y].map(|a| (a * scale).round() as i128),
                        roof * 32,
                        &mut stats,
                    );
                }
            }
            println!(
                "{angle},{roof},{},{},{},{},{}",
                stats.possible,
                stats.sea,
                stats.pages.len(),
                stats.visits,
                stats.beyond
            );
        }
    }
}
#[test]
fn event_signs() {
    // 5-12-13 right triangle. A horizontal ray reaches radius 13/12 of its start.
    let ray = Ray { v: 0, norm: 1 };
    let t = Event { n: 5 * EYE, m: 12 };
    let wall = 13 * EYE / 6 - 2 * R;
    assert!(ray.sign(t, wall) >= 0 && ray.sign(t, wall + 1) < 0);
    let ray = Ray { v: -1, norm: 1 };
    assert_eq!(ray.sign(Event { n: 2 * H - 1, m: 2 }, 1), 0);
    for d in [[0, -1, 0], [0, -3, 5], [5, -3, 0], [-5, -3, -5]] {
        let mut a = Stats::default();
        demand(d, 3674 * 32, &mut a);
        assert_eq!(a.sea, 1);
        assert!(a.visits > 0 && a.beyond == 0);
    }
}
