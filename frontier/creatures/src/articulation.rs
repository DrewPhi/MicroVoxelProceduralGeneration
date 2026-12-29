//! Optional maximal-coordinate dynamics for an arbitrary number of segmented rigs.
//! Every segment contributes inertia. Motors and grips exchange impulses through
//! joints. The floating trunk has no world-space position or orientation servo.
use super::*;
pub mod bridge;
mod cells;
mod failure;
mod handoff;
mod projection;
mod stand;
pub use failure::{BreakLimits, FailureMode, JointStress};
use frontier_physics::{contact::graph::Node, cuboid, parallel_axis, GRAVITY};
use glam::DMat3 as M;
pub use stand::GetUp;

#[derive(Clone, Copy, Debug)]
pub struct Handle {
    first: usize,
    count: usize,
}
impl Handle {
    pub fn part(self, local: usize) -> usize {
        assert!(local < self.count);
        self.first + local
    }
    pub(crate) fn indices(self) -> std::ops::Range<usize> {
        self.first..self.first + self.count
    }
}
struct Body {
    node: Node,
    rotation: Q,
    com: V,
    inertia: M,
    inverse: M,
    local: Vec<V>,
    filled: Option<V>,
    cells: Vec<V>,
    lo: V,
    hi: V,
    pitch: f64,
    radius: f64,
    owner: usize,
    load: V,
    grip: Option<Grip>,
}
impl Body {
    fn fixed() -> Self {
        Self {
            node: Node {
                id: 0,
                center: V::ZERO,
                velocity: V::ZERO,
                spin: V::ZERO,
                inverse_mass: 0.,
                inverse_inertia: M::ZERO,
            },
            rotation: Q::IDENTITY,
            com: V::ZERO,
            inertia: M::ZERO,
            inverse: M::ZERO,
            local: vec![],
            filled: None,
            cells: vec![],
            lo: V::ZERO,
            hi: V::ZERO,
            pitch: 0.,
            radius: 0.,
            owner: 0,
            load: V::ZERO,
            grip: None,
        }
    }
    fn new(id: usize, owner: usize, part: &Part, pose: Pose, pitch: f64) -> Self {
        let com = part.cells.iter().map(|c| c.center).sum::<V>() / part.cells.len() as f64;
        let local: Vec<_> = part.cells.iter().map(|c| c.center - com).collect();
        let mass = part.mass(pitch);
        let inertia = (M::from_diagonal(cuboid(V::splat(pitch)))
            + local
                .iter()
                .map(|p| parallel_axis(*p))
                .fold(M::ZERO, |a, b| a + b)
                / local.len() as f64)
            * mass;
        let rotation = pose.orientation;
        let node = Node {
            id: id as u64,
            center: pose.point(com),
            velocity: V::ZERO,
            spin: V::ZERO,
            inverse_mass: 1. / mass,
            inverse_inertia: M::ZERO,
        };
        let mut b = Self {
            node,
            rotation,
            com,
            inertia,
            inverse: inertia.inverse(),
            cells: vec![V::ZERO; local.len()],
            filled: cells::filled_half_extents(&local, pitch),
            radius: local.iter().map(|v| v.length()).fold(0_f64, f64::max)
                + 3_f64.sqrt() * pitch * 0.5,
            local,
            owner,
            pitch,
            ..Self::fixed()
        };
        b.refresh();
        b
    }
    fn refresh(&mut self) {
        let r = M::from_quat(self.rotation);
        self.node.inverse_inertia = r * self.inverse * r.transpose();
        self.lo = V::splat(f64::INFINITY);
        self.hi = -self.lo;
        for (out, local) in self.cells.iter_mut().zip(&self.local) {
            *out = self.node.center + r * *local;
            self.lo = self.lo.min(*out);
            self.hi = self.hi.max(*out);
        }
        let ext = cells::extent(self.rotation, self.pitch);
        self.lo -= ext;
        self.hi += ext;
    }
    fn pose(&self) -> Pose {
        Pose {
            at: self.node.center - self.rotation * self.com,
            orientation: self.rotation,
        }
    }
    fn integrate(&mut self, dt: f64) {
        self.projected_step(dt, V::ZERO, V::ZERO);
    }
    fn projected_step(&mut self, dt: f64, turn: V, reaction: V) {
        // Update orientation at fixed post-impulse angular momentum.
        let q = self.rotation;
        let momentum = q * (self.inertia * (q.inverse() * self.node.spin)) + reaction;
        let q = Q::from_scaled_axis(turn) * q;
        let mid = Q::from_scaled_axis(self.node.spin * (dt * 0.5)) * q;
        let omega = mid * (self.inverse * (mid.inverse() * momentum));
        self.rotation = (Q::from_scaled_axis(omega * dt) * q).normalize();
        self.node.center += self.node.velocity * dt;
        self.refresh();
        self.node.spin = self.node.inverse_inertia * momentum;
    }
}
#[derive(Clone, Copy)]
struct Grip {
    other: usize,
    own: V,
    anchor: V,
    cell: Option<Cell>,
    limit: f64,
    radius: f64,
    load: f64,
}
struct Joint {
    parent: usize,
    anchors: [V; 2],
    rest: Q,
    target: Q,
    torque: f64,
    strength: f64,
    limit: Limit,
    attached: bool,
    sensor: Option<usize>,
}

/// All angular limits are relative to the bind pose, in radians in the
/// parent's frame. A socket allows arbitrary rotation inside a cone in SO(3).
/// A hinge bounds twist about its axis and separately bounds lateral play.
#[derive(Clone, Copy, Debug)]
pub enum Limit {
    Socket(f64),
    Hinge {
        axis: V,
        twist: [f64; 2],
        swing: f64,
    },
}
fn arc(q: Q) -> V {
    (if q.w < 0. { -q } else { q }).to_scaled_axis()
}
impl Limit {
    fn valid(self) -> bool {
        let pi = std::f64::consts::PI;
        match self {
            Self::Socket(r) => (0.0..=pi).contains(&r),
            Self::Hinge {
                axis,
                twist: [a, b],
                swing,
            } => {
                axis.is_normalized()
                    && (-pi..=0.).contains(&a)
                    && (0.0..=pi).contains(&b)
                    && (0.0..=pi).contains(&swing)
            }
        }
    }
    fn constrain(self, d: Q) -> Q {
        match self {
            Self::Socket(r) => {
                if d.w.abs() >= (r * 0.5).cos() {
                    return d;
                }
                Q::from_scaled_axis(arc(d).clamp_length_max(r))
            }
            Self::Hinge {
                axis,
                twist: [min, max],
                swing,
            } => {
                // Factor the rotation as swing * twist. At a 180-degree
                // pure swing the twist is undefined, so choose zero.
                let v = V::new(d.x, d.y, d.z);
                let t = Q::from_xyzw(axis.x, axis.y, axis.z, 0.) * axis.dot(v)
                    + Q::from_xyzw(0., 0., 0., d.w);
                let t = if t.length_squared() < 1e-16 {
                    Q::IDENTITY
                } else {
                    t.normalize()
                };
                let s = arc(d * t.inverse()).clamp_length_max(swing);
                let a = arc(t).dot(axis);
                let a = if a < min || a > max {
                    if (a - min).cos() > (a - max).cos() {
                        min
                    } else {
                        max
                    }
                } else {
                    a
                };
                Q::from_scaled_axis(s) * Q::from_axis_angle(axis, a)
            }
        }
    }
}
#[derive(Clone, Copy, Debug, Default)]
pub struct Stats {
    pub steps: usize,
    pub pairs: usize,
    pub contacts: usize,
    pub self_contacts: usize,
    pub between: usize,
    pub max_depth: f64,
    pub max_joint_error: f64,
    pub max_limit_error: f64,
}
#[derive(Clone, Copy)]
struct Contact {
    point: V,
    n: V,
    depth: f64,
    mu: f64,
}

struct Pin {
    pair: [usize; 2],
    point: V,
    inv: M,
    velocity: V,
    correction: V,
    ceiling: f64,
    lambda: V,
    grip: bool,
}
struct Motor {
    pair: [usize; 2],
    inv: M,
    velocity: V,
    ceiling: f64,
    lambda: V,
    relaxation: f64,
    compliance: f64,
}
struct Stop {
    pair: [usize; 2],
    axis: V,
    speed: f64,
    inertia: f64,
    lambda: f64,
}
impl Stop {
    fn solve(&mut self, b: &mut [Body]) {
        let spin = b[self.pair[0]].node.spin - b[self.pair[1]].node.spin;
        // One-sided stop. Tangential motion and motion back into the
        // admissible range must remain free even with no motor torque.
        let next = (self.lambda - spin.dot(self.axis) * self.inertia).max(0.);
        apply(
            b,
            self.pair,
            V::ZERO,
            V::ZERO,
            self.axis * (next - self.lambda),
        );
        self.lambda = next;
    }
}
struct Collision {
    pair: [usize; 2],
    c: Contact,
    normal_mass: f64,
    tangent_mass: f64,
    bias: f64,
    hold: f64,
    lambda: V,
}
fn response(a: Node, b: Node, point: V) -> M {
    let f = |v| a.site(point).response(v) + b.site(point).response(v);
    M::from_cols(f(V::X), f(V::Y), f(V::Z))
}
fn apply(b: &mut [Body], pair: [usize; 2], p: V, j: V, k: V) {
    for (i, s) in [(pair[0], 1.), (pair[1], -1.)] {
        if i != 0 {
            let node = &mut b[i].node;
            node.receive(p - node.center, j * s, k * s);
        }
    }
}
fn relative(b: &[Body], pair: [usize; 2], p: V) -> V {
    b[pair[0]].node.site(p).velocity - b[pair[1]].node.site(p).velocity
}
impl Pin {
    fn solve(&mut self, b: &mut [Body]) {
        let d = self.inv * (self.velocity - relative(b, self.pair, self.point));
        let new = (self.lambda + d).clamp_length_max(self.ceiling);
        apply(b, self.pair, self.point, new - self.lambda, V::ZERO);
        self.lambda = new;
    }
}
impl Motor {
    fn solve(&mut self, b: &mut [Body]) {
        let spin = b[self.pair[0]].node.spin - b[self.pair[1]].node.spin;
        let change = self.inv * (self.velocity - spin - self.lambda * self.compliance);
        let new = ((self.lambda + change) * self.relaxation).clamp_length_max(self.ceiling);
        apply(b, self.pair, V::ZERO, V::ZERO, new - self.lambda);
        self.lambda = new;
    }
}
impl Collision {
    fn solve(&mut self, b: &mut [Body]) {
        let v = relative(b, self.pair, self.c.point);
        let n = self.c.n;
        let normal = (self.lambda.dot(n) - v.dot(n) * self.normal_mass).max(0.);
        let tangent = (self.lambda - v * self.tangent_mass)
            .reject_from_normalized(n)
            .clamp_length_max(normal * self.c.mu);
        let next = n * normal + tangent;
        apply(b, self.pair, self.c.point, next - self.lambda, V::ZERO);
        self.lambda = next;
    }
}

/// Bodies have stable indices throughout a simulation, including after
/// separation. Index zero belongs to the static environment.
pub struct Scene {
    bodies: Vec<Body>,
    joints: Vec<Option<Joint>>,
    sensors: Vec<failure::Sensor>,
    order: Vec<usize>,
    pins: Vec<Pin>,
    targets: Vec<([usize; 2], V, V, f64)>,
    motors: Vec<Motor>,
    stops: Vec<Stop>,
    collisions: Vec<Collision>,
    candidates: Vec<Contact>,
    motion: Vec<(V, V, V)>,
    pub stats: Stats,
}
impl Default for Scene {
    fn default() -> Self {
        Self {
            bodies: vec![Body::fixed()],
            joints: vec![None],
            sensors: vec![],
            order: vec![],
            pins: vec![],
            targets: vec![],
            motors: vec![],
            stops: vec![],
            collisions: vec![],
            candidates: vec![],
            motion: vec![],
            stats: Stats::default(),
        }
    }
}
impl Scene {
    /// Insert a free rigid object, or an articulated sequence whose poses
    /// are the proximal pivots of consecutive parts. Useful for held objects
    /// and for carrying separated limbs over from a reduced controller.
    pub fn insert_chain(
        &mut self,
        pitch: f64,
        parts: &[Part],
        poses: &[Pose],
    ) -> Result<Handle, &'static str> {
        if !(pitch.is_finite() && pitch > 0.)
            || parts.len() != poses.len()
            || parts.is_empty()
            || parts.iter().any(|p| {
                p.cells.is_empty()
                    || !p.density.is_finite()
                    || p.density <= 0.
                    || p.cells.iter().any(|b| !b.center.is_finite())
            })
            || poses
                .iter()
                .any(|p| !p.at.is_finite() || !p.orientation.is_normalized())
        {
            return Err("invalid articulated chain");
        }
        let h = Handle {
            first: self.bodies.len(),
            count: poses.len(),
        };
        for (k, (part, p)) in parts.iter().zip(poses).enumerate() {
            self.bodies
                .push(Body::new(h.part(k), h.first, part, *p, pitch));
            self.joints.push(None);
            if k > 0 {
                self.attach(h, k - 1, k, p.at);
            }
        }
        Ok(h)
    }
    fn attach(&mut self, h: Handle, parent: usize, child: usize, point: V) {
        let i = h.part(child);
        let j = h.part(parent);
        let a = &self.bodies[i];
        let b = &self.bodies[j];
        let rest = b.rotation.inverse() * a.rotation;
        let anchors = [
            a.rotation.inverse() * (point - a.node.center),
            b.rotation.inverse() * (point - b.node.center),
        ];
        self.joints[i] = Some(Joint {
            parent: j,
            anchors,
            rest,
            target: rest,
            torque: 0.,
            strength: 1.,
            limit: Limit::Socket(2.8),
            attached: true,
            sensor: None,
        });
    }
    /// Input poses use Rig::parts order. Joints are aligned to this bind pose.
    pub fn insert(&mut self, rig: &Rig, poses: &[Pose]) -> Result<Handle, &'static str> {
        rig.validate()?;
        if poses.len() != rig.parts().count()
            || poses
                .iter()
                .any(|p| !p.at.is_finite() || !p.orientation.is_normalized())
        {
            return Err("invalid articulated pose");
        }
        let h = Handle {
            first: self.bodies.len(),
            count: poses.len(),
        };
        for (part, p) in rig.parts().zip(poses) {
            let i = self.bodies.len();
            self.bodies.push(Body::new(i, h.first, part, *p, rig.pitch));
            self.joints.push(None);
        }
        let mut i = 1;
        for limb in &rig.limbs {
            self.attach(h, rig.leg_parent(limb), i, poses[i].at);
            self.attach(h, i, i + 1, poses[i + 1].at);
            self.attach(h, i + 1, i + 2, poses[i + 2].at);
            i += 3;
        }
        for chain in &rig.chains {
            let mut parent = 0;
            let mut point = poses[0].point(chain.socket);
            for _ in &chain.links {
                self.attach(h, parent, i, point);
                parent = i;
                point = poses[i].at;
                i += 1;
            }
        }
        for (k, l) in rig.limbs.iter().enumerate() {
            let i = k * 3 + 1;
            let u = (poses[i + 1].at - poses[i].at)
                .try_normalize()
                .unwrap_or(-V::Y);
            let v = (poses[i + 2].at - poses[i + 1].at)
                .try_normalize()
                .unwrap_or(u);
            let angle = u.dot(v).clamp(-1., 1.).acos();
            let axis = u
                .cross(v)
                .try_normalize()
                .or_else(|| u.cross(-(poses[0].orientation * l.pole)).try_normalize())
                .unwrap_or_else(|| u.any_orthonormal_vector());
            let hinge = Limit::Hinge {
                axis: poses[i].orientation.inverse() * axis,
                twist: [
                    (l.flexion[0] - angle).min(0.),
                    (l.flexion[1] - angle).max(0.),
                ],
                swing: 0.14,
            };
            self.set_limit(h.part(i + 1), hinge)?;
            self.set_limit(h.part(i + 2), Limit::Socket(1.1))?;
        }
        Ok(h)
    }
    pub fn poses(&self, h: Handle) -> Vec<Pose> {
        h.indices().map(|i| self.bodies[i].pose()).collect()
    }
    /// Transition a moving reduced or kinematic rig into this scene. Each
    /// link inherits velocity at its own mass centre, including swing and
    /// body rotation. Adjacent samples should be less than half a turn apart.
    pub fn insert_moving(
        &mut self,
        rig: &Rig,
        previous: &[Pose],
        current: &[Pose],
        dt: f64,
    ) -> Result<Handle, &'static str> {
        Self::validate_previous(previous, current, dt)?;
        let h = self.insert(rig, current)?;
        self.inherit_motion(h, previous, dt);
        Ok(h)
    }
    pub fn insert_moving_chain(
        &mut self,
        pitch: f64,
        parts: &[Part],
        previous: &[Pose],
        current: &[Pose],
        dt: f64,
    ) -> Result<Handle, &'static str> {
        Self::validate_previous(previous, current, dt)?;
        let h = self.insert_chain(pitch, parts, current)?;
        self.inherit_motion(h, previous, dt);
        Ok(h)
    }
    fn validate_previous(previous: &[Pose], current: &[Pose], dt: f64) -> Result<(), &'static str> {
        if previous.len() != current.len()
            || !dt.is_finite()
            || dt <= 1e-9
            || previous
                .iter()
                .any(|p| !p.at.is_finite() || !p.orientation.is_normalized())
        {
            return Err("invalid motion sample");
        }
        Ok(())
    }
    fn inherit_motion(&mut self, h: Handle, previous: &[Pose], dt: f64) {
        for (i, p) in h.indices().zip(previous) {
            let b = &mut self.bodies[i];
            b.node.velocity = (b.node.center - p.point(b.com)) / dt;
            b.node.spin = arc(b.rotation * p.orientation.inverse()) / dt;
        }
    }
    pub fn pose(&self, i: usize) -> Pose {
        self.bodies[i].pose()
    }
    /// Cell centers in the same local frame as the original rig, before COM recentering.
    pub(crate) fn part_cells(&self, i: usize) -> (f64, impl ExactSizeIterator<Item = V> + '_) {
        let b = &self.bodies[i];
        (b.pitch, b.local.iter().map(|&v| v + b.com))
    }
    pub fn velocity(&self, i: usize) -> V {
        self.bodies[i].node.velocity
    }
    pub(crate) fn part_mass(&self, i: usize) -> f64 {
        self.bodies[i].node.inverse_mass.recip()
    }
    pub fn point_velocity(&self, i: usize, p: V) -> V {
        self.bodies[i].node.site(p).velocity
    }
    /// Effective response of this physical segment at a world-space contact.
    pub fn contact_site(&self, i: usize, p: V) -> frontier_physics::contact::Site {
        self.bodies[i].node.site(p)
    }
    /// Restore a segment after constructing the joints from the original
    /// bind poses. Velocity is measured at the centre of mass, in world axes.
    pub fn restore_motion(
        &mut self,
        i: usize,
        pose: Pose,
        velocity: V,
        spin: V,
    ) -> Result<(), &'static str> {
        if i == 0
            || !pose.at.is_finite()
            || !pose.orientation.is_normalized()
            || !velocity.is_finite()
            || !spin.is_finite()
        {
            return Err("invalid segment motion");
        }
        let b = self.bodies.get_mut(i).ok_or("unknown segment")?;
        b.rotation = pose.orientation;
        b.node.center = pose.point(b.com);
        b.node.velocity = velocity;
        b.node.spin = spin;
        b.refresh();
        Ok(())
    }
    pub fn spin(&self, i: usize) -> V {
        self.bodies[i].node.spin
    }
    /// Total momenta of all parts originally inserted under the handle,
    /// including any fragments. Angular momentum is about the given point.
    pub fn momentum(&self, h: Handle, about: V) -> (V, V) {
        let mut linear = V::ZERO;
        let mut angular = V::ZERO;
        for i in h.indices() {
            let b = &self.bodies[i];
            let p = b.node.velocity / b.node.inverse_mass;
            linear += p;
            angular += (b.node.center - about).cross(p)
                + b.rotation * (b.inertia * (b.rotation.inverse() * b.node.spin));
        }
        (linear, angular)
    }
    /// Integrate a force and moment specified about the segment's local
    /// origin (in world coordinates). Apply once per solver tick.
    pub fn apply_load(&mut self, i: usize, force: V, moment: V) {
        assert!(i > 0 && force.is_finite() && moment.is_finite());
        let b = &mut self.bodies[i];
        let r = b.pose().at - b.node.center;
        b.node.receive(r, force * TICK, moment * TICK);
    }
    pub fn mass(&self, h: Handle) -> f64 {
        h.indices()
            .map(|i| self.bodies[i].node.inverse_mass.recip())
            .sum()
    }
    pub fn center(&self, h: Handle) -> V {
        h.indices()
            .map(|i| self.bodies[i].node.center / self.bodies[i].node.inverse_mass)
            .sum::<V>()
            / self.mass(h)
    }
    pub fn center_velocity(&self, h: Handle) -> V {
        h.indices()
            .map(|i| self.velocity(i) / self.bodies[i].node.inverse_mass)
            .sum::<V>()
            / self.mass(h)
    }
    /// Apply a common change in velocity, e.g. when spawning a rig in
    /// motion. Leaves all relative velocities and angular momenta intact.
    pub fn boost(&mut self, h: Handle, delta: V) {
        assert!(delta.is_finite());
        for i in h.indices() {
            self.bodies[i].node.velocity += delta;
        }
    }
    pub fn push(&mut self, i: usize, point: V, impulse: V) {
        assert!(i != 0 && point.is_finite() && impulse.is_finite());
        let n = &mut self.bodies[i].node;
        n.receive(point - n.center, impulse, V::ZERO);
    }
    pub fn load(&self, i: usize) -> V {
        self.bodies[i].load
    }
    /// Request the same torque across every joint from the trunk to an
    /// effector. Intermediate couples cancel, leaving equal and opposite
    /// moments on the two ends. A broken or limp joint breaks the path.
    pub fn couple(&mut self, tip: usize, torque_on_root: V, limit: f64) {
        assert!(torque_on_root.is_finite() && limit.is_finite() && limit >= 0.);
        let mut root = tip;
        let mut cap = limit;
        while let Some(j) = &self.joints[root] {
            if !j.attached {
                return;
            }
            cap = cap.min(limit * j.strength);
            root = j.parent;
        }
        if root != tip && cap > 0. {
            let k = torque_on_root.clamp_length_max(cap) * TICK;
            apply(&mut self.bodies, [root, tip], V::ZERO, V::ZERO, k);
        }
    }
    /// One tick of motor-driven tip positioning, with an equal reaction
    /// on the root of this intact chain. The target itself is never pinned.
    pub fn reach(&mut self, tip: usize, site: V, target: V, force: f64) {
        assert!(force.is_finite() && force >= 0. && site.is_finite() && target.is_finite());
        let mut root = tip;
        let mut cap = force;
        while let Some(j) = &self.joints[root] {
            if !j.attached {
                return;
            }
            cap = cap.min(force * j.strength);
            root = j.parent;
        }
        if root != tip && cap > 0. {
            self.targets.push(([tip, root], site, target, cap));
        }
    }
    pub fn grip_load(&self, i: usize) -> Option<f64> {
        self.bodies[i].grip.map(|g| g.load)
    }
    pub fn release(&mut self, i: usize) {
        self.bodies[i].grip = None;
    }
    /// A point contact transmits no torque. A grasp with a finite
    /// contact patch also resists rotation up to force limit × radius.
    pub fn grip_radius(&mut self, i: usize, radius: f64) {
        assert!(radius >= 0. && radius.is_finite());
        if let Some(g) = self.bodies[i].grip.as_mut() {
            g.radius = radius;
        }
    }
    /// Grips must start within contact range, revalidate occupancy every
    /// step and break on excessive stretch instead of pulling from afar.
    pub fn grip_cell(&mut self, i: usize, terrain: &impl Terrain, c: Cell, limit: f64) -> bool {
        if i == 0 || !terrain.material(c).is_blocking() || !limit.is_finite() || limit <= 0. {
            return false;
        }
        let b = &mut self.bodies[i];
        let pitch = terrain.grid().size_m();
        let lo = V::new(c.x as f64, c.y as f64, c.z as f64) * pitch;
        // Allow a small pad for contact slop, 2.5 mm at Earth pitch.
        let center = lo + V::splat(0.5 * pitch);
        let pair = cells::Cells::new(
            b.rotation,
            b.pitch,
            Q::IDENTITY,
            pitch + 0.08 * b.pitch.min(pitch),
        );
        let Some(contact) = b
            .cells
            .iter()
            .filter_map(|&p| pair.hit(p, center, 0.))
            .max_by(|a, b| a.depth.total_cmp(&b.depth))
        else {
            return false;
        };
        let anchor = contact.point.clamp(lo, lo + V::splat(pitch));
        b.grip = Some(Grip {
            other: 0,
            own: b.rotation.inverse() * (anchor - b.node.center),
            anchor,
            cell: Some(c),
            limit,
            radius: 0.,
            load: 0.,
        });
        true
    }
    pub fn grasp(&mut self, i: usize, j: usize, limit: f64) -> bool {
        if i == 0 || j == 0 || i == j || !limit.is_finite() || limit <= 0. {
            return false;
        }
        let (a, b) = (&self.bodies[i], &self.bodies[j]);
        let pad = 0.04 * a.pitch.min(b.pitch);
        let axes = cells::Cells::new(a.rotation, a.pitch + pad, b.rotation, b.pitch + pad);
        let pair = a
            .cells
            .iter()
            .flat_map(|&p| {
                b.cells.iter().filter_map({
                    let axes = &axes;
                    move |&q| axes.hit(p, q, 0.)
                })
            })
            .max_by(|a, b| a.depth.total_cmp(&b.depth))
            .map(|c| c.point);
        let Some(p) = pair else { return false };
        self.bodies[i].grip = Some(Grip {
            other: j,
            own: a.rotation.inverse() * (p - a.node.center),
            anchor: b.rotation.inverse() * (p - b.node.center),
            cell: None,
            limit,
            radius: 0.,
            load: 0.,
        });
        true
    }
    /// A zero-strength joint still constrains position. Severing releases it.
    pub fn strength(&mut self, i: usize, fraction: f64) {
        assert!(fraction.is_finite());
        if let Some(j) = &mut self.joints[i] {
            j.strength = fraction.clamp(0., 1.);
        }
    }
    pub fn set_limit(&mut self, i: usize, limit: Limit) -> Result<(), &'static str> {
        if !limit.valid() {
            return Err("invalid joint limit");
        }
        let joint = self
            .joints
            .get_mut(i)
            .and_then(Option::as_mut)
            .ok_or("no joint")?;
        joint.limit = limit;
        Ok(())
    }
    pub fn sever(&mut self, i: usize) -> bool {
        let Some(link) = &mut self.joints[i] else {
            return false;
        };
        std::mem::replace(&mut link.attached, false)
    }
    pub fn attached(&self, i: usize) -> bool {
        self.attached_parent(i).is_some()
    }
    /// Parent of a live joint. A severed link is the root of its own tree.
    pub fn attached_parent(&self, i: usize) -> Option<usize> {
        self.joints[i]
            .as_ref()
            .filter(|j| j.attached)
            .map(|j| j.parent)
    }
    pub fn drive(&mut self, i: usize, relative: Q, torque: f64) {
        assert!(relative.is_normalized() && torque.is_finite());
        if let Some(j) = &mut self.joints[i] {
            j.target = relative;
            j.torque = torque.max(0.);
        }
    }
    pub fn follow(&mut self, h: Handle, poses: &[Pose], torque: f64) {
        assert_eq!(h.count, poses.len());
        for i in h.indices() {
            if let Some(j) = &self.joints[i] {
                self.drive(
                    i,
                    poses[j.parent - h.first].orientation.inverse()
                        * poses[i - h.first].orientation,
                    torque,
                );
            }
        }
    }
}
impl Scene {
    fn pin(&mut self, pair: [usize; 2], a: V, b: V, limit: f64, dt: f64, grip: bool) {
        let point = (a + b) * 0.5;
        let inv = response(self.bodies[pair[0]].node, self.bodies[pair[1]].node, point).inverse();
        let velocity = ((b - a) * (0.24 / dt)).clamp_length_max(3.);
        if !grip {
            self.stats.max_joint_error = self.stats.max_joint_error.max(a.distance(b));
        }
        self.pins.push(Pin {
            pair,
            point,
            inv,
            velocity: V::ZERO,
            correction: velocity,
            ceiling: limit * dt,
            lambda: V::ZERO,
            grip,
        });
    }
    fn connect(&mut self, terrain: &impl Terrain, dt: f64) {
        self.pins.clear();
        self.motors.clear();
        self.stops.clear();
        for &(pair, site, target, force) in &self.targets {
            let a = self.bodies[pair[0]].node;
            let b = self.bodies[pair[1]].node;
            let velocity = ((target - site) * 26.).clamp_length_max(2.9) - b.site(site).velocity;
            self.pins.push(Pin {
                pair,
                point: site,
                inv: response(a, b, site).inverse(),
                velocity,
                correction: V::ZERO,
                ceiling: force * dt,
                lambda: V::ZERO,
                grip: false,
            });
        }
        for i in 1..self.bodies.len() {
            if let Some(j) = self.joints[i].as_ref().filter(|j| j.attached) {
                let (a, b) = (&self.bodies[i], &self.bodies[j.parent]);
                let pair = [i, j.parent];
                let p = a.node.center + a.rotation * j.anchors[0];
                let q = b.node.center + b.rotation * j.anchors[1];
                let relative = b.rotation.inverse() * a.rotation;
                let d = relative * j.rest.inverse();
                let error = arc(j.limit.constrain(d) * d.inverse());
                let distance = error.length();
                let at_stop = distance > 1e-6;
                if at_stop {
                    self.stats.max_limit_error = self.stats.max_limit_error.max(distance);
                    let axis = b.rotation * (error / distance);
                    let k = a.node.inverse_inertia + b.node.inverse_inertia;
                    self.stops.push(Stop {
                        pair,
                        axis,
                        speed: (distance * 0.18 / dt).min(8.),
                        inertia: 1. / axis.dot(k * axis),
                        lambda: 0.,
                    });
                }
                let (v, cap, relaxation) = if j.torque * j.strength > 0. {
                    let goal = arc(j.limit.constrain(j.target * j.rest.inverse()) * d.inverse());
                    (
                        (goal * 20.).clamp_length_max(12.),
                        j.torque * j.strength * dt,
                        1.,
                    )
                } else {
                    (V::ZERO, f64::INFINITY, 1. - (-3. * dt).exp())
                };
                // Backward Euler spring/damper. At a 0.25 radian error
                // or 5 rad/s, the motor reaches its torque budget.
                let compliance = 5. / cap;
                self.motors.push(Motor {
                    pair,
                    inv: (a.node.inverse_inertia
                        + b.node.inverse_inertia
                        + M::IDENTITY * compliance)
                        .inverse(),
                    velocity: b.rotation * v,
                    ceiling: cap,
                    lambda: V::ZERO,
                    relaxation,
                    compliance,
                });
                if let Some(index) = j.sensor {
                    self.sensors[index].bind(
                        self.pins.len(),
                        self.motors.len() - 1,
                        at_stop.then(|| self.stops.len() - 1),
                    );
                }
                self.pin(pair, p, q, f64::INFINITY, dt, false);
            }
            if let Some(g) = self.bodies[i].grip {
                let a = &self.bodies[i];
                let b = &self.bodies[g.other];
                let p = a.node.center + a.rotation * g.own;
                let q = b.node.center + b.rotation * g.anchor;
                if g.cell.is_some_and(|c| !terrain.material(c).is_blocking())
                    || p.distance(q) > a.pitch * 0.8
                {
                    self.release(i);
                } else {
                    if g.radius > 0. {
                        let cap = g.radius * g.limit * dt;
                        let compliance = 0.5 / cap;
                        self.motors.push(Motor {
                            pair: [i, g.other],
                            inv: (a.node.inverse_inertia
                                + b.node.inverse_inertia
                                + M::IDENTITY * compliance)
                                .inverse(),
                            velocity: V::ZERO,
                            ceiling: cap,
                            lambda: V::ZERO,
                            relaxation: 1.,
                            compliance,
                        });
                    }
                    self.pin([i, g.other], p, q, g.limit, dt, true);
                }
            }
        }
    }
    // Keep a compact manifold of deep, spatially separated contacts.
    fn manifold(&mut self, i: usize, j: usize, dt: f64) {
        let a = self.bodies[i].node;
        let b = self.bodies[j].node;
        let s = self.bodies[i].pitch;
        let start = self.collisions.len();
        for _ in 0..6 {
            let Some((index, _)) = self
                .candidates
                .iter()
                .enumerate()
                .max_by(|(_, a), (_, b)| a.depth.total_cmp(&b.depth))
            else {
                break;
            };
            let c = self.candidates.swap_remove(index);
            if self.candidates.len() > 0 {
                self.candidates.retain(|p| {
                    p.n.dot(c.n) < 0.85 || p.point.distance_squared(c.point) > s * s * 1.15
                });
            }
            let m = response(a, b, c.point);
            let normal_mass = 1. / c.n.dot(m * c.n);
            let tangent_mass = 1. / m.x_axis.x.max(m.y_axis.y).max(m.z_axis.z);
            let bias = ((c.depth - s * 0.015).max(0.) * 0.16 / dt).min(1.6);
            self.stats.max_depth = self.stats.max_depth.max(c.depth);
            self.collisions.push(Collision {
                pair: [i, j],
                c,
                normal_mass,
                tangent_mass,
                bias,
                hold: 0.,
                lambda: V::ZERO,
            });
        }
        self.candidates.clear();
        let n = self.collisions.len() - start;
        self.stats.contacts += n;
        if j != 0 {
            if self.bodies[i].owner == self.bodies[j].owner {
                self.stats.self_contacts += n;
            } else {
                self.stats.between += n;
            }
        }
    }
    fn detect(&mut self, terrain: &impl Terrain, dt: f64) {
        self.collisions.clear();
        self.order.clear();
        for i in 1..self.bodies.len() {
            let a = &self.bodies[i];
            if terrain.may_block(a.lo, a.hi) {
                cells::terrain(a, terrain, &mut self.candidates);
            }
            if !self.candidates.is_empty() {
                self.manifold(i, 0, dt);
            }
            self.order.push(i);
        }
        self.order.sort_unstable_by(|&i, &j| {
            self.bodies[i]
                .lo
                .x
                .total_cmp(&self.bodies[j].lo.x)
                .then(i.cmp(&j))
        });
        for k in 0..self.order.len() {
            let i = self.order[k];
            for l in k + 1..self.order.len() {
                let j = self.order[l];
                let (a, b) = (&self.bodies[i], &self.bodies[j]);
                if b.lo.x > a.hi.x {
                    break;
                }
                if !a.lo.cmple(b.hi).all() || !b.lo.cmple(a.hi).all() {
                    continue;
                }
                // Adjacent shapes intentionally share a pivot. Restore their
                // collision immediately when that joint breaks.
                if self.joints[i]
                    .as_ref()
                    .is_some_and(|q| q.attached && q.parent == j)
                    || self.joints[j]
                        .as_ref()
                        .is_some_and(|q| q.attached && q.parent == i)
                {
                    continue;
                }
                self.stats.pairs += 1;
                // A solid deck has no interior faces. Keep the opposing
                // body's cells to resolve the full contact patch.
                if let Some(half) = a.filled {
                    let pair =
                        cells::Cells::boxes(a.rotation, half, b.rotation, V::splat(b.pitch * 0.5));
                    self.candidates.extend(
                        b.cells
                            .iter()
                            .filter_map(|&q| pair.hit(a.node.center, q, 0.65)),
                    );
                } else if let Some(half) = b.filled {
                    let pair =
                        cells::Cells::boxes(a.rotation, V::splat(a.pitch * 0.5), b.rotation, half);
                    self.candidates.extend(
                        a.cells
                            .iter()
                            .filter_map(|&p| pair.hit(p, b.node.center, 0.65)),
                    );
                } else {
                    let pair = cells::Cells::new(a.rotation, a.pitch, b.rotation, b.pitch);
                    let padding = cells::extent(a.rotation, a.pitch);
                    let min = b.lo - padding;
                    let max = b.hi + padding;
                    for &p in &a.cells {
                        if !p.cmpge(min).all() || !p.cmple(max).all() {
                            continue;
                        }
                        for &q in &b.cells {
                            if let Some(contact) = pair.hit(p, q, 0.65) {
                                self.candidates.push(contact);
                            }
                        }
                    }
                }
                if !self.candidates.is_empty() {
                    self.manifold(i, j, dt);
                }
            }
        }
    }
    /// One creature tick. Increase temporal resolution for fast impacts.
    /// This is not continuous collision detection for arbitrarily fast debris.
    pub fn step(&mut self, terrain: &impl Terrain) {
        self.stats = Stats::default();
        self.bodies[0].load = V::ZERO;
        let mut travel = 0f64;
        for a in self.bodies.iter_mut().skip(1) {
            a.load = V::ZERO;
            if let Some(g) = &mut a.grip {
                g.load = 0.;
            }
            let speed = a.node.velocity.length() + a.node.spin.length() * a.radius;
            travel = travel.max(speed * TICK / a.pitch.min(terrain.grid().size_m()));
        }
        let count = ((travel / 0.35).ceil() as usize).clamp(1, 12);
        self.stats.steps = count;
        let dt = TICK / count as f64;
        for _ in 0..count {
            for a in self.bodies.iter_mut().skip(1) {
                a.node.velocity.y -= f64::from(GRAVITY) * dt;
            }
            self.connect(terrain, dt);
            self.detect(terrain, dt);
            let b = &mut self.bodies;
            for pass in 0..20 {
                for m in &mut self.motors {
                    m.solve(b);
                }
                for stop in &mut self.stops {
                    stop.solve(b);
                }
                if pass % 2 == 0 {
                    for p in &mut self.pins {
                        p.solve(b);
                    }
                } else {
                    for p in self.pins.iter_mut().rev() {
                        p.solve(b);
                    }
                }
                for c in &mut self.collisions {
                    c.solve(b);
                }
            }
            for p in &self.pins {
                if p.grip {
                    let a = &mut b[p.pair[0]];
                    a.grip.as_mut().unwrap().load += p.lambda.length() / TICK;
                    a.load += p.lambda / TICK;
                    b[p.pair[1]].load -= p.lambda / TICK;
                }
            }
            for c in &self.collisions {
                b[c.pair[0]].load += c.lambda / TICK;
                b[c.pair[1]].load -= c.lambda / TICK;
            }
            self.sample_joint_reactions();
            self.advance_and_project(dt);
        }
        self.finish_joint_reactions();
        self.targets.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    struct Empty;
    impl Terrain for Empty {
        fn grid(&self) -> VoxelGrid {
            VoxelGrid::DEFAULT
        }
        fn material(&self, _: Cell) -> Material {
            Material::Air
        }
    }
    fn pose(at: V) -> Pose {
        Pose {
            at,
            orientation: Q::IDENTITY,
        }
    }
    fn cube(scene: &mut Scene, at: V) -> Handle {
        let mut r = meerkat::rig(2);
        r.limbs.clear();
        r.chains.clear();
        r.trunk.cells = vec![Block {
            center: V::ZERO,
            rgb: 0,
        }];
        scene.insert(&r, &[pose(at)]).unwrap()
    }
    #[test]
    fn dynamic_grasp_transfers_load_and_cannot_act_at_a_distance() {
        let mut s = Scene::default();
        let a = cube(&mut s, V::ZERO);
        let b = cube(&mut s, V::X / 16.);
        let c = cube(&mut s, V::Z);
        let i = a.part(0);
        let j = b.part(0);
        assert!(!s.grasp(i, c.part(0), 300.));
        assert!(s.grasp(i, j, 300.));
        s.push(i, V::ZERO, -V::X * s.mass(a));
        s.step(&Empty);
        assert!((s.velocity(j).x + 0.5).abs() < 1e-7);
        assert!(s.grip_load(i).unwrap() > 0.);
        s.release(i);
        s.push(i, s.pose(i).at, -V::X * s.mass(a));
        for _ in 0..30 {
            s.step(&Empty);
        }
        assert!(s.pose(j).at.x - s.pose(i).at.x > 0.16);
    }
    #[test]
    fn motion_transfer_preserves_pose_and_link_velocity() {
        let mut s = Scene::default();
        let r = fox(92);
        let start = Animal::new(r.clone(), V::Y).unwrap().poses();
        let mut end = start.clone();
        for p in &mut end {
            p.at += V::X * TICK;
            p.orientation = -p.orientation;
        }
        let h = s.insert_moving(&r, &start, &end, TICK).unwrap();
        for (i, p) in h.indices().zip(&end) {
            assert!(s.pose(i).at.distance(p.at) < 1e-10);
            assert!((s.velocity(i) - V::X).length() < 1e-10);
            assert!(s.spin(i).length() < 1e-10);
        }
        assert!(s.insert_moving(&r, &start, &end, 0.).is_err());
    }
    #[test]
    fn reaching_is_internal_and_a_broken_chain_cannot_pull() {
        let mut s = Scene::default();
        let rig = humanoid::rig(68);
        let poses = Animal::new(rig.clone(), V::Y * rig.clearance)
            .unwrap()
            .poses();
        let h = s.insert(&rig, &poses).unwrap();
        let tip = h.part(11);
        let p = s.pose(tip).at;
        let origin = s.center(h);
        s.reach(tip, p, p + V::X, 150.);
        assert_eq!(s.targets.len(), 1);
        s.step(&Empty);
        let (linear, angular) = s.momentum(h, origin);
        assert!(
            (linear + V::Y * (f64::from(GRAVITY) * s.mass(h) * TICK)).length() < 1e-8
                && angular.length() < 1e-8
        );
        assert!(s.point_velocity(tip, s.pose(tip).at).x > 0.);
        assert!(s.sever(h.part(9)));
        s.reach(tip, p, p + V::Z, 150.);
        assert!(s.targets.is_empty());
    }
    #[test]
    fn hinge_limits_reject_backwards_bend_and_excess_twist() {
        let l = Limit::Hinge {
            axis: V::Z,
            twist: [-0.23, 1.9],
            swing: 0.05,
        };
        assert!(l.valid());
        for (input, expected) in [(-1.2, -0.23), (0.7, 0.7), (2.9, 1.9)] {
            let q = Q::from_rotation_z(input);
            assert!((arc(l.constrain(q)).z - expected).abs() < 1e-9);
            assert!(l.constrain(-q).dot(l.constrain(q)).abs() > 0.999999);
        }
        let sideways = l.constrain(Q::from_rotation_x(0.6) * Q::from_rotation_z(0.32));
        assert!(
            sideways
                .dot(Q::from_rotation_x(0.05) * Q::from_rotation_z(0.32))
                .abs()
                > 0.999999
        );
    }
    #[test]
    fn impact_is_reciprocal_and_fast_cells_do_not_pass_through() {
        let mut s = Scene::default();
        let a = cube(&mut s, -V::X * 0.10);
        let b = cube(&mut s, V::ZERO);
        s.push(a.part(0), -V::X * 0.1, V::X * 30. * s.mass(a));
        s.step(&Empty);
        assert!(s.stats.steps > 1 && s.stats.between > 0);
        assert!(s.velocity(b.part(0)).x > 12.);
        assert!(s.pose(a.part(0)).at.x < s.pose(b.part(0)).at.x);
        assert!((s.center_velocity(a).x + s.center_velocity(b).x - 30.).abs() < 1e-8);
    }
    #[test]
    fn joints_transfer_force_cut_preserves_momentum_and_parts_respond_to_contact() {
        let mut s = Scene::default();
        let rig = humanoid::rig(68);
        let a = Animal::new(rig.clone(), V::Y * rig.clearance).unwrap();
        let h = s.insert(&rig, &a.poses()).unwrap();
        let hand = h.part(11);
        let p = s.pose(hand).at;
        s.push(hand, p, V::Z * 0.75);
        let mut error = 0f64;
        for _ in 0..60 {
            s.step(&Empty);
            error = error.max(s.stats.max_joint_error);
        }
        assert!(s.velocity(h.part(0)).z.abs() > 1e-5);
        assert!(error < 0.01, "joint error {error}");
        assert!(s.sever(hand));
        assert!(!s.sever(hand));
        s.push(hand, s.pose(hand).at, V::Z * 0.3);
        for _ in 0..180 {
            s.step(&Empty);
        }
        let expected = V::Z * (1.05 / s.mass(h)) - V::Y * GRAVITY as f64;
        assert!(expected.distance(s.center_velocity(h)) < 1e-8);
        assert!(s.pose(hand).at.distance(s.pose(h.part(10)).at) > 0.25);
    }
    #[test]
    fn self_contact_pushes_unrelated_links_apart() {
        let mut s = Scene::default();
        let a = cube(&mut s, V::ZERO);
        let b = cube(&mut s, V::X * 0.04);
        s.bodies[b.part(0)].owner = a.part(0);
        s.step(&Empty);
        assert!(s.stats.self_contacts > 0 && s.stats.between == 0);
        assert!(s.pose(b.part(0)).at.x > 0.04 && s.pose(a.part(0)).at.x < 0.);
        assert_eq!(s.velocity(b.part(0)).x, 0.);
        assert_eq!(s.velocity(a.part(0)).x, 0.);
    }
}
