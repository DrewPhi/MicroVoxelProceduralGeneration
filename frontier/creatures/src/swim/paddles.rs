//! Internal bridge from the aquatic load solver to the reduced body's
//! independently integrated paws and floating base. See crate::swim.
use super::{Animal, Swing, TICK, V};
impl Animal {
    pub(crate) fn end_paddling(&mut self) {
        for f in &mut self.feet {
            f.swing = None;
        }
    }
    pub(crate) fn water_load(&mut self, force: V, torque: V) {
        self.velocity += force * (TICK / self.mass);
        self.spin += self.world_inertia().inverse() * torque * TICK;
    }
    pub(crate) fn wet_foot(&mut self, i: usize, force: V, target: Option<V>) {
        let f = &mut self.feet[i];
        f.velocity += force * (TICK / f.mass);
        if let Some(goal) = target {
            // A single moving motor target, compatible with the planner's
            // force limits. Actual terrain contact and reach stops still
            // run through Animal::step for every foot every tick.
            f.swing = Some(Swing {
                from: goal,
                to: goal,
                t: 0.,
                duration: self.rig.swing_seconds,
                peak: goal.y,
            });
        }
    }
}
// All wet voxel centres are offsets from these pivots. The upper leg
// cannot reach further than its socket plus its own length. Restored legs
// can initially be outside this IK envelope, so include every inherited
// pose. No need to reconstruct the poses of dry limbs to test a shoreline.
impl Animal {
    pub(crate) fn water_bounds(&self, radius: f64, grid_pitch: f64) -> (V, V) {
        let mut lo = self.body.at;
        let mut hi = self.body.at;
        let mut include = |p: V| {
            lo = lo.min(p);
            hi = hi.max(p);
        };
        for foot in &self.feet {
            include(foot.at);
            if let Some(parts) = foot.inherited.as_deref() {
                for p in parts {
                    include(p.at);
                }
            }
        }
        for link in &self.links {
            include(link.pose.at);
        }
        let rig = &self.rig;
        let upper = rig
            .limbs
            .iter()
            .map(|leg| leg.socket.length() + leg.reach[0])
            .fold(0_f64, f64::max);
        let arm = V::splat(upper);
        lo = lo.min(self.body.at - arm);
        hi = hi.max(self.body.at + arm);
        let slop = 64. * f64::EPSILON * (1. + lo.abs().max(hi.abs()).max_element() + radius);
        let pad = V::splat(radius + slop);
        // Include navigation::corridor's three support rails too. A dry
        // actor can start aiming at a submerged step before touching it.
        let b = self.trunk_bounds;
        let range =
            b.at.x.abs() + b.half.x + b.half.z + rig.pitch + 3. * rig.stride + 2. * grid_pitch;
        let depth = 1.5 * rig.clearance + 3. * grid_pitch;
        let support = V::new(range, depth, range);
        (
            (lo - pad).min(self.body.at - support),
            (hi + pad).max(self.body.at + support),
        )
    }
}
