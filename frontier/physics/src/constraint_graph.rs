//! Transient velocity constraints on a snapshot of rigid poses. The caller
//! supplies stable body keys and per-pair feature keys. Indices are local
//! to this snapshot, including on restore and after a fracture.
use super::{EngineSolver, Site, Solver};
use crate::hinge::Motor;
use glam::{DMat3, DVec3};

#[derive(Clone, Copy, Debug)]
pub struct Node {
    pub id: u64,
    pub center: DVec3,
    pub velocity: DVec3,
    pub spin: DVec3,
    pub inverse_mass: f64,
    pub inverse_inertia: DMat3,
}

impl Node {
    pub fn site(&self, point: DVec3) -> Site {
        let arm = point - self.center;
        Site {
            arm,
            velocity: self.velocity + self.spin.cross(arm),
            inverse_mass: self.inverse_mass,
            inverse_inertia: self.inverse_inertia,
        }
    }
    pub fn receive(&mut self, arm: DVec3, j: DVec3, k: DVec3) {
        self.velocity += j * self.inverse_mass;
        self.spin += self.inverse_inertia * (arm.cross(j) + k);
    }
    fn fixed(&self) -> bool {
        self.inverse_mass == 0. && self.inverse_inertia == DMat3::ZERO
    }
}

#[derive(Clone, Copy, Debug)]
pub enum Constraint {
    Contact {
        normal: DVec3,
        friction: f64,
    },
    /// Bilateral pin along one direction at the joint. Combine three
    /// orthogonal directions for a passive ball and socket.
    Axis {
        axis: DVec3,
    },
    Hinge {
        axis: DVec3,
        motor: Motor,
    },
}
#[derive(Clone, Copy, Debug)]
pub struct Edge {
    pub pair: [usize; 2],
    pub feature: u64,
    pub point: DVec3,
    pub constraint: Constraint,
}
#[derive(Clone, Copy, Default, Debug)]
pub struct Resultant {
    pub impulse: DVec3,
    pub couple: DVec3,
    pub loss: f64,
    pub normal_loss: f64,
    pub peak_closing: f64,
    pub spent_impulse: f64,
    pub spent_work: f64,
    pub motor_work: f64,
}

impl Edge {
    fn project<S: Solver>(self, bodies: &mut [Node], out: &mut Resultant) -> f64 {
        let [i, j] = self.pair;
        let a = bodies[i].site(self.point);
        let b = bodies[j].site(self.point);
        let (impulse, couple) = match self.constraint {
            Constraint::Contact { normal, friction } => {
                let exchange = S::stop(a, b, normal, friction);
                out.peak_closing = out
                    .peak_closing
                    .max(-(a.velocity - b.velocity).dot(normal.normalize_or_zero()));
                out.loss += exchange.loss;
                out.normal_loss += exchange.normal_loss;
                (exchange.impulse, DVec3::ZERO)
            }
            Constraint::Axis { axis } => {
                let impulse = S::axis(a, b, axis, 0., f64::INFINITY);
                out.loss += (-0.5 * impulse.dot(a.velocity - b.velocity)).max(0.);
                (impulse, DVec3::ZERO)
            }
            Constraint::Hinge { axis, mut motor } => {
                // A pass revisits the same motor. Never replenish its
                // torque/work budget until the next physical step.
                motor.impulse_limit = (motor.impulse_limit - out.spent_impulse).max(0.);
                motor.work_limit = (motor.work_limit - out.spent_work).max(0.);
                let spin = bodies[i].spin - bodies[j].spin;
                let Some(r) = S::hinge(a, b, spin, axis, motor) else {
                    return 0.;
                };
                out.spent_impulse += r.motor_impulse.abs();
                out.spent_work += r.motor_work.max(0.);
                out.motor_work += r.motor_work;
                out.loss += r.passive_loss;
                (r.impulse, r.couple)
            }
        };
        out.impulse += impulse;
        out.couple += couple;
        bodies[i].receive(a.arm, impulse, couple);
        bodies[j].receive(b.arm, -impulse, -couple);
        let spin = (a.inverse_inertia * (a.arm.cross(impulse) + couple)).length_squared()
            + (b.inverse_inertia * (b.arm.cross(impulse) + couple)).length_squared();
        spin + impulse.length_squared() * (a.inverse_mass + b.inverse_mass).powi(2)
    }
}

#[derive(Default)]
pub struct Graph {
    parent: Vec<usize>,
    order: Vec<(u64, u64, u64, u64, usize)>,
    results: Vec<Resultant>,
    islands: usize,
}
fn root(parent: &mut [usize], mut i: usize) -> usize {
    while parent[i] != i {
        parent[i] = parent[parent[i]];
        i = parent[i];
    }
    i
}
impl Graph {
    pub fn islands(&self) -> usize {
        self.islands
    }
    /// Return per-edge integrated reactions in input order. Bodies must
    /// have unique IDs. A common static boundary never connects islands.
    /// No warm impulses survive changes of shape or topology.
    #[inline]
    pub fn solve(&mut self, bodies: &mut [Node], edges: &[Edge], passes: usize) -> &[Resultant] {
        self.solve_with::<EngineSolver>(bodies, edges, passes)
    }

    /// Use a different constraint solver for this snapshot, reusing the
    /// same scratch space and deterministic sweep order as `solve`.
    pub fn solve_with<S: Solver>(
        &mut self,
        bodies: &mut [Node],
        edges: &[Edge],
        passes: usize,
    ) -> &[Resultant] {
        self.parent.clear();
        self.parent.extend(0..bodies.len());
        self.order.clear();
        self.results.clear();
        self.results.resize(edges.len(), Resultant::default());
        for e in edges {
            let [i, j] = e.pair;
            if bodies[i].fixed() || bodies[j].fixed() {
                continue;
            }
            let a = root(&mut self.parent, i);
            let b = root(&mut self.parent, j);
            if bodies[a].id < bodies[b].id {
                self.parent[b] = a;
            } else {
                self.parent[a] = b;
            }
        }
        for (k, e) in edges.iter().enumerate() {
            let [i, j] = e.pair;
            if i == j || (bodies[i].fixed() && bodies[j].fixed()) {
                continue;
            }
            let r = root(&mut self.parent, if bodies[i].fixed() { j } else { i });
            let (a, b) = (bodies[i].id, bodies[j].id);
            self.order
                .push((bodies[r].id, a.min(b), a.max(b), e.feature, k));
        }
        self.order.sort_unstable();
        self.islands = 0;
        for island in self.order.chunk_by(|a, b| a.0 == b.0) {
            self.islands += 1;
            for pass in 0..passes {
                let mut delta = 0f64;
                for step in 0..island.len() {
                    let index = if pass % 2 == 0 {
                        step
                    } else {
                        island.len() - 1 - step
                    };
                    let k = island[index].4;
                    delta = delta.max(edges[k].project::<S>(bodies, &mut self.results[k]));
                }
                if delta < 1e-20 || island.len() == 1 {
                    break;
                }
            }
        }
        &self.results
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn node(id: u64, x: f64, v: f64) -> Node {
        Node {
            id,
            center: DVec3::X * x,
            velocity: DVec3::X * v,
            spin: DVec3::ZERO,
            inverse_mass: 1.,
            inverse_inertia: DMat3::IDENTITY,
        }
    }
    fn face(i: usize, j: usize, x: f64) -> Edge {
        Edge {
            pair: [i, j],
            point: DVec3::X * x,
            feature: 0,
            constraint: Constraint::Contact {
                normal: -DVec3::X,
                friction: 0.65,
            },
        }
    }

    #[test]
    fn alternate_solver_keeps_tangential_motion_and_accounts_for_only_normal_loss() {
        use super::super::{Exchange, SequentialImpulse};

        struct Frictionless;
        impl Solver for Frictionless {
            fn impact(a: Site, b: Site, normal: DVec3, restitution: f64, _: f64) -> Exchange {
                SequentialImpulse::impact(a, b, normal, restitution, 0.)
            }
        }

        let mut slider = node(1, -1., 2.);
        slider.velocity.y = 1.;
        let mut wall = node(2, 0., 0.);
        wall.inverse_mass = 0.;
        wall.inverse_inertia = DMat3::ZERO;
        let edges = [face(0, 1, -1.)];
        let mut graph = Graph::default();
        let mut pair = [slider, wall];
        let slip = &graph.solve_with::<Frictionless>(&mut pair, &edges, 4)[0];
        assert_eq!(pair[0].velocity, DVec3::Y);
        assert_eq!(slip.impulse, -2. * DVec3::X);
        assert_eq!(slip.loss, 2.);
        assert_eq!(slip.normal_loss, slip.loss);

        // Reuse the graph. Neither reactions nor solver selection may leak.
        let mut pair = [slider, wall];
        let stop = &graph.solve(&mut pair, &edges, 4)[0];
        assert_eq!(pair[0].velocity, DVec3::ZERO);
        assert_eq!(stop.impulse, -slider.velocity);
        assert_eq!(stop.loss, 2.5);
        assert_eq!(stop.normal_loss, 2.);
    }

    #[test]
    fn simultaneous_squeeze_stable_across_order_and_separate_ground_islands() {
        let mut initial = [
            node(8, -1., 2.),
            node(4, 0., 0.),
            node(3, 1., -2.),
            node(5, 3., 3.),
            node(1, 5., -1.),
            node(7, 4., 0.),
        ];
        initial[5].inverse_mass = 0.;
        initial[5].inverse_inertia = DMat3::ZERO;
        let mut edges = [
            face(0, 1, -0.5),
            face(1, 2, 0.5),
            face(3, 5, 3.5),
            face(5, 4, 4.5),
        ];
        let mut g = Graph::default();
        let mut bodies = initial;
        let loss: f64 = g
            .solve(&mut bodies, &edges, 32)
            .iter()
            .map(|r| r.loss)
            .sum();
        assert_eq!(g.islands(), 3);
        assert!((loss - 9.).abs() < 1e-10);
        assert!(bodies.iter().all(|b| b.velocity.length() < 1e-8));
        edges.reverse();
        g.solve(&mut initial, &edges, 32);
        for (a, b) in bodies.iter().zip(initial) {
            assert_eq!(a.velocity, b.velocity)
        }
    }
    #[test]
    fn connected_hinge_cannot_recharge_on_each_iteration() {
        let mut bodies = [node(1, -1., -1.), node(2, 0., 0.), node(3, 1., 1.)];
        let mut edges = [face(0, 1, -0.5), face(1, 2, 0.5)];
        edges[0].constraint = Constraint::Hinge {
            axis: DVec3::X,
            motor: Motor {
                speed: 100.,
                impulse_limit: 1.,
                work_limit: 0.25,
            },
        };
        edges[1].constraint = Constraint::Axis { axis: DVec3::X };
        let mut g = Graph::default();
        let r = g.solve(&mut bodies, &edges, 40);
        assert!((r[0].spent_work - 0.25).abs() < 1e-10 && r[0].spent_impulse <= 1.);
        assert!((r[0].loss + r[1].loss - 1.).abs() < 1e-9);
        assert!(bodies.iter().all(|b| b.velocity.length() < 1e-8));
    }
}
