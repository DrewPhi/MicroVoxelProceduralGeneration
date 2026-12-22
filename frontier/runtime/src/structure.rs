//! Reduced structural model for articulated voxel objects. Wrenches are in
//! object axes and moments are about the loaded node's center of mass.
use glam::Vec3;

pub use frontier_physics::Load;

/// Calibrated strength of a member in newtons and newton metres. A joint's
/// members work in parallel. Lower stiffness from yielding transfers load.
#[derive(Clone, Copy, Debug)]
pub struct Member {
    pub force: Vec3,
    pub moment: Vec3,
    pub stiffness: f32,
    pub toughness: f32,
}

#[derive(Clone, Copy, Debug)]
pub struct Joint {
    pub parent: usize,
    pub anchor: Vec3,
    pub axes: glam::Mat3,
    pub members: [Member; 3],
}

#[derive(Clone, Copy, Debug)]
pub struct Node {
    pub center: Vec3,
    pub mass: f32,
    pub joint: Option<Joint>,
}

#[derive(Clone, Copy, Default)]
struct State {
    work: [f32; 3],
    severed: bool,
}

/// Nodes are structural assemblies. The solve order places parents before their children.
/// `solve` uses caller-owned input and internal scratch space without allocating.
#[derive(Clone)]
pub struct Structure<const N: usize> {
    states: [State; N],
    reactions: [Load; N],
    pub peak_utilization: f32,
}

impl<const N: usize> Default for Structure<N> {
    fn default() -> Self {
        assert!(N <= 64);
        Self {
            states: [State::default(); N],
            reactions: [Load::default(); N],
            peak_utilization: 0.,
        }
    }
}

impl<const N: usize> Structure<N> {
    /// Persistent yield work. Reactions are scratch and are replaced by
    /// the next solve before they are consumed.
    pub fn joint_state(&self, node: usize) -> ([f32; 3], bool) {
        let s = self.states[node];
        (s.work, s.severed)
    }

    /// Restore only states the joint solver could have produced. The root
    /// and unassigned slots have no joint and always carry zero work.
    pub fn restore_joint(
        &mut self,
        node: usize,
        joint: Option<&Joint>,
        work: [f32; 3],
        severed: bool,
    ) -> bool {
        let Some(state) = self.states.get_mut(node) else {
            return false;
        };
        let valid = match joint {
            None => !severed && work == [0.; 3],
            Some(j) => {
                work.iter()
                    .zip(&j.members)
                    .all(|(&w, m)| (0. ..=m.toughness).contains(&w))
                    && severed == work.iter().zip(&j.members).all(|(&w, m)| w >= m.toughness)
            }
        };
        if valid {
            *state = State { work, severed };
        }
        valid
    }

    pub fn reaction(&self, node: usize) -> Load {
        self.reactions[node]
    }

    /// Return masks of disconnected assemblies. Mask 0 in the result is the
    /// surviving root component, followed by the newly separated components.
    /// A false return means no connectivity changed during this step.
    pub fn solve(
        &mut self,
        nodes: &[Node; N],
        active: u64,
        loads: &[Load; N],
        dt: f32,
        detached: &mut Vec<u64>,
    ) -> bool {
        self.solve_in_order(nodes, active, loads, dt, detached, 1..N)
    }

    /// Solve using a parent-first traversal. Node zero remains the root.
    pub fn solve_in_order(
        &mut self,
        nodes: &[Node; N],
        active: u64,
        loads: &[Load; N],
        dt: f32,
        detached: &mut Vec<u64>,
        order: impl DoubleEndedIterator<Item = usize> + Clone,
    ) -> bool {
        self.solve_budgeted(nodes, active, loads, dt, detached, order, None)
    }

    /// For an impulse-driven structure, debit only the irreversible joint
    /// deformation. The caller has already paid for the opposing surface.
    /// Continuous, externally driven loads keep their original yield law.
    pub fn solve_impact(
        &mut self,
        nodes: &[Node; N],
        active: u64,
        loads: &[Load; N],
        dt: f32,
        detached: &mut Vec<u64>,
        order: impl DoubleEndedIterator<Item = usize> + Clone,
        remaining_j: &mut f64,
    ) -> bool {
        self.solve_budgeted(nodes, active, loads, dt, detached, order, Some(remaining_j))
    }

    fn solve_budgeted(
        &mut self,
        nodes: &[Node; N],
        active: u64,
        loads: &[Load; N],
        dt: f32,
        detached: &mut Vec<u64>,
        order: impl DoubleEndedIterator<Item = usize> + Clone,
        mut remaining_j: Option<&mut f64>,
    ) -> bool {
        self.reactions = *loads;
        self.peak_utilization = 0.;
        let mut changed = false;
        for child in order.clone().rev() {
            if active & (1 << child) == 0 {
                continue;
            }
            let node = nodes[child];
            let joint = node.joint.expect("non-root structure node has a joint");
            let state = &mut self.states[child];
            if state.severed || active & (1 << joint.parent) == 0 {
                continue;
            }
            let load = self.reactions[child];
            let moment = load.moment + (node.center - joint.anchor).cross(load.force);
            let frame = joint.axes.transpose();
            let force = frame * load.force;
            let bend = frame * moment;

            // Yielding softens a member, so surviving members progressively
            // take its share. Toughness is the normalized failure work.
            let weights: [f32; 3] = std::array::from_fn(|i| {
                let m = &joint.members[i];
                let life = (1. - state.work[i] / m.toughness).max(0.);
                if life == 0. {
                    0.
                } else {
                    m.stiffness * (0.25 + 0.75 * life)
                }
            });
            let total: f32 = weights.iter().sum();
            for (i, share) in weights.into_iter().enumerate() {
                if share == 0. {
                    continue;
                }
                let m = joint.members[i];
                let utilization = ((force / m.force).length_squared()
                    + (bend / m.moment).length_squared())
                .sqrt()
                    * (share / total);
                self.peak_utilization = self.peak_utilization.max(utilization);
                let plastic = (utilization - 1.).max(0.);
                let before = state.work[i];
                let proposed = (before + plastic * (1. + plastic) * dt).min(m.toughness);
                if let Some(budget) = remaining_j.as_deref_mut() {
                    // Calibrated failure displacement of 10 mm at the
                    // member's rated force. Charge only *new* yield. Keep
                    // exact stored f32 endpoints when debiting f64 joules.
                    let unit = 0.010 * f64::from(m.force.max_element()) / f64::from(m.toughness);
                    if proposed > before && unit > 0. && budget.is_finite() && *budget > 0. {
                        let mut paid = proposed.min((f64::from(before) + *budget / unit) as f32);
                        let cost = |end: f32| (f64::from(end) - f64::from(before)) * unit;
                        if cost(paid) > *budget {
                            paid = f32::from_bits(paid.to_bits() - 1);
                        }
                        if paid > before && cost(paid) <= *budget {
                            *budget -= cost(paid);
                            state.work[i] = paid;
                        }
                    }
                } else {
                    state.work[i] = proposed;
                }
            }
            if state
                .work
                .iter()
                .zip(&joint.members)
                .all(|(work, m)| *work >= m.toughness)
            {
                state.severed = true;
                changed = true;
                continue;
            }

            let parent = &mut self.reactions[joint.parent];
            parent.apply(load.force, joint.anchor - nodes[joint.parent].center);
            parent.moment += moment;
        }
        if !changed {
            return false;
        }
        let mut component = [0; N];
        detached.clear();
        detached.push(active & 1);
        for i in order {
            if active & (1 << i) == 0 {
                continue;
            }
            let parent = nodes[i].joint.unwrap().parent;
            component[i] = if self.states[i].severed || active & (1 << parent) == 0 {
                detached.push(0);
                detached.len() - 1
            } else {
                component[parent]
            };
            detached[component[i]] |= 1 << i;
        }
        detached.retain(|mask| *mask != 0);
        true
    }
}

#[cfg(test)]
mod impact_tests {
    use super::*;

    #[test]
    fn partial_yield_recharges_only_the_remaining_bond_after_restore() {
        let root = Node {
            center: Vec3::ZERO,
            mass: 1.,
            joint: None,
        };
        let member = Member {
            force: Vec3::splat(100.),
            moment: Vec3::splat(100.),
            stiffness: 1.,
            toughness: 1.,
        };
        let joint = Joint {
            parent: 0,
            anchor: Vec3::ZERO,
            axes: glam::Mat3::IDENTITY,
            members: [member; 3],
        };
        let nodes = [
            root,
            Node {
                joint: Some(joint),
                ..root
            },
        ];
        let mut loads = [Load::default(); 2];
        loads[1].force = Vec3::Y * 30_000.;
        let mut s = Structure::default();
        let mut split = Vec::new();
        let hit = |s: &mut Structure<2>, budget: &mut f64, split: &mut Vec<u64>| {
            s.solve_impact(&nodes, 3, &loads, 0.01, split, 1..2, budget)
        };
        let mut work = 1.25;
        assert!(!hit(&mut s, &mut work, &mut split));
        assert_eq!(work, 0.);
        let (damage, failed) = s.joint_state(1);
        assert_eq!(damage, [1., 0.25, 0.]);
        let mut restored = Structure::default();
        assert!(restored.restore_joint(1, Some(&joint), damage, failed));
        assert!(!hit(&mut restored, &mut work, &mut split));
        assert_eq!(restored.joint_state(1), (damage, failed));
        work = 2.;
        assert!(hit(&mut restored, &mut work, &mut split));
        assert_eq!(work, 0.25);
        assert_eq!(split, vec![1, 2]);
        assert!(!hit(&mut restored, &mut work, &mut split));
        assert_eq!(work, 0.25);
    }
}
