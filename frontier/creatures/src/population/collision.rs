//! Trunk-to-trunk impulses for the reduced population. Secondary chains
//! and limbs have no independent reaction mass in this contact model.
//! Use the detailed articulated scene when those contacts need resolution.
use super::{Animal, Member, TICK, V};
use frontier_physics::contact::{Exchange, Site};
use glam::DMat3;

pub(super) struct Contact {
    pub point: V,
    pub impulse: V,
    normal: V,
    bias: f64,
}

struct Body {
    at: V,
    velocity: V,
    spin: V,
    inverse_mass: f64,
    inverse_inertia: DMat3,
}
impl Body {
    fn new(a: &Animal) -> Self {
        Self {
            at: a.body().at,
            velocity: a.velocity(),
            spin: a.spin(),
            inverse_mass: 1. / a.base_mass(),
            inverse_inertia: a.world_inertia().inverse(),
        }
    }
    fn site(&self, point: V, previous: V) -> Site {
        let arm = point - self.at;
        let mut site = Site {
            arm,
            velocity: self.velocity + self.spin.cross(arm),
            inverse_mass: self.inverse_mass,
            inverse_inertia: self.inverse_inertia,
        };
        site.velocity -= site.response(previous);
        site
    }
    fn apply(&mut self, point: V, j: V) {
        self.velocity += self.inverse_mass * j;
        self.spin += self.inverse_inertia * (point - self.at).cross(j);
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
                let mut sa = a.site(c.point, c.impulse);
                let sb = b.site(c.point, -c.impulse);
                sa.velocity -= c.normal * c.bias;
                let next = Exchange::stop(sa, sb, c.normal, 0.5).impulse;
                let delta = next - c.impulse;
                a.apply(c.point, delta);
                b.apply(c.point, -delta);
                c.impulse = next;
            }
        }
        &self.0
    }
}
