//! Convex screen-space polygons. No vertex or fragment budget.
//! Keep the common case on the stack. Very thin slivers still count.
use glam::{DVec2, DVec3};

const INLINE: usize = 8;
#[derive(Clone)]
pub(super) struct Poly {
    pts: [DVec2; INLINE],
    len: usize,
    overflow: Vec<DVec2>,
}

impl Poly {
    pub fn empty() -> Self {
        Self {
            pts: [DVec2::ZERO; INLINE],
            len: 0,
            overflow: Vec::new(),
        }
    }

    pub fn rect(lo: DVec2, hi: DVec2) -> Self {
        let mut p = Self::empty();
        p.pts[..4].copy_from_slice(&[lo, DVec2::new(hi.x, lo.y), hi, DVec2::new(lo.x, hi.y)]);
        p.len = 4;
        p
    }

    #[inline]
    pub fn points(&self) -> &[DVec2] {
        if self.len <= INLINE {
            &self.pts[..self.len]
        } else {
            &self.overflow
        }
    }

    #[inline]
    fn push(&mut self, p: DVec2) {
        if self.len < INLINE {
            self.pts[self.len] = p;
        } else {
            if self.len == INLINE {
                self.overflow.extend_from_slice(&self.pts);
            }
            self.overflow.push(p);
        }
        self.len += 1;
    }

    pub fn area(&self) -> f64 {
        let v = self.points();
        let a = v[0];
        let mut b = v[1] - a;
        let mut area = 0.;
        for &q in &v[2..] {
            let c = q - a;
            area += b.perp_dot(c);
            b = c;
        }
        area.abs() * 0.5
    }

    pub fn bounds(&self) -> (DVec2, DVec2) {
        let mut lo = self.pts[0];
        let mut hi = lo;
        for &p in &self.points()[1..] {
            lo = lo.min(p);
            hi = hi.max(p);
        }
        (lo, hi)
    }

    // Return the strictly negative part. Keep nonnegative in self.
    // Both fragments share the same intersection vertices, even on a tie.
    #[inline]
    pub fn take_negative(&mut self, line: DVec3) -> Option<Self> {
        let mut mask = 0;
        for &p in self.points() {
            let d = line.x * p.x + line.y * p.y + line.z;
            mask |= if d < 0. { 1 } else { 2 };
        }
        match mask {
            0 | 2 => None,
            1 => Some(std::mem::replace(self, Self::empty())),
            _ => self.cut(line),
        }
    }

    #[inline(never)]
    fn cut(&mut self, line: DVec3) -> Option<Self> {
        let mut keep = Self::empty();
        let mut take = Self::empty();
        let mut a = *self.points().last().unwrap();
        let mut da = line.dot(a.extend(1.));
        for &b in self.points() {
            let db = line.dot(b.extend(1.));
            if (da < 0. && db > 0.) || (da > 0. && db < 0.) {
                let p = a + (b - a) * (da / (da - db));
                keep.push(p);
                take.push(p);
            }
            if db <= 0. {
                take.push(b);
            }
            if db >= 0. {
                keep.push(b);
            }
            a = b;
            da = db;
        }
        if keep.len < 3 {
            keep.len = 0;
        }
        *self = keep;
        (take.len >= 3).then_some(take)
    }

    #[inline]
    pub fn live(&self) -> bool {
        self.len >= 3
    }
}
