//! Optional coupling between one reduced walker and an external articulation.
//! Use one ContactBridge repeatedly for its scratch storage. Resolve once per
//! fixed tick before stepping both systems so their joints and terrain can
//! react to the exchanged impulses during that same tick.
use super::{cells, Animal, Contact, Pose, Scene, V};
use frontier_physics::contact::{Exchange, Site};

#[derive(Debug, Clone, Copy, Default)]
pub struct Reactions {
    /// Number of overlapping part pairs before correction.
    pub contacts: usize,
    pub max_depth_m: f64,
    /// Total change in the animal's linear momentum, in N s.
    pub impulse: V,
    pub dissipated_j: f64,
}

struct Pair {
    body: usize,
    paw: Option<usize>,
    hit: Contact,
}

#[derive(Clone, Copy, Default)]
struct Group {
    mass: f64,
    position: V,
    velocity: V,
    anchored: bool,
    depth: f64,
    pitch: f64,
    normal: V,
}

#[derive(Default)]
pub struct ContactBridge {
    poses: Vec<Pose>,
    centers: Vec<V>,
    pairs: Vec<Pair>,
    roots: Vec<usize>,
    groups: Vec<Group>,
}

impl ContactBridge {
    /// Test the current oriented voxel shapes. Independent point-mass
    /// paws and crawling spine nodes receive their own reactions. Other
    /// geometry reacts through the base, which includes its inertia.
    /// This is a discrete contact solve. Do not also insert the same
    /// walker as a second physical actor in the external scene.
    pub fn resolve(&mut self, animal: &mut Animal, scene: &mut Scene) -> Reactions {
        let mut result = Reactions::default();
        if scene.bodies.len() <= 1 {
            return result;
        }
        self.detect(animal, scene);
        if self.pairs.is_empty() {
            return result;
        }
        result.contacts = self.pairs.len();
        let inv = animal.world_inertia().inverse();
        for _ in 0..4 {
            let mut changed = false;
            for pair in &self.pairs {
                let contact = pair.hit;
                result.max_depth_m = result.max_depth_m.max(contact.depth);
                let (point, site) = if let Some(k) = pair.paw {
                    // Point masses have no rotational inertia. Use their
                    // centre as the common line-of-action point on both
                    // sides, preserving angular momentum as well.
                    let f = &animal.feet()[k];
                    let p = animal.rig().pitch;
                    let inv_mass = animal.rig().limbs[k].pieces[2].mass(p).recip();
                    (
                        f.at,
                        Site {
                            velocity: f.velocity,
                            inverse_mass: inv_mass,
                            ..Site::FIXED
                        },
                    )
                } else if animal.rig().is_crawler() {
                    let (node, site) = animal.crawler_site(contact.point);
                    (self.poses[node].at, site)
                } else {
                    let arm = contact.point - animal.body().at;
                    (
                        contact.point,
                        Site {
                            arm,
                            velocity: animal.velocity() + animal.spin().cross(arm),
                            inverse_mass: animal.base_mass().recip(),
                            inverse_inertia: inv,
                        },
                    )
                };
                let other = scene.bodies[pair.body].node.site(point);
                let hit = Exchange::stop(site, other, contact.n, contact.mu);
                if hit.impulse == V::ZERO {
                    continue;
                }
                changed = true;
                if let Some(k) = pair.paw {
                    animal.push_paw(k, hit.impulse);
                } else {
                    animal.push(point, hit.impulse);
                }
                scene.push(pair.body, point, -hit.impulse);
                result.impulse += hit.impulse;
                result.dissipated_j += hit.loss;
            }
            if !changed {
                break;
            }
        }
        self.project(animal, scene, &mut result);
        result
    }

    // One representative patch per part pair. Average coincident flat
    // contacts so an aligned face hit does not pick an arbitrary corner.
    fn detect(&mut self, a: &Animal, s: &Scene) {
        self.pairs.clear();
        a.poses_into(&mut self.poses);
        let pitch = a.rig().pitch;
        for (part_id, (part, pose)) in a.rig().parts().zip(&self.poses).enumerate() {
            let ext = cells::extent(pose.orientation, pitch);
            self.centers.clear();
            let mut lo = V::splat(f64::INFINITY);
            let mut hi = -lo;
            for voxel in &part.cells {
                let p = pose.point(voxel.center);
                self.centers.push(p);
                lo = lo.min(p - ext);
                hi = hi.max(p + ext);
            }
            for (id, b) in s.bodies.iter().enumerate().skip(1) {
                if !lo.cmple(b.hi).all() || !hi.cmpge(b.lo).all() {
                    continue;
                }
                let half = b.filled.unwrap_or(V::splat(0.5 * b.pitch));
                let sat =
                    cells::Cells::boxes(pose.orientation, V::splat(0.5 * pitch), b.rotation, half);
                let mut best: Option<Contact> = None;
                let mut count = 0.;
                let other = if b.filled.is_some() {
                    std::slice::from_ref(&b.node.center)
                } else {
                    &b.cells[..]
                };
                for &p in &self.centers {
                    if !(p + ext).cmpge(b.lo).all() || !(p - ext).cmple(b.hi).all() {
                        continue;
                    }
                    for &q in other {
                        let Some(c) = sat.hit(p, q, 0.55) else {
                            continue;
                        };
                        match &mut best {
                            Some(t)
                                if (t.depth - c.depth).abs() < 1e-8 * pitch
                                    && t.n.dot(c.n) > 0.9999 =>
                            {
                                count += 1.;
                                t.point += (c.point - t.point) / count;
                            }
                            Some(t) if t.depth >= c.depth => {}
                            _ => {
                                best = Some(c);
                                count = 1.;
                            }
                        }
                    }
                }
                if let Some(hit) = best {
                    let paw = if part_id > 0 && part_id <= 3 * a.feet().len() && part_id % 3 == 0 {
                        Some(part_id / 3 - 1)
                    } else {
                        None
                    };
                    self.pairs.push(Pair { body: id, paw, hit });
                }
            }
        }
    }

    fn project(&mut self, a: &mut Animal, s: &mut Scene, report: &mut Reactions) {
        // Connected parts move as a unit. This avoids opening joint gaps or
        // reporting a false structural load when a shoulder is released.
        self.groups.clear();
        self.groups.resize(s.bodies.len(), Group::default());
        self.roots.resize(s.bodies.len(), 0);
        let origin = a.body().at;
        for (i, b) in s.bodies.iter().enumerate().skip(1) {
            let root = match &s.joints[i] {
                Some(j) if j.attached => self.roots[j.parent],
                _ => i,
            };
            self.roots[i] = root;
            let g = &mut self.groups[root];
            let m = b.node.inverse_mass.recip();
            g.mass += m;
            g.position += (b.node.center - origin) * m;
            g.velocity += b.node.velocity * m;
        }
        // A held object can transmit impulses. Leave positional correction
        // of either partner to its grasp constraints.
        for (i, b) in s.bodies.iter().enumerate().skip(1) {
            if let Some(grip) = b.grip {
                self.groups[self.roots[i]].anchored = true;
                self.groups[self.roots[grip.other]].anchored = true;
            }
        }
        for pair in &self.pairs {
            let g = &mut self.groups[self.roots[pair.body]];
            if pair.hit.depth > g.depth {
                g.depth = pair.hit.depth;
                g.normal = pair.hit.n;
                g.pitch = a.rig().pitch.min(s.bodies[pair.body].pitch);
            }
        }
        let mass = a.mass();
        let mut x = V::ZERO;
        let mut v = a.velocity() * a.base_mass();
        for (f, l) in a.feet().iter().zip(&a.rig().limbs) {
            let m = l.pieces[2].mass(a.rig().pitch);
            x += (f.at - origin) * m;
            v += f.velocity * m;
        }
        x /= mass;
        v /= mass;

        for (root, group) in self.groups.iter().enumerate().skip(1) {
            if group.anchored || group.depth <= 0.01 * group.pitch {
                continue;
            }
            let r = x - group.position / group.mass;
            let dv = v - group.velocity / group.mass;
            let step = ((group.depth - 0.01 * group.pitch) * 0.35).min(0.10 * group.pitch);
            let (dx, du) = separate(r, dv, group.normal, step);
            if dx == V::ZERO {
                continue;
            }
            let share = group.mass / (group.mass + mass);
            a.shift_contact(dx * share, du * share);
            x += dx * share;
            v += du * share;
            for (i, b) in s.bodies.iter_mut().enumerate().skip(1) {
                if self.roots[i] == root {
                    b.node.center -= dx * (1. - share);
                    b.node.velocity -= du * (1. - share);
                    b.refresh();
                }
            }
            report.impulse += du * (mass * share);
            report.dissipated_j +=
                0.5 * mass * share * (dv.length_squared() - (dv + du).length_squared()).max(0.);
        }
    }
}

// Correct overlap in position space, without a separating velocity bias.
// In relative COM coordinates h = r × v determines orbital angular
// momentum up to the unchanged reduced mass. An outward shift in h's
// perpendicular plane permits the same h at equal or lower kinetic energy.
fn separate(r: V, v: V, normal: V, step: f64) -> (V, V) {
    let h = r.cross(v);
    let mut dir = normal;
    if let Some(axis) = h.try_normalize() {
        dir = dir.reject_from_normalized(axis);
    }
    if dir.dot(r) < 0. {
        dir = dir.reject_from_normalized(r.normalize());
    }
    let dx = dir * step;
    if dx.length_squared() < 1e-12 * step * step {
        return (V::ZERO, V::ZERO);
    }
    let after = r + dx;
    let tangent = h.cross(after) / after.length_squared();
    let radial = after.normalize();
    let cap = (v.length_squared() - tangent.length_squared())
        .max(0.)
        .sqrt();
    let next = tangent + radial * v.dot(radial).clamp(-cap, cap);
    (dx, next - v)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::articulation::Handle;
    use crate::{climb, meerkat, Block, Drive, Part, Q};

    const S: f64 = 0.0625;
    fn cube() -> Part {
        Part {
            name: "cube".into(),
            cells: vec![Block {
                center: V::ZERO,
                rgb: 0,
            }],
            density: 4096.,
        }
    }
    fn walker() -> Animal {
        let mut r = meerkat::rig(68);
        r.limbs.clear();
        r.chains.clear();
        r.trunk = cube();
        Animal::new(r, V::ZERO).unwrap()
    }
    fn block(s: &mut Scene, p: V, pitch: f64) -> Handle {
        s.insert_chain(
            pitch,
            &[cube()],
            &[Pose {
                at: p,
                orientation: Q::IDENTITY,
            }],
        )
        .unwrap()
    }

    // Momentum about a single world point, including all independent paws.
    fn mechanics(a: &Animal, s: &Scene, h: Handle) -> (V, V, f64) {
        let (mut linear, mut angular) = s.momentum(h, V::ZERO);
        let base = a.base_mass() * a.velocity();
        let spin = a.world_inertia() * a.spin();
        linear += base;
        angular += a.body().at.cross(base) + spin;
        let mut twice = base.dot(a.velocity()) + spin.dot(a.spin());
        for (p, l) in a.feet().iter().zip(&a.rig().limbs) {
            let mv = p.velocity * l.pieces[2].mass(a.rig().pitch);
            linear += mv;
            angular += p.at.cross(mv);
            twice += p.velocity.dot(mv);
        }
        for i in h.indices() {
            let b = &s.bodies[i];
            let w = b.rotation.inverse() * b.node.spin;
            twice += w.dot(b.inertia * w) + b.node.velocity.length_squared() / b.node.inverse_mass;
        }
        (linear, angular, 0.5 * twice)
    }
    fn check(a: &mut Animal, s: &mut Scene, h: Handle, bridge: &mut ContactBridge) -> Reactions {
        let (p, l, e) = mechanics(a, s, h);
        let external = s.momentum(h, V::ZERO).0;
        let report = bridge.resolve(a, s);
        let (p1, l1, e1) = mechanics(a, s, h);
        assert!(p.distance(p1) < 1e-8 && l.distance(l1) < 1e-8);
        assert!((s.momentum(h, V::ZERO).0 + report.impulse).distance(external) < 1e-8);
        assert!(report.dissipated_j >= 0. && (e - e1 - report.dissipated_j).abs() < 1e-8);
        report
    }

    #[test]
    fn static_overlap_resolves_without_a_launch() {
        let mut a = walker();
        let mut s = Scene::default();
        let h = block(&mut s, V::X * (0.45 * S), S);
        let mut bridge = ContactBridge::default();
        for _ in 0..24 {
            let report = check(&mut a, &mut s, h, &mut bridge);
            assert_eq!(report.impulse, V::ZERO);
            assert_eq!(a.velocity(), V::ZERO);
            assert_eq!(s.velocity(h.first), V::ZERO);
        }
        let distance = s.center(h).x - a.body().at.x;
        assert!(distance > 0.98 * S && distance <= S);
    }

    #[test]
    fn off_axis_mixed_pitch_contact_preserves_pair_momentum() {
        let mut a = walker();
        let mut s = Scene::default();
        let h = block(&mut s, S * V::new(0.65, 0.18, 0.), S * 0.5);
        a.push(V::ZERO, V::new(1., 0.4, -0.2));
        s.boost(h, V::new(-1.5, -0.3, 0.6));
        let hit = check(&mut a, &mut s, h, &mut ContactBridge::default());
        assert!(hit.impulse.x < 0. && hit.dissipated_j > 0.);
        assert!(a.spin().length() > 0.);
    }

    #[test]
    fn independent_paw_receives_the_reaction() {
        let mut a = Animal::new(meerkat::rig(68), V::Y).unwrap();
        let mut s = Scene::default();
        let h = block(&mut s, a.feet()[0].at - V::Y * (0.96 * S), S);
        s.boost(h, V::Y * 0.6);
        let hit = check(&mut a, &mut s, h, &mut ContactBridge::default());
        assert!(hit.contacts > 0 && a.feet()[0].velocity.y > 0.1);
    }

    #[test]
    fn live_tripod_and_its_released_leg_exchange_impulses() {
        let rig = meerkat::rig(68);
        let at = V::Y * rig.clearance;
        let mut a = Animal::new(rig, at).unwrap();
        let mut scene = Scene::default();
        let mut bridge = ContactBridge::default();
        let drive = Drive {
            velocity: 0.42 * V::X,
            ..Drive::default()
        };
        let ground = climb::Rack { intact: false };
        for _ in 0..168 {
            a.step(&ground, drive);
        }
        let h = scene.detach_leg(&mut a, 0).unwrap();
        let start = a.body().at;
        let mut impulse = 0.;
        let mut contacts = 0;
        for _ in 0..720 {
            let result = check(&mut a, &mut scene, h, &mut bridge);
            contacts += result.contacts;
            impulse += result.impulse.length();
            a.step(&ground, drive);
            scene.step(&ground);
        }
        let travel = a.body().at - start;
        let up = (a.body().orientation * V::Y).y;
        assert!(
            contacts > 0 && impulse > 0. && travel.x > 0.35 && up > 0.8,
            "{contacts} contacts, total impulse {impulse}, travel {travel:?}, up {up}"
        );
    }
}
