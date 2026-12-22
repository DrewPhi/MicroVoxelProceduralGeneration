//! First standing mode along each local horizontal axis. The instantaneous
//! plane clips native vertical runs, including spaces under seats and steps.
use super::*;
use glam::DVec2;
#[derive(Default)]
pub(super) struct Surface {
    slope: DVec2,
    rate: DVec2,
    span: DVec2,
    height: f64,
    columns: Vec<(DVec2, f64, f64)>,
}
impl Surface {
    pub(super) fn build(cells: &[IVec3], edge: f64) -> Self {
        let mut cells = cells.to_vec();
        cells.sort_unstable_by_key(|c| (c.z, c.x, c.y));
        let mut result = Self::default();
        let mut lo = cells[0];
        let mut hi = lo;
        for c in cells {
            lo = lo.min(c);
            hi = hi.max(c);
            let p = DVec2::new(c.x as f64, c.z as f64) * edge;
            let y = c.y as f64 * edge;
            if let Some((last, _, top)) = result.columns.last_mut() {
                if *last == p && (*top - y + 0.5 * edge).abs() < edge * 1e-6 {
                    *top = y + 0.5 * edge;
                    continue;
                }
            }
            result.columns.push((p, y - 0.5 * edge, y + 0.5 * edge));
        }
        let size = hi.as_dvec3() - lo.as_dvec3() + DVec3::ONE;
        result.span = DVec2::new(size.x, size.z) * edge;
        result.height = size.y * edge;
        result
    }
}
impl Hold {
    pub fn motion(&self) -> [f64; 4] {
        let s = &self.surface;
        [s.slope.x, s.slope.y, s.rate.x, s.rate.y]
    }
    pub fn restore_motion(&mut self, state: [f64; 4]) -> bool {
        let [x, z, u, v] = state;
        if !state.iter().all(|s| s.is_finite())
            || x.abs().max(z.abs()) > 1.
            || u.abs().max(v.abs()) > 24.
        {
            return false;
        }
        self.surface.slope = DVec2::new(x, z);
        self.surface.rate = DVec2::new(u, v);
        true
    }
    pub fn advance_surface(&mut self, down: DVec3, dt: f64) -> bool {
        if !down.is_finite()
            || !(0.0..=0.05).contains(&dt)
            || dt == 0.
            || self.surface.columns.is_empty()
        {
            return false;
        }
        let old = self.motion();
        let s = &mut self.surface;
        let fill = self.fluid.fraction();
        if fill == 0. || fill == 1. {
            s.rate = DVec2::ZERO;
            s.slope = DVec2::ZERO;
        } else {
            let target =
                (DVec2::new(down.x, down.z) / (-down.y).max(1.)).clamp(-DVec2::ONE, DVec2::ONE);
            for i in 0..2 {
                // Linear gravity-wave dispersion on the fundamental wavelength.
                let k = std::f64::consts::PI / s.span[i];
                let w2 = (9.81 * k * (k * fill * s.height).tanh()).min(400.);
                let a = w2 * (target[i] - s.slope[i]) - 0.64 * w2.sqrt() * s.rate[i];
                s.rate[i] = (s.rate[i] + a * dt).clamp(-24., 24.);
                s.slope[i] += s.rate[i] * dt;
                if s.slope[i].abs() > 1. {
                    s.slope[i] = s.slope[i].signum();
                    s.rate[i] = 0.;
                }
            }
        }
        old != self.motion()
    }
    pub fn rise(&self, p: DVec3) -> f64 {
        self.surface.slope.dot(DVec2::new(p.x, p.z))
    }
    pub fn waterline(&self) -> f64 {
        if self.fluid.water() == 0. {
            return f64::NEG_INFINITY;
        }
        let surface = &self.surface;
        if surface.slope == DVec2::ZERO || surface.columns.is_empty() {
            return self.level_payload().1;
        }
        let target = self.fluid.water() / (self.edge * self.edge);
        let mut lo = f64::INFINITY;
        let mut hi = f64::NEG_INFINITY;
        for &(p, a, b) in &surface.columns {
            let h = surface.slope.dot(p);
            lo = lo.min(a - h);
            hi = hi.max(b - h);
        }
        if self.fluid.fraction() == 1. {
            return hi;
        }
        let mut level = self.level_payload().1.clamp(lo, hi);
        for _ in 0..40 {
            let mut depth = 0.;
            let mut active = 0;
            for &(p, a, b) in &surface.columns {
                let h = level + surface.slope.dot(p);
                depth += h.clamp(a, b) - a;
                active += usize::from(h > a && h < b);
            }
            let err = target - depth;
            if err.abs() < 1e-12 {
                break;
            }
            if err > 0. {
                lo = level
            } else {
                hi = level
            }
            let next = level + err / (active.max(1) as f64);
            level = if active > 0 && next > lo && next < hi {
                next
            } else {
                (hi + lo) * 0.5
            };
        }
        level
    }
    pub fn payload(&self) -> (Mass, f64) {
        let s = &self.surface;
        if self.fluid.water() == 0. || s.slope == DVec2::ZERO || s.columns.is_empty() {
            return self.level_payload();
        }
        let level = self.waterline();
        let mut mass = Mass::point(0., DVec3::ZERO);
        for &(p, a, b) in &s.columns {
            let depth = (level + s.slope.dot(p)).clamp(a, b) - a;
            if depth > 0. {
                mass = mass.join(Mass::block(
                    self.density,
                    DVec3::new(p.x, a + depth * 0.5, p.y),
                    DVec3::new(self.edge, depth, self.edge),
                ));
            }
        }
        (mass, level)
    }
}
