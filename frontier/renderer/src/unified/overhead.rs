//! Exact fractional-cell box filtering for vertical orthographic views.
//! Q20 linear radiance, Q10 cell positions. The prefix surface between four
//! adjacent grid corners is bilinear. Every sum and interpolation stays
//! integral up to conversion of the final mean to floating point.
use super::{DVec3, Scene, SKY};

pub(super) const UNIT: u64 = 1024;
pub(super) const LIGHT: u64 = 1 << 20;

pub(super) struct Table {
    stride: usize,
    sums: Vec<[u64; 3]>,
}

impl Table {
    pub fn new(scene: &Scene) -> Self {
        // 1024² cells * 4 * 2^20 radiance * 2^20 area fits in u64.
        assert!((1..=1024).contains(&scene.side));
        let stride = scene.side as usize + 1;
        let mut sums = vec![[0; 3]; stride * stride];
        for z in 1..stride {
            let mut row = [0; 3];
            for x in 1..stride {
                let c = scene
                    .column(x as i32 - 1, z as i32 - 1)
                    .first()
                    .map_or(SKY, |v| scene.palette[v.lit as usize][2]);
                assert!(c.min_element() >= 0. && c.max_element() <= 4. && c.is_finite());
                let i = z * stride + x;
                for k in 0..3 {
                    row[k] += (c[k] * LIGHT as f64).round() as u64;
                    sums[i][k] = sums[i - stride][k] + row[k];
                }
            }
        }
        Self { stride, sums }
    }

    #[inline]
    fn integral(&self, x: u64, z: u64) -> [u64; 3] {
        let (i, j) = ((x / UNIT) as usize, (z / UNIT) as usize);
        let a = j * self.stride + i;
        let b = a + usize::from(x % UNIT != 0);
        let next = self.stride * usize::from(z % UNIT != 0);
        let (u, v) = (x % UNIT, z % UNIT);
        std::array::from_fn(|k| {
            let lerp = |offset: usize| {
                self.sums[a + offset][k] * (UNIT - u) + self.sums[b + offset][k] * u
            };
            lerp(0) * (UNIT - v) + lerp(next) * v
        })
    }

    pub fn sum(&self, x: u64, z: u64, x1: u64, z1: u64) -> [u64; 3] {
        let end = (self.stride - 1) as u64 * UNIT;
        assert!(x < x1 && z < z1 && x1 <= end && z1 <= end);
        let a = self.integral(x, z);
        let b = self.integral(x1, z);
        let c = self.integral(x, z1);
        let d = self.integral(x1, z1);
        std::array::from_fn(|k| (d[k] - c[k]) - (b[k] - a[k]))
    }

    pub fn mean(&self, x: u64, z: u64, x1: u64, z1: u64) -> DVec3 {
        let scale = 1. / ((x1 - x) * (z1 - z) * LIGHT) as f64;
        DVec3::from(self.sum(x, z, x1, z1).map(|n| n as f64 * scale))
    }
}
