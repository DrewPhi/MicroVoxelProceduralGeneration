//! One ordered contact stream for the vessel, native solids, and wreckage.
//! A rigid body is rewound at most once per island. Simultaneous hits share
//! its inverse mass and spin. A stopped sweep cannot hit a more distant target.
use super::*;
use crate::physics::contact::graph::{Constraint, Edge, Graph, Node};
use crate::rowboat::Boat;
use std::collections::{HashMap, HashSet};

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Actor {
    Hull,
    Rock(usize),
    Part(usize),
}
#[derive(Clone, Copy)]
struct Event {
    actors: [Actor; 2],
    start: [Pose; 2],
    hit: sweep::Hit,
}

struct Set<'a> {
    parts: &'a mut [Fragment],
    rocks: &'a mut [FallingBody],
    hull: Option<&'a mut Boat>,
}

#[path = "actor_drift.rs"]
mod drift;

impl Set<'_> {
    fn sample(&mut self, actor: Actor, start: Pose, t: f64) -> (Node, Pose, Vec3) {
        match actor {
            Actor::Hull => {
                let hull = self.hull.as_mut().unwrap();
                let end = hull.contact_pose();
                let spin = hull.saved_spin();
                if t < 1. {
                    hull.rewind_pose(start, t);
                }
                (hull.node(), end, spin)
            }
            Actor::Rock(i) => {
                let rock = &mut self.rocks[i];
                let (center, orientation) = rock.world_pose();
                let end = Pose {
                    center,
                    orientation,
                };
                let spin = if t < 1. {
                    rock.rewind_contact(start, t)
                } else {
                    rock.node().spin.as_vec3()
                };
                (rock.node(), end, spin)
            }
            Actor::Part(i) => {
                let part = &mut self.parts[i];
                let end = part.pose;
                let spin = part.angular;
                if t < 1. {
                    let inverse = part.shape.inverse_inertia.as_dmat3();
                    let mass = crate::physics::Rotation {
                        tensor: inverse.inverse(),
                        inverse,
                    };
                    (part.pose.orientation, part.angular) =
                        crate::falling_body::rigid_rotation::rewind(
                            mass,
                            start.orientation,
                            end.orientation,
                            spin,
                            t as f32,
                        );
                    part.pose.center = start.center.lerp(end.center, t);
                }
                (part.node(), end, spin)
            }
        }
    }

    fn solve(
        &mut self,
        events: &mut [Event],
        loss: &mut f64,
        mut impacts: Option<&mut Vec<Event>>,
    ) -> Vec<(usize, DVec3)> {
        if events.is_empty() {
            return Vec::new();
        }
        events.sort_unstable_by(|a, b| a.hit.t.total_cmp(&b.hit.t));
        let mut stopped = HashSet::new();
        let mut slots = HashMap::new();
        let mut saved = Vec::new();
        let mut nodes = Vec::new();
        let mut edges = Vec::new();
        let mut graph = Graph::default();
        let mut touched = Vec::new();
        for group in events.chunk_by(|a, b| (a.hit.t - b.hit.t).abs() < 1e-8) {
            let t = group[0].hit.t;
            slots.clear();
            saved.clear();
            nodes.clear();
            edges.clear();
            for event in group {
                if event.actors.iter().any(|a| stopped.contains(a)) {
                    continue;
                }
                let pair = std::array::from_fn(|k| {
                    let actor = event.actors[k];
                    *slots.entry(actor).or_insert_with(|| {
                        let (node, end, spin) = self.sample(actor, event.start[k], t);
                        let index = nodes.len();
                        nodes.push(node);
                        saved.push((actor, end, spin, false));
                        index
                    })
                });
                let friction = if event.actors[0] == Actor::Hull {
                    0.48
                } else {
                    0.53
                };
                edges.push(Edge {
                    pair,
                    feature: 0,
                    point: event.hit.point,
                    constraint: Constraint::Contact {
                        normal: event.hit.normal,
                        friction,
                    },
                });
            }
            for (edge, r) in edges.iter().zip(graph.solve(&mut nodes, &edges, 12)) {
                if r.impulse.length_squared() < 1e-18 {
                    continue;
                }
                if let Some(out) = impacts.as_mut().filter(|out| t < 1. && out.len() < 2) {
                    let actors = edge.pair.map(|i| saved[i].0);
                    if let Some(event) = group.iter().find(|e| e.actors == actors) {
                        out.push(*event);
                    }
                }
                for i in edge.pair {
                    saved[i].3 = true;
                }
                if matches!(saved[edge.pair[0]].0, Actor::Part(_)) {
                    *loss += r.loss;
                }
            }
            for ((actor, end, spin, active), node) in saved.drain(..).zip(nodes.drain(..)) {
                if !active {
                    if t < 1. {
                        match actor {
                            Actor::Hull => self.hull.as_mut().unwrap().restore_pose(end, spin),
                            Actor::Part(i) => {
                                self.parts[i].pose = end;
                                self.parts[i].angular = spin;
                            }
                            Actor::Rock(i) => self.rocks[i].restore_contact(end, spin),
                        }
                    }
                    continue;
                }
                match actor {
                    Actor::Hull => self.hull.as_mut().unwrap().apply_node(node),
                    Actor::Part(i) => {
                        let p = &mut self.parts[i];
                        p.velocity = node.velocity.as_vec3();
                        p.angular = node.spin.as_vec3();
                        p.sleep = 0.;
                    }
                    Actor::Rock(i) => {
                        let rock = &mut self.rocks[i];
                        let (_, q) = rock.world_pose();
                        rock.launch(node.center, q, node.velocity.as_vec3(), node.spin.as_vec3());
                        touched.push((i, end.center));
                    }
                }
                if t < 1. {
                    stopped.insert(actor);
                }
            }
        }
        touched
    }
}

fn hull_events(
    events: &mut Vec<Event>,
    boat: &Boat,
    rocks: &[FallingBody],
    start: Pose,
    candidates: &[(usize, Pose)],
) {
    for &(i, old) in candidates {
        let Some(b) = rocks.get(i) else { continue };
        if let Some(hit) = boat.first_contact(b, start, old) {
            events.push(Event {
                actors: [Actor::Hull, Actor::Rock(i)],
                start: [start, old],
                hit,
            });
        }
    }
}

#[cfg(test)]
pub(crate) fn test_hull(
    boat: &mut Boat,
    rocks: &mut [FallingBody],
    start: Pose,
    candidates: &[(usize, Pose)],
) -> Vec<(usize, DVec3)> {
    let mut events = Vec::new();
    hull_events(&mut events, boat, rocks, start, candidates);
    Set {
        parts: &mut [],
        rocks,
        hull: Some(boat),
    }
    .solve(&mut events, &mut 0., None)
}

impl Scene {
    #[cfg(test)]
    pub(crate) fn resolve_actors(
        &mut self,
        rocks: &mut [FallingBody],
        contacts: &mut SettledBodies,
        vessel: Option<(&mut Boat, Pose, &mut FallingBody)>,
    ) {
        self.resolve(rocks, contacts, vessel, None);
    }

    pub(crate) fn resolve_actors_in(
        &mut self,
        rocks: &mut [FallingBody],
        contacts: &mut SettledBodies,
        vessel: Option<(&mut Boat, Pose, &mut FallingBody)>,
        world: &World,
        dt: f32,
    ) {
        self.resolve(rocks, contacts, vessel, Some((world, dt)));
    }

    fn resolve(
        &mut self,
        rocks: &mut [FallingBody],
        contacts: &mut SettledBodies,
        mut vessel: Option<(&mut Boat, Pose, &mut FallingBody)>,
        continuation: Option<(&World, f32)>,
    ) {
        if !crate::physics::enabled() {
            return;
        }
        let mut events = Vec::new();
        // Render grids are exact rigid hull geometry. They have a different
        // pivot from the loaded boat and never contribute another mass.
        let old_hull =
            vessel
                .as_mut()
                .filter(|_| !self.bodies.is_empty())
                .map(|(boat, _, grid)| {
                    let (center, orientation) = grid.world_pose();
                    let (pivot, q) = boat.poses()[0];
                    grid.set_model_pose(pivot, q);
                    Pose {
                        center,
                        orientation,
                    }
                });
        for (slot, part) in self.bodies.iter().enumerate() {
            let from = self.contact_starts.get(slot).copied().unwrap_or(part.pose);
            let radius = part
                .shape
                .collision_points
                .iter()
                .map(|g| g.radius)
                .fold(part.shape.size.length() * 0.5, f32::max);
            if let (Some(old), Some((_, start, grid))) = (old_hull, vessel.as_ref()) {
                let (end, _) = grid.world_pose();
                if sweep::reaches(
                    from.center - old.center,
                    part.pose.center - end,
                    f64::from(radius + grid.contact_radius()),
                ) {
                    if let Some(hit) = part.first_hit(grid, from, old) {
                        events.push(Event {
                            actors: [Actor::Part(slot), Actor::Hull],
                            start: [from, *start],
                            hit,
                        });
                    }
                }
            }
            for (i, old) in contacts.swept_candidates(rocks, from.center, part.pose.center, radius)
            {
                if rocks[i].sleeping() && part.sleep >= 1.2 {
                    continue;
                }
                if let Some(hit) = part.first_hit(&rocks[i], from, old) {
                    events.push(Event {
                        actors: [Actor::Part(slot), Actor::Rock(i)],
                        start: [from, old],
                        hit,
                    });
                }
            }
        }
        self.contact_starts.clear();
        let hull_start = vessel.as_ref().map(|(_, pose, _)| pose.center);
        let hull = vessel.map(|(boat, start, _)| {
            let candidates = contacts.vessel_candidates(rocks, start.center, boat.position());
            hull_events(&mut events, boat, rocks, start, &candidates);
            boat
        });
        let mut set = Set {
            rocks,
            parts: &mut self.bodies,
            hull,
        };
        let mut impacts = Vec::new();
        let capture = continuation.is_some();
        let touched = set.solve(
            &mut events,
            &mut self.pair_loss_j,
            capture.then_some(&mut impacts),
        );
        for (i, center) in touched {
            contacts.wake_at(i, &set.rocks[i], center);
        }
        if let (Some((world, dt)), [impact]) = (continuation, impacts.as_slice()) {
            set.resume_pair(
                world,
                dt,
                *impact,
                contacts,
                &mut self.pair_loss_j,
                hull_start,
            );
        }
    }
}
