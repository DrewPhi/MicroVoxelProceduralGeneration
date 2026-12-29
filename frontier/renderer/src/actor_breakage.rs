//! Secondary damage to articulated wreckage. Only a solved, closing
//! contact can debit a joint. Never apply the pair impulse a second time.
use super::*;
use crate::physics::contact::graph::Resultant;

pub(super) struct Strike {
    slot: usize,
    id: u64,
    station: usize,
    local: Vec3,
    impulse: Vec3,
    work: f64,
}

fn kinetic(node: Node) -> f64 {
    let linear = node.velocity.length_squared() / node.inverse_mass;
    let angular = node.spin.dot(node.inverse_inertia.inverse() * node.spin);
    0.5 * (linear + angular)
}

impl Strike {
    pub(super) fn capture(
        slot: usize, part: &Fragment, point: DVec3, hit: &Resultant,
    ) -> Option<Self> {
        let work = hit.normal_loss.min(hit.loss);
        // Match the threshold for a terrain strike on a detached assembly.
        if !work.is_finite() || work <= 280. {
            return None;
        }
        let inverse = part.pose.orientation.conjugate();
        let local = inverse * (point - part.pose.center).as_vec3();
        let station = part.source.as_ref()?.joint_at(part.shape.center, local)?;
        // An isolated swept pair may still drift or spin before publication.
        Some(Self {
            slot,
            id: part.runtime_id,
            station,
            local,
            impulse: inverse * hit.impulse.as_vec3(),
            work,
        })
    }
}

impl Scene {
    pub(super) fn break_pairs(&mut self, loads: Vec<Strike>) {
        for load in loads {
            let body = &mut self.bodies[load.slot];
            // A prior edge in this island may have replaced this slot.
            // Its other solved impulses are already in the inherited motion.
            if body.runtime_id != load.id {
                continue;
            }
            let before = body.node();
            let point = body.pose.center + (body.pose.orientation * load.local).as_dvec3();
            let impulse = body.pose.orientation * load.impulse;
            let mut limit = load.work;
            // A budget-limited split may leave no work for splinter recoil.
            // Retry once with the measured launch work reserved, otherwise
            // leave the unsplit post-impact body and count the loss as heat.
            for _ in 0..2 {
                let mut trial = Fragment {
                    runtime_id: body.runtime_id,
                    shape: Arc::clone(&body.shape),
                    pose: body.pose,
                    velocity: body.velocity,
                    angular: body.angular,
                    source: body.source.clone(),
                    sleep: body.sleep,
                    clock: body.clock,
                };
                let mut remaining = limit;
                let mut spawned = Vec::new();
                crate::aircraft_damage::load_fragment(
                    &mut trial, point, impulse, Some(load.station), Some(&mut remaining), &mut spawned,
                );
                let spent = limit - remaining;
                if trial.runtime_id == before.id {
                    // Persistent yielding without a change in connectivity.
                    body.source = trial.source;
                    self.pair_joints_j += spent;
                    break;
                }
                trial.balance_split(before, &spawned);
                let after = kinetic(trial.node())
                    + spawned.iter().map(|part| kinetic(part.node())).sum::<f64>();
                let delta = after - kinetic(before);
                if !delta.is_finite() || delta >= load.work {
                    break;
                }
                let launch = delta.max(0.);
                if spent + launch > load.work {
                    limit = load.work - launch;
                    continue;
                }
                self.pair_joints_j += spent;
                self.pair_launch_j += launch;
                // Replacing the aggregate inertia with individual cells
                // can also dissipate a little more kinetic energy.
                self.pair_loss_j += (-delta).max(0.);
                *body = trial;
                self.publish_split(load.slot, spawned);
                break;
            }
        }
    }
}

#[cfg(test)]
#[path = "actor_breakage_tests.rs"]
mod tests;
