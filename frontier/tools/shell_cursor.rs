//! Integer reference traversal for the 24 km survey camera.
use super::model::{Event, Ray, EYE, R};
pub(super) const ORIGIN: [i32; 2] = [-50836 * 16, -2873 * 16];
type Cell = [i32; 3];

pub(super) struct Sight {
    pub(super) ray: Ray,
    pub(super) dx: [i128; 2],
}
impl Sight {
    pub(super) fn new([x, v, z]: [i128; 3]) -> Self {
        assert!(v < 0);
        Self {
            ray: Ray {
                v,
                norm: x * x + v * v + z * z,
            },
            dx: [x, z],
        }
    }
    // Is a rational event at or before a crossing on the specified branch?
    fn through(&self, t: Event, wall: i128, up: bool) -> bool {
        if up {
            !self.ray.rising(t) || self.ray.sign(t, wall) <= 0
        } else {
            !self.ray.rising(t) && self.ray.sign(t, wall) >= 0
        }
    }
    // Root is only a predictor. Repair each axis by integer signs.
    pub(super) fn height(&self, b: i128, up: bool) -> Cell {
        let v = EYE * self.ray.v;
        let d = self.ray.norm;
        let disc = d * (2 * R + b).pow(2) - 4 * (EYE * EYE) * (d - self.ray.v * self.ray.v);
        assert!(disc > 0);
        let dt = 0.5 * (disc as f64).sqrt();
        let t = (-(v as f64) + if up { dt } else { -dt }) / d as f64;
        let mut p = [0, ((b + if up { 1 } else { -1 }) / 2) as i32, 0];
        for (a, u) in self.dx.iter().copied().enumerate() {
            let q = if u == 0 {
                0
            } else {
                let f = |i| {
                    self.through(
                        Event {
                            n: 2 * i - 1,
                            m: 2 * u.abs(),
                        },
                        b,
                        up,
                    )
                };
                let mut q = (u.abs() as f64 * t).round() as i128;
                while q > 0 && !f(q) {
                    q -= 1
                }
                while f(q + 1) {
                    q += 1
                }
                q * u.signum()
            };
            p[2 * a] = ORIGIN[a] + q as i32;
        }
        p
    }
    pub(super) fn lateral(&self, t: Event, y: i32) -> Cell {
        let mut p = [0, y, 0];
        for (a, u) in self.dx.iter().copied().enumerate() {
            let q = (2 * t.n * u.abs() + t.m) / (2 * t.m);
            p[2 * a] = ORIGIN[a] + (q * u.signum()) as i32;
        }
        p
    }
    // A change of branch is a cursor event even if the cell stays the same.
    pub(super) fn advance(&self, p: Cell, lo: Cell, hi: Cell, up: bool) -> (Cell, bool) {
        let r = &self.ray;
        let mut event = None;
        for (a, u) in self.dx.iter().copied().enumerate() {
            if u == 0 {
                continue;
            }
            let end = if u > 0 { hi[2 * a] } else { lo[2 * a] };
            let e = Event {
                n: 2 * i128::from((end - ORIGIN[a]).abs()) + 1,
                m: 2 * u.abs(),
            };
            if event.is_none_or(|b| e.before(b)) {
                event = Some(e);
            }
        }
        let wall = if up { 2 * hi[1] + 1 } else { 2 * lo[1] - 1 } as i128;
        if !up && event.is_none_or(|t| r.rising(t)) {
            if r.minimum(wall) < 0 {
                return (self.height(wall, false), false);
            }
            let mut y = p[1];
            while r.minimum(2 * i128::from(y) - 1) < 0 {
                y -= 1;
            }
            return (
                self.lateral(
                    Event {
                        n: -EYE * r.v,
                        m: r.norm,
                    },
                    y,
                ),
                true,
            );
        }
        let e = event.unwrap();
        if !self.through(e, wall, up) || r.sign(e, wall) == 0 {
            return (self.height(wall, up), up);
        }
        let mut a = lo[1];
        let mut b = hi[1];
        while a < b {
            let mid = a + (b - a) / 2;
            let s = r.sign(e, i128::from(2 * mid + 1));
            if s > 0 || (up && s == 0) {
                a = mid + 1
            } else {
                b = mid
            }
        }
        (self.lateral(e, a), up)
    }
}
