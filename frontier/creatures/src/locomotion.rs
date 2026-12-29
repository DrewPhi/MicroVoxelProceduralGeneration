use super::*;
use frontier_physics::{
    contact::{Exchange, Site},
    cuboid, parallel_axis,
};
use glam::DMat3 as Matrix;
#[path = "biped.rs"]
pub(crate) mod biped;
mod clearance;
#[path = "injury.rs"]
mod injury;
#[path = "part_bounds.rs"]
mod part_bounds;
pub(crate) use part_bounds::Bounds;
#[path = "swim/paddles.rs"]
pub(crate) mod paddles;
#[path = "recovery.rs"]
mod recovery;
mod spine;
mod stand;

/// One creature tick per three engine clock ticks.
pub const PERIOD: u64 = 3;
pub const TICK: f64 = PERIOD as f64 / frontier_physics::HZ as f64;
const G: f64 = frontier_physics::GRAVITY as f64;
fn flat(p: V) -> V {
    V::new(p.x, 0., p.z)
}

#[derive(Clone, Copy, Debug)]
pub struct Drive {
    /// Desired velocity in world space, m/s. Walkers use the horizontal part.
    pub velocity: V,
    /// Radians about world +Y, zero along +X.
    pub heading: f64,
    /// World-space look direction.
    pub gaze: V,
    /// Disable the motor controller to observe passive dynamics.
    pub enabled: bool,
}
impl Default for Drive {
    fn default() -> Self {
        Self {
            velocity: V::ZERO,
            heading: 0.,
            gaze: V::X,
            enabled: true,
        }
    }
}

#[derive(Clone, Copy, Debug, Default)]
struct Swing {
    from: V,
    to: V,
    t: f64,
    duration: f64,
    peak: f64,
}
impl Swing {
    // Minimum-jerk XZ transfer. Lift and landing heights are independent.
    fn goal(&self) -> V {
        let u = (self.t / self.duration).clamp(0., 1.);
        let s = u * u * u * (10. + u * (-15. + 6. * u));
        let mut p = self.from.lerp(self.to, s);
        let v = (2. * u - 1.).abs();
        p.y = self.peak
            + v * v * (3. - 2. * v) * (if u < 0.5 { self.from.y } else { self.to.y } - self.peak);
        p
    }
}
#[derive(Clone, Debug)]
pub struct Foot {
    pub at: V,
    pub velocity: V,
    pub grounded: bool,
    /// Normal reaction in newtons, including the weight of the foot.
    pub load: f64,
    pub landings: u64,
    swing: Option<Swing>,
    mass: f64,
    // Immutable geometry follows this leg through detachment/reindexing.
    bounds: [Bounds; 3],
    mount: Option<(usize, V)>,
    force: V,
    ankle_moment: V,
    grip: f64,
    knee_floor: Option<f64>,
    replanting: bool,
    strength: f64,
    // Free joints and collision clearance can carry twist and knee bend
    // outside the gait plane. Retain them until actual re-alignment.
    inherited: Option<Box<[Pose; 3]>>,
}
impl Foot {
    pub fn swinging(&self) -> bool {
        self.swing.is_some() || self.replanting
    }
    fn supporting(&self) -> bool {
        self.grounded && !self.swinging()
    }
}

#[derive(Clone, Debug)]
struct Link {
    pose: Pose,
    velocity: V,
    bounds: Bounds,
    inherited: bool,
}
crate::checkpoint::fields!(Swing, from, to, t, duration, peak);
crate::checkpoint::fields!(
    Foot,
    at,
    velocity,
    grounded,
    load,
    landings,
    swing,
    force,
    ankle_moment,
    grip,
    knee_floor,
    replanting,
    strength,
    inherited
);
crate::checkpoint::fields!(Link, pose, velocity, inherited);
crate::checkpoint::fields!(Animal => Animal::validate_motion; body, velocity, spin, feet, links,
    last_group, double_support, righting, settling);

/// Floating base with lumped proximal mass, independent distal masses and
/// bounded leg actuators. Only a contact can change total linear momentum
/// (apart from gravity or an external impulse).
pub struct Animal {
    rig: Rig,
    pub(crate) trunk_bounds: Bounds,
    body: Pose,
    velocity: V,
    spin: V,
    mass: f64,
    inertia: Matrix,
    feet: Vec<Foot>,
    stance: injury::Stance,
    links: Vec<Link>,
    last_group: Option<usize>,
    // Gait clock. Seconds on supporting feet for walkers, radians of
    // traveling curvature for a legless spine (no double-stance events).
    double_support: f64,
    righting: Option<recovery::Righting>,
    settling: bool,
    // One-step input supplied by Population, like Drive. Only the
    // controller's persistent target belongs in the checkpoint.
    pub(crate) browse: Option<V>,
}
impl Animal {
    /// Frontmost native cell of the first gaze terminal. No name or
    /// species convention is required beyond the rig's +X forward axis.
    pub(crate) fn neck(&self) -> Option<(&Chain, usize, V)> {
        let mut last = 0;
        for chain in &self.rig.chains {
            last += chain.links.len();
            if chain.motion == ChainMotion::Gaze {
                let tip = chain
                    .links
                    .last()?
                    .0
                    .cells
                    .iter()
                    .map(|b| b.center)
                    .max_by(|a, b| {
                        a.x.total_cmp(&b.x)
                            .then_with(|| b.length_squared().total_cmp(&a.length_squared()))
                    })?;
                return Some((chain, last - 1, tip));
            }
        }
        None
    }

    /// Centre of the forwardmost native snout cell in the current solved
    /// head pose, in world metres. For an animal with a rigid head,
    /// use the leading cell of its trunk (e.g. the adder's snout).
    pub fn muzzle(&self) -> Option<V> {
        if let Some((_, end, tip)) = self.neck() {
            return Some(self.links[end].pose.point(tip));
        }
        let tip = self
            .rig
            .trunk
            .cells
            .iter()
            .map(|v| v.center)
            .max_by(|a, b| {
                a.x.total_cmp(&b.x)
                    .then_with(|| b.length_squared().total_cmp(&a.length_squared()))
            })?;
        Some(self.body.point(tip))
    }

    /// Solve for the two axes of a browsing posture. The extended neck
    /// and snout form a triangle in the target's vertical plane. Aim the
    /// neck above the chord so the mouth can curl down toward the leaf.
    /// This supplies only spring targets. Contact and the measured snout
    /// position decide whether a bite is possible.
    fn browse_axes(&self, leaf: V) -> Option<(V, Q)> {
        let (chain, _, snout) = self.neck()?;
        let neck = chain.links.iter().map(|(_, d)| d.length()).sum::<f64>();
        let r = snout.length();
        let delta = self.body.orientation.inverse() * (leaf - self.body.at) - chain.socket;
        let d = delta.length();
        if d <= 1e-6 || r <= 1e-6 {
            return None;
        }
        let yaw = Q::from_rotation_y((-delta.z).atan2(delta.x).clamp(-0.8, 0.8));
        let pitch = delta.y.atan2(flat(delta).length());
        let bend = ((d * d + r * r - neck * neck) / (2. * d * r))
            .clamp(-1., 1.)
            .acos();
        let head = (pitch - bend).clamp(-1.12, 1.13);
        let nose = yaw * Q::from_rotation_z(head) * Q::from_rotation_arc(snout / r, V::X);
        let shoulder = delta - nose * snout;
        let slope = shoulder.y.atan2(flat(shoulder).length()).clamp(-0.85, 1.32);
        Some((
            yaw * Q::from_rotation_z(slope) * V::X,
            self.body.orientation * nose,
        ))
    }

    // A deep downward gaze recruits the neck of a quadruped. Normalize
    // the request in world space so pitching forward does not cancel it.
    fn reach_down(&self, drive: Drive) -> f64 {
        if !drive.enabled
            || drive.gaze.y >= 0.
            || self.rig.limbs.len() != 4
            || !self
                .rig
                .chains
                .iter()
                .any(|c| c.motion == ChainMotion::Gaze && c.links.len() > 1)
        {
            return 0.;
        }
        let down = -drive.gaze.normalize_or_zero().y;
        ((down - 0.43) / 0.51).clamp(0., 1.)
    }

    fn validate_motion(&mut self) -> crate::checkpoint::Result<()> {
        if (self.settling && self.feet.len() != 2)
            || self.velocity.length() > 1e4
            || self.spin.length() > 1e6
            || self.feet.iter().any(|f| {
                !(0.0..=1.0).contains(&f.strength)
                    || f.landings >= u64::MAX / 2
                    || f.swing.is_some_and(|s| s.duration <= 0. || s.t < 0.)
                    || f.velocity.length() > 1e4
            })
        {
            return Err("invalid walking state");
        }
        // Saved swings already include the compensation for a weak leg.
        self.rebuild_support(false);
        Ok(())
    }
    pub fn body(&self) -> Pose {
        self.body
    }
    fn sole_yaw(&self) -> Q {
        Q::from_rotation_y(self.body.orientation.to_euler(glam::EulerRot::YXZ).0)
    }
    pub fn velocity(&self) -> V {
        self.velocity
    }
    pub fn spin(&self) -> V {
        self.spin
    }
    pub fn feet(&self) -> &[Foot] {
        &self.feet
    }
    pub(crate) fn secondary_velocities(&self) -> impl Iterator<Item = V> + '_ {
        self.links.iter().map(|link| link.velocity)
    }
    pub fn rig(&self) -> &Rig {
        &self.rig
    }
    pub fn mass(&self) -> f64 {
        self.mass + self.feet.iter().map(|f| f.mass).sum::<f64>()
    }
    pub fn new(rig: Rig, at: V) -> Result<Self, &'static str> {
        rig.validate()?;
        if !at.is_finite() {
            return Err("invalid origin");
        }
        // Form the nominal pose in the body frame. Evaluating inertia
        // after translating to a distant world position loses precision
        // and makes a checkpoint depend on the original spawn point.
        let s = rig.pitch;
        let feet = rig
            .limbs
            .iter()
            .map(|l| Foot {
                at: l.rest,
                velocity: V::ZERO,
                grounded: false,
                load: 0.,
                landings: 0,
                swing: None,
                mass: l.pieces[2].mass(s),
                bounds: [0, 1, 2].map(|i| Bounds::new(&l.pieces[i], s)),
                mount: rig.spine_mount(l.socket),
                force: V::ZERO,
                ankle_moment: V::ZERO,
                grip: 0.,
                knee_floor: None,
                replanting: false,
                strength: 1.,
                inherited: None,
            })
            .collect();
        let mut links = vec![];
        for c in &rig.chains {
            let mut p = c.socket;
            for (part, d) in &c.links {
                p += *d;
                links.push(Link {
                    bounds: Bounds::new(part, s),
                    inherited: false,
                    pose: Pose {
                        at: p,
                        orientation: Q::IDENTITY,
                    },
                    velocity: V::ZERO,
                });
            }
        }
        let mut animal = Self {
            stance: injury::Stance::new(&rig),
            trunk_bounds: Bounds::trunk(&rig),
            rig,
            body: Pose {
                at: V::ZERO,
                orientation: Q::IDENTITY,
            },
            velocity: V::ZERO,
            spin: V::ZERO,
            mass: 0.,
            inertia: Matrix::ZERO,
            feet,
            links,
            last_group: None,
            double_support: 0.,
            righting: None,
            settling: false,
            browse: None,
        };
        // Freeze the proximal inertia at the nominal configuration about
        // the body origin. The paws contribute separately to the solve.
        let cell_inertia = Matrix::from_diagonal(cuboid(V::splat(s)));
        let mut inertia = Matrix::ZERO;
        let mut mass = 0.;
        for (i, (part, pose)) in animal.rig.parts().zip(animal.poses()).enumerate() {
            if i > 0 && i <= 3 * animal.feet.len() && i % 3 == 0 {
                continue;
            }
            let m = part.density * s.powi(3);
            for b in &part.cells {
                inertia += (cell_inertia + parallel_axis(pose.point(b.center))) * m;
                mass += m;
            }
        }
        animal.inertia = inertia;
        animal.mass = mass;
        animal.body.at = at;
        for foot in &mut animal.feet {
            foot.at += at;
        }
        for link in &mut animal.links {
            link.pose.at += at;
        }
        Ok(animal)
    }
    /// Proximal mass used by the root impulse solve. Paw masses are independent.
    pub fn base_mass(&self) -> f64 {
        self.mass
    }
    /// Proximal rotational inertia expressed in world axes at the body origin.
    pub fn world_inertia(&self) -> Matrix {
        let r = Matrix::from_quat(self.body.orientation);
        r * self.inertia * r.transpose()
    }
    /// Predict the instantaneous velocity change from `push` at this point,
    /// before the next constraint solve propagates it through the body.
    pub fn contact_site(&self, point: V) -> Site {
        if self.rig.is_crawler() {
            return self.crawler_site(point).1;
        }
        let arm = point - self.body.at;
        Site {
            arm,
            velocity: self.velocity + self.spin.cross(arm),
            inverse_mass: self.mass.recip(),
            inverse_inertia: self.world_inertia().inverse(),
        }
    }

    pub fn push(&mut self, point: V, impulse: V) {
        if self.rig.is_crawler() {
            self.push_crawler(point, impulse);
            return;
        }
        self.velocity += impulse / self.mass;
        self.spin += self.world_inertia().inverse() * (point - self.body.at).cross(impulse);
    }
    pub(crate) fn push_paw(&mut self, index: usize, impulse: V) {
        let foot = &mut self.feet[index];
        foot.velocity += impulse / foot.mass;
    }
    /// Rebase the entire pose and active goals in metres. No velocity,
    /// control phase or joint frame changes. The host owns external
    /// targets and any water or contact history outside this animal.
    pub fn translate_all(&mut self, delta: V) {
        self.shift_contact(delta, V::ZERO);
        for f in &mut self.feet {
            if let Some(sw) = &mut f.swing {
                sw.from += delta;
                sw.to += delta;
                sw.peak += delta.y;
            }
            if let Some(y) = &mut f.knee_floor {
                *y += delta.y;
            }
        }
        if let Some(leaf) = &mut self.browse {
            *leaf += delta;
        }
    }

    /// Move every mass together during external contact projection.
    /// Foot targets remain in world space.
    pub(crate) fn shift_contact(&mut self, offset: V, boost: V) {
        self.body.at += offset;
        self.velocity += boost;
        for f in &mut self.feet {
            f.at += offset;
            f.velocity += boost;
            if let Some(parts) = f.inherited.as_deref_mut() {
                for p in parts {
                    p.at += offset;
                }
            }
        }
        for l in &mut self.links {
            l.pose.at += offset;
            l.velocity += boost;
        }
    }
    /// Stable order matching Rig::parts(). No resampling of rotated lattices.
    pub fn poses(&self) -> Vec<Pose> {
        let mut p = Vec::new();
        self.poses_into(&mut p);
        p
    }
    /// Reuse the caller's transform buffer across presentation frames.
    pub fn poses_into(&self, p: &mut Vec<Pose>) {
        p.clear();
        p.reserve(1 + 3 * self.feet.len() + self.links.len());
        p.push(self.body);
        let yaw = self.sole_yaw();
        for (leg, foot) in self.rig.limbs.iter().zip(&self.feet) {
            if let Some(parts) = foot.inherited.as_deref() {
                p.extend_from_slice(parts);
            } else {
                p.extend(foot.leg_poses(leg, foot.frame(self.body, &self.links), yaw));
            }
        }
        p.extend(self.links.iter().map(|l| l.pose));
    }

    fn plan(&mut self, terrain: &impl Terrain, drive: Drive) {
        let rig = &self.rig;
        let yaw = Q::from_rotation_y(drive.heading);
        // A stop command cannot cancel momentum in one step on slippery
        // ground. Plan the next landing using a reachable velocity while
        // the force solver continues to brake toward the requested one.
        let grip = self
            .feet
            .iter()
            .filter(|f| f.supporting())
            .map(|f| f.grip)
            .reduce(f64::min)
            .unwrap_or_default();
        let requested = flat(drive.velocity);
        let current = flat(self.velocity);
        let step_velocity = if current.length_squared() > requested.length_squared() {
            current + (requested - current).clamp_length_max(G * grip * rig.swing_seconds)
        } else {
            requested
        };
        let speed = step_velocity.length();
        let travel = (speed * rig.swing_seconds / rig.stride).min(1.);
        let moving = speed > 0.05 * rig.stride / rig.swing_seconds;
        // A serial swing takes proportionally longer around a body
        // with more contacts. Use grouped lifts before reach runs out.
        let walk = self.stance.speed_limit.is_some()
            || (travel * (self.feet.len() as f64) < 4. * 0.46 && self.feet.len() >= 4);
        // A tripod has only a line of support while one foot is up.
        // Keep transfers short and wait for real contacts to return.
        let tripod = self.stance.tripod;
        let duration = if tripod {
            rig.swing_seconds * 0.45
        } else {
            rig.swing_seconds / (1. + 0.64 * travel) * if walk && moving { 0.76 } else { 1. }
        };
        let mut candidate = None;
        let mut best = 0.;
        let mut busy = false;
        let mut count = 0;
        for (i, (l, f)) in rig.limbs.iter().zip(&mut self.feet).enumerate() {
            f.force = V::ZERO;
            if !drive.enabled {
                f.swing = None;
                continue;
            }
            if let Some(sw) = &mut f.swing {
                sw.t += TICK;
                if (sw.t >= sw.duration * 0.72 && f.grounded) || sw.t > sw.duration * 1.35 {
                    f.swing = None;
                    self.double_support = 0.;
                } else {
                    busy = true;
                    continue;
                }
            }
            if f.supporting() {
                count += 1;
                if !f.can_step() {
                    continue;
                }
                let error = flat(self.body.at + yaw * (l.rest + self.stance.shift) - f.at);
                let score = if tripod {
                    error.length()
                        + if moving {
                            0.35 * error.dot(step_velocity.normalize())
                        } else {
                            0.
                        }
                } else if moving {
                    error.dot(step_velocity.normalize()) + 0.4 * error.length()
                } else {
                    error.length()
                };
                let threshold = if moving {
                    (speed * duration * 0.42).min(rig.stride * 0.42)
                } else {
                    rig.stride * 0.23
                };
                let score = score - threshold
                    + if moving && Some(l.group) != self.last_group {
                        rig.stride * 0.10
                    } else {
                        0.
                    };
                if score > best {
                    best = score;
                    candidate = Some(i)
                }
            }
        }
        if busy || !drive.enabled || count == 0 {
            return;
        }
        self.double_support += TICK;
        let Some(i) = candidate else { return };
        if self.double_support < duration * if tripod { 0.8 } else { 0.18 } {
            return;
        }
        let group = rig.limbs[i].group;
        // A bipod may have only one paw left after a support disappears.
        if (count <= 1 && self.feet.len() > 1)
            || (tripod && !self.feet.iter().all(|f| !f.can_step() || f.supporting()))
        {
            return;
        }
        self.last_group = Some(group);
        let lead = if tripod {
            1.7
        } else if walk && moving {
            1.75
        } else {
            0.74
        };
        let mut predict = current * duration
            + step_velocity * (duration * lead)
            + (current - step_velocity) * 0.052;
        if tripod {
            // Inverted-pendulum capture timescale. Account for both the
            // current swing and the subsequent load transfer.
            predict += (current - requested) * (2. * (rig.clearance / G).sqrt());
        }
        for (j, (l, f)) in rig.limbs.iter().zip(&mut self.feet).enumerate() {
            // Replace just one misplaced paw while balancing in place.
            if l.group != group || !f.grounded || ((!moving || walk) && i != j) {
                continue;
            }
            let mut to = self.body.at
                + yaw * (l.rest + self.stance.shift)
                + predict.clamp_length_max(rig.stride);
            let radius = rig.pitch * 0.5;
            // Bias the paw away from an edge rather than targeting a toe
            // hold with solid material only under one half of the pad.
            let step = flat(to - f.at).normalize_or_zero() * radius * 1.1;
            let left = terrain.floor(to - step, rig.lift, rig.lift * 2.);
            let right = terrain.floor(to + step, rig.lift, rig.lift * 2.);
            if left != right && right.is_some() {
                to += step;
            }
            let floor = terrain.floor(to, rig.lift, rig.lift * 2.);
            if let Some(y) = floor {
                to.y = y + radius
            } else {
                to.y -= rig.lift
            }
            let mut peak = f.at.y.max(to.y) + rig.lift * if tripod { 0.28 } else { 0.72 };
            // A raised voxel between the two footholds may clear neither.
            let samples = ((to - f.at).length() / terrain.grid().size_m()).ceil() as usize;
            for j in 1..samples {
                let p = f.at.lerp(to, j as f64 / samples as f64);
                if let Some(h) = terrain.floor(p, rig.lift, 0.) {
                    peak = peak.max(h + radius + rig.lift * 0.52)
                }
            }
            // Seek just below the predicted surface so actual contact ends
            // the swing even if the damped motor approaches it from above.
            to.y -= rig.pitch * 0.20;
            f.swing = Some(Swing {
                from: f.at,
                to,
                t: TICK,
                duration,
                peak,
            });
        }
    }

    fn actuate(&mut self, drive: Drive, inertia: Matrix) {
        if !drive.enabled {
            return;
        }
        let rig = &self.rig;
        let r = rig.clearance;
        let mut n = 0.;
        let mut floor = 0.;
        for (l, f) in rig.limbs.iter().zip(&mut self.feet) {
            if f.supporting() {
                n += 1.;
                floor += f.at.y - rig.pitch * 0.5;
            } else {
                let goal = if let Some(sw) = f.swing {
                    sw.goal()
                } else {
                    let rest = Q::from_rotation_y(drive.heading) * (l.rest - l.socket);
                    f.frame(self.body, &self.links).point(l.socket)
                        + rest.normalize() * l.max_length()
                };
                // Force on the body. A moving limb receives the opposite.
                f.force = (((f.at - goal) * 6500. + f.velocity * 125. - V::Y * G) * f.mass)
                    .clamp_length_max(l.force_limit * f.strength);
            }
        }
        if n == 0. {
            return;
        }
        let ground = floor / n;
        let yaw = Q::from_rotation_y(drive.heading);
        // Fit a fore-aft slope to loaded supports. Reduce nominal height
        // as supports trail the sockets, keeping a reserve of knee flexion.
        let mut rise = 0.;
        let mut run = 0.;
        let mut shorten = 0.;
        for (l, f) in rig.limbs.iter().zip(&self.feet) {
            if f.supporting() {
                let offset = flat(f.at - self.body.at - yaw * l.rest);
                let x = l.socket.x;
                rise += x * (f.at.y - rig.pitch * 0.5 - ground);
                run += x * x;
                shorten += offset.length_squared() / (2. * r);
            }
        }
        // Bend the forelegs while browsing. This shifts only motor
        // targets, leaving contacts, balance and force limits in charge.
        let reach = self.reach_down(drive);
        let pitch = (rise / run.max(1e-8)).atan().clamp(-0.42, 0.42) - 0.14 * reach;
        let target = ground + r - (shorten / n).min(0.15 * r) - (0.09 * r) * reach;
        let y = (target - self.body.at.y) * 430. - self.velocity.y * 34.;
        let gain = if self.stance.tripod {
            3.3 * (G / r).sqrt()
        } else {
            9.
        };
        let force = (flat(drive.velocity - self.velocity) * gain + V::Y * (G + y)) * self.mass;
        let angle =
            (yaw * Q::from_rotation_z(pitch) * self.body.orientation.inverse()).to_scaled_axis();
        let moment = inertia * (angle * 525. - self.spin * 39.) / r;
        self.distribute(force, moment, n, r);
    }

    fn distribute(&mut self, force: V, moment: V, n: f64, r: f64) {
        // Projected gradient solve for force and moment balance. Normalize
        // both the requested moment and lever arms by the same length r.
        // The active set, levers and force limits do not change during
        // these iterations. Keep the rows together and in rig order,
        // including airborne limbs whose applied forces are fixed.
        #[derive(Clone, Copy, Default)]
        struct Row {
            arm: V,
            force: V,
            grip: f64,
            limit: Option<f64>,
        }
        let mut local = [Row::default(); 8];
        let mut extra;
        let rows = if self.feet.len() <= local.len() {
            &mut local[..self.feet.len()]
        } else {
            extra = vec![Row::default(); self.feet.len()];
            &mut extra[..]
        };
        let mut bound = 0.;
        // Reuse the measured distribution of weight once every foot
        // has settled. Starting from equal loads on every tick leaves
        // a persistent roll bias on tall, narrow stances.
        let settled = n as usize == self.feet.len() && self.feet.iter().all(|f| f.load > 0.);
        let total = if settled {
            self.feet.iter().map(|f| f.load).sum::<f64>()
        } else {
            0.
        };
        let (mut df, mut dm) = (force, moment);
        for ((row, f), l) in rows.iter_mut().zip(&self.feet).zip(&self.rig.limbs) {
            row.arm = (f.at - self.body.at) / r;
            row.force = f.force;
            if f.supporting() {
                bound += 1. + row.arm.length_squared();
                row.force = force / n;
                row.grip = f.grip;
                row.limit = Some(l.force_limit * f.strength);
                if settled {
                    row.force.y = force.y * (f.load / total);
                }
            }
            df -= row.force;
            dm -= row.arm.cross(row.force);
        }
        // A tripod needs extra roll control as its support segment
        // changes. The multiplier stays below two for this step bound.
        let priority = if self.stance.tripod { 1.5 } else { 1. };
        for _ in 0..if n >= 3. { 56 } else { 24 } {
            // Every row reads the same old residual. Accumulate the next
            // one in the original order as soon as each force is known.
            let (old_df, old_dm) = (df, dm);
            (df, dm) = (force, moment);
            for row in rows.iter_mut() {
                if let Some(limit) = row.limit {
                    let a = row.force + (old_df + old_dm.cross(row.arm) * priority) / bound;
                    let normal = a.y.max(0.);
                    row.force = (V::Y * normal
                        + flat(a).clamp_length_max(normal * row.grip * 0.92))
                    .clamp_length_max(limit);
                }
                df -= row.force;
                dm -= row.arm.cross(row.force);
            }
        }
        for (row, f) in rows.iter().zip(&mut self.feet) {
            f.force = row.force;
        }
    }

    /// Request one world-space paw target for a single tick. The ordinary
    /// force-limited swing motor and all its contact and reach constraints
    /// remain active. Other feet brace during the reach. If the stance is
    /// lost, finish the current step or recover instead. The return value
    /// means accepted, not that the paw reached or gripped anything.
    pub fn step_reaching(
        &mut self,
        terrain: &impl Terrain,
        drive: Drive,
        limb: usize,
        target: V,
    ) -> bool {
        let can_reach = drive.enabled
            && target.is_finite()
            && self.feet.get(limb).is_some_and(|f| f.strength > 0.)
            && !self.recovering()
            && (self.body.orientation * V::Y).y > 0.6
            && self.feet.len() > 1
            && self
                .feet
                .iter()
                .enumerate()
                .all(|(i, f)| i == limb || f.supporting());
        if can_reach {
            let leg = &self.rig.limbs[limb];
            let root = self.feet[limb]
                .frame(self.body, &self.links)
                .point(leg.socket);
            let goal = root + (target - root).clamp_length_max(leg.max_length());
            // Hold a constant *goal*, never assign a new pose or velocity.
            // Releasing the request lets the ordinary stance controller
            // find support again on the following tick.
            self.feet[limb].swing = Some(Swing {
                from: goal,
                to: goal,
                t: 0.,
                duration: self.rig.swing_seconds.max(2. * TICK),
                peak: goal.y,
            });
        }
        self.step(terrain, drive);
        if can_reach {
            self.feet[limb].swing = None;
        }
        can_reach
    }

    pub fn step(&mut self, terrain: &impl Terrain, drive: Drive) {
        self.step_with_controller(terrain, drive, None);
    }

    // Swimming replaces only the motor controller. Both paths use the
    // same contact refresh, force limits, gravity and rigid-body solve.
    pub(crate) fn step_with_controller(
        &mut self,
        terrain: &impl Terrain,
        mut drive: Drive,
        controller: Option<&mut dyn FnMut(&mut Self, Drive)>,
    ) {
        if self.rig.is_crawler() {
            self.crawl(terrain, drive);
            return;
        }
        if let Some(speed) = self.stance.speed_limit {
            drive.velocity = flat(drive.velocity).clamp_length_max(speed);
        }
        let inertia = self.world_inertia();
        let inv = inertia.inverse();
        let soles = self.feet.len() == 2;
        let yaw = if soles { self.sole_yaw() } else { Q::IDENTITY };
        let contact = |leg: &Limb, f: &Foot, p: V, r: f64, support: bool| {
            if let Some(parts) = &f.inherited {
                // A boot can still be rolled onto its side just after a
                // fall. Test the actual carried orientation until level.
                leg.pieces[2]
                    .cells
                    .iter()
                    .filter_map(|c| overlap(terrain, p + parts[2].orientation * c.center, r))
                    .max_by(|a, b| a.depth.total_cmp(&b.depth))
            } else if soles
                && leg.pieces[2]
                    .cells
                    .iter()
                    .any(|b| b.center.y.abs() < 0.02 * r)
            {
                biped::sole_contact(terrain, leg, p, yaw, r, support)
            } else {
                overlap(terrain, p, r)
            }
        };
        for (leg, f) in self.rig.limbs.iter().zip(&mut self.feet) {
            f.ankle_moment = V::ZERO;
            if f.grounded {
                let r = self.rig.pitch * 0.5;
                let hit = contact(leg, f, f.at, r * 1.000001, true);
                f.grip = hit.as_ref().map_or(0., |h| h.grip);
                f.grounded = hit.is_some_and(|h| h.n.y > 0.65);
            }
        }
        if let Some(controller) = controller {
            controller(self, drive);
        } else if !self.recover(terrain, &mut drive, inertia) {
            if self.settling && drive.enabled && self.righting.is_none() {
                self.settle_stance(&mut drive);
            }
            if drive.enabled && self.feet.len() == 2 {
                self.plan_biped(terrain, drive);
                self.actuate_biped(terrain, drive, inertia);
            } else {
                self.plan(terrain, drive);
                self.actuate(drive, inertia);
            }
        }
        self.velocity.y -= G * TICK;
        self.spin -= inv * self.spin.cross(inertia * self.spin) * TICK;
        let s = self.rig.pitch;
        let half = s * 0.5;
        for (leg, f) in self.rig.limbs.iter().zip(&mut self.feet) {
            // Enforce the same limit on biped and recovery controllers.
            if f.strength < 1. {
                let limit = leg.force_limit * f.strength;
                let force = f.force.length();
                if force > limit {
                    let fraction = limit / force;
                    f.force *= fraction;
                    f.ankle_moment *= fraction;
                }
            }
            let j = f.force * TICK;
            self.velocity += j / self.mass;
            self.spin += inv * (f.at - self.body.at).cross(j);
            f.velocity -= j / f.mass + V::Y * (G * TICK);
            f.load = 0.;
            // Resolve static friction BEFORE integrating. Otherwise each
            // loaded paw creeps by the unopposed motor acceleration * dt².
            if f.grounded {
                if let Some(hit) = contact(leg, f, f.at - V::Y * (s * 1e-6), half, true) {
                    let paw = Site {
                        velocity: f.velocity,
                        inverse_mass: 1. / f.mass,
                        ..Site::FIXED
                    };
                    let impulse = Exchange::stop(paw, Site::FIXED, hit.n, hit.grip).impulse;
                    f.velocity += impulse / f.mass;
                    f.load = impulse.y / TICK;
                    // Only the portion of the requested ankle moment
                    // backed by a compressive terrain reaction is external.
                    let level = f
                        .inherited
                        .as_ref()
                        .is_none_or(|parts| parts[2].orientation.dot(yaw).abs() > 0.9999);
                    if f.force.y > 0. && hit.n.y > 0.65 && level {
                        self.spin +=
                            inv * f.ankle_moment * (TICK * (f.load / f.force.y).clamp(0., 1.));
                    }
                }
            }
            f.at += f.velocity * TICK;
        }
        self.body.at += self.velocity * TICK;
        self.body.orientation =
            (Q::from_scaled_axis(self.spin * TICK) * self.body.orientation).normalize();
        // Collide each trunk voxel with local occupancy, including walls.
        let mut contacts = Vec::new();
        if self.trunk_bounds.may_block(terrain, self.body) {
            for b in &self.rig.trunk.cells {
                let arm = self.body.orientation * b.center;
                if let Some(hit) = overlap(terrain, self.body.at + arm, half) {
                    contacts.push((arm, hit));
                }
            }
        }
        // Form the entire manifold before depenetration. Moving the body
        // after the first sample can turn a flat drop into a corner impact.
        let mut correction = V::ZERO;
        for (_, hit) in &contacts {
            correction += hit.n * (hit.depth - correction.dot(hit.n)).max(0.);
        }
        self.body.at += correction;
        if !contacts.is_empty() {
            let mut impulse = vec![V::ZERO; contacts.len()];
            for _ in 0..12 {
                for ((arm, hit), j) in contacts.iter().zip(&mut impulse) {
                    let arm = *arm;
                    let site = Site {
                        arm,
                        velocity: self.velocity + self.spin.cross(arm),
                        inverse_mass: 1. / self.mass,
                        inverse_inertia: inv,
                    };
                    let free = Site {
                        velocity: site.velocity - site.response(*j),
                        ..site
                    };
                    let next = Exchange::stop(free, Site::FIXED, hit.n, hit.grip).impulse;
                    self.velocity += (next - *j) / self.mass;
                    self.spin += inv * arm.cross(next - *j);
                    *j = next;
                }
            }
        }
        for (l, f) in self.rig.limbs.iter().zip(&mut self.feet) {
            let was = f.grounded;
            f.grounded = false;
            // Inelastic end stop at full extension. No stance anchoring.
            let arm = if f.mount.is_some() {
                f.frame(self.body, &self.links).point(l.socket) - self.body.at
            } else {
                self.body.orientation * l.socket
            };
            let diff = f.at - self.body.at - arm;
            let d = diff.length();
            let min = l.min_length();
            let excess = d - d.clamp(min, l.max_length());
            if excess != 0. {
                let axis = diff.try_normalize().unwrap_or(-V::Y);
                let normal = axis * excess.signum();
                let w = f.mass / (f.mass + self.mass);
                f.at -= axis * excess * (1. - w);
                self.body.at += axis * excess * w;
                let site = Site {
                    arm,
                    velocity: self.velocity + self.spin.cross(arm),
                    inverse_mass: 1. / self.mass,
                    inverse_inertia: inv,
                };
                let paw = Site {
                    velocity: f.velocity,
                    inverse_mass: 1. / f.mass,
                    ..Site::FIXED
                };
                let j = Exchange::stop(site, paw, normal, 0.).impulse;
                self.velocity += j / self.mass;
                self.spin += inv * arm.cross(j);
                f.velocity -= j / f.mass;
            }
            for _ in 0..3 {
                let Some(hit) = contact(l, f, f.at, half + s * 1e-7, false) else {
                    break;
                };
                f.at += hit.n * (hit.depth - s * 1e-7).max(0.);
                let paw = Site {
                    velocity: f.velocity,
                    inverse_mass: 1. / f.mass,
                    ..Site::FIXED
                };
                let j = Exchange::stop(paw, Site::FIXED, hit.n, hit.grip).impulse;
                f.velocity += j / f.mass;
                if hit.n.y > 0.65 {
                    f.grounded = true;
                    f.load += j.y / TICK;
                }
                if hit.depth <= s * 1.01e-7 {
                    break;
                }
            }
            if f.grounded && !was {
                f.landings += 1
            }
        }
        // A folded knee still has to clear the floor when motors are off
        // or a tumbling rig has not yet begun to plant its feet. Resolve
        // only the IK bend. This adds no external force or pivot.
        if !drive.enabled || self.righting.is_some() {
            for (l, f) in self.rig.limbs.iter().zip(&mut self.feet) {
                let frame = f.frame(self.body, &self.links);
                let root = frame.point(l.socket);
                let knee = l.knee(root, f.at, frame.orientation);
                let probe = knee.with_y(root.y.max(f.at.y));
                f.knee_floor = terrain
                    .floor(probe, half, l.max_length() + s)
                    .map(|floor| floor + half);
            }
        } else {
            for f in &mut self.feet {
                f.knee_floor = None;
            }
        }
        self.follow(terrain, drive);
    }

    fn follow(&mut self, terrain: &impl Terrain, drive: Drive) {
        let mut obstacles =
            clearance::Obstacles::new(&self.rig, self.trunk_bounds, self.body, self.links.len());
        let yaw = self.sole_yaw();
        for (leg, foot) in self.rig.limbs.iter().zip(&mut self.feet) {
            let frame = foot.frame(self.body, &self.links);
            if foot.inherited.is_some() {
                foot.align_leg(leg, frame, yaw);
            }
            obstacles.leg(leg, foot, frame, yaw, terrain);
        }
        let reach = self.reach_down(drive);
        let mut browse = self
            .browse
            .take()
            .filter(|_| drive.enabled && self.righting.is_none())
            .and_then(|leaf| self.browse_axes(leaf));
        let mut links = self.links.iter_mut();
        let q = self.body.orientation;
        let view = q.inverse() * drive.gaze.normalize_or_zero();
        let gaze = q
            * Q::from_rotation_y((-view.z).atan2(view.x).clamp(-0.85, 0.85))
            * Q::from_rotation_z(
                view.y
                    .clamp(-1., 1.)
                    .asin()
                    .clamp(-0.52 - 0.62 * reach, 0.52),
            );
        for c in &self.rig.chains {
            let flex = if drive.enabled && c.motion == ChainMotion::Spine {
                spine::loaded_bend(&self.rig, &self.feet, self.body, self.spin)
            } else {
                Q::IDENTITY
            };
            let feeding = if c.motion == ChainMotion::Gaze {
                browse.take()
            } else {
                None
            };
            let mut parent = self.body.point(c.socket);
            let mut v = self.velocity + self.spin.cross(parent - self.body.at);
            for (index, (_, rest)) in c.links.iter().enumerate() {
                let l = links.next().unwrap();
                let old = l.pose.at;
                // A disabled actuator still has joint friction and a
                // mechanical stop. Without these, a free distal link can
                // fold back through its parent on impact.
                let k = if drive.enabled { c.stiffness } else { 0. };
                let damping = if drive.enabled { 1.75 * k.sqrt() } else { 24. };
                let bending = reach > 0. && c.motion == ChainMotion::Gaze;
                let offset = if let Some((axis, _)) = feeding {
                    axis * rest.length()
                } else if bending {
                    // The proximal link clears the shoulders. The distal
                    // link bends more steeply toward the food. Rotate the
                    // spring axis with the request, preserving each length.
                    let slope = if index + 1 == c.links.len() {
                        1.12
                    } else {
                        0.69
                    };
                    Q::from_rotation_z(-reach * (rest.y.atan2(rest.x) + slope)) * *rest
                } else if drive.enabled && c.motion == ChainMotion::Spine {
                    Q::IDENTITY.slerp(flex, (index + 1) as f64 / c.links.len() as f64) * *rest
                } else if drive.enabled && c.motion == ChainMotion::ArmSwing {
                    biped::arm_goal(&self.rig, &self.feet, self.body, c, index, *rest)
                } else {
                    *rest
                };
                let target = parent + q * offset;
                let a = (target - old) * k + (v - l.velocity) * damping
                    - V::Y * G * if drive.enabled { 0.04 } else { 1. };
                let predicted = old + (l.velocity + a * TICK) * TICK;
                let axis = q * if bending || feeding.is_some() || c.motion == ChainMotion::Spine {
                    offset.normalize()
                } else {
                    rest.normalize()
                };
                let mut dir = (predicted - parent).try_normalize().unwrap_or(axis);
                let nominal = if c.motion == ChainMotion::Spine {
                    0.32_f64
                } else if c.motion == ChainMotion::Gaze {
                    0.78_f64
                } else {
                    1.08_f64
                };
                // If a free joint was beyond this cone, let its spring
                // bring it back in without an instantaneous correction.
                // An abruptly introduced or removed target must let the
                // spring recover from outside the new cone without a snap.
                if feeding.is_some() {
                    l.inherited = true;
                }
                let limit = if l.inherited {
                    let prior = (old - parent).try_normalize().unwrap_or(axis);
                    nominal.max(prior.angle_between(axis))
                } else {
                    nominal
                };
                if dir.dot(axis) < limit.cos() {
                    let tangent = dir
                        .reject_from_normalized(axis)
                        .try_normalize()
                        .unwrap_or_else(|| axis.any_orthonormal_vector());
                    dir = axis * limit.cos() + tangent * limit.sin();
                }
                let next = parent + dir * rest.length();
                let desired =
                    if c.motion == ChainMotion::Gaze && drive.enabled && index + 1 == c.links.len()
                    {
                        feeding.map_or(gaze, |(_, nose)| nose)
                    } else {
                        Q::from_rotation_arc(q * rest.normalize(), dir) * q
                    };
                // Arm positions already follow a damped swing. Lagging
                // the orientation too would detach sleeves at the elbow.
                l.pose.orientation = if c.motion == ChainMotion::ArmSwing && l.inherited {
                    stand::turn(l.pose.orientation, desired)
                } else if c.motion == ChainMotion::ArmSwing {
                    desired
                } else {
                    l.pose.orientation.slerp(desired, 1. - (-18. * TICK).exp())
                };
                if l.inherited
                    && feeding.is_none()
                    && limit <= nominal
                    && (c.motion != ChainMotion::ArmSwing
                        || l.pose.orientation.angle_between(desired) < 1e-4)
                {
                    l.inherited = false;
                }
                let solution = obstacles.solve(
                    terrain,
                    clearance::Joint {
                        chain: c,
                        index,
                        parent,
                        axis,
                        limit,
                    },
                    l.bounds,
                    Pose { at: next, ..l.pose },
                );
                // Self-contact constrains motion relative to the parent.
                // Terrain constrains motion relative to the ground.
                // Neither projection should become a launch velocity.
                let free = (next - old) / TICK;
                let n = solution.deflection;
                let free = free - n * (free - v).dot(n).min(0.);
                let n = solution.normal;
                l.velocity = free - n * free.dot(n).min(0.);
                l.pose = solution.pose;
                parent = l.pose.at;
                v = l.velocity;
            }
        }
        // A carried IK twist stores world-space poses. Bring its hip
        // onto the solved vertebra before publishing it.
        for (leg, f) in self.rig.limbs.iter().zip(&mut self.feet) {
            if f.mount.is_some() && f.inherited.is_some() {
                let frame = f.frame(self.body, &self.links);
                f.align_leg(leg, frame, yaw);
            }
        }
    }
}

pub(crate) struct Hit {
    pub(crate) n: V,
    pub(crate) depth: f64,
    pub(crate) grip: f64,
}
/// Sphere against the actual blocking cells, deepest first.
pub(crate) fn overlap(terrain: &impl Terrain, p: V, r: f64) -> Option<Hit> {
    let g = terrain.grid();
    let s = g.size_m();
    let a = g.checked_cell((p - V::splat(r)).to_array())?;
    let b = g.checked_cell((p + V::splat(r)).to_array())?;
    let mut hit = None;
    let mut best = r * r;
    for y in a.y..=b.y {
        for x in a.x..=b.x {
            for z in a.z..=b.z {
                let lo = V::new(x as f64, y as f64, z as f64) * s;
                let diff = p - p.clamp(lo, lo + V::splat(s));
                let d2 = diff.length_squared();
                if d2 >= best {
                    continue;
                }
                let mat = terrain.material(Cell { x, y, z });
                if !mat.is_blocking() {
                    continue;
                }
                best = d2;
                let grip = if mat == Material::Ice { 0.035 } else { 0.85 };
                let (n, depth) = if d2 > 1e-18 {
                    (diff / d2.sqrt(), r - d2.sqrt())
                } else {
                    let offset = p - lo - V::splat(s * 0.5);
                    let a = offset.abs();
                    let i = if a.y >= a.x.max(a.z) {
                        1
                    } else if a.x >= a.z {
                        0
                    } else {
                        2
                    };
                    (
                        V::AXES[i] * offset[i].signum(),
                        r + s * 0.5 - offset[i].abs(),
                    )
                };
                hit = Some(Hit { n, depth, grip });
            }
        }
    }
    hit
}
