//! Exact separating-axis tests for two oriented voxel cells. Each pair
//! of segments shares orientations and pitch, so compute the axes and
//! projected radii once for the entire pair.
use super::*;

/// Certify a rectangular lattice without holes, duplicate cells or gaps.
/// Small limbs keep their individual contact manifolds.
pub(super) fn filled_half_extents(local: &[V], pitch: f64) -> Option<V> {
    let count = local.len();
    if count < 64 {
        return None;
    }
    let edge = local.iter().fold(V::ZERO, |h, p| h.max(p.abs()));
    let size = (edge * (2. / pitch) + V::ONE).round();
    if size.x * size.y * size.z != count as f64 {
        return None;
    }
    let mut seen = vec![false; count];
    for p in local {
        let index = *p / pitch + (size - V::ONE) * 0.5;
        let inner = index.round();
        if (index - inner).abs().max_element() > 1e-9
            || inner.min_element() < 0.
            || !inner.cmplt(size).all()
        {
            return None;
        }
        let k = (inner.x + size.x * (inner.z + size.z * inner.y)) as usize;
        if std::mem::replace(&mut seen[k], true) {
            return None;
        }
    }
    Some(size * (pitch * 0.5))
}

pub(super) fn extent(q: Q, pitch: f64) -> V {
    let m = M::from_quat(q);
    (m.x_axis.abs() + m.y_axis.abs() + m.z_axis.abs()) * (pitch * 0.5)
}
pub(super) struct Cells {
    axes: [(V, f64); 15],
    count: usize,
    broad: V,
    half: [V; 2],
    basis: [M; 2],
}
impl Cells {
    pub(super) fn new(a: Q, s: f64, b: Q, t: f64) -> Self {
        Self::boxes(a, V::splat(s * 0.5), b, V::splat(t * 0.5))
    }
    pub(super) fn boxes(a: Q, ha: V, b: Q, hb: V) -> Self {
        let (a, b) = (M::from_quat(a), M::from_quat(b));
        let mut axes = [(V::ZERO, 0.); 15];
        let mut count = 0;
        let radius = |n: V| (a.transpose() * n).abs().dot(ha) + (b.transpose() * n).abs().dot(hb);
        let broad = V::from_array(V::AXES.map(radius));
        let mut add = |n: V| {
            if n.length_squared() < 1e-18 {
                return;
            }
            let axis = n.normalize();
            let r = radius(axis);
            axes[count] = (axis, r);
            count += 1;
        };
        for n in V::AXES {
            add(b * n);
            add(a * n);
        }
        for i in V::AXES {
            for j in V::AXES {
                add((a * i).cross(b * j));
            }
        }
        Self {
            axes,
            count,
            broad,
            half: [ha, hb],
            basis: [a, b],
        }
    }
    pub(super) fn hit(&self, p: V, q: V, mu: f64) -> Option<Contact> {
        let d = p - q;
        if d.abs().cmpge(self.broad).any() {
            return None;
        }
        let mut n = V::ZERO;
        let mut depth = f64::INFINITY;
        for &(axis, r) in &self.axes[..self.count] {
            let distance = d.dot(axis);
            let gap = r - distance.abs();
            if gap <= 0. {
                return None;
            }
            if gap < depth {
                depth = gap;
                n = axis * distance.signum();
            }
        }
        // Approximate contact centroid. Project onto the touching
        // support features of both cells, sharing any free tangent axes.
        let support = |i: usize, c: V, dir: V, near: V| {
            let m = self.basis[i];
            let axis = m.transpose() * dir;
            let mut local = m.transpose() * (near - c);
            for k in 0..3 {
                let r = self.half[i][k];
                local[k] = if axis[k].abs() < 1e-6 {
                    local[k].clamp(-r, r)
                } else {
                    axis[k].signum() * r
                };
            }
            c + m * local
        };
        let mid = (p + q) * 0.5;
        let mut u = support(0, p, -n, mid);
        let mut v = support(1, q, n, mid);
        // A small cell touching a large face acts at that cell, which
        // can be far from the average of the two body origins.
        if self.half[0].max_element() > 2. * self.half[1].max_element() {
            u = support(0, p, -n, v);
        } else if self.half[1].max_element() > 2. * self.half[0].max_element() {
            v = support(1, q, n, u);
        }
        let point = 0.5 * (u + v);
        Some(Contact {
            point,
            n,
            depth,
            mu,
        })
    }
}

pub(super) fn terrain(a: &Body, terrain: &impl Terrain, out: &mut Vec<Contact>) {
    let g = terrain.grid();
    let t = g.size_m();
    let delta = extent(a.rotation, a.pitch);
    let mut axes = None;
    for &p in &a.cells {
        let Some(lo) = g.checked_cell((p - delta).to_array()) else {
            continue;
        };
        let Some(hi) = g.checked_cell((p + delta).to_array()) else {
            continue;
        };
        for y in lo.y..=hi.y {
            for x in lo.x..=hi.x {
                for z in lo.z..=hi.z {
                    let cell = Cell { x, y, z };
                    let m = terrain.material(cell);
                    if !m.is_blocking() {
                        continue;
                    }
                    let q = (V::new(x as f64, y as f64, z as f64) + V::splat(0.5)) * t;
                    let mu = if m == Material::Ice { 0.035 } else { 0.85 };
                    let sat =
                        axes.get_or_insert_with(|| Cells::new(a.rotation, a.pitch, Q::IDENTITY, t));
                    if let Some(h) = sat.hit(p, q, mu) {
                        out.push(h);
                    }
                }
            }
        }
    }
}

#[test]
fn solid_certification_requires_every_site_and_preserves_hits() {
    let s = 0.0625;
    let mut slab = Vec::new();
    for x in -4..=4 {
        for y in 0..2 {
            for z in -3..=3 {
                slab.push(V::new(x as f64, y as f64 - 0.5, z as f64) * s);
            }
        }
    }
    let half = filled_half_extents(&slab, s).unwrap();
    assert_eq!(half, V::new(4.5, 1., 3.5) * s);
    let a = Q::from_rotation_z(0.36);
    let b = Q::from_rotation_y(0.54);
    let merged = Cells::boxes(a, half, b, V::splat(s * 0.5));
    let each = Cells::new(a, s, b, s);
    for k in 0..511 {
        let k = k as f64;
        let q = s * V::new(
            5. * (k * 0.1).cos(),
            2.7 * (k * 0.31).sin(),
            4. * (k * 0.25).cos(),
        );
        let hit = merged.hit(V::ZERO, q, 0.5);
        assert_eq!(
            hit.is_some(),
            slab.iter().any(|p| each.hit(a * *p, q, 0.5).is_some())
        );
        if let Some(contact) = hit {
            assert!(contact.point.distance(q) < 2. * s);
        }
    }
    slab[1].z += s * 0.01;
    assert!(filled_half_extents(&slab, s).is_none());
    slab[1] = slab[0];
    assert!(filled_half_extents(&slab, s).is_none());
    slab.swap_remove(1);
    assert!(filled_half_extents(&slab, s).is_none());
}

#[test]
fn corner_contacts_are_real_and_reciprocal() {
    let q = Q::from_rotation_z(std::f64::consts::FRAC_PI_4);
    let p = V::new(0., 1.15, 0.);
    let a = Cells::new(q, 1., Q::IDENTITY, 1.);
    let b = Cells::new(Q::IDENTITY, 1., q, 1.);
    let hit = a.hit(p, V::ZERO, 0.8).unwrap();
    let rev = b.hit(V::ZERO, p, 0.8).unwrap();
    assert!((hit.depth - (0.5_f64.sqrt() - 0.65)).abs() < 1e-10);
    assert!(hit.n.dot(rev.n) < -0.999999 && hit.point.distance(rev.point) < 1e-7);
    assert!(a.hit(V::new(1., 1., 0.), V::ZERO, 0.8).is_none());
    let small = Cells::new(q, 0.25, Q::IDENTITY, 1.);
    assert!(small.hit(V::Y * 0.67, V::ZERO, 0.8).is_some());
    assert!(small.hit(V::Y * 0.68, V::ZERO, 0.8).is_none());
}
