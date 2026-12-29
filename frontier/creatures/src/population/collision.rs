//! Trunk-to-trunk impulses for the reduced population. Use the same
//! response as Animal::push, including independently moving crawler nodes.
use super::{Animal, Member, TICK, V};
use frontier_physics::contact::{Exchange, Site};

pub(super) struct Contact {
    pub point: V,
    pub impulse: V,
    normal: V,
    bias: f64,
}

struct Body<'a> {
    at: V,
    base: Site,
    spin: V,
    // All contact points in a patch use the same predicted velocity for
    // a given node. Adjacent nodes exchange momentum in the next spine
    // solve. Keep this scratch local to the patch and off the heap.
    crawler: Option<(&'a Animal, [V; Animal::CRAWLER_NODES])>,
}
impl<'a> Body<'a> {
    fn new(a: &'a Animal) -> Self {
        Self {
            at: a.body().at,
            base: a.contact_site(a.body().at),
            spin: a.spin(),
            crawler: a
                .rig()
                .is_crawler()
                .then(|| (a, [V::ZERO; Animal::CRAWLER_NODES])),
        }
    }
    fn site(&self, point: V, previous: V) -> (usize, Site) {
        let (node, mut site) = if let Some((a, delta)) = &self.crawler {
            let (i, mut site) = a.crawler_site(point);
            site.velocity += delta[i];
            (i, site)
        } else {
            let arm = point - self.at;
            (
                0,
                Site {
                    arm,
                    velocity: self.base.velocity + self.spin.cross(arm),
                    ..self.base
                },
            )
        };
        site.velocity -= site.response(previous);
        (node, site)
    }
    fn apply(&mut self, node: usize, site: Site, j: V) {
        if let Some((_, delta)) = &mut self.crawler {
            delta[node] += site.inverse_mass * j;
        } else {
            self.base.velocity += site.inverse_mass * j;
            self.spin += site.inverse_inertia * site.arm.cross(j);
        }
    }
}

#[derive(Default)]
pub(super) struct Manifold(Vec<Contact>);

impl Manifold {
    // Transform one trunk into the other's frame once. Most centres on
    // the far side cannot touch even when the two world AABBs intersect.
    // The rounded cell shape matches the reduced terrain contacts.
    pub fn solve(&mut self, a: &Member, b: &Member) -> &[Contact] {
        self.0.clear();
        let ra = 0.5 * a.animal.rig().pitch;
        let rb = 0.5 * b.animal.rig().pitch;
        let sum = ra + rb;
        let pa = a.animal.body();
        let pb = b.animal.body();
        let offset = pb.orientation.inverse() * (pa.at - pb.at);
        let rotation = pb.orientation.inverse() * pa.orientation;
        let extent = b.bounds.half + V::splat(ra);
        for ca in &a.animal.rig().trunk.cells {
            let local = offset + rotation * ca.center;
            if (local - b.bounds.at).abs().cmpgt(extent).any() {
                continue;
            }
            let mut best = sum * sum;
            let mut nearest = None;
            for cb in &b.animal.rig().trunk.cells {
                let d = local.distance_squared(cb.center);
                if d < best {
                    best = d;
                    nearest = Some(cb.center);
                }
            }
            if let Some(center) = nearest {
                let normal = (pb.orientation * (local - center))
                    .try_normalize()
                    .or_else(|| (pa.at - pb.at).try_normalize())
                    .unwrap_or(V::X);
                let depth = sum - best.sqrt();
                self.0.push(Contact {
                    point: pa.point(ca.center) - normal * (ra - 0.5 * depth),
                    normal,
                    impulse: V::ZERO,
                    // Bound residual separation speed for deeply overlapping spawns.
                    bias: ((depth - 0.002 * sum) * 0.16 / TICK).clamp(0., 0.35),
                });
            }
        }
        if self.0.is_empty() {
            return &self.0;
        }
        let mut a = Body::new(&a.animal);
        let mut b = Body::new(&b.animal);
        // A single deepest pair at the end of a flat patch would turn
        // broadside impacts into arbitrary corner hits.
        for _ in 0..if self.0.len() == 1 { 1 } else { 6 } {
            for c in &mut self.0 {
                let (ia, mut sa) = a.site(c.point, c.impulse);
                let (ib, sb) = b.site(c.point, -c.impulse);
                sa.velocity -= c.normal * c.bias;
                let next = Exchange::stop(sa, sb, c.normal, 0.5).impulse;
                let delta = next - c.impulse;
                a.apply(ia, sa, delta);
                b.apply(ib, sb, -delta);
                c.impulse = next;
            }
        }
        &self.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::blueprint::{Blueprint, ADDER};

    #[test]
    fn crawler_patch_predicts_independent_head_and_tail_impulses() {
        let spawn = || {
            let rig = Blueprint::parse(ADDER).unwrap().build(7, 0.0625).unwrap();
            Animal::new(rig, V::ZERO).unwrap()
        };
        let mut a = spawn();
        let mut actual = spawn();
        let poses = a.poses();
        let tail = poses.last().unwrap().at;
        let head = poses[0].at;
        let p = tail + V::Z * 0.01;
        let q = tail - V::Y * 0.015;
        let j = V::new(0.015, 0.024, -0.003);
        let kick = V::X * 0.013;
        a.push(p, kick);
        actual.push(p, kick);
        let mut predicted = Body::new(&a);
        let (i, site) = predicted.site(p, V::ZERO);
        assert_eq!(i, poses.len() - 1);
        let mass = a.rig().parts().last().unwrap().mass(a.rig().pitch);
        assert!(site.velocity.distance(kick / mass) < 1e-12);
        assert!(site.response(j).distance(j / mass) < 1e-12);
        predicted.apply(i, site, j);
        actual.push(p, j);
        // A second contact on the same vertebra sees the first impulse.
        // Removing its accumulated value must give the original velocity.
        assert!(predicted.site(q, j).1.velocity.distance(site.velocity) < 1e-12);
        for point in [p, q, head] {
            let calc = predicted.site(point, V::ZERO).1;
            assert!(calc.velocity.distance(actual.contact_site(point).velocity) < 1e-12);
        }
        assert_eq!(actual.contact_site(head).velocity, V::ZERO);
        let (i, site) = predicted.site(head, V::ZERO);
        assert_eq!(i, 0);
        predicted.apply(i, site, -j);
        actual.push(head, -j);
        assert!(
            predicted
                .site(head, V::ZERO)
                .1
                .velocity
                .distance(actual.velocity())
                < 1e-12
        );
        assert!(
            predicted
                .site(p, V::ZERO)
                .1
                .velocity
                .distance(actual.contact_site(p).velocity)
                < 1e-12
        );
    }
}
