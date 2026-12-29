//! A native-cell parrot using a reduced flapping-wing model. All external
//! translation comes from air loads, gravity and occupancy contacts.
use super::*;
use frontier_physics::{air, GRAVITY};
use std::f64::consts::{PI, TAU};

mod model;
pub use model::rig;

const G: f64 = GRAVITY as f64;
const AMPLITUDE: f64 = 0.82;
const C_NORMAL: f64 = 1.72;
const RETURN_LEAK: f64 = 0.065;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    /// Approach slowly, or grip a support and fold the wings.
    Perch,
    /// Push off a support and track a goal velocity under muscle limits.
    Flap,
    /// Spread wings. No stroke power or leg thrust.
    Glide,
    /// Relax the wing drive. Gravity, contact and drag remain active.
    Fall,
}

#[derive(Clone, Copy, Debug)]
pub struct Flight {
    /// Requested velocity relative to terrain, m/s.
    pub velocity: V,
    /// Radians about +Y from +X.
    pub heading: f64,
    pub mode: Mode,
    /// World-space air velocity, m/s.
    pub wind: V,
}
impl Default for Flight {
    fn default() -> Self {
        Self {
            velocity: V::ZERO,
            heading: 0.,
            mode: Mode::Perch,
            wind: V::ZERO,
        }
    }
}

#[derive(Clone, Copy, Default)]
struct Joint {
    angle: f64,
    rate: f64,
}
impl Joint {
    // Unit-inertia tracking motor. Finite torque and speed limits also
    // apply when reversing a heading or landing under a large gust.
    fn drive(&mut self, goal: f64, frequency: f64, rate: f64, cap: f64) {
        let delta = (goal - self.angle + PI).rem_euclid(TAU) - PI;
        let accel = frequency * (frequency * delta - 2. * self.rate);
        self.rate = (self.rate + TICK * accel.clamp(-cap, cap)).clamp(-rate, rate);
        self.angle += TICK * self.rate;
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    Right,
    Left,
}

impl Side {
    fn index(self) -> usize {
        match self {
            Self::Right => 0,
            Self::Left => 1,
        }
    }
}

/// A disconnected native cell and its initial world-space state.
/// The reduced model carries translational velocity at the spine.
#[derive(Clone, Copy, Debug)]
pub struct Feather {
    pub pose: Pose,
    pub velocity: V,
    pub rgb: u32,
    pub mass: f64,
}

#[derive(Clone, Copy, Default)]
struct Section {
    area: f64,
    reach: f64,
    first: f64,
    /// Spanwise area moments about the two shoulders. Required for
    /// the force and work of a wing moving around a hinge.
    second: f64,
    third: f64,
}
#[derive(Default)]
struct Planform {
    sides: [Section; 2],
    body: f64,
}
impl Planform {
    // Extended lifting cells relative to the shoulder. Coverts in other
    // local Y layers add mass but no planform area.
    fn panels(chain: &Chain, pitch: f64) -> impl Iterator<Item = V> + '_ {
        let mut arm = V::ZERO;
        chain.links.iter().flat_map(move |(part, delta)| {
            arm += *delta;
            let offset = arm;
            part.cells
                .iter()
                .filter(move |b| b.center.y.abs() <= pitch * 0.1)
                .map(move |b| offset + b.center)
        })
    }
    fn new(r: &Rig) -> Self {
        let s = r.pitch;
        let mut wing = Self::default();
        for (c, a) in r.chains[2..].iter().zip(&mut wing.sides) {
            for panel in Self::panels(c, s) {
                let radius = panel.z.abs();
                a.area += s * s;
                a.reach = a.reach.max(radius + c.socket.z.abs() + 0.5 * s);
                a.first += s * s * radius;
                a.second += s * s * radius.powi(2);
                a.third += s * s * radius.powi(3);
            }
        }
        let mut silhouette = std::collections::BTreeSet::new();
        for b in &r.trunk.cells {
            silhouette.insert((
                (b.center.y / s).round() as i32,
                (b.center.z / s).round() as i32,
            ));
        }
        wing.body = s * s * silhouette.len() as f64;
        wing
    }
}

/// A floating-base flyer. Rotational attitude uses limited tracking
/// motors. The wing sections are aerodynamic actuators. The spine is
/// the translational origin.
pub struct Bird {
    rig: Rig,
    wing: Planform,
    mass: f64,
    at: V,
    velocity: V,
    sensed: V,
    loads: [f64; 2],
    feet: [V; 2],
    stepping: Option<usize>,
    yaw: Joint,
    bank: Joint,
    pitch: Joint,
    tilt: Joint,
    tail: Joint,
    spread: f64,
    phase: f64,
    frequency: f64,
    stroke: [f64; 2],
    tuck: f64,
    power: f64,
    collision: bool,
    strength: [f64; 2],
    target_strength: [f64; 2],
    roll_inertia: f64,
}

crate::checkpoint::fields!(Joint, angle, rate);
crate::checkpoint::fields!(Bird => Bird::validate_motion; at, velocity, sensed, loads, feet, stepping,
    yaw, bank, pitch, tilt, tail, spread, phase, frequency, stroke, tuck, power, collision, strength,
    target_strength);
impl Bird {
    /// Move an intact pose after a host-validated sweep.
    pub fn translate_all(&mut self, delta: V) {
        self.at += delta;
        for foot in &mut self.feet {
            *foot += delta;
        }
    }
    fn validate_motion(&mut self) -> crate::checkpoint::Result<()> {
        if self.velocity.length() > 1e4
            || self.stepping.is_some_and(|i| i >= self.feet.len())
            || self
                .strength
                .into_iter()
                .chain(self.target_strength)
                .any(|s| !(0.0..=1.0).contains(&s))
            || !(0.0..=1.0).contains(&self.spread)
        {
            return Err("invalid flight state");
        }
        Ok(())
    }
    // Rotate the cubical cell inertia into the root frame (isotropic
    // for a cube), then apply the parallel-axis theorem about +X.
    // Freeze the result at neutral stance and extended wings until a cut.
    fn extended_moment(rig: &Rig) -> f64 {
        let s = rig.pitch;
        let mut moment = 0.;
        let mut add = |part: &Part, at: V, q: Q| {
            let mass = part.density * s.powi(3);
            for block in &part.cells {
                let p = at + q * block.center;
                moment += mass * (p.y * p.y + p.z * p.z + s * s / 6.);
            }
        };
        add(&rig.trunk, V::ZERO, Q::IDENTITY);
        for l in &rig.limbs {
            let knee = l.knee(l.socket, l.rest, Q::IDENTITY);
            for (i, (a, b)) in [(l.socket, knee), (knee, l.rest)].into_iter().enumerate() {
                let dir = (b - a).try_normalize().unwrap_or(-V::Y);
                add(&l.pieces[i], a, Q::from_rotation_arc(-V::Y, dir));
            }
            add(&l.pieces[2], l.rest, Q::IDENTITY);
        }
        for c in &rig.chains {
            let mut at = c.socket;
            for (p, d) in &c.links {
                at += *d;
                add(p, at, Q::IDENTITY);
            }
        }
        moment
    }
    pub fn new(seed: u32, at: V) -> Self {
        Self::from_rig(rig(seed), at).expect("generated conure")
    }
    /// Choose a spawn heading in radians about +Y, from +X.
    pub fn facing(mut self, heading: f64) -> Self {
        let turn = Q::from_rotation_y(heading - self.yaw.angle);
        for p in &mut self.feet {
            *p = self.at + turn * (*p - self.at);
        }
        self.yaw.angle = heading;
        self
    }
    /// Accept a custom two-foot flyer. Chains must be head, tail,
    /// right wing (+Z), left wing (-Z), with 1,1,2,2 links. Wings are
    /// authored extended horizontally. Local Y=0 cells form the
    /// aerodynamic surface. Extra layers contribute mass only.
    pub fn from_rig(rig: Rig, at: V) -> Result<Self, &'static str> {
        rig.validate()?;
        if !at.is_finite()
            || rig.limbs.len() != 2
            || rig.chains.len() != 4
            || rig.chains.iter().map(|c| c.links.len()).ne([1, 1, 2, 2])
            || rig.chains[2].socket.z <= 0.
            || rig.chains[3].socket.z >= 0.
        {
            return Err("expected two feet, head, tail, right wing and left wing");
        }
        let mass: f64 = rig.parts().map(|p| p.mass(rig.pitch)).sum();
        let roll_inertia = Self::extended_moment(&rig);
        let wing = Planform::new(&rig);
        if !mass.is_finite()
            || mass <= 0.
            || !roll_inertia.is_finite()
            || roll_inertia <= 0.
            || wing
                .sides
                .iter()
                .any(|w| w.second <= 0. || !w.third.is_finite())
        {
            return Err("invalid wing area or mass");
        }
        let feet = std::array::from_fn(|i| at + rig.limbs[i].rest);
        Ok(Self {
            rig,
            wing,
            mass,
            at,
            velocity: V::ZERO,
            sensed: V::ZERO,
            loads: [0.; 2],
            feet,
            stepping: None,
            yaw: Joint::default(),
            bank: Joint::default(),
            pitch: Joint {
                angle: 0.25,
                rate: 0.,
            },
            tilt: Joint::default(),
            tail: Joint::default(),
            spread: 0.,
            phase: 0.4,
            frequency: 0.,
            stroke: [0.; 2],
            tuck: 0.,
            power: 0.,
            collision: false,
            strength: [1.; 2],
            target_strength: [1.; 2],
            roll_inertia,
        })
    }
    /// Validate an authored flyer's lifting surfaces in the extended pose.
    /// Procedural birds and saved rigs can continue to use `from_rig`.
    pub fn from_blueprint(rig: Rig, at: V) -> Result<Self, &'static str> {
        let bird = Self::from_rig(rig, at)?;
        let pitch = bird.rig.pitch;
        for chain in &bird.rig.chains[2..] {
            let side = chain.socket.z.signum();
            let mut panels = Vec::new();
            for p in Planform::panels(chain, pitch) {
                let p = p / pitch;
                // The area moments assume positive outward radius. Folding
                // a negative radius would reverse the sign of the stroke.
                if side * p.z < -1e-9 {
                    return Err("wing lifting cells must extend outwards from the shoulder");
                }
                panels.push(p);
            }
            // Project onto XZ before testing. Fractional offsets can cause
            // partial overlap even between cells with distinct rounded IDs.
            panels.sort_unstable_by(|a, b| a.x.total_cmp(&b.x));
            const EDGE: f64 = 1. - 1e-9;
            for (i, p) in panels.iter().enumerate() {
                for q in &panels[i + 1..] {
                    if q.x - p.x >= EDGE {
                        break;
                    }
                    if (q.z - p.z).abs() < EDGE {
                        return Err("overlapping wing panels would count lifting area twice");
                    }
                }
            }
        }
        Ok(bird)
    }
    pub fn wing_area(&self, side: Side) -> f64 {
        self.wing.sides[side.index()].area
    }
    /// Scale achievable stroke amplitude while preserving wing area.
    /// The joint unloads over several ticks to avoid snapping the pose.
    pub fn set_strength(&mut self, side: Side, fraction: f64) {
        if fraction.is_finite() {
            self.target_strength[side.index()] = fraction.clamp(0., 1.);
        }
    }
    /// Cut away all cells beyond a spanwise distance in metres from
    /// one shoulder. Empty parts keep their pose slots. Owners should
    /// refresh changed cell buffers and decide how to simulate debris.
    pub fn clip_wing(&mut self, side: Side, remaining: f64) -> Vec<Feather> {
        let mut out = vec![];
        if !remaining.is_finite() || remaining < 0. {
            return out;
        }
        let index = 2 + side.index();
        let poses = self.wing_poses(&self.rig.chains[index]);
        let mut arm = 0.;
        let volume = self.rig.pitch.powi(3);
        for ((part, delta), pose) in self.rig.chains[index].links.iter_mut().zip(poses) {
            arm += delta.z;
            let mass = volume * part.density;
            part.cells.retain(|cell| {
                if remaining > 0. && (arm + cell.center.z).abs() <= remaining {
                    return true;
                }
                out.push(Feather {
                    pose: Pose {
                        at: pose.point(cell.center),
                        orientation: pose.orientation,
                    },
                    rgb: cell.rgb,
                    velocity: self.velocity,
                    mass,
                });
                false
            });
        }
        self.mass = self.rig.parts().map(|p| p.mass(self.rig.pitch)).sum();
        self.roll_inertia = Self::extended_moment(&self.rig);
        self.wing = Planform::new(&self.rig);
        out
    }
    /// Extended-wing roll moment around the spine in kg m².
    pub fn roll_inertia(&self) -> f64 {
        self.roll_inertia
    }
    /// Export only occupied links and matching poses. Use at destruction
    /// boundaries for downstream rigid-body or display consumers. The
    /// flyer's own rig keeps stable joint indices for subsequent commands.
    pub fn physical_rig(&self) -> (Rig, Vec<Pose>) {
        let mut rig = self.rig.clone();
        for c in &mut rig.chains {
            let mut skipped = V::ZERO;
            c.links.retain_mut(|(part, delta)| {
                if part.cells.is_empty() {
                    skipped += *delta;
                    return false;
                }
                *delta += skipped;
                skipped = V::ZERO;
                true
            });
        }
        rig.chains.retain(|c| !c.links.is_empty());
        let poses = self
            .rig
            .parts()
            .zip(self.poses())
            .filter_map(|(part, p)| (!part.cells.is_empty()).then_some(p))
            .collect();
        (rig, poses)
    }
    pub fn rig(&self) -> &Rig {
        &self.rig
    }
    pub fn mass(&self) -> f64 {
        self.mass
    }
    pub fn velocity(&self) -> V {
        self.velocity
    }
    pub fn loads(&self) -> [f64; 2] {
        self.loads
    }
    pub fn grounded(&self) -> bool {
        self.loads.iter().sum::<f64>() > 0.
    }
    /// Last tick's body collision or obstructed stroke.
    pub fn obstructed(&self) -> bool {
        self.collision
    }
    /// Instantaneous positive aerodynamic work rate from the stroke, W.
    pub fn power(&self) -> f64 {
        self.power
    }
    pub fn wingbeat_hz(&self) -> f64 {
        self.frequency
    }
    pub fn push(&mut self, impulse: V) {
        self.velocity += impulse / self.mass
    }
    fn frame(&self) -> Q {
        Q::from_rotation_y(self.yaw.angle) * Q::from_rotation_x(self.bank.angle)
    }
    pub fn body(&self) -> Pose {
        Pose {
            at: self.at,
            orientation: self.frame() * Q::from_rotation_z(self.pitch.angle),
        }
    }
    fn head(&self) -> Pose {
        let c = &self.rig.chains[0];
        // Stabilize the gaze as the spine banks underneath it.
        let q = Q::from_rotation_y(self.yaw.angle)
            * Q::from_rotation_z((self.velocity.y * 0.045).clamp(-0.3, 0.22));
        Pose {
            at: self.body().point(c.socket) + q * c.links[0].1,
            orientation: q,
        }
    }
    fn wing_poses(&self, c: &Chain) -> [Pose; 2] {
        let body = self.body();
        let side = c.socket.z.signum();
        let u = self.spread;
        let fold = 1. - u;
        let spread = self.frame() * Q::from_rotation_z(0.02 * fold - self.tilt.angle * u);
        let swing = spread * Q::from_rotation_x(-side * self.stroke[usize::from(side < 0.)]);
        // Folding retracts the primaries along the back. The wrist
        // feathers close during the power stroke and trail on the return.
        let sweep = 1.48 * fold;
        let twist = 1.45 * fold + self.tuck * 0.32;
        let inner = swing * Q::from_rotation_y(-side * sweep) * Q::from_rotation_z(twist);
        let outer = swing
            * Q::from_rotation_x(side * self.tuck * 0.38)
            * Q::from_rotation_y(-side * (sweep + 0.15 * u + 0.45 * self.tuck))
            * Q::from_rotation_z(twist + 0.65 * self.tuck);
        let at = body.point(c.socket + c.links[0].1);
        [
            Pose {
                at,
                orientation: inner,
            },
            Pose {
                at: at + inner * c.links[1].1,
                orientation: outer,
            },
        ]
    }
    pub fn poses(&self) -> Vec<Pose> {
        let mut p = Vec::with_capacity(13);
        self.poses_into(&mut p);
        p
    }
    pub fn poses_into(&self, p: &mut Vec<Pose>) {
        p.clear();
        let body = self.body();
        p.push(body);
        let yaw = Q::from_rotation_y(self.yaw.angle);
        for (leg, foot) in self.rig.limbs.iter().zip(self.feet) {
            let root = body.point(leg.socket);
            let knee = leg.knee(root, foot, body.orientation);
            for (from, to) in [(root, knee), (knee, foot)] {
                let d = body.orientation.inverse() * (to - from);
                p.push(Pose {
                    at: from,
                    orientation: body.orientation
                        * Q::from_rotation_arc(-V::Y, d.try_normalize().unwrap_or(-V::Y)),
                });
            }
            p.push(Pose {
                at: foot,
                orientation: yaw,
            });
        }
        for (index, c) in self.rig.chains.iter().enumerate() {
            if index >= 2 {
                p.extend(self.wing_poses(c));
            } else if index == 0 {
                p.push(self.head());
            } else {
                let q = self.frame() * Q::from_rotation_z(self.tail.angle);
                p.push(Pose {
                    at: body.point(c.socket) + q * c.links[0].1,
                    orientation: q,
                });
            }
        }
    }

    // Velocity tracking allocates required forces between ordinary
    // circulation and the stroke. No position or velocity target is
    // imposed on the resulting trajectory.
    fn air_load(&mut self, terrain: &impl Terrain, d: Flight, supported: bool) -> V {
        for (m, target) in self.strength.iter_mut().zip(self.target_strength) {
            *m += (target - *m).clamp(-7.5 * TICK, 7.5 * TICK);
        }
        let r = &self.wing;
        let flow = self.velocity - d.wind;
        let speed = flow.length();
        let direction = flow.normalize_or_zero();
        let rho = air::density(self.at.y) as f64;
        let q = 0.5 * rho * speed * speed;
        let folded = d.mode == Mode::Fall || (supported && d.mode != Mode::Flap);
        let powered = !folded && d.mode != Mode::Glide;
        let deploy = if folded { 0. } else { 1. };
        self.spread += (deploy - self.spread).clamp(-5.5 * TICK, 7.5 * TICK);
        let u = self.spread;
        self.sensed += (self.velocity - self.sensed) * (1. - (-9. * TICK).exp());
        let mut target = d.velocity;
        if d.mode == Mode::Perch && !supported {
            target.y = target.y.min(-1.15);
        }
        let desired = ((target - self.sensed) * 3.2).clamp_length_max(8.);
        let demand = (desired + V::Y * G) * self.mass;
        let current_yaw = Q::from_rotation_y(self.yaw.angle);
        let local = current_yaw.inverse() * demand;
        let steer = if folded {
            0.
        } else {
            (local.z / local.y).atan().clamp(-0.84, 0.84)
        };
        self.yaw.drive(
            if d.mode == Mode::Fall {
                self.yaw.angle
            } else {
                d.heading
            },
            10.,
            3.4,
            17.,
        );
        // Bound the correcting torque, not the angular acceleration.
        self.bank
            .drive(steer, 13., 4.5, 4. * self.mass / self.roll_inertia);
        let rise = (self.velocity.y * 0.06).clamp(-0.28, 0.28);
        let posture = (0.25 * (1. - u) + u * (0.02 + rise + 0.1 * (1. - speed * 0.2).max(0.)))
            .clamp(-0.25, 0.31);
        self.pitch.drive(posture, 15., 2.8, 30.);
        self.tail.drive(
            0.11 * (1. - u) + u * (self.pitch.angle - 0.09 * desired.y).clamp(-0.32, 0.29),
            12.,
            3.6,
            35.,
        );
        let frame = self.frame();
        // Resolve lift in the plane perpendicular to the relative wind.
        // Momentum from a headwind is permitted. A still-air glide can
        // only lose mechanical energy to drag.
        let lateral = frame * V::Z;
        let normal = frame * V::Y;
        let chord_speed = flow.dot(frame * V::X);
        let lift_dir = normal
            .reject_from_normalized(direction.try_normalize().unwrap_or(V::X))
            .normalize_or_zero();
        let area = r.sides[0].area + r.sides[1].area;
        let span = r.sides[0].reach + r.sides[1].reach;
        // The reduced model has no feather-scale incidence sensor. Use
        // the chord-normal plane of the deployed wing. Keep trim through
        // 25 degrees, then smoothly lose circulation approaching broadside.
        // This is a control envelope, not a measured species-specific polar.
        let normal_speed = flow.dot(normal);
        let section_speed2 = chord_speed * chord_speed + normal_speed * normal_speed;
        let attached = 25_f64.to_radians().cos();
        let fraction = (chord_speed / (attached * section_speed2.sqrt()).max(1e-12)).clamp(0., 1.);
        let circulation = fraction * fraction * (3. - 2. * fraction);
        let dynamic = 0.5 * rho * section_speed2 * area * u * u;
        let desired_lift = 0.75 * demand.dot(lift_dir).max(0.);
        let cl = circulation
            * if folded {
                0.
            } else if d.mode == Mode::Glide {
                1.09
            } else {
                (desired_lift / dynamic.max(1e-6)).min(1.36)
            };
        let aspect = (span * span / area.max(1e-10)).max(0.2);
        let cd = 0.042 + cl * cl / (PI * 0.82 * aspect);
        // A wing broadside to a gust still presents area as lift falls.
        let separated = 0.5 * rho * normal_speed.powi(2) * C_NORMAL * (1. - circulation);
        let mut drag = r.body * 0.34 * q + area * u * u * (cd * q + separated);
        let mut lift = lift_dir * (dynamic * cl);
        // Forward Euler on a large gust or very light rig can add energy
        // even with perpendicular lift. Along the proposed passive force F,
        // the air-relative kinetic energy is minimized at step length
        // -m v·F / |F|². Never advance past that minimum. Active wing work
        // and gravity enter separately and are not subject to this bound.
        let force = lift - direction * drag;
        let proposed = TICK * force.length_squared();
        let limit = (-self.mass * flow.dot(force)).max(0.);
        if proposed > limit {
            let scale = limit / proposed;
            lift *= scale;
            drag *= scale;
        }
        let residual = frame.inverse() * (demand - lift + direction * drag);
        let goal = if powered {
            residual.x.atan2(residual.y.max(0.01)).clamp(-1.22, 1.22)
        } else {
            0.
        };
        self.tilt.drive(goal, 16., 6., 65.);
        let axis = frame * Q::from_rotation_z(-self.tilt.angle) * V::Y;
        // Element at radius r travels at r θ'. Integrating normal
        // pressure across both surfaces gives .5 ρ Cn θ'² ∫r² dA.
        // A full stroke cycle has mean squared angular speed A²ω²/2.
        // Only the down half generates positive thrust and the feathered
        // return leaks a small opposing pressure.
        let k = 0.5
            * rho
            * C_NORMAL
            * r.sides
                .iter()
                .zip(self.strength)
                .map(|(w, m)| w.second * m * m)
                .sum::<f64>();
        let cycle = 0.25 * AMPLITUDE.powi(2) * (1. - RETURN_LEAK) * (1. - AMPLITUDE.powi(2) / 8.);
        let needed = if powered {
            residual.y.hypot(residual.x)
        } else {
            0.
        };
        let hz = if k > 0. {
            ((needed / (k * cycle)).sqrt() / TAU).min(7.25)
        } else {
            0.
        };
        self.frequency += (hz - self.frequency).clamp(-45. * TICK, 42. * TICK);
        if !powered {
            self.frequency = 0.;
        }
        self.phase = (self.phase + TICK * TAU * self.frequency).rem_euclid(TAU);
        let amplitude = (self.frequency / 2.).min(1.) * AMPLITUDE * u;
        let requested = amplitude * self.phase.sin();
        let speed_limit = if powered { 39. } else { 8. };
        self.collision = false;
        let mut omega = [0.; 2];
        for (i, rate) in omega.iter_mut().enumerate() {
            let old = self.stroke[i];
            let limit = speed_limit * TICK;
            self.stroke[i] += (requested * self.strength[i] - old).clamp(-limit, limit);
            // Each wing yields independently, even if its motor has
            // failed. An upward ground deflection does no active work.
            let obstructed = !self.stroke_clear(terrain, i);
            if obstructed {
                self.collision = true;
                let mut low = self.stroke[i];
                let mut high = 1.49;
                self.stroke[i] = high;
                if self.stroke_clear(terrain, i) {
                    for _ in 0..8 {
                        self.stroke[i] = 0.5 * (low + high);
                        if self.stroke_clear(terrain, i) {
                            high = self.stroke[i];
                        } else {
                            low = self.stroke[i];
                        }
                    }
                    self.stroke[i] = high;
                } else {
                    self.stroke[i] = old;
                }
            }
            let achieved = (self.stroke[i] - old) / TICK;
            *rate = if obstructed {
                achieved.min(0.)
            } else {
                achieved
            };
        }
        self.tuck += ((omega[0].max(omega[1]) / 15.).clamp(0., 1.) * u - self.tuck)
            * (1. - (-42. * TICK).exp());
        let mut thrust = V::ZERO;
        let mut roll = 0.;
        let mut thrust_moment = 0.;
        self.power = 0.;
        for (i, w) in r.sides.iter().enumerate() {
            let root = self.rig.chains[i + 2].socket.z;
            let side = root.signum();
            let max_rate = speed_limit * self.strength[i];
            let rate = if powered {
                omega[i].clamp(-max_rate, max_rate)
            } else {
                0.
            };
            let leak = if rate > 0. { RETURN_LEAK } else { 1. };
            let coefficient = -0.5 * rho * C_NORMAL * leak * rate * rate.abs();
            let theta = self.stroke[i];
            let pressure = coefficient * w.second;
            self.power += coefficient.abs() * rate.abs() * w.third;
            thrust += (axis * theta.cos() - lateral * (side * theta.sin())) * pressure;
            // Lever arms are integrated on the same surviving panels.
            // The intact mirror pair contributes zero net roll moment.
            roll -= lift.dot(normal) * (root * w.area + side * w.first) / area.max(1e-10);
            thrust_moment -=
                coefficient * axis.dot(normal) * (root * w.second * theta.cos() + side * w.third);
        }
        // Mechanical power limit is instantaneous; a hard acceleration
        // command cannot produce an arbitrarily large impulse.
        let max_power = self.mass * 950.;
        if self.power > max_power {
            thrust *= max_power / self.power;
            thrust_moment *= max_power / self.power;
            self.power = max_power;
        }
        self.bank.rate += (roll + thrust_moment) * TICK / self.roll_inertia;
        lift + thrust - direction * drag
    }
    fn stroke_clear(&self, terrain: &impl Terrain, side: usize) -> bool {
        let grid = terrain.grid();
        let probe = self.velocity * TICK - V::Y * (0.5 * self.rig.pitch + G * TICK * TICK);
        let c = &self.rig.chains[2 + side];
        let poses = self.wing_poses(c);
        for ((p, _), pose) in c.links.iter().zip(poses) {
            for b in &p.cells {
                let at = pose.point(b.center) + probe;
                if grid
                    .checked_cell(at.to_array())
                    .is_some_and(|c| terrain.material(c).is_blocking())
                {
                    return false;
                }
            }
        }
        true
    }
    pub fn step(&mut self, terrain: &impl Terrain, d: Flight) {
        let supported = self.grounded();
        let launch = d.mode == Mode::Flap && supported;
        let force = self.air_load(terrain, d, supported);
        self.velocity += (force / self.mass - V::Y * G) * TICK;
        self.at += self.velocity * TICK;
        self.collide(terrain, d, launch);
    }

    fn collide(&mut self, terrain: &impl Terrain, d: Flight, launch: bool) {
        let s = self.rig.pitch;
        let h = self.rig.clearance;
        let yaw = Q::from_rotation_y(self.yaw.angle);
        let mut floors = [f64::NEG_INFINITY; 2];
        let mut toe = [V::ZERO; 2];
        for (i, l) in self.rig.limbs.iter().enumerate() {
            let rest = self.at + yaw * l.rest;
            let ankle = if self.loads[i] > 0. {
                self.feet[i].with_y(rest.y)
            } else {
                rest
            };
            for cell in &l.pieces[2].cells {
                let probe = ankle + yaw * cell.center;
                if let Some(y) = terrain.floor(probe, 0.76 * s, 1.75 * s) {
                    if y > floors[i] {
                        floors[i] = y;
                        toe[i] = probe.with_y(y - 0.02 * s);
                    }
                }
            }
        }
        let ground = floors[0].max(floors[1]);
        let contact = self.at.y - h <= ground + 1e-8;
        self.loads.fill(0.);
        if contact {
            let bearing = floors.map(|y| y >= ground - s * 0.15);
            let count = bearing.iter().filter(|&&ok| ok).count() as f64;
            let incoming = (-self.velocity.y).max(0.);
            let mut normal = incoming;
            self.at.y = ground + h;
            if launch && d.mode == Mode::Flap {
                // Approximate the finite extension of a planted leg by
                // the impulse permitted by its remaining work budget.
                let work = self
                    .rig
                    .limbs
                    .iter()
                    .zip(bearing)
                    .filter_map(|(l, b)| b.then_some(l))
                    .map(|l| l.force_limit * (l.max_length() - (l.rest - l.socket).length()))
                    .sum::<f64>();
                normal += (2. * work / self.mass).sqrt().min(2.05);
            }
            self.velocity.y += normal;
            // Test traction on the actual bearing voxels. There may
            // be empty space between the feet on a forked branch.
            let mut grip = 0.;
            for (i, loaded) in bearing.into_iter().enumerate() {
                if loaded {
                    let icy = terrain
                        .grid()
                        .checked_cell(toe[i].to_array())
                        .is_some_and(|cell| terrain.material(cell) == Material::Ice);
                    grip += if icy { 0.035 } else { 0.94 };
                    self.loads[i] = normal * self.mass / (count * TICK);
                }
            }
            let target = if d.mode == Mode::Perch {
                d.velocity.with_y(0.).clamp_length_max(0.54)
            } else {
                V::ZERO
            };
            let friction =
                (target - self.velocity.with_y(0.)).clamp_length_max(grip * normal / count);
            self.velocity += friction;
        }
        let mut shift = V::ZERO;
        for (part, pose) in [
            (&self.rig.trunk, self.body()),
            (&self.rig.chains[0].links[0].0, self.head()),
        ] {
            for b in &part.cells {
                if let Some(hit) =
                    crate::locomotion::overlap(terrain, pose.point(b.center), s * 0.5)
                {
                    shift += hit.n * (hit.depth - shift.dot(hit.n)).max(0.);
                    self.velocity -= hit.n * self.velocity.dot(hit.n).min(0.);
                }
            }
        }
        self.at += shift;
        self.collision |= shift.length_squared() > 0.;
        self.plant_feet(floors);
    }
    fn plant_feet(&mut self, floors: [f64; 2]) {
        let yaw = Q::from_rotation_y(self.yaw.angle);
        let s = self.rig.pitch;
        let body = self.body();
        let to: [V; 2] = std::array::from_fn(|i| self.at + yaw * self.rig.limbs[i].rest);
        if !self.grounded() || self.stepping.is_some_and(|i| self.loads[1 - i] == 0.) {
            self.stepping = None;
        } else if self.stepping.is_none() {
            let error = |i: usize| (self.feet[i] - to[i]).with_y(0.).length();
            let i = usize::from(error(1) > error(0));
            if error(i) > 0.55 * s && self.loads[1 - i] > 0. {
                self.stepping = Some(i);
            }
        }
        let active = self.grounded();
        for (i, l) in self.rig.limbs.iter().enumerate() {
            let root = body.point(l.socket);
            let mut p = self.feet[i];
            if !active {
                let extended = (self.velocity.y < -0.35
                    || self.at.y - floors[i] < self.rig.clearance + 2. * s)
                    as u8 as f64;
                let tucked = self.at + yaw * V::new(-0.88 * s, -2.45 * s, l.rest.z);
                p = p.lerp(tucked.lerp(to[i], extended), 1. - (-30. * TICK).exp());
            } else if self.stepping == Some(i) {
                self.loads[1 - i] += self.loads[i];
                self.loads[i] = 0.;
                let target = to[i] + self.velocity.with_y(0.) * 0.11;
                p += (target - p).with_y(0.).clamp_length_max(TICK * 1.36);
                let d = (p - target).with_y(0.).length() / s;
                p.y = to[i].y + s * 0.64 * (d * 2.4).min(1.);
                if d < 0.08 {
                    self.stepping = None;
                }
            } else {
                p.y = to[i].y;
            }
            let dir = (p - root).try_normalize().unwrap_or(-V::Y);
            self.feet[i] = root + dir * (p - root).length().clamp(l.min_length(), l.max_length());
        }
    }
}

pub fn demo(seed: u32, case: usize) -> Vec<Sample> {
    demo_rig(&rig(seed), case)
}

/// Run the flight studies with any validated two-foot flyer. The course
/// uses the model's own cell pitch, including the removable branch.
pub fn demo_rig(rig: &Rig, case: usize) -> Vec<Sample> {
    struct Course {
        branch: bool,
        grid: VoxelGrid,
    }
    impl Terrain for Course {
        fn grid(&self) -> VoxelGrid {
            self.grid
        }
        fn material(&self, c: Cell) -> Material {
            if c.y < 0 {
                Material::Sand
            } else if self.branch
                && (-1..=1).contains(&c.x)
                && ((c.y == 8 && (-16..=16).contains(&c.z))
                    || ((0..8).contains(&c.y) && (-12..=-10).contains(&c.z)))
            {
                Material::Stone
            } else {
                Material::Air
            }
        }
    }
    let mut course = Course {
        branch: case == 2,
        grid: VoxelGrid::new(rig.pitch).expect("valid flight model pitch"),
    };
    let start = rig.clearance + if course.branch { 9. * rig.pitch } else { 0. };
    let mut bird = Bird::from_rig(rig.clone(), V::Y * start).expect("validated flight model");
    let mut frames = Vec::new();
    for i in 0..150 {
        if case == 3 && i == 58 {
            bird.set_strength(Side::Right, 0.08);
        }
        let (mode, x, y, heading, cue) = match case {
            0 if i < 12 => (Mode::Perch, 0., 0., 0., "Ready"),
            0 if i < 39 => (Mode::Flap, 5.5, 1.65, 0., "Takeoff"),
            0 if i < 64 => (Mode::Flap, 5.5, 0., 0., "Level flight"),
            0 if i < 91 => (Mode::Flap, 2.0, -0.8, 0., "Brake"),
            0 => (Mode::Perch, 0., -1.85, 0., "Land"),
            1 if i < 50 => (Mode::Flap, 8., 2.3, 0., "Climb"),
            1 if i < 90 => (Mode::Flap, 8., 0., (i - 50) as f64 * 0.027, "Bank"),
            1 => (Mode::Glide, 8., 0., 1.08, "Coast"),
            3 if i < 43 => (Mode::Flap, 6., 1.8, 0., "Climb"),
            3 if i < 58 => (Mode::Flap, 6., 0., 0., "Level flight"),
            3 if i < 81 => (Mode::Flap, 6., 0., 0., "Weak right wing"),
            3 if i < 97 => (Mode::Glide, 6., 0., 0., "Glide"),
            3 => (Mode::Perch, 0., -2.2, 0., "Forced landing"),
            _ if i < 60 => (Mode::Perch, 0., 0., 0., "Grip branch"),
            _ if i < 64 => (Mode::Fall, 0., 0., 0., "Branch removed"),
            _ if i < 88 => (Mode::Flap, 3.5, 1.4, 0., "Recover"),
            _ => (Mode::Perch, 0., -1.7, 0., "Settle"),
        };
        if i == 60 {
            course.branch = false;
        }
        let velocity = Q::from_rotation_y(heading) * V::X * x + V::Y * y;
        for _ in 0..8 {
            bird.step(
                &course,
                Flight {
                    velocity,
                    heading,
                    mode,
                    wind: V::ZERO,
                },
            );
        }
        frames.push(Sample {
            poses: bird.poses(),
            loads: bird.loads().to_vec(),
            speed: bird.velocity().length(),
            cue,
        });
    }
    frames
}
#[cfg(test)]
mod tests;
