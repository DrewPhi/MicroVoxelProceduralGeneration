//! Equal-time free contacts share one rewind per body. Snapshot every
//! incident centre and spin before solving any of the connected pairs.
use super::*;
use crate::physics::contact::graph::{Constraint, Edge, Graph, Node};

#[derive(Default)]
pub(in crate::falling_body::contacts) struct Batch {
    slots: std::collections::HashMap<usize, usize>,
    actors: Vec<(usize, Quat, bool)>,
    nodes: Vec<Node>,
    edges: Vec<Edge>,
    graph: Graph,
    parent: Vec<usize>,
    order: Vec<(usize, usize)>,
    sorted: Vec<Event>,
    applied: Vec<Event>,
    shifts: Vec<DVec3>,
}
impl Batch {
    // One overflow event disables continuation without duplicating a
    // dense pile's entire contact list. Recycle the buffers across ticks.
    pub(super) fn record(&mut self, event: Event) {
        if self.applied.len() <= MAX_CARRY_EVENTS {
            self.applied.push(event);
        }
    }

    pub(super) fn publish(&mut self, events: &mut Vec<Event>) {
        events.clear();
        events.extend_from_slice(&self.applied);
        self.applied.clear();
    }

    fn sample(&mut self, bodies: &[FallingBody], travel: Travel, fraction: f64) -> usize {
        let slot = travel.index;
        if let Some(&i) = self.slots.get(&slot) {
            return i;
        }
        let i = self.nodes.len();
        let b = &bodies[slot];
        let center = travel.before.center.lerp(b.center, fraction);
        let (motion, rotation) =
            shared::Motion::rewound(b, travel.before.pose(), center, fraction as f32);
        let inverse_mass = f64::from(b.mass).recip();
        self.nodes.push(Node {
            id: b.id,
            center,
            velocity: motion.velocity.as_dvec3(),
            spin: motion.angular.as_dvec3(),
            inverse_mass,
            inverse_inertia: b.inertia.world_inverse(rotation) * inverse_mass,
        });
        self.actors.push((slot, rotation, false));
        self.slots.insert(slot, i);
        i
    }
    /// Partition by shared travel before selecting a solver. An unrelated
    /// singleton must retain its pair skin. An unrelated stale TOI must
    /// never disable the simultaneous solver for an entire scene.
    pub(super) fn resolve(
        &mut self,
        bodies: &mut [FallingBody],
        events: &[Event],
        impacts: &mut Vec<impact::CollisionWork>,
    ) {
        fn root(parent: &mut [usize], mut i: usize) -> usize {
            while parent[i] != i {
                parent[i] = parent[parent[i]];
                i = parent[i];
            }
            i
        }
        self.slots.clear();
        self.parent.clear();
        self.parent.extend(0..events.len());
        let mut joined = false;
        for (k, e) in events.iter().enumerate() {
            for id in [e.a.index, e.b.index] {
                if let Some(previous) = self.slots.insert(id, k) {
                    let a = root(&mut self.parent, k);
                    let b = root(&mut self.parent, previous);
                    self.parent[a.max(b)] = a.min(b);
                    joined = true;
                }
            }
        }
        if !joined {
            for e in events {
                if let Some(event) = resolve_pair(bodies, e, impacts) {
                    self.record(event);
                }
            }
            return;
        }
        self.order.clear();
        for k in 0..events.len() {
            self.order.push((root(&mut self.parent, k), k));
        }
        self.order.sort_unstable();
        let mut sorted = std::mem::take(&mut self.sorted);
        sorted.clear();
        sorted.extend(self.order.iter().map(|&(_, i)| events[i]));
        let mut start = 0;
        while start < events.len() {
            let mut end = start + 1;
            while end < events.len() && self.order[end].0 == self.order[start].0 {
                end += 1;
            }
            let group = &sorted[start..end];
            if group.len() == 1 || !self.solve(bodies, group, impacts) {
                for e in group {
                    if let Some(event) = resolve_pair(bodies, e, impacts) {
                        self.record(event);
                    }
                }
            }
            start = end;
        }
        self.sorted = sorted;
    }

    fn solve(
        &mut self,
        bodies: &mut [FallingBody],
        events: &[Event],
        impacts: &mut Vec<impact::CollisionWork>,
    ) -> bool {
        // A shortened path no longer has the predicted TOI. Keep the
        // existing individual resweeps in that case. Resting terrain
        // supports are handled separately, never by this free graph.
        if events.iter().any(|e| {
            let (a, b) = (&bodies[e.a.index], &bodies[e.b.index]);
            a.resting
                || b.resting
                || State::from_body(a) != e.after_a
                || State::from_body(b) != e.after_b
        }) {
            return false;
        }
        self.slots.clear();
        self.actors.clear();
        self.nodes.clear();
        self.edges.clear();
        let fraction = events[0].hit.fraction;
        for e in events {
            let pair = [
                self.sample(bodies, e.a, fraction),
                self.sample(bodies, e.b, fraction),
            ];
            self.edges.push(Edge {
                pair,
                feature: 0,
                point: e.hit.point,
                constraint: Constraint::Contact {
                    normal: e.hit.normal.as_dvec3(),
                    friction: 0.65,
                },
            });
        }
        let reactions = self.graph.solve(&mut self.nodes, &self.edges, 24);
        let mut overlap = false;
        for ((edge, r), e) in self.edges.iter().zip(reactions).zip(events) {
            if r.impulse != DVec3::ZERO {
                if self.applied.len() <= MAX_CARRY_EVENTS {
                    self.applied.push(*e);
                }
                overlap |= e.hit.penetration > 0.;
                for &i in &edge.pair {
                    self.actors[i].2 = true;
                }
            }
        }
        if overlap {
            // A pairwise separation can push the middle member of a
            // stack straight back into its neighbour. Project *residual*
            // overlaps, sweeping in both directions to propagate that
            // reaction through a short stack. Never attract two bodies.
            self.shifts.clear();
            self.shifts.resize(self.nodes.len(), DVec3::ZERO);
            for pass in 0..6 {
                let mut largest = 0f64;
                for step in 0..events.len() {
                    let k = if pass % 2 == 0 { step } else { events.len() - 1 - step };
                    let [i, j] = self.edges[k].pair;
                    if !self.actors[i].2 || !self.actors[j].2 {
                        continue;
                    }
                    let hit = events[k].hit;
                    let target = if hit.penetration > 0. { overlap_gap(hit) } else { 0. };
                    let n = hit.normal.as_dvec3().normalize_or_zero();
                    let gap = n.dot(self.shifts[i] - self.shifts[j]);
                    if target > gap {
                        let a = self.nodes[i].inverse_mass;
                        let b = self.nodes[j].inverse_mass;
                        let delta = n * ((target - gap) / (a + b));
                        self.shifts[i] += a * delta;
                        self.shifts[j] -= b * delta;
                        largest = largest.max(target - gap);
                    }
                }
                if largest < 1e-6 {
                    break;
                }
            }
            // Scale the island together. Individual clamping would move
            // its centre of mass and change its gravitational energy.
            let limit = voxel_size() / 16.;
            let peak = self.shifts.iter().map(|d| d.length_squared())
                .fold(limit * limit, f64::max);
            let scale = limit / peak.sqrt();
            for (node, shift) in self.nodes.iter_mut().zip(&self.shifts) {
                node.center += *shift * scale;
            }
        }
        for (&(slot, rotation, changed), node) in self.actors.iter().zip(&self.nodes) {
            if changed {
                let b = &mut bodies[slot];
                b.center = node.center;
                b.rotation = rotation;
                shared::Motion {
                    velocity: node.velocity.as_vec3(),
                    angular: node.spin.as_vec3(),
                }
                .apply(b);
            }
        }
        // Emit one fracture budget per contact irrespective of how many
        // iterations were needed. Sliding dissipation is unavailable.
        for (e, r) in events.iter().zip(reactions) {
            let h = e.hit;
            let magnitude = r.impulse.dot(h.normal.as_dvec3()) as f32;
            let closing = r.peak_closing as f32;
            if !impact::CollisionWork::active(closing, magnitude) {
                continue;
            }
            let (a, b) = (&bodies[e.a.index], &bodies[e.b.index]);
            impacts.extend(
                impact::CollisionWork::new(
                    impact::BodySite::at(a, h.cells[0], h.point),
                    impact::Surface::Body(impact::BodySite::at(b, h.cells[1], h.point)),
                    h.normal * magnitude,
                    closing,
                    a.radius.max(b.radius) * 2.,
                )
                .limit_work(r.normal_loss as f32),
            );
        }
        true
    }
}
