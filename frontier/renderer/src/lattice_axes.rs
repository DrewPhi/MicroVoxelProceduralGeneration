//! Reuse a transposed set of separating axes for every cell of the same
//! pair. Four f32 projections share one vector instruction. Reduce candidate
//! normals in the original axis order, including at coincident corners.
use glam::{Vec3, Vec4};

#[derive(Clone, Copy)]
struct Lanes {
    x: Vec4,
    y: Vec4,
    z: Vec4,
    radius: Vec4,
}

impl Lanes {
    #[inline(always)]
    fn dot(self, p: Vec3) -> Vec4 {
        self.x * p.x + self.y * p.y + self.z * p.z
    }
}

pub(in crate::falling_body) struct Packed<'a> {
    axes: &'a [(Vec3, f32); 15],
    groups: [Lanes; 4],
}

impl<'a> Packed<'a> {
    pub(in crate::falling_body) fn new(axes: &'a [(Vec3, f32); 15]) -> Self {
        Self {
            axes,
            groups: std::array::from_fn(|i| {
                let [(a, wa), (b, wb), (c, wc), (d, wd)] = std::array::from_fn(|j| {
                    let (n, width) = axes[(4 * i + j).min(14)];
                    (
                        n,
                        if n == Vec3::ZERO {
                            f32::INFINITY
                        } else {
                            width
                        },
                    )
                });
                Lanes {
                    x: Vec4::new(a.x, b.x, c.x, d.x),
                    y: Vec4::new(a.y, b.y, c.y, d.y),
                    z: Vec4::new(a.z, b.z, c.z, d.z),
                    radius: Vec4::new(wa, wb, wc, wd),
                }
            }),
        }
    }

    #[inline]
    pub(in crate::falling_body) fn overlap(&self, delta: Vec3) -> Option<(f32, Vec3)> {
        let mut depth = f32::INFINITY;
        let mut winner = 0;
        for (i, g) in self.groups.iter().enumerate() {
            let gap = g.radius - g.dot(delta).abs();
            let d = gap.min_element();
            if d <= 1e-6 {
                return None;
            }
            if d < depth {
                depth = d;
                winner = i * 4 + gap.cmpeq(Vec4::splat(d)).bitmask().trailing_zeros() as usize;
            }
        }
        let n = self.axes[winner].0;
        Some((depth, n * delta.dot(n).signum()))
    }

    #[inline]
    pub(in crate::falling_body) fn entry(&self, p: Vec3, q: Vec3) -> Option<(f32, Vec3)> {
        let mut enter = f32::NEG_INFINITY;
        let mut leave = 1f32;
        let mut winner = 0;
        let delta = q - p;
        for (i, g) in self.groups.iter().enumerate() {
            let pos = g.dot(p);
            let speed = g.dot(delta);
            let fixed = speed.abs().cmplt(Vec4::splat(1e-10));
            if (fixed & pos.abs().cmpge(g.radius)).any() {
                return None;
            }
            let div = Vec4::select(fixed, Vec4::ONE, speed);
            let width = Vec4::select(fixed, Vec4::splat(f32::INFINITY), g.radius);
            let near = (-width - pos) / div;
            let far = (width - pos) / div;
            let t = near.min(far);
            let best = t.max_element();
            leave = leave.min(near.max(far).min_element());
            if best > enter {
                enter = best;
                winner = i * 4 + t.cmpeq(Vec4::splat(best)).bitmask().trailing_zeros() as usize;
            }
            if enter > leave {
                return None;
            }
        }
        if enter == f32::NEG_INFINITY {
            return Some((enter, Vec3::ZERO));
        }
        let n = self.axes[winner].0;
        Some((enter, -n * n.dot(delta).signum()))
    }
}

#[test]
fn packed_sat_matches_scalar_entries_overlaps_and_native_ties() {
    use super::BoxSweep;
    use glam::Quat;
    let mut value = 1u32;
    let mut random = || {
        value = value.wrapping_mul(1664525).wrapping_add(1013904223);
        (value >> 8) as f32 / 16777216. - 0.5
    };
    for angle in [0., 0.00001, 0.018, std::f32::consts::FRAC_PI_2, 0.65, 2.31] {
        let rotation = Quat::from_rotation_z(angle) * Quat::from_rotation_x(angle * 0.3);
        let reference = BoxSweep::new(rotation, Vec3::splat(0.0625), 0.0625, 0.);
        let test = Packed::new(&reference.planes);
        for k in 0..4096 {
            let p = Vec3::new(random(), random(), random()) * 0.25;
            let q = match k % 5 {
                0 => p,
                1 => -p,
                2 => p + Vec3::X * random(),
                3 => p + Vec3::splat(random() * 1e-5),
                _ => Vec3::new(random(), random(), random()),
            };
            assert_eq!(test.entry(p, q), reference.entry(p, q));
            let mut actual = (f32::INFINITY, Vec3::ZERO);
            for &(n, r) in &reference.planes {
                if n == Vec3::ZERO {
                    continue;
                }
                let dist = p.dot(n);
                let d = r - dist.abs();
                if d < actual.0 {
                    actual = (d, n * dist.signum());
                }
            }
            assert_eq!(test.overlap(p), (actual.0 > 1e-6).then_some(actual));
        }
        for p in [Vec3::ONE * 0.0625, Vec3::ZERO, Vec3::Y * 0.0625, Vec3::ONE] {
            assert_eq!(test.entry(p, -p), reference.entry(p, -p));
        }
    }
}
