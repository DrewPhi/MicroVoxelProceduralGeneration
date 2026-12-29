//! Internal bridge from the aquatic load solver to the reduced body's
//! independently integrated paws and floating base. See crate::swim.

use super::{flat, Animal, Drive, Swing, G, Q, TICK, V};
use crate::Terrain;

#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Stroke {
    pub(crate) paddle: bool,
    pub(crate) shore: bool,
    pub(crate) water: V,
    pub(crate) goal: V,
    pub(crate) height: f64,
}

impl Animal {
    pub(crate) fn propelling(&self, index: usize) -> bool {
        self.feet[index].replanting
    }
    pub(crate) fn end_paddling(&mut self) {
        for f in &mut self.feet {
            f.swing = None;
            f.replanting = false;
        }
    }
    pub(crate) fn water_load(&mut self, force: V, torque: V) {
        self.velocity += force * (TICK / self.mass);
        self.spin += self.world_inertia().inverse() * torque * TICK;
    }
    pub(crate) fn wet_paw(&mut self, i: usize, force: V) {
        let f = &mut self.feet[i];
        f.velocity += force * (TICK / f.mass);
    }

    // Solve only the remaining wrench after buoyancy, water resistance
    // and freely moving limbs. All support still passes through the foot
    // motors, traction cones and actual terrain contacts.
    pub(crate) fn ford(
        &mut self,
        terrain: &impl Terrain,
        drive: Drive,
        limbs: &[Stroke],
        immersion: f64,
        swimming: bool,
        mut force: V,
        mut moment: V,
    ) {
        let up = (self.body.orientation * V::Y).y;
        let bracing = (!swimming && (self.righting.is_some() || (immersion < 0.2 && up <= 0.45)))
            || (self.feet.len() == 2
                && (up <= 0.65 || self.righting.is_some())
                && terrain
                    .floor(self.body.at, 0., self.rig.clearance)
                    .is_some());
        let mut drive = drive;
        if bracing && self.recover(terrain, &mut drive, self.world_inertia()) {
            for ((f, leg), stroke) in self.feet.iter_mut().zip(&self.rig.limbs).zip(limbs) {
                if f.replanting {
                    // A dry replant only preloads the sole a few mm.
                    // Pressure on a porous foot can otherwise hold it
                    // above the bed indefinitely. Its own motor must
                    // counter that load before the ground can react.
                    f.force =
                        (f.force + stroke.water).clamp_length_max(leg.force_limit * f.strength);
                }
            }
            return;
        }
        if self.righting.is_some() {
            self.righting = None;
            self.settling = false;
            self.end_paddling();
        }
        let biped = self.feet.len() == 2;
        for (foot, cmd) in self.feet.iter_mut().zip(limbs) {
            // An extended toe can graze the floor for a tick even with
            // the whole swimmer afloat. Latch only when it carries a
            // load beyond its own weight. A deliberate landing still
            // uses the reachable support selected by the planner.
            let bearing = foot.grounded && (immersion <= 0.85 || foot.load > foot.mass * G * 1.2);
            if biped && cmd.shore && (bearing || foot.swing.is_some()) {
                foot.replanting = false;
                continue;
            }
            foot.replanting = cmd.paddle;
            if cmd.paddle {
                foot.swing = None;
            }
        }
        if self.feet.len() == 2 {
            // Retain toe/heel support and the ankle pressure solve. A
            // paddling foot gets a single-tick target, never a foothold.

            let yaw = Q::from_rotation_y(drive.heading);
            let direction = flat(drive.velocity).normalize_or_zero();
            let bank = swimming && limbs[0].shore;
            let a = self.body.at;
            let r = self.rig.clearance;
            let bed = |q| terrain.floor(a + direction * r * q, 0., 1.6 * r);
            let up = bed(0.48).zip(bed(-0.2)).is_some_and(|(a, b)| a > b);
            let carry = 0.48;
            let load = if up {
                (immersion / carry).clamp(0., 1.)
            } else if bank {
                ((immersion - 0.4) / 0.4).clamp(0., 1.)
            } else {
                0.
            };

            self.plan_biped(terrain, drive);
            if load > 0. {
                let ahead = |f: &super::Foot| (f.at - self.body.at).dot(direction);
                if self
                    .feet
                    .iter()
                    .all(|f| f.supporting() && ahead(f) > 0.5 * self.rig.pitch)
                    && self.double_support > self.rig.swing_seconds * 0.25
                {
                    let i = usize::from(ahead(&self.feet[1]) > ahead(&self.feet[0]));
                    let f = &mut self.feet[i];
                    f.swing = Some(Swing {
                        from: f.at,
                        to: f.at,
                        t: TICK,
                        duration: self.rig.swing_seconds,
                        peak: f.at.y + self.rig.lift,
                    });
                    self.last_group = Some(i);
                }
                let lead = 0.08;
                let s = self.rig.pitch;
                for (f, l) in self.feet.iter_mut().zip(&self.rig.limbs) {
                    let Some(sw) = &mut f.swing else {
                        continue;
                    };
                    if sw.t > TICK {
                        continue;
                    }
                    let rear = direction * (lead * l.max_length());
                    let to = flat(self.body.at + yaw * l.rest) + flat(self.velocity) * sw.duration
                        - rear;
                    let dest = flat(sw.to)
                        .lerp(to, load)
                        .with_y(self.body.point(l.socket).y);
                    let h = l.pieces[2]
                        .cells
                        .iter()
                        .filter(|c| c.center.y.abs() < 0.01 * s)
                        .filter_map(|c| {
                            terrain.floor(dest + yaw * c.center, 0., l.max_length() + s)
                        })
                        .max_by(f64::total_cmp);
                    if let Some(h) = h {
                        sw.to = dest.with_y(h + 0.34 * s);
                        sw.peak = sw.to.y.max(f.at.y) + self.rig.lift * 0.68;
                    }
                }
            }
            let mut reaching = [false; 2];
            for (i, (foot, cmd)) in self.feet.iter_mut().zip(limbs).enumerate() {
                if foot.replanting || (!foot.grounded && foot.swing.is_none()) {
                    reaching[i] = true;
                    foot.swing = Some(Swing {
                        from: cmd.goal,
                        to: cmd.goal,
                        t: 0.,
                        duration: self.rig.swing_seconds,
                        peak: cmd.goal.y,
                    });
                }
            }
            if self.feet.iter().any(|f| f.supporting()) {
                let blend = ((immersion - 0.37) / 0.42).clamp(0., 1.);
                if blend > 0. {
                    let mut goal = 0.;
                    let mut count = 0.;
                    for (l, f) in self.rig.limbs.iter().zip(&self.feet) {
                        if f.supporting() {
                            count += 1.;
                            let d = flat(self.body.point(l.socket) - f.at);
                            goal += f.at.y - l.rest.y - d.length_squared() / (2. * l.max_length());
                        }
                    }
                    let speed = flat(drive.velocity)
                        .length()
                        .max(flat(self.velocity).length());
                    let bend = (speed * self.rig.swing_seconds * 0.24).min(self.rig.pitch * 1.2);
                    let rise = goal / count - bend - self.body.at.y;
                    let cap = 7.;
                    force.y += self.mass * blend * (350. * rise - cap).max(0.);
                }
                let rig = &self.rig;
                let step = self.body.at - V::Y * rig.clearance
                    + drive.velocity.with_y(0.) * rig.swing_seconds;
                if let Some(y) = terrain.floor(step, rig.lift, 1.25 * rig.lift) {
                    let low = self
                        .feet
                        .iter()
                        .filter(|f| f.supporting())
                        .map(|f| f.at.y - 0.5 * rig.pitch)
                        .fold(f64::INFINITY, f64::min);
                    let reserve = (low - y).clamp(0., rig.pitch * 1.25);
                    force.y += self.base_mass() * 350. * reserve * 0.85;
                }
            }
            self.actuate_biped_with_load(terrain, drive, self.world_inertia(), force, moment);
            for (foot, temporary) in self.feet.iter_mut().zip(reaching) {
                if temporary {
                    foot.swing = None;
                }
            }
            return;
        }
        self.plan(terrain, drive);
        let rig = &self.rig;
        let len = limbs.len() as f64;
        let height = limbs.iter().map(|cmd| cmd.height).sum::<f64>() / len;
        let r = rig.clearance;
        let mut rise = 0.;
        let mut run = 0.;
        let mut n = 0.;
        let mut shorten = 0.;
        let yaw = Q::from_rotation_y(drive.heading);
        for ((f, l), cmd) in self.feet.iter_mut().zip(&rig.limbs).zip(limbs) {
            rise += l.rest.x * (cmd.height - height);
            run += l.rest.x * l.rest.x;
            let arm = f.at - self.body.at;
            if f.supporting() {
                n += 1.;
                shorten += flat(arm - yaw * l.rest).length_squared() / (2. * r);
            } else {
                let goal = f.swing.as_ref().map(Swing::goal).unwrap_or(cmd.goal);
                let speed = ((goal - f.at) * 52.).clamp_length_max(3.8);
                f.force = (((f.velocity - speed) * 125. - V::Y * G) * f.mass)
                    .clamp_length_max(l.force_limit * f.strength);
                force += f.force;
                moment += arm.cross(f.force);
            }
        }
        if n == 0. {
            return;
        }
        let pitch = (rise / run.max(1e-8)).atan().clamp(-0.42, 0.42);
        let target = height - (shorten / n).min(0.12 * r);
        let y = (target - self.body.at.y) * 300. - self.velocity.y * 29.;
        let demand =
            (flat(drive.velocity - self.velocity) * 9. + V::Y * (G + y)) * self.mass - force;
        let desired = yaw * Q::from_rotation_z(pitch);
        let delta = desired * self.body.orientation.inverse();
        let error = if delta.w < 0. { -delta } else { delta }.to_scaled_axis();
        let torque = self.world_inertia() * (error * 275. - self.spin * 30.) - moment;
        let demand = demand.clamp_length_max(self.mass * G * 1.95);
        let rotational = (torque / r).clamp_length_max(self.mass * G * 0.85);
        self.distribute(demand, rotational, n, r);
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
