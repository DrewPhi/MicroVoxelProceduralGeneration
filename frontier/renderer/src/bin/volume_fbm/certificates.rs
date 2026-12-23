//! Offline information experiment. The probes see only the ordered metric
//! and the density values they request. Full arrays are for the oracle.
use super::{field, IVec3};

#[derive(Default)]
pub struct Survey {
    rays: usize,
    cells: usize,
    optimum: usize,
    median: usize,
    forward: usize,
    worst: f64,
    forecast: usize,
}

struct Path {
    s: Vec<i64>,
    f: Vec<i64>,
    seen: Vec<bool>,
}

impl Path {
    // With |f'| <= 1 in s, both s+f and s-f are nondecreasing.
    // The rightmost eligible air witness thus has the longest reach.
    fn optimum(&self, first: usize) -> usize {
        let mut count = usize::from(first < self.f.len());
        let mut left = 0;
        while left < first {
            let mut i = left;
            while i + 1 < first && self.s[i + 1] + self.f[i + 1] <= self.s[left] {
                i += 1;
            }
            left = self.s.partition_point(|&s| s <= self.s[i] - self.f[i]);
            count += 1;
        }
        count
    }

    // Predict a witness just inside the next air interval. A failed
    // prediction never authorizes a jump. Retain any verified suffix.
    fn forecast(&mut self) -> usize {
        self.seen.fill(false);
        let mut left = 0;
        let mut radius = 0;
        while left < self.s.len() {
            let target = self.s[left] + radius * 2 / 3;
            let j = self.s.partition_point(|&x| x <= target) - 1;
            self.seen[j] = true;
            let mut reach = self.s[j] - self.f[j];
            if self.s[j] + self.f[j] > self.s[left] {
                self.seen[left] = true;
                if self.f[left] > 0 {
                    return left;
                }
                let fallback = self.s[left] - self.f[left];
                // Combine overlapping intervals, including adjacent cells.
                let next = self.s.partition_point(|&x| x <= fallback);
                if self.f[j] > 0 || (next < self.s.len() && self.s[next] < self.s[j] + self.f[j]) {
                    reach = fallback;
                }
                radius = -self.f[left];
            } else {
                radius = -self.f[j];
            }
            left = self.s.partition_point(|&x| x <= reach);
        }
        left
    }

    fn median(&mut self, a: usize, b: usize) -> Option<usize> {
        if a == b {
            return None;
        }
        let twice = self.s[a] + self.s[b - 1];
        let r = a + self.s[a..b].partition_point(|&s| 2 * s < twice);
        let l = if self.s[r] * 2 == twice { r } else { r - 1 };
        for i in [l, r] {
            self.seen[i] = true;
            if self.f[i] + (self.s[i] - self.s[a]).max(self.s[b - 1] - self.s[i]) <= 0 {
                return None;
            }
        }
        let m = (a + b) / 2;
        self.seen[m] = true;
        if let Some(j) = self.median(a, m) {
            return Some(j);
        }
        if self.f[m] > 0 {
            Some(m)
        } else {
            self.median(m + 1, b)
        }
    }
}

impl Survey {
    pub fn ray(
        &mut self,
        eye: IVec3,
        ray: IVec3,
        sampler: &mut field::Sampler,
        expected: Option<IVec3>,
        curved: bool,
    ) {
        let d = ray.abs().as_i64vec3();
        let mut cell = eye;
        let mut q = IVec3::ZERO;
        let mut tile = IVec3::splat(i32::MAX);
        let mut slopes = IVec3::ZERO;
        let mut s = vec![0i64];
        let mut f = vec![sampler.partial(eye.to_array(), field::LAST)];
        let mut first = (f[0] > 0).then_some(eye);
        // Keep tracing behind the first hit. A median probe may lie there.
        loop {
            let n = q.as_i64vec3() * 2 + glam::I64Vec3::ONE;
            let mut m = 0;
            for j in 1..3 {
                if n[j] * d[m] < n[m] * d[j] {
                    m = j;
                }
            }
            if (n[m] as i128).pow(2) * d.length_squared() as i128 > (192000 * d[m] as i128).pow(2) {
                break;
            }
            let step = IVec3::from_array(std::array::from_fn(|j| {
                i32::from(n[j] * d[m] == n[m] * d[j])
            }));
            q += step;
            let prev = cell;
            cell = eye + q * ray.signum();
            // In Highlands include both curved controls and the
            // first two detail layers in the piecewise affine field.
            let level = if curved { 8u32 } else { 10u32 };
            let base = prev.min(cell) >> level;
            if tile != base {
                tile = base;
                let v: [i32; 8] = std::array::from_fn(|i| {
                    let p = tile + IVec3::new(i as i32 & 1, (i >> 1) as i32 & 1, (i >> 2) as i32);
                    if curved {
                        (sampler.partial((p * 256).to_array(), 8) / 256) as i32
                    } else {
                        sampler.control(p.to_array()) - field::TREND * p.y
                    }
                });
                // Remaining fine slopes are bounded by 3*31+2*15.
                // The 64 m mode also has two layers bounded by 63 each.
                let fine = if curved { 123 } else { 249 };
                slopes = IVec3::from_array(std::array::from_fn(|j| {
                    fine + (0..8)
                        .map(|i| (v[i] - v[i ^ (1 << j)]).abs())
                        .max()
                        .unwrap()
                }));
            }
            let value = sampler.partial(cell.to_array(), field::LAST);
            let distance = i64::from(slopes.dot(step));
            assert!((value - f.last().unwrap()).abs() <= distance);
            s.push(s.last().unwrap() + distance);
            f.push(value);
            if value > 0 && first.is_none() {
                first = Some(cell);
            }
        }
        assert_eq!(first, expected);
        let n = f.len();
        let mut path = Path {
            s,
            f,
            seen: vec![false; n],
        };
        let hit = path.f.iter().position(|&v| v > 0);
        let k = path.optimum(hit.unwrap_or(n));
        assert_eq!(path.median(0, n), hit);
        let probes = path.seen.iter().filter(|&&v| v).count();
        assert_eq!(path.forecast(), hit.unwrap_or(n));
        let predicted = path.seen.iter().filter(|&&v| v).count();
        assert!(k <= predicted);
        self.forecast += predicted;
        let mut cursor = 0;
        let mut forward = 0;
        while cursor < n {
            forward += 1;
            if path.f[cursor] > 0 {
                break;
            }
            cursor = path
                .s
                .partition_point(|&s| s <= path.s[cursor] - path.f[cursor]);
        }
        assert_eq!(cursor, hit.unwrap_or(n));
        assert!(k <= probes && k <= forward);
        self.rays += 1;
        self.cells += n;
        self.optimum += k;
        self.median += probes;
        self.forward += forward;
        self.worst = self.worst.max(probes as f64 / k as f64);
    }
    pub fn report(&self) {
        println!("certificates rays={} full_cells={} minimum={} median_search={} forward={} forecast={} worst_median_ratio={:.2}", self.rays,self.cells,self.optimum,self.median,self.forward,self.forecast,self.worst);
    }
}

#[cfg(test)]
mod tests {
    use super::Path;
    #[test]
    fn small_uneven_paths_match_exhaustive_proofs() {
        let s = vec![0i64, 1, 4, 6, 7];
        // All values in [-3,1] compatible with the prescribed path metric.
        for mut code in 0..5usize.pow(5) {
            let f: Vec<i64> = (0..5)
                .map(|_| {
                    let v = (code % 5) as i64 - 3;
                    code /= 5;
                    v
                })
                .collect();
            if (1..5).any(|i| (f[i] - f[i - 1]).abs() > s[i] - s[i - 1]) {
                continue;
            }
            let end = f.iter().position(|&v| v > 0).unwrap_or(5);
            let minimum = (1..32u32)
                .filter(|&mask| {
                    (0..5.min(end + 1)).all(|i| {
                        (0..5).any(|j| {
                            if mask & (1 << j) == 0 {
                                return false;
                            }
                            let distance = (s[i] - s[j]).abs();
                            if i == end {
                                f[j] > distance
                            } else {
                                f[j] + distance <= 0
                            }
                        })
                    })
                })
                .map(u32::count_ones)
                .min()
                .unwrap() as usize;
            let mut path = Path {
                s: s.clone(),
                f,
                seen: vec![false; 5],
            };
            assert_eq!(path.optimum(end), minimum);
            assert_eq!(path.median(0, 5).unwrap_or(5), end);
            assert!(path.seen.iter().filter(|&&v| v).count() >= minimum);
            assert_eq!(path.forecast(), end);
            assert!(path.seen.iter().filter(|&&v| v).count() >= minimum);
        }
    }
}
